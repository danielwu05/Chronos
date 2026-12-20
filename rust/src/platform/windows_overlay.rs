//! Windows multi-monitor click-through layered overlay backend (`Overlay` trait) for
//! full-window block screens and partial censorship boxes (W2).
//!
//! Creates one borderless popup window per display monitor with extended styles
//! `WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`
//! and renders premultiplied BGRA8888 frames via [`crate::censor_overlay::draw_boxes_with_hint`]
//! and `UpdateLayeredWindow`.

use crate::censor_overlay::output_local_rects;
use crate::platform::ScreenRect;

/// `WS_EX_LAYERED (0x80000) | WS_EX_TRANSPARENT (0x20) | WS_EX_TOPMOST (0x8) | WS_EX_TOOLWINDOW (0x80) | WS_EX_NOACTIVATE (0x08000000)`
pub const OVERLAY_EX_STYLE_BITS: u32 = 0x0008_0000 | 0x0000_0020 | 0x0000_0008 | 0x0000_0080 | 0x0800_0000;
/// `WS_POPUP (0x80000000)`
pub const OVERLAY_STYLE_BITS: u32 = 0x8000_0000;

/// Pure multi-monitor layout planner: clips global screen boxes into each monitor's local
/// `[0, w) x [0, h)` coordinate space.
pub fn plan_monitor_overlays(
    monitors: &[ScreenRect],
    global_rects: &[ScreenRect],
) -> Vec<(ScreenRect, Vec<ScreenRect>)> {
    monitors
        .iter()
        .copied()
        .filter(|m| m.w > 0 && m.h > 0)
        .map(|m| {
            let local = output_local_rects(global_rects, m.x, m.y, m.w, m.h);
            (m, local)
        })
        .collect()
}

pub fn overlay_draw_key(
    monitor: ScreenRect,
    local_rects: &[ScreenRect],
    label: &str,
    hint: Option<&str>,
    card_rgb: (f32, f32, f32),
) -> String {
    format!(
        "{},{},{}x{}:{}:{}:{:?}:{:?}",
        monitor.x,
        monitor.y,
        monitor.w,
        monitor.h,
        label,
        if local_rects.is_empty() {
            ""
        } else {
            hint.unwrap_or("")
        },
        card_rgb,
        local_rects
    )
}

#[cfg(target_os = "windows")]
pub mod imp {
    use std::collections::HashMap;
    use std::mem::size_of;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, OnceLock};

    use parking_lot::Mutex;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{
        BOOL, COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
    };
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EnumDisplayMonitors,
        GetMonitorInfoW, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER,
        BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HDC, HMONITOR, MONITORINFO,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        PeekMessageW, PostThreadMessageW, RegisterClassW, SetWindowPos, ShowWindow,
        TranslateMessage, UpdateLayeredWindow, HWND_TOPMOST, MSG, PM_REMOVE, SWP_NOACTIVATE,
        SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WINDOW_EX_STYLE, WINDOW_STYLE,
        WM_APP, WNDCLASSW,
    };

    use super::{overlay_draw_key, plan_monitor_overlays, OVERLAY_EX_STYLE_BITS, OVERLAY_STYLE_BITS};
    use crate::censor_overlay::{draw_boxes_with_hint, load_font_for, FontFace};
    use crate::pill_theme::{self, PillPalette};
    use crate::platform::{Overlay, ScreenRect};

    pub struct WindowsOverlay;

    pub static WIN_OVERLAY: WindowsOverlay = WindowsOverlay;

    const WM_APP_OVERLAY_SYNC: u32 = WM_APP + 10;

    #[derive(Default, Clone, PartialEq, Eq)]
    struct OverlayCommand {
        rects: Vec<ScreenRect>,
        window_address: String,
        show_hint: bool,
        generation: u64,
    }

    struct OverlayControl {
        state: Arc<Mutex<OverlayCommand>>,
        thread_id: Arc<AtomicU32>,
    }

    static CONTROL: OnceLock<OverlayControl> = OnceLock::new();

    fn to_wide_nul(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn control() -> &'static OverlayControl {
        CONTROL.get_or_init(|| {
            let state = Arc::new(Mutex::new(OverlayCommand::default()));
            let thread_id = Arc::new(AtomicU32::new(0));
            let st = Arc::clone(&state);
            let tid = Arc::clone(&thread_id);
            let _ = std::thread::Builder::new()
                .name("chronos-win-overlay".into())
                .spawn(move || run_overlay_thread(st, tid));
            OverlayControl { state, thread_id }
        })
    }

    fn wake(ctrl: &OverlayControl) {
        let tid = ctrl.thread_id.load(Ordering::SeqCst);
        if tid != 0 {
            unsafe {
                let _ = PostThreadMessageW(tid, WM_APP_OVERLAY_SYNC, WPARAM(0), LPARAM(0));
            }
        }
    }

    impl Overlay for WindowsOverlay {
        fn is_supported(&self) -> bool {
            true
        }

        fn spawn(&self) -> Result<(), String> {
            let _ = control();
            Ok(())
        }

        fn show_boxes(
            &self,
            rects: &[ScreenRect],
            window_address: &str,
            show_hint: bool,
        ) -> Result<(), String> {
            if rects.is_empty() {
                return self.clear();
            }
            let ctrl = control();
            {
                let mut st = ctrl.state.lock();
                st.rects = rects.to_vec();
                st.window_address = window_address.to_string();
                st.show_hint = show_hint;
                st.generation = st.generation.wrapping_add(1);
            }
            wake(ctrl);
            Ok(())
        }

        fn clear(&self) -> Result<(), String> {
            let Some(ctrl) = CONTROL.get() else {
                return Ok(());
            };
            {
                let mut st = ctrl.state.lock();
                if st.rects.is_empty() && st.window_address.is_empty() && !st.show_hint {
                    return Ok(());
                }
                st.rects.clear();
                st.window_address.clear();
                st.show_hint = false;
                st.generation = st.generation.wrapping_add(1);
            }
            wake(ctrl);
            Ok(())
        }
    }

    unsafe extern "system" fn overlay_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    unsafe extern "system" fn enum_monitors_cb(
        hmon: HMONITOR,
        _hdc: HDC,
        _rc: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            let w = (mi.rcMonitor.right - mi.rcMonitor.left).max(0);
            let h = (mi.rcMonitor.bottom - mi.rcMonitor.top).max(0);
            if w > 0 && h > 0 {
                let list = &mut *(lparam.0 as *mut Vec<ScreenRect>);
                list.push(ScreenRect {
                    x: mi.rcMonitor.left,
                    y: mi.rcMonitor.top,
                    w,
                    h,
                });
            }
        }
        BOOL(1)
    }

    fn query_monitors() -> Vec<ScreenRect> {
        let mut monitors: Vec<ScreenRect> = Vec::new();
        unsafe {
            let _ = EnumDisplayMonitors(
                None,
                None,
                Some(enum_monitors_cb),
                LPARAM(&mut monitors as *mut Vec<ScreenRect> as isize),
            );
        }
        monitors
    }

    struct MonitorWindow {
        hwnd: HWND,
        visible: bool,
        drawn_key: Option<String>,
        pixel_buf: Vec<u8>,
    }

    impl Drop for MonitorWindow {
        fn drop(&mut self) {
            if self.hwnd.0 != 0 {
                unsafe {
                    let _ = DestroyWindow(self.hwnd);
                }
            }
        }
    }

    fn create_overlay_hwnd(hinst: HINSTANCE, class_name: &[u16], mon: ScreenRect) -> Option<HWND> {
        let title = to_wide_nul("ChronosCensorOverlay");
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(OVERLAY_EX_STYLE_BITS),
                PCWSTR(class_name.as_ptr()),
                PCWSTR(title.as_ptr()),
                WINDOW_STYLE(OVERLAY_STYLE_BITS),
                mon.x,
                mon.y,
                mon.w,
                mon.h,
                None,
                None,
                hinst,
                None,
            )
        };
        (hwnd.0 != 0).then_some(hwnd)
    }

    fn blit_rgba_to_layered_hwnd(hwnd: HWND, mon: ScreenRect, pixels: &[u8]) {
        let (w, h) = (mon.w, mon.h);
        if w <= 0 || h <= 0 || pixels.len() < (w as usize) * (h as usize) * 4 {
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
                    biWidth: w,
                    biHeight: -h, // top-down DIB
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
                let old_obj = SelectObject(hdc_mem, hbm);
                let pt_dst = POINT { x: mon.x, y: mon.y };
                let size = SIZE { cx: w, cy: h };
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
                let _ = SelectObject(hdc_mem, old_obj);
                let _ = DeleteObject(hbm);
            }
            let _ = DeleteDC(hdc_mem);
        }
    }

    struct OverlayRunner {
        hinst: HINSTANCE,
        class_name: Vec<u16>,
        palette: PillPalette,
        font_family: &'static str,
        font: Option<FontFace>,
        windows: HashMap<(i32, i32, i32, i32), MonitorWindow>,
    }

    impl OverlayRunner {
        fn refresh_theme(&mut self) {
            let next = pill_theme::current();
            if next != self.palette {
                self.palette = next;
                if next.font_body != self.font_family {
                    self.font_family = next.font_body;
                    self.font = load_font_for(self.font_family);
                }
                for win in self.windows.values_mut() {
                    win.drawn_key = None;
                }
            }
        }

        fn sync(&mut self, cmd: &OverlayCommand) {
            if cmd.rects.is_empty() {
                for win in self.windows.values_mut() {
                    if win.visible {
                        unsafe {
                            let _ = ShowWindow(win.hwnd, SW_HIDE);
                        }
                        win.visible = false;
                        win.drawn_key = None;
                    }
                }
                return;
            }

            self.refresh_theme();
            let monitors = query_monitors();
            let plans = plan_monitor_overlays(&monitors, &cmd.rects);
            let active_keys: Vec<(i32, i32, i32, i32)> =
                plans.iter().map(|(m, _)| (m.x, m.y, m.w, m.h)).collect();
            self.windows.retain(|k, _| active_keys.contains(k));

            let label = crate::i18n::tr_msg("Conteúdo ocultado");
            let hint = if cmd.show_hint {
                Some(crate::i18n::tr_msg("Alt+F4 fecha a janela · Alt+Tab troca"))
            } else {
                None
            };

            for (mon, local_rects) in plans {
                let mkey = (mon.x, mon.y, mon.w, mon.h);
                if local_rects.is_empty() {
                    if let Some(win) = self.windows.get_mut(&mkey) {
                        if win.visible {
                            unsafe {
                                let _ = ShowWindow(win.hwnd, SW_HIDE);
                            }
                            win.visible = false;
                            win.drawn_key = None;
                        }
                    }
                    continue;
                }

                if !self.windows.contains_key(&mkey) {
                    if let Some(hwnd) = create_overlay_hwnd(self.hinst, &self.class_name, mon) {
                        self.windows.insert(
                            mkey,
                            MonitorWindow {
                                hwnd,
                                visible: false,
                                drawn_key: None,
                                pixel_buf: Vec::new(),
                            },
                        );
                    }
                }
                let Some(win) = self.windows.get_mut(&mkey) else {
                    continue;
                };

                let dkey = overlay_draw_key(
                    mon,
                    &local_rects,
                    &label,
                    hint.as_deref(),
                    self.palette.card,
                );
                if win.drawn_key.as_deref() != Some(dkey.as_str()) {
                    let needed = (mon.w as usize) * (mon.h as usize) * 4;
                    if win.pixel_buf.len() != needed {
                        win.pixel_buf.resize(needed, 0);
                    }
                    draw_boxes_with_hint(
                        &mut win.pixel_buf,
                        mon.w as u32,
                        mon.h as u32,
                        1.0,
                        &local_rects,
                        &self.palette,
                        &label,
                        hint.as_deref(),
                        self.font.as_ref(),
                    );
                    blit_rgba_to_layered_hwnd(win.hwnd, mon, &win.pixel_buf);
                    win.drawn_key = Some(dkey);
                }

                if !win.visible {
                    unsafe {
                        let _ = ShowWindow(win.hwnd, SW_SHOWNOACTIVATE);
                        let _ = SetWindowPos(
                            win.hwnd,
                            HWND_TOPMOST,
                            mon.x,
                            mon.y,
                            mon.w,
                            mon.h,
                            SWP_NOACTIVATE | SWP_SHOWWINDOW,
                        );
                    }
                    win.visible = true;
                }
            }
        }
    }

    fn run_overlay_thread(state: Arc<Mutex<OverlayCommand>>, thread_id: Arc<AtomicU32>) {
        let Ok(hmod) = (unsafe { GetModuleHandleW(None) }) else {
            return;
        };
        let hinst = HINSTANCE(hmod.0);
        let class_name = to_wide_nul("ChronosCensorOverlayWindow");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(overlay_wnd_proc),
            hInstance: hinst,
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        unsafe {
            let _ = RegisterClassW(&wc);
        }

        // Force message queue creation before exposing the thread ID.
        let mut msg = MSG::default();
        unsafe {
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE);
            thread_id.store(GetCurrentThreadId(), Ordering::SeqCst);
        }

        let palette = pill_theme::current();
        let font_family = palette.font_body;
        let font = load_font_for(font_family);
        let mut runner = OverlayRunner {
            hinst,
            class_name,
            palette,
            font_family,
            font,
            windows: HashMap::new(),
        };

        let mut last_gen = 0u64;
        {
            let cmd = state.lock().clone();
            if cmd.generation != last_gen {
                last_gen = cmd.generation;
                runner.sync(&cmd);
            }
        }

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
            let cmd = state.lock().clone();
            if cmd.generation != last_gen {
                last_gen = cmd.generation;
                runner.sync(&cmd);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_window_style_bits_include_layered_transparent_topmost_toolwindow() {
        const WS_EX_LAYERED: u32 = 0x0008_0000;
        const WS_EX_TRANSPARENT: u32 = 0x0000_0020;
        const WS_EX_TOPMOST: u32 = 0x0000_0008;
        const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
        const WS_EX_NOACTIVATE: u32 = 0x0800_0000;

        assert_ne!(OVERLAY_EX_STYLE_BITS & WS_EX_LAYERED, 0);
        assert_ne!(OVERLAY_EX_STYLE_BITS & WS_EX_TRANSPARENT, 0);
        assert_ne!(OVERLAY_EX_STYLE_BITS & WS_EX_TOPMOST, 0);
        assert_ne!(OVERLAY_EX_STYLE_BITS & WS_EX_TOOLWINDOW, 0);
        assert_ne!(OVERLAY_EX_STYLE_BITS & WS_EX_NOACTIVATE, 0);
        assert_eq!(OVERLAY_STYLE_BITS, 0x8000_0000);
    }

    #[test]
    fn multi_monitor_overlay_planner_clips_rects_per_monitor() {
        let monitors = vec![
            ScreenRect {
                x: 0,
                y: 0,
                w: 1920,
                h: 1080,
            },
            ScreenRect {
                x: 1920,
                y: 0,
                w: 1920,
                h: 1080,
            },
        ];
        // A rect spanning across the boundary between monitor 0 and monitor 1,
        // plus one wholly on monitor 1.
        let global_rects = vec![
            ScreenRect {
                x: 1800,
                y: 100,
                w: 300,
                h: 200,
            },
            ScreenRect {
                x: 2200,
                y: 400,
                w: 500,
                h: 300,
            },
        ];

        let plans = plan_monitor_overlays(&monitors, &global_rects);
        assert_eq!(plans.len(), 2);

        // Monitor 0 gets the left half [1800..1920) -> local x=1800, w=120
        assert_eq!(
            plans[0].1,
            vec![ScreenRect {
                x: 1800,
                y: 100,
                w: 120,
                h: 200
            }]
        );

        // Monitor 1 gets the right half [1920..2100) -> local x=0, w=180,
        // plus the second box at local x=280, y=400.
        assert_eq!(
            plans[1].1,
            vec![
                ScreenRect {
                    x: 0,
                    y: 100,
                    w: 180,
                    h: 200
                },
                ScreenRect {
                    x: 280,
                    y: 400,
                    w: 500,
                    h: 300
                },
            ]
        );
    }
}
