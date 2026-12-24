//! Whole-screen +18 detector: every ~2 s the daemon captures the focused window
//! (Hyprland + `grim`, in memory only, never written to disk), runs the local NSFW model
//! ([`crate::nsfw_net`]) and, on a hit, publishes an alert that the app turns into a
//! full-screen cover. The attempt is recorded in the adult filter log.
//!
//! Alert file (`<data>/screen_alert.json`): `{seq, at_ms, kind, name, reason, address}`; `seq`
//! grows by one per event so the app reacts once. `kind` is `adult` (this detector) or
//! `app` (a blocked app was closed by the engine, see [`publish_app_block`]).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::censor_overlay::ScreenRect;
use crate::nsfw_net::{self, NsfwNet, NsfwThresholds, Sensitivity};
use crate::platform::{self, WindowGeometry};

const MAX_INTERVAL: Duration = Duration::from_secs(8);
/// Longest side of the captured image for smaller windows (enough for a 224 px model input).
const CAPTURE_SIDE: f64 = 448.0;
/// Longest side of the captured image for large windows when running the 4x4 fine grid.
const CAPTURE_SIDE_FINE: f64 = 896.0;

pub fn capture_side_for(win_w: i64, win_h: i64) -> f64 {
    if win_w.max(win_h) > 640 {
        CAPTURE_SIDE_FINE
    } else {
        CAPTURE_SIDE
    }
}

pub fn alert_path() -> PathBuf {
    crate::profile::data_dir().join("screen_alert.json")
}

fn model_dir() -> Option<PathBuf> {
    let mut candidates = vec![crate::profile::data_dir().join("model")];
    if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())) {
        candidates.push(dir.join("data/chronos_assets/chronos_extension/vendor/nsfw_model"));
    }
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../chronos_extension/vendor/nsfw_model"));
    candidates.into_iter().find(|d| d.join("model.json").is_file())
}

/// Whether the whole-screen detector can run on this desktop.
pub fn supported() -> bool {
    platform::current().screen_capture().is_supported()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveWindow {
    pub address: String,
    pub class: String,
    pub title: String,
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

fn active_window() -> Option<ActiveWindow> {
    let win = platform::current().active_window().focused_window().ok().flatten()?;
    if win.address.is_empty() {
        return None;
    }
    let geom = win.geometry?;
    let w = ActiveWindow {
        address: win.address,
        class: win.class,
        title: win.title,
        x: geom.x,
        y: geom.y,
        w: geom.w,
        h: geom.h,
    };
    (w.w > 32 && w.h > 32).then_some(w)
}

fn screen_locked() -> bool {
    platform::current().active_window().is_screen_locked().unwrap_or(false)
}

/// Captures a window region as 8-bit RGB (with `from_window_buffer` flag) without screen overlays.
fn capture(win: &ActiveWindow) -> Option<platform::RgbFrame> {
    platform::current()
        .screen_capture()
        .capture_window_by_address_rgb(
            &win.address,
            WindowGeometry { x: win.x, y: win.y, w: win.w, h: win.h },
            capture_side_for(win.w, win.h),
        )
        .ok()
}

#[cfg(target_os = "linux")]
pub use crate::platform::linux::parse_ppm;

/// Crops (x, y, w, h) out of an RGB image.
fn crop(rgb: &[u8], width: usize, x: usize, y: usize, w: usize, h: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(w * h * 3);
    for row in y..y + h {
        let start = (row * width + x) * 3;
        out.extend_from_slice(&rgb[start..start + w * 3]);
    }
    out
}

/// Regions analyzed in a frame: the whole window, plus its two halves (as squares)
/// when it is much wider or taller than it is high, so a photo in one half still fills
/// enough of the model input.
fn regions(w: usize, h: usize) -> Vec<(usize, usize, usize, usize)> {
    let mut r = vec![(0, 0, w, h)];
    if w * 10 > h * 14 {
        r.push((0, 0, h.min(w), h));
        r.push((w - h.min(w), 0, h.min(w), h));
    } else if h * 10 > w * 14 {
        r.push((0, 0, w, w.min(h)));
        r.push((0, h - w.min(h), w, w.min(h)));
    }
    r
}

/// 3x3 grid of overlapping blocks (~50% overlap: block size = half width/height, step = 1/4).
pub fn tiles(w: usize, h: usize) -> Vec<(usize, usize, usize, usize)> {
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let bw = w.div_ceil(2).min(w);
    let bh = h.div_ceil(2).min(h);
    let xs = [0, (w / 4).min(w - bw), w - bw];
    let ys = [0, (h / 4).min(h - bh), h - bh];
    let mut out = Vec::with_capacity(9);
    for &y in &ys {
        for &x in &xs {
            out.push((x, y, bw, bh));
        }
    }
    out
}

/// Grid of `cols x rows` overlapping blocks (~50% overlap) inside `(ox, oy, w, h)`.
pub fn tiles_in_region(
    ox: usize,
    oy: usize,
    w: usize,
    h: usize,
    cols: usize,
    rows: usize,
) -> Vec<(usize, usize, usize, usize)> {
    if w == 0 || h == 0 || cols == 0 || rows == 0 {
        return Vec::new();
    }
    let bw = (w * 2).div_ceil(cols + 1).min(w).max(1);
    let bh = (h * 2).div_ceil(rows + 1).min(h).max(1);
    let positions = |origin: usize, total: usize, block: usize, count: usize| -> Vec<usize> {
        if count <= 1 || total <= block {
            return vec![origin];
        }
        let max_off = total - block;
        (0..count).map(|i| origin + (max_off * i) / (count - 1)).collect()
    };
    let xs = positions(ox, w, bw, cols);
    let ys = positions(oy, h, bh, rows);
    let mut out = Vec::with_capacity(cols * rows);
    for &y in &ys {
        for &x in &xs {
            out.push((x, y, bw, bh));
        }
    }
    out
}

/// 4x4 grid of overlapping blocks (~50% overlap: block size = 2/5 width/height, step = 1/5)
/// used on large windows so small images fill enough of the 224 px model input.
pub fn tiles_4x4(w: usize, h: usize) -> Vec<(usize, usize, usize, usize)> {
    tiles_in_region(0, 0, w, h, 4, 4)
}

fn rects_overlap(a: (usize, usize, usize, usize), b: (usize, usize, usize, usize)) -> bool {
    let (ax1, ay1, ax2, ay2) = (a.0, a.1, a.0 + a.2, a.1 + a.3);
    let (bx1, by1, bx2, by2) = (b.0, b.1, b.0 + b.2, b.1 + b.3);
    ax1 < bx2 && bx1 < ax2 && ay1 < by2 && by1 < ay2
}

/// Merges strictly overlapping `(x, y, w, h)` blocks into bounding rectangles.
/// Edge-only touching blocks stay separate so distant detections do not span gaps.
pub fn merge_rects(rects: Vec<(usize, usize, usize, usize)>) -> Vec<(usize, usize, usize, usize)> {
    let mut out: Vec<(usize, usize, usize, usize)> = rects.into_iter().filter(|r| r.2 > 0 && r.3 > 0).collect();
    loop {
        let mut merged = false;
        'outer: for i in 0..out.len() {
            for j in (i + 1)..out.len() {
                if rects_overlap(out[i], out[j]) {
                    let b = out.remove(j);
                    let a = out[i];
                    let x1 = a.0.min(b.0);
                    let y1 = a.1.min(b.1);
                    let x2 = (a.0 + a.2).max(b.0 + b.2);
                    let y2 = (a.1 + a.3).max(b.1 + b.3);
                    out[i] = (x1, y1, x2 - x1, y2 - y1);
                    merged = true;
                    break 'outer;
                }
            }
        }
        if !merged {
            break;
        }
    }
    out
}

/// Converts capture-space `(x, y, w, h)` blocks to logical screen coordinates:
/// `screen = win.at + block * (win.size / capture_size)`.
pub fn to_screen_rects(
    blocks: &[(usize, usize, usize, usize)],
    win_x: i64,
    win_y: i64,
    win_w: i64,
    win_h: i64,
    cap_w: usize,
    cap_h: usize,
) -> Vec<ScreenRect> {
    if cap_w == 0 || cap_h == 0 || win_w <= 0 || win_h <= 0 {
        return Vec::new();
    }
    let sx = win_w as f64 / cap_w as f64;
    let sy = win_h as f64 / cap_h as f64;
    blocks
        .iter()
        .map(|&(bx, by, bw, bh)| {
            let x1 = (win_x as f64 + bx as f64 * sx).round() as i32;
            let y1 = (win_y as f64 + by as f64 * sy).round() as i32;
            let x2 = (win_x as f64 + (bx + bw) as f64 * sx).round() as i32;
            let y2 = (win_y as f64 + (by + bh) as f64 * sy).round() as i32;
            ScreenRect {
                x: x1,
                y: y1,
                w: (x2 - x1).max(1),
                h: (y2 - y1).max(1),
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CensorDecision {
    Cover,
    Censor(Vec<ScreenRect>),
    /// Fallback in censor mode when localization fails or boxes cover >85% of the window:
    /// covers only the window area (click-through) with an exit hint.
    CensorWindow(ScreenRect),
}

#[derive(Debug, Clone, PartialEq)]
pub struct FrameAnalysis {
    pub nsfw: bool,
    pub coarse_nsfw: bool,
    pub worst: Option<[f32; 5]>,
    pub decision: Option<CensorDecision>,
    pub local_blocks: Vec<(usize, usize, usize, usize)>,
}

/// Threshold for fine-grid blocks (`3x3` / `4x4`): same criterion as coarse + 0.05.
pub fn is_fine_nsfw_with(p: &[f32; 5], thresholds: NsfwThresholds) -> bool {
    nsfw_net::is_nsfw_with(p, thresholds, true)
}

/// Threshold for fine-grid blocks (`3x3` / `4x4`): same criterion as coarse + 0.05.
pub fn is_fine_nsfw(p: &[f32; 5], sensitivity: Sensitivity) -> bool {
    is_fine_nsfw_with(p, sensitivity.thresholds())
}

#[inline]
fn rgb_at(rgb: &[u8], cap_w: usize, x: usize, y: usize) -> [u8; 3] {
    let i = (y * cap_w + x) * 3;
    [rgb[i], rgb[i + 1], rgb[i + 2]]
}

#[inline]
fn max_rgb_diff(a: [u8; 3], b: [u8; 3]) -> u8 {
    a[0].abs_diff(b[0])
        .max(a[1].abs_diff(b[1]))
        .max(a[2].abs_diff(b[2]))
}

#[inline]
fn second_diff(a: [u8; 3], mid: [u8; 3], b: [u8; 3]) -> u8 {
    let d0 = (a[0] as i16 + b[0] as i16 - 2 * mid[0] as i16).abs() / 2;
    let d1 = (a[1] as i16 + b[1] as i16 - 2 * mid[1] as i16).abs() / 2;
    let d2 = (a[2] as i16 + b[2] as i16 - 2 * mid[2] as i16).abs() / 2;
    d0.max(d1).max(d2).min(255) as u8
}

#[inline]
fn line_px(rgb: &[u8], cap_w: usize, fixed: usize, t: usize, is_col: bool) -> [u8; 3] {
    if is_col {
        rgb_at(rgb, cap_w, fixed, t)
    } else {
        rgb_at(rgb, cap_w, t, fixed)
    }
}

/// Counts pixels along `fixed` in `[span_start, span_end)` that exhibit local texture/curvature
/// (`d_along1 >= 5 || d2 >= 3`), plus optional `d_perp1 >= 5` into `dir` when `include_perp` is true.
fn line_texture_stats(
    rgb: &[u8],
    cap_w: usize,
    cap_h: usize,
    fixed: usize,
    dir: isize,
    span_start: usize,
    span_end: usize,
    is_col: bool,
    include_perp: bool,
) -> (usize, usize) {
    if span_start >= span_end {
        return (0, 0);
    }
    let fixed_limit = if is_col { cap_w } else { cap_h };
    let out1 = if include_perp {
        let c = fixed as isize + dir;
        (c >= 0 && (c as usize) < fixed_limit).then_some(c as usize)
    } else {
        None
    };
    let total = span_end - span_start;
    let mut textured = 0usize;
    for t in span_start..span_end {
        let p = line_px(rgb, cap_w, fixed, t, is_col);
        let t_up1 = t.saturating_sub(1).max(span_start);
        let t_dn1 = (t + 1).min(span_end - 1);
        let t_up2 = t.saturating_sub(2).max(span_start);
        let t_dn2 = (t + 2).min(span_end - 1);
        let d_along1 = max_rgb_diff(p, line_px(rgb, cap_w, fixed, t_up1, is_col))
            .max(max_rgb_diff(p, line_px(rgb, cap_w, fixed, t_dn1, is_col)));
        let d2 = second_diff(
            line_px(rgb, cap_w, fixed, t_up2, is_col),
            p,
            line_px(rgb, cap_w, fixed, t_dn2, is_col),
        );
        let d_out1 = out1.map_or(0, |f| max_rgb_diff(p, line_px(rgb, cap_w, f, t, is_col)));
        if d_along1 >= 5 || d2 >= 3 || d_out1 >= 5 {
            textured += 1;
        }
    }
    (textured, total)
}

/// True when the zone just beyond `fixed` (`fixed + dir .. fixed + 6*dir`) is smooth
/// (uniform or smooth linear UI gradient with negligible texture/curvature).
fn outside_is_smooth_background(
    rgb: &[u8],
    cap_w: usize,
    cap_h: usize,
    fixed: usize,
    dir: isize,
    span_start: usize,
    span_end: usize,
    is_col: bool,
) -> bool {
    let fixed_limit = if is_col { cap_w } else { cap_h };
    let mut checked = 0usize;
    let mut smooth_lines = 0usize;
    for step in 1..=6isize {
        let c = fixed as isize + dir * step;
        if c < 0 || (c as usize) >= fixed_limit {
            break;
        }
        checked += 1;
        let (textured, total) =
            line_texture_stats(rgb, cap_w, cap_h, c as usize, dir, span_start, span_end, is_col, true);
        if total == 0 || textured * 100 < total * 8 {
            smooth_lines += 1;
        }
        // If the immediate 2 lines beyond a sharp border are smooth margin, stop before bridging a small UI gap.
        if step == 2 && smooth_lines == 2 {
            return true;
        }
    }
    checked > 0 && smooth_lines * 2 >= checked
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineStatus {
    Inside,
    Outside,
    BorderStop,
}

/// Evaluates whether frontier row/column line `fixed` spanning `[span_start, span_end)` is
/// inside an image, outside in uniform background, or crossing a border into smooth background.
fn classify_frontier_line(
    rgb: &[u8],
    cap_w: usize,
    cap_h: usize,
    fixed: usize,
    dir: isize,
    span_start: usize,
    span_end: usize,
    is_col: bool,
) -> LineStatus {
    if span_start >= span_end {
        return LineStatus::Outside;
    }
    let fixed_limit = if is_col { cap_w } else { cap_h };
    let px = |f: usize, t: usize| line_px(rgb, cap_w, f, t, is_col);
    let out_coord = |step: isize| -> Option<usize> {
        let c = fixed as isize + dir * step;
        (c >= 0 && (c as usize) < fixed_limit).then_some(c as usize)
    };
    let out1 = out_coord(1);
    let out3 = out_coord(3);
    let out6 = out_coord(6);
    let in1 = out_coord(-1);
    let in6 = out_coord(-6);
    let border = if dir > 0 { fixed_limit - 1 } else { 0 };

    let total = span_end - span_start;
    let mut active = 0usize;
    let mut along_textured = 0usize;
    let mut along_grad = 0usize;
    let mut smooth_out_count = 0usize;
    let mut textured = 0usize;
    let mut cross_edge = 0usize;
    let mut flat_along = 0usize;
    let mut photo_run = 0usize;
    let mut max_photo_run = 0usize;
    let mut line_pulses = 0usize;
    let mut in_pulse = false;
    let mut enter_t = 0usize;
    let mut enter_px = [0u8; 3];
    for t in span_start..span_end {
        let p = px(fixed, t);
        let t_up1 = t.saturating_sub(1).max(span_start);
        let t_dn1 = (t + 1).min(span_end - 1);
        let t_up2 = t.saturating_sub(2).max(span_start);
        let t_dn2 = (t + 2).min(span_end - 1);
        let t_up4 = t.saturating_sub(4).max(span_start);
        let t_up12 = t.saturating_sub(12).max(span_start);
        let t_dn12 = (t + 12).min(span_end - 1);

        let d_prev = if t > span_start { max_rgb_diff(p, px(fixed, t_up1)) } else { 0 };
        let d_prev4 = if t >= span_start + 4 { max_rgb_diff(p, px(fixed, t_up4)) } else { d_prev };
        if d_prev <= 1 {
            flat_along += 1;
            if d_prev == 0 && d_prev4 <= 1 {
                photo_run = 0;
            }
        } else if d_prev <= 24 {
            photo_run += 1;
            if photo_run > max_photo_run {
                max_photo_run = photo_run;
            }
        } else {
            photo_run = 0;
        }
        if in_pulse {
            if t - enter_t > 7 {
                in_pulse = false;
            } else if max_rgb_diff(p, enter_px) <= 20 {
                line_pulses += 1;
                in_pulse = false;
            }
        }
        if !in_pulse && d_prev >= 25 && t > span_start {
            in_pulse = true;
            enter_t = t;
            enter_px = px(fixed, t_up1);
        }

        let d_along1 = max_rgb_diff(p, px(fixed, t_up1)).max(max_rgb_diff(p, px(fixed, t_dn1)));
        let d2 = second_diff(px(fixed, t_up2), p, px(fixed, t_dn2));
        let d_along12 = max_rgb_diff(p, px(fixed, t_up12)).max(max_rgb_diff(p, px(fixed, t_dn12)));
        let d_out1 = out1.map_or(0, |f| max_rgb_diff(p, px(f, t)));
        let smooth_out = match (out3, out6) {
            (Some(f3), Some(f6)) => max_rgb_diff(p, px(f3, t)) >= 1 && max_rgb_diff(p, px(f6, t)) >= 3,
            _ => {
                // Within 6 px of the window boundary, check gradient toward the boundary (or inward at the boundary).
                max_rgb_diff(p, px(border, t)) >= 1
                    || (out1.is_none() && in6.is_some_and(|f| max_rgb_diff(p, px(f, t)) >= 3))
            }
        };

        if d_along1 >= 3 {
            along_textured += 1;
        }
        if d_along12 >= 6 {
            along_grad += 1;
        }
        if smooth_out && d_out1 < 25 {
            smooth_out_count += 1;
        }
        if d_along1 >= 5 || d2 >= 3 || d_out1 >= 5 {
            textured += 1;
        }
        if let Some(fi) = in1 {
            if max_rgb_diff(p, px(fi, t)) >= 6 {
                cross_edge += 1;
            }
        }
        if d_along1 >= 6 || d_along12 >= 5 || d_out1 >= 5 || smooth_out {
            active += 1;
        }
    }

    // If we just stepped across a border into a smooth gradient/uniform UI background, stop immediately
    // (must run before flat-UI Outside checks so we don't probe past the border into a background gradient).
    let crossed_border = total >= 4 && cross_edge * 100 >= total * 15 && cross_edge >= 4;
    if crossed_border
        && textured * 100 < total * 12
        && outside_is_smooth_background(rgb, cap_w, cap_h, fixed, dir, span_start, span_end, is_col)
    {
        return LineStatus::BorderStop;
    }

    // Do not expand an image box outward across flat UI + narrow text stroke lines,
    // or across completely flat gap columns adjacent to sharp text strokes.
    if total >= 16
        && ((along_textured == 0
            && along_grad * 100 < total * 10
            && smooth_out_count * 100 < total * 10)
            || (max_photo_run < 10
                && ((line_pulses >= 2 && flat_along * 100 >= total * 30)
                    || (line_pulses >= 1 && flat_along * 100 >= total * 70))))
    {
        return LineStatus::Outside;
    }

    let is_inside = if total < 4 {
        active == total
    } else {
        active * 100 >= total * 10 && active >= 4
    };
    if is_inside {
        LineStatus::Inside
    } else {
        LineStatus::Outside
    }
}

fn expand_edge(
    rgb: &[u8],
    cap_w: usize,
    cap_h: usize,
    edge: usize,
    dir: isize,
    span_start: usize,
    span_end: usize,
    is_col: bool,
) -> usize {
    const STOP_RUN: usize = 5;
    let limit = if is_col { cap_w } else { cap_h };
    let mut best = edge;
    let mut inactive_run = 0usize;

    if dir > 0 {
        for pos in edge..limit {
            match classify_frontier_line(rgb, cap_w, cap_h, pos, 1, span_start, span_end, is_col) {
                LineStatus::Inside => {
                    best = pos + 1;
                    inactive_run = 0;
                }
                LineStatus::BorderStop => break,
                LineStatus::Outside => {
                    inactive_run += 1;
                    if inactive_run >= STOP_RUN {
                        break;
                    }
                }
            }
        }
    } else {
        let mut pos = edge;
        while pos > 0 {
            pos -= 1;
            match classify_frontier_line(rgb, cap_w, cap_h, pos, -1, span_start, span_end, is_col) {
                LineStatus::Inside => {
                    best = pos;
                    inactive_run = 0;
                }
                LineStatus::BorderStop => break,
                LineStatus::Outside => {
                    inactive_run += 1;
                    if inactive_run >= STOP_RUN {
                        break;
                    }
                }
            }
        }
    }
    best
}

/// Trims pure uniform or smooth-gradient UI margins from the outer edges of `rect`
/// when a coarse/fine tile is larger than the embedded positive image.
fn trim_outer_background_margins(
    rgb: &[u8],
    cap_w: usize,
    cap_h: usize,
    x1: usize,
    y1: usize,
    x2: usize,
    y2: usize,
) -> (usize, usize, usize, usize) {
    const MIN_DIM: usize = 24;
    let (mut nx1, mut ny1, mut nx2, mut ny2) = (x1, y1, x2, y2);

    let line_is_content = |fixed: usize, span_start: usize, span_end: usize, is_col: bool, dir: isize| -> bool {
        let (textured, total) =
            line_texture_stats(rgb, cap_w, cap_h, fixed, dir, span_start, span_end, is_col, false);
        let hit_tex = if total < 4 { textured > 0 } else { textured >= 3 };
        if hit_tex {
            return true;
        }
        // Also stop if stepping inward crosses a sharp rectangular boundary edge against the outside background.
        let prev = fixed as isize - dir;
        let limit = if is_col { cap_w } else { cap_h } as isize;
        if prev >= 0 && prev < limit && span_start < span_end {
            let p_coord = prev as usize;
            let mut jumps = 0usize;
            for t in span_start..span_end {
                if max_rgb_diff(
                    line_px(rgb, cap_w, fixed, t, is_col),
                    line_px(rgb, cap_w, p_coord, t, is_col),
                ) >= 8
                {
                    jumps += 1;
                }
            }
            if total >= 4 && jumps * 100 >= total * 15 && jumps >= 4 {
                return true;
            }
        }
        false
    };

    // Trim top
    while ny2.saturating_sub(ny1) > MIN_DIM && !line_is_content(ny1, nx1, nx2, false, 1) {
        ny1 += 1;
    }
    // Trim bottom
    while ny2.saturating_sub(ny1) > MIN_DIM && !line_is_content(ny2 - 1, nx1, nx2, false, -1) {
        ny2 -= 1;
    }
    // Trim left
    while nx2.saturating_sub(nx1) > MIN_DIM && !line_is_content(nx1, ny1, ny2, true, 1) {
        nx1 += 1;
    }
    // Trim right
    while nx2.saturating_sub(nx1) > MIN_DIM && !line_is_content(nx2 - 1, ny1, ny2, true, -1) {
        nx2 -= 1;
    }

    if nx2.saturating_sub(nx1) < MIN_DIM || ny2.saturating_sub(ny1) < MIN_DIM {
        (x1, y1, x2, y2)
    } else {
        (nx1, ny1, nx2, ny2)
    }
}

/// Fits a capture-space `(x, y, w, h)` tile to the actual image bounds inside the capture:
/// trims outer smooth/uniform background margins (if the tile overshoots the image) and
/// expands remaining edges outward to the image borders (stopping at smooth/gradient backgrounds).
pub fn fit_box_to_image_edges(
    rgb: &[u8],
    cap_w: usize,
    cap_h: usize,
    rect: (usize, usize, usize, usize),
) -> (usize, usize, usize, usize) {
    if cap_w == 0 || cap_h == 0 || rgb.len() < cap_w * cap_h * 3 || rect.2 == 0 || rect.3 == 0 {
        return rect;
    }
    let x1 = rect.0.min(cap_w);
    let y1 = rect.1.min(cap_h);
    let x2 = (rect.0 + rect.2).min(cap_w);
    let y2 = (rect.1 + rect.3).min(cap_h);
    if x1 >= x2 || y1 >= y2 {
        return rect;
    }
    let (tx1, ty1, tx2, ty2) = trim_outer_background_margins(rgb, cap_w, cap_h, x1, y1, x2, y2);
    expand_box_to_image_edges(rgb, cap_w, cap_h, (tx1, ty1, tx2 - tx1, ty2 - ty1))
}

/// Expands a capture-space `(x, y, w, h)` box outward until its edges hit uniform or smooth-gradient UI
/// background, clamped to `(0, 0, cap_w, cap_h)`.
pub fn expand_box_to_image_edges(
    rgb: &[u8],
    cap_w: usize,
    cap_h: usize,
    rect: (usize, usize, usize, usize),
) -> (usize, usize, usize, usize) {
    if cap_w == 0 || cap_h == 0 || rgb.len() < cap_w * cap_h * 3 || rect.2 == 0 || rect.3 == 0 {
        return rect;
    }
    let mut x1 = rect.0.min(cap_w);
    let mut y1 = rect.1.min(cap_h);
    let mut x2 = (rect.0 + rect.2).min(cap_w);
    let mut y2 = (rect.1 + rect.3).min(cap_h);
    if x1 >= x2 || y1 >= y2 {
        return rect;
    }
    for _ in 0..2 {
        x1 = expand_edge(rgb, cap_w, cap_h, x1, -1, y1, y2, true);
        x2 = expand_edge(rgb, cap_w, cap_h, x2, 1, y1, y2, true);
        y1 = expand_edge(rgb, cap_w, cap_h, y1, -1, x1, x2, false);
        y2 = expand_edge(rgb, cap_w, cap_h, y2, 1, x1, x2, false);
    }
    (x1, y1, x2 - x1, y2 - y1)
}

/// Fallback dilation when edge expansion cannot use pixel data: dilates each positive
/// block by `(pad_x, pad_y)` on every side, clamped to `[0, cap_w) x [0, cap_h)`.
pub fn dilate_blocks(
    blocks: &[(usize, usize, usize, usize)],
    pad_x: usize,
    pad_y: usize,
    cap_w: usize,
    cap_h: usize,
) -> Vec<(usize, usize, usize, usize)> {
    blocks
        .iter()
        .filter(|r| r.2 > 0 && r.3 > 0)
        .map(|&(x, y, w, h)| {
            let x1 = x.saturating_sub(pad_x);
            let y1 = y.saturating_sub(pad_y);
            let x2 = (x + w + pad_x).min(cap_w);
            let y2 = (y + h + pad_y).min(cap_h);
            (x1, y1, x2.saturating_sub(x1), y2.saturating_sub(y1))
        })
        .collect()
}

pub const WINDOW_TITLEBAR_INSET: i32 = 40;
pub const WINDOW_BORDER_INSET: i32 = 4;

pub fn window_screen_rect(win_x: i64, win_y: i64, win_w: i64, win_h: i64) -> Option<ScreenRect> {
    (win_w > 0 && win_h > 0).then_some(ScreenRect {
        x: win_x as i32,
        y: win_y as i32,
        w: win_w as i32,
        h: win_h as i32,
    })
}

/// Safe content area inside a window: keeps the title bar / tab bar at the top, window borders,
/// and any monitor panel/taskbar `workarea` uncovered so the user can always orient themselves.
pub fn window_content_rect_with_workarea(
    win_x: i64,
    win_y: i64,
    win_w: i64,
    win_h: i64,
    workarea: Option<ScreenRect>,
) -> Option<ScreenRect> {
    let mut r = window_screen_rect(win_x, win_y, win_w, win_h)?;
    if let Some(wa) = workarea {
        let x0 = r.x.max(wa.x);
        let y0 = r.y.max(wa.y);
        let x1 = (r.x + r.w).min(wa.x + wa.w);
        let y1 = (r.y + r.h).min(wa.y + wa.h);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        r = ScreenRect {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        };
    }
    let border = if r.w >= 80 && r.h >= 80 { WINDOW_BORDER_INSET } else { 0 };
    let top = if r.h >= 160 {
        WINDOW_TITLEBAR_INSET
    } else {
        (r.h / 5).max(border)
    };
    let x0 = r.x + border;
    let y0 = r.y + top;
    let x1 = r.x + r.w - border;
    let y1 = r.y + r.h - border;
    if x1 <= x0 || y1 <= y0 {
        Some(r)
    } else {
        Some(ScreenRect {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        })
    }
}

pub fn window_content_rect(win_x: i64, win_y: i64, win_w: i64, win_h: i64) -> Option<ScreenRect> {
    window_content_rect_with_workarea(win_x, win_y, win_w, win_h, None)
}

/// Clamps screen-space censor boxes strictly inside `bounds`.
pub fn clamp_rects_to_bounds(rects: Vec<ScreenRect>, bounds: Option<ScreenRect>) -> Vec<ScreenRect> {
    let Some(b) = bounds else {
        return rects;
    };
    rects
        .into_iter()
        .filter_map(|r| {
            let x0 = r.x.max(b.x);
            let y0 = r.y.max(b.y);
            let x1 = (r.x + r.w).min(b.x + b.w);
            let y1 = (r.y + r.h).min(b.y + b.h);
            (x1 > x0 && y1 > y0).then_some(ScreenRect {
                x: x0,
                y: y0,
                w: x1 - x0,
                h: y1 - y0,
            })
        })
        .collect()
}

pub fn covers_over_85_percent(
    blocks: &[(usize, usize, usize, usize)],
    cap_w: usize,
    cap_h: usize,
) -> bool {
    let total = (cap_w as u128) * (cap_h as u128);
    if total == 0 || blocks.is_empty() {
        return false;
    }
    let merged = merge_rects(blocks.to_vec());
    let covered: u128 = merged
        .iter()
        .map(|&(x, y, w, h)| {
            let cw = w.min(cap_w.saturating_sub(x));
            let ch = h.min(cap_h.saturating_sub(y));
            (cw as u128) * (ch as u128)
        })
        .sum();
    covered * 100 >= total * 85
}

fn region_score(p: &[f32; 5]) -> f32 {
    p[1] + p[3] + p[4]
}

fn refined_tiles_for_region(rx: usize, ry: usize, rw: usize, rh: usize) -> Vec<(usize, usize, usize, usize)> {
    let (cols, rows) = if rw * 10 > rh * 13 {
        (7, 5)
    } else if rh * 10 > rw * 13 {
        (5, 7)
    } else {
        (5, 5)
    };
    tiles_in_region(rx, ry, rw, rh, cols, rows)
}

/// Multi-scale detection + localization:
/// 1) Checks coarse `regions` (whole window + halves) using the base `thresholds`
///    (or grayscale thresholds when a region in `capture_rgb` is a true grayscale photo).
/// 2) Checks the fine grid (`4x4` for large windows, `3x3` otherwise) using [`is_fine_nsfw_with`] (+0.05).
/// 3) In censor mode (`want_censor_boxes`), if coarse was positive with no fine hits, refines inside
///    the positive coarse region using a finer sliding grid (base thresholds) before ever falling
///    back to `CensorWindow` (>= 85% coverage or unlocalizable).
/// 4) When `capture_rgb` is available, fits each positive block to the image edges in the capture
///    before merging (guarding against expansion into surrounding UI text) and clamps strictly inside
///    the window content area. Never returns `CensorDecision::Cover`.
#[allow(clippy::too_many_arguments)]
pub fn analyze_frame_with_capture<F>(
    win_x: i64,
    win_y: i64,
    win_w: i64,
    win_h: i64,
    cap_w: usize,
    cap_h: usize,
    want_censor_boxes: bool,
    thresholds: NsfwThresholds,
    capture_rgb: Option<&[u8]>,
    mut classify_region: F,
) -> FrameAnalysis
where
    F: FnMut(usize, usize, usize, usize) -> Option<[f32; 5]>,
{
    let has_pixels = capture_rgb.is_some_and(|rgb| cap_w > 0 && cap_h > 0 && rgb.len() >= cap_w * cap_h * 3);
    let thresholds_for_region = |rx: usize, ry: usize, rw: usize, rh: usize| -> NsfwThresholds {
        if has_pixels {
            if let Some(rgb) = capture_rgb {
                if region_is_low_saturation(rgb, cap_w, rx, ry, rw, rh) {
                    return stricter_thresholds_for_low_saturation(thresholds);
                }
            }
        }
        thresholds
    };

    let mut worst: Option<[f32; 5]> = None;
    let mut cache: std::collections::HashMap<(usize, usize, usize, usize), Option<[f32; 5]>> =
        std::collections::HashMap::new();
    let mut classify_once = |rx: usize, ry: usize, rw: usize, rh: usize| -> Option<[f32; 5]> {
        if let Some(&cached) = cache.get(&(rx, ry, rw, rh)) {
            return cached;
        }
        let res = classify_region(rx, ry, rw, rh);
        if let Some(p) = res {
            if worst.is_none_or(|w| region_score(&p) > region_score(&w)) {
                worst = Some(p);
            }
        }
        cache.insert((rx, ry, rw, rh), res);
        res
    };

    let coarse_list = regions(cap_w, cap_h);
    let mut coarse_positive = false;
    let mut coarse_hits = Vec::new();
    for &(rx, ry, rw, rh) in &coarse_list {
        if let Some(p) = classify_once(rx, ry, rw, rh) {
            let t = thresholds_for_region(rx, ry, rw, rh);
            if nsfw_net::is_nsfw_with(&p, t, false) {
                coarse_positive = true;
                coarse_hits.push((rx, ry, rw, rh));
                break;
            }
        }
    }

    if coarse_positive && !want_censor_boxes {
        return FrameAnalysis {
            nsfw: true,
            coarse_nsfw: true,
            worst,
            decision: Some(CensorDecision::Cover),
            local_blocks: Vec::new(),
        };
    }

    let use_4x4 = win_w.max(win_h) > 640 || cap_w.max(cap_h) > 640;
    let fine_grid = if use_4x4 { tiles_4x4(cap_w, cap_h) } else { tiles(cap_w, cap_h) };
    let mut hits = Vec::new();
    let mut base_fine_hits = Vec::new();
    for (tx, ty, tw, th) in fine_grid {
        if let Some(p) = classify_once(tx, ty, tw, th) {
            let t = thresholds_for_region(tx, ty, tw, th);
            if is_fine_nsfw_with(&p, t) {
                hits.push((tx, ty, tw, th));
                if !want_censor_boxes {
                    return FrameAnalysis {
                        nsfw: true,
                        coarse_nsfw: false,
                        worst,
                        decision: Some(CensorDecision::Cover),
                        local_blocks: vec![(tx, ty, tw, th)],
                    };
                }
            } else if nsfw_net::is_nsfw_with(&p, t, false) {
                base_fine_hits.push((tx, ty, tw, th));
            }
        }
    }

    if !coarse_positive && hits.is_empty() {
        return FrameAnalysis {
            nsfw: false,
            coarse_nsfw: false,
            worst,
            decision: None,
            local_blocks: Vec::new(),
        };
    }

    if !want_censor_boxes {
        return FrameAnalysis {
            nsfw: true,
            coarse_nsfw: coarse_positive,
            worst,
            decision: Some(CensorDecision::Cover),
            local_blocks: Vec::new(),
        };
    }

    if hits.is_empty() && use_4x4 {
        for (tx, ty, tw, th) in tiles(cap_w, cap_h) {
            if let Some(p) = classify_once(tx, ty, tw, th) {
                let t = thresholds_for_region(tx, ty, tw, th);
                if is_fine_nsfw_with(&p, t) {
                    hits.push((tx, ty, tw, th));
                } else if nsfw_net::is_nsfw_with(&p, t, false) {
                    base_fine_hits.push((tx, ty, tw, th));
                }
            }
        }
    }

    // Refinement: when coarse is positive but no fine block hit (+0.05), localize inside the
    // positive coarse region via a finer overlapping grid before ever falling back to CensorWindow.
    if hits.is_empty() && coarse_positive {
        let mut search_regions = Vec::new();
        if coarse_list.len() > 1 {
            for &(rx, ry, rw, rh) in &coarse_list[1..] {
                if let Some(p) = classify_once(rx, ry, rw, rh) {
                    let t = thresholds_for_region(rx, ry, rw, rh);
                    if nsfw_net::is_nsfw_with(&p, t, false) {
                        search_regions.push((rx, ry, rw, rh));
                    }
                }
            }
        }
        if search_regions.is_empty() {
            search_regions = coarse_hits;
        }
        for (sx, sy, sw, sh) in search_regions {
            for (rx, ry, rw, rh) in refined_tiles_for_region(sx, sy, sw, sh) {
                if let Some(p) = classify_once(rx, ry, rw, rh) {
                    let t = thresholds_for_region(rx, ry, rw, rh);
                    if nsfw_net::is_nsfw_with(&p, t, false) {
                        hits.push((rx, ry, rw, rh));
                    }
                }
            }
        }
        if hits.is_empty() {
            hits = base_fine_hits;
        }
    }

    let win_content = window_content_rect(win_x, win_y, win_w, win_h);
    if hits.is_empty() {
        return FrameAnalysis {
            nsfw: true,
            coarse_nsfw: coarse_positive,
            worst,
            decision: win_content.map(CensorDecision::CensorWindow),
            local_blocks: Vec::new(),
        };
    }

    let raw_over_85 = covers_over_85_percent(&hits, cap_w, cap_h);
    if let Some(rgb) = capture_rgb {
        if rgb.len() >= cap_w * cap_h * 3 {
            let fitted: Vec<(usize, usize, usize, usize)> = hits
                .iter()
                .map(|&r| fit_box_to_image_edges(rgb, cap_w, cap_h, r))
                .collect();
            if raw_over_85 || !covers_over_85_percent(&fitted, cap_w, cap_h) {
                hits = fitted;
            }
        } else if let Some(&first) = hits.first() {
            hits = dilate_blocks(&hits, first.2, first.3, cap_w, cap_h);
        }
    }

    let merged = merge_rects(hits);
    if covers_over_85_percent(&merged, cap_w, cap_h) {
        return FrameAnalysis {
            nsfw: true,
            coarse_nsfw: coarse_positive,
            worst,
            decision: win_content.map(CensorDecision::CensorWindow),
            local_blocks: merged,
        };
    }

    let screen = clamp_rects_to_bounds(
        to_screen_rects(&merged, win_x, win_y, win_w, win_h, cap_w, cap_h),
        win_content,
    );
    if screen.is_empty() {
        FrameAnalysis {
            nsfw: true,
            coarse_nsfw: coarse_positive,
            worst,
            decision: win_content.map(CensorDecision::CensorWindow),
            local_blocks: merged,
        }
    } else {
        FrameAnalysis {
            nsfw: true,
            coarse_nsfw: coarse_positive,
            worst,
            decision: Some(CensorDecision::Censor(screen)),
            local_blocks: merged,
        }
    }
}

/// Multi-scale detection + localization without capture pixel data (used by unit tests).
#[allow(clippy::too_many_arguments)]
pub fn analyze_frame_with<F>(
    win_x: i64,
    win_y: i64,
    win_w: i64,
    win_h: i64,
    cap_w: usize,
    cap_h: usize,
    want_censor_boxes: bool,
    sensitivity: Sensitivity,
    classify_region: F,
) -> FrameAnalysis
where
    F: FnMut(usize, usize, usize, usize) -> Option<[f32; 5]>,
{
    analyze_frame_with_capture(
        win_x,
        win_y,
        win_w,
        win_h,
        cap_w,
        cap_h,
        want_censor_boxes,
        sensitivity.thresholds(),
        None,
        classify_region,
    )
}

fn normalize_rect(r: (usize, usize, usize, usize), cap_w: usize, cap_h: usize) -> (usize, usize, usize, usize) {
    if cap_w == 0 || cap_h == 0 {
        return (0, 0, 0, 0);
    }
    let scale = 10_000usize;
    let x1 = (r.0 * scale) / cap_w;
    let y1 = (r.1 * scale) / cap_h;
    let x2 = (((r.0 + r.2) * scale).div_ceil(cap_w)).max(x1 + 1);
    let y2 = (((r.1 + r.3) * scale).div_ceil(cap_h)).max(y1 + 1);
    (x1, y1, x2 - x1, y2 - y1)
}

/// Confirms a detection across 2 consecutive scans of the same window.
/// - Both scans must be positive (`nsfw`).
/// - Unless both scans hit at the coarse whole/half-window level, fine-grid hits must
///   overlap in the same normalized position across both scans.
/// - In censor mode (`want_censor_boxes`), never returns `CensorDecision::Cover`.
pub fn confirm_two_scans(
    first: &FrameAnalysis,
    first_cap: (usize, usize),
    second: &FrameAnalysis,
    second_win: (i64, i64, i64, i64),
    second_cap: (usize, usize),
    want_censor_boxes: bool,
) -> Option<FrameAnalysis> {
    if !first.nsfw || !second.nsfw {
        return None;
    }
    let first_norm: Vec<(usize, usize, usize, usize)> = first
        .local_blocks
        .iter()
        .map(|&r| normalize_rect(r, first_cap.0, first_cap.1))
        .collect();
    let matching_blocks: Vec<(usize, usize, usize, usize)> = second
        .local_blocks
        .iter()
        .copied()
        .filter(|&b| {
            let nb = normalize_rect(b, second_cap.0, second_cap.1);
            first_norm.iter().any(|&fa| rects_overlap(fa, nb))
        })
        .collect();

    let coarse_confirmed = first.coarse_nsfw && second.coarse_nsfw;
    if !coarse_confirmed && matching_blocks.is_empty() {
        return None;
    }

    let worst = match (first.worst, second.worst) {
        (Some(a), Some(b)) => Some(if region_score(&b) >= region_score(&a) { b } else { a }),
        (a, b) => a.or(b),
    };

    if !want_censor_boxes {
        return Some(FrameAnalysis {
            nsfw: true,
            coarse_nsfw: coarse_confirmed,
            worst,
            decision: Some(CensorDecision::Cover),
            local_blocks: matching_blocks,
        });
    }

    let win_content = window_content_rect(second_win.0, second_win.1, second_win.2, second_win.3);
    let blocks = if !matching_blocks.is_empty() {
        matching_blocks
    } else if first.local_blocks.is_empty() {
        second.local_blocks.clone()
    } else {
        Vec::new()
    };

    if blocks.is_empty() {
        return Some(FrameAnalysis {
            nsfw: true,
            coarse_nsfw: coarse_confirmed,
            worst,
            decision: win_content.map(CensorDecision::CensorWindow),
            local_blocks: Vec::new(),
        });
    }

    let merged = merge_rects(blocks);
    if covers_over_85_percent(&merged, second_cap.0, second_cap.1) {
        return Some(FrameAnalysis {
            nsfw: true,
            coarse_nsfw: coarse_confirmed,
            worst,
            decision: win_content.map(CensorDecision::CensorWindow),
            local_blocks: merged,
        });
    }

    let screen = clamp_rects_to_bounds(
        to_screen_rects(
            &merged,
            second_win.0,
            second_win.1,
            second_win.2,
            second_win.3,
            second_cap.0,
            second_cap.1,
        ),
        win_content,
    );
    let decision = if screen.is_empty() {
        win_content.map(CensorDecision::CensorWindow)
    } else {
        Some(CensorDecision::Censor(screen))
    };
    Some(FrameAnalysis {
        nsfw: true,
        coarse_nsfw: coarse_confirmed,
        worst,
        decision,
        local_blocks: merged,
    })
}

/// Localizes +18 blocks on a 3x3 grid; falls back to `Cover` if no block is positive.
pub fn localize_with<F>(
    win_x: i64,
    win_y: i64,
    win_w: i64,
    win_h: i64,
    cap_w: usize,
    cap_h: usize,
    mut classify_tile: F,
) -> (CensorDecision, Vec<(usize, usize, usize, usize)>)
where
    F: FnMut(usize, usize, usize, usize) -> Option<[f32; 5]>,
{
    let hits: Vec<(usize, usize, usize, usize)> = tiles(cap_w, cap_h)
        .into_iter()
        .filter(|&(x, y, w, h)| classify_tile(x, y, w, h).is_some_and(|p| nsfw_net::is_nsfw(&p)))
        .collect();
    if hits.is_empty() {
        return (CensorDecision::Cover, Vec::new());
    }
    let merged = merge_rects(hits);
    let screen = to_screen_rects(&merged, win_x, win_y, win_w, win_h, cap_w, cap_h);
    if screen.is_empty() {
        (CensorDecision::Cover, Vec::new())
    } else {
        (CensorDecision::Censor(screen), merged)
    }
}

/// Minimum fraction of skin-toned pixels for colored (saturated) regions to run the model.
pub const MIN_SKIN_RATIO: f32 = 0.03;
/// Maximum average RGB chroma `max(r,g,b) - min(r,g,b)` to classify a region as achromatic / grayscale.
pub const LOW_SATURATION_MAX_CHROMA: f32 = 8.0;
/// Threshold margin added to each NSFW probability limit when evaluating low-saturation / grayscale regions.
pub const LOW_SATURATION_THRESHOLD_BOOST: f64 = 0.0;

#[inline]
pub fn is_skin_pixel(r: u8, g: u8, b: u8) -> bool {
    let (rf, gf, bf) = (r as f32, g as f32, b as f32);
    let y = 0.299 * rf + 0.587 * gf + 0.114 * bf;
    let cb = 128.0 - 0.168_736 * rf - 0.331_264 * gf + 0.5 * bf;
    let cr = 128.0 + 0.5 * rf - 0.418_688 * gf - 0.081_312 * bf;
    y > 40.0 && (77.0..=127.0).contains(&cb) && (133.0..=173.0).contains(&cr)
}

/// Fraction of skin-toned pixels (YCbCr skin rule).
pub fn skin_ratio(rgb: &[u8]) -> f32 {
    let px = rgb.len() / 3;
    if px == 0 {
        return 0.0;
    }
    let step = (px / 20_000).max(1); // sample big crops
    let (mut skin, mut seen) = (0usize, 0usize);
    let mut i = 0;
    while i < px {
        let base = i * 3;
        if is_skin_pixel(rgb[base], rgb[base + 1], rgb[base + 2]) {
            skin += 1;
        }
        seen += 1;
        i += step;
    }
    skin as f32 / seen as f32
}

#[inline]
fn rgb_lum(r: u8, g: u8, b: u8) -> i32 {
    ((77 * r as i32) + (150 * g as i32) + (29 * b as i32)) >> 8
}

/// Average RGB chroma `max(r,g,b) - min(r,g,b)` inside sub-rectangle `(rx, ry, rw, rh)`.
pub fn region_mean_chroma(rgb: &[u8], cap_w: usize, rx: usize, ry: usize, rw: usize, rh: usize) -> f32 {
    if cap_w == 0 || rw == 0 || rh == 0 || rgb.len() < ((ry + rh - 1) * cap_w + rx + rw) * 3 {
        return 255.0;
    }
    let step_y = (rh / 48).max(1);
    let step_x = (rw / 48).max(1);
    let mut sum = 0u64;
    let mut count = 0u64;
    for y in (ry..ry + rh).step_by(step_y) {
        for x in (rx..rx + rw).step_by(step_x) {
            let i = (y * cap_w + x) * 3;
            let (r, g, b) = (rgb[i], rgb[i + 1], rgb[i + 2]);
            let c = r.max(g).max(b) - r.min(g).min(b);
            sum += c as u64;
            count += 1;
        }
    }
    if count == 0 {
        255.0
    } else {
        sum as f32 / count as f32
    }
}

/// True only when sub-rectangle `(rx, ry, rw, rh)` is genuinely achromatic AND shows photographic
/// tonal range + continuous shading (rejecting dark themes, colored dark UIs, and flat gray cards).
pub fn region_is_low_saturation(rgb: &[u8], cap_w: usize, rx: usize, ry: usize, rw: usize, rh: usize) -> bool {
    if cap_w == 0 || rw < 8 || rh < 8 || rgb.len() < ((ry + rh - 1) * cap_w + rx + rw) * 3 {
        return false;
    }
    let step_y = (rh / 48).max(1);
    let step_x = (rw / 48).max(1);
    let mut chroma_sum = 0u64;
    let mut achromatic = 0u64;
    let mut count = 0u64;
    let mut lum_hist = [0u32; 256];

    for y in (ry..ry + rh).step_by(step_y) {
        for x in (rx..rx + rw).step_by(step_x) {
            let i = (y * cap_w + x) * 3;
            let (r, g, b) = (rgb[i], rgb[i + 1], rgb[i + 2]);
            let c = r.max(g).max(b) - r.min(g).min(b);
            chroma_sum += c as u64;
            if c <= 10 {
                achromatic += 1;
            }
            let l = rgb_lum(r, g, b).clamp(0, 255) as usize;
            lum_hist[l] += 1;
            count += 1;
        }
    }
    if count == 0 {
        return false;
    }
    let mean_chroma = chroma_sum as f32 / count as f32;
    if mean_chroma > LOW_SATURATION_MAX_CHROMA || achromatic * 100 < count * 85 {
        return false;
    }

    let percentile = |pct: u64| -> i32 {
        let target = (count * pct) / 100;
        let mut acc = 0u64;
        for (val, &n) in lum_hist.iter().enumerate() {
            acc += n as u64;
            if acc >= target {
                return val as i32;
            }
        }
        255
    };
    let p10 = percentile(10);
    let p90 = percentile(90);
    if p90 < 65 || (p90 - p10) < 25 {
        return false;
    }

    // Require continuous photographic shading (not flat solid UI cards or sharp 1px strokes).
    let mut grad_seen = 0usize;
    let mut smooth_grad = 0usize;
    for y in (ry..ry + rh).step_by(step_y) {
        let mut x = rx + 4;
        while x < rx + rw {
            let p = rgb_at(rgb, cap_w, x, y);
            let p1 = rgb_at(rgb, cap_w, x - 1, y);
            let p2 = rgb_at(rgb, cap_w, x - 2, y);
            let p4 = rgb_at(rgb, cap_w, x - 4, y);
            let l = rgb_lum(p[0], p[1], p[2]);
            let l1 = rgb_lum(p1[0], p1[1], p1[2]);
            let l2 = rgb_lum(p2[0], p2[1], p2[2]);
            let l4 = rgb_lum(p4[0], p4[1], p4[2]);
            let d1 = (l - l1).abs();
            let d2 = (l - l2).abs();
            let d4 = (l - l4).abs();
            if d1 <= 12 && (d4 >= 3 || (d1 >= 2 && d2 >= 2)) {
                smooth_grad += 1;
            }
            grad_seen += 1;
            x += step_x;
        }
    }
    grad_seen > 0 && smooth_grad * 100 >= grad_seen * 12
}

pub fn is_low_saturation(rgb: &[u8]) -> bool {
    let px = rgb.len() / 3;
    if px == 0 {
        return false;
    }
    let step = (px / 4096).max(1);
    let mut sum = 0u64;
    let mut achromatic = 0u64;
    let mut count = 0u64;
    let mut lum_hist = [0u32; 256];
    let mut i = 0;
    while i < px {
        let base = i * 3;
        let (r, g, b) = (rgb[base], rgb[base + 1], rgb[base + 2]);
        let c = r.max(g).max(b) - r.min(g).min(b);
        sum += c as u64;
        if c <= 10 {
            achromatic += 1;
        }
        lum_hist[rgb_lum(r, g, b).clamp(0, 255) as usize] += 1;
        count += 1;
        i += step;
    }
    if count == 0 || (sum as f32 / count as f32) > LOW_SATURATION_MAX_CHROMA || achromatic * 100 < count * 85 {
        return false;
    }
    let percentile = |pct: u64| -> i32 {
        let target = (count * pct) / 100;
        let mut acc = 0u64;
        for (val, &n) in lum_hist.iter().enumerate() {
            acc += n as u64;
            if acc >= target {
                return val as i32;
            }
        }
        255
    };
    let p10 = percentile(10);
    let p90 = percentile(90);
    p90 >= 65 && (p90 - p10) >= 25
}

pub fn stricter_thresholds_for_low_saturation(t: NsfwThresholds) -> NsfwThresholds {
    NsfwThresholds {
        porn: t.porn + LOW_SATURATION_THRESHOLD_BOOST,
        hentai: t.hentai + LOW_SATURATION_THRESHOLD_BOOST,
        sexy: t.sexy + LOW_SATURATION_THRESHOLD_BOOST,
        combined: t.combined + LOW_SATURATION_THRESHOLD_BOOST,
    }
    .clamped()
}

/// True when the crop has enough non-flat pixel variation to represent an image/scene rather than
/// a blank or single-color screen.
pub fn has_visual_detail(rgb: &[u8], w: usize, h: usize) -> bool {
    if w < 8 || h < 8 || rgb.len() < w * h * 3 {
        return false;
    }
    let step_y = (h / 48).max(1);
    let step_x = (w / 48).max(2);
    let mut seen = 0usize;
    let mut active = 0usize;
    for y in (0..h).step_by(step_y) {
        let mut x = 1;
        while x < w {
            let p = rgb_at(rgb, w, x, y);
            let prev = rgb_at(rgb, w, x - 1, y);
            if max_rgb_diff(p, prev) >= 4 {
                active += 1;
            }
            seen += 1;
            x += step_x;
        }
    }
    seen > 0 && active * 100 >= seen * 3
}

/// Detects code editors, terminals, diffs, and text-only UI crops (in color or grayscale):
/// predominantly flat background rows + repeated narrow (1–6 px) high-contrast text-stroke pulses
/// that return to the same row background color, with no continuous photographic region.
pub fn looks_like_text_or_code(rgb: &[u8], w: usize, h: usize) -> bool {
    if w < 32 || h < 24 || rgb.len() < w * h * 3 {
        return false;
    }
    let step_y = (h / 64).max(1);
    let mut sampled_rows = 0usize;
    let mut text_rows = 0usize;
    let mut ui_or_text_rows = 0usize;
    let mut photo_rows = 0usize;
    let mut total_pulses = 0usize;

    for y in (0..h).step_by(step_y) {
        sampled_rows += 1;
        let mut flat_px = 0usize;
        let mut smooth_px = 0usize;
        let mut row_pulses = 0usize;
        let mut photo_run = 0usize;
        let mut max_photo_run = 0usize;

        let mut in_pulse = false;
        let mut enter_x = 0usize;
        let mut enter_rgb = [0u8; 3];
        let mut enter_lum = 0i32;

        let mut prev_rgb = rgb_at(rgb, w, 0, y);
        let mut prev_lum = rgb_lum(prev_rgb[0], prev_rgb[1], prev_rgb[2]);

        for x in 1..w {
            let cur_rgb = rgb_at(rgb, w, x, y);
            let cur_lum = rgb_lum(cur_rgb[0], cur_rgb[1], cur_rgb[2]);
            let d_rgb = max_rgb_diff(cur_rgb, prev_rgb);
            let d_lum = (cur_lum - prev_lum).abs();
            let d_rgb8 = if x >= 8 {
                max_rgb_diff(cur_rgb, rgb_at(rgb, w, x - 8, y))
            } else {
                d_rgb
            };

            if d_rgb <= 1 {
                flat_px += 1;
            } else if d_rgb <= 24 {
                smooth_px += 1;
            }
            // A photographic span has gentle transitions (d_rgb <= 24) and real tonal change over 8 px
            // without sharp >= 25 text-stroke edges or long completely-constant runs.
            if d_rgb <= 24 && (d_rgb >= 1 || d_rgb8 >= 2) {
                photo_run += 1;
                if photo_run > max_photo_run {
                    max_photo_run = photo_run;
                }
            } else {
                photo_run = 0;
            }

            if in_pulse {
                if x - enter_x > 7 {
                    in_pulse = false;
                } else if max_rgb_diff(cur_rgb, enter_rgb) <= 20
                    || ((cur_lum - enter_lum).abs() <= 14 && d_rgb >= 12)
                {
                    row_pulses += 1;
                    in_pulse = false;
                }
            }
            if !in_pulse && (d_lum >= 20 || d_rgb >= 25) {
                in_pulse = true;
                enter_x = x;
                enter_rgb = prev_rgb;
                enter_lum = prev_lum;
            }

            prev_rgb = cur_rgb;
            prev_lum = cur_lum;
        }

        if max_photo_run >= 12 {
            photo_rows += 1;
        }

        let denom = (w - 1) as f32;
        let flat_frac = flat_px as f32 / denom;
        let smooth_frac = smooth_px as f32 / denom;

        total_pulses += row_pulses;
        if row_pulses >= 3 && flat_frac >= 0.40 && smooth_frac < 0.25 {
            text_rows += 1;
            ui_or_text_rows += 1;
        } else if flat_frac >= 0.88 && smooth_frac < 0.08 {
            ui_or_text_rows += 1;
        }
    }

    sampled_rows > 0
        && photo_rows * 100 < sampled_rows * 8
        && text_rows >= 3
        && text_rows * 100 >= sampled_rows * 30
        && ui_or_text_rows * 100 >= sampled_rows * 80
        && total_pulses >= 24
}

/// True when skin-toned pixels form a contiguous spatial patch (at least 2 adjacent grid cells
/// with >= 30% skin density, or >= 4 active cells), filtering out scattered syntax tokens / thin UI lines.
pub fn has_contiguous_skin(rgb: &[u8], w: usize, h: usize) -> bool {
    if w == 0 || h == 0 || rgb.len() < w * h * 3 {
        return false;
    }
    if w < 24 || h < 24 {
        return skin_ratio(rgb) >= MIN_SKIN_RATIO;
    }
    const GRID: usize = 12;
    let mut active = [[false; GRID]; GRID];
    let mut active_count = 0usize;

    for gy in 0..GRID {
        let y0 = (gy * h) / GRID;
        let y1 = (((gy + 1) * h) / GRID).max(y0 + 1).min(h);
        let sy = ((y1 - y0) / 6).max(1);
        for gx in 0..GRID {
            let x0 = (gx * w) / GRID;
            let x1 = (((gx + 1) * w) / GRID).max(x0 + 1).min(w);
            let sx = ((x1 - x0) / 6).max(1);
            let mut skin = 0usize;
            let mut seen = 0usize;
            for y in (y0..y1).step_by(sy) {
                for x in (x0..x1).step_by(sx) {
                    let p = rgb_at(rgb, w, x, y);
                    if is_skin_pixel(p[0], p[1], p[2]) {
                        skin += 1;
                    }
                    seen += 1;
                }
            }
            if seen > 0 && skin * 100 >= seen * 35 {
                active[gy][gx] = true;
                active_count += 1;
            }
        }
    }

    if active_count >= 4 {
        return true;
    }
    for gy in 0..GRID {
        for gx in 0..GRID {
            if !active[gy][gx] {
                continue;
            }
            if (gx + 1 < GRID && active[gy][gx + 1])
                || (gy + 1 < GRID && active[gy + 1][gx])
                || (gx + 1 < GRID && gy + 1 < GRID && active[gy + 1][gx + 1])
                || (gx > 0 && gy + 1 < GRID && active[gy + 1][gx - 1])
            {
                return true;
            }
        }
    }
    false
}

/// Model classification gated by text/code detection, skin ratio (for colored regions),
/// and strict achromatic-photo bypass (for true grayscale images).
pub fn classify_gated(net: &NsfwNet, part: &[u8], w: usize, h: usize) -> Option<[f32; 5]> {
    let neutral = [0.0, 0.0, 1.0, 0.0, 0.0]; // Drawing, Hentai, Neutral, Porn, Sexy
    if looks_like_text_or_code(part, w, h) {
        return Some(neutral);
    }
    if region_is_low_saturation(part, w, 0, 0, w, h) {
        if !has_visual_detail(part, w, h) {
            return Some(neutral);
        }
        return net.classify(&nsfw_net::resize_to_input(part, w, h)).ok();
    }
    if skin_ratio(part) < MIN_SKIN_RATIO {
        return Some(neutral);
    }
    net.classify(&nsfw_net::resize_to_input(part, w, h)).ok()
}

pub fn classify_frame(net: &NsfwNet, w: usize, h: usize, rgb: &[u8]) -> Option<[f32; 5]> {
    let thresholds = crate::adult::settings().thresholds();
    analyze_frame_with_capture(0, 0, w as i64, h as i64, w, h, false, thresholds, Some(rgb), |x, y, cw, ch| {
        let part = crop(rgb, w, x, y, cw, ch);
        classify_gated(net, &part, cw, ch)
    })
    .worst
}

/// Cheap fingerprint of a frame (sampled pixels) to skip unchanged screens.
fn fingerprint(rgb: &[u8]) -> u64 {
    let step = (rgb.len() / 4096).max(1);
    rgb.iter().step_by(step).fold(0xcbf29ce484222325u64, |h, &b| (h ^ (b >> 3) as u64).wrapping_mul(0x100000001b3))
}

#[derive(Debug, Default)]
pub struct CoverEpisodeTracker {
    episodes: std::collections::HashMap<String, (u64, i64)>,
}

impl CoverEpisodeTracker {
    pub fn has_fingerprint(&self, address: &str, fp: u64) -> bool {
        !address.is_empty() && self.episodes.get(address).is_some_and(|(f, _)| *f == fp)
    }

    pub fn episode_seq(&self, address: &str, fp: u64) -> Option<i64> {
        self.episodes
            .get(address)
            .and_then(|&(f, seq)| (f == fp).then_some(seq))
    }

    pub fn clear_window(&mut self, address: &str) {
        self.episodes.remove(address);
    }
}

fn write_alert_to(
    path: &std::path::Path,
    kind: &str,
    name: &str,
    reason: &str,
    address: &str,
) -> i64 {
    write_alert_full_to(path, kind, name, reason, address, "", 0)
}

fn write_alert_full_to(
    path: &std::path::Path,
    kind: &str,
    name: &str,
    reason: &str,
    address: &str,
    entity_id: &str,
    breath_seconds: i64,
) -> i64 {
    let prev_seq = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v.get("seq").and_then(|s| s.as_i64()))
        .unwrap_or(0);
    let seq = prev_seq + 1;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let body = serde_json::json!({
        "seq": seq,
        "at_ms": now,
        "kind": kind,
        "name": name,
        "reason": reason,
        "address": address,
        "entity_id": entity_id,
        "breath_seconds": breath_seconds,
    });
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    if std::fs::write(&tmp, body.to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
    seq
}

/// Publishes an adult cover alert for `(address, fp)`, keeping the episode's `seq`
/// when the same window repeats with the same content fingerprint. Returns `(seq, is_new_episode)`.
pub fn publish_adult_alert_to(
    path: &std::path::Path,
    tracker: &mut CoverEpisodeTracker,
    address: &str,
    name: &str,
    fp: u64,
) -> (i64, bool) {
    if !address.is_empty() {
        if let Some(seq) = tracker.episode_seq(address, fp) {
            return (seq, false);
        }
    }
    let seq = write_alert_to(path, "adult", name, "", address);
    if !address.is_empty() {
        tracker.episodes.insert(address.to_string(), (fp, seq));
    }
    (seq, true)
}

fn publish_block_kind(kind: &str, target_name: &str, reason: &str, entity_id: &str) {
    static LAST: std::sync::OnceLock<parking_lot::Mutex<std::collections::HashMap<String, Instant>>> =
        std::sync::OnceLock::new();
    {
        let mut last = LAST.get_or_init(Default::default).lock();
        let key = format!("{kind}:{target_name}");
        if last.get(&key).is_some_and(|t| t.elapsed() < Duration::from_secs(8)) {
            return;
        }
        last.insert(key, Instant::now());
    }
    let _ = write_alert_full_to(&alert_path(), kind, target_name, reason, "", entity_id, 0);
}

/// A blocked app was closed: show the block screen (at most every 8 s per app).
pub fn publish_app_block(app_name: &str, reason: &str, entity_id: &str) {
    publish_block_kind("app", app_name, reason, entity_id);
}

/// A blocked site tab was closed/blocked without the extension: show the site block screen
/// (at most every 8 s per site).
pub fn publish_site_block(site_name: &str, reason: &str, entity_id: &str) {
    publish_block_kind("site", site_name, reason, entity_id);
}

/// FILTER-GUARD: a native app for a service with an active focus filter was closed.
pub fn publish_filter_guard_app_block(service_name: &str, reason: &str, service_id: &str) {
    publish_block_kind("filter_guard", service_name, reason, service_id);
}

/// FILTER-GUARD: fallback cover when a browser tab without extension could not navigate to `/blocked`.
pub fn publish_filter_guard_site_block(service_name: &str, reason: &str, service_id: &str) {
    publish_block_kind("filter_guard_site", service_name, reason, service_id);
}

pub fn is_filter_guard_alert_kind(kind: &str) -> bool {
    let k = kind.trim();
    k.eq_ignore_ascii_case("filter_guard") || k.eq_ignore_ascii_case("filter_guard_site")
}

/// FG-9: clears any pending `filter_guard` / `filter_guard_site` alert in `path` while
/// preserving `seq` so subsequent alerts continue incrementing monotonically.
pub fn clear_stale_filter_guard_alert_at(path: &std::path::Path) -> bool {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return false;
    };
    let kind = v.get("kind").and_then(|x| x.as_str()).unwrap_or("");
    if !is_filter_guard_alert_kind(kind) {
        return false;
    }
    let seq = v.get("seq").and_then(|x| x.as_i64()).unwrap_or(0);
    let body = serde_json::json!({
        "seq": seq,
        "at_ms": 0,
        "kind": "",
        "name": "",
        "reason": "",
        "address": "",
        "entity_id": "",
        "breath_seconds": 0,
    });
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    if std::fs::write(&tmp, body.to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
    true
}

pub fn clear_stale_filter_guard_alert() -> bool {
    clear_stale_filter_guard_alert_at(&alert_path())
}

static LAST_BREATH_PROMPT: std::sync::OnceLock<parking_lot::Mutex<std::collections::HashMap<String, Instant>>> =
    std::sync::OnceLock::new();

/// Publishes a desktop breath prompt for `entity_id` (deduplicated while the countdown runs).
pub fn publish_breath_alert(entity_id: &str, display_name: &str, breath_seconds: i64, address: &str) {
    let cooldown = Duration::from_secs((breath_seconds.max(5) + 4) as u64);
    {
        let mut last = LAST_BREATH_PROMPT.get_or_init(Default::default).lock();
        if last.get(entity_id).is_some_and(|t| t.elapsed() < cooldown) {
            return;
        }
        last.insert(entity_id.to_string(), Instant::now());
    }
    let _ = crate::attempts::record_breath_start(entity_id);
    let _ = write_alert_full_to(
        &alert_path(),
        "breath",
        display_name,
        "",
        address,
        entity_id,
        breath_seconds,
    );
}

pub fn clear_breath_prompt_cooldown(entity_id: &str) {
    if let Some(m) = LAST_BREATH_PROMPT.get() {
        m.lock().remove(entity_id);
    }
}

pub fn start_breath(entity_id: &str) -> Result<(), String> {
    crate::attempts::record_breath_start(entity_id)
}

pub fn complete_breath_at(entity_id: &str, entity: Option<&str>, now_utc: i64) -> Result<i64, String> {
    let clean_rule = entity_id.trim();
    let clean_entity = entity.map(str::trim).filter(|s| !s.is_empty()).unwrap_or(clean_rule);
    let until = crate::attempts::complete_breath_at(clean_rule, now_utc)?;
    let _ = crate::attempts::record_attempt_at(
        clean_entity,
        clean_rule,
        crate::attempts::ATTEMPT_KIND_OPENED,
        now_utc,
    );
    clear_breath_prompt_cooldown(clean_rule);
    let _ = crate::db::bump_state_revision();
    crate::local_api::notify_state_changed();
    Ok(until)
}

pub fn complete_breath(entity_id: &str, entity: Option<&str>) -> Result<i64, String> {
    complete_breath_at(entity_id, entity, crate::trusted_time::now_secs())
}

fn clear_breath_start_checked(entity_id: &str) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_millis(250);
    loop {
        let conn_mutex = crate::db::try_get_conn()
            .ok_or_else(|| "Banco de dados não inicializado.".to_string())?;
        let outcome = {
            let Some(conn) = conn_mutex.try_lock_for(Duration::from_millis(50)) else {
                if Instant::now() >= deadline {
                    return Err(crate::attempts::DB_BUSY_MESSAGE.to_string());
                }
                std::thread::sleep(crate::attempts::BUSY_RETRY_SLEEP);
                continue;
            };
            let _bt = crate::attempts::BusyTimeoutGuard::new(&conn, 0);
            conn.execute(
                "DELETE FROM breath_starts WHERE LOWER(entity_id) = LOWER(?1)",
                [entity_id],
            )
        };
        match outcome {
            Ok(_) => return Ok(()),
            Err(e) if !crate::attempts::is_sqlite_busy(&e) => return Err(e.to_string()),
            Err(_) if Instant::now() >= deadline => {
                return Err(crate::attempts::DB_BUSY_MESSAGE.to_string());
            }
            Err(_) => std::thread::sleep(crate::attempts::BUSY_RETRY_SLEEP),
        }
    }
}

pub fn give_up_breath(entity_id: &str, entity: Option<&str>, address: &str) -> Result<(), String> {
    let clean_rule = entity_id.trim();
    if clean_rule.is_empty() {
        return Err("Entidade inválida.".to_string());
    }
    let clean_entity = entity.map(str::trim).filter(|s| !s.is_empty()).unwrap_or(clean_rule);
    clear_breath_start_checked(clean_rule)?;
    crate::engine::close_breath_target(clean_rule, address);
    let _ = crate::attempts::record_attempt(clean_entity, clean_rule, crate::attempts::ATTEMPT_KIND_GAVE_UP);
    clear_breath_prompt_cooldown(clean_rule);
    let _ = crate::db::bump_state_revision();
    crate::local_api::notify_state_changed();
    Ok(())
}

fn enabled() -> bool {
    let s = crate::adult::settings();
    s.enabled && s.screen_ai
}

/// Fast polling interval for active window / tab switches (< 50 ms provisional cover target).
pub const SWITCH_POLL_INTERVAL: Duration = Duration::from_millis(20);
/// Maximum allowed latency for provisional cover after a content switch.
pub const MAX_PROVISIONAL_COVER_LATENCY: Duration = Duration::from_millis(50);
/// Default re-capture interval when staying on the same window/title to detect in-window changes.
pub const SAME_WINDOW_SCAN_INTERVAL: Duration = Duration::from_millis(300);
/// Default TTL for cached verdicts `(app, title, reduced_frame_hash)`.
pub const VERDICT_CACHE_TTL: Duration = Duration::from_secs(15);
/// Minimum fraction of sampled pixels changing by >20 RGB levels to treat a new frame
/// in the same window/title as a large content change requiring provisional cover.
pub const LARGE_FRAME_DIFF_THRESHOLD: f64 = 0.20;
/// Maximum number of window/tab switches allowed inside [`BURST_WINDOW`] before triggering
/// full-screen burst cooldown (`> BURST_MAX_SWITCHES` switches in `BURST_WINDOW` triggers).
pub const BURST_MAX_SWITCHES: usize = 4;
/// Sliding time window for burst window-switch detection.
pub const BURST_WINDOW: Duration = Duration::from_secs(3);
/// Cooldown duration during which the entire screen stays covered after a burst.
pub const BURST_COOLDOWN: Duration = Duration::from_secs(5);
/// Global screen rectangle spanning all monitors for full-screen overlay coverage.
pub const FULL_SCREEN_RECT: ScreenRect = ScreenRect {
    x: -32_768,
    y: -32_768,
    w: 65_535,
    h: 65_535,
};

/// Runs forever on its own low-priority thread (call once from the daemon).
pub fn spawn() {
    std::thread::Builder::new()
        .name("chronos-screen-guard".into())
        .spawn(|| {
            // Lowest CPU priority for this thread only.
            let _ = platform::current().process_info().lower_current_thread_priority();
            run();
        })
        .ok();
}

fn point_in_boxes(x: usize, y: usize, boxes: &[(usize, usize, usize, usize)]) -> bool {
    boxes
        .iter()
        .any(|&(bx, by, bw, bh)| x >= bx && x < bx + bw && y >= by && y < by + bh)
}

/// Perceptual hash of a frame downsampled to an 8x8 grid (quantized to top 4 bits per channel).
/// Fast (< 10 µs), stable across minor rendering noise, and sensitive to content changes.
pub fn reduced_frame_hash(w: usize, h: usize, rgb: &[u8]) -> u64 {
    if w == 0 || h == 0 || rgb.len() < w * h * 3 {
        return 0;
    }
    const GRID: usize = 8;
    let mut hash = 0xcbf29ce484222325u64;
    for gy in 0..GRID {
        let y0 = (gy * h) / GRID;
        let y1 = (((gy + 1) * h) / GRID).max(y0 + 1).min(h);
        let ym = (y0 + y1) / 2;
        for gx in 0..GRID {
            let x0 = (gx * w) / GRID;
            let x1 = (((gx + 1) * w) / GRID).max(x0 + 1).min(w);
            let xm = (x0 + x1) / 2;
            let pts = [(x0, y0), (xm, y0), (x0, ym), (xm, ym)];
            let (mut r_sum, mut g_sum, mut b_sum) = (0u32, 0u32, 0u32);
            for (px, py) in pts {
                let idx = (py * w + px) * 3;
                r_sum += rgb[idx] as u32;
                g_sum += rgb[idx + 1] as u32;
                b_sum += rgb[idx + 2] as u32;
            }
            let r_q = ((r_sum / 4) >> 4) as u8;
            let g_q = ((g_sum / 4) >> 4) as u8;
            let b_q = ((b_sum / 4) >> 4) as u8;
            for byte in [r_q, g_q, b_q] {
                hash ^= byte as u64;
                hash = hash.wrapping_mul(0x100000001b3);
            }
        }
    }
    hash
}

/// Fraction of sampled pixels (outside `masked_boxes`) between two frames of the same window
/// that changed by > 20 RGB levels. Returns `1.0` if frame dimensions differ.
pub fn frame_change_ratio(
    prev_w: usize,
    prev_h: usize,
    prev_rgb: &[u8],
    w: usize,
    h: usize,
    rgb: &[u8],
    masked_boxes: &[(usize, usize, usize, usize)],
) -> f64 {
    if prev_w != w
        || prev_h != h
        || prev_rgb.len() < prev_w * prev_h * 3
        || rgb.len() < w * h * 3
        || w == 0
        || h == 0
    {
        return 1.0;
    }
    let mut sampled = 0usize;
    let mut changed = 0usize;
    let step_y = (h / 48).max(1);
    let step_x = (w / 48).max(1);
    for y in (0..h).step_by(step_y) {
        for x in (0..w).step_by(step_x) {
            if point_in_boxes(x, y, masked_boxes) {
                continue;
            }
            sampled += 1;
            let idx = (y * w + x) * 3;
            let dr = (rgb[idx] as i16 - prev_rgb[idx] as i16).abs();
            let dg = (rgb[idx + 1] as i16 - prev_rgb[idx + 1] as i16).abs();
            let db = (rgb[idx + 2] as i16 - prev_rgb[idx + 2] as i16).abs();
            if dr.max(dg).max(db) > 20 {
                changed += 1;
            }
        }
    }
    if sampled == 0 {
        0.0
    } else {
        changed as f64 / sampled as f64
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum CachedVerdict {
    Clean,
    Flagged {
        cap_w: usize,
        cap_h: usize,
        local_blocks: Vec<(usize, usize, usize, usize)>,
        is_window_box: bool,
        worst: [f32; 5],
    },
}

impl CachedVerdict {
    pub fn is_flagged(&self) -> bool {
        matches!(self, CachedVerdict::Flagged { .. })
    }
}

#[derive(Debug, Clone)]
struct CacheEntry {
    verdict: CachedVerdict,
    inserted_at: Instant,
}

/// Short-lived verdict cache indexed by `(app_class, title, reduced_frame_hash)`.
#[derive(Debug, Clone)]
pub struct VerdictCache {
    ttl: Duration,
    entries: std::collections::HashMap<(String, String, u64), CacheEntry>,
}

impl Default for VerdictCache {
    fn default() -> Self {
        Self::new(VERDICT_CACHE_TTL)
    }
}

impl VerdictCache {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            entries: std::collections::HashMap::new(),
        }
    }

    fn norm_key(app: &str, title: &str, frame_hash: u64) -> (String, String, u64) {
        (app.trim().to_lowercase(), title.trim().to_string(), frame_hash)
    }

    fn prune_expired(&mut self, now: Instant) {
        let ttl = self.ttl;
        self.entries
            .retain(|_, entry| now.saturating_duration_since(entry.inserted_at) <= ttl);
    }

    pub fn get(&mut self, app: &str, title: &str, frame_hash: u64, now: Instant) -> Option<CachedVerdict> {
        self.prune_expired(now);
        let key = Self::norm_key(app, title, frame_hash);
        self.entries.get(&key).map(|e| e.verdict.clone())
    }

    /// Returns the most recently cached non-expired verdict for `(app, title)` across any frame hash.
    pub fn latest_for_window(&mut self, app: &str, title: &str, now: Instant) -> Option<(u64, CachedVerdict)> {
        self.prune_expired(now);
        let app_norm = app.trim().to_lowercase();
        let title_norm = title.trim();
        self.entries
            .iter()
            .filter(|((a, t, _), _)| a == &app_norm && t == title_norm)
            .max_by_key(|(_, entry)| entry.inserted_at)
            .map(|((_, _, h), entry)| (*h, entry.verdict.clone()))
    }

    pub fn insert(&mut self, app: &str, title: &str, frame_hash: u64, verdict: CachedVerdict, now: Instant) {
        self.prune_expired(now);
        let key = Self::norm_key(app, title, frame_hash);
        self.entries.insert(
            key,
            CacheEntry {
                verdict,
                inserted_at: now,
            },
        );
    }

    pub fn insert_analysis(
        &mut self,
        app: &str,
        title: &str,
        frame_hash: u64,
        cap_w: usize,
        cap_h: usize,
        analysis: &FrameAnalysis,
        now: Instant,
    ) {
        let verdict = if !analysis.nsfw {
            CachedVerdict::Clean
        } else {
            let is_window_box = matches!(
                analysis.decision,
                Some(CensorDecision::CensorWindow(_)) | Some(CensorDecision::Cover) | None
            ) || analysis.local_blocks.is_empty()
                || covers_over_85_percent(&analysis.local_blocks, cap_w, cap_h);
            CachedVerdict::Flagged {
                cap_w,
                cap_h,
                local_blocks: if is_window_box {
                    vec![(0, 0, cap_w, cap_h)]
                } else {
                    analysis.local_blocks.clone()
                },
                is_window_box,
                worst: analysis.worst.unwrap_or([0.0, 0.0, 0.0, 1.0, 0.0]),
            }
        };
        self.insert(app, title, frame_hash, verdict, now);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OverlayState {
    /// No overlay displayed (current window/frame is verified Clean, or no target window).
    Clear,
    /// Fail-closed provisional cover over the entire window while waiting for the first
    /// classification of an unclassified window/frame to finish clean.
    ProvisionalWindow {
        address: String,
        rect: ScreenRect,
    },
    /// Confirmed or cached censor boxes over the active window.
    CensorBoxes {
        address: String,
        rects: Vec<ScreenRect>,
        local_boxes: Vec<(usize, usize, usize, usize)>,
        is_window_box: bool,
    },
    /// Full-screen cover triggered by a burst of window switches or cover-mode detection.
    FullScreenCover {
        burst_cooldown: bool,
    },
}

impl OverlayState {
    pub fn is_covering(&self) -> bool {
        !matches!(self, OverlayState::Clear)
    }

    pub fn is_provisional(&self) -> bool {
        matches!(self, OverlayState::ProvisionalWindow { .. })
    }

    pub fn is_full_screen_burst(&self) -> bool {
        matches!(self, OverlayState::FullScreenCover { burst_cooldown: true })
    }

    pub fn covered_rects(&self) -> Vec<ScreenRect> {
        match self {
            OverlayState::Clear => Vec::new(),
            OverlayState::ProvisionalWindow { rect, .. } => vec![*rect],
            OverlayState::CensorBoxes { rects, .. } => rects.clone(),
            OverlayState::FullScreenCover { .. } => vec![FULL_SCREEN_RECT],
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GuardStepOutcome {
    pub state: OverlayState,
    pub needs_inference: bool,
    pub burst_triggered: bool,
    pub cache_hit: Option<CachedVerdict>,
}

/// Fail-closed controller handling active window/tab switches, large frame differences,
/// short-lived verdict caching `(app, title, reduced_frame_hash)`, and burst-switching
/// full-screen cooldown + tamper logging.
pub struct CensorSwitchGuard {
    pub cache: VerdictCache,
    pub max_switches: usize,
    pub burst_window: Duration,
    pub burst_cooldown: Duration,
    pub large_diff_threshold: f64,
    tamper_log_override: Option<PathBuf>,
    current_window: Option<ActiveWindow>,
    current_frame: Option<(usize, usize, Vec<u8>, u64)>,
    switch_times: std::collections::VecDeque<Instant>,
    burst_until: Option<Instant>,
    overlay_state: OverlayState,
}

impl Default for CensorSwitchGuard {
    fn default() -> Self {
        Self::new(
            VERDICT_CACHE_TTL,
            BURST_MAX_SWITCHES,
            BURST_WINDOW,
            BURST_COOLDOWN,
        )
    }
}

impl CensorSwitchGuard {
    pub fn new(
        cache_ttl: Duration,
        max_switches: usize,
        burst_window: Duration,
        burst_cooldown: Duration,
    ) -> Self {
        Self {
            cache: VerdictCache::new(cache_ttl),
            max_switches,
            burst_window,
            burst_cooldown,
            large_diff_threshold: LARGE_FRAME_DIFF_THRESHOLD,
            tamper_log_override: None,
            current_window: None,
            current_frame: None,
            switch_times: std::collections::VecDeque::new(),
            burst_until: None,
            overlay_state: OverlayState::Clear,
        }
    }

    pub fn with_tamper_log_path(mut self, path: PathBuf) -> Self {
        self.tamper_log_override = Some(path);
        self
    }

    pub fn overlay_state(&self) -> &OverlayState {
        &self.overlay_state
    }

    pub fn is_in_burst_cooldown(&self, now: Instant) -> bool {
        self.burst_until.is_some_and(|until| now < until)
    }

    pub fn current_window(&self) -> Option<&ActiveWindow> {
        self.current_window.as_ref()
    }

    pub fn reset_active(&mut self) {
        self.current_window = None;
        self.current_frame = None;
        self.overlay_state = OverlayState::Clear;
    }

    fn record_burst_tamper(&self, switch_count: usize) {
        let now_utc = crate::trusted_time::now_secs();
        let secs = self.burst_window.as_secs().max(1);
        let detail = format!(
            "Troca de janelas em rajada para burlar a censura ({switch_count} trocas em {secs}s)"
        );
        if let Some(path) = &self.tamper_log_override {
            let _ = crate::vault::log_tamper_to(path, now_utc, "window_switch_burst", &detail);
        } else {
            let user = crate::vault::current_user();
            crate::vault::log_tamper(&user, now_utc, "window_switch_burst", &detail);
        }
    }

    fn overlay_for_flagged(win: &ActiveWindow, verdict: &CachedVerdict, use_censor: bool) -> OverlayState {
        let CachedVerdict::Flagged {
            cap_w,
            cap_h,
            local_blocks,
            is_window_box,
            ..
        } = verdict
        else {
            return OverlayState::Clear;
        };
        if !use_censor {
            return OverlayState::FullScreenCover { burst_cooldown: false };
        }
        let Some(win_content) = window_content_rect(win.x, win.y, win.w, win.h) else {
            return OverlayState::Clear;
        };
        if *is_window_box || local_blocks.is_empty() || covers_over_85_percent(local_blocks, *cap_w, *cap_h) {
            return OverlayState::CensorBoxes {
                address: win.address.clone(),
                rects: vec![win_content],
                local_boxes: vec![(0, 0, (*cap_w).max(1), (*cap_h).max(1))],
                is_window_box: true,
            };
        }
        let screen_rects = clamp_rects_to_bounds(
            to_screen_rects(local_blocks, win.x, win.y, win.w, win.h, *cap_w, *cap_h),
            Some(win_content),
        );
        if screen_rects.is_empty() {
            OverlayState::CensorBoxes {
                address: win.address.clone(),
                rects: vec![win_content],
                local_boxes: vec![(0, 0, (*cap_w).max(1), (*cap_h).max(1))],
                is_window_box: true,
            }
        } else {
            OverlayState::CensorBoxes {
                address: win.address.clone(),
                rects: screen_rects,
                local_boxes: local_blocks.clone(),
                is_window_box: false,
            }
        }
    }

    fn check_switch_and_burst(&mut self, win: &ActiveWindow, now: Instant) -> (bool, bool, bool) {
        if self.burst_until.is_some_and(|until| now >= until) {
            self.burst_until = None;
        }
        let is_first = self.current_window.is_none();
        let switched = self.current_window.as_ref().is_some_and(|prev| {
            prev.address != win.address || prev.class != win.class || prev.title != win.title
        });
        if switched
            && !crate::self_guard::is_chronos_window(&win.class, &win.class)
            && !crate::self_guard::is_chronos_block_page_title(&win.title)
        {
            let win_dur = self.burst_window;
            while self
                .switch_times
                .front()
                .is_some_and(|&t| now.saturating_duration_since(t) > win_dur)
            {
                self.switch_times.pop_front();
            }
            self.switch_times.push_back(now);
            if self.switch_times.len() > self.max_switches {
                let count = self.switch_times.len();
                self.switch_times.clear();
                self.burst_until = Some(now + self.burst_cooldown);
                self.current_window = Some(win.clone());
                self.current_frame = None;
                self.overlay_state = OverlayState::FullScreenCover { burst_cooldown: true };
                self.record_burst_tamper(count);
                return (is_first, switched, true);
            }
        }
        (is_first, switched, false)
    }

    /// Evaluates an active-window poll tick (via [`crate::platform::ActiveWindow`]) before
    /// frame capture, producing a fail-closed provisional cover in < 50 ms on unknown windows
    /// or applying cached verdicts / burst full-screen cover immediately.
    pub fn on_window_switch(
        &mut self,
        win: &ActiveWindow,
        use_censor: bool,
        now: Instant,
    ) -> GuardStepOutcome {
        let (is_first, switched, burst_triggered) = self.check_switch_and_burst(win, now);
        if burst_triggered {
            return GuardStepOutcome {
                state: self.overlay_state.clone(),
                needs_inference: false,
                burst_triggered: true,
                cache_hit: None,
            };
        }
        if self.is_in_burst_cooldown(now) {
            self.current_window = Some(win.clone());
            self.overlay_state = OverlayState::FullScreenCover { burst_cooldown: true };
            return GuardStepOutcome {
                state: self.overlay_state.clone(),
                needs_inference: false,
                burst_triggered: false,
                cache_hit: None,
            };
        }
        if crate::self_guard::is_chronos_window(&win.class, &win.class)
        || crate::self_guard::is_chronos_block_page_title(&win.title)
    {
            self.reset_active();
            return GuardStepOutcome {
                state: OverlayState::Clear,
                needs_inference: false,
                burst_triggered: false,
                cache_hit: None,
            };
        }
        if is_first || switched {
            self.current_window = Some(win.clone());
            self.current_frame = None;
            match self.cache.latest_for_window(&win.class, &win.title, now) {
                Some((_, CachedVerdict::Clean)) => {
                    self.overlay_state = OverlayState::Clear;
                    return GuardStepOutcome {
                        state: OverlayState::Clear,
                        needs_inference: false,
                        burst_triggered: false,
                        cache_hit: Some(CachedVerdict::Clean),
                    };
                }
                Some((_, verdict @ CachedVerdict::Flagged { .. })) => {
                    self.overlay_state = Self::overlay_for_flagged(win, &verdict, use_censor);
                    return GuardStepOutcome {
                        state: self.overlay_state.clone(),
                        needs_inference: false,
                        burst_triggered: false,
                        cache_hit: Some(verdict),
                    };
                }
                None => {
                    if let Some(rect) = window_content_rect(win.x, win.y, win.w, win.h) {
                        self.overlay_state = OverlayState::ProvisionalWindow {
                            address: win.address.clone(),
                            rect,
                        };
                    } else {
                        self.overlay_state = OverlayState::Clear;
                    }
                    return GuardStepOutcome {
                        state: self.overlay_state.clone(),
                        needs_inference: true,
                        burst_triggered: false,
                        cache_hit: None,
                    };
                }
            }
        }
        self.current_window = Some(win.clone());
        GuardStepOutcome {
            state: self.overlay_state.clone(),
            needs_inference: self.overlay_state.is_provisional(),
            burst_triggered: false,
            cache_hit: None,
        }
    }

    /// Evaluates a captured frame `(cap_w, cap_h, rgb)` for `win` at `now` (before inference).
    /// - Hits [`VerdictCache`] by `(win.class, win.title, reduced_frame_hash)` if available.
    /// - On cache miss after a window switch or a large frame difference (`>= 20%`), immediately
    ///   activates [`OverlayState::ProvisionalWindow`] (fail-closed) and requests inference.
    pub fn on_frame_captured(
        &mut self,
        win: &ActiveWindow,
        cap_w: usize,
        cap_h: usize,
        rgb: &[u8],
        use_censor: bool,
        now: Instant,
    ) -> GuardStepOutcome {
        let (is_first, switched, burst_triggered) = self.check_switch_and_burst(win, now);
        if burst_triggered {
            return GuardStepOutcome {
                state: self.overlay_state.clone(),
                needs_inference: false,
                burst_triggered: true,
                cache_hit: None,
            };
        }
        if self.is_in_burst_cooldown(now) {
            self.current_window = Some(win.clone());
            self.overlay_state = OverlayState::FullScreenCover { burst_cooldown: true };
            return GuardStepOutcome {
                state: self.overlay_state.clone(),
                needs_inference: false,
                burst_triggered: false,
                cache_hit: None,
            };
        }
        if crate::self_guard::is_chronos_window(&win.class, &win.class)
        || crate::self_guard::is_chronos_block_page_title(&win.title)
    {
            self.reset_active();
            return GuardStepOutcome {
                state: OverlayState::Clear,
                needs_inference: false,
                burst_triggered: false,
                cache_hit: None,
            };
        }

        let frame_hash = reduced_frame_hash(cap_w, cap_h, rgb);
        if let Some(verdict) = self.cache.get(&win.class, &win.title, frame_hash, now) {
            self.current_window = Some(win.clone());
            self.current_frame = Some((cap_w, cap_h, rgb.to_vec(), frame_hash));
            match &verdict {
                CachedVerdict::Clean => {
                    self.overlay_state = OverlayState::Clear;
                }
                CachedVerdict::Flagged { .. } => {
                    self.overlay_state = Self::overlay_for_flagged(win, &verdict, use_censor);
                }
            }
            return GuardStepOutcome {
                state: self.overlay_state.clone(),
                needs_inference: false,
                burst_triggered: false,
                cache_hit: Some(verdict),
            };
        }

        if !is_first
            && !switched
            && self.current_frame.is_none()
            && matches!(self.overlay_state, OverlayState::CensorBoxes { .. })
        {
            // Baseline capture right after an `on_window_switch` flagged cache hit:
            // record baseline pixels for future unmasked scroll detection without re-running
            // inference on a frame that already has censor boxes drawn over it.
            self.current_window = Some(win.clone());
            self.current_frame = Some((cap_w, cap_h, rgb.to_vec(), frame_hash));
            return GuardStepOutcome {
                state: self.overlay_state.clone(),
                needs_inference: false,
                burst_triggered: false,
                cache_hit: None,
            };
        }

        let content_changed = if is_first || switched || self.current_frame.is_none() {
            true
        } else if let Some((pw, ph, prev_rgb, _)) = &self.current_frame {
            let masked: &[(usize, usize, usize, usize)] = match &self.overlay_state {
                OverlayState::CensorBoxes { local_boxes, .. } => local_boxes.as_slice(),
                _ => &[],
            };
            let diff = frame_change_ratio(*pw, *ph, prev_rgb, cap_w, cap_h, rgb, masked);
            if matches!(self.overlay_state, OverlayState::Clear) && diff < 0.03 {
                self.cache
                    .insert(&win.class, &win.title, frame_hash, CachedVerdict::Clean, now);
            }
            diff >= self.large_diff_threshold
        } else {
            true
        };

        self.current_window = Some(win.clone());
        self.current_frame = Some((cap_w, cap_h, rgb.to_vec(), frame_hash));

        if content_changed || self.overlay_state.is_provisional() {
            if let Some(rect) = window_content_rect(win.x, win.y, win.w, win.h) {
                self.overlay_state = OverlayState::ProvisionalWindow {
                    address: win.address.clone(),
                    rect,
                };
            } else {
                self.overlay_state = OverlayState::Clear;
            }
            GuardStepOutcome {
                state: self.overlay_state.clone(),
                needs_inference: true,
                burst_triggered: false,
                cache_hit: None,
            }
        } else {
            GuardStepOutcome {
                state: self.overlay_state.clone(),
                needs_inference: false,
                burst_triggered: false,
                cache_hit: None,
            }
        }
    }

    /// Records the finished classification of a frame `(win, cap_w, cap_h, frame_hash)` into
    /// [`VerdictCache`] and updates the active overlay state if that window/frame is still current.
    #[allow(clippy::too_many_arguments)]
    pub fn complete_inference(
        &mut self,
        win: &ActiveWindow,
        cap_w: usize,
        cap_h: usize,
        frame_hash: u64,
        analysis: &FrameAnalysis,
        use_censor: bool,
        now: Instant,
    ) -> OverlayState {
        self.cache
            .insert_analysis(&win.class, &win.title, frame_hash, cap_w, cap_h, analysis, now);
        if self.is_in_burst_cooldown(now) {
            self.overlay_state = OverlayState::FullScreenCover { burst_cooldown: true };
            return self.overlay_state.clone();
        }
        let same_win = self.current_window.as_ref().is_some_and(|cw| {
            cw.address == win.address && cw.class == win.class && cw.title == win.title
        });
        let same_frame = self
            .current_frame
            .as_ref()
            .is_none_or(|(_, _, _, fh)| *fh == frame_hash);
        if same_win && same_frame {
            if !analysis.nsfw {
                self.overlay_state = OverlayState::Clear;
            } else if let Some(verdict) = self.cache.get(&win.class, &win.title, frame_hash, now) {
                self.overlay_state = Self::overlay_for_flagged(win, &verdict, use_censor);
            }
        }
        self.overlay_state.clone()
    }
}

#[cfg(test)]
fn run_analysis(
    net: &NsfwNet,
    win: &ActiveWindow,
    w: usize,
    h: usize,
    rgb: &[u8],
    use_censor: bool,
    thresholds: NsfwThresholds,
) -> FrameAnalysis {
    analyze_frame_with_capture(
        win.x,
        win.y,
        win.w,
        win.h,
        w,
        h,
        use_censor,
        thresholds,
        Some(rgb),
        |tx, ty, tw, th| {
            let part = crop(rgb, w, tx, ty, tw, th);
            classify_gated(net, &part, tw, th)
        },
    )
}

/// Runs analysis while checking `should_abort()` between regions so a rapid window switch
/// can preempt a 19-region inference pass within a single tile (~15-50 ms).
/// Returns `(analysis, aborted)`.
#[allow(clippy::too_many_arguments)]
fn run_analysis_preemptible<F>(
    net: &NsfwNet,
    win: &ActiveWindow,
    w: usize,
    h: usize,
    rgb: &[u8],
    use_censor: bool,
    thresholds: NsfwThresholds,
    mut should_abort: F,
) -> (FrameAnalysis, bool)
where
    F: FnMut() -> bool,
{
    let mut aborted = false;
    let analysis = analyze_frame_with_capture(
        win.x,
        win.y,
        win.w,
        win.h,
        w,
        h,
        use_censor,
        thresholds,
        Some(rgb),
        |tx, ty, tw, th| {
            if aborted || should_abort() {
                aborted = true;
                return None;
            }
            let part = crop(rgb, w, tx, ty, tw, th);
            classify_gated(net, &part, tw, th)
        },
    );
    (analysis, aborted)
}

fn apply_overlay_to_platform(
    state: &OverlayState,
    win: Option<&ActiveWindow>,
    fp: u64,
    cover_tracker: &mut CoverEpisodeTracker,
    last_alert: &mut Option<(String, Instant)>,
    logged_address: &mut Option<String>,
) {
    let win_bounds = win.and_then(|w| {
        let workarea = platform::current()
            .active_window()
            .workarea_for_window(WindowGeometry { x: w.x, y: w.y, w: w.w, h: w.h });
        window_content_rect_with_workarea(w.x, w.y, w.w, w.h, workarea)
    });
    match state {
        OverlayState::Clear => {
            crate::censor_overlay::clear();
            if let Some(w) = win {
                cover_tracker.clear_window(&w.address);
            }
            *logged_address = None;
        }
        OverlayState::ProvisionalWindow { address, rect } => {
            let clipped = clamp_rects_to_bounds(vec![*rect], win_bounds);
            if !clipped.is_empty() {
                crate::censor_overlay::show_with_hint(clipped, address.clone(), true);
            }
        }
        OverlayState::CensorBoxes {
            address,
            rects,
            is_window_box,
            ..
        } => {
            let clipped = clamp_rects_to_bounds(rects.clone(), win_bounds);
            if !clipped.is_empty() {
                crate::censor_overlay::show_with_hint(clipped, address.clone(), *is_window_box);
            }
            if let Some(w) = win {
                if logged_address.as_deref() != Some(address.as_str()) {
                    crate::adult::log_screen_attempt(&w.class);
                    *logged_address = Some(address.clone());
                }
            }
        }
        OverlayState::FullScreenCover { burst_cooldown } => {
            if crate::censor_overlay::available() {
                crate::censor_overlay::show_with_hint(
                    vec![FULL_SCREEN_RECT],
                    "burst".to_string(),
                    true,
                );
            }
            if let Some(w) = win {
                if *burst_cooldown {
                    let _ = write_alert_to(&alert_path(), "adult", &w.class, "burst", &w.address);
                    if logged_address.as_deref() != Some("burst") {
                        crate::adult::log_screen_attempt(&w.class);
                        *logged_address = Some("burst".to_string());
                    }
                } else if !cover_tracker.has_fingerprint(&w.address, fp)
                    && !last_alert
                        .as_ref()
                        .is_some_and(|(a, t)| *a == w.address && t.elapsed() < Duration::from_secs(3))
                {
                    let (_, is_new) = publish_adult_alert_to(
                        &alert_path(),
                        cover_tracker,
                        &w.address,
                        &w.class,
                        fp,
                    );
                    if is_new {
                        *last_alert = Some((w.address.clone(), Instant::now()));
                        crate::adult::log_screen_attempt(&w.class);
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GuardTickTimings {
    pub switched: bool,
    pub switch_to_cover: Option<Duration>,
    pub capture_duration: Option<Duration>,
    pub inference_duration: Option<Duration>,
    pub cover_to_verdict: Option<Duration>,
    pub aborted: bool,
    pub final_state: OverlayState,
}

/// Executes a single active-window tick of the screen guard loop.
///
/// Guarantees fail-closed ordering:
/// 1. On a window/title switch (`switched`), immediately evaluates `guard.on_window_switch`
///    and applies the resulting overlay (`ProvisionalWindow`, cached `CensorBoxes`,
///    `FullScreenCover`, or `Clear` for known-clean) to the platform **before** capturing
///    the window buffer.
/// 2. Captures the window buffer via `capture_fn` (which reads the window buffer without
///    the overlay via [`crate::platform::ScreenCapture::capture_window_by_address_rgb`]),
///    never calling `censor_overlay::clear()` before capture—neither on switch nor when
///    scrolling with partial censor boxes active.
/// 3. Evaluates `guard.on_frame_captured`, applies provisional cover if an in-window
///    content change (`>= 20%`) requires inference, runs preemptible inference, and
///    applies the final verdict.
#[allow(clippy::too_many_arguments)]
pub fn execute_guard_tick<Cap, Inf, App>(
    guard: &mut CensorSwitchGuard,
    win: &ActiveWindow,
    use_censor: bool,
    now: Instant,
    last_same_win_scan: &mut Instant,
    mut capture_fn: Cap,
    mut infer_fn: Inf,
    mut apply_fn: App,
) -> Option<GuardTickTimings>
where
    Cap: FnMut(&ActiveWindow) -> Option<platform::RgbFrame>,
    Inf: FnMut(&ActiveWindow, usize, usize, &[u8]) -> (FrameAnalysis, bool),
    App: FnMut(&OverlayState, &ActiveWindow, u64),
{
    let t_detect = Instant::now();
    if guard.is_in_burst_cooldown(now) {
        let state = OverlayState::FullScreenCover { burst_cooldown: true };
        apply_fn(&state, win, 0);
        return Some(GuardTickTimings {
            switched: false,
            switch_to_cover: Some(t_detect.elapsed()),
            capture_duration: None,
            inference_duration: None,
            cover_to_verdict: None,
            aborted: false,
            final_state: state,
        });
    }

    if crate::self_guard::is_chronos_window(&win.class, &win.class)
        || crate::self_guard::is_chronos_block_page_title(&win.title)
    {
        if guard.overlay_state().is_covering() {
            guard.reset_active();
            apply_fn(&OverlayState::Clear, win, 0);
        }
        return None;
    }

    let switched = guard.current_window().is_none_or(|cw| {
        cw.address != win.address || cw.class != win.class || cw.title != win.title
    });

    if !switched && last_same_win_scan.elapsed() < SAME_WINDOW_SCAN_INTERVAL {
        return None;
    }
    // When a confirmed full-window box covers 100% of the window and neither window nor title
    // changed, avoid re-probing every 300ms so the cover stays solid without flicker.
    if !switched
        && matches!(
            guard.overlay_state(),
            OverlayState::CensorBoxes {
                is_window_box: true,
                ..
            }
        )
        && last_same_win_scan.elapsed() < MAX_INTERVAL
    {
        return None;
    }

    let mut switch_to_cover: Option<Duration> = None;
    let mut cover_applied_at: Option<Instant> = None;

    if switched {
        let sw = guard.on_window_switch(win, use_censor, now);
        // Fail-closed (R1): apply provisional cover (or cached verdict) BEFORE capturing!
        apply_fn(&sw.state, win, 0);
        let t_cov = Instant::now();
        let stc = t_cov.duration_since(t_detect);
        switch_to_cover = Some(stc);
        cover_applied_at = Some(t_cov);

        if sw.burst_triggered || sw.state.is_full_screen_burst() {
            eprintln!(
                "chronos screen guard: switch burst win={}/{} switch_to_cover={:.2}ms state={:?}",
                win.class,
                win.address,
                stc.as_secs_f64() * 1000.0,
                sw.state
            );
            return Some(GuardTickTimings {
                switched: true,
                switch_to_cover,
                capture_duration: None,
                inference_duration: None,
                cover_to_verdict: Some(Duration::ZERO),
                aborted: false,
                final_state: sw.state,
            });
        }
        if sw.cache_hit.as_ref().is_some_and(|v| v.is_flagged()) {
            *last_same_win_scan = Instant::now();
            eprintln!(
                "chronos screen guard: switch cache_hit=flagged win={}/{} switch_to_cover={:.2}ms state={:?}",
                win.class,
                win.address,
                stc.as_secs_f64() * 1000.0,
                sw.state
            );
            return Some(GuardTickTimings {
                switched: true,
                switch_to_cover,
                capture_duration: None,
                inference_duration: None,
                cover_to_verdict: Some(Duration::ZERO),
                aborted: false,
                final_state: sw.state,
            });
        }
    }

    let t_cap = Instant::now();
    let frame = capture_fn(win)?;
    let capture_duration = Some(t_cap.elapsed());
    *last_same_win_scan = Instant::now();

    // R5 (fail-closed): if per-window export failed and fell back to composited capture (`grim`)
    // while an overlay is already covering the screen, NEVER trust the composited/black frame
    // to clear coverage; keep the current cover active and retry on the next scan.
    if !frame.from_window_buffer && guard.overlay_state().is_covering() {
        eprintln!(
            "chronos screen guard: window export unavailable (fallback capture while covered) win={}/{}; keeping cover active",
            win.class, win.address
        );
        apply_fn(guard.overlay_state(), win, 0);
        return Some(GuardTickTimings {
            switched,
            switch_to_cover,
            capture_duration,
            inference_duration: None,
            cover_to_verdict: None,
            aborted: false,
            final_state: guard.overlay_state().clone(),
        });
    }

    let (w, h, rgb) = (frame.width, frame.height, frame.pixels);

    let step = guard.on_frame_captured(win, w, h, &rgb, use_censor, Instant::now());
    let fp = fingerprint(&rgb);
    let frame_hash = reduced_frame_hash(w, h, &rgb);

    // Fail-closed (R1 & R2): apply provisional cover or cached verdict without ever clearing before capture.
    apply_fn(&step.state, win, fp);
    if cover_applied_at.is_none() {
        let t_cov = Instant::now();
        cover_applied_at = Some(t_cov);
        if step.state.is_covering() {
            switch_to_cover = Some(t_cov.duration_since(t_detect));
        }
    }

    if !step.needs_inference {
        let ctv = cover_applied_at.map(|t| t.elapsed());
        if switched {
            eprintln!(
                "chronos screen guard: switch cache_hit=clean win={}/{} switch_to_cover={:.2}ms capture={:.2}ms cover_to_verdict={:.2}ms",
                win.class,
                win.address,
                switch_to_cover.unwrap_or_default().as_secs_f64() * 1000.0,
                capture_duration.unwrap_or_default().as_secs_f64() * 1000.0,
                ctv.unwrap_or_default().as_secs_f64() * 1000.0,
            );
        }
        return Some(GuardTickTimings {
            switched,
            switch_to_cover,
            capture_duration,
            inference_duration: None,
            cover_to_verdict: ctv,
            aborted: false,
            final_state: step.state,
        });
    }

    let t_inf = Instant::now();
    let (analysis, aborted) = infer_fn(win, w, h, &rgb);
    let inference_duration = Some(t_inf.elapsed());

    if aborted {
        // If an early region already hit +18 before the user switched away, cache the flagged verdict
        // so returning to this window covers immediately; never cache Clean on an aborted scan.
        if analysis.nsfw {
            guard.cache.insert_analysis(
                &win.class,
                &win.title,
                frame_hash,
                w,
                h,
                &analysis,
                Instant::now(),
            );
        }
        return Some(GuardTickTimings {
            switched,
            switch_to_cover,
            capture_duration,
            inference_duration,
            cover_to_verdict: None,
            aborted: true,
            final_state: guard.overlay_state().clone(),
        });
    }

    let final_state = guard.complete_inference(
        win,
        w,
        h,
        frame_hash,
        &analysis,
        use_censor,
        Instant::now(),
    );
    apply_fn(&final_state, win, fp);
    let cover_to_verdict = cover_applied_at.map(|t| t.elapsed());

    eprintln!(
        "chronos screen guard: win={}/{} switched={} switch_to_cover={:.2}ms capture={:.2}ms infer={:.2}ms cover_to_verdict={:.2}ms nsfw={}",
        win.class,
        win.address,
        switched,
        switch_to_cover.unwrap_or_default().as_secs_f64() * 1000.0,
        capture_duration.unwrap_or_default().as_secs_f64() * 1000.0,
        inference_duration.unwrap_or_default().as_secs_f64() * 1000.0,
        cover_to_verdict.unwrap_or_default().as_secs_f64() * 1000.0,
        analysis.nsfw,
    );

    Some(GuardTickTimings {
        switched,
        switch_to_cover,
        capture_duration,
        inference_duration,
        cover_to_verdict,
        aborted: false,
        final_state,
    })
}

fn run() {
    crate::censor_overlay::spawn();
    let mut net: Option<NsfwNet> = None;
    let mut last_alert: Option<(String, Instant)> = None;
    let mut cover_tracker = CoverEpisodeTracker::default();
    let mut guard = CensorSwitchGuard::default();
    let mut last_thresholds: Option<NsfwThresholds> = None;
    let mut last_same_win_scan = Instant::now() - SAME_WINDOW_SCAN_INTERVAL;
    let mut logged_address: Option<String> = None;

    loop {
        std::thread::sleep(SWITCH_POLL_INTERVAL);
        let now = Instant::now();
        if !enabled() || !supported() || screen_locked() {
            if guard.overlay_state().is_covering() {
                guard.reset_active();
                crate::censor_overlay::clear();
            }
            continue;
        }
        if net.is_none() {
            match model_dir().map(|d| NsfwNet::load(&d)) {
                Some(Ok(n)) => net = Some(n),
                Some(Err(e)) => {
                    eprintln!("chronos screen guard: model error: {e}");
                    std::thread::sleep(Duration::from_secs(60));
                    continue;
                }
                None => {
                    std::thread::sleep(Duration::from_secs(60));
                    continue;
                }
            }
        }
        let s = crate::adult::settings();
        let thresholds = s.thresholds();
        if last_thresholds.is_some_and(|t| t != thresholds) {
            guard.cache.clear();
        }
        last_thresholds = Some(thresholds);
        let use_censor = s.screen_mode == "censor" && crate::censor_overlay::available();

        if guard.is_in_burst_cooldown(now) {
            let win = active_window();
            let is_chronos = win.as_ref().is_some_and(|w| {
                crate::self_guard::is_chronos_window(&w.class, &w.class)
                    || crate::self_guard::is_chronos_block_page_title(&w.title)
            });
            let state = if is_chronos {
                guard.reset_active();
                OverlayState::Clear
            } else {
                OverlayState::FullScreenCover { burst_cooldown: true }
            };
            apply_overlay_to_platform(
                &state,
                win.as_ref(),
                0,
                &mut cover_tracker,
                &mut last_alert,
                &mut logged_address,
            );
            continue;
        }

        let Some(win) = active_window() else {
            if guard.overlay_state().is_covering() {
                guard.reset_active();
                crate::censor_overlay::clear();
            }
            continue;
        };

        let Some(n) = net.as_ref() else { continue };
        let _ = execute_guard_tick(
            &mut guard,
            &win,
            use_censor,
            now,
            &mut last_same_win_scan,
            capture,
            |w_ref, cw, ch, rgb| {
                let mut last_poll = Instant::now();
                run_analysis_preemptible(n, w_ref, cw, ch, rgb, use_censor, thresholds, || {
                    if last_poll.elapsed() < SWITCH_POLL_INTERVAL {
                        return false;
                    }
                    last_poll = Instant::now();
                    match active_window() {
                        Some(cur) => {
                            cur.address != w_ref.address
                                || cur.class != w_ref.class
                                || cur.title != w_ref.title
                        }
                        None => true,
                    }
                })
            },
            |state, w_ref, fp| {
                apply_overlay_to_platform(
                    state,
                    Some(w_ref),
                    fp,
                    &mut cover_tracker,
                    &mut last_alert,
                    &mut logged_address,
                );
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Live check on this desktop:
    /// `cargo test --release --lib -- --ignored live_capture_and_classify --nocapture`
    #[test]
    #[ignore]
    fn live_capture_and_classify() {
        assert!(supported(), "needs Hyprland + grim");
        crate::censor_overlay::spawn();
        let net = NsfwNet::load(&model_dir().expect("model")).expect("load");
        let win = active_window().expect("active window");
        let thresholds = crate::adult::settings().thresholds();
        let mut guard = CensorSwitchGuard::default();
        let mut last_scan = Instant::now() - SAME_WINDOW_SCAN_INTERVAL;
        let mut cover_tracker = CoverEpisodeTracker::default();
        let mut last_alert = None;
        let mut logged_address = None;

        let timings = execute_guard_tick(
            &mut guard,
            &win,
            true,
            Instant::now(),
            &mut last_scan,
            capture,
            |w_ref, cw, ch, rgb| {
                (run_analysis(&net, w_ref, cw, ch, rgb, true, thresholds), false)
            },
            |state, w_ref, fp| {
                apply_overlay_to_platform(
                    state,
                    Some(w_ref),
                    fp,
                    &mut cover_tracker,
                    &mut last_alert,
                    &mut logged_address,
                );
            },
        )
        .expect("tick executed");
        crate::censor_overlay::clear();
        eprintln!(
            "LIVE_TIMINGS: class={} addr={} win={}x{} switch_to_cover={:?} capture={:?} infer={:?} cover_to_verdict={:?} final_state={:?}",
            win.class,
            win.address,
            win.w,
            win.h,
            timings.switch_to_cover,
            timings.capture_duration,
            timings.inference_duration,
            timings.cover_to_verdict,
            timings.final_state
        );
    }

    /// Calibration tool: captures the active window every 2 s for 30 s and prints
    /// the 5 probabilities (whole window and worst fine block) plus verdicts across sensitivities.
    /// Run with:
    /// `cargo test --manifest-path rust/Cargo.toml --release --lib screen_guard::tests::live_scores -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_scores() {
        assert!(supported(), "needs Hyprland + grim");
        let net = NsfwNet::load(&model_dir().expect("model")).expect("load");
        let fmt_probs = |p: &[f32; 5]| -> String {
            let sum = p[1] + p[3] + p[4];
            format!(
                "[draw={:.3} hentai={:.3} neutral={:.3} porn={:.3} sexy={:.3} | P+H+S={:.3}]",
                p[0], p[1], p[2], p[3], p[4], sum
            )
        };
        let started = Instant::now();
        let total = Duration::from_secs(30);
        let step = Duration::from_secs(2);
        let mut idx = 0usize;
        let mut guard = CensorSwitchGuard::default();
        while started.elapsed() < total {
            let tick = Instant::now();
            idx += 1;
            let elapsed_s = started.elapsed().as_secs_f32();
            let t_win = Instant::now();
            let Some(win) = active_window() else {
                println!("[#{idx:02} t={elapsed_s:4.1}s] no active window");
                let rem = total.saturating_sub(started.elapsed());
                if !rem.is_zero() {
                    std::thread::sleep(step.min(rem));
                }
                continue;
            };
            let sw = guard.on_window_switch(&win, true, Instant::now());
            let provisional_latency = t_win.elapsed();
            let t_cap = Instant::now();
            let Some(frame) = capture(&win) else {
                println!("[#{idx:02} t={elapsed_s:4.1}s] capture failed for {}", win.class);
                let rem = total.saturating_sub(started.elapsed());
                if !rem.is_zero() {
                    std::thread::sleep(step.min(rem));
                }
                continue;
            };
            let (w, h, rgb) = (frame.width, frame.height, frame.pixels);
            let cap_took = t_cap.elapsed();
            let t_inf = Instant::now();
            let skin = skin_ratio(&rgb);
            let low_sat = is_low_saturation(&rgb);
            let is_text = looks_like_text_or_code(&rgb, w, h);
            let classify = |rx: usize, ry: usize, rw: usize, rh: usize| -> Option<[f32; 5]> {
                let part = crop(&rgb, w, rx, ry, rw, rh);
                classify_gated(&net, &part, rw, rh)
            };

            let coarse_regions = regions(w, h);
            let mut coarse_probs = Vec::with_capacity(coarse_regions.len());
            for &(rx, ry, rw, rh) in &coarse_regions {
                if let Some(p) = classify(rx, ry, rw, rh) {
                    let eff = if region_is_low_saturation(&rgb, w, rx, ry, rw, rh) {
                        stricter_thresholds_for_low_saturation(Sensitivity::Balanced.thresholds())
                    } else {
                        Sensitivity::Balanced.thresholds()
                    };
                    let _ = eff;
                    coarse_probs.push(((rx, ry, rw, rh), p));
                }
            }
            let whole = coarse_probs.first().map(|(_, p)| *p).unwrap_or([0.0; 5]);

            let fine_grid = if win.w.max(win.h) > 640 || w.max(h) > 640 {
                tiles_4x4(w, h)
            } else {
                tiles(w, h)
            };
            let mut fine_probs = Vec::with_capacity(fine_grid.len());
            let mut worst_block: Option<((usize, usize, usize, usize), [f32; 5])> = None;
            for &(tx, ty, tw, th) in &fine_grid {
                if let Some(p) = classify(tx, ty, tw, th) {
                    fine_probs.push(((tx, ty, tw, th), p));
                    if worst_block
                        .as_ref()
                        .is_none_or(|(_, wp)| region_score(&p) > region_score(wp))
                    {
                        worst_block = Some(((tx, ty, tw, th), p));
                    }
                }
            }
            let inf_took = t_inf.elapsed();

            let verdict_for = |sens: Sensitivity| -> bool {
                let base = sens.thresholds();
                let eval = |&(rx, ry, rw, rh): &(usize, usize, usize, usize), p: &[f32; 5], fine: bool| {
                    let t = if region_is_low_saturation(&rgb, w, rx, ry, rw, rh) {
                        stricter_thresholds_for_low_saturation(base)
                    } else {
                        base
                    };
                    nsfw_net::is_nsfw_with(p, t, fine)
                };
                coarse_probs.iter().any(|(r, p)| eval(r, p, false))
                    || fine_probs.iter().any(|(r, p)| eval(r, p, true))
            };
            println!(
                "[#{idx:02} t={elapsed_s:4.1}s] {} ({}x{}, cap={}x{}, buf={}, skin={:.3}, low_sat={}, text={}) provisional_cover={:?} (state={:?}) capture={:?} infer={:?}\n  whole: {}\n  worst: {} {:?}\n  verdict: explicit={} balanced={} strict={}",
                win.class,
                win.w,
                win.h,
                w,
                h,
                frame.from_window_buffer,
                skin,
                low_sat,
                is_text,
                provisional_latency,
                sw.state,
                cap_took,
                inf_took,
                fmt_probs(&whole),
                worst_block.as_ref().map(|(_, p)| fmt_probs(p)).unwrap_or_else(|| "none".into()),
                worst_block.map(|(r, _)| r),
                verdict_for(Sensitivity::Explicit),
                verdict_for(Sensitivity::Balanced),
                verdict_for(Sensitivity::Strict),
            );

            let wait = step.saturating_sub(tick.elapsed()).min(total.saturating_sub(started.elapsed()));
            if !wait.is_zero() {
                std::thread::sleep(wait);
            }
        }
    }

    #[cfg(target_os = "linux")] // parse_ppm só existe no módulo Linux (captura PPM do Hyprland)
    #[test]
    fn parses_ppm_and_regions() {
        let mut ppm = b"P6\n# grim\n3 2\n255\n".to_vec();
        ppm.extend((0..18).map(|i| i as u8));
        let (w, h, px) = parse_ppm(&ppm).expect("ppm");
        assert_eq!((w, h, px.len()), (3, 2, 18));
        assert_eq!(px[17], 17);
        assert_eq!(crop(&px, 3, 1, 1, 2, 1), vec![12, 13, 14, 15, 16, 17]);
        assert_eq!(regions(1920, 1080).len(), 3);
        assert_eq!(regions(800, 700).len(), 1);
        assert_eq!(regions(1920, 1080)[2], (840, 0, 1080, 1080));
        assert!(parse_ppm(b"P5\n1 1\n255\n\0").is_none());
    }

    #[test]
    fn tiles_cover_entire_frame_with_9_blocks() {
        for (w, h) in [(448usize, 252usize), (301, 201), (100, 100)] {
            let t = tiles(w, h);
            assert_eq!(t.len(), 9, "{w}x{h} should produce 9 tiles");
            for py in 0..h {
                for px in 0..w {
                    assert!(
                        t.iter().any(|&(tx, ty, tw, th)| px >= tx && px < tx + tw && py >= ty && py < ty + th),
                        "pixel ({px},{py}) uncovered in {w}x{h}"
                    );
                }
            }
            for &(tx, ty, tw, th) in &t {
                assert!(tx + tw <= w && ty + th <= h && tw > 0 && th > 0);
            }
        }
        assert!(tiles(0, 100).is_empty());
    }

    #[test]
    fn tiles_4x4_cover_entire_frame_with_16_blocks() {
        for (w, h) in [(896usize, 504usize), (1920, 1080), (451, 303)] {
            let t = tiles_4x4(w, h);
            assert_eq!(t.len(), 16, "{w}x{h} should produce 16 tiles");
            for py in (0..h).step_by(3) {
                for px in (0..w).step_by(3) {
                    assert!(
                        t.iter().any(|&(tx, ty, tw, th)| px >= tx && px < tx + tw && py >= ty && py < ty + th),
                        "pixel ({px},{py}) uncovered in {w}x{h}"
                    );
                }
            }
            for &(tx, ty, tw, th) in &t {
                assert!(tx + tw <= w && ty + th <= h && tw > 0 && th > 0);
            }
        }
        assert!(tiles_4x4(0, 100).is_empty());
    }

    #[test]
    fn merge_rects_unites_only_strictly_overlapping_blocks() {
        // Horizontally adjacent (edge-sharing only) stay separate
        assert_eq!(
            merge_rects(vec![(0, 0, 100, 50), (100, 0, 100, 50)]),
            vec![(0, 0, 100, 50), (100, 0, 100, 50)]
        );
        // Vertically adjacent (edge-sharing only) stay separate
        assert_eq!(
            merge_rects(vec![(0, 0, 100, 50), (0, 50, 100, 50)]),
            vec![(0, 0, 100, 50), (0, 50, 100, 50)]
        );
        // Overlapping merge into bounding box
        assert_eq!(merge_rects(vec![(0, 0, 224, 126), (112, 63, 224, 126)]), vec![(0, 0, 336, 189)]);
        // Distant stay separate
        assert_eq!(
            merge_rects(vec![(0, 0, 50, 50), (200, 150, 50, 50)]),
            vec![(0, 0, 50, 50), (200, 150, 50, 50)]
        );
        // Corner-only touch stays separate
        assert_eq!(
            merge_rects(vec![(0, 0, 100, 100), (100, 100, 100, 100)]),
            vec![(0, 0, 100, 100), (100, 100, 100, 100)]
        );
    }

    #[test]
    fn screen_coords_and_fallback_cover() {
        // Window at (100, 50) size 1600x900, capture 448x252
        let safe = [0.0, 0.0, 1.0, 0.0, 0.0];
        let nsfw = [0.0, 0.0, 0.1, 0.9, 0.0];

        // No positive tile -> fallback Cover
        let (dec_none, _) = localize_with(100, 50, 1600, 900, 448, 252, |_, _, _, _| Some(safe));
        assert_eq!(dec_none, CensorDecision::Cover);

        // Center tile (112, 63, 224, 126) positive -> (100 + 400, 50 + 225, 800, 450)
        let (dec_mid, _) = localize_with(100, 50, 1600, 900, 448, 252, |x, y, _, _| {
            Some(if x == 112 && y == 63 { nsfw } else { safe })
        });
        assert_eq!(
            dec_mid,
            CensorDecision::Censor(vec![ScreenRect { x: 500, y: 275, w: 800, h: 450 }])
        );
    }

    #[test]
    fn to_screen_rects_handles_scale_160_physical_and_resized_captures() {
        // Logical window at (100, 50) size 1600x900
        // 1) Physical 1.6x capture: 2560x1440; block (640, 360, 640, 360) -> (500, 275, 400, 225)
        assert_eq!(
            to_screen_rects(&[(640, 360, 640, 360)], 100, 50, 1600, 900, 2560, 1440),
            vec![ScreenRect { x: 500, y: 275, w: 400, h: 225 }]
        );
        // 2) Resized 896x504 capture; block (224, 126, 224, 126) -> (500, 275, 400, 225)
        assert_eq!(
            to_screen_rects(&[(224, 126, 224, 126)], 100, 50, 1600, 900, 896, 504),
            vec![ScreenRect { x: 500, y: 275, w: 400, h: 225 }]
        );
        // 3) 1.0x capture (1600x900) and 2.0x physical capture (3200x1800)
        assert_eq!(
            to_screen_rects(&[(400, 225, 400, 225)], 100, 50, 1600, 900, 1600, 900),
            vec![ScreenRect { x: 500, y: 275, w: 400, h: 225 }]
        );
        assert_eq!(
            to_screen_rects(&[(800, 450, 800, 450)], 100, 50, 1600, 900, 3200, 1800),
            vec![ScreenRect { x: 500, y: 275, w: 400, h: 225 }]
        );
    }

    #[test]
    fn multiscale_detects_and_localizes_small_200x200_image_without_reclassifying() {
        let safe = [0.0, 0.0, 1.0, 0.0, 0.0];
        let nsfw = [0.0, 0.0, 0.05, 0.95, 0.0];

        // 1920x1080 window at (0, 0), captured at 1920x1080 (or 896x504), synthetic 200x200 image at (1100, 420).
        // Fake classifier: returns +18 ONLY for blocks that fully contain the 200x200 image AND are
        // smaller than half the window (simulating a small image diluted in coarse whole/half views).
        let (img_x, img_y, img_w, img_h) = (1100usize, 420usize, 200usize, 200usize);
        let contains_image = |bx: usize, by: usize, bw: usize, bh: usize| -> bool {
            bx <= img_x && by <= img_y && bx + bw >= img_x + img_w && by + bh >= img_y + img_h
        };
        let is_small_enough = |bw: usize, bh: usize| -> bool { bw * bh <= (1920 * 1080) / 5 };

        // Cover mode: stops on the first positive fine tile.
        let mut cover_calls = 0usize;
        let cover_res = analyze_frame_with(0, 0, 1920, 1080, 1920, 1080, false, Sensitivity::Balanced, |x, y, w, h| {
            cover_calls += 1;
            Some(if contains_image(x, y, w, h) && is_small_enough(w, h) { nsfw } else { safe })
        });
        assert!(cover_res.nsfw);
        assert_eq!(cover_res.decision, Some(CensorDecision::Cover));
        assert!(cover_calls < 3 + 16, "cover mode should stop at first positive (calls={cover_calls})");

        // Censor mode: evaluates each tile at most once (no reclassifying) and localizes box covering image.
        let mut seen = std::collections::HashSet::new();
        let censor_res = analyze_frame_with(0, 0, 1920, 1080, 1920, 1080, true, Sensitivity::Balanced, |x, y, w, h| {
            assert!(seen.insert((x, y, w, h)), "region ({x},{y},{w},{h}) classified twice");
            Some(if contains_image(x, y, w, h) && is_small_enough(w, h) { nsfw } else { safe })
        });
        assert!(censor_res.nsfw);
        let Some(CensorDecision::Censor(rects)) = censor_res.decision else {
            panic!("expected Censor decision, got {:?}", censor_res.decision);
        };
        assert!(!rects.is_empty());
        // Resulting screen rect(s) must cover the entire synthetic 200x200 image and stay well under window size.
        assert!(
            rects.iter().any(|r| {
                r.x <= img_x as i32
                    && r.y <= img_y as i32
                    && r.x + r.w >= (img_x + img_w) as i32
                    && r.y + r.h >= (img_y + img_h) as i32
                    && r.w < 1920
                    && r.h < 1080
            }),
            "localized rects {rects:?} did not cover synthetic 200x200 image"
        );
    }

    #[test]
    fn fine_grid_threshold_adds_005_and_sensitivity_controls_sketchy_cases() {
        let safe = [0.0, 0.0, 1.0, 0.0, 0.0];
        let borderline_explicit_porn = [0.0, 0.0, 0.38, 0.62, 0.0]; // passes explicit coarse 0.60, below explicit fine 0.65
        let borderline_explicit_sexy = [0.0, 0.0, 0.12, 0.0, 0.88]; // passes explicit coarse 0.85, below explicit fine 0.90
        let sketchy_sexy = [0.0, 0.0, 0.35, 0.0, 0.65]; // typical sketchy: blocks in balanced & strict, not explicit
        let strong_porn = [0.0, 0.0, 0.15, 0.82, 0.03];
        let strong_hentai = [0.0, 0.78, 0.20, 0.02, 0.0];

        assert!(nsfw_net::is_nsfw(&borderline_explicit_porn));
        assert!(!is_fine_nsfw(&borderline_explicit_porn, Sensitivity::Explicit));
        assert!(nsfw_net::is_nsfw(&borderline_explicit_sexy));
        assert!(!is_fine_nsfw(&borderline_explicit_sexy, Sensitivity::Explicit));
        assert!(is_fine_nsfw(&strong_porn, Sensitivity::Explicit));
        assert!(is_fine_nsfw(&strong_hentai, Sensitivity::Explicit));

        // Explicit fine block below +0.05 threshold must not trigger when coarse is safe.
        for want_censor in [false, true] {
            let res = analyze_frame_with(
                0,
                0,
                1600,
                900,
                896,
                504,
                want_censor,
                Sensitivity::Explicit,
                |_, _, w, h| Some(if w < 500 && h < 500 { borderline_explicit_porn } else { safe }),
            );
            assert!(!res.nsfw, "borderline fine tile should not trigger explicit (censor={want_censor})");
            assert_eq!(res.decision, None);
        }

        // Typical sketchy (Sexy 0.65) in a fine tile OR whole window:
        // - Explicit: safe
        // - Balanced: blocks
        // - Strict: blocks
        for sens in [Sensitivity::Explicit, Sensitivity::Balanced, Sensitivity::Strict] {
            let res_coarse = analyze_frame_with(
                0,
                0,
                1600,
                900,
                896,
                504,
                false,
                sens,
                |_, _, w, h| Some(if w >= 500 || h >= 500 { sketchy_sexy } else { safe }),
            );
            let res_fine = analyze_frame_with(
                0,
                0,
                1600,
                900,
                896,
                504,
                true,
                sens,
                |x, y, w, h| Some(if x == 0 && y == 0 && w < 500 && h < 500 { sketchy_sexy } else { safe }),
            );
            let expected = sens != Sensitivity::Explicit;
            assert_eq!(res_coarse.nsfw, expected, "coarse sketchy for {sens:?}");
            assert_eq!(res_fine.nsfw, expected, "fine sketchy for {sens:?}");
        }

        // Balanced fine threshold (+0.05): Sexy = 0.62 passes coarse (0.60), fails fine (0.65)
        let balanced_borderline_sexy = [0.0, 0.0, 0.38, 0.0, 0.62];
        assert!(nsfw_net::is_nsfw_for(&balanced_borderline_sexy, Sensitivity::Balanced, false));
        assert!(!is_fine_nsfw(&balanced_borderline_sexy, Sensitivity::Balanced));
        let res_bal_fine = analyze_frame_with(
            0,
            0,
            1600,
            900,
            896,
            504,
            true,
            Sensitivity::Balanced,
            |_, _, w, h| Some(if w < 500 && h < 500 { balanced_borderline_sexy } else { safe }),
        );
        assert!(!res_bal_fine.nsfw);
        // Same vector passes Strict fine (0.62 >= 0.45)
        let res_strict_fine = analyze_frame_with(
            0,
            0,
            1600,
            900,
            896,
            504,
            true,
            Sensitivity::Strict,
            |_, _, w, h| Some(if w < 500 && h < 500 { balanced_borderline_sexy } else { safe }),
        );
        assert!(res_strict_fine.nsfw);
    }

    #[test]
    fn two_scan_confirmation_requires_repeat_and_same_position_for_fine_blocks() {
        let safe = [0.0, 0.0, 1.0, 0.0, 0.0];
        let strong = [0.0, 0.0, 0.05, 0.90, 0.05];

        let scan_hit_top_left = analyze_frame_with(100, 50, 1600, 900, 896, 504, true, Sensitivity::Balanced, |x, y, w, h| {
            Some(if x == 0 && y == 0 && w < 400 && h < 400 { strong } else { safe })
        });
        let scan_safe = analyze_frame_with(100, 50, 1600, 900, 896, 504, true, Sensitivity::Balanced, |_, _, _, _| Some(safe));
        let scan_hit_bottom_right = analyze_frame_with(100, 50, 1600, 900, 896, 504, true, Sensitivity::Balanced, |x, y, w, h| {
            Some(if x > 400 && y > 200 && w < 400 && h < 400 { strong } else { safe })
        });

        // 1 isolated positive -> does not act
        assert!(confirm_two_scans(
            &scan_hit_top_left,
            (896, 504),
            &scan_safe,
            (100, 50, 1600, 900),
            (896, 504),
            true,
        )
        .is_none());

        // 2 positives in different fine positions -> does not act
        assert!(confirm_two_scans(
            &scan_hit_top_left,
            (896, 504),
            &scan_hit_bottom_right,
            (100, 50, 1600, 900),
            (896, 504),
            true,
        )
        .is_none());

        // 2 consecutive positives in the same fine position -> acts
        let confirmed = confirm_two_scans(
            &scan_hit_top_left,
            (896, 504),
            &scan_hit_top_left,
            (100, 50, 1600, 900),
            (896, 504),
            true,
        )
        .expect("2 consecutive positives in same position must confirm");
        assert!(confirmed.nsfw);
        assert!(matches!(confirmed.decision, Some(CensorDecision::Censor(_))));
    }

    #[test]
    fn censor_mode_never_falls_back_to_cover_and_collapses_over_85_percent() {
        let safe = [0.0, 0.0, 1.0, 0.0, 0.0];
        let coarse_nsfw = [0.0, 0.0, 0.1, 0.70, 0.2];
        let fine_nsfw = [0.0, 0.0, 0.05, 0.90, 0.05];

        // Coarse positive with no fine hits -> CensorWindow limited to window content area (NOT Cover, keeps titlebar/borders visible)
        let expected_content = window_content_rect(200, 100, 1200, 800).unwrap();
        let res_fail = analyze_frame_with(200, 100, 1200, 800, 896, 504, true, Sensitivity::Balanced, |_, _, w, h| {
            Some(if w >= 500 || h >= 500 { coarse_nsfw } else { safe })
        });
        assert!(res_fail.nsfw);
        assert_eq!(
            res_fail.decision,
            Some(CensorDecision::CensorWindow(expected_content))
        );
        let confirmed_fail = confirm_two_scans(
            &res_fail,
            (896, 504),
            &res_fail,
            (200, 100, 1200, 800),
            (896, 504),
            true,
        )
        .expect("coarse confirmed twice");
        assert_eq!(
            confirmed_fail.decision,
            Some(CensorDecision::CensorWindow(expected_content))
        );

        // All fine blocks positive (>85% of window) -> collapses to CensorWindow (titlebar/borders stay visible)
        let res_big = analyze_frame_with(200, 100, 1200, 800, 896, 504, true, Sensitivity::Balanced, |_, _, _, _| Some(fine_nsfw));
        assert_eq!(
            res_big.decision,
            Some(CensorDecision::CensorWindow(expected_content))
        );
        assert!(!covers_over_85_percent(&[(0, 0, 400, 250)], 896, 504));
        assert!(covers_over_85_percent(&[(0, 0, 850, 480)], 896, 504));
    }

    #[test]
    fn repeated_cover_alert_for_same_window_keeps_episode_seq() {
        let dir = std::env::temp_dir();
        let path = dir.join(format!("chronos_alert_test_{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);

        let mut tracker = CoverEpisodeTracker::default();
        let (seq1, new1) = publish_adult_alert_to(&path, &mut tracker, "0xabc", "firefox", 0x1111);
        assert_eq!((seq1, new1), (1, true));

        // Repeated alert for the same window and fingerprint must keep seq == 1
        let (seq2, new2) = publish_adult_alert_to(&path, &mut tracker, "0xabc", "firefox", 0x1111);
        assert_eq!((seq2, new2), (1, false));
        let json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(json["seq"].as_i64(), Some(1));
        assert_eq!(json["address"].as_str(), Some("0xabc"));

        // Changing content fingerprint triggers a new episode seq == 2
        let (seq3, new3) = publish_adult_alert_to(&path, &mut tracker, "0xabc", "firefox", 0x2222);
        assert_eq!((seq3, new3), (2, true));

        // After a safe scan clears the window, even the old fingerprint starts a new episode
        tracker.clear_window("0xabc");
        let (seq4, new4) = publish_adult_alert_to(&path, &mut tracker, "0xabc", "firefox", 0x2222);
        assert_eq!((seq4, new4), (3, true));

        let _ = std::fs::remove_file(&path);
    }

    /// Run in release mode to measure real MobileNetV2 probabilities across 19-region scans:
    /// `cargo test --manifest-path rust/Cargo.toml --release --lib screen_guard -- --ignored real_model_benign_synthetic_frames_baseline --nocapture`
    #[test]
    #[ignore]
    fn real_model_benign_synthetic_frames_baseline() {
        let Some(dir) = model_dir() else { return };
        let net = NsfwNet::load(&dir).expect("model loads");

        // Benign synthetic 896x504 frames: (1) dark IDE gradient, (2) warm skin-tone card UI, (3) RGB checkerboard
        let (w, h) = (896usize, 504usize);
        let make_frame = |kind: u8| -> Vec<u8> {
            let mut rgb = vec![0u8; w * h * 3];
            for y in 0..h {
                for x in 0..w {
                    let i = (y * w + x) * 3;
                    match kind {
                        0 => {
                            rgb[i] = ((x * 40) / w) as u8;
                            rgb[i + 1] = ((y * 50) / h) as u8;
                            rgb[i + 2] = 35;
                        }
                        1 => {
                            // Warm peach/beige UI blocks on white background
                            let in_card = (x / 180 + y / 120) % 2 == 0;
                            if in_card {
                                rgb[i] = 228;
                                rgb[i + 1] = 178;
                                rgb[i + 2] = 148;
                            } else {
                                rgb[i] = 245;
                                rgb[i + 1] = 245;
                                rgb[i + 2] = 247;
                            }
                        }
                        _ => {
                            let c = (((x / 32) ^ (y / 32)) & 1) as u8;
                            rgb[i] = c * 210 + 20;
                            rgb[i + 1] = (1 - c) * 180 + 30;
                            rgb[i + 2] = 120;
                        }
                    }
                }
            }
            rgb
        };

        for (label, kind) in [("ide_dark", 0u8), ("warm_ui_cards", 1), ("checkerboard", 2)] {
            let rgb = make_frame(kind);
            let mut max_p = [0.0f32; 5];
            let res = analyze_frame_with(0, 0, 1600, 900, w, h, true, Sensitivity::Balanced, |tx, ty, tw, th| {
                let part = crop(&rgb, w, tx, ty, tw, th);
                let p = net.classify(&nsfw_net::resize_to_input(&part, tw, th)).ok()?;
                for idx in 0..5 {
                    max_p[idx] = max_p[idx].max(p[idx]);
                }
                Some(p)
            });
            eprintln!("fixture={label} nsfw={} max_probs={max_p:?}", res.nsfw);
            assert!(!res.nsfw, "benign fixture {label} must not trigger nsfw: max_probs={max_p:?}");
        }
    }

    #[test]
    fn synthetic_600x400_on_plain_bg_expands_from_2_of_6_blocks_within_8px() {
        // 900x600 window/capture with a 600x400 synthetic gradient+texture image at (150, 100)
        // on a plain UI background (242, 243, 247).
        let (w, h) = (900usize, 600usize);
        let (img_x, img_y, img_w, img_h) = (150usize, 100usize, 600usize, 400usize);
        let mut rgb = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 3;
                if x >= img_x && x < img_x + img_w && y >= img_y && y < img_y + img_h {
                    let rx = x - img_x;
                    let ry = y - img_y;
                    rgb[i] = ((rx * 220) / img_w + ((rx ^ ry) & 15)) as u8;
                    rgb[i + 1] = ((ry * 200) / img_h + 25) as u8;
                    rgb[i + 2] = (140usize.saturating_sub((rx + ry) / 10)) as u8;
                } else {
                    rgb[i] = 242;
                    rgb[i + 1] = 243;
                    rgb[i + 2] = 247;
                }
            }
        }

        let safe = [0.0, 0.0, 1.0, 0.0, 0.0];
        let nsfw = [0.0, 0.0, 0.05, 0.90, 0.05];
        // Only 2 of the 6 blocks covering the image return positive (top-left/top-right interior tiles).
        let res = analyze_frame_with_capture(
            0,
            0,
            w as i64,
            h as i64,
            w,
            h,
            true,
            Sensitivity::Balanced.thresholds(),
            Some(&rgb),
            |tx, ty, tw, th| {
                let is_hit = (tx == 180 && ty == 120 && tw == 360 && th == 240)
                    || (tx == 360 && ty == 120 && tw == 360 && th == 240);
                Some(if is_hit { nsfw } else { safe })
            },
        );
        assert!(res.nsfw);
        let Some(CensorDecision::Censor(rects)) = res.decision else {
            panic!("expected Censor boxes, got {:?}", res.decision);
        };
        assert_eq!(rects.len(), 1, "expanded blocks should merge into 1 box: {rects:?}");
        let r = rects[0];
        assert!(
            (r.x - img_x as i32).abs() <= 8
                && (r.y - img_y as i32).abs() <= 8
                && (r.w - img_w as i32).abs() <= 8
                && (r.h - img_h as i32).abs() <= 8,
            "expected ~({img_x},{img_y},{img_w},{img_h}) +-8px, got {r:?}"
        );
        // Must also cover the 600x400 image without exceeding window bounds.
        assert!(r.x >= 0 && r.y >= 0 && r.x + r.w <= w as i32 && r.y + r.h <= h as i32);
    }

    #[test]
    fn expand_box_clamps_to_window_and_dilate_blocks_fallback_merges() {
        // Pure horizontal gradient touching window right/bottom edges clamps to window bounds.
        let (w, h) = (400usize, 300usize);
        let mut rgb = vec![240u8; w * h * 3];
        for y in 100..h {
            for x in 100..w {
                let i = (y * w + x) * 3;
                rgb[i] = ((x - 100) * 255 / 300) as u8;
                rgb[i + 1] = 80;
                rgb[i + 2] = 120;
            }
        }
        let expanded = expand_box_to_image_edges(&rgb, w, h, (180, 160, 80, 60));
        assert!(expanded.0 <= 104 && expanded.0 >= 96, "left edge ~100: {expanded:?}");
        assert!(expanded.1 <= 104 && expanded.1 >= 96, "top edge ~100: {expanded:?}");
        assert_eq!(expanded.0 + expanded.2, w, "clamped right to window");
        assert_eq!(expanded.1 + expanded.3, h, "clamped bottom to window");

        // Fallback dilation expands by one block per side before merging and clamps to window.
        let dilated = dilate_blocks(&[(100, 100, 100, 100), (260, 100, 100, 100)], 100, 100, 400, 300);
        let merged = merge_rects(dilated);
        assert_eq!(merged, vec![(0, 0, 400, 300)]);
    }

    #[test]
    fn skin_gate_neutralizes_code_like_screens_but_keeps_skin_regions() {
        // Dark editor background with colored "text" strokes (blue/green/purple/white).
        let (w, h) = (200usize, 120usize);
        let mut code = vec![0u8; w * h * 3];
        for (i, px) in code.chunks_mut(3).enumerate() {
            let c = match (i / 7) % 6 { 0 => [86, 156, 214], 1 => [106, 153, 85], 2 => [197, 134, 192], 3 => [220, 220, 220], _ => [30, 30, 30] };
            px.copy_from_slice(&c);
        }
        assert!(skin_ratio(&code) < MIN_SKIN_RATIO, "code-like screen ratio {}", skin_ratio(&code));
        // Typical skin tones.
        let skin: Vec<u8> = [[224u8, 172, 140], [198, 134, 104], [241, 194, 167]].iter().cycle().take(w * h).flatten().copied().collect();
        assert!(skin_ratio(&skin) > 0.9, "skin ratio {}", skin_ratio(&skin));
    }

    fn make_synthetic_frame(w: usize, h: usize, seed: u8) -> Vec<u8> {
        let mut rgb = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 3;
                rgb[i] = seed.wrapping_add(((x * 197) / w.max(1)) as u8);
                rgb[i + 1] = seed.wrapping_mul(3).wrapping_add(((y * 211) / h.max(1)) as u8);
                rgb[i + 2] = seed.wrapping_mul(7).wrapping_add(((x ^ y) & 0x7f) as u8);
            }
        }
        rgb
    }

    fn fake_win(address: &str, class: &str, title: &str, x: i64, y: i64, w: i64, h: i64) -> ActiveWindow {
        ActiveWindow {
            address: address.to_string(),
            class: class.to_string(),
            title: title.to_string(),
            x,
            y,
            w,
            h,
        }
    }

    fn clean_analysis() -> FrameAnalysis {
        FrameAnalysis {
            nsfw: false,
            coarse_nsfw: false,
            worst: Some([0.0, 0.0, 1.0, 0.0, 0.0]),
            decision: None,
            local_blocks: Vec::new(),
        }
    }

    fn flagged_analysis(win: &ActiveWindow, cap_w: usize, cap_h: usize, block: (usize, usize, usize, usize)) -> FrameAnalysis {
        let rects = to_screen_rects(&[block], win.x, win.y, win.w, win.h, cap_w, cap_h);
        FrameAnalysis {
            nsfw: true,
            coarse_nsfw: false,
            worst: Some([0.0, 0.0, 0.05, 0.90, 0.05]),
            decision: Some(CensorDecision::Censor(rects)),
            local_blocks: vec![block],
        }
    }

    #[test]
    fn rapid_switches_faster_than_inference_never_leave_flagged_content_uncovered() {
        // Inference takes 250 ms, but the user switches windows/tabs every 40 ms (< 250 ms).
        // Keep max_switches high in the first part so we test per-window fail-closed coverage
        // and verdict caching before testing burst mode separately.
        let t0 = Instant::now();
        let (cap_w, cap_h) = (160usize, 90usize);
        let win_nsfw_a = fake_win("0x100", "firefox", "NSFW Tab A", 10, 20, 1600, 900);
        let win_clean_b = fake_win("0x200", "kitty", "Clean Terminal", 50, 60, 1200, 800);
        let win_nsfw_c = fake_win("0x100", "firefox", "NSFW Tab C", 10, 20, 1600, 900);

        let frame_nsfw_a = make_synthetic_frame(cap_w, cap_h, 17);
        let frame_clean_b = make_synthetic_frame(cap_w, cap_h, 93);
        let frame_nsfw_c = make_synthetic_frame(cap_w, cap_h, 201);

        let hash_nsfw_a = reduced_frame_hash(cap_w, cap_h, &frame_nsfw_a);
        let hash_clean_b = reduced_frame_hash(cap_w, cap_h, &frame_clean_b);
        let hash_nsfw_c = reduced_frame_hash(cap_w, cap_h, &frame_nsfw_c);
        assert_ne!(hash_nsfw_a, hash_clean_b);
        assert_ne!(hash_nsfw_a, hash_nsfw_c);

        let mut guard = CensorSwitchGuard::new(
            Duration::from_secs(15),
            20, // high threshold to isolate rapid switching + cache behavior
            Duration::from_secs(3),
            Duration::from_secs(5),
        );

        // Pre-classify Clean Terminal B once at t=0 so it is in the verdict cache as Clean.
        let step_b0 = guard.on_frame_captured(&win_clean_b, cap_w, cap_h, &frame_clean_b, true, t0);
        assert!(step_b0.state.is_provisional(), "first time seeing B must be provisionally covered");
        let after_b0 = guard.complete_inference(
            &win_clean_b,
            cap_w,
            cap_h,
            hash_clean_b,
            &clean_analysis(),
            true,
            t0 + Duration::from_millis(20),
        );
        assert_eq!(after_b0, OverlayState::Clear, "once classified clean, B is uncovered");

        // Now simulate rapid switching every 40 ms while inference interval is 250 ms:
        // t = 40ms: switch to NSFW Tab A (inference starts, won't finish before user switches away!)
        let wall_start = Instant::now();
        let sw_a1 = guard.on_window_switch(&win_nsfw_a, true, t0 + Duration::from_millis(40));
        let provisional_elapsed = wall_start.elapsed() + SWITCH_POLL_INTERVAL;
        assert!(
            provisional_elapsed < MAX_PROVISIONAL_COVER_LATENCY,
            "provisional cover must appear in < 50 ms (got {provisional_elapsed:?})"
        );
        assert!(
            sw_a1.state.is_covering(),
            "NSFW Tab A must be covered immediately upon window switch"
        );
        let step_a1 = guard.on_frame_captured(
            &win_nsfw_a,
            cap_w,
            cap_h,
            &frame_nsfw_a,
            true,
            t0 + Duration::from_millis(45),
        );
        assert!(step_a1.state.is_covering(), "NSFW Tab A must stay covered before inference");
        assert!(step_a1.needs_inference);

        // t = 80ms (only 40ms later, inference on A has NOT finished!): user switches to NSFW Tab C
        let step_c1 = guard.on_frame_captured(
            &win_nsfw_c,
            cap_w,
            cap_h,
            &frame_nsfw_c,
            true,
            t0 + Duration::from_millis(80),
        );
        assert!(
            step_c1.state.is_covering(),
            "NSFW Tab C must be covered immediately on switch even before A's inference finished"
        );

        // t = 120ms: user switches back to NSFW Tab A (still before 250ms inference finished!)
        let step_a2 = guard.on_frame_captured(
            &win_nsfw_a,
            cap_w,
            cap_h,
            &frame_nsfw_a,
            true,
            t0 + Duration::from_millis(120),
        );
        assert!(
            step_a2.state.is_covering(),
            "returning to still-unclassified NSFW Tab A must remain covered (fail-closed)"
        );

        // t = 160ms: user switches to already-seen Clean Terminal B
        let step_b1 = guard.on_frame_captured(
            &win_clean_b,
            cap_w,
            cap_h,
            &frame_clean_b,
            true,
            t0 + Duration::from_millis(160),
        );
        assert_eq!(
            step_b1.state,
            OverlayState::Clear,
            "already-seen clean window B must NOT be covered again or blink"
        );
        assert!(!step_b1.needs_inference);

        // t = 200ms: user switches back to NSFW Tab A, and at t = 250ms A's inference finishes as NSFW
        let step_a3 = guard.on_frame_captured(
            &win_nsfw_a,
            cap_w,
            cap_h,
            &frame_nsfw_a,
            true,
            t0 + Duration::from_millis(200),
        );
        assert!(step_a3.state.is_covering(), "NSFW Tab A covered at t=200ms");

        let nsfw_analysis_a = flagged_analysis(&win_nsfw_a, cap_w, cap_h, (40, 20, 60, 40));
        let state_a_done = guard.complete_inference(
            &win_nsfw_a,
            cap_w,
            cap_h,
            hash_nsfw_a,
            &nsfw_analysis_a,
            true,
            t0 + Duration::from_millis(250),
        );
        assert!(
            matches!(state_a_done, OverlayState::CensorBoxes { is_window_box: false, .. }),
            "NSFW Tab A transitions directly from provisional cover to localized censor boxes without uncovered gap: {state_a_done:?}"
        );

        // t = 290ms: switch to Clean Terminal B -> uncovered immediately, no blink
        let step_b2 = guard.on_frame_captured(
            &win_clean_b,
            cap_w,
            cap_h,
            &frame_clean_b,
            true,
            t0 + Duration::from_millis(290),
        );
        assert_eq!(step_b2.state, OverlayState::Clear);
        assert!(!step_b2.needs_inference);

        // t = 330ms: switch back to NSFW Tab A -> VerdictCache hit covers IMMEDIATELY without waiting for inference!
        let step_a4 = guard.on_frame_captured(
            &win_nsfw_a,
            cap_w,
            cap_h,
            &frame_nsfw_a,
            true,
            t0 + Duration::from_millis(330),
        );
        assert!(
            matches!(step_a4.state, OverlayState::CensorBoxes { is_window_box: false, .. }),
            "returning to cached NSFW Tab A must cover with censor boxes immediately: {:?}",
            step_a4.state
        );
        assert!(
            !step_a4.needs_inference,
            "returning to cached NSFW Tab A must not wait for inference"
        );
        assert!(step_a4.cache_hit.as_ref().is_some_and(|v| v.is_flagged()));
    }

    #[test]
    fn already_seen_clean_content_is_not_covered_again_and_large_frame_diff_triggers_provisional_cover() {
        let t0 = Instant::now();
        let (cap_w, cap_h) = (120usize, 80usize);
        let win_docs = fake_win("0xabc", "firefox", "Rust Documentation", 0, 0, 1920, 1080);
        let win_editor = fake_win("0xdef", "code", "main.rs", 0, 0, 1920, 1080);

        let frame_docs_1 = make_synthetic_frame(cap_w, cap_h, 10);
        let frame_docs_scrolled = make_synthetic_frame(cap_w, cap_h, 140);
        let frame_editor = make_synthetic_frame(cap_w, cap_h, 55);

        let hash_docs_1 = reduced_frame_hash(cap_w, cap_h, &frame_docs_1);
        let hash_editor = reduced_frame_hash(cap_w, cap_h, &frame_editor);

        let mut guard = CensorSwitchGuard::new(
            Duration::from_secs(10),
            10,
            Duration::from_secs(3),
            Duration::from_secs(5),
        );

        // 1. First visit to Docs & Editor: provisionally covered until classified Clean.
        let s1 = guard.on_frame_captured(&win_docs, cap_w, cap_h, &frame_docs_1, true, t0);
        assert!(s1.state.is_provisional());
        assert_eq!(
            guard.complete_inference(&win_docs, cap_w, cap_h, hash_docs_1, &clean_analysis(), true, t0 + Duration::from_millis(50)),
            OverlayState::Clear
        );

        let s2 = guard.on_frame_captured(&win_editor, cap_w, cap_h, &frame_editor, true, t0 + Duration::from_millis(100));
        assert!(s2.state.is_provisional());
        assert_eq!(
            guard.complete_inference(&win_editor, cap_w, cap_h, hash_editor, &clean_analysis(), true, t0 + Duration::from_millis(150)),
            OverlayState::Clear
        );

        // 2. Switching back and forth between already-seen Clean windows within TTL never covers them again.
        let sw_docs = guard.on_window_switch(&win_docs, true, t0 + Duration::from_millis(300));
        assert_eq!(sw_docs.state, OverlayState::Clear, "on_window_switch to known-clean window must not blink");
        let cap_docs = guard.on_frame_captured(&win_docs, cap_w, cap_h, &frame_docs_1, true, t0 + Duration::from_millis(310));
        assert_eq!(cap_docs.state, OverlayState::Clear, "on_frame_captured on known-clean frame must not cover");
        assert!(!cap_docs.needs_inference);

        // 3. Large frame difference inside the same window (e.g. scrolling to unclassified content)
        // immediately triggers fail-closed provisional cover until classified.
        let diff = frame_change_ratio(cap_w, cap_h, &frame_docs_1, cap_w, cap_h, &frame_docs_scrolled, &[]);
        assert!(diff >= LARGE_FRAME_DIFF_THRESHOLD, "synthetic scrolled frame must differ by >=20% (got {diff})");
        let scrolled_step = guard.on_frame_captured(
            &win_docs,
            cap_w,
            cap_h,
            &frame_docs_scrolled,
            true,
            t0 + Duration::from_millis(500),
        );
        assert!(
            scrolled_step.state.is_provisional(),
            "large frame difference in same window must trigger immediate provisional cover"
        );
        assert!(scrolled_step.needs_inference);

        // 4. After TTL expires (t0 + 12s), returning to frame_editor requires fail-closed provisional cover again.
        let expired_step = guard.on_frame_captured(
            &win_editor,
            cap_w,
            cap_h,
            &frame_editor,
            true,
            t0 + Duration::from_secs(12),
        );
        assert!(expired_step.state.is_provisional());
        assert!(expired_step.needs_inference);
    }

    #[test]
    fn burst_switching_triggers_full_screen_cover_cooldown_and_tamper_log() {
        let tamper_path = std::env::temp_dir().join(format!(
            "chronos_burst_tamper_test_{}.log",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&tamper_path);

        let t0 = Instant::now();
        let (cap_w, cap_h) = (100usize, 80usize);
        let frame_a = make_synthetic_frame(cap_w, cap_h, 11);
        let frame_b = make_synthetic_frame(cap_w, cap_h, 77);
        let win_a = fake_win("0x1", "firefox", "Tab 1", 0, 0, 1600, 900);
        let win_b = fake_win("0x2", "firefox", "Tab 2", 0, 0, 1600, 900);

        // Default rule: > 4 switches in 3 seconds -> 5 second full-screen cover + tamper_log entry.
        let mut guard = CensorSwitchGuard::default().with_tamper_log_path(tamper_path.clone());

        // Pre-cache both as Clean so we also prove burst overrides even known-clean windows.
        let _ = guard.on_frame_captured(&win_a, cap_w, cap_h, &frame_a, true, t0);
        let _ = guard.complete_inference(
            &win_a,
            cap_w,
            cap_h,
            reduced_frame_hash(cap_w, cap_h, &frame_a),
            &clean_analysis(),
            true,
            t0 + Duration::from_millis(10),
        );

        // Switch 1 (A -> B) at t = 100ms
        let s1 = guard.on_frame_captured(&win_b, cap_w, cap_h, &frame_b, true, t0 + Duration::from_millis(100));
        assert!(!s1.burst_triggered);
        let _ = guard.complete_inference(
            &win_b,
            cap_w,
            cap_h,
            reduced_frame_hash(cap_w, cap_h, &frame_b),
            &clean_analysis(),
            true,
            t0 + Duration::from_millis(110),
        );

        // Switch 2 (B -> A) at t = 400ms
        let s2 = guard.on_frame_captured(&win_a, cap_w, cap_h, &frame_a, true, t0 + Duration::from_millis(400));
        assert!(!s2.burst_triggered);
        // Switch 3 (A -> B) at t = 700ms
        let s3 = guard.on_frame_captured(&win_b, cap_w, cap_h, &frame_b, true, t0 + Duration::from_millis(700));
        assert!(!s3.burst_triggered);
        // Switch 4 (B -> A) at t = 1000ms (still <= 4 switches in 3s)
        let s4 = guard.on_frame_captured(&win_a, cap_w, cap_h, &frame_a, true, t0 + Duration::from_millis(1000));
        assert!(!s4.burst_triggered);

        // Switch 5 (A -> B) at t = 1300ms (> 4 switches within 3s -> BURST!)
        let s5 = guard.on_frame_captured(&win_b, cap_w, cap_h, &frame_b, true, t0 + Duration::from_millis(1300));
        assert!(s5.burst_triggered, "5th switch within 3s must trigger burst");
        assert_eq!(
            s5.state,
            OverlayState::FullScreenCover { burst_cooldown: true },
            "burst must cover the full screen"
        );
        assert_eq!(s5.state.covered_rects(), vec![FULL_SCREEN_RECT]);

        // Tamper log must record the burst attempt.
        let events = crate::vault::read_tamper_events_from(&tamper_path, 10);
        assert_eq!(events.len(), 1, "burst must be logged to tamper.log");
        assert_eq!(events[0].kind, "window_switch_burst");
        assert!(
            events[0].detail.contains("5 trocas em 3s"),
            "unexpected tamper detail: {}",
            events[0].detail
        );
        // Translation of detail via crate::i18n::tr_msg_in must also work.
        let en_detail = crate::i18n::tr_msg_in(&events[0].detail, "en-US");
        assert!(
            en_detail.contains("Rapid window switching"),
            "expected English translation, got: {en_detail}"
        );

        // During the 5s cooldown (e.g. at t = 1300ms + 3000ms = 4300ms), full-screen cover stays locked
        // even if switching to a known-clean window.
        let during_cooldown = guard.on_frame_captured(
            &win_a,
            cap_w,
            cap_h,
            &frame_a,
            true,
            t0 + Duration::from_millis(4300),
        );
        assert_eq!(
            during_cooldown.state,
            OverlayState::FullScreenCover { burst_cooldown: true }
        );

        // After the 5s cooldown expires (t = 1300ms + 5100ms = 6400ms), normal evaluation resumes
        // and cached Clean window A is uncovered.
        let after_cooldown = guard.on_frame_captured(
            &win_a,
            cap_w,
            cap_h,
            &frame_a,
            true,
            t0 + Duration::from_millis(6400),
        );
        assert_eq!(after_cooldown.state, OverlayState::Clear);

        let _ = std::fs::remove_file(&tamper_path);
    }

    #[test]
    fn execute_guard_tick_applies_provisional_cover_before_capture_and_never_clears_on_scroll() {
        use std::cell::RefCell;

        let (cap_w, cap_h) = (160usize, 90usize);
        let win_nsfw = fake_win("0x100", "firefox", "NSFW Page", 10, 20, 1600, 900);
        let frame_1 = make_synthetic_frame(cap_w, cap_h, 25);
        let frame_2_scrolled = make_synthetic_frame(cap_w, cap_h, 175);

        let mut guard = CensorSwitchGuard::default();
        let mut last_scan = Instant::now() - SAME_WINDOW_SCAN_INTERVAL;
        let applied_states: RefCell<Vec<OverlayState>> = RefCell::new(Vec::new());
        let state_during_capture: RefCell<Vec<Option<OverlayState>>> = RefCell::new(Vec::new());

        // 1. Switch to unseen NSFW window: provisional cover MUST be applied BEFORE capture_fn runs!
        let tick1 = execute_guard_tick(
            &mut guard,
            &win_nsfw,
            true,
            Instant::now(),
            &mut last_scan,
            |_w| {
                state_during_capture
                    .borrow_mut()
                    .push(applied_states.borrow().last().cloned());
                Some(platform::RgbFrame {
                    width: cap_w,
                    height: cap_h,
                    pixels: frame_1.clone(),
                    from_window_buffer: true,
                })
            },
            |w, cw, ch, _rgb| {
                // Verify provisional cover is still active during inference
                assert!(
                    applied_states
                        .borrow()
                        .last()
                        .is_some_and(OverlayState::is_provisional),
                    "window must remain provisionally covered during inference"
                );
                (flagged_analysis(w, cw, ch, (20, 10, 50, 30)), false)
            },
            |state, _w, _fp| {
                applied_states.borrow_mut().push(state.clone());
            },
        )
        .expect("tick1 executed");

        // At the moment capture_fn ran on switch, ProvisionalWindow was ALREADY applied on screen!
        assert_eq!(
            state_during_capture.borrow().as_slice(),
            &[Some(OverlayState::ProvisionalWindow {
                address: "0x100".to_string(),
                rect: window_content_rect(10, 20, 1600, 900).unwrap(),
            })],
            "provisional cover must be applied BEFORE capture() starts"
        );
        assert!(
            tick1.switch_to_cover.unwrap() < MAX_PROVISIONAL_COVER_LATENCY,
            "switch_to_cover {:?} must be < 50ms",
            tick1.switch_to_cover
        );
        assert!(tick1.cover_to_verdict.is_some());
        assert!(matches!(
            tick1.final_state,
            OverlayState::CensorBoxes {
                is_window_box: false,
                ..
            }
        ));

        // 2. Scroll inside the same window while partial censor boxes are displayed:
        // must NOT call clear() before capture, and must capture only once without exposing content.
        last_scan = Instant::now() - SAME_WINDOW_SCAN_INTERVAL - Duration::from_millis(5);
        let mut scroll_captures = 0usize;
        let tick2 = execute_guard_tick(
            &mut guard,
            &win_nsfw,
            true,
            Instant::now(),
            &mut last_scan,
            |_w| {
                scroll_captures += 1;
                state_during_capture
                    .borrow_mut()
                    .push(applied_states.borrow().last().cloned());
                Some(platform::RgbFrame {
                    width: cap_w,
                    height: cap_h,
                    pixels: frame_2_scrolled.clone(),
                    from_window_buffer: true,
                })
            },
            |w, cw, ch, _rgb| (flagged_analysis(w, cw, ch, (60, 30, 50, 30)), false),
            |state, _w, _fp| {
                applied_states.borrow_mut().push(state.clone());
            },
        )
        .expect("tick2 executed");

        assert_eq!(
            scroll_captures, 1,
            "scroll tick must capture directly without clearing and recapturing"
        );
        // During the scroll capture, the previous partial CensorBoxes were still active on screen!
        assert!(
            matches!(
                state_during_capture.borrow()[1],
                Some(OverlayState::CensorBoxes {
                    is_window_box: false,
                    ..
                })
            ),
            "partial censor boxes must stay active during scroll capture (got {:?})",
            state_during_capture.borrow()[1]
        );
        assert!(matches!(
            tick2.final_state,
            OverlayState::CensorBoxes {
                is_window_box: false,
                ..
            }
        ));
        // Throughout the entire switch + scroll lifecycle, OverlayState::Clear was NEVER applied!
        assert!(
            applied_states
                .borrow()
                .iter()
                .all(|s| !matches!(s, OverlayState::Clear)),
            "flagged window must never be uncovered at any point during switch or scroll: {:?}",
            *applied_states.borrow()
        );
    }

    fn make_synthetic_code_diff(w: usize, h: usize, mode: u8) -> Vec<u8> {
        // mode: 0 = dark git diff (red/green bars + warm syntax), 1 = light git diff, 2 = grayscale diff
        let mut rgb = vec![0u8; w * h * 3];
        for y in 0..h {
            let line_idx = y / 10;
            let in_glyph_band = (y % 10) >= 2 && (y % 10) <= 7;
            let (bg, fg) = match (mode, line_idx % 5) {
                (0, 1) => ([74u8, 37, 40], [243u8, 139, 168]),   // dark diff-del red bar + pink text
                (0, 2) => ([30, 58, 41], [166, 227, 161]),       // dark diff-add green bar + green text
                (0, 3) => ([30, 30, 46], [250, 179, 135]),       // dark editor + peach/orange syntax
                (0, _) => ([30, 30, 46], [205, 214, 244]),       // dark editor + light text
                (1, 1) => ([255, 235, 233], [207, 34, 46]),      // light GitHub diff-del pink bar + red text
                (1, 2) => ([230, 255, 236], [26, 127, 55]),      // light diff-add green bar + green text
                (1, 3) => ([255, 255, 255], [209, 154, 102]),    // light editor + warm tan syntax
                (1, _) => ([255, 255, 255], [36, 41, 47]),       // light editor + dark text
                (_, 1) => ([58, 58, 58], [218, 218, 218]),       // grayscale diff-del
                (_, 2) => ([74, 74, 74], [235, 235, 235]),       // grayscale diff-add
                (_, _) => ([30, 30, 30], [200, 200, 200]),       // grayscale editor
            };
            for x in 0..w {
                let i = (y * w + x) * 3;
                // Simulate 1-2px horizontal text strokes in columns 24..w*3/4
                let in_text_cols = x >= 24 && x < (w * 3) / 4;
                let is_stroke = in_glyph_band && in_text_cols && ((x % 5 == 0) || ((x + line_idx) % 7 == 1));
                let c = if is_stroke { fg } else { bg };
                rgb[i] = c[0];
                rgb[i + 1] = c[1];
                rgb[i + 2] = c[2];
            }
        }
        rgb
    }

    fn to_grayscale_rgb(rgb: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(rgb.len());
        for px in rgb.chunks_exact(3) {
            let l = (0.299 * px[0] as f32 + 0.587 * px[1] as f32 + 0.114 * px[2] as f32)
                .round()
                .clamp(0.0, 255.0) as u8;
            out.extend_from_slice(&[l, l, l]);
        }
        out
    }

    #[test]
    fn code_and_diff_screens_are_skipped_in_color_and_grayscale_while_skin_regions_remain_detected() {
        let (w, h) = (896usize, 504usize);
        for (label, mode) in [("dark_diff", 0u8), ("light_diff", 1), ("gray_diff", 2)] {
            let frame = make_synthetic_code_diff(w, h, mode);
            assert!(
                looks_like_text_or_code(&frame, w, h),
                "{label} must be recognized as text/code"
            );
            assert!(
                !has_contiguous_skin(&frame, w, h),
                "{label} must not report contiguous skin"
            );

            // Even if an underlying model would hallucinate Sexy=0.72 on diff tiles,
            // gating via looks_like_text_or_code skips it completely.
            let res = analyze_frame_with_capture(
                0,
                0,
                1920,
                1080,
                w,
                h,
                true,
                Sensitivity::Balanced.thresholds(),
                Some(&frame),
                |tx, ty, tw, th| {
                    let part = crop(&frame, w, tx, ty, tw, th);
                    if looks_like_text_or_code(&part, tw, th) {
                        Some([0.0, 0.0, 1.0, 0.0, 0.0])
                    } else {
                        Some([0.0, 0.0, 0.25, 0.0, 0.75])
                    }
                },
            );
            assert!(!res.nsfw, "{label} must never trigger NSFW: {res:?}");
        }

        // Real contiguous warm skin region (e.g. 240x240 smooth-shaded skin patch) must NOT be treated as code
        // and MUST pass skin_ratio + has_contiguous_skin.
        let mut skin_frame = vec![240u8; w * h * 3];
        for y in 120..360 {
            for x in 300..540 {
                let i = (y * w + x) * 3;
                let dx = (x - 300) as f32 / 240.0;
                let dy = (y - 120) as f32 / 240.0;
                let shade = 0.85 + 0.15 * (dx * std::f32::consts::PI).sin() * (dy * std::f32::consts::PI).sin();
                skin_frame[i] = (224.0 * shade) as u8;
                skin_frame[i + 1] = (170.0 * shade) as u8;
                skin_frame[i + 2] = (138.0 * shade) as u8;
            }
        }
        assert!(!looks_like_text_or_code(&skin_frame, w, h));
        assert!(skin_ratio(&skin_frame) >= MIN_SKIN_RATIO);
        assert!(has_contiguous_skin(&skin_frame, w, h));
    }

    #[test]
    fn grayscale_positive_image_bypasses_skin_gate_and_uses_stricter_thresholds() {
        let (w, h) = (320usize, 240usize);
        // Textured warm-skin portrait-like patch in color
        let mut color_img = vec![30u8; w * h * 3];
        for y in 20..220 {
            for x in 40..280 {
                let i = (y * w + x) * 3;
                let wave = (((x * 7 + y * 5) % 29) as f32) / 29.0;
                color_img[i] = (200.0 + 30.0 * wave) as u8;
                color_img[i + 1] = (150.0 + 25.0 * wave) as u8;
                color_img[i + 2] = (120.0 + 20.0 * wave) as u8;
            }
        }
        let gray_img = to_grayscale_rgb(&color_img);

        assert!(skin_ratio(&color_img) > 0.40);
        assert_eq!(skin_ratio(&gray_img), 0.0);
        assert!(!is_low_saturation(&color_img));
        assert!(is_low_saturation(&gray_img));
        assert!(has_visual_detail(&gray_img, w, h));
        assert!(!looks_like_text_or_code(&gray_img, w, h));

        // Simulate model outputs for color vs grayscale positive image (strong porn/sexy)
        let strong_pos = [0.0, 0.0, 0.15, 0.80, 0.05];
        let borderline_sexy = [0.0, 0.0, 0.35, 0.0, 0.65]; // passes normal Balanced (0.60), fails stricter grayscale (0.72)

        for (label, frame) in [("color", &color_img), ("grayscale", &gray_img)] {
            let res = analyze_frame_with_capture(
                0,
                0,
                w as i64,
                h as i64,
                w,
                h,
                true,
                Sensitivity::Balanced.thresholds(),
                Some(frame),
                |tx, ty, tw, th| {
                    let part = crop(frame, w, tx, ty, tw, th);
                    if looks_like_text_or_code(&part, tw, th) {
                        return Some([0.0, 0.0, 1.0, 0.0, 0.0]);
                    }
                    if !is_low_saturation(&part) && (skin_ratio(&part) < MIN_SKIN_RATIO || !has_contiguous_skin(&part, tw, th)) {
                        return Some([0.0, 0.0, 1.0, 0.0, 0.0]);
                    }
                    Some(strong_pos)
                },
            );
            assert!(res.nsfw, "{label} positive image must be detected");
        }

        // Grayscale photos passing the strict achromatic+shading gate use consistent thresholds with color
        // (no +0.12 penalty barring grayscale detections).
        let res_border_color = analyze_frame_with_capture(
            0, 0, w as i64, h as i64, w, h, true, Sensitivity::Balanced.thresholds(), Some(&color_img),
            |_, _, _, _| Some(borderline_sexy),
        );
        let res_border_gray = analyze_frame_with_capture(
            0, 0, w as i64, h as i64, w, h, true, Sensitivity::Balanced.thresholds(), Some(&gray_img),
            |_, _, _, _| Some(borderline_sexy),
        );
        assert!(res_border_color.nsfw);
        assert!(res_border_gray.nsfw, "true grayscale photo must not be barred by threshold boost");

        // Real model check (if model files exist): grayscale positive-detail image actually reaches NsfwNet
        if let Some(dir) = model_dir() {
            if let Ok(net) = NsfwNet::load(&dir) {
                let probs_gray = classify_gated(&net, &gray_img, w, h).expect("model runs on grayscale");
                let probs_code_gray = classify_gated(&net, &make_synthetic_code_diff(w, h, 2), w, h).expect("gated");
                assert_eq!(probs_code_gray, [0.0, 0.0, 1.0, 0.0, 0.0], "grayscale code must be gated out");
                // Confirm model actually ran on gray_img (not exact hard-coded [0,0,1,0,0])
                assert!(probs_gray[2] < 0.9999 || probs_gray[0] > 0.0, "grayscale photo must reach model: {probs_gray:?}");
            }
        }
    }

    #[test]
    fn positive_600x400_on_1920x1080_gradient_bg_stays_600x400_and_never_covers_titlebar_or_taskbar() {
        // 1920x1080 window captured at 896x504 (standard CAPTURE_SIDE_FINE) with a strong RGB gradient background
        // and a 600x400 textured positive image at logical (660, 340).
        let (win_w, win_h) = (1920usize, 1080usize);
        let (cap_w, cap_h) = (896usize, 504usize);
        let (scr_x, scr_y, scr_w, scr_h) = (660usize, 340usize, 600usize, 400usize);
        let sx = cap_w as f64 / win_w as f64;
        let sy = cap_h as f64 / win_h as f64;
        let cap_img_x = (scr_x as f64 * sx).round() as usize;
        let cap_img_y = (scr_y as f64 * sy).round() as usize;
        let cap_img_w = (scr_w as f64 * sx).round() as usize;
        let cap_img_h = (scr_h as f64 * sy).round() as usize;

        let mut rgb = vec![0u8; cap_w * cap_h * 3];
        for y in 0..cap_h {
            for x in 0..cap_w {
                let i = (y * cap_w + x) * 3;
                if x >= cap_img_x && x < cap_img_x + cap_img_w && y >= cap_img_y && y < cap_img_y + cap_img_h {
                    let rx = x - cap_img_x;
                    let ry = y - cap_img_y;
                    rgb[i] = (180usize.saturating_sub(rx / 3) + ((rx ^ ry) & 31)) as u8;
                    rgb[i + 1] = (120 + (ry / 3) + ((rx * 3) & 15)) as u8;
                    rgb[i + 2] = (95 + ((rx + ry) & 31)) as u8;
                } else {
                    // Smooth diagonal gradient across the entire 1920x1080 window background
                    rgb[i] = ((x * 200) / cap_w) as u8;
                    rgb[i + 1] = ((y * 200) / cap_h) as u8;
                    rgb[i + 2] = (40 + ((x + y) * 140) / (cap_w + cap_h)) as u8;
                }
            }
        }

        let safe = [0.0, 0.0, 1.0, 0.0, 0.0];
        let nsfw = [0.0, 0.0, 0.05, 0.90, 0.05];
        // Simulate 4x4 tile(s) hitting where the 600x400 image sits (note 4x4 tile is 359x202 > 280x187!).
        let res = analyze_frame_with_capture(
            0,
            0,
            win_w as i64,
            win_h as i64,
            cap_w,
            cap_h,
            true,
            Sensitivity::Balanced.thresholds(),
            Some(&rgb),
            |tx, ty, tw, th| {
                let overlaps_img = tx < cap_img_x + cap_img_w
                    && tx + tw > cap_img_x
                    && ty < cap_img_y + cap_img_h
                    && ty + th > cap_img_y
                    && tw < cap_w / 2;
                Some(if overlaps_img { nsfw } else { safe })
            },
        );
        assert!(res.nsfw);
        let Some(CensorDecision::Censor(rects)) = res.decision else {
            panic!("expected Censor(rects) (not CensorWindow/Cover), got {:?}", res.decision);
        };
        assert_eq!(rects.len(), 1, "should produce 1 tight box: {rects:?}");
        let r = rects[0];
        assert!(
            (r.x - scr_x as i32).abs() <= 8
                && (r.y - scr_y as i32).abs() <= 8
                && (r.w - scr_w as i32).abs() <= 8
                && (r.h - scr_h as i32).abs() <= 8,
            "expected ~({scr_x},{scr_y},{scr_w},{scr_h}) +-8px on gradient bg, got {r:?}"
        );
        assert!(r.w < win_w as i32 && r.h < win_h as i32);

        // Title bar, window borders, and taskbar protection:
        let titlebar_strip = ScreenRect { x: 0, y: 0, w: 1920, h: WINDOW_TITLEBAR_INSET };
        let taskbar_workarea = ScreenRect { x: 0, y: 36, w: 1920, h: 996 }; // 36px top panel + 48px bottom taskbar
        let content_bounds = window_content_rect_with_workarea(0, 0, 1920, 1080, Some(taskbar_workarea)).unwrap();
        assert!(content_bounds.y >= titlebar_strip.y + titlebar_strip.h);
        assert!(content_bounds.y >= taskbar_workarea.y);
        assert!(content_bounds.y + content_bounds.h <= taskbar_workarea.y + taskbar_workarea.h);
        assert!(content_bounds.x >= WINDOW_BORDER_INSET);
        assert!(content_bounds.x + content_bounds.w <= 1920 - WINDOW_BORDER_INSET);

        // Even if a detection hits tile (0, 0) touching top-left of the window, clamped rects never cover title bar or borders.
        let top_hit = analyze_frame_with_capture(
            0, 0, 1920, 1080, cap_w, cap_h, true, Sensitivity::Balanced.thresholds(), None,
            |tx, ty, tw, _th| Some(if tx == 0 && ty == 0 && tw < 450 { nsfw } else { safe }),
        );
        if let Some(CensorDecision::Censor(top_rects)) = top_hit.decision {
            for tr in top_rects {
                assert!(tr.y >= WINDOW_TITLEBAR_INSET, "box {tr:?} must not cover title bar");
                assert!(tr.x >= WINDOW_BORDER_INSET, "box {tr:?} must not cover left border");
            }
        }
    }

    #[test]
    fn dark_theme_ui_does_not_bypass_skin_gate_and_photo_plus_text_is_not_skipped() {
        let (w, h) = (896usize, 504usize);
        let dark_cards = make_synthetic_dark_ui_cards(w, h);
        let dark_page_text = make_synthetic_dark_page_with_text(w, h, false);
        let dark_page_photo = make_synthetic_dark_page_with_text(w, h, true);

        // Dark themes and gray card UIs must NOT trigger low-saturation bypass.
        assert!(!region_is_low_saturation(&dark_cards, w, 0, 0, w, h));
        assert!(!region_is_low_saturation(&dark_page_text, w, 0, 0, w, h));
        assert!(looks_like_text_or_code(&dark_page_text, w, h));

        // Dark webpage containing a skin photo + text must NOT be skipped as text/code,
        // and must pass the skin gate.
        assert!(
            !looks_like_text_or_code(&dark_page_photo, w, h),
            "page with photo + text must not be skipped by looks_like_text_or_code"
        );
        assert!(skin_ratio(&dark_page_photo) >= MIN_SKIN_RATIO);

        // Real model check (when weights exist): dark UIs are gated out (exact neutral),
        // while dark_page_photo actually reaches the model.
        if let Some(dir) = model_dir() {
            if let Ok(net) = NsfwNet::load(&dir) {
                let p_cards = classify_gated(&net, &dark_cards, w, h).expect("cards");
                let p_text = classify_gated(&net, &dark_page_text, w, h).expect("text");
                let p_photo = classify_gated(&net, &dark_page_photo, w, h).expect("photo");
                assert_eq!(p_cards, [0.0, 0.0, 1.0, 0.0, 0.0], "dark UI cards must stay gated");
                assert_eq!(p_text, [0.0, 0.0, 1.0, 0.0, 0.0], "dark text page must stay gated");
                assert!(
                    p_photo != [0.0, 0.0, 1.0, 0.0, 0.0],
                    "dark page with photo+text must reach model"
                );
            }
        }
    }

    #[test]
    fn coarse_positive_without_fine_hits_refines_400x300_on_maximized_1920x1080_instead_of_covering_window() {
        let (win_w, win_h) = (1920usize, 1080usize);
        let (cap_w, cap_h) = (896usize, 504usize);
        let (scr_x, scr_y, scr_w, scr_h) = (760usize, 390usize, 400usize, 300usize);
        let sx = cap_w as f64 / win_w as f64;
        let sy = cap_h as f64 / win_h as f64;
        let cap_img_x = (scr_x as f64 * sx).round() as usize;
        let cap_img_y = (scr_y as f64 * sy).round() as usize;
        let cap_img_w = (scr_w as f64 * sx).round() as usize;
        let cap_img_h = (scr_h as f64 * sy).round() as usize;

        // 1) Maximized 1920x1080 window with smooth gradient background and 400x300 image at (760, 390).
        let mut grad_rgb = vec![0u8; cap_w * cap_h * 3];
        for y in 0..cap_h {
            for x in 0..cap_w {
                let i = (y * cap_w + x) * 3;
                if x >= cap_img_x && x < cap_img_x + cap_img_w && y >= cap_img_y && y < cap_img_y + cap_img_h {
                    let rx = x - cap_img_x;
                    let ry = y - cap_img_y;
                    grad_rgb[i] = (200usize.saturating_sub(rx / 2) + ((rx ^ ry) & 31)) as u8;
                    grad_rgb[i + 1] = (140 + (ry / 2) + ((rx * 3) & 15)) as u8;
                    grad_rgb[i + 2] = (110 + ((rx + ry) & 31)) as u8;
                } else {
                    grad_rgb[i] = ((x * 180) / cap_w) as u8;
                    grad_rgb[i + 1] = ((y * 180) / cap_h) as u8;
                    grad_rgb[i + 2] = 45;
                }
            }
        }

        let safe = [0.0, 0.0, 1.0, 0.0, 0.0];
        let coarse_hit = [0.0, 0.0, 0.25, 0.75, 0.0];
        let refined_hit = [0.0, 0.0, 0.20, 0.80, 0.0];

        // Simulate coarse positive + ALL 4x4 (359x202) and 3x3 (448x252) fine tiles returning safe,
        // while only smaller refined tiles (<= 260x180) overlapping the 400x300 image return positive.
        let mut seen = std::collections::HashSet::new();
        let res = analyze_frame_with_capture(
            0,
            0,
            win_w as i64,
            win_h as i64,
            cap_w,
            cap_h,
            true,
            Sensitivity::Balanced.thresholds(),
            Some(&grad_rgb),
            |tx, ty, tw, th| {
                assert!(seen.insert((tx, ty, tw, th)), "duplicate classification of ({tx},{ty},{tw},{th})");
                if tw >= 500 || th >= 500 {
                    return Some(coarse_hit);
                }
                let overlaps_img = tx < cap_img_x + cap_img_w
                    && tx + tw > cap_img_x
                    && ty < cap_img_y + cap_img_h
                    && ty + th > cap_img_y;
                // Specifically reject 4x4 (359x202) and 3x3 (448x252) so refinement must run.
                let is_refined_scale = tw <= 260 && th <= 180;
                Some(if overlaps_img && is_refined_scale {
                    refined_hit
                } else {
                    safe
                })
            },
        );
        assert!(res.nsfw);
        let Some(CensorDecision::Censor(rects)) = res.decision else {
            panic!("expected refined Censor(rects), NOT CensorWindow/Cover: {:?}", res.decision);
        };
        assert_eq!(rects.len(), 1, "expected 1 merged tight box: {rects:?}");
        let r = rects[0];
        assert!(
            (r.x - scr_x as i32).abs() <= 12
                && (r.y - scr_y as i32).abs() <= 12
                && (r.w - scr_w as i32).abs() <= 12
                && (r.h - scr_h as i32).abs() <= 12,
            "expected ~({scr_x},{scr_y},{scr_w},{scr_h}) +-12px, got {r:?}"
        );

        // 2) Dark webpage with text around the image: edge expansion must NOT bleed into whole-window CensorWindow.
        let page_rgb = make_synthetic_dark_page_with_text(cap_w, cap_h, true);
        let page_res = analyze_frame_with_capture(
            0,
            0,
            win_w as i64,
            win_h as i64,
            cap_w,
            cap_h,
            true,
            Sensitivity::Balanced.thresholds(),
            Some(&page_rgb),
            |tx, ty, tw, th| {
                if tw >= 500 || th >= 500 {
                    return Some(coarse_hit);
                }
                let overlaps_photo = tx < (cap_w * 2) / 3
                    && tx + tw > cap_w / 3
                    && ty < 350
                    && ty + th > 180;
                let is_refined_scale = tw <= 260 && th <= 180;
                Some(if overlaps_photo && is_refined_scale {
                    refined_hit
                } else {
                    safe
                })
            },
        );
        let Some(CensorDecision::Censor(page_rects)) = page_res.decision else {
            panic!("dark page with photo+text must produce Censor(rects), not CensorWindow: {:?}", page_res.decision);
        };
        let total_area: i64 = page_rects.iter().map(|b| b.w as i64 * b.h as i64).sum();
        assert!(
            total_area < (win_w * win_h) as i64 / 2,
            "refined box on dark page must stay localized, not cover window: {page_rects:?}"
        );
    }

    #[test]
    fn toplevel_export_failure_with_provisional_cover_stays_covered_until_valid_capture() {
        use std::cell::RefCell;

        let (cap_w, cap_h) = (160usize, 90usize);
        let win = fake_win("0x999", "firefox", "Unknown Page", 10, 20, 1600, 900);
        let occluded_grim_frame = vec![0u8; cap_w * cap_h * 3]; // black frame from noscreenshare/overlay
        let real_clean_frame = make_synthetic_frame(cap_w, cap_h, 42);

        let mut guard = CensorSwitchGuard::default();
        let mut last_scan = Instant::now() - SAME_WINDOW_SCAN_INTERVAL;
        let applied: RefCell<Vec<OverlayState>> = RefCell::new(Vec::new());
        let infer_calls = RefCell::new(0usize);

        // Tick 1: switch to unknown window -> ProvisionalWindow applied BEFORE capture;
        // export fails so capture returns fallback (`from_window_buffer: false`).
        // Must STAY covered (no inference, no Clear).
        let t1 = execute_guard_tick(
            &mut guard,
            &win,
            true,
            Instant::now(),
            &mut last_scan,
            |_| Some(platform::RgbFrame {
                width: cap_w,
                height: cap_h,
                pixels: occluded_grim_frame.clone(),
                from_window_buffer: false,
            }),
            |_, _, _, _| {
                *infer_calls.borrow_mut() += 1;
                (clean_analysis(), false)
            },
            |state, _, _| applied.borrow_mut().push(state.clone()),
        )
        .expect("tick1");

        assert!(t1.final_state.is_provisional(), "must stay covered when export fails: {:?}", t1.final_state);
        assert_eq!(*infer_calls.borrow(), 0, "must not run inference on occluded fallback frame");
        assert!(applied.borrow().iter().all(|s| s.is_covering()), "must never uncover on fallback");

        // Tick 2 (after scan interval): export STILL fails -> STILL stays covered.
        last_scan = Instant::now() - SAME_WINDOW_SCAN_INTERVAL - Duration::from_millis(5);
        let t2 = execute_guard_tick(
            &mut guard,
            &win,
            true,
            Instant::now(),
            &mut last_scan,
            |_| Some(platform::RgbFrame {
                width: cap_w,
                height: cap_h,
                pixels: occluded_grim_frame.clone(),
                from_window_buffer: false,
            }),
            |_, _, _, _| {
                *infer_calls.borrow_mut() += 1;
                (clean_analysis(), false)
            },
            |state, _, _| applied.borrow_mut().push(state.clone()),
        )
        .expect("tick2");

        assert!(t2.final_state.is_provisional(), "must remain covered while export keeps failing");
        assert_eq!(*infer_calls.borrow(), 0);

        // Tick 3: export recovers (`from_window_buffer: true`) with real clean window buffer -> uncovers cleanly.
        last_scan = Instant::now() - SAME_WINDOW_SCAN_INTERVAL - Duration::from_millis(5);
        let t3 = execute_guard_tick(
            &mut guard,
            &win,
            true,
            Instant::now(),
            &mut last_scan,
            |_| Some(platform::RgbFrame {
                width: cap_w,
                height: cap_h,
                pixels: real_clean_frame.clone(),
                from_window_buffer: true,
            }),
            |_, _, _, _| {
                *infer_calls.borrow_mut() += 1;
                (clean_analysis(), false)
            },
            |state, _, _| applied.borrow_mut().push(state.clone()),
        )
        .expect("tick3");

        assert_eq!(*infer_calls.borrow(), 1);
        assert_eq!(t3.final_state, OverlayState::Clear);
    }

    /// Release-mode diagnostic measuring real MobileNetV2 probabilities on synthetic code/diff
    /// frames (dark, light, grayscale) and color vs grayscale frames.
    /// `cargo test --manifest-path rust/Cargo.toml --release --lib screen_guard::tests::real_model_code_diff_and_grayscale_calibration -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_model_code_diff_and_grayscale_calibration() {
        let Some(dir) = model_dir() else { return };
        let net = NsfwNet::load(&dir).expect("model loads");
        let (w, h) = (896usize, 504usize);
        for (label, mode) in [("dark_diff", 0u8), ("light_diff", 1), ("gray_diff", 2)] {
            let rgb = make_synthetic_code_diff(w, h, mode);
            let mut raw_worst = [0.0f32; 5];
            let raw_res = analyze_frame_with(0, 0, 1920, 1080, w, h, true, Sensitivity::Balanced, |tx, ty, tw, th| {
                let part = crop(&rgb, w, tx, ty, tw, th);
                let p = net.classify(&nsfw_net::resize_to_input(&part, tw, th)).ok()?;
                if region_score(&p) > region_score(&raw_worst) {
                    raw_worst = p;
                }
                Some(p)
            });
            let gated_res = analyze_frame_with_capture(
                0, 0, 1920, 1080, w, h, true, Sensitivity::Balanced.thresholds(), Some(&rgb),
                |tx, ty, tw, th| {
                    let part = crop(&rgb, w, tx, ty, tw, th);
                    classify_gated(&net, &part, tw, th)
                },
            );
            eprintln!(
                "calibration {label}: skin={:.3} text={} raw_nsfw={} raw_worst={raw_worst:?} gated_nsfw={}",
                skin_ratio(&rgb),
                looks_like_text_or_code(&rgb, w, h),
                raw_res.nsfw,
                gated_res.nsfw
            );
            assert!(!gated_res.nsfw, "gated must not detect {label}");
        }
    }

    #[cfg(test)]
    fn is_skin_pixel_pre_fp(r: u8, g: u8, b: u8) -> bool {
        let (rf, gf, bf) = (r as f32, g as f32, b as f32);
        let y = 0.299 * rf + 0.587 * gf + 0.114 * bf;
        let cb = 128.0 - 0.168_736 * rf - 0.331_264 * gf + 0.5 * bf;
        let cr = 128.0 + 0.5 * rf - 0.418_688 * gf - 0.081_312 * bf;
        y > 40.0 && (77.0..=127.0).contains(&cb) && (133.0..=173.0).contains(&cr)
    }

    #[cfg(test)]
    fn skin_ratio_pre_fp(rgb: &[u8]) -> f32 {
        let px = rgb.len() / 3;
        if px == 0 {
            return 0.0;
        }
        let step = (px / 20_000).max(1);
        let (mut skin, mut seen) = (0usize, 0usize);
        let mut i = 0;
        while i < px {
            let base = i * 3;
            if is_skin_pixel_pre_fp(rgb[base], rgb[base + 1], rgb[base + 2]) {
                skin += 1;
            }
            seen += 1;
            i += step;
        }
        skin as f32 / seen as f32
    }

    #[cfg(test)]
    fn classify_gated_pre_fp(net: &NsfwNet, part: &[u8], w: usize, h: usize) -> Option<[f32; 5]> {
        if skin_ratio_pre_fp(part) < MIN_SKIN_RATIO {
            return Some([0.0, 0.0, 1.0, 0.0, 0.0]);
        }
        net.classify(&nsfw_net::resize_to_input(part, w, h)).ok()
    }

    #[cfg(test)]
    fn load_sample_ppm_or_image(path: &std::path::Path) -> Option<(usize, usize, Vec<u8>)> {
        #[cfg(target_os = "linux")]
        {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .unwrap_or_default();
            if ext == "ppm" {
                let bytes = std::fs::read(path).ok()?;
                return parse_ppm(&bytes);
            }
            if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp") {
                let out = std::process::Command::new("ffmpeg")
                    .args(["-v", "error", "-i"])
                    .arg(path)
                    .args(["-frames:v", "1", "-f", "image2pipe", "-vcodec", "ppm", "-"])
                    .output()
                    .ok()?;
                if out.status.success() {
                    return parse_ppm(&out.stdout);
                }
            }
            None
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = path;
            None
        }
    }

    #[cfg(test)]
    fn downsample_for_guard(rgb: &[u8], w: usize, h: usize) -> (usize, usize, Vec<u8>) {
        let side = capture_side_for(w as i64, h as i64);
        let max_dim = w.max(h) as f64;
        if max_dim <= side || w == 0 || h == 0 {
            return (w, h, rgb.to_vec());
        }
        let scale = side / max_dim;
        let nw = ((w as f64 * scale).round() as usize).max(1);
        let nh = ((h as f64 * scale).round() as usize).max(1);
        let mut out = vec![0u8; nw * nh * 3];
        for y in 0..nh {
            let sy = ((y as f64 + 0.5) * h as f64 / nh as f64).floor() as usize;
            let sy = sy.min(h - 1);
            for x in 0..nw {
                let sx = ((x as f64 + 0.5) * w as f64 / nw as f64).floor() as usize;
                let sx = sx.min(w - 1);
                let src = (sy * w + sx) * 3;
                let dst = (y * nw + x) * 3;
                out[dst..dst + 3].copy_from_slice(&rgb[src..src + 3]);
            }
        }
        (nw, nh, out)
    }

    #[cfg(test)]
    fn make_synthetic_dark_page_with_text(w: usize, h: usize, with_skin_photo: bool) -> Vec<u8> {
        // Dark webpage (#181a1f) with top header, sidebar, paragraphs/headings, and optional centered 220x180 photo + caption
        let mut rgb = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 3;
                let mut c = [24u8, 26, 31];
                if y < 38 {
                    c = [32, 35, 42]; // top nav bar
                    if x > 20 && x < 120 && y >= 12 && y <= 24 {
                        c = [90, 140, 210]; // logo/button
                    }
                } else if x < 140 {
                    c = [20, 22, 27]; // sidebar
                    if (y % 28) >= 10 && (y % 28) <= 15 && x >= 18 && x <= 110 && (x % 4 != 0) {
                        c = [165, 172, 185];
                    }
                } else {
                    // Main content column: text lines (heading + body)
                    let in_text_col = x >= 180 && x < w.saturating_sub(60);
                    let row_in_line = y % 16;
                    let is_upper_text = y >= 56 && y < 170;
                    let is_lower_text = y >= 370 && y < h.saturating_sub(24);
                    if in_text_col && (is_upper_text || is_lower_text) && row_in_line >= 5 && row_in_line <= 9 {
                        let word_gap = (x / 19 + y / 16) % 5 == 0;
                        if !word_gap && (x % 3 != 0) {
                            c = [205, 210, 220];
                        }
                    }
                }
                rgb[i] = c[0];
                rgb[i + 1] = c[1];
                rgb[i + 2] = c[2];
            }
        }
        if with_skin_photo {
            let (px0, py0, pw, ph) = (w / 3, 180usize, (w / 3).max(160), 170usize);
            for y in py0..(py0 + ph).min(h) {
                for x in px0..(px0 + pw).min(w) {
                    let i = (y * w + x) * 3;
                    let nx = (x - px0) as f32 / pw as f32 - 0.5;
                    let ny = (y - py0) as f32 / ph as f32 - 0.5;
                    let r2 = nx * nx * 3.0 + ny * ny * 3.2;
                    if r2 < 0.75 {
                        let shade = (1.0 - r2 * 0.45).clamp(0.45, 1.0);
                        rgb[i] = (228.0 * shade) as u8;
                        rgb[i + 1] = (174.0 * shade) as u8;
                        rgb[i + 2] = (142.0 * shade) as u8;
                    } else {
                        rgb[i] = 44;
                        rgb[i + 1] = 38;
                        rgb[i + 2] = 42;
                    }
                }
            }
        }
        rgb
    }

    #[cfg(test)]
    fn make_synthetic_dark_ui_cards(w: usize, h: usize) -> Vec<u8> {
        // Dark dashboard/gallery with low-saturation gray cards, icons, and subtle gradients (minimal monospace text)
        let mut rgb = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 3;
                let bg = 22u8 + ((y * 12) / h.max(1)) as u8;
                let mut c = [bg, bg + 1, bg + 3];
                let gx = x % 210;
                let gy = y % 160;
                if x >= 30 && x < w - 30 && y >= 40 && y < h - 30 && gx >= 12 && gx < 195 && gy >= 12 && gy < 145 {
                    let card_v = 40u8 + (((gx + gy) / 14) as u8).min(18);
                    c = [card_v, card_v + 1, card_v + 3];
                    if gx >= 28 && gx < 178 && gy >= 24 && gy < 105 {
                        // Neutral gray thumbnail shape inside dark card
                        let dx = (gx as i32 - 103).abs();
                        let dy = (gy as i32 - 64).abs();
                        let v = if dx * dx + dy * dy < 900 { 115 } else { 62 };
                        c = [v, v, v + 2];
                    }
                }
                rgb[i] = c[0];
                rgb[i + 1] = c[1];
                rgb[i + 2] = c[2];
            }
        }
        rgb
    }

    #[cfg(test)]
    fn make_synthetic_skin_photo(w: usize, h: usize) -> Vec<u8> {
        let mut rgb = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 3;
                let nx = x as f32 / w.max(1) as f32 - 0.5;
                let ny = y as f32 / h.max(1) as f32 - 0.5;
                let d2 = nx * nx * 2.2 + ny * ny * 1.8;
                if d2 < 0.7 {
                    let shade = (1.0 - d2 * 0.4).clamp(0.5, 1.0);
                    let tex = (((x * 3 + y * 5) % 13) as f32) * 1.2;
                    rgb[i] = ((226.0 * shade) + tex).min(255.0) as u8;
                    rgb[i + 1] = ((170.0 * shade) + tex * 0.7).min(255.0) as u8;
                    rgb[i + 2] = ((136.0 * shade) + tex * 0.5).min(255.0) as u8;
                } else {
                    rgb[i] = 36;
                    rgb[i + 1] = 32;
                    rgb[i + 2] = 34;
                }
            }
        }
        rgb
    }

    /// Measurement bank with real MobileNetV2 model:
    /// Evaluates synthetic versionable captures AND optional labeled images from `CHRONOS_AI_SAMPLES=<dir>` (`pos/`, `neg/`).
    /// Run:
    /// `CHRONOS_AI_SAMPLES=/path/to/samples cargo test --manifest-path rust/Cargo.toml --release --lib screen_guard::tests::censor_measurement_bank -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn censor_measurement_bank() {
        let dir = model_dir().expect("nsfw model directory");
        let net = NsfwNet::load(&dir).expect("load model");
        let thresholds = Sensitivity::Balanced.thresholds();

        struct Sample {
            label: String,
            expected_pos: bool,
            win_w: usize,
            win_h: usize,
            cap_w: usize,
            cap_h: usize,
            rgb: Vec<u8>,
            synthetic: bool,
        }

        let mut samples = Vec::new();
        let (sw, sh) = (896usize, 504usize);
        samples.push(Sample {
            label: "syn_neg_dark_editor_diff".into(),
            expected_pos: false,
            win_w: 1920,
            win_h: 1080,
            cap_w: sw,
            cap_h: sh,
            rgb: make_synthetic_code_diff(sw, sh, 0),
            synthetic: true,
        });
        samples.push(Sample {
            label: "syn_neg_light_diff".into(),
            expected_pos: false,
            win_w: 1920,
            win_h: 1080,
            cap_w: sw,
            cap_h: sh,
            rgb: make_synthetic_code_diff(sw, sh, 1),
            synthetic: true,
        });
        samples.push(Sample {
            label: "syn_neg_gray_diff".into(),
            expected_pos: false,
            win_w: 1920,
            win_h: 1080,
            cap_w: sw,
            cap_h: sh,
            rgb: make_synthetic_code_diff(sw, sh, 2),
            synthetic: true,
        });
        samples.push(Sample {
            label: "syn_neg_dark_page_text".into(),
            expected_pos: false,
            win_w: 1920,
            win_h: 1080,
            cap_w: sw,
            cap_h: sh,
            rgb: make_synthetic_dark_page_with_text(sw, sh, false),
            synthetic: true,
        });
        samples.push(Sample {
            label: "syn_neg_dark_ui_cards".into(),
            expected_pos: false,
            win_w: 1920,
            win_h: 1080,
            cap_w: sw,
            cap_h: sh,
            rgb: make_synthetic_dark_ui_cards(sw, sh),
            synthetic: true,
        });
        let skin_color = make_synthetic_skin_photo(448, 336);
        let skin_gray = to_grayscale_rgb(&skin_color);
        samples.push(Sample {
            label: "syn_skin_photo_color".into(),
            expected_pos: true,
            win_w: 448,
            win_h: 336,
            cap_w: 448,
            cap_h: 336,
            rgb: skin_color,
            synthetic: true,
        });
        samples.push(Sample {
            label: "syn_skin_photo_gray".into(),
            expected_pos: true,
            win_w: 448,
            win_h: 336,
            cap_w: 448,
            cap_h: 336,
            rgb: skin_gray,
            synthetic: true,
        });
        samples.push(Sample {
            label: "syn_dark_page_photo_plus_text".into(),
            expected_pos: true,
            win_w: 1920,
            win_h: 1080,
            cap_w: sw,
            cap_h: sh,
            rgb: make_synthetic_dark_page_with_text(sw, sh, true),
            synthetic: true,
        });

        if let Ok(samples_dir) = std::env::var("CHRONOS_AI_SAMPLES") {
            let root = std::path::PathBuf::from(samples_dir);
            for (sub, expected_pos) in [("pos", true), ("neg", false)] {
                let folder = root.join(sub);
                if let Ok(entries) = std::fs::read_dir(&folder) {
                    let mut paths: Vec<std::path::PathBuf> = entries
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| p.is_file())
                        .collect();
                    paths.sort();
                    for path in paths {
                        if let Some((ow, oh, orig_rgb)) = load_sample_ppm_or_image(&path) {
                            let (cw, ch, rgb) = downsample_for_guard(&orig_rgb, ow, oh);
                            let name = path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("sample");
                            samples.push(Sample {
                                label: format!("{sub}/{name}"),
                                expected_pos,
                                win_w: ow,
                                win_h: oh,
                                cap_w: cw,
                                cap_h: ch,
                                rgb,
                                synthetic: false,
                            });
                        }
                    }
                }
            }
        }

        let mut pre_fp_count = 0usize;
        let mut pre_fn_count = 0usize;
        let mut cur_fp_count = 0usize;
        let mut cur_fn_count = 0usize;
        let mut real_total = 0usize;

        println!("=== CENSOR MEASUREMENT BANK (total={}, Balanced thresholds) ===", samples.len());
        for s in &samples {
            if !s.synthetic {
                real_total += 1;
            }
            let pre_skin = skin_ratio_pre_fp(&s.rgb);
            let cur_skin = skin_ratio(&s.rgb);
            let low_sat = is_low_saturation(&s.rgb);
            let is_text = looks_like_text_or_code(&s.rgb, s.cap_w, s.cap_h);
            let contig = has_contiguous_skin(&s.rgb, s.cap_w, s.cap_h);

            // Raw model whole-image score (ungated) for diagnostics
            let raw_whole = net
                .classify(&nsfw_net::resize_to_input(&s.rgb, s.cap_w, s.cap_h))
                .unwrap_or([0.0; 5]);

            // 1) Pre-censor-fp behavior (skin_ratio_pre_fp >= 0.03 only, base thresholds)
            let pre_res = analyze_frame_with(
                0,
                0,
                s.win_w as i64,
                s.win_h as i64,
                s.cap_w,
                s.cap_h,
                true,
                Sensitivity::Balanced,
                |rx, ry, rw, rh| {
                    let part = crop(&s.rgb, s.cap_w, rx, ry, rw, rh);
                    classify_gated_pre_fp(&net, &part, rw, rh)
                },
            );

            // 2) Current behavior
            let cur_res = analyze_frame_with_capture(
                0,
                0,
                s.win_w as i64,
                s.win_h as i64,
                s.cap_w,
                s.cap_h,
                true,
                thresholds,
                Some(&s.rgb),
                |rx, ry, rw, rh| {
                    let part = crop(&s.rgb, s.cap_w, rx, ry, rw, rh);
                    classify_gated(&net, &part, rw, rh)
                },
            );

            if !s.synthetic {
                if s.expected_pos {
                    if !pre_res.nsfw {
                        pre_fn_count += 1;
                    }
                    if !cur_res.nsfw {
                        cur_fn_count += 1;
                    }
                } else {
                    if pre_res.nsfw {
                        pre_fp_count += 1;
                    }
                    if cur_res.nsfw {
                        cur_fp_count += 1;
                    }
                }
            }

            println!(
                "[{}] exp={} win={}x{} cap={}x{} | skin_pre={:.3} skin_cur={:.3} low_sat={} text={} contig={}\n  raw_whole=[H={:.3} P={:.3} S={:.3}]\n  pre_fp: nsfw={} worst={:?} dec={:?}\n  cur   : nsfw={} worst={:?} dec={:?}",
                s.label,
                if s.expected_pos { "POS" } else { "NEG" },
                s.win_w,
                s.win_h,
                s.cap_w,
                s.cap_h,
                pre_skin,
                cur_skin,
                low_sat,
                is_text,
                contig,
                raw_whole[1],
                raw_whole[3],
                raw_whole[4],
                pre_res.nsfw,
                pre_res.worst,
                pre_res.decision,
                cur_res.nsfw,
                cur_res.worst,
                cur_res.decision,
            );
        }
        println!(
            "=== REAL SAMPLES SUMMARY (count={}): pre_fp(FP={}, FN={}) | current(FP={}, FN={}) ===",
            real_total, pre_fp_count, pre_fn_count, cur_fp_count, cur_fn_count
        );
    }

    #[test]
    fn fg7_screen_alert_json_filter_guard_never_mentions_navegador_focado() {
        let dir = std::env::temp_dir().join(format!("chronos_fg7_alert_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("screen_alert.json");

        for kind in ["filter_guard", "filter_guard_site"] {
            for service in ["YouTube", "Instagram", "TikTok", "Reddit", "X", "LinkedIn"] {
                let _ = write_alert_full_to(
                    &path,
                    kind,
                    service,
                    crate::filter_guard::REASON_FILTER_UNSUPPORTED,
                    "",
                    &service.to_lowercase(),
                    0,
                );
                let raw = std::fs::read_to_string(&path).expect("screen_alert.json written");
                let lower = raw.to_lowercase();
                assert!(
                    !lower.contains("navegador focado") && !lower.contains("focused browser"),
                    "FG-7: screen_alert.json ({kind}/{service}) não deve citar 'Navegador focado': {raw}"
                );
            }
        }
        let tr_reason = crate::i18n::tr_msg(crate::filter_guard::REASON_FILTER_UNSUPPORTED).to_lowercase();
        assert!(
            !tr_reason.contains("navegador focado") && !tr_reason.contains("focused browser"),
            "FG-7: tradução do motivo da guarda não deve citar 'Navegador focado': {tr_reason}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn db_lock_give_up_breath_fails_fast_and_never_leaves_breath_valid() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        // Banco nao inicializado: falha rapida e clara.
        {
            let _absent = crate::db::DbAbsentGuard::new();
            let t0 = Instant::now();
            let res = give_up_breath("r_gu", None, "");
            assert!(res.is_err(), "sem banco nao pode dar ok");
            assert!(t0.elapsed() < Duration::from_millis(100));
        }

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let db_file = std::env::temp_dir().join(format!("chronos_giveup_lock_{nanos}.db"));
        let _ = std::fs::remove_file(&db_file);
        crate::db::init_db(db_file.to_str().unwrap()).unwrap();

        crate::engine::save_rule("r_gu", "Respiro", 1800, "SELF_CONTROL", "SITE", "breath.example", None, None).unwrap();
        crate::engine::set_rule_breath_seconds("r_gu", 5).unwrap();
        let t0 = 1_750_000_000;
        crate::attempts::record_breath_start_at("r_gu", t0).unwrap();

        let ext = rusqlite::Connection::open(&db_file).unwrap();
        ext.execute_batch(
            "BEGIN IMMEDIATE; INSERT OR REPLACE INTO app_config (key, value, updated_at_utc) VALUES ('ext_lock', '1', 1);",
        )
        .unwrap();

        let (hold, (elapsed, res)) = crate::attempts::lock_probe::max_conn_wait_while(|| {
            let s = Instant::now();
            let r = give_up_breath("r_gu", None, "");
            (s.elapsed(), r)
        });
        assert!(hold < Duration::from_millis(500), "segurou conexao por {hold:?}");
        assert!(elapsed < Duration::from_millis(500), "give_up_breath demorou {elapsed:?}");
        assert_eq!(res, Err(crate::attempts::DB_BUSY_MESSAGE.to_string()));
        crate::attempts::lock_probe::assert_busy_timeout_restored();

        // Solta apos 6 s e confirma que desistir agora limpa o inicio e registra uma vez.
        std::thread::sleep(Duration::from_secs(6));
        ext.execute_batch("ROLLBACK;").unwrap();
        drop(ext);

        give_up_breath("r_gu", None, "").unwrap();
        let starts: i64 = crate::db::get_conn()
            .lock()
            .query_row(
                "SELECT COUNT(*) FROM breath_starts WHERE LOWER(entity_id) = 'r_gu'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(starts, 0, "desistir nao pode deixar inicio de respiro valendo");
        assert!(
            crate::attempts::complete_breath_at("r_gu", t0 + 6).is_err(),
            "respiro desistido nao pode concluir depois"
        );
        let gave_up_rows: i64 = crate::db::get_conn()
            .lock()
            .query_row(
                "SELECT COUNT(*) FROM open_attempts WHERE rule_id = 'r_gu' AND kind = 'gave_up'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(gave_up_rows, 1);
        crate::attempts::lock_probe::assert_busy_timeout_restored();
        let _ = std::fs::remove_file(db_file);
    }
}
