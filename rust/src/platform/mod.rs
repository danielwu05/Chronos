//! Platform abstraction layer isolating OS-specific desktop, capture, notification,
//! and process-inspection primitives behind traits.

use std::collections::HashMap;
use std::path::PathBuf;

#[cfg(target_os = "linux")]
#[path = "linux/mod.rs"]
pub mod linux;
#[cfg(any(target_os = "windows", test))]
pub mod windows;
#[cfg(any(target_os = "windows", test))]
pub mod windows_sync;
#[cfg(any(target_os = "android", test))]
pub mod android;

#[cfg(target_os = "android")]
pub(crate) fn android_log_tz(msg: &str) {
    android::log_tz(msg);
}

#[cfg(not(target_os = "android"))]
pub(crate) fn android_log_tz(_msg: &str) {}

pub mod visibility;
pub use visibility::{visible_window_flags, WindowVisibility};

pub const UNSUPPORTED_MSG: &str = "não suportado";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WindowGeometry {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WindowRecord {
    pub address: String,
    pub class: String,
    pub initial_class: String,
    pub title: String,
    pub pid: u32,
    pub geometry: Option<WindowGeometry>,
    pub fullscreen: bool,
    /// VISIBLE-COUNT: `None` = o backend não sabe se a janela está na tela (só o foco conta).
    pub visibility: Option<WindowVisibility>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbFrame {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
    /// `true` when captured directly from the window's surface buffer (without composited
    /// overlays, e.g. `hyprland-toplevel-export-v1`); `false` when captured via composited
    /// screen fallback (e.g. `grim`).
    pub from_window_buffer: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifyUrgency {
    Low,
    Normal,
    Critical,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationRequest<'a> {
    pub app_name: &'a str,
    pub summary: &'a str,
    pub body: &'a str,
    pub urgency: NotifyUrgency,
}

pub trait ActiveWindow: Send + Sync {
    fn is_supported(&self) -> bool;
    fn focused_window(&self) -> Result<Option<WindowRecord>, String>;
    fn all_windows(&self) -> Result<Vec<WindowRecord>, String>;
    fn close_window_by_address(&self, address: &str) -> Result<(), String>;
    fn close_active_tab_by_address(&self, _address: &str) -> Result<bool, String> {
        Ok(false)
    }
    /// BLOCK-PAGE: leva a aba ativa do navegador da janela `address` para `url` (barra de
    /// endereços). `Ok(false)` = não suportado / barra não encontrada.
    fn navigate_active_tab_by_address(&self, _address: &str, _url: &str) -> Result<bool, String> {
        Ok(false)
    }
    fn minimize_window_by_address(&self, _address: &str) -> Result<(), String> {
        Ok(())
    }
    fn close_window_by_pid(&self, pid: u32) -> Result<(), String>;
    fn close_window_by_class_pattern(&self, class_pattern: &str) -> Result<(), String>;
    fn close_window_by_title(&self, title: &str) -> Result<(), String>;
    fn is_screen_locked(&self) -> Result<bool, String>;
    /// Returns the usable monitor workarea (excluding panels/taskbars/docks) containing
    /// `geometry`, if known by the compositor.
    fn workarea_for_window(&self, _geometry: WindowGeometry) -> Option<ScreenRect> {
        None
    }
}

pub trait ScreenCapture: Send + Sync {
    fn is_supported(&self) -> bool;
    fn capture_window_rgb(&self, geometry: WindowGeometry, max_side: f64) -> Result<RgbFrame, String>;
    /// Captures a window's surface buffer directly by its platform address/handle without
    /// composited screen overlays (e.g. `hyprland-toplevel-export-v1`).
    /// Falls back to [`Self::capture_window_rgb`] if direct window capture is unavailable.
    fn capture_window_by_address_rgb(
        &self,
        window_address: &str,
        geometry: WindowGeometry,
        max_side: f64,
    ) -> Result<RgbFrame, String> {
        let _ = window_address;
        self.capture_window_rgb(geometry, max_side)
    }
    fn is_screen_sharing(&self) -> Result<bool, String>;
}

pub trait Notifier: Send + Sync {
    fn notify(&self, req: NotificationRequest<'_>) -> Result<(), String>;
}

pub trait ProcessInfo: Send + Sync {
    fn exe_path(&self, pid: u32) -> Result<Option<PathBuf>, String>;
    fn cmdline(&self, pid: u32) -> Result<Vec<String>, String>;
    fn environ(&self, pid: u32) -> Result<HashMap<String, String>, String>;
    fn scope(&self, pid: u32) -> Result<Option<String>, String>;
    fn is_sandboxed(&self, pid: u32) -> Result<bool, String>;
    fn terminate_pid(&self, pid: u32) -> Result<(), String>;
    fn terminate_by_pattern(&self, pattern: &str) -> Result<(), String>;
    fn lower_current_thread_priority(&self) -> Result<(), String>;
    fn is_exe_running(&self, _exe: &std::path::Path) -> bool {
        false
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PillKey {
    BackSpace,
    Enter,
    Escape,
    Up,
    Down,
    Text(String),
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PillSurfacePlan {
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
    pub wants_keyboard: bool,
}

pub trait PillFrontend {
    fn on_configure(&mut self);
    fn on_closed(&mut self);
    fn on_scale_changed(&mut self, scale: u32);
    fn on_output_updated(&mut self);
    fn on_pointer_press(&mut self, x: f64, y: f64);
    /// Returns `Some((x, y))` if the surface moved while dragging.
    fn on_pointer_motion(&mut self, x: f64, y: f64, output_size: (i32, i32)) -> Option<(i32, i32)>;
    fn on_pointer_release(&mut self);
    fn on_pointer_scroll(&mut self, discrete: i32, absolute: f64);
    fn on_pointer_leave(&mut self);
    fn on_keyboard_leave(&mut self);
    fn on_key_press(
        &mut self,
        key: PillKey,
        raw_code: u32,
        repeat_enabled: bool,
        repeat_delay: std::time::Duration,
        repeat_interval: std::time::Duration,
    );
    fn on_key_release(&mut self, raw_code: u32);
    fn tick(&mut self, now: std::time::Instant);
    fn poll_timeout_ms(&self, now: std::time::Instant) -> i32;
    fn take_pending_redraw(&mut self, frame_pending: Option<std::time::Instant>, now: std::time::Instant) -> bool;
    /// Part of the screen not taken by the taskbar, relative to the screen. Only the default corner respects it.
    fn set_usable_area(&mut self, _area: ScreenRect) {}
    fn plan_surface(&mut self, output_size: (i32, i32)) -> Option<PillSurfacePlan>;
    fn needs_redraw_pixels(&self, scale: u32) -> bool;
    fn draw(&mut self, buf: &mut [u8], width: u32, height: u32, scale: u32);
    fn take_open_app_request(&mut self) -> bool;
}

pub trait Overlay: Send + Sync {
    fn is_supported(&self) -> bool;
    fn spawn(&self) -> Result<(), String>;
    fn show_boxes(&self, rects: &[ScreenRect], window_address: &str, show_hint: bool) -> Result<(), String>;
    fn clear(&self) -> Result<(), String>;
}

pub trait TrayIcon: Send + Sync {
    fn is_supported(&self) -> bool;
    fn render_icon_png(&self, label: &str, urgency: u8) -> Result<Vec<u8>, String>;
}

pub trait PillHost: Send + Sync {
    fn is_supported(&self) -> bool;
    fn spawn(&self, make_frontend: fn() -> Result<Box<dyn PillFrontend>, String>) -> Result<(), String>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContractMode {
    SelfControl,
    Parental,
}

impl ContractMode {
    pub fn as_str(self) -> &'static str {
        match self {
            ContractMode::SelfControl => "SELF_CONTROL",
            ContractMode::Parental => "PARENTAL",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContractAuthorization {
    None,
    AntiCheatDisabled,
    Expired,
    Guardian(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardCommand {
    pub program: String,
    pub args: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractArtifacts {
    pub user: String,
    pub mode: ContractMode,
    pub until_utc: Option<i64>,
    pub sudoers_path: PathBuf,
    pub sudoers_content: String,
    pub polkit_rules_path: PathBuf,
    pub polkit_rules_content: String,
    pub saved_state_path: PathBuf,
    pub saved_state_content: String,
    pub original_groups: Vec<String>,
    /// SELF_CONTROL only: other human accounts and the admin groups they lose (system-wide contract).
    pub system_groups: Vec<(String, Vec<String>)>,
    /// SELF_CONTROL only: root's password login is locked during the contract.
    pub lock_root: bool,
    pub guard_commands: Vec<GuardCommand>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ContractStatus {
    pub active: bool,
    pub expired: bool,
    pub mode: Option<ContractMode>,
    pub user: String,
    pub until_utc: Option<i64>,
    pub remaining_seconds: i64,
    pub original_groups: Vec<String>,
    pub sudoers_present: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractReleasePlan {
    pub user: String,
    pub mode: ContractMode,
    pub restore_groups: Vec<String>,
    /// Other accounts restored when the last SELF_CONTROL contract ends.
    pub restore_system_groups: Vec<(String, Vec<String>)>,
    /// Root's saved shadow field is restored when the last SELF_CONTROL contract ends.
    pub unlock_root: bool,
    pub files_to_remove: Vec<PathBuf>,
    pub guard_commands: Vec<GuardCommand>,
}

pub trait AdminContract: Send + Sync {
    fn is_supported(&self) -> bool;
    fn apply(&self, until: Option<i64>, mode: ContractMode) -> Result<ContractArtifacts, String>;
    fn status(&self) -> Result<ContractStatus, String>;
    fn release(&self, authorization: &ContractAuthorization) -> Result<ContractReleasePlan, String>;
}

pub trait ScreenShader: Send + Sync {
    fn is_supported(&self) -> bool;
    fn set_grayscale(&self, intensity: f64) -> Result<(), String>;
    fn clear(&self) -> Result<(), String>;
    fn last_support_error(&self) -> Option<String> {
        None
    }
    fn last_worker_diagnostic(&self) -> Option<String> {
        None
    }
}

pub trait Platform: Send + Sync {
    fn name(&self) -> &'static str;
    fn active_window(&self) -> &dyn ActiveWindow;
    fn screen_capture(&self) -> &dyn ScreenCapture;
    fn notifier(&self) -> &dyn Notifier;
    fn process_info(&self) -> &dyn ProcessInfo;
    fn overlay(&self) -> &dyn Overlay;
    fn tray_icon(&self) -> &dyn TrayIcon;
    fn pill_host(&self) -> &dyn PillHost;
    fn admin_contract(&self) -> &dyn AdminContract;
    fn screen_shader(&self) -> &dyn ScreenShader;
}

#[allow(dead_code)]
#[flutter_rust_bridge::frb(opaque)]
pub(crate) struct UnsupportedBackend;

impl ActiveWindow for UnsupportedBackend {
    fn is_supported(&self) -> bool {
        false
    }
    fn focused_window(&self) -> Result<Option<WindowRecord>, String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
    fn all_windows(&self) -> Result<Vec<WindowRecord>, String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
    fn close_window_by_address(&self, _address: &str) -> Result<(), String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
    fn close_window_by_pid(&self, _pid: u32) -> Result<(), String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
    fn close_window_by_class_pattern(&self, _class_pattern: &str) -> Result<(), String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
    fn close_window_by_title(&self, _title: &str) -> Result<(), String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
    fn is_screen_locked(&self) -> Result<bool, String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
}

impl ScreenCapture for UnsupportedBackend {
    fn is_supported(&self) -> bool {
        false
    }
    fn capture_window_rgb(&self, _geometry: WindowGeometry, _max_side: f64) -> Result<RgbFrame, String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
    fn is_screen_sharing(&self) -> Result<bool, String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
}

impl Notifier for UnsupportedBackend {
    fn notify(&self, _req: NotificationRequest<'_>) -> Result<(), String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
}

impl ProcessInfo for UnsupportedBackend {
    fn exe_path(&self, _pid: u32) -> Result<Option<PathBuf>, String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
    fn cmdline(&self, _pid: u32) -> Result<Vec<String>, String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
    fn environ(&self, _pid: u32) -> Result<HashMap<String, String>, String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
    fn scope(&self, _pid: u32) -> Result<Option<String>, String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
    fn is_sandboxed(&self, _pid: u32) -> Result<bool, String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
    fn terminate_pid(&self, _pid: u32) -> Result<(), String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
    fn terminate_by_pattern(&self, _pattern: &str) -> Result<(), String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
    fn lower_current_thread_priority(&self) -> Result<(), String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
}

impl Overlay for UnsupportedBackend {
    fn is_supported(&self) -> bool {
        false
    }
    fn spawn(&self) -> Result<(), String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
    fn show_boxes(&self, _rects: &[ScreenRect], _window_address: &str, _show_hint: bool) -> Result<(), String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
    fn clear(&self) -> Result<(), String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
}

impl TrayIcon for UnsupportedBackend {
    fn is_supported(&self) -> bool {
        false
    }
    fn render_icon_png(&self, _label: &str, _urgency: u8) -> Result<Vec<u8>, String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
}

impl PillHost for UnsupportedBackend {
    fn is_supported(&self) -> bool {
        false
    }
    fn spawn(&self, _make_frontend: fn() -> Result<Box<dyn PillFrontend>, String>) -> Result<(), String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
}

impl AdminContract for UnsupportedBackend {
    fn is_supported(&self) -> bool {
        false
    }
    fn apply(&self, _until: Option<i64>, _mode: ContractMode) -> Result<ContractArtifacts, String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
    fn status(&self) -> Result<ContractStatus, String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
    fn release(&self, _authorization: &ContractAuthorization) -> Result<ContractReleasePlan, String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
}

impl ScreenShader for UnsupportedBackend {
    fn is_supported(&self) -> bool {
        false
    }
    fn set_grayscale(&self, _intensity: f64) -> Result<(), String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
    fn clear(&self) -> Result<(), String> {
        Err(UNSUPPORTED_MSG.to_string())
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "android")))]
struct UnsupportedPlatform;

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "android")))]
impl Platform for UnsupportedPlatform {
    fn name(&self) -> &'static str {
        std::env::consts::OS
    }
    fn active_window(&self) -> &dyn ActiveWindow {
        &UnsupportedBackend
    }
    fn screen_capture(&self) -> &dyn ScreenCapture {
        &UnsupportedBackend
    }
    fn notifier(&self) -> &dyn Notifier {
        &UnsupportedBackend
    }
    fn process_info(&self) -> &dyn ProcessInfo {
        &UnsupportedBackend
    }
    fn overlay(&self) -> &dyn Overlay {
        &UnsupportedBackend
    }
    fn tray_icon(&self) -> &dyn TrayIcon {
        &UnsupportedBackend
    }
    fn pill_host(&self) -> &dyn PillHost {
        &UnsupportedBackend
    }
    fn admin_contract(&self) -> &dyn AdminContract {
        &UnsupportedBackend
    }
    fn screen_shader(&self) -> &dyn ScreenShader {
        &UnsupportedBackend
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "android")))]
static UNSUPPORTED_PLATFORM: UnsupportedPlatform = UnsupportedPlatform;

pub fn current() -> &'static dyn Platform {
    #[cfg(target_os = "linux")]
    {
        &linux::LINUX_PLATFORM
    }
    #[cfg(target_os = "windows")]
    {
        &windows::WINDOWS_PLATFORM
    }
    #[cfg(target_os = "android")]
    {
        &android::ANDROID_PLATFORM
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "android")))]
    {
        &UNSUPPORTED_PLATFORM
    }
}

fn query_dir_for_path(path: &std::path::Path) -> &std::path::Path {
    if path.is_dir() {
        path
    } else {
        match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => std::path::Path::new("."),
        }
    }
}

#[cfg(unix)]
pub(crate) fn statvfs_free_bytes(path: &std::path::Path) -> Result<u64, String> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let dir = query_dir_for_path(path);
    let c_path = CString::new(dir.as_os_str().as_bytes())
        .map_err(|_| "caminho inválido para statvfs".to_string())?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) };
    if rc != 0 {
        return Err(format!(
            "statvfs({:?}): {}",
            dir,
            std::io::Error::last_os_error()
        ));
    }
    let block_size = if stat.f_frsize > 0 {
        stat.f_frsize as u64
    } else {
        stat.f_bsize as u64
    };
    Ok((stat.f_bavail as u64).saturating_mul(block_size))
}

pub(crate) fn volume_free_bytes(path: &std::path::Path) -> Result<u64, String> {
    #[cfg(target_os = "windows")]
    {
        windows::volume_free_bytes(path)
    }
    #[cfg(target_os = "linux")]
    {
        linux::volume_free_bytes(path)
    }
    #[cfg(target_os = "android")]
    {
        android::volume_free_bytes(path)
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "android")))]
    {
        let _ = path;
        Err(UNSUPPORTED_MSG.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use parking_lot::Mutex;

    struct FakePlatform {
        win: FakeActiveWindow,
        cap: FakeScreenCapture,
        notif: FakeNotifier,
        proc_info: FakeProcessInfo,
    }

    struct FakeActiveWindow {
        focused: Option<WindowRecord>,
        closed_addresses: Mutex<Vec<String>>,
    }

    struct FakeScreenCapture {
        supported: bool,
    }

    struct FakeNotifier {
        sent: Mutex<Vec<(String, String, String)>>,
    }

    struct FakeProcessInfo;

    impl ActiveWindow for FakeActiveWindow {
        fn is_supported(&self) -> bool {
            true
        }
        fn focused_window(&self) -> Result<Option<WindowRecord>, String> {
            Ok(self.focused.clone())
        }
        fn all_windows(&self) -> Result<Vec<WindowRecord>, String> {
            Ok(self.focused.clone().into_iter().collect())
        }
        fn close_window_by_address(&self, address: &str) -> Result<(), String> {
            self.closed_addresses.lock().push(address.to_string());
            Ok(())
        }
        fn close_window_by_pid(&self, _pid: u32) -> Result<(), String> {
            Ok(())
        }
        fn close_window_by_class_pattern(&self, _class_pattern: &str) -> Result<(), String> {
            Ok(())
        }
        fn close_window_by_title(&self, _title: &str) -> Result<(), String> {
            Ok(())
        }
        fn is_screen_locked(&self) -> Result<bool, String> {
            Ok(false)
        }
    }

    impl ScreenCapture for FakeScreenCapture {
        fn is_supported(&self) -> bool {
            self.supported
        }
        fn capture_window_rgb(&self, geometry: WindowGeometry, max_side: f64) -> Result<RgbFrame, String> {
            let scale = (max_side / geometry.w.max(geometry.h) as f64).min(1.0);
            let width = ((geometry.w as f64) * scale).round().max(1.0) as usize;
            let height = ((geometry.h as f64) * scale).round().max(1.0) as usize;
            Ok(RgbFrame {
                width,
                height,
                pixels: vec![128u8; width * height * 3],
                from_window_buffer: false,
            })
        }
        fn is_screen_sharing(&self) -> Result<bool, String> {
            Ok(false)
        }
    }

    impl Notifier for FakeNotifier {
        fn notify(&self, req: NotificationRequest<'_>) -> Result<(), String> {
            self.sent.lock().push((
                req.app_name.to_string(),
                req.summary.to_string(),
                req.body.to_string(),
            ));
            Ok(())
        }
    }

    impl ProcessInfo for FakeProcessInfo {
        fn exe_path(&self, pid: u32) -> Result<Option<PathBuf>, String> {
            Ok((pid == 42).then(|| PathBuf::from("/usr/bin/fake-app")))
        }
        fn cmdline(&self, pid: u32) -> Result<Vec<String>, String> {
            Ok(if pid == 42 {
                vec!["fake-app".into(), "--flag".into()]
            } else {
                Vec::new()
            })
        }
        fn environ(&self, pid: u32) -> Result<HashMap<String, String>, String> {
            let mut m = HashMap::new();
            if pid == 42 {
                m.insert("APPIMAGE".into(), "/home/u/Fake.AppImage".into());
            }
            Ok(m)
        }
        fn scope(&self, pid: u32) -> Result<Option<String>, String> {
            Ok((pid == 42).then(|| "app-Hyprland-fake-1234.scope".into()))
        }
        fn is_sandboxed(&self, _pid: u32) -> Result<bool, String> {
            Ok(false)
        }
        fn terminate_pid(&self, _pid: u32) -> Result<(), String> {
            Ok(())
        }
        fn terminate_by_pattern(&self, _pattern: &str) -> Result<(), String> {
            Ok(())
        }
        fn lower_current_thread_priority(&self) -> Result<(), String> {
            Ok(())
        }
    }

    struct FakeOverlay;
    struct FakeTrayIcon;
    struct FakePillHost;
    struct FakeAdminContract;
    struct FakeScreenShader;

    impl Overlay for FakeOverlay {
        fn is_supported(&self) -> bool {
            true
        }
        fn spawn(&self) -> Result<(), String> {
            Ok(())
        }
        fn show_boxes(&self, _rects: &[ScreenRect], _window_address: &str, _show_hint: bool) -> Result<(), String> {
            Ok(())
        }
        fn clear(&self) -> Result<(), String> {
            Ok(())
        }
    }

    impl TrayIcon for FakeTrayIcon {
        fn is_supported(&self) -> bool {
            true
        }
        fn render_icon_png(&self, _label: &str, _urgency: u8) -> Result<Vec<u8>, String> {
            Ok(b"\x89PNG\r\n\x1a\n".to_vec())
        }
    }

    impl PillHost for FakePillHost {
        fn is_supported(&self) -> bool {
            true
        }
        fn spawn(&self, _make_frontend: fn() -> Result<Box<dyn PillFrontend>, String>) -> Result<(), String> {
            Ok(())
        }
    }

    impl AdminContract for FakeAdminContract {
        fn is_supported(&self) -> bool {
            true
        }
        fn apply(&self, until: Option<i64>, mode: ContractMode) -> Result<ContractArtifacts, String> {
            Ok(ContractArtifacts {
                user: "alice".into(),
                mode,
                until_utc: until,
                sudoers_path: PathBuf::from("/etc/sudoers.d/zz-chronos-contract"),
                sudoers_content: "Defaults:alice !setenv, env_reset\n".into(),
                polkit_rules_path: PathBuf::from("/etc/polkit-1/rules.d/47-chronos-contract.rules"),
                polkit_rules_content: String::new(),
                saved_state_path: PathBuf::from("/var/lib/chronos/contract/alice.state"),
                saved_state_content: "USER=alice\n".into(),
                original_groups: vec!["wheel".into()],
                system_groups: vec![],
                lock_root: mode == ContractMode::SelfControl,
                guard_commands: vec![],
            })
        }
        fn status(&self) -> Result<ContractStatus, String> {
            Ok(ContractStatus {
                active: true,
                expired: false,
                mode: Some(ContractMode::SelfControl),
                user: "alice".into(),
                until_utc: None,
                remaining_seconds: 0,
                original_groups: vec!["wheel".into()],
                sudoers_present: true,
            })
        }
        fn release(&self, authorization: &ContractAuthorization) -> Result<ContractReleasePlan, String> {
            if matches!(authorization, ContractAuthorization::None) {
                return Err("autorização ausente".into());
            }
            Ok(ContractReleasePlan {
                user: "alice".into(),
                mode: ContractMode::SelfControl,
                restore_groups: vec!["wheel".into()],
                restore_system_groups: vec![],
                unlock_root: false,
                files_to_remove: vec![PathBuf::from("/etc/sudoers.d/zz-chronos-contract")],
                guard_commands: vec![],
            })
        }
    }

    impl ScreenShader for FakeScreenShader {
        fn is_supported(&self) -> bool {
            true
        }
        fn set_grayscale(&self, _intensity: f64) -> Result<(), String> {
            Ok(())
        }
        fn clear(&self) -> Result<(), String> {
            Ok(())
        }
    }

    impl Platform for FakePlatform {
        fn name(&self) -> &'static str {
            "fake"
        }
        fn active_window(&self) -> &dyn ActiveWindow {
            &self.win
        }
        fn screen_capture(&self) -> &dyn ScreenCapture {
            &self.cap
        }
        fn notifier(&self) -> &dyn Notifier {
            &self.notif
        }
        fn process_info(&self) -> &dyn ProcessInfo {
            &self.proc_info
        }
        fn overlay(&self) -> &dyn Overlay {
            &FakeOverlay
        }
        fn tray_icon(&self) -> &dyn TrayIcon {
            &FakeTrayIcon
        }
        fn pill_host(&self) -> &dyn PillHost {
            &FakePillHost
        }
        fn admin_contract(&self) -> &dyn AdminContract {
            &FakeAdminContract
        }
        fn screen_shader(&self) -> &dyn ScreenShader {
            &FakeScreenShader
        }
    }

    #[test]
    fn traits_work_with_fake_platform() {
        let fake = FakePlatform {
            win: FakeActiveWindow {
                focused: Some(WindowRecord {
                    address: "0x123".into(),
                    class: "firefox".into(),
                    initial_class: "firefox".into(),
                    title: "Docs".into(),
                    pid: 42,
                    geometry: Some(WindowGeometry { x: 10, y: 20, w: 1600, h: 900 }),
                    fullscreen: false,
                    visibility: None,
                }),
                closed_addresses: Mutex::new(Vec::new()),
            },
            cap: FakeScreenCapture { supported: true },
            notif: FakeNotifier { sent: Mutex::new(Vec::new()) },
            proc_info: FakeProcessInfo,
        };
        let p: &dyn Platform = &fake;

        let win = p.active_window().focused_window().unwrap().unwrap();
        assert_eq!(win.class, "firefox");
        assert_eq!(win.pid, 42);
        let geom = win.geometry.unwrap();
        assert!(p.screen_capture().is_supported());
        let frame = p.screen_capture().capture_window_rgb(geom, 896.0).unwrap();
        assert_eq!(frame.width, 896);
        assert_eq!(frame.height, 504);
        assert_eq!(frame.pixels.len(), 896 * 504 * 3);
        let frame_by_addr = p
            .screen_capture()
            .capture_window_by_address_rgb(&win.address, geom, 896.0)
            .unwrap();
        assert_eq!(frame_by_addr, frame);

        p.active_window().close_window_by_address(&win.address).unwrap();
        assert_eq!(*fake.win.closed_addresses.lock(), vec!["0x123".to_string()]);

        p.notifier()
            .notify(NotificationRequest {
                app_name: "Chronos",
                summary: "Aviso",
                body: "Corpo",
                urgency: NotifyUrgency::Normal,
            })
            .unwrap();
        assert_eq!(fake.notif.sent.lock().len(), 1);

        assert_eq!(
            p.process_info().exe_path(42).unwrap(),
            Some(PathBuf::from("/usr/bin/fake-app"))
        );
        assert_eq!(p.process_info().cmdline(42).unwrap(), vec!["fake-app", "--flag"]);
        assert_eq!(
            p.process_info().environ(42).unwrap().get("APPIMAGE").map(String::as_str),
            Some("/home/u/Fake.AppImage")
        );
        assert_eq!(
            p.process_info().scope(42).unwrap().as_deref(),
            Some("app-Hyprland-fake-1234.scope")
        );
        assert!(!p.process_info().is_sandboxed(42).unwrap());

        assert!(p.admin_contract().is_supported());
        let artifacts = p
            .admin_contract()
            .apply(Some(2000), ContractMode::SelfControl)
            .unwrap();
        assert_eq!(artifacts.original_groups, vec!["wheel"]);
        assert!(p.admin_contract().status().unwrap().active);
        assert!(p
            .admin_contract()
            .release(&ContractAuthorization::None)
            .is_err());
        assert_eq!(
            p.admin_contract()
                .release(&ContractAuthorization::AntiCheatDisabled)
                .unwrap()
                .restore_groups,
            vec!["wheel"]
        );
    }

    #[test]
    fn windows_and_android_stubs_return_unsupported() {
        let mut platforms: Vec<&dyn Platform> = vec![&android::ANDROID_PLATFORM];
        #[cfg(not(target_os = "windows"))]
        platforms.push(&windows::WINDOWS_PLATFORM);

        for p in platforms {
            assert!(!p.active_window().is_supported());
            assert_eq!(p.active_window().focused_window().unwrap_err(), UNSUPPORTED_MSG);
            assert_eq!(p.active_window().all_windows().unwrap_err(), UNSUPPORTED_MSG);
            assert_eq!(p.active_window().close_window_by_address("0x1").unwrap_err(), UNSUPPORTED_MSG);
            assert_eq!(p.active_window().is_screen_locked().unwrap_err(), UNSUPPORTED_MSG);

            assert!(!p.screen_capture().is_supported());
            assert_eq!(
                p.screen_capture()
                    .capture_window_rgb(WindowGeometry { x: 0, y: 0, w: 100, h: 100 }, 448.0)
                    .unwrap_err(),
                UNSUPPORTED_MSG
            );
            assert_eq!(
                p.screen_capture()
                    .capture_window_by_address_rgb(
                        "0x1",
                        WindowGeometry { x: 0, y: 0, w: 100, h: 100 },
                        448.0,
                    )
                    .unwrap_err(),
                UNSUPPORTED_MSG
            );
            assert_eq!(p.screen_capture().is_screen_sharing().unwrap_err(), UNSUPPORTED_MSG);

            assert_eq!(
                p.notifier()
                    .notify(NotificationRequest {
                        app_name: "Chronos",
                        summary: "S",
                        body: "B",
                        urgency: NotifyUrgency::Low,
                    })
                    .unwrap_err(),
                UNSUPPORTED_MSG
            );

            assert_eq!(p.process_info().exe_path(1).unwrap_err(), UNSUPPORTED_MSG);
            assert_eq!(p.process_info().cmdline(1).unwrap_err(), UNSUPPORTED_MSG);
            assert_eq!(p.process_info().environ(1).unwrap_err(), UNSUPPORTED_MSG);
            assert_eq!(p.process_info().scope(1).unwrap_err(), UNSUPPORTED_MSG);
            assert_eq!(p.process_info().is_sandboxed(1).unwrap_err(), UNSUPPORTED_MSG);
            assert_eq!(p.process_info().terminate_pid(1).unwrap_err(), UNSUPPORTED_MSG);
            assert_eq!(p.process_info().terminate_by_pattern("x").unwrap_err(), UNSUPPORTED_MSG);
            assert_eq!(p.process_info().lower_current_thread_priority().unwrap_err(), UNSUPPORTED_MSG);

            assert!(!p.overlay().is_supported());
            assert_eq!(p.overlay().spawn().unwrap_err(), UNSUPPORTED_MSG);
            assert_eq!(
                p.overlay()
                    .show_boxes(&[ScreenRect { x: 0, y: 0, w: 10, h: 10 }], "0x1", false)
                    .unwrap_err(),
                UNSUPPORTED_MSG
            );
            assert_eq!(p.overlay().clear().unwrap_err(), UNSUPPORTED_MSG);

            assert!(!p.tray_icon().is_supported());
            assert_eq!(p.tray_icon().render_icon_png("10", 0).unwrap_err(), UNSUPPORTED_MSG);

            assert!(!p.pill_host().is_supported());
            fn noop_frontend() -> Result<Box<dyn PillFrontend>, String> {
                Err("unused".into())
            }
            assert_eq!(p.pill_host().spawn(noop_frontend).unwrap_err(), UNSUPPORTED_MSG);

            assert!(!p.admin_contract().is_supported());
            assert_eq!(
                p.admin_contract().apply(None, ContractMode::SelfControl).unwrap_err(),
                UNSUPPORTED_MSG
            );
            assert_eq!(p.admin_contract().status().unwrap_err(), UNSUPPORTED_MSG);
            assert_eq!(
                p.admin_contract().release(&ContractAuthorization::AntiCheatDisabled).unwrap_err(),
                UNSUPPORTED_MSG
            );

            assert!(!p.screen_shader().is_supported());
            assert_eq!(p.screen_shader().set_grayscale(0.5).unwrap_err(), UNSUPPORTED_MSG);
            assert_eq!(p.screen_shader().clear().unwrap_err(), UNSUPPORTED_MSG);
        }

        #[cfg(target_os = "windows")]
        {
            let p: &dyn Platform = &windows::WINDOWS_PLATFORM;
            assert!(p.active_window().is_supported());
            assert!(p.tray_icon().is_supported());
            assert!(p.tray_icon().render_icon_png("10", 0).unwrap().starts_with(b"\x89PNG\r\n\x1a\n"));
            assert!(!p.screen_capture().is_supported());
            assert!(p.overlay().is_supported());
            assert!(p.pill_host().is_supported());
            assert!(p.admin_contract().is_supported());
            // Windows tem WindowsScreenShader (Magnification API); em sessão headless sem desktop MagInitialize pode falhar, mas nunca é UnsupportedBackend.
            if p.screen_shader().is_supported() {
                assert!(p.screen_shader().clear().is_ok());
            } else {
                assert_ne!(p.screen_shader().clear().unwrap_err(), UNSUPPORTED_MSG);
            }
        }
    }

    #[test]
    fn current_platform_matches_host_os() {
        let cur = current();
        assert_eq!(cur.name(), std::env::consts::OS);
        let me = std::process::id();
        let exe = cur.process_info().exe_path(me).unwrap();
        assert!(exe.is_some());
    }

    #[test]
    fn volume_free_bytes_succeeds_for_temp_dir_and_errors_for_missing_dir() {
        let tmp = std::env::temp_dir().join("chronos_nonexistent_volume_probe.db");
        let free = volume_free_bytes(&tmp).expect("temp_dir must report free space");
        assert!(free > 0);
        let missing = std::path::Path::new("/chronos_definitely_missing_dir_xyz/chronos.db");
        assert!(volume_free_bytes(missing).is_err());
    }
}

/// CA-17 / W-BROWSER-CLASS: no Windows a "classe" é o nome do .exe; um navegador com o .exe renomeado (`notchrome.exe`)
/// deixava de ser navegador. O nome ORIGINAL gravado no executável (VERSIONINFO `OriginalFilename`) não muda ao renomear.
/// Só troca para o nome original quando ele é de um navegador conhecido (apps Electron como o Discord têm o próprio nome).
pub fn resolve_browser_exe_identity(exe_class: &str, original_filename: Option<&str>) -> String {
    const BROWSERS: &[&str] = &[
        "chrome", "chromium", "msedge", "firefox", "brave", "opera", "vivaldi", "waterfox", "librewolf", "zen",
    ];
    let orig = original_filename.unwrap_or("").trim().to_ascii_lowercase();
    let orig = orig.strip_suffix(".exe").unwrap_or(&orig);
    if !orig.is_empty() && orig != exe_class && BROWSERS.contains(&orig) {
        return orig.to_string();
    }
    exe_class.to_string()
}

#[cfg(test)]
mod browser_identity_tests {
    use super::resolve_browser_exe_identity as r;

    #[test]
    fn w_browser_class_1_renamed_chrome_is_chrome() {
        assert_eq!(r("notchrome", Some("chrome.exe")), "chrome");
    }
    #[test]
    fn w_browser_class_2_electron_keeps_own_name() {
        assert_eq!(r("discord", Some("Discord.exe")), "discord");
        assert_eq!(r("code", Some("Code.exe")), "code");
    }
    #[test]
    fn w_browser_class_3_renamed_firefox_and_edge() {
        assert_eq!(r("notfirefox", Some("firefox.exe")), "firefox");
        assert_eq!(r("x", Some(" MSEDGE.EXE ")), "msedge");
    }
    #[test]
    fn w_browser_class_4_no_version_info_or_same_name_unchanged() {
        assert_eq!(r("notchrome", None), "notchrome");
        assert_eq!(r("notchrome", Some("")), "notchrome");
        assert_eq!(r("chrome", Some("chrome.exe")), "chrome");
        assert_eq!(r("brave", Some("brave.exe")), "brave");
    }
}
