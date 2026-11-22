//! Linux tray icon PNG renderer (64x64 urgency badge using fontconfig + fontdue).

use crate::platform::TrayIcon;

pub struct LinuxTrayIcon;

pub static LINUX_TRAY_ICON: LinuxTrayIcon = LinuxTrayIcon;

impl TrayIcon for LinuxTrayIcon {
    fn is_supported(&self) -> bool {
        true
    }

    fn render_icon_png(&self, label: &str, urgency: u8) -> Result<Vec<u8>, String> {
        render_tray_icon_png(label, urgency).ok_or_else(|| "no font available".to_string())
    }
}

struct Font(fontdue::Font);

impl Font {
    fn text_width(&self, text: &str, px: f32) -> f32 {
        text.chars().map(|c| self.0.metrics(c, px).advance_width).sum()
    }
}

fn font_file(pattern: &str) -> Option<Vec<u8>> {
    let path = std::process::Command::new("fc-match")
        .args(["-f", "%{file}", pattern])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|p| !p.is_empty())?;
    std::fs::read(path).ok()
}

/// Tray digits only need the Latin bold font (loaded once; no CJK fallback).
fn load_font() -> Option<Font> {
    static TRAY_FONT: std::sync::OnceLock<Option<fontdue::Font>> = std::sync::OnceLock::new();
    TRAY_FONT
        .get_or_init(|| fontdue::Font::from_bytes(font_file("sans:bold")?, fontdue::FontSettings::default()).ok())
        .clone()
        .map(Font)
}

/// 64x64 PNG tray icon: colored rounded square (urgency) with the label in white.
pub fn render_tray_icon_png(label: &str, urgency: u8) -> Option<Vec<u8>> {
    let font = load_font()?;
    const N: u32 = 64;
    let mut rgba = vec![0u8; (N * N * 4) as usize];
    let bg: (f32, f32, f32) = match urgency {
        2 => (220.0, 38.0, 38.0),
        1 => (217.0, 119.0, 6.0),
        _ => (13.0, 148.0, 136.0),
    };
    let r = 14.0;
    for y in 0..N {
        for x in 0..N {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let cx = fx.clamp(r, N as f32 - r);
            let cy = fy.clamp(r, N as f32 - r);
            let d = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
            let cov = (r - d + 0.5).clamp(0.0, 1.0);
            let i = ((y * N + x) * 4) as usize;
            rgba[i] = bg.0 as u8;
            rgba[i + 1] = bg.1 as u8;
            rgba[i + 2] = bg.2 as u8;
            rgba[i + 3] = (255.0 * cov) as u8;
        }
    }
    // Largest font size that fits.
    let mut px = 46.0;
    while px > 18.0 && font.text_width(label, px) > N as f32 - 8.0 {
        px -= 2.0;
    }
    let line = font.0.horizontal_line_metrics(px);
    let ascent = line.map_or(px * 0.8, |l| l.ascent);
    let descent = line.map_or(-px * 0.2, |l| l.descent);
    let baseline = (N as f32 + ascent + descent) / 2.0;
    let mut pen = (N as f32 - font.text_width(label, px)) / 2.0;
    for ch in label.chars() {
        let (m, bitmap) = font.0.rasterize(ch, px);
        let gx = (pen + m.xmin as f32).round() as i32;
        let gy = (baseline - m.height as f32 - m.ymin as f32).round() as i32;
        for by in 0..m.height {
            for bx in 0..m.width {
                let cov = bitmap[by * m.width + bx] as f32 / 255.0;
                let (x, y) = (gx + bx as i32, gy + by as i32);
                if cov > 0.0 && x >= 0 && y >= 0 && (x as u32) < N && (y as u32) < N {
                    let i = ((y as u32 * N + x as u32) * 4) as usize;
                    for c in 0..3 {
                        rgba[i + c] = (255.0 * cov + rgba[i + c] as f32 * (1.0 - cov)) as u8;
                    }
                }
            }
        }
        pen += m.advance_width;
    }
    Some(encode_png(N, N, &rgba))
}

/// Minimal PNG encoder (RGBA8, no filter, zlib through flate2).
fn encode_png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    use std::io::Write;
    fn crc32(data: &[u8]) -> u32 {
        let mut c = 0xFFFF_FFFFu32;
        for &b in data {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
        !c
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend_from_slice(data);
        out.extend(&body);
        out.extend(crc32(&body).to_be_bytes());
    }
    let mut raw = Vec::with_capacity(((w * 4 + 1) * h) as usize);
    for row in rgba.chunks((w * 4) as usize) {
        raw.push(0);
        raw.extend_from_slice(row);
    }
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    let _ = z.write_all(&raw);
    let idat = z.finish().unwrap_or_default();
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend(w.to_be_bytes());
    ihdr.extend(h.to_be_bytes());
    ihdr.extend([8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &idat);
    chunk(&mut out, b"IEND", &[]);
    out
}
