//! Linux platform implementation (Hyprland/X11/Wayland, `grim`, `notify-send`, `/proc`).

pub mod admin_contract;
pub mod overlay;
pub mod pill;
pub mod shader;
pub mod toplevel_capture;
pub mod tray;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use super::{
    ActiveWindow, AdminContract, NotificationRequest, Notifier, NotifyUrgency, Overlay, PillHost,
    Platform, ProcessInfo, RgbFrame, ScreenCapture, ScreenRect, ScreenShader, TrayIcon,
    WindowGeometry, WindowRecord,
};

pub struct LinuxPlatform;

pub static LINUX_PLATFORM: LinuxPlatform = LinuxPlatform;

static LINUX_ACTIVE_WINDOW: LinuxActiveWindow = LinuxActiveWindow;
static LINUX_SCREEN_CAPTURE: LinuxScreenCapture = LinuxScreenCapture;
static LINUX_NOTIFIER: LinuxNotifier = LinuxNotifier;
static LINUX_PROCESS_INFO: LinuxProcessInfo = LinuxProcessInfo;

static IS_HYPRLAND: OnceLock<bool> = OnceLock::new();

fn has_hyprland() -> bool {
    *IS_HYPRLAND.get_or_init(|| {
        std::env::var("HYPRLAND_INSTANCE_SIGNATURE").is_ok()
            || Command::new("which")
                .arg("hyprctl")
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
    })
}

fn which(bin: &str) -> bool {
    std::env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .any(|d| Path::new(d).join(bin).is_file())
}

impl Platform for LinuxPlatform {
    fn name(&self) -> &'static str {
        "linux"
    }
    fn active_window(&self) -> &dyn ActiveWindow {
        &LINUX_ACTIVE_WINDOW
    }
    fn screen_capture(&self) -> &dyn ScreenCapture {
        &LINUX_SCREEN_CAPTURE
    }
    fn notifier(&self) -> &dyn Notifier {
        &LINUX_NOTIFIER
    }
    fn process_info(&self) -> &dyn ProcessInfo {
        &LINUX_PROCESS_INFO
    }
    fn overlay(&self) -> &dyn Overlay {
        &overlay::LINUX_OVERLAY
    }
    fn tray_icon(&self) -> &dyn TrayIcon {
        &tray::LINUX_TRAY_ICON
    }
    fn pill_host(&self) -> &dyn PillHost {
        &pill::LINUX_PILL_HOST
    }
    fn admin_contract(&self) -> &dyn AdminContract {
        &admin_contract::LINUX_ADMIN_CONTRACT
    }
    fn screen_shader(&self) -> &dyn ScreenShader {
        &shader::LINUX_SCREEN_SHADER
    }
}

pub struct LinuxActiveWindow;

/// Parses Hyprland's `fullscreen` field (`bool` on older versions, `0 | 1 | 2 | 3` bitmask on newer ones).
pub fn parse_hyprland_fullscreen(v: &serde_json::Value) -> bool {
    v.get("fullscreen").is_some_and(|val| match val {
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::Number(n) => n.as_i64().is_some_and(|i| i != 0),
        _ => false,
    })
}

/// Parses `hyprctl activewindow -j` stdout into a [`WindowRecord`].
pub fn parse_hyprland_active_window(bytes: &[u8]) -> Option<WindowRecord> {
    let v = serde_json::from_slice::<serde_json::Value>(bytes).ok()?;
    let obj = v.as_object()?;
    if obj.is_empty() {
        return None;
    }
    let address = v
        .get("address")
        .and_then(|a| a.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let class = v
        .get("class")
        .and_then(|c| c.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let initial_class = v
        .get("initialClass")
        .and_then(|c| c.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let title = v
        .get("title")
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let pid = v.get("pid").and_then(|p| p.as_u64()).unwrap_or(0) as u32;
    let geometry = (|| {
        let at = v.get("at")?.as_array()?;
        let size = v.get("size")?.as_array()?;
        Some(WindowGeometry {
            x: at.first()?.as_i64()?,
            y: at.get(1)?.as_i64()?,
            w: size.first()?.as_i64()?,
            h: size.get(1)?.as_i64()?,
        })
    })();
    let fullscreen = parse_hyprland_fullscreen(&v);
    Some(WindowRecord {
        address,
        class,
        initial_class,
        title,
        pid,
        geometry,
        fullscreen,
    })
}

impl ActiveWindow for LinuxActiveWindow {
    fn is_supported(&self) -> bool {
        has_hyprland()
    }

    fn focused_window(&self) -> Result<Option<WindowRecord>, String> {
        if !has_hyprland() {
            return Ok(None);
        }
        let Ok(out) = Command::new("hyprctl").args(["activewindow", "-j"]).output() else {
            return Ok(None);
        };
        if !out.status.success() {
            return Ok(None);
        }
        Ok(parse_hyprland_active_window(&out.stdout))
    }

    fn all_windows(&self) -> Result<Vec<WindowRecord>, String> {
        let mut list = Vec::new();
        if has_hyprland() {
            if let Ok(output) = Command::new("hyprctl").args(["clients", "-j"]).output() {
                if output.status.success() {
                    if let Ok(arr) = serde_json::from_slice::<Vec<serde_json::Value>>(&output.stdout) {
                        for item in arr {
                            let address = item
                                .get("address")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            let class = item
                                .get("class")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            let initial_class = item
                                .get("initialClass")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            let title = item
                                .get("title")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            let pid = item.get("pid").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                            let fullscreen = parse_hyprland_fullscreen(&item);
                            if !class.is_empty() || !title.is_empty() || !address.is_empty() {
                                list.push(WindowRecord {
                                    address,
                                    class,
                                    initial_class,
                                    title,
                                    pid,
                                    geometry: None,
                                    fullscreen,
                                });
                            }
                        }
                    }
                }
            }
        }

        if list.is_empty() {
            if let Ok(output) = Command::new("wmctrl").arg("-l").output() {
                if output.status.success() {
                    for line in String::from_utf8_lossy(&output.stdout).lines() {
                        let t = line.trim();
                        if !t.is_empty() {
                            list.push(WindowRecord {
                                title: t.to_string(),
                                ..Default::default()
                            });
                        }
                    }
                }
            }
        }

        Ok(list)
    }

    fn close_window_by_address(&self, address: &str) -> Result<(), String> {
        if has_hyprland() && !address.is_empty() {
            let _ = Command::new("hyprctl")
                .args(["dispatch", "closewindow", &format!("address:{address}")])
                .output();
        }
        Ok(())
    }

    fn close_window_by_pid(&self, pid: u32) -> Result<(), String> {
        if has_hyprland() && pid > 0 {
            let _ = Command::new("hyprctl")
                .args(["dispatch", "closewindow", &format!("pid:{pid}")])
                .output();
        }
        Ok(())
    }

    fn close_window_by_class_pattern(&self, class_pattern: &str) -> Result<(), String> {
        if has_hyprland() && !class_pattern.is_empty() {
            let _ = Command::new("hyprctl")
                .args([
                    "dispatch",
                    "closewindow",
                    &format!("class:(?i).*{class_pattern}.*"),
                ])
                .output();
        }
        Ok(())
    }

    fn close_window_by_title(&self, title: &str) -> Result<(), String> {
        if title.is_empty() {
            return Ok(());
        }
        if has_hyprland() {
            let _ = Command::new("hyprctl")
                .args(["dispatch", "closewindow", &format!("title:{title}")])
                .output();
        }
        let _ = Command::new("wmctrl").args(["-c", title]).output();
        Ok(())
    }

    fn is_screen_locked(&self) -> Result<bool, String> {
        Ok(["hyprlock", "swaylock", "gtklock"].iter().any(|p| {
            Command::new("pidof")
                .arg(p)
                .stdout(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        }))
    }

    fn workarea_for_window(&self, geometry: WindowGeometry) -> Option<ScreenRect> {
        cached_hyprland_workarea_for_window(geometry)
    }
}

/// Parses `hyprctl monitors -j` output into monitor usable workareas `(x, y, w, h)`
/// with Hyprland's `reserved` `[left, top, right, bottom]` panel margins subtracted.
pub fn parse_hyprland_monitor_workareas(bytes: &[u8]) -> Vec<ScreenRect> {
    let Ok(arr) = serde_json::from_slice::<Vec<serde_json::Value>>(bytes) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for m in arr {
        let Some(mx) = m.get("x").and_then(|v| v.as_i64()) else { continue };
        let Some(my) = m.get("y").and_then(|v| v.as_i64()) else { continue };
        let Some(pw) = m.get("width").and_then(|v| v.as_i64()) else { continue };
        let Some(ph) = m.get("height").and_then(|v| v.as_i64()) else { continue };
        let scale = m.get("scale").and_then(|v| v.as_f64()).filter(|s| *s > 0.1).unwrap_or(1.0);
        let transform = m.get("transform").and_then(|v| v.as_i64()).unwrap_or(0);
        let (phys_w, phys_h) = if transform % 2 == 1 { (ph, pw) } else { (pw, ph) };
        let lw = (phys_w as f64 / scale).round() as i64;
        let lh = (phys_h as f64 / scale).round() as i64;
        let res = m.get("reserved").and_then(|v| v.as_array());
        let r_at = |idx: usize| -> i64 {
            res.and_then(|a| a.get(idx))
                .and_then(|v| v.as_i64())
                .unwrap_or(0)
                .max(0)
        };
        let (rl, rt, rr, rb) = (r_at(0), r_at(1), r_at(2), r_at(3));
        let wx = mx + rl;
        let wy = my + rt;
        let ww = (lw - rl - rr).max(1);
        let wh = (lh - rt - rb).max(1);
        out.push(ScreenRect {
            x: wx as i32,
            y: wy as i32,
            w: ww as i32,
            h: wh as i32,
        });
    }
    out
}

pub fn pick_workarea_for_window(workareas: &[ScreenRect], geometry: WindowGeometry) -> Option<ScreenRect> {
    if workareas.is_empty() || geometry.w <= 0 || geometry.h <= 0 {
        return None;
    }
    let cx = geometry.x + geometry.w / 2;
    let cy = geometry.y + geometry.h / 2;
    if let Some(m) = workareas.iter().find(|r| {
        cx >= r.x as i64
            && cx < (r.x + r.w) as i64
            && cy >= r.y as i64
            && cy < (r.y + r.h) as i64
    }) {
        return Some(*m);
    }
    // Fallback: monitor with largest intersection area with window
    workareas
        .iter()
        .copied()
        .max_by_key(|r| {
            let x0 = geometry.x.max(r.x as i64);
            let y0 = geometry.y.max(r.y as i64);
            let x1 = (geometry.x + geometry.w).min((r.x + r.w) as i64);
            let y1 = (geometry.y + geometry.h).min((r.y + r.h) as i64);
            (x1 - x0).max(0) * (y1 - y0).max(0)
        })
}

fn cached_hyprland_workarea_for_window(geometry: WindowGeometry) -> Option<ScreenRect> {
    if !has_hyprland() {
        return None;
    }
    static CACHE: OnceLock<parking_lot::Mutex<(std::time::Instant, Vec<ScreenRect>)>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| {
        parking_lot::Mutex::new((
            std::time::Instant::now() - std::time::Duration::from_secs(10),
            Vec::new(),
        ))
    });
    let mut guard = cache.lock();
    if guard.0.elapsed() >= std::time::Duration::from_secs(2) {
        if let Ok(out) = Command::new("hyprctl").args(["monitors", "-j"]).output() {
            if out.status.success() {
                guard.1 = parse_hyprland_monitor_workareas(&out.stdout);
                guard.0 = std::time::Instant::now();
            }
        }
    }
    pick_workarea_for_window(&guard.1, geometry)
}

pub struct LinuxScreenCapture;

/// Binary PPM (P6, maxval 255) parser.
pub fn parse_ppm(bytes: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    let mut fields = Vec::new();
    let mut i = 0;
    while fields.len() < 4 && i < bytes.len() {
        if bytes[i] == b'#' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if bytes[i].is_ascii_whitespace() {
            i += 1;
        } else {
            let start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            fields.push(std::str::from_utf8(&bytes[start..i]).ok()?.to_string());
        }
    }
    if fields.len() < 4 || fields[0] != "P6" || fields[3] != "255" {
        return None;
    }
    let (w, h): (usize, usize) = (fields[1].parse().ok()?, fields[2].parse().ok()?);
    let data = bytes.get(i + 1..i + 1 + w * h * 3)?.to_vec();
    Some((w, h, data))
}

fn prop_lower(props: &serde_json::Map<String, serde_json::Value>, key: &str) -> String {
    props
        .get(key)
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_lowercase()
}

fn looks_like_screencast_text(s: &str) -> bool {
    s.contains("xdph")
        || s.contains("xdg-desktop-portal")
        || s.contains("screencast")
        || s.contains("screen-cast")
        || s.contains("mutter-screen-cast")
        || s.contains("kwin-screencast")
}

/// Inspects `pw-dump` JSON output and returns `true` when an `xdg-desktop-portal` /
/// compositor PipeWire video capture node is actively `"running"`.
pub fn parse_pipewire_screencast_active(bytes: &[u8]) -> bool {
    let Ok(items) = serde_json::from_slice::<Vec<serde_json::Value>>(bytes) else {
        return false;
    };
    let mut portal_clients = std::collections::HashSet::new();
    for item in &items {
        if item.get("type").and_then(|v| v.as_str()) != Some("PipeWire:Interface:Client") {
            continue;
        }
        let Some(id) = item.get("id").and_then(|v| v.as_u64()) else {
            continue;
        };
        let Some(props) = item
            .get("info")
            .and_then(|i| i.get("props"))
            .and_then(|p| p.as_object())
        else {
            continue;
        };
        let app_name = prop_lower(props, "application.name");
        let bin = prop_lower(props, "application.process.binary");
        if looks_like_screencast_text(&app_name) || looks_like_screencast_text(&bin) {
            portal_clients.insert(id);
        }
    }

    for item in &items {
        if item.get("type").and_then(|v| v.as_str()) != Some("PipeWire:Interface:Node") {
            continue;
        }
        let Some(info) = item.get("info") else {
            continue;
        };
        let state = info.get("state").and_then(|v| v.as_str()).unwrap_or("");
        if !state.eq_ignore_ascii_case("running") {
            continue;
        }
        let Some(props) = info.get("props").and_then(|p| p.as_object()) else {
            continue;
        };
        let media_class = prop_lower(props, "media.class");
        if !media_class.starts_with("video/source")
            && !media_class.starts_with("stream/output/video")
        {
            continue;
        }
        let device_api = prop_lower(props, "device.api");
        let media_role = prop_lower(props, "media.role");
        if device_api == "v4l2" || device_api == "libcamera" || media_role == "camera" {
            continue;
        }
        if media_role == "screen" {
            return true;
        }
        let owned_by_portal = props
            .get("client.id")
            .and_then(|v| v.as_u64())
            .is_some_and(|cid| portal_clients.contains(&cid));
        if owned_by_portal {
            return true;
        }
        for key in [
            "node.name",
            "media.name",
            "node.description",
            "application.name",
            "application.process.binary",
        ] {
            if looks_like_screencast_text(&prop_lower(props, key)) {
                return true;
            }
        }
    }
    false
}

fn pipewire_socket_exists() -> bool {
    let Some(dir) = std::env::var_os("PIPEWIRE_RUNTIME_DIR")
        .or_else(|| std::env::var_os("XDG_RUNTIME_DIR"))
    else {
        return false;
    };
    let name = std::env::var("PIPEWIRE_REMOTE").unwrap_or_else(|_| "pipewire-0".to_string());
    Path::new(&dir).join(name).exists()
}

impl ScreenCapture for LinuxScreenCapture {
    fn is_supported(&self) -> bool {
        std::env::var("HYPRLAND_INSTANCE_SIGNATURE").is_ok() && which("grim") && which("hyprctl")
    }

    fn capture_window_rgb(&self, geometry: WindowGeometry, max_side: f64) -> Result<RgbFrame, String> {
        let scale = (max_side / geometry.w.max(geometry.h) as f64).min(1.0);
        let geom_arg = format!("{},{} {}x{}", geometry.x, geometry.y, geometry.w, geometry.h);
        let out = Command::new("grim")
            .args(["-g", &geom_arg, "-s", &format!("{scale:.4}"), "-t", "ppm", "-"])
            .stderr(Stdio::null())
            .output()
            .map_err(|e| format!("grim failed: {e}"))?;
        if !out.status.success() {
            return Err(format!("grim exited with {}", out.status));
        }
        let (width, height, pixels) =
            parse_ppm(&out.stdout).ok_or_else(|| "invalid PPM output from grim".to_string())?;
        Ok(RgbFrame {
            width,
            height,
            pixels,
            from_window_buffer: false,
        })
    }

    fn capture_window_by_address_rgb(
        &self,
        window_address: &str,
        geometry: WindowGeometry,
        max_side: f64,
    ) -> Result<RgbFrame, String> {
        if !window_address.trim().is_empty() {
            match toplevel_capture::capture_toplevel_by_address(window_address, max_side) {
                Ok(frame) => return Ok(frame),
                Err(err) => {
                    eprintln!(
                        "chronos screen guard: toplevel export failed for {window_address}: {err}; falling back to grim"
                    );
                }
            }
        }
        self.capture_window_rgb(geometry, max_side)
    }

    fn is_screen_sharing(&self) -> Result<bool, String> {
        if !pipewire_socket_exists() {
            return Ok(false);
        }
        let Ok(out) = Command::new("pw-dump").stderr(Stdio::null()).output() else {
            return Ok(false);
        };
        if !out.status.success() {
            return Ok(false);
        }
        Ok(parse_pipewire_screencast_active(&out.stdout))
    }
}

pub struct LinuxNotifier;

impl Notifier for LinuxNotifier {
    fn notify(&self, req: NotificationRequest<'_>) -> Result<(), String> {
        let urgency = match req.urgency {
            NotifyUrgency::Low => "low",
            NotifyUrgency::Normal => "normal",
            NotifyUrgency::Critical => "critical",
        };
        let output = Command::new("notify-send")
            .args(["-a", req.app_name, "-u", urgency, req.summary, req.body])
            .output()
            .map_err(|e| format!("notify-send failed: {e}"))?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!("notify-send exited with {}", output.status))
        }
    }
}

pub struct LinuxProcessInfo;

impl ProcessInfo for LinuxProcessInfo {
    fn exe_path(&self, pid: u32) -> Result<Option<PathBuf>, String> {
        if pid == 0 {
            return Ok(None);
        }
        Ok(std::fs::read_link(format!("/proc/{pid}/exe")).ok())
    }

    fn cmdline(&self, pid: u32) -> Result<Vec<String>, String> {
        if pid == 0 {
            return Ok(Vec::new());
        }
        Ok(std::fs::read(format!("/proc/{pid}/cmdline"))
            .map(|b| {
                b.split(|&c| c == 0)
                    .filter(|a| !a.is_empty())
                    .map(|a| String::from_utf8_lossy(a).to_string())
                    .collect()
            })
            .unwrap_or_default())
    }

    fn environ(&self, pid: u32) -> Result<HashMap<String, String>, String> {
        if pid == 0 {
            return Ok(HashMap::new());
        }
        let path = format!("/proc/{pid}/environ");
        Ok(match std::fs::read(&path) {
            Ok(bytes) => crate::detector::read_process_environ_from_bytes(&bytes),
            Err(_) => HashMap::new(),
        })
    }

    fn scope(&self, pid: u32) -> Result<Option<String>, String> {
        if pid == 0 {
            return Ok(None);
        }
        let Ok(text) = std::fs::read_to_string(format!("/proc/{pid}/cgroup")) else {
            return Ok(None);
        };
        let Some(path) = text.lines().find_map(|l| l.strip_prefix("0::")) else {
            return Ok(None);
        };
        Ok(path
            .rsplit('/')
            .find(|seg| seg.starts_with("app-") && seg.ends_with(".scope"))
            .map(str::to_string))
    }

    fn is_sandboxed(&self, pid: u32) -> Result<bool, String> {
        if pid == 0 {
            return Ok(false);
        }
        Ok(Path::new(&format!("/proc/{pid}/root/.flatpak-info")).exists())
    }

    fn terminate_pid(&self, pid: u32) -> Result<(), String> {
        if pid <= 1 {
            return Ok(());
        }
        let _ = Command::new("kill").args(["-15", &pid.to_string()]).output();
        Ok(())
    }

    fn terminate_by_pattern(&self, pattern: &str) -> Result<(), String> {
        if pattern.is_empty() {
            return Ok(());
        }
        let _ = Command::new("pkill").args(["-15", "-f", pattern]).output();
        Ok(())
    }

    fn lower_current_thread_priority(&self) -> Result<(), String> {
        if let Some(tid) = std::fs::read_link("/proc/thread-self")
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
        {
            let _ = Command::new("renice")
                .args(["-n", "19", "-p", &tid])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hyprland_fullscreen_variants() {
        assert!(!parse_hyprland_fullscreen(&serde_json::json!({})));
        assert!(!parse_hyprland_fullscreen(&serde_json::json!({"fullscreen": false})));
        assert!(parse_hyprland_fullscreen(&serde_json::json!({"fullscreen": true})));
        assert!(!parse_hyprland_fullscreen(&serde_json::json!({"fullscreen": 0})));
        assert!(parse_hyprland_fullscreen(&serde_json::json!({"fullscreen": 1})));
        assert!(parse_hyprland_fullscreen(&serde_json::json!({"fullscreen": 2})));
        assert!(parse_hyprland_fullscreen(&serde_json::json!({"fullscreen": 3})));

        let fs_win = parse_hyprland_active_window(
            br#"{"address":"0xabc","class":"firefox","initialClass":"firefox","title":"Slides","pid":123,"at":[0,0],"size":[1920,1080],"fullscreen":2}"#,
        )
        .unwrap();
        assert!(fs_win.fullscreen);
        assert_eq!(fs_win.class, "firefox");
        assert_eq!(fs_win.pid, 123);

        let normal_win = parse_hyprland_active_window(
            br#"{"address":"0xdef","class":"kitty","title":"shell","pid":99,"fullscreen":0}"#,
        )
        .unwrap();
        assert!(!normal_win.fullscreen);

        assert!(parse_hyprland_active_window(b"{}").is_none());
        assert!(parse_hyprland_active_window(b"not-json").is_none());
    }

    #[test]
    fn detects_active_pipewire_screencast_without_false_positives() {
        // Webcam (v4l2) running + idle screencast + audio sink: NOT screen sharing.
        let webcam_only = br#"[
            {"id": 10, "type": "PipeWire:Interface:Client", "info": {"props": {"application.name": "xdg-desktop-portal-hyprland"}}},
            {"id": 11, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Video/Source", "device.api": "v4l2", "media.role": "Camera", "node.name": "v4l2_input.pci"}}},
            {"id": 12, "type": "PipeWire:Interface:Node", "info": {"state": "suspended", "props": {"client.id": 10, "media.class": "Video/Source", "node.name": "xdph-streaming-1"}}},
            {"id": 13, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Audio/Sink", "node.name": "alsa_output"}}}
        ]"#;
        assert!(!parse_pipewire_screencast_active(webcam_only));

        // Running screencast owned by xdg-desktop-portal-hyprland client: active!
        let portal_active = br#"[
            {"id": 10, "type": "PipeWire:Interface:Client", "info": {"props": {"application.process.binary": "xdg-desktop-portal-hyprland"}}},
            {"id": 12, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"client.id": 10, "media.class": "Video/Source", "node.name": "Hyprland"}}}
        ]"#;
        assert!(parse_pipewire_screencast_active(portal_active));

        // Running node with media.role=Screen: active!
        let role_screen = br#"[
            {"id": 22, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": {"media.class": "Video/Source", "media.role": "Screen", "node.name": "mutter-screen-cast-1"}}}
        ]"#;
        assert!(parse_pipewire_screencast_active(role_screen));

        assert!(!parse_pipewire_screencast_active(b"[]"));
        assert!(!parse_pipewire_screencast_active(b"bad"));
    }

    #[test]
    fn parses_hyprland_monitor_workareas_and_picks_for_window() {
        let json = br#"[
            {"x": 0, "y": 0, "width": 1920, "height": 1080, "scale": 1.0, "transform": 0, "reserved": [0, 35, 0, 48]},
            {"x": 1920, "y": 0, "width": 2560, "height": 1440, "scale": 1.6, "transform": 0, "reserved": [0, 30, 0, 0]}
        ]"#;
        let areas = parse_hyprland_monitor_workareas(json);
        assert_eq!(areas.len(), 2);
        assert_eq!(areas[0], ScreenRect { x: 0, y: 35, w: 1920, h: 997 });
        assert_eq!(areas[1], ScreenRect { x: 1920, y: 30, w: 1600, h: 870 });

        assert_eq!(
            pick_workarea_for_window(&areas, WindowGeometry { x: 100, y: 50, w: 800, h: 600 }),
            Some(areas[0])
        );
        assert_eq!(
            pick_workarea_for_window(&areas, WindowGeometry { x: 2000, y: 100, w: 800, h: 600 }),
            Some(areas[1])
        );
    }
}
