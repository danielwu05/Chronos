//! Windows platform stubs (Phase 2: returns `"não suportado"`).

use super::{
    ActiveWindow, AdminContract, Notifier, Overlay, PillHost, Platform, ProcessInfo, ScreenCapture,
    ScreenShader, TrayIcon, UnsupportedBackend,
};

pub struct WindowsPlatform;

pub static WINDOWS_PLATFORM: WindowsPlatform = WindowsPlatform;

impl Platform for WindowsPlatform {
    fn name(&self) -> &'static str {
        "windows"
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
