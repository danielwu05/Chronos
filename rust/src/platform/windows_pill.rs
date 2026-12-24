//! Windows borderless topmost layered window host (`PillHost` trait) for the Chronos
//! desktop pill HUD (W2).
//!
//! Reuses the complete panel state machine and premultiplied BGRA8888 rendering from
//! [`crate::desktop_pill`] via [`crate::platform::PillFrontend`], presenting the surface
//! through `UpdateLayeredWindow` (`ULW_ALPHA`).

use crate::platform::{PillKey, ScreenRect};

/// `WS_EX_LAYERED (0x80000) | WS_EX_TOPMOST (0x8) | WS_EX_TOOLWINDOW (0x80) | WS_EX_NOACTIVATE (0x08000000)`
pub const PILL_EX_STYLE_NOACTIVATE: u32 = 0x0008_0000 | 0x0000_0008 | 0x0000_0080 | 0x0800_0000;
/// `WS_EX_LAYERED (0x80000) | WS_EX_TOPMOST (0x8) | WS_EX_TOOLWINDOW (0x80)`
pub const PILL_EX_STYLE_INTERACTIVE: u32 = 0x0008_0000 | 0x0000_0008 | 0x0000_0080;
/// `WS_POPUP (0x80000000)`
pub const PILL_STYLE_BITS: u32 = 0x8000_0000;

/// Selects the Win32 extended window style for the pill window based on whether the
/// frontend currently wants keyboard input (expanded panel vs. compact pill/eye).
pub fn pill_ex_style_for(wants_keyboard: bool) -> u32 {
    if wants_keyboard {
        PILL_EX_STYLE_INTERACTIVE
    } else {
        PILL_EX_STYLE_NOACTIVATE
    }
}

/// Maps Win32 virtual-key codes (`WM_KEYDOWN`) for navigation and editing keys into
/// [`PillKey`]. Printable text is handled separately via `WM_CHAR`.
pub fn translate_win32_vk(vk: u32) -> Option<PillKey> {
    match vk {
        0x08 => Some(PillKey::BackSpace), // VK_BACK
        0x0D => Some(PillKey::Enter),     // VK_RETURN
        0x1B => Some(PillKey::Escape),    // VK_ESCAPE
        0x26 => Some(PillKey::Up),        // VK_UP
        0x28 => Some(PillKey::Down),      // VK_DOWN
        _ => None,
    }
}

/// Maps a UTF-16 code unit from `WM_CHAR` into [`PillKey::Text`], filtering out control
/// characters (such as Backspace/Enter/Escape which are already handled in `WM_KEYDOWN`).
pub fn translate_win32_wchar(unit: u16) -> Option<PillKey> {
    let ch = char::from_u32(unit as u32)?;
    if ch.is_control() {
        return None;
    }
    Some(PillKey::Text(ch.to_string()))
}

/// Converts a Win32 `WM_MOUSEWHEEL` delta (`WHEEL_DELTA = 120`, positive = up,
/// negative = down) into the `(discrete, absolute)` pair expected by
/// [`crate::platform::PillFrontend::on_pointer_scroll`] (positive = scroll down).
pub fn translate_win32_wheel_delta(wheel_delta: i16) -> (i32, f64) {
    if wheel_delta == 0 {
        return (0, 0.0);
    }
    if wheel_delta % 120 == 0 {
        (-(wheel_delta as i32 / 120), 0.0)
    } else {
        (0, -(wheel_delta as f64) * (40.0 / 120.0))
    }
}

/// Extracts signed `(x, y)` client coordinates from a Win32 mouse message `LPARAM`.
pub fn unpack_lparam_point(lparam: isize) -> (f64, f64) {
    let x = (lparam & 0xFFFF) as i16 as f64;
    let y = ((lparam >> 16) & 0xFFFF) as i16 as f64;
    (x, y)
}

/// Computes the screen-space `(x, y)` origin for a planned pill surface inside `screen`.
pub fn resolve_pill_screen_origin(screen: ScreenRect, plan_x: i32, plan_y: i32) -> (i32, i32) {
    (screen.x + plan_x, screen.y + plan_y)
}

/// Work area (screen minus the taskbar) relative to the screen's own top-left corner.
pub fn usable_area_in_screen(screen: ScreenRect, work: ScreenRect) -> ScreenRect {
    ScreenRect { x: work.x - screen.x, y: work.y - screen.y, ..work }
}

/// Decision for opening the main Chronos window from the desktop pill on Windows:
/// focus the already-running window when present instead of spawning a second instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenAppAction {
    FocusExisting(isize),
    SpawnNew,
}

pub fn decide_open_app_action(existing_hwnd: Option<isize>) -> OpenAppAction {
    match existing_hwnd.filter(|&hwnd| hwnd != 0) {
        Some(hwnd) => OpenAppAction::FocusExisting(hwnd),
        None => OpenAppAction::SpawnNew,
    }
}

#[cfg(target_os = "windows")]
pub mod imp {
    use std::cell::RefCell;
    use std::mem::size_of;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{
        BOOL, COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
    };
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetMonitorInfoW,
        MonitorFromPoint, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER,
        BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, ReleaseCapture, SetCapture, TrackMouseEvent, MOD_ALT, MOD_SHIFT,
        TME_LEAVE, TRACKMOUSEEVENT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
        EnumWindows, GetClassNameW, GetMessageW, GetWindowTextW, GetWindowThreadProcessId,
        IsIconic, IsWindowVisible, PeekMessageW, PostMessageW, RegisterClassW, SetForegroundWindow,
        SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, ShowWindowAsync, TranslateMessage,
        UpdateLayeredWindow, GWL_EXSTYLE, HWND_TOPMOST, MSG, PM_REMOVE, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, SW_RESTORE, SW_SHOW, SW_SHOWNOACTIVATE,
        ULW_ALPHA, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CHAR, WM_HOTKEY, WM_KEYDOWN, WM_KEYUP,
        WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_TIMER,
        WNDCLASSW,
    };

    use super::{
        decide_open_app_action, pill_ex_style_for, resolve_pill_screen_origin, translate_win32_vk,
        translate_win32_wchar, translate_win32_wheel_delta, unpack_lparam_point,
        usable_area_in_screen, OpenAppAction, PILL_EX_STYLE_NOACTIVATE, PILL_STYLE_BITS,
    };
    use crate::platform::{PillFrontend, PillHost, ScreenRect};

    pub struct WindowsPillHost;

    pub static WIN_PILL_HOST: WindowsPillHost = WindowsPillHost;

    const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
    const WM_DISPLAYCHANGE_MSG: u32 = 0x007E;
    const WM_APP_CHRONOS_FOCUS: u32 = 0x8000 + 0x43;
    const HOTKEY_ID_TOGGLE_PILL: i32 = 1;
    const TIMER_ID_TICK: usize = 1;

    fn to_wide_nul(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    impl PillHost for WindowsPillHost {
        fn is_supported(&self) -> bool {
            true
        }

        fn spawn(
            &self,
            make_frontend: fn() -> Result<Box<dyn PillFrontend>, String>,
        ) -> Result<(), String> {
            std::thread::Builder::new()
                .name("chronos-desktop-pill".into())
                .spawn(move || loop {
                    ensure_windows_fallback_fonts();
                    match std::panic::catch_unwind(|| run_win32_pill_session(make_frontend)) {
                        Ok(Ok(())) => {}
                        Ok(Err(e)) => eprintln!("chronos windows pill: {e}; retrying"),
                        Err(_) => eprintln!("chronos windows pill: panicked; retrying"),
                    }
                    std::thread::sleep(Duration::from_secs(10));
                })
                .map(|_| ())
                .map_err(|e| format!("failed spawning windows pill thread: {e}"))
        }
    }

    /// Ensures `<data_dir>/fonts/<Family>/<Family>-{400,700}.ttf` has a valid fallback
    /// from `%SystemRoot%\Fonts\segoeui.ttf` / `segoeuib.ttf` when running outside a full
    /// Flutter asset bundle on Windows (where `fc-match` does not exist).
    fn ensure_windows_fallback_fonts() {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                if dir.join("data/flutter_assets/assets/fonts").is_dir()
                    || dir.join("../data/flutter_assets/assets/fonts").is_dir()
                {
                    return;
                }
            }
        }
        let target_root = crate::profile::data_dir().join("fonts");
        if target_root.join("Inter").join("Inter-400.ttf").is_file() {
            return;
        }
        let win_dir = std::env::var("SystemRoot")
            .or_else(|_| std::env::var("WINDIR"))
            .unwrap_or_else(|_| r"C:\Windows".to_string());
        let sys_fonts = PathBuf::from(win_dir).join("Fonts");
        let reg = std::fs::read(sys_fonts.join("segoeui.ttf"))
            .or_else(|_| std::fs::read(sys_fonts.join("arial.ttf")));
        let bold = std::fs::read(sys_fonts.join("segoeuib.ttf"))
            .or_else(|_| std::fs::read(sys_fonts.join("arialbd.ttf")));
        let Ok(reg_bytes) = reg else { return };
        let bold_bytes = bold.unwrap_or_else(|_| reg_bytes.clone());

        for family in [
            "Inter",
            "PlusJakartaSans",
            "SpaceGrotesk",
            "JetBrainsMono",
            "Fraunces",
            "Outfit",
            "AtkinsonHyperlegible",
        ] {
            let fam_dir = target_root.join(family);
            if std::fs::create_dir_all(&fam_dir).is_ok() {
                let _ = std::fs::write(fam_dir.join(format!("{family}-400.ttf")), &reg_bytes);
                let _ = std::fs::write(fam_dir.join(format!("{family}-600.ttf")), &bold_bytes);
                let _ = std::fs::write(fam_dir.join(format!("{family}-700.ttf")), &bold_bytes);
            }
        }
    }

    /// Whole primary screen and its part not taken by the taskbar. The pill may go over the taskbar.
    fn primary_screen() -> (ScreenRect, ScreenRect) {
        let rect = |r: RECT| ScreenRect {
            x: r.left,
            y: r.top,
            w: (r.right - r.left).max(1),
            h: (r.bottom - r.top).max(1),
        };
        let mon = unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) };
        if mon.0 != 0 {
            let mut mi = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if unsafe { GetMonitorInfoW(mon, &mut mi) }.as_bool() {
                return (rect(mi.rcMonitor), rect(mi.rcWork));
            }
        }
        let full = ScreenRect { x: 0, y: 0, w: 1920, h: 1080 };
        (full, full)
    }

    struct FindAppWindowState {
        current_pid: u32,
        own_hwnd: Option<isize>,
        title_hwnd: Option<isize>,
    }

    unsafe extern "system" fn enum_app_window_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let state = &mut *(lparam.0 as *mut FindAppWindowState);
        let mut cls_buf = [0u16; 128];
        let cls_len = GetClassNameW(hwnd, &mut cls_buf);
        if cls_len <= 0 {
            return BOOL(1);
        }
        let cls = String::from_utf16_lossy(&cls_buf[..cls_len as usize]);
        if cls != "FLUTTER_RUNNER_WIN32_WINDOW" {
            return BOOL(1);
        }
        let mut pid = 0u32;
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == state.current_pid {
            state.own_hwnd = Some(hwnd.0);
            return BOOL(0);
        }
        let mut title_buf = [0u16; 256];
        let t_len = GetWindowTextW(hwnd, &mut title_buf);
        if t_len > 0 {
            let title = String::from_utf16_lossy(&title_buf[..t_len as usize]);
            if title.contains("Chronos") && state.title_hwnd.is_none() {
                state.title_hwnd = Some(hwnd.0);
            }
        }
        BOOL(1)
    }

    fn find_existing_app_window() -> Option<isize> {
        let mut state = FindAppWindowState {
            current_pid: std::process::id(),
            own_hwnd: None,
            title_hwnd: None,
        };
        unsafe {
            let _ = EnumWindows(
                Some(enum_app_window_cb),
                LPARAM(&mut state as *mut FindAppWindowState as isize),
            );
        }
        state.own_hwnd.or(state.title_hwnd)
    }

    fn focus_app_window(raw_hwnd: isize) {
        let hwnd = HWND(raw_hwnd);
        let mut pid = 0u32;
        unsafe {
            let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == std::process::id()
                && PostMessageW(hwnd, WM_APP_CHRONOS_FOCUS, WPARAM(0), LPARAM(0)).is_ok()
            {
                return;
            }
            if !IsWindowVisible(hwnd).as_bool() {
                let _ = ShowWindowAsync(hwnd, SW_SHOW);
            }
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindowAsync(hwnd, SW_RESTORE);
            }
            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);
        }
    }

    fn open_app_window() {
        match decide_open_app_action(find_existing_app_window()) {
            OpenAppAction::FocusExisting(hwnd) => {
                focus_app_window(hwnd);
            }
            OpenAppAction::SpawnNew => {
                let path = super::super::windows_app_state_path();
                let exe = std::fs::read_to_string(path)
                    .ok()
                    .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
                    .and_then(|v| v.get("exe").and_then(|e| e.as_str()).map(PathBuf::from))
                    .or_else(|| {
                        std::env::current_exe()
                            .ok()
                            .and_then(|p| p.parent().map(|d| d.join("chronos_app.exe")))
                    });
                let Some(exe) = exe.filter(|p| p.is_file()) else {
                    return;
                };
                let _ = std::process::Command::new(exe).spawn();
            }
        }
    }

    fn blit_pill_layered(hwnd: HWND, screen_x: i32, screen_y: i32, w: u32, h: u32, pixels: &[u8]) {
        if w == 0 || h == 0 || pixels.len() < (w as usize) * (h as usize) * 4 {
            return;
        }
        unsafe {
            let hdc_mem = CreateCompatibleDC(None);
            if hdc_mem.0 == 0 {
                return;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32), // top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut core::ffi::c_void = core::ptr::null_mut();
            let Ok(hbm) = CreateDIBSection(hdc_mem, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
                let _ = DeleteDC(hdc_mem);
                return;
            };
            if hbm.0 != 0 && !bits.is_null() {
                let byte_len = (w as usize) * (h as usize) * 4;
                core::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, byte_len);
                let old = SelectObject(hdc_mem, hbm);
                let pt_dst = POINT {
                    x: screen_x,
                    y: screen_y,
                };
                let size = SIZE {
                    cx: w as i32,
                    cy: h as i32,
                };
                let pt_src = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let _ = UpdateLayeredWindow(
                    hwnd,
                    None,
                    Some(&pt_dst),
                    Some(&size),
                    hdc_mem,
                    Some(&pt_src),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                );
                let _ = SelectObject(hdc_mem, old);
                let _ = DeleteObject(hbm);
            }
            let _ = DeleteDC(hdc_mem);
        }
    }

    struct WinPillSession {
        hwnd: HWND,
        visible: bool,
        tracking_mouse: bool,
        keyboard_mode: bool,
        last_screen: Option<(ScreenRect, ScreenRect)>,
        last_origin: Option<(i32, i32)>,
        last_size: Option<(u32, u32)>,
        pixel_buf: Vec<u8>,
        frontend: Box<dyn PillFrontend>,
    }

    impl WinPillSession {
        fn sync_window(&mut self) {
            if self.frontend.take_open_app_request() {
                open_app_window();
            }
            let (screen, work) = primary_screen();
            let screen_changed = self.last_screen != Some((screen, work));
            if !self.frontend.take_pending_redraw(None, Instant::now())
                && self.visible
                && !screen_changed
            {
                return;
            }
            self.last_screen = Some((screen, work));
            self.frontend.set_usable_area(usable_area_in_screen(screen, work));
            let output_size = (screen.w, screen.h);
            let Some(plan) = self.frontend.plan_surface(output_size) else {
                if self.visible {
                    unsafe {
                        let _ = ShowWindow(self.hwnd, SW_HIDE);
                    }
                    self.visible = false;
                    self.last_origin = None;
                    self.last_size = None;
                    self.frontend.on_closed();
                }
                return;
            };

            let (sx, sy) = resolve_pill_screen_origin(screen, plan.x, plan.y);
            if self.keyboard_mode != plan.wants_keyboard {
                let ex_style = pill_ex_style_for(plan.wants_keyboard) as isize;
                unsafe {
                    SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex_style);
                }
                self.keyboard_mode = plan.wants_keyboard;
            }

            let scale = 1u32;
            let (pw, ph) = (plan.width.max(1) * scale, plan.height.max(1) * scale);
            if self.frontend.needs_redraw_pixels(scale)
                || self.last_size != Some((pw, ph))
                || !self.visible
            {
                let needed = (pw as usize) * (ph as usize) * 4;
                if self.pixel_buf.len() != needed {
                    self.pixel_buf.resize(needed, 0);
                }
                self.frontend.draw(&mut self.pixel_buf, pw, ph, scale);
                blit_pill_layered(self.hwnd, sx, sy, pw, ph, &self.pixel_buf);
                self.last_size = Some((pw, ph));
                self.last_origin = Some((sx, sy));
            } else if self.last_origin != Some((sx, sy)) {
                unsafe {
                    let _ = SetWindowPos(
                        self.hwnd,
                        HWND_TOPMOST,
                        sx,
                        sy,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
                self.last_origin = Some((sx, sy));
            }

            if !self.visible {
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                    let _ = SetWindowPos(
                        self.hwnd,
                        HWND_TOPMOST,
                        sx,
                        sy,
                        pw as i32,
                        ph as i32,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
                self.visible = true;
            }
        }
    }

    thread_local! {
        static SESSION: RefCell<Option<WinPillSession>> = const { RefCell::new(None) };
    }

    unsafe extern "system" fn pill_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let handled = SESSION.with(|cell| {
            let Ok(mut borrow) = cell.try_borrow_mut() else {
                return false;
            };
            let Some(sess) = borrow.as_mut() else {
                return false;
            };
            match msg {
                WM_LBUTTONDOWN => {
                    let _ = SetCapture(hwnd);
                    let (lx, ly) = unpack_lparam_point(lparam.0);
                    sess.frontend.on_pointer_press(lx, ly);
                    if sess.keyboard_mode {
                        let _ = SetForegroundWindow(hwnd);
                    }
                    sess.sync_window();
                    true
                }
                WM_MOUSEMOVE => {
                    if !sess.tracking_mouse {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        if TrackMouseEvent(&mut tme).is_ok() {
                            sess.tracking_mouse = true;
                        }
                    }
                    let (lx, ly) = unpack_lparam_point(lparam.0);
                    let (screen, _) = primary_screen();
                    if let Some((nx, ny)) =
                        sess.frontend.on_pointer_motion(lx, ly, (screen.w, screen.h))
                    {
                        let (sx, sy) = resolve_pill_screen_origin(screen, nx, ny);
                        let _ = SetWindowPos(
                            hwnd,
                            HWND_TOPMOST,
                            sx,
                            sy,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                        sess.last_origin = Some((sx, sy));
                    }
                    sess.sync_window();
                    true
                }
                WM_LBUTTONUP => {
                    let _ = ReleaseCapture();
                    sess.frontend.on_pointer_release();
                    sess.sync_window();
                    if sess.keyboard_mode {
                        let _ = SetForegroundWindow(hwnd);
                    }
                    true
                }
                WM_MOUSEWHEEL => {
                    let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
                    let (discrete, absolute) = translate_win32_wheel_delta(delta);
                    sess.frontend.on_pointer_scroll(discrete, absolute);
                    sess.sync_window();
                    true
                }
                WM_MOUSELEAVE_MSG => {
                    sess.tracking_mouse = false;
                    sess.frontend.on_pointer_leave();
                    sess.sync_window();
                    true
                }
                WM_KEYDOWN => {
                    let vk = (wparam.0 & 0xFFFF) as u32;
                    if let Some(key) = translate_win32_vk(vk) {
                        sess.frontend.on_key_press(
                            key,
                            vk,
                            false,
                            Duration::from_millis(450),
                            Duration::from_millis(40),
                        );
                        sess.sync_window();
                    }
                    true
                }
                WM_CHAR => {
                    let unit = (wparam.0 & 0xFFFF) as u16;
                    if let Some(key) = translate_win32_wchar(unit) {
                        sess.frontend.on_key_press(
                            key,
                            unit as u32,
                            false,
                            Duration::from_millis(450),
                            Duration::from_millis(40),
                        );
                        sess.sync_window();
                    }
                    true
                }
                WM_KEYUP => {
                    let vk = (wparam.0 & 0xFFFF) as u32;
                    sess.frontend.on_key_release(vk);
                    true
                }
                WM_KILLFOCUS => {
                    sess.frontend.on_keyboard_leave();
                    sess.sync_window();
                    true
                }
                WM_HOTKEY => {
                    if wparam.0 as i32 == HOTKEY_ID_TOGGLE_PILL {
                        let _ = crate::desktop_pill::toggle_visibility();
                        sess.frontend.tick(Instant::now());
                        sess.sync_window();
                    }
                    true
                }
                WM_DISPLAYCHANGE_MSG => {
                    sess.frontend.tick(Instant::now());
                    sess.sync_window();
                    true
                }
                WM_TIMER => {
                    sess.frontend.tick(Instant::now());
                    sess.sync_window();
                    if sess.visible {
                        let _ = SetWindowPos(
                            hwnd,
                            HWND_TOPMOST,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                    }
                    true
                }
                _ => false,
            }
        });
        if handled {
            LRESULT(0)
        } else {
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
    }

    unsafe extern "system" fn pill_owner_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    fn run_win32_pill_session(
        make_frontend: fn() -> Result<Box<dyn PillFrontend>, String>,
    ) -> Result<(), String> {
        let mut frontend = make_frontend()?;
        frontend.on_configure();
        frontend.tick(Instant::now());

        let hmod = unsafe { GetModuleHandleW(None) }
            .map_err(|e| format!("GetModuleHandleW failed: {e}"))?;
        let hinst = HINSTANCE(hmod.0);
        let owner_class_name = to_wide_nul("ChronosDesktopPillOwner");
        let owner_wc = WNDCLASSW {
            lpfnWndProc: Some(pill_owner_wnd_proc),
            hInstance: hinst,
            lpszClassName: PCWSTR(owner_class_name.as_ptr()),
            ..Default::default()
        };
        unsafe {
            let _ = RegisterClassW(&owner_wc);
        }
        // Hidden unshown owner keeps Process.MainWindowHandle on the main Flutter window
        // when the main window is minimized (W-21), while leaving the pill visible.
        let owner_hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0x0000_0080 | 0x0800_0000),
                PCWSTR(owner_class_name.as_ptr()),
                PCWSTR::null(),
                WINDOW_STYLE(PILL_STYLE_BITS),
                0,
                0,
                0,
                0,
                None,
                None,
                hinst,
                None,
            )
        };

        let class_name = to_wide_nul("ChronosDesktopPillWindow");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(pill_wnd_proc),
            hInstance: hinst,
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        unsafe {
            let _ = RegisterClassW(&wc);
        }

        let title = to_wide_nul("ChronosPill");
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(PILL_EX_STYLE_NOACTIVATE),
                PCWSTR(class_name.as_ptr()),
                PCWSTR(title.as_ptr()),
                WINDOW_STYLE(PILL_STYLE_BITS),
                0,
                0,
                1,
                1,
                owner_hwnd,
                None,
                hinst,
                None,
            )
        };
        if hwnd.0 == 0 {
            if owner_hwnd.0 != 0 {
                unsafe {
                    let _ = DestroyWindow(owner_hwnd);
                }
            }
            return Err("CreateWindowExW for ChronosDesktopPillWindow failed".to_string());
        }

        unsafe {
            // Alt+Shift+C global shortcut to show/hide the desktop pill.
            let _ = RegisterHotKey(
                hwnd,
                HOTKEY_ID_TOGGLE_PILL,
                MOD_ALT | MOD_SHIFT,
                0x43, // 'C'
            );
            let _ = SetTimer(hwnd, TIMER_ID_TICK, 50, None);
        }

        SESSION.with(|cell| {
            let mut s = WinPillSession {
                hwnd,
                visible: false,
                tracking_mouse: false,
                keyboard_mode: false,
                last_screen: None,
                last_origin: None,
                last_size: None,
                pixel_buf: Vec::new(),
                frontend,
            };
            s.sync_window();
            *cell.borrow_mut() = Some(s);
        });

        let mut msg = MSG::default();
        loop {
            let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
            if ret.0 <= 0 {
                break;
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }

        SESSION.with(|cell| {
            *cell.borrow_mut() = None;
        });
        unsafe {
            let _ = DestroyWindow(hwnd);
            if owner_hwnd.0 != 0 {
                let _ = DestroyWindow(owner_hwnd);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pill_window_styles_toggle_noactivate_for_keyboard_focus() {
        const WS_EX_LAYERED: u32 = 0x0008_0000;
        const WS_EX_TOPMOST: u32 = 0x0000_0008;
        const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
        const WS_EX_NOACTIVATE: u32 = 0x0800_0000;

        let compact_style = pill_ex_style_for(false);
        assert_ne!(compact_style & WS_EX_LAYERED, 0);
        assert_ne!(compact_style & WS_EX_TOPMOST, 0);
        assert_ne!(compact_style & WS_EX_TOOLWINDOW, 0);
        assert_ne!(compact_style & WS_EX_NOACTIVATE, 0);

        let panel_style = pill_ex_style_for(true);
        assert_ne!(panel_style & WS_EX_LAYERED, 0);
        assert_ne!(panel_style & WS_EX_TOPMOST, 0);
        assert_ne!(panel_style & WS_EX_TOOLWINDOW, 0);
        assert_eq!(panel_style & WS_EX_NOACTIVATE, 0);
    }

    #[test]
    fn win32_key_wheel_and_mouse_point_translations() {
        assert_eq!(translate_win32_vk(0x08), Some(PillKey::BackSpace));
        assert_eq!(translate_win32_vk(0x0D), Some(PillKey::Enter));
        assert_eq!(translate_win32_vk(0x1B), Some(PillKey::Escape));
        assert_eq!(translate_win32_vk(0x26), Some(PillKey::Up));
        assert_eq!(translate_win32_vk(0x28), Some(PillKey::Down));
        assert_eq!(translate_win32_vk(0x41), None);

        assert_eq!(translate_win32_wchar('a' as u16), Some(PillKey::Text("a".into())));
        assert_eq!(translate_win32_wchar('ç' as u16), Some(PillKey::Text("ç".into())));
        assert_eq!(translate_win32_wchar(0x08), None); // control char filtered

        // 1 notch wheel down (-120) -> discrete +1 (scroll down)
        assert_eq!(translate_win32_wheel_delta(-120), (1, 0.0));
        // 2 notches wheel up (+240) -> discrete -2 (scroll up)
        assert_eq!(translate_win32_wheel_delta(240), (-2, 0.0));
        // Smooth precision wheel (-60) -> discrete 0, absolute +20.0
        let (disc, abs) = translate_win32_wheel_delta(-60);
        assert_eq!(disc, 0);
        assert!((abs - 20.0).abs() < 1e-5);

        // Signed 16-bit coordinates in LPARAM (including negative coords during drag)
        let packed = ((-15i16 as u16 as isize) << 16) | (240i16 as u16 as isize);
        assert_eq!(unpack_lparam_point(packed), (240.0, -15.0));

        let work = ScreenRect {
            x: 0,
            y: 30,
            w: 1920,
            h: 1010,
        };
        assert_eq!(resolve_pill_screen_origin(work, 1600, 920), (1600, 950));

        // Taskbar on top, on a screen that does not start at (0, 0).
        let screen = ScreenRect { x: 100, y: 50, w: 1920, h: 1080 };
        let work = ScreenRect { x: 100, y: 98, w: 1920, h: 1032 };
        assert_eq!(usable_area_in_screen(screen, work), ScreenRect { x: 0, y: 48, w: 1920, h: 1032 });
    }

    #[test]
    fn open_app_window_decision_focuses_existing_and_spawns_only_when_absent() {
        assert_eq!(
            decide_open_app_action(Some(0x1234)),
            OpenAppAction::FocusExisting(0x1234)
        );
        assert_eq!(decide_open_app_action(Some(0)), OpenAppAction::SpawnNew);
        assert_eq!(decide_open_app_action(None), OpenAppAction::SpawnNew);
    }
}
