//! Android platform stubs (Phase 2: returns `"não suportado"`).

use super::{
    ActiveWindow, AdminContract, Notifier, Overlay, PillHost, Platform, ProcessInfo, ScreenCapture,
    ScreenShader, TrayIcon, UnsupportedBackend,
};

pub struct AndroidPlatform;

pub static ANDROID_PLATFORM: AndroidPlatform = AndroidPlatform;

impl Platform for AndroidPlatform {
    fn name(&self) -> &'static str {
        "android"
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
