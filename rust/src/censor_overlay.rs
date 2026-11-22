//! Partial +18 screen censorship overlay.
//!
//! Delegates surface creation/management to [`crate::platform::Overlay`] while keeping
//! platform-independent rectangle clipping and box rasterization here.

use crate::pill_theme::PillPalette;
use crate::pill_theme::Rgb;

pub use crate::platform::ScreenRect;

/// Ensures the overlay platform thread is started.
pub fn spawn() {
    let _ = crate::platform::current().overlay().spawn();
}

/// Whether the platform overlay backend is available for partial censor boxes.
pub fn available() -> bool {
    crate::platform::current().overlay().is_supported()
}

/// Shows censor boxes (in global logical screen coordinates) for `window_address`.
/// Replaces any previously displayed boxes.
pub fn show(rects: Vec<ScreenRect>, window_address: String) {
    show_with_hint(rects, window_address, false);
}

/// Shows censor boxes for `window_address`, optionally displaying an exit hint
/// underneath `"Conteúdo ocultado"` (used when covering the whole window area).
pub fn show_with_hint(rects: Vec<ScreenRect>, window_address: String, show_hint: bool) {
    let _ = crate::platform::current()
        .overlay()
        .show_boxes(&rects, &window_address, show_hint);
}

/// Immediately removes all censor boxes from the screen.
pub fn clear() {
    let _ = crate::platform::current().overlay().clear();
}

/// Translates global screen rectangles into an output's local logical coordinates,
/// clipping to `[0, ow) x [0, oh)`.
pub(crate) fn output_local_rects(
    global_rects: &[ScreenRect],
    ox: i32,
    oy: i32,
    ow: i32,
    oh: i32,
) -> Vec<ScreenRect> {
    if ow <= 0 || oh <= 0 {
        return Vec::new();
    }
    global_rects
        .iter()
        .filter_map(|r| {
            let lx = r.x - ox;
            let ly = r.y - oy;
            let x0 = lx.max(0);
            let y0 = ly.max(0);
            let x1 = (lx + r.w).min(ow);
            let y1 = (ly + r.h).min(oh);
            (x1 > x0 && y1 > y0).then_some(ScreenRect {
                x: x0,
                y: y0,
                w: x1 - x0,
                h: y1 - y0,
            })
        })
        .collect()
}

// ------------------------------------------------------------------ rendering

pub(crate) struct FontFace {
    main: fontdue::Font,
    cjk: std::cell::OnceCell<Option<fontdue::Font>>,
}

impl FontFace {
    fn new(main: fontdue::Font) -> Self {
        Self {
            main,
            cjk: std::cell::OnceCell::new(),
        }
    }

    fn pick(&self, ch: char) -> &fontdue::Font {
        if ch.is_ascii() || self.main.lookup_glyph_index(ch) != 0 {
            return &self.main;
        }
        match self.cjk.get_or_init(load_cjk) {
            Some(cjk) if cjk.lookup_glyph_index(ch) != 0 => cjk,
            _ => &self.main,
        }
    }
}

fn style_font_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs = Vec::new();
    if let Some(env_dir) = std::env::var_os("CHRONOS_FONTS_DIR") {
        if !env_dir.to_string_lossy().trim().is_empty() {
            dirs.push(std::path::PathBuf::from(env_dir));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            dirs.push(exe_dir.join("../data/flutter_assets/assets/fonts"));
            dirs.push(exe_dir.join("data/flutter_assets/assets/fonts"));
        }
    }
    if let Some(bundle_dir) = crate::db::try_get_conn()
        .and_then(|_| crate::db::get_config("app_bundle_dir"))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        dirs.push(std::path::PathBuf::from(bundle_dir).join("data/flutter_assets/assets/fonts"));
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.trim().is_empty() {
            dirs.push(std::path::PathBuf::from(home).join(".local/share/chronos/fonts"));
        }
    }
    let profile_fonts = crate::profile::data_dir().join("fonts");
    if !dirs.contains(&profile_fonts) {
        dirs.push(profile_fonts);
    }
    #[cfg(debug_assertions)]
    {
        dirs.push(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../assets/fonts"));
    }
    dirs
}

pub(crate) fn load_font_for(family: &str) -> Option<FontFace> {
    if !family.is_empty() && !family.contains('/') && !family.contains('\\') && !family.contains("..") {
        for weight in [600u16, 700, 400] {
            let file_name = format!("{family}-{weight}.ttf");
            for dir in style_font_dirs() {
                if let Ok(bytes) = std::fs::read(dir.join(family).join(&file_name)) {
                    if let Ok(font) = fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()) {
                        return Some(FontFace::new(font));
                    }
                }
            }
        }
    }
    for pattern in ["sans:bold", "sans"] {
        if let Ok(out) = std::process::Command::new("fc-match")
            .args(["-f", "%{file}", pattern])
            .output()
        {
            let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !path.is_empty() {
                if let Ok(bytes) = std::fs::read(path) {
                    if let Ok(font) = fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()) {
                        return Some(FontFace::new(font));
                    }
                }
            }
        }
    }
    None
}

fn load_cjk() -> Option<fontdue::Font> {
    let traditional = crate::i18n::current_lang() == "zh-Hant";
    let region = if traditional { "TC" } else { "SC" };
    let candidates = [
        format!("Noto Sans CJK {region}:bold"),
        format!("Source Han Sans {}:bold", if traditional { "TW" } else { "CN" }),
        "WenQuanYi Micro Hei:bold".to_string(),
        format!("sans:lang={}:bold", if traditional { "zh-tw" } else { "zh-cn" }),
    ];
    for pattern in candidates {
        let Some(spec) = std::process::Command::new("fc-match")
            .args(["-f", "%{file}:%{index}", &pattern])
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        else {
            continue;
        };
        let (file, index) = spec
            .rsplit_once(':')
            .map_or((spec.as_str(), 0), |(f, i)| (f, i.parse().unwrap_or(0)));
        let Ok(bytes) = std::fs::read(file) else { continue };
        let settings = fontdue::FontSettings {
            collection_index: index,
            ..Default::default()
        };
        if let Ok(font) = fontdue::Font::from_bytes(bytes, settings) {
            if font.lookup_glyph_index('中') != 0 {
                return Some(font);
            }
        }
    }
    None
}

#[inline]
fn rrect_sdf(px: f32, py: f32, x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let (hx, hy) = (w * 0.5, h * 0.5);
    let qx = (px - (x + hx)).abs() - (hx - r);
    let qy = (py - (y + hy)).abs() - (hy - r);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

struct Canvas<'a> {
    buf: &'a mut [u8],
    w: u32,
    h: u32,
    k: f32,
}

impl Canvas<'_> {
    #[inline]
    fn put(&mut self, x: i64, y: i64, c: Rgb, a: f32) {
        if a <= 0.0 || x < 0 || y < 0 || x >= self.w as i64 || y >= self.h as i64 {
            return;
        }
        let i = ((y as u32 * self.w + x as u32) * 4) as usize;
        if a >= 1.0 {
            self.buf[i] = c.2 as u8;
            self.buf[i + 1] = c.1 as u8;
            self.buf[i + 2] = c.0 as u8;
            self.buf[i + 3] = 255;
            return;
        }
        let inv = 1.0 - a;
        self.buf[i] = (c.2 * a + self.buf[i] as f32 * inv) as u8;
        self.buf[i + 1] = (c.1 * a + self.buf[i + 1] as f32 * inv) as u8;
        self.buf[i + 2] = (c.0 * a + self.buf[i + 2] as f32 * inv) as u8;
        self.buf[i + 3] = (255.0 * a + self.buf[i + 3] as f32 * inv) as u8;
    }

    #[allow(clippy::too_many_arguments)]
    fn rrect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgb, alpha: f32) {
        let r = r.min(w / 2.0).min(h / 2.0);
        let k = self.k;
        let (x0, y0) = ((x * k).floor() as i64 - 1, (y * k).floor() as i64 - 1);
        let (x1, y1) = (((x + w) * k).ceil() as i64 + 1, ((y + h) * k).ceil() as i64 + 1);
        let (ix0, ix1) = (((x + r) * k).ceil() as i64, ((x + w - r) * k).floor() as i64);
        let (iy0, iy1) = (((y + r) * k).ceil() as i64, ((y + h - r) * k).floor() as i64);
        let (ex0, ex1) = ((x * k).ceil() as i64 + 1, ((x + w) * k).floor() as i64 - 1);
        let (ey0, ey1) = ((y * k).ceil() as i64 + 1, ((y + h) * k).floor() as i64 - 1);
        for py in y0.max(0)..y1.min(self.h as i64) {
            let row_inside_v = py >= iy0 && py < iy1;
            let row_inside_e = py >= ey0 && py < ey1;
            for px in x0.max(0)..x1.min(self.w as i64) {
                let col_inside_h = px >= ix0 && px < ix1;
                let col_inside_e = px >= ex0 && px < ex1;
                if (row_inside_v && col_inside_e) || (col_inside_h && row_inside_e) {
                    self.put(px, py, c, alpha);
                    continue;
                }
                let (lx, ly) = ((px as f32 + 0.5) / k, (py as f32 + 0.5) / k);
                let cov = (0.5 - rrect_sdf(lx, ly, x, y, w, h, r) * k).clamp(0.0, 1.0);
                self.put(px, py, c, cov * alpha);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rrect_line(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, width: f32, c: Rgb) {
        let r = r.min(w / 2.0).min(h / 2.0);
        let k = self.k;
        let (x0, y0) = ((x * k).floor() as i64 - 1, (y * k).floor() as i64 - 1);
        let (x1, y1) = (((x + w) * k).ceil() as i64 + 1, ((y + h) * k).ceil() as i64 + 1);
        let m = ((r + width + 1.0) * k).ceil() as i64;
        for py in y0.max(0)..y1.min(self.h as i64) {
            let inner_row = py > y0 + m && py < y1 - m;
            for px in x0.max(0)..x1.min(self.w as i64) {
                if inner_row && px > x0 + m && px < x1 - m {
                    continue;
                }
                let (lx, ly) = ((px as f32 + 0.5) / k, (py as f32 + 0.5) / k);
                let d = rrect_sdf(lx, ly, x, y, w, h, r);
                let sd = (d + width / 2.0).abs() - width / 2.0;
                let cov = (0.5 - sd * k).clamp(0.0, 1.0);
                self.put(px, py, c, cov);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn text(&mut self, font: &FontFace, x: f32, baseline: f32, px: f32, s: &str, c: Rgb, max_w: f32) {
        let text_w = |st: &str| -> f32 { st.chars().map(|ch| font.pick(ch).metrics(ch, px).advance_width).sum() };
        let shown: String = if text_w(s) <= max_w {
            s.to_string()
        } else {
            let ell = text_w("…");
            let mut acc = 0.0;
            let mut out = String::new();
            for ch in s.chars() {
                let w = font.pick(ch).metrics(ch, px).advance_width;
                if acc + w + ell > max_w {
                    break;
                }
                acc += w;
                out.push(ch);
            }
            out.push('…');
            out
        };
        let k = self.k;
        let mut pen = x * k;
        for ch in shown.chars() {
            let (m, bitmap) = font.pick(ch).rasterize(ch, px * k);
            let gx = (pen + m.xmin as f32).round() as i64;
            let gy = (baseline * k - m.height as f32 - m.ymin as f32).round() as i64;
            for by in 0..m.height {
                for bx in 0..m.width {
                    let cov = bitmap[by * m.width + bx] as f32 / 255.0;
                    self.put(gx + bx as i64, gy + by as i64, c, cov);
                }
            }
            pen += m.advance_width;
        }
    }
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_boxes(
    buf: &mut [u8],
    pw: u32,
    ph: u32,
    scale: f32,
    rects: &[ScreenRect],
    palette: &PillPalette,
    label: &str,
    font: Option<&FontFace>,
) {
    draw_boxes_with_hint(buf, pw, ph, scale, rects, palette, label, None, font);
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_boxes_with_hint(
    buf: &mut [u8],
    pw: u32,
    ph: u32,
    scale: f32,
    rects: &[ScreenRect],
    palette: &PillPalette,
    label: &str,
    hint: Option<&str>,
    font: Option<&FontFace>,
) {
    buf.fill(0);
    let mut canvas = Canvas {
        buf,
        w: pw,
        h: ph,
        k: scale,
    };
    let bw = palette.border_width.max(1.0);
    for r in rects {
        let (x, y, w, h) = (r.x as f32, r.y as f32, r.w as f32, r.h as f32);
        let rad = palette.radius_md.min(w / 2.0).min(h / 2.0);
        canvas.rrect(x, y, w, h, rad, palette.card, 1.0);
        canvas.rrect_line(x, y, w, h, rad, bw, palette.line);
        if let Some(f) = font {
            let show_two_lines = hint.is_some_and(|h_txt| !h_txt.is_empty()) && r.w >= 140 && r.h >= 60;
            if show_two_lines {
                let px = if r.w < 200 { 13.0 } else { 15.0 };
                let max_w = (w - 24.0).max(16.0);
                let tw: f32 = label.chars().map(|ch| f.pick(ch).metrics(ch, px).advance_width).sum();
                let tx = x + (w - tw.min(max_w)) * 0.5;
                canvas.text(f, tx, y + h * 0.5 - 4.0, px, label, palette.text, max_w);

                if let Some(hint_text) = hint {
                    let px_hint = if r.w < 260 { 11.0 } else { 12.5 };
                    let hw: f32 = hint_text
                        .chars()
                        .map(|ch| f.pick(ch).metrics(ch, px_hint).advance_width)
                        .sum();
                    let hx = x + (w - hw.min(max_w)) * 0.5;
                    canvas.text(f, hx, y + h * 0.5 + 18.0, px_hint, hint_text, palette.muted, max_w);
                }
            } else if r.w >= 48 && r.h >= 24 {
                let px = if r.w < 160 || r.h < 36 { 12.0 } else { 15.0 };
                let max_w = (w - 16.0).max(16.0);
                let tw: f32 = label
                    .chars()
                    .map(|ch| f.pick(ch).metrics(ch, px).advance_width)
                    .sum();
                let drawn_w = tw.min(max_w);
                let tx = x + (w - drawn_w) * 0.5;
                let baseline = y + h * 0.5 + px * 0.35;
                canvas.text(f, tx, baseline, px, label, palette.text, max_w);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pill_theme;

    #[test]
    fn output_local_rects_clips_and_translates_multi_monitor() {
        let rects = vec![
            ScreenRect { x: 100, y: 50, w: 400, h: 300 },
            ScreenRect { x: 1820, y: 100, w: 300, h: 200 }, // spans 1920 boundary
            ScreenRect { x: 2500, y: 100, w: 200, h: 200 }, // only on second monitor
        ];
        // Left monitor: (0, 0) 1920x1080
        let left = output_local_rects(&rects, 0, 0, 1920, 1080);
        assert_eq!(
            left,
            vec![
                ScreenRect { x: 100, y: 50, w: 400, h: 300 },
                ScreenRect { x: 1820, y: 100, w: 100, h: 200 },
            ]
        );
        // Right monitor: (1920, 0) 1920x1080
        let right = output_local_rects(&rects, 1920, 0, 1920, 1080);
        assert_eq!(
            right,
            vec![
                ScreenRect { x: 0, y: 100, w: 200, h: 200 },
                ScreenRect { x: 580, y: 100, w: 200, h: 200 },
            ]
        );
    }

    #[test]
    fn draw_boxes_renders_solid_card_border_and_text() {
        let pal = pill_theme::palette("minimalSlate", true);
        let font = load_font_for(pal.font_body);
        let (pw, ph) = (400u32, 240u32);
        let mut buf = vec![0u8; (pw * ph * 4) as usize];
        let rects = vec![ScreenRect { x: 40, y: 30, w: 240, h: 120 }];
        draw_boxes(&mut buf, pw, ph, 1.0, &rects, &pal, "Conteúdo ocultado", font.as_ref());

        // Outside box remains fully transparent
        assert_eq!(&buf[0..4], &[0, 0, 0, 0]);
        // Center of box is opaque card color (or text color); top-left interior is solid card
        let inside_idx = ((45 * pw + 55) * 4) as usize;
        assert_eq!(buf[inside_idx + 3], 255);
        assert_eq!(
            (buf[inside_idx + 2] as f32, buf[inside_idx + 1] as f32, buf[inside_idx] as f32),
            pal.card
        );
    }

    #[test]
    fn draw_boxes_with_hint_renders_exit_hint_and_translates() {
        let pal = pill_theme::palette("minimalSlate", true);
        let font = load_font_for(pal.font_body);
        let (pw, ph) = (480u32, 240u32);
        let mut buf_plain = vec![0u8; (pw * ph * 4) as usize];
        let mut buf_hint = vec![0u8; (pw * ph * 4) as usize];
        let rects = vec![ScreenRect { x: 20, y: 20, w: 440, h: 200 }];
        let hint_pt = crate::i18n::tr_msg_in("Super+Q fecha a janela · Alt+Tab troca", "pt-BR");
        let hint_en = crate::i18n::tr_msg_in("Super+Q fecha a janela · Alt+Tab troca", "en-US");
        assert_ne!(hint_pt, hint_en);
        assert_eq!(hint_en, "Super+Q closes window · Alt+Tab switches");

        draw_boxes_with_hint(&mut buf_plain, pw, ph, 1.0, &rects, &pal, "Conteúdo ocultado", None, font.as_ref());
        draw_boxes_with_hint(
            &mut buf_hint,
            pw,
            ph,
            1.0,
            &rects,
            &pal,
            "Conteúdo ocultado",
            Some(&hint_pt),
            font.as_ref(),
        );
        if font.is_some() {
            assert_ne!(buf_plain, buf_hint, "hint text must visibly change rendered box buffer");
        }
    }
}
