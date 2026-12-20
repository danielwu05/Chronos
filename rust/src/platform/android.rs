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

#[cfg(unix)]
pub(crate) fn volume_free_bytes(path: &std::path::Path) -> Result<u64, String> {
    super::statvfs_free_bytes(path)
}

#[cfg(target_os = "android")]
pub(crate) fn log_tz(msg: &str) {
    use std::ffi::CString;
    use std::os::raw::{c_char, c_int};

    const ANDROID_LOG_INFO: c_int = 4;
    #[link(name = "log")]
    extern "C" {
        fn __android_log_write(prio: c_int, tag: *const c_char, text: *const c_char) -> c_int;
    }
    if let Ok(c_msg) = CString::new(msg.replace('\0', " ")) {
        let tag = c"ChronosTz";
        unsafe {
            __android_log_write(ANDROID_LOG_INFO, tag.as_ptr(), c_msg.as_ptr());
        }
    }
}
