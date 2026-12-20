//! Linux platform implementation (Hyprland/X11/Wayland, `grim`, `notify-send`, `/proc`).

pub mod admin_contract;
pub mod overlay;
pub mod pill;
pub mod port_owner;
pub mod shader;
pub mod toplevel_capture;
pub mod tray;

use std::collections::HashMap;
use std::ffi::OsStr;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use parking_lot::Mutex;
use smithay_client_toolkit::reexports::client::Connection;

use super::{
    ActiveWindow, AdminContract, NotificationRequest, Notifier, NotifyUrgency, Overlay, PillHost,
    Platform, ProcessInfo, RgbFrame, ScreenCapture, ScreenRect, ScreenShader, TrayIcon,
    WindowGeometry, WindowRecord, WindowVisibility,
};

pub struct LinuxPlatform;

pub static LINUX_PLATFORM: LinuxPlatform = LinuxPlatform;

static LINUX_ACTIVE_WINDOW: LinuxActiveWindow = LinuxActiveWindow;
static LINUX_SCREEN_CAPTURE: LinuxScreenCapture = LinuxScreenCapture;
static LINUX_NOTIFIER: LinuxNotifier = LinuxNotifier;
static LINUX_PROCESS_INFO: LinuxProcessInfo = LinuxProcessInfo;

static HYPRCTL_EXISTS: OnceLock<bool> = OnceLock::new();
static HYPRLAND_CACHE: OnceLock<Mutex<Option<(PathBuf, String)>>> = OnceLock::new();

pub(crate) fn volume_free_bytes(path: &Path) -> Result<u64, String> {
    super::statvfs_free_bytes(path)
}

pub(crate) fn resolve_xdg_runtime_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir));
        }
    }
    let uid = unsafe { libc::geteuid() };
    let candidate = PathBuf::from(format!("/run/user/{uid}"));
    candidate.is_dir().then_some(candidate)
}

pub(crate) fn parse_hyprland_instance_from_json(bytes: &[u8]) -> Option<String> {
    let arr = serde_json::from_slice::<Vec<serde_json::Value>>(bytes).ok()?;
    arr.into_iter()
        .max_by_key(|v| v.get("time").and_then(|t| t.as_i64()).unwrap_or(0))
        .and_then(|v| {
            v.get("instance")
                .and_then(|s| s.as_str())
                .map(|s| s.trim().to_string())
        })
        .filter(|s| !s.is_empty())
}

pub(crate) fn parse_hyprland_wl_socket_from_json(bytes: &[u8]) -> Option<String> {
    let arr = serde_json::from_slice::<Vec<serde_json::Value>>(bytes).ok()?;
    arr.into_iter()
        .max_by_key(|v| v.get("time").and_then(|t| t.as_i64()).unwrap_or(0))
        .and_then(|v| {
            v.get("wl_socket")
                .and_then(|s| s.as_str())
                .map(|s| s.trim().to_string())
        })
        .filter(|s| !s.is_empty())
}

fn hyprctl_instances_json(runtime: &Path) -> Option<Vec<u8>> {
    if !runtime.join("hypr").is_dir() {
        return None;
    }
    let out = Command::new("hyprctl")
        .env("XDG_RUNTIME_DIR", runtime)
        .args(["instances", "-j"])
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

/// Returns `HYPRLAND_INSTANCE_SIGNATURE` from the process env or discovers an active
/// Hyprland instance from `$XDG_RUNTIME_DIR/hypr` (needed when `chronos_proxy` starts
/// at `default.target` before Hyprland imports its env into `systemd --user`).
pub(crate) fn resolve_hyprland_instance() -> Option<String> {
    if let Ok(sig) = std::env::var("HYPRLAND_INSTANCE_SIGNATURE") {
        let trimmed = sig.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    let runtime = resolve_xdg_runtime_dir()?;
    let cache = HYPRLAND_CACHE.get_or_init(|| Mutex::new(None));
    {
        let guard = cache.lock();
        if let Some((cached_rt, cached_sig)) = guard.as_ref() {
            if cached_rt == &runtime && runtime.join("hypr").join(cached_sig).is_dir() {
                return Some(cached_sig.clone());
            }
        }
    }
    let bytes = hyprctl_instances_json(&runtime)?;
    let sig = parse_hyprland_instance_from_json(&bytes)?;
    *cache.lock() = Some((runtime, sig.clone()));
    Some(sig)
}

pub(crate) fn hyprctl_command() -> Command {
    let mut cmd = Command::new("hyprctl");
    if let Some(runtime) = resolve_xdg_runtime_dir() {
        cmd.env("XDG_RUNTIME_DIR", runtime);
    }
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none_or(|v| v.is_empty()) {
        if let Some(sig) = resolve_hyprland_instance() {
            cmd.env("HYPRLAND_INSTANCE_SIGNATURE", sig);
        }
    }
    cmd
}

fn has_hyprland() -> bool {
    let has_bin = *HYPRCTL_EXISTS.get_or_init(|| which("hyprctl"));
    has_bin && resolve_hyprland_instance().is_some()
}

fn is_non_x11_wayland_session() -> bool {
    if std::env::var("XDG_SESSION_TYPE")
        .ok()
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("x11"))
    {
        return false;
    }
    wayland_available()
}

fn has_usable_wmctrl() -> bool {
    if is_non_x11_wayland_session() || !which("wmctrl") {
        return false;
    }
    Command::new("wmctrl")
        .arg("-l")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub(crate) fn resolve_wayland_socket_in(
    runtime_dir: &Path,
    wayland_display_env: Option<&OsStr>,
    hypr_wl_socket: Option<&str>,
) -> Option<PathBuf> {
    if let Some(wd) = wayland_display_env.filter(|v| !v.is_empty()) {
        let p = PathBuf::from(wd);
        return Some(if p.is_absolute() { p } else { runtime_dir.join(p) });
    }
    let mut candidates = Vec::new();
    if let Some(hs) = hypr_wl_socket.map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(hs);
        candidates.push(if p.is_absolute() { p } else { runtime_dir.join(p) });
    }
    if let Ok(entries) = std::fs::read_dir(runtime_dir) {
        let mut scanned: Vec<PathBuf> = entries
            .flatten()
            .filter_map(|e| {
                let name = e.file_name();
                let s = name.to_string_lossy();
                (s.starts_with("wayland-") && !s.ends_with(".lock")).then(|| e.path())
            })
            .collect();
        scanned.sort();
        for p in scanned {
            if !candidates.contains(&p) {
                candidates.push(p);
            }
        }
    }
    candidates.into_iter().find(|p| UnixStream::connect(p).is_ok())
}

pub(crate) fn resolve_wayland_socket_path() -> Option<PathBuf> {
    let wd_env = std::env::var_os("WAYLAND_DISPLAY");
    if let Some(wd) = wd_env.as_deref().filter(|v| !v.is_empty()) {
        let p = PathBuf::from(wd);
        if p.is_absolute() {
            return Some(p);
        }
        return resolve_xdg_runtime_dir().map(|rt| rt.join(p));
    }
    let runtime = resolve_xdg_runtime_dir()?;
    let hypr_sock = hyprctl_instances_json(&runtime)
        .and_then(|bytes| parse_hyprland_wl_socket_from_json(&bytes));
    resolve_wayland_socket_in(&runtime, None, hypr_sock.as_deref())
}

pub(crate) fn wayland_available() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
        || resolve_wayland_socket_path().is_some()
}

pub(crate) fn connect_wayland() -> Result<Connection, String> {
    if std::env::var_os("WAYLAND_SOCKET").is_some()
        || std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
    {
        return Connection::connect_to_env().map_err(|e| format!("wayland: {e}"));
    }
    let path = resolve_wayland_socket_path()
        .ok_or_else(|| "wayland: no WAYLAND_DISPLAY or live socket".to_string())?;
    let stream = UnixStream::connect(&path).map_err(|e| format!("wayland: {e}"))?;
    Connection::from_socket(stream).map_err(|e| format!("wayland: {e}"))
}

fn apply_wayland_env(cmd: &mut Command) {
    if let Some(runtime) = resolve_xdg_runtime_dir() {
        cmd.env("XDG_RUNTIME_DIR", runtime);
    }
    if std::env::var_os("WAYLAND_DISPLAY").is_none_or(|v| v.is_empty()) {
        if let Some(sock) = resolve_wayland_socket_path() {
            if let Some(name) = sock.file_name() {
                cmd.env("WAYLAND_DISPLAY", name);
            }
        }
    }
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

/// VISIBLE-COUNT: ids dos workspaces na tela (`hyprctl monitors -j`: ativo + especial aberto).
pub fn parse_hyprland_active_workspaces(bytes: &[u8]) -> Vec<i64> {
    let Ok(arr) = serde_json::from_slice::<Vec<serde_json::Value>>(bytes) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for m in arr {
        for key in ["activeWorkspace", "specialWorkspace"] {
            if let Some(id) = m.get(key).and_then(|w| w.get("id")).and_then(|v| v.as_i64()) {
                if id != 0 && !out.contains(&id) {
                    out.push(id);
                }
            }
        }
    }
    out
}

/// VISIBLE-COUNT: `hyprctl clients -j` → registros com [`WindowVisibility`] (workspace na tela,
/// escondida/agrupada, geometria; flutuantes acima das lado a lado, por ordem de foco).
pub fn parse_hyprland_clients(bytes: &[u8], on_screen_ws: &[i64]) -> Vec<WindowRecord> {
    let Ok(arr) = serde_json::from_slice::<Vec<serde_json::Value>>(bytes) else {
        return Vec::new();
    };
    let str_of = |item: &serde_json::Value, k: &str| {
        item.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string()
    };
    let bool_of = |item: &serde_json::Value, k: &str, default: bool| {
        item.get(k).and_then(|v| v.as_bool()).unwrap_or(default)
    };
    let mut list = Vec::new();
    for item in arr {
        let address = str_of(&item, "address");
        let class = str_of(&item, "class");
        let initial_class = str_of(&item, "initialClass");
        let title = str_of(&item, "title");
        if class.is_empty() && title.is_empty() && address.is_empty() {
            continue;
        }
        let pid = item.get("pid").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        let fullscreen = parse_hyprland_fullscreen(&item);
        let geometry = (|| {
            let at = item.get("at")?.as_array()?;
            let size = item.get("size")?.as_array()?;
            Some(WindowGeometry {
                x: at.first()?.as_i64()?,
                y: at.get(1)?.as_i64()?,
                w: size.first()?.as_i64()?,
                h: size.get(1)?.as_i64()?,
            })
        })();
        let workspace = item.get("workspace").and_then(|w| w.get("id")).and_then(|v| v.as_i64());
        let pinned = bool_of(&item, "pinned", false);
        let floating = bool_of(&item, "floating", false);
        let focus_order = item.get("focusHistoryID").and_then(|v| v.as_i64()).unwrap_or(9_999).clamp(0, 9_999) as u32;
        let visibility = WindowVisibility {
            minimized: bool_of(&item, "hidden", false)
                || !bool_of(&item, "mapped", true)
                || !bool_of(&item, "visible", true),
            on_screen_workspace: pinned || workspace.is_some_and(|w| on_screen_ws.contains(&w)),
            workspace,
            // Flutuantes ficam acima das lado a lado; entre si, a de foco mais recente por cima.
            z: Some(if floating { focus_order } else { 10_000 + focus_order }),
        };
        list.push(WindowRecord {
            address,
            class,
            initial_class,
            title,
            pid,
            geometry,
            fullscreen,
            visibility: Some(visibility),
        });
    }
    list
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
        visibility: None,
    })
}

impl ActiveWindow for LinuxActiveWindow {
    fn is_supported(&self) -> bool {
        has_hyprland() || has_usable_wmctrl()
    }

    fn focused_window(&self) -> Result<Option<WindowRecord>, String> {
        if !has_hyprland() {
            return Ok(None);
        }
        let Ok(out) = hyprctl_command().args(["activewindow", "-j"]).output() else {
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
            let on_screen_ws = hyprctl_command()
                .args(["monitors", "-j"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| parse_hyprland_active_workspaces(&o.stdout))
                .unwrap_or_default();
            if let Ok(output) = hyprctl_command().args(["clients", "-j"]).output() {
                if output.status.success() {
                    list = parse_hyprland_clients(&output.stdout, &on_screen_ws);
                    if on_screen_ws.is_empty() {
                        // Sem saber os workspaces na tela: só o foco conta (como antes).
                        for r in &mut list {
                            r.visibility = None;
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
            let _ = hyprctl_command()
                .args(["dispatch", "closewindow", &format!("address:{address}")])
                .output();
        }
        Ok(())
    }

    fn close_window_by_pid(&self, pid: u32) -> Result<(), String> {
        if has_hyprland() && pid > 0 && pid != std::process::id() {
            let _ = hyprctl_command()
                .args(["dispatch", "closewindow", &format!("pid:{pid}")])
                .output();
        }
        Ok(())
    }

    fn close_window_by_class_pattern(&self, class_pattern: &str) -> Result<(), String> {
        if has_hyprland()
            && !class_pattern.is_empty()
            && !crate::self_guard::is_chronos_app_target(class_pattern)
        {
            let _ = hyprctl_command()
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
        if title.is_empty()
            || crate::self_guard::is_chronos_app_target(title)
            || crate::self_guard::is_chronos_block_page_title(title)
        {
            return Ok(());
        }
        if has_hyprland() {
            let _ = hyprctl_command()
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
        if let Ok(out) = hyprctl_command().args(["monitors", "-j"]).output() {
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
        has_hyprland() && which("grim")
    }

    fn capture_window_rgb(&self, geometry: WindowGeometry, max_side: f64) -> Result<RgbFrame, String> {
        let scale = (max_side / geometry.w.max(geometry.h) as f64).min(1.0);
        let geom_arg = format!("{},{} {}x{}", geometry.x, geometry.y, geometry.w, geometry.h);
        let mut cmd = Command::new("grim");
        apply_wayland_env(&mut cmd);
        let out = cmd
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

fn parse_proc_stat_entry(pid: u32, stat: &str, exe: String) -> Option<crate::detector::ProcessCandidate> {
    let lparen = stat.find('(')?;
    let rparen = stat.rfind(')')?;
    if rparen <= lparen {
        return None;
    }
    let comm = stat[lparen + 1..rparen].to_string();
    let mut after = stat[rparen + 1..].split_whitespace();
    let state = after.next()?;
    if matches!(state, "Z" | "X") {
        return None;
    }
    let ppid = after.next()?.parse::<u32>().unwrap_or(0);
    Some(crate::detector::ProcessCandidate {
        pid,
        ppid,
        name: comm,
        exe,
    })
}

fn read_linux_proc_candidates() -> Vec<crate::detector::ProcessCandidate> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        if pid <= 1 {
            continue;
        }
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        let exe = std::fs::read_link(format!("/proc/{pid}/exe"))
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        if let Some(cand) = parse_proc_stat_entry(pid, &stat, exe) {
            out.push(cand);
        }
    }
    out
}

pub(crate) fn current_uid() -> u32 {
    unsafe { libc::geteuid() }
}

pub(crate) fn read_linux_process_records_in(
    proc_root: &Path,
    self_pid: u32,
) -> Vec<crate::browser_guard::ProcessRecord> {
    use std::os::unix::fs::MetadataExt;

    let Ok(entries) = std::fs::read_dir(proc_root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        if pid <= 1 || pid == self_pid {
            continue;
        }
        let proc_dir = entry.path();
        let Ok(meta) = std::fs::metadata(&proc_dir) else {
            continue;
        };
        let uid = meta.uid();
        let Ok(stat) = std::fs::read_to_string(proc_dir.join("stat")) else {
            continue;
        };
        let Some(cand) = parse_proc_stat_entry(pid, &stat, String::new()) else {
            continue;
        };
        let comm = std::fs::read_to_string(proc_dir.join("comm"))
            .ok()
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty())
            .unwrap_or(cand.name);
        let exe_path = std::fs::read_link(proc_dir.join("exe"))
            .ok()
            .map(|p| {
                p.to_string_lossy()
                    .trim_end_matches(" (deleted)")
                    .to_string()
            })
            .filter(|s| !s.is_empty());
        out.push(crate::browser_guard::ProcessRecord {
            pid,
            ppid: cand.ppid,
            uid,
            comm,
            exe_path,
        });
    }
    out
}

pub(crate) fn read_linux_process_records() -> Vec<crate::browser_guard::ProcessRecord> {
    read_linux_process_records_in(Path::new("/proc"), std::process::id())
}

pub(crate) fn send_process_signal(
    pid: u32,
    signal: crate::browser_guard::ProcessSignal,
) -> Result<(), String> {
    if pid <= 1 || pid == std::process::id() {
        return Err("refusing to signal protected pid".to_string());
    }
    let sig = match signal {
        crate::browser_guard::ProcessSignal::SigTerm => libc::SIGTERM,
        crate::browser_guard::ProcessSignal::SigKill => libc::SIGKILL,
    };
    let rc = unsafe { libc::kill(pid as libc::pid_t, sig) };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().to_string())
    }
}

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
        let clean = crate::detector::extract_binary_basename(pattern);
        if clean.is_empty() || crate::detector::is_chronos_binary_name(&clean) {
            return Ok(());
        }
        let procs = read_linux_proc_candidates();
        for pid in crate::detector::plan_exact_process_kills(&procs, std::process::id(), pattern) {
            let _ = self.terminate_pid(pid);
        }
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

    fn is_exe_running(&self, exe: &Path) -> bool {
        let canon = std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
        let canon_str = canon.to_string_lossy();
        read_linux_proc_candidates().into_iter().any(|c| {
            !c.exe.is_empty() && c.exe.trim_end_matches(" (deleted)") == canon_str.as_ref()
        })
    }
}

#[cfg(test)]
mod tests {
    // ---- VISIBLE-COUNT (Hyprland) ----
    /// Prova no Hyprland real: `cargo test --lib vc_hypr_live -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn vc_hypr_live() {
        let recs = LinuxActiveWindow.all_windows().unwrap();
        let flags = crate::platform::visible_window_flags(&recs);
        for (r, v) in recs.iter().zip(flags) {
            println!("VC visible={v} ws={:?} class={} title={}", r.visibility.and_then(|x| x.workspace), r.class, r.title);
        }
    }

    fn vc_client(addr: &str, ws: i64, x: i64, w: i64, extra: &str) -> String {
        format!(
            r#"{{"address":"{addr}","mapped":true,"hidden":false,"visible":true,"at":[{x},0],"size":[{w},1080],
            "workspace":{{"id":{ws},"name":"{ws}"}},"floating":false,"class":"{addr}","initialClass":"{addr}",
            "title":"{addr}","pid":1,"pinned":false,"fullscreen":0,"focusHistoryID":0{extra}}}"#
        )
    }

    fn vc_vis(json: &str, ws: &[i64]) -> Vec<(String, bool)> {
        let recs = parse_hyprland_clients(json.as_bytes(), ws);
        let flags = crate::platform::visible_window_flags(&recs);
        recs.into_iter().map(|r| r.address).zip(flags).collect()
    }

    #[test]
    fn vc_hypr_active_workspaces_include_special() {
        let j = r#"[{"name":"eDP-1","activeWorkspace":{"id":1,"name":"1"},"specialWorkspace":{"id":0,"name":""}},
                    {"name":"HDMI-A-1","activeWorkspace":{"id":5,"name":"5"},"specialWorkspace":{"id":-98,"name":"special:magic"}}]"#;
        let mut ws = parse_hyprland_active_workspaces(j.as_bytes());
        ws.sort();
        assert_eq!(ws, vec![-98, 1, 5]);
        assert!(parse_hyprland_active_workspaces(b"garbage").is_empty());
    }

    // Gabarito 1/6/7: lado a lado no ws 1 visíveis; ws 3 (fora da tela) não; ws 5 no 2º monitor sim.
    #[test]
    fn vc_hypr_workspaces_and_monitors() {
        let j = format!(
            "[{},{},{},{}]",
            vc_client("a", 1, 0, 960, ""),
            vc_client("b", 1, 960, 960, r#","focusHistoryID":1"#),
            vc_client("c", 3, 0, 1920, ""),
            vc_client("d", 5, 1920, 1920, "")
        );
        assert_eq!(
            vc_vis(&j, &[1, 5]),
            vec![("a".into(), true), ("b".into(), true), ("c".into(), false), ("d".into(), true)]
        );
    }

    // Gabarito 5: escondida (grupo/scratchpad fechado), não mapeada ou `visible:false` → não conta.
    #[test]
    fn vc_hypr_hidden_unmapped_not_visible() {
        let j = format!(
            "[{},{},{}]",
            vc_client("h", 1, 0, 960, r#","hidden":true"#),
            vc_client("u", 1, 0, 960, r#","mapped":false"#),
            vc_client("v", 1, 960, 960, r#","visible":false"#)
        );
        let r = vc_vis(&j, &[1]);
        assert_eq!(r.len(), 3);
        assert!(r.iter().all(|(_, v)| !v));
    }

    // Gabarito 11: fullscreen (ou maximizada) de outra janela no mesmo ws esconde as outras dele.
    #[test]
    fn vc_hypr_fullscreen_hides_same_workspace() {
        let j = format!(
            "[{},{},{}]",
            vc_client("f", 1, 0, 1920, r#","fullscreen":2"#),
            vc_client("b", 1, 960, 960, r#","focusHistoryID":1"#),
            vc_client("o", 5, 1920, 1920, "")
        );
        assert_eq!(
            vc_vis(&j, &[1, 5]),
            vec![("f".into(), true), ("b".into(), false), ("o".into(), true)]
        );
    }

    // Gabarito 2: flutuante por cima cobrindo 100% de uma lado a lado → a de baixo não conta;
    // a flutuante pequena por cima não esconde a grande.
    #[test]
    fn vc_hypr_floating_above_tiled() {
        let j = format!(
            "[{},{},{}]",
            vc_client("t", 1, 100, 400, r#","focusHistoryID":0"#),
            vc_client("fl", 1, 0, 1920, r#","floating":true,"focusHistoryID":1"#),
            vc_client("small", 2, 100, 100, r#","floating":true"#)
        );
        assert_eq!(
            vc_vis(&j, &[1, 2]),
            vec![("t".into(), false), ("fl".into(), true), ("small".into(), true)]
        );
    }

    // Fixada (pinned) aparece em todo workspace.
    #[test]
    fn vc_hypr_pinned_on_screen() {
        let j = format!("[{}]", vc_client("p", 7, 0, 300, r#","floating":true,"pinned":true"#));
        assert_eq!(vc_vis(&j, &[1]), vec![("p".into(), true)]);
    }

    #[test]
    fn vc_hypr_garbage_is_empty() {
        assert!(parse_hyprland_clients(b"not json", &[1]).is_empty());
    }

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

    struct EnvVarGuard {
        key: &'static str,
        prev: Option<std::ffi::OsString>,
    }

    impl EnvVarGuard {
        fn set(key: &'static str, val: &OsStr) -> Self {
            let prev = std::env::var_os(key);
            std::env::set_var(key, val);
            Self { key, prev }
        }

        fn remove(key: &'static str) -> Self {
            let prev = std::env::var_os(key);
            std::env::remove_var(key);
            Self { key, prev }
        }
    }

    impl Drop for EnvVarGuard {
        fn drop(&mut self) {
            match &self.prev {
                Some(v) => std::env::set_var(self.key, v),
                None => std::env::remove_var(self.key),
            }
        }
    }

    #[test]
    fn resolves_wayland_socket_and_hyprland_wl_socket_without_env_vars() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let json = br#"[
            {"instance":"old_100","time":100,"pid":10,"wl_socket":"wayland-0"},
            {"instance":"new_200","time":200,"pid":20,"wl_socket":"wayland-2"}
        ]"#;
        assert_eq!(parse_hyprland_wl_socket_from_json(json).as_deref(), Some("wayland-2"));

        let tmp = std::env::temp_dir().join(format!(
            "chronos_wayland_disc_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();

        // Stale non-socket file and .lock file must be skipped; live socket is discovered.
        std::fs::write(tmp.join("wayland-0"), b"").unwrap();
        std::fs::write(tmp.join("wayland-1.lock"), b"").unwrap();

        let _g_rt = EnvVarGuard::set("XDG_RUNTIME_DIR", tmp.as_os_str());
        let _g_wd = EnvVarGuard::remove("WAYLAND_DISPLAY");
        let _g_hs = EnvVarGuard::remove("HYPRLAND_INSTANCE_SIGNATURE");

        assert!(!wayland_available(), "no live wayland socket yet");
        assert!(!pill::LINUX_PILL_HOST.is_supported());

        let _listener_1 = std::os::unix::net::UnixListener::bind(tmp.join("wayland-1")).unwrap();
        assert_eq!(resolve_wayland_socket_path().as_deref(), Some(tmp.join("wayland-1").as_path()));
        assert!(wayland_available());
        assert!(
            pill::LINUX_PILL_HOST.is_supported(),
            "pill host must detect live Wayland socket even when WAYLAND_DISPLAY is absent"
        );

        let _listener_2 = std::os::unix::net::UnixListener::bind(tmp.join("wayland-2")).unwrap();
        assert_eq!(
            resolve_wayland_socket_in(&tmp, None, Some("wayland-2")).as_deref(),
            Some(tmp.join("wayland-2").as_path())
        );
        assert_eq!(
            resolve_wayland_socket_in(&tmp, Some(OsStr::new("wayland-custom")), None).as_deref(),
            Some(tmp.join("wayland-custom").as_path())
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn terminate_by_pattern_1_real_processes_exact_only() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("chronos_linux_pk_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let suffix = ((nanos as u64) ^ ((std::process::id() as u64) << 16)) & 0xffff_ffff;
        let target_name = format!("qa-pk-{suffix:08x}");
        let target_bin = dir.join(&target_name);
        std::fs::copy("/usr/bin/sleep", &target_bin).unwrap();
        let target_path = target_bin.to_string_lossy().to_string();

        let mut target_proc = Command::new(&target_bin).arg("30").spawn().unwrap();
        let mut bash_proc = Command::new("/usr/bin/bash")
            .args(["-c", &format!("echo {target_name} {target_path}; read")])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();

        std::thread::sleep(std::time::Duration::from_millis(120));

        let _ = LINUX_PROCESS_INFO.terminate_by_pattern("");
        let _ = LINUX_PROCESS_INFO.terminate_by_pattern(&target_name);
        std::thread::sleep(std::time::Duration::from_millis(150));

        let target_dead = target_proc.try_wait().unwrap().is_some();
        let bash_alive = bash_proc.try_wait().unwrap().is_none();

        let _ = target_proc.kill();
        let _ = target_proc.wait();
        let _ = bash_proc.kill();
        let _ = bash_proc.wait();
        let _ = std::fs::remove_dir_all(&dir);

        assert!(target_dead, "terminate_by_pattern('<alvo unico>') deve matar o executavel");
        assert!(
            bash_alive,
            "terminate_by_pattern('<alvo unico>') nao pode matar bash com alvo nos args"
        );
    }

    #[test]
    fn parse_proc_stat_handles_spaces_and_parens_and_skips_zombies() {
        let ok = parse_proc_stat_entry(
            555,
            "555 (Web Content (1)) S 444 555 555 0 -1 4194304",
            "/usr/lib/firefox/firefox".into(),
        )
        .unwrap();
        assert_eq!(ok.pid, 555);
        assert_eq!(ok.ppid, 444);
        assert_eq!(ok.name, "Web Content (1)");

        assert!(parse_proc_stat_entry(556, "556 (sleep) Z 444 556", String::new()).is_none());
    }

    #[test]
    fn reads_linux_process_records_from_proc_layout() {
        let tmp = std::env::temp_dir().join(format!("chronos_proc_read_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let p200 = tmp.join("200");
        let p201 = tmp.join("201");
        std::fs::create_dir_all(&p200).unwrap();
        std::fs::create_dir_all(&p201).unwrap();
        std::fs::create_dir_all(tmp.join("self")).unwrap();

        std::fs::write(p200.join("stat"), "200 (firefox) S 1 200 200 0 -1 4194304").unwrap();
        std::fs::write(p200.join("comm"), "firefox-bin\n").unwrap();
        std::os::unix::fs::symlink("/snap/firefox/4848/usr/lib/firefox/firefox", p200.join("exe"))
            .unwrap();

        std::fs::write(p201.join("stat"), "201 (zombie) Z 200 201 201 0 -1 4194304").unwrap();

        let recs = read_linux_process_records_in(&tmp, 999999);
        let _ = std::fs::remove_dir_all(&tmp);

        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].pid, 200);
        assert_eq!(recs[0].ppid, 1);
        assert_eq!(recs[0].uid, current_uid());
        assert_eq!(recs[0].comm, "firefox-bin");
        assert_eq!(
            recs[0].exe_path.as_deref(),
            Some("/snap/firefox/4848/usr/lib/firefox/firefox")
        );
    }
}
