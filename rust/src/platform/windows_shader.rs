//! Windows whole-screen grayscale via the Windows Magnification API (`MagInitialize` +
//! `MagSetFullscreenColorEffect` + `MagUninitialize`).

/// Rec. 709 luminance weights matching `linux/shader.rs`.
pub const LUMA_R: f32 = 0.2126;
pub const LUMA_G: f32 = 0.7152;
pub const LUMA_B: f32 = 0.0722;

/// Builds a 5x5 row-major `MAGCOLOREFFECT` matrix blending identity (at `0.0`)
/// toward Rec. 709 grayscale (at `1.0`) by `intensity` clamped to `0.0..=1.0`.
///
/// Non-finite inputs (`NaN`, `±inf`) resolve to the identity matrix (`0.0`).
pub fn build_grayscale_color_matrix(intensity: f64) -> [f32; 25] {
    let t = if intensity.is_finite() {
        intensity.clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let inv = 1.0 - t;
    [
        inv + t * LUMA_R,
        t * LUMA_R,
        t * LUMA_R,
        0.0,
        0.0,
        t * LUMA_G,
        inv + t * LUMA_G,
        t * LUMA_G,
        0.0,
        0.0,
        t * LUMA_B,
        t * LUMA_B,
        inv + t * LUMA_B,
        0.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
    ]
}

/// 5x5 identity color matrix (restores normal colors).
pub fn identity_color_matrix() -> [f32; 25] {
    build_grayscale_color_matrix(0.0)
}

/// Pure helper shared by tests and the Windows Magnification backend:
/// `None` requests clearing back to identity/uninitializing; `Some(matrix)`
/// applies the computed 5x5 grayscale matrix.
pub fn apply_grayscale_matrix_with<F>(intensity: f64, mut apply_fn: F) -> Result<(), String>
where
    F: FnMut(Option<[f32; 25]>) -> Result<(), String>,
{
    let clamped = if intensity.is_finite() {
        intensity.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if clamped <= 0.001 {
        apply_fn(None)
    } else {
        apply_fn(Some(build_grayscale_color_matrix(clamped)))
    }
}

#[cfg(any(target_os = "windows", test))]
pub(crate) trait MagBackend {
    fn co_initialize_sta(&self) -> bool;
    fn co_uninitialize(&self);
    fn pump_messages(&self);
    fn mag_initialize(&self) -> Result<u32, u32>;
    fn mag_uninitialize(&self) -> Result<u32, u32>;
    fn mag_set_fullscreen_color_effect(&self, matrix: &[f32; 25]) -> Result<u32, u32>;
}

#[cfg(any(target_os = "windows", test))]
fn fmt_mag_res(res: Result<u32, u32>) -> String {
    match res {
        Ok(gle) => format!("true(gle={gle})"),
        Err(gle) => format!("false(gle={gle})"),
    }
}

/// Stateful Magnification API session running on a single STA thread with a Win32 message loop.
#[cfg(any(target_os = "windows", test))]
pub(crate) struct WindowsShaderSession<'a, B: MagBackend> {
    backend: &'a B,
    sta_owned: bool,
    mag_initialized: bool,
    last_support_error: Option<String>,
    last_diagnostic: String,
}

#[cfg(any(target_os = "windows", test))]
impl<'a, B: MagBackend> WindowsShaderSession<'a, B> {
    pub(crate) fn new(backend: &'a B) -> Self {
        let sta_owned = backend.co_initialize_sta();
        Self {
            backend,
            sta_owned,
            mag_initialized: false,
            last_support_error: None,
            last_diagnostic: format!("sta_owned={sta_owned}"),
        }
    }

    pub(crate) fn last_support_error(&self) -> Option<&str> {
        self.last_support_error.as_deref()
    }

    pub(crate) fn last_diagnostic(&self) -> &str {
        &self.last_diagnostic
    }

    pub(crate) fn check_support(&mut self) -> Result<(), String> {
        if self.mag_initialized {
            self.backend.pump_messages();
            self.last_support_error = None;
            self.last_diagnostic = "CheckSupport:MagInitialize=already_init".to_string();
            return Ok(());
        }
        match self.backend.mag_initialize() {
            Ok(gle) => {
                self.backend.pump_messages();
                let uninit = self.backend.mag_uninitialize();
                self.backend.pump_messages();
                self.last_support_error = None;
                self.last_diagnostic = format!(
                    "CheckSupport:MagInitialize=true(gle={gle}) MagUninitialize={}",
                    fmt_mag_res(uninit)
                );
                Ok(())
            }
            Err(err) => {
                let msg = format!("MagInitialize falhou (erro Win32 {err})");
                self.last_support_error = Some(msg.clone());
                self.last_diagnostic = format!("CheckSupport:MagInitialize=false(gle={err})");
                Err(msg)
            }
        }
    }

    pub(crate) fn apply(&mut self, maybe_matrix: Option<[f32; 25]>) -> Result<(), String> {
        match maybe_matrix {
            None => {
                if !self.mag_initialized {
                    self.last_diagnostic =
                        "Clear:MagSetFullscreenColorEffect=skipped(not_initialized)".to_string();
                    return Ok(());
                }
                let identity = identity_color_matrix();
                let effect_res = self.backend.mag_set_fullscreen_color_effect(&identity);
                self.backend.pump_messages();
                let uninit_res = self.backend.mag_uninitialize();
                self.backend.pump_messages();
                self.mag_initialized = false;
                self.last_diagnostic = format!(
                    "Clear:MagSetFullscreenColorEffect(identity)={} MagUninitialize={}",
                    fmt_mag_res(effect_res),
                    fmt_mag_res(uninit_res)
                );
                effect_res.map(|_| ()).map_err(|err| {
                    format!("MagSetFullscreenColorEffect(identity) falhou (erro Win32 {err})")
                })
            }
            Some(transform) => {
                let mut parts: Vec<String> = Vec::new();
                if !self.mag_initialized {
                    match self.backend.mag_initialize() {
                        Ok(gle) => {
                            parts.push(format!("MagInitialize=true(gle={gle})"));
                            self.backend.pump_messages();
                            self.mag_initialized = true;
                        }
                        Err(err) => {
                            parts.push(format!("MagInitialize=false(gle={err})"));
                            self.last_diagnostic = parts.join(" ");
                            return Err(format!("MagInitialize falhou (erro Win32 {err})"));
                        }
                    }
                } else {
                    parts.push("MagInitialize=already_init".to_string());
                }

                match self.backend.mag_set_fullscreen_color_effect(&transform) {
                    Ok(gle) => {
                        parts.push(format!("MagSetFullscreenColorEffect=true(gle={gle})"));
                        self.backend.pump_messages();
                        self.last_diagnostic = parts.join(" ");
                        Ok(())
                    }
                    Err(err) => {
                        parts.push(format!("MagSetFullscreenColorEffect=false(gle={err})"));
                        // Stale session (e.g. desktop switch / UAC): re-initialize once and retry.
                        let uninit_res = self.backend.mag_uninitialize();
                        parts.push(format!("retry:MagUninitialize={}", fmt_mag_res(uninit_res)));
                        self.backend.pump_messages();
                        self.mag_initialized = false;

                        match self.backend.mag_initialize() {
                            Ok(init_gle) => {
                                parts.push(format!("retry:MagInitialize=true(gle={init_gle})"));
                                self.backend.pump_messages();
                                self.mag_initialized = true;
                            }
                            Err(init_err) => {
                                parts.push(format!("retry:MagInitialize=false(gle={init_err})"));
                                self.last_diagnostic = parts.join(" ");
                                return Err(format!(
                                    "MagInitialize falhou após retry (erro Win32 {init_err})"
                                ));
                            }
                        }

                        match self.backend.mag_set_fullscreen_color_effect(&transform) {
                            Ok(retry_gle) => {
                                parts.push(format!(
                                    "retry:MagSetFullscreenColorEffect=true(gle={retry_gle})"
                                ));
                                self.backend.pump_messages();
                                self.last_diagnostic = parts.join(" ");
                                Ok(())
                            }
                            Err(retry_err) => {
                                parts.push(format!(
                                    "retry:MagSetFullscreenColorEffect=false(gle={retry_err})"
                                ));
                                self.last_diagnostic = parts.join(" ");
                                Err(format!(
                                    "MagSetFullscreenColorEffect falhou (erro Win32 {err}, retry {retry_err})"
                                ))
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(any(target_os = "windows", test))]
impl<'a, B: MagBackend> Drop for WindowsShaderSession<'a, B> {
    fn drop(&mut self) {
        if self.mag_initialized {
            let _ = self
                .backend
                .mag_set_fullscreen_color_effect(&identity_color_matrix());
            self.backend.pump_messages();
            let _ = self.backend.mag_uninitialize();
            self.mag_initialized = false;
        }
        if self.sta_owned {
            self.backend.co_uninitialize();
            self.sta_owned = false;
        }
    }
}

#[cfg(target_os = "windows")]
pub mod imp {
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::mpsc::{self, SyncSender};
    use std::sync::{Arc, Mutex, OnceLock};

    use windows::Win32::Foundation::{GetLastError, SetLastError, LPARAM, WIN32_ERROR, WPARAM};
    use windows::Win32::System::Com::{
        CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Magnification::{
        MagInitialize, MagSetFullscreenColorEffect, MagUninitialize, MAGCOLOREFFECT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, PeekMessageW, PostThreadMessageW, TranslateMessage, MSG,
        PM_REMOVE, WM_APP,
    };

    use super::{apply_grayscale_matrix_with, MagBackend, WindowsShaderSession};
    use crate::platform::ScreenShader;

    pub struct WindowsScreenShader;

    pub static WIN_SCREEN_SHADER: WindowsScreenShader = WindowsScreenShader;

    const WM_APP_SHADER_CMD: u32 = WM_APP + 11;

    struct WorkerReply {
        result: Result<(), String>,
        support_error: Option<String>,
        diagnostic: String,
    }

    enum ShaderCommand {
        CheckSupport(SyncSender<WorkerReply>),
        Apply(Option<[f32; 25]>, SyncSender<WorkerReply>),
    }

    struct ShaderControl {
        queue: Arc<Mutex<VecDeque<ShaderCommand>>>,
        thread_id: Arc<AtomicU32>,
    }

    #[derive(Default)]
    struct WorkerDiagState {
        support_error: Option<String>,
        diagnostic: Option<String>,
    }

    static SUPPORTED_CACHE: OnceLock<Mutex<Option<bool>>> = OnceLock::new();
    static LAST_WORKER_DIAG: OnceLock<Mutex<WorkerDiagState>> = OnceLock::new();
    static CONTROL: OnceLock<ShaderControl> = OnceLock::new();

    struct Win32MagBackend;

    impl MagBackend for Win32MagBackend {
        fn co_initialize_sta(&self) -> bool {
            let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            hr.is_ok()
        }

        fn co_uninitialize(&self) {
            unsafe {
                CoUninitialize();
            }
        }

        fn pump_messages(&self) {
            let mut msg = MSG::default();
            while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }

        fn mag_initialize(&self) -> Result<u32, u32> {
            unsafe { SetLastError(WIN32_ERROR(0)) };
            let ok = unsafe { MagInitialize().as_bool() };
            let gle = unsafe { GetLastError().0 };
            if ok { Ok(gle) } else { Err(gle) }
        }

        fn mag_uninitialize(&self) -> Result<u32, u32> {
            unsafe { SetLastError(WIN32_ERROR(0)) };
            let ok = unsafe { MagUninitialize().as_bool() };
            let gle = unsafe { GetLastError().0 };
            if ok { Ok(gle) } else { Err(gle) }
        }

        fn mag_set_fullscreen_color_effect(&self, matrix: &[f32; 25]) -> Result<u32, u32> {
            let effect = MAGCOLOREFFECT { transform: *matrix };
            unsafe { SetLastError(WIN32_ERROR(0)) };
            let ok = unsafe { MagSetFullscreenColorEffect(&effect).as_bool() };
            let gle = unsafe { GetLastError().0 };
            if ok { Ok(gle) } else { Err(gle) }
        }
    }

    fn drain_commands(
        queue: &Mutex<VecDeque<ShaderCommand>>,
        session: &mut WindowsShaderSession<'_, Win32MagBackend>,
    ) {
        loop {
            let cmd = {
                let Ok(mut q) = queue.lock() else { return };
                q.pop_front()
            };
            let Some(cmd) = cmd else { break };
            match cmd {
                ShaderCommand::CheckSupport(reply) => {
                    let result = session.check_support();
                    let _ = reply.send(WorkerReply {
                        result,
                        support_error: session.last_support_error().map(str::to_string),
                        diagnostic: session.last_diagnostic().to_string(),
                    });
                }
                ShaderCommand::Apply(maybe_matrix, reply) => {
                    let result = session.apply(maybe_matrix);
                    let _ = reply.send(WorkerReply {
                        result,
                        support_error: session.last_support_error().map(str::to_string),
                        diagnostic: session.last_diagnostic().to_string(),
                    });
                }
            }
        }
    }

    fn worker_control() -> &'static ShaderControl {
        CONTROL.get_or_init(|| {
            let queue = Arc::new(Mutex::new(VecDeque::new()));
            let thread_id = Arc::new(AtomicU32::new(0));
            let q = Arc::clone(&queue);
            let tid_ref = Arc::clone(&thread_id);
            let (ready_tx, ready_rx) = mpsc::sync_channel::<()>(1);

            std::thread::Builder::new()
                .name("chronos-win-shader".to_string())
                .spawn(move || {
                    let mut session = WindowsShaderSession::new(&Win32MagBackend);
                    // Force Win32 message queue creation before publishing thread ID.
                    let mut msg = MSG::default();
                    unsafe {
                        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE);
                    }
                    tid_ref.store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);
                    let _ = ready_tx.send(());

                    loop {
                        drain_commands(&q, &mut session);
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
                })
                .expect("failed spawning chronos-win-shader thread");

            let _ = ready_rx.recv();
            ShaderControl { queue, thread_id }
        })
    }

    fn record_worker_diag(support_error: Option<String>, diagnostic: Option<String>) {
        let state = LAST_WORKER_DIAG.get_or_init(|| Mutex::new(WorkerDiagState::default()));
        if let Ok(mut guard) = state.lock() {
            guard.support_error = support_error;
            if diagnostic.is_some() {
                guard.diagnostic = diagnostic;
            }
        }
    }

    fn dispatch_command<F>(make_cmd: F) -> Result<(), String>
    where
        F: FnOnce(SyncSender<WorkerReply>) -> ShaderCommand,
    {
        let ctrl = worker_control();
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        {
            let mut q = ctrl
                .queue
                .lock()
                .map_err(|_| "fila shader Windows corrompida".to_string())?;
            q.push_back(make_cmd(reply_tx));
        }
        let tid = ctrl.thread_id.load(Ordering::SeqCst);
        if tid == 0 {
            let err = "thread shader Windows sem identificador".to_string();
            record_worker_diag(Some(err.clone()), Some(err.clone()));
            return Err(err);
        }
        if let Err(e) = unsafe { PostThreadMessageW(tid, WM_APP_SHADER_CMD, WPARAM(0), LPARAM(0)) }
        {
            let err = format!("PostThreadMessageW shader Windows falhou: {e}");
            record_worker_diag(Some(err.clone()), Some(err.clone()));
            return Err(err);
        }
        match reply_rx.recv() {
            Ok(reply) => {
                record_worker_diag(reply.support_error, Some(reply.diagnostic));
                reply.result
            }
            Err(e) => {
                let err = format!("resposta shader Windows falhou: {e}");
                record_worker_diag(Some(err.clone()), Some(err.clone()));
                Err(err)
            }
        }
    }

    impl ScreenShader for WindowsScreenShader {
        fn is_supported(&self) -> bool {
            let cache = SUPPORTED_CACHE.get_or_init(|| Mutex::new(None));
            if let Ok(guard) = cache.lock() {
                if let Some(true) = *guard {
                    return true;
                }
            }
            match dispatch_command(ShaderCommand::CheckSupport) {
                Ok(()) => {
                    if let Ok(mut guard) = cache.lock() {
                        *guard = Some(true);
                    }
                    true
                }
                Err(e) => {
                    record_worker_diag(Some(e.clone()), self.last_worker_diagnostic());
                    crate::grayscale::log_grayscale_error(&e);
                    false
                }
            }
        }

        fn set_grayscale(&self, intensity: f64) -> Result<(), String> {
            apply_grayscale_matrix_with(intensity, |maybe_matrix| {
                dispatch_command(|reply_tx| ShaderCommand::Apply(maybe_matrix, reply_tx))
            })
        }

        fn clear(&self) -> Result<(), String> {
            self.set_grayscale(0.0)
        }

        fn last_support_error(&self) -> Option<String> {
            LAST_WORKER_DIAG
                .get()
                .and_then(|m| m.lock().ok())
                .and_then(|g| g.support_error.clone())
        }

        fn last_worker_diagnostic(&self) -> Option<String> {
            LAST_WORKER_DIAG
                .get()
                .and_then(|m| m.lock().ok())
                .and_then(|g| g.diagnostic.clone())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-5, "expected {b}, got {a}");
    }

    #[test]
    fn intensity_zero_and_nan_produce_identity_matrix() {
        let expected_identity = [
            1.0, 0.0, 0.0, 0.0, 0.0,
            0.0, 1.0, 0.0, 0.0, 0.0,
            0.0, 0.0, 1.0, 0.0, 0.0,
            0.0, 0.0, 0.0, 1.0, 0.0,
            0.0, 0.0, 0.0, 0.0, 1.0,
        ];
        assert_eq!(identity_color_matrix(), expected_identity);
        assert_eq!(build_grayscale_color_matrix(0.0), expected_identity);
        assert_eq!(build_grayscale_color_matrix(-0.5), expected_identity);
        assert_eq!(build_grayscale_color_matrix(f64::NAN), expected_identity);
    }

    #[test]
    fn intensity_one_produces_rec709_luminance_matrix() {
        let m = build_grayscale_color_matrix(1.0);
        assert_eq!(build_grayscale_color_matrix(1.8), m);
        for c in 0..3 {
            assert_close(m[0 * 5 + c], LUMA_R);
            assert_close(m[1 * 5 + c], LUMA_G);
            assert_close(m[2 * 5 + c], LUMA_B);
        }
        assert_close(m[3 * 5 + 3], 1.0);
        assert_close(m[4 * 5 + 4], 1.0);
    }

    #[test]
    fn half_intensity_interpolates_smoothly_and_preserves_white() {
        let m = build_grayscale_color_matrix(0.5);
        // White (1, 1, 1) -> remains (1, 1, 1) at any intensity
        for c in 0..3 {
            let out = m[0 * 5 + c] + m[1 * 5 + c] + m[2 * 5 + c];
            assert_close(out, 1.0);
        }
        // Pure red (1, 0, 0) at 50% -> R = 0.5 + 0.5*0.2126 = 0.6063, G = B = 0.5*0.2126 = 0.1063
        assert_close(m[0], 0.5 + 0.5 * LUMA_R);
        assert_close(m[1], 0.5 * LUMA_R);
        assert_close(m[2], 0.5 * LUMA_R);
    }

    #[test]
    fn apply_helper_clears_near_zero_and_applies_nonzero() {
        let mut calls: Vec<Option<[f32; 25]>> = Vec::new();
        apply_grayscale_matrix_with(0.0, |m| {
            calls.push(m);
            Ok(())
        })
        .unwrap();
        apply_grayscale_matrix_with(0.0005, |m| {
            calls.push(m);
            Ok(())
        })
        .unwrap();
        apply_grayscale_matrix_with(0.6, |m| {
            calls.push(m);
            Ok(())
        })
        .unwrap();

        assert!(calls[0].is_none());
        assert!(calls[1].is_none());
        let mat = calls[2].expect("expected matrix for 0.6");
        assert_close(mat[0], 0.4 + 0.6 * LUMA_R);
    }

    #[derive(Default)]
    struct MockMagState {
        sta_initialized: bool,
        sta_uninitialized: bool,
        pump_count: usize,
        mag_initialized: bool,
        mag_init_count: usize,
        mag_uninit_count: usize,
        applied_matrices: Vec<[f32; 25]>,
        fail_mag_init: Option<u32>,
        fail_first_set: bool,
        fail_all_sets: bool,
    }

    struct MockMagBackend {
        state: std::sync::Mutex<MockMagState>,
    }

    impl MockMagBackend {
        fn new(fail_first_set: bool, fail_all_sets: bool) -> Self {
            Self {
                state: std::sync::Mutex::new(MockMagState {
                    fail_first_set,
                    fail_all_sets,
                    ..Default::default()
                }),
            }
        }
    }

    impl MagBackend for MockMagBackend {
        fn co_initialize_sta(&self) -> bool {
            let mut s = self.state.lock().unwrap();
            s.sta_initialized = true;
            true
        }
        fn co_uninitialize(&self) {
            let mut s = self.state.lock().unwrap();
            s.sta_uninitialized = true;
        }
        fn pump_messages(&self) {
            let mut s = self.state.lock().unwrap();
            assert!(s.sta_initialized, "Win32 messages must be pumped on STA thread");
            s.pump_count += 1;
        }
        fn mag_initialize(&self) -> Result<u32, u32> {
            let mut s = self.state.lock().unwrap();
            assert!(s.sta_initialized, "MagInitialize requires STA thread");
            if let Some(err) = s.fail_mag_init {
                return Err(err);
            }
            s.mag_initialized = true;
            s.mag_init_count += 1;
            Ok(0)
        }
        fn mag_uninitialize(&self) -> Result<u32, u32> {
            let mut s = self.state.lock().unwrap();
            s.mag_initialized = false;
            s.mag_uninit_count += 1;
            Ok(0)
        }
        fn mag_set_fullscreen_color_effect(&self, matrix: &[f32; 25]) -> Result<u32, u32> {
            let mut s = self.state.lock().unwrap();
            assert!(s.sta_initialized && s.mag_initialized);
            if s.fail_all_sets {
                return Err(5);
            }
            if s.fail_first_set {
                s.fail_first_set = false;
                return Err(87);
            }
            s.applied_matrices.push(*matrix);
            Ok(0)
        }
    }

    #[test]
    fn gray_w1_windows_shader_worker_initializes_sta_pumps_messages_and_retries_stale_session() {
        let backend = MockMagBackend::new(true, false);
        let mut session = WindowsShaderSession::new(&backend);
        assert!(backend.state.lock().unwrap().sta_initialized);

        // CheckSupport verifies MagInitialize and pumps messages without leaving active effect
        assert!(session.check_support().is_ok());
        assert!(backend.state.lock().unwrap().pump_count >= 1);

        // Apply gray -> first MagSetFullscreenColorEffect fails (stale), re-initializes and succeeds
        let gray = build_grayscale_color_matrix(1.0);
        session.apply(Some(gray)).unwrap();
        {
            let st = backend.state.lock().unwrap();
            assert_eq!(st.applied_matrices, vec![gray]);
            assert!(st.mag_init_count >= 2);
            assert!(st.pump_count >= 3);
        }

        // Clear -> applies identity matrix and uninitializes
        session.apply(None).unwrap();
        {
            let st = backend.state.lock().unwrap();
            assert_eq!(st.applied_matrices.last(), Some(&identity_color_matrix()));
            assert!(!st.mag_initialized);
        }

        drop(session);
        assert!(backend.state.lock().unwrap().sta_uninitialized);

        // Persistent error propagates Win32 error code
        let failing_backend = MockMagBackend::new(false, true);
        let mut failing_session = WindowsShaderSession::new(&failing_backend);
        let err = failing_session.apply(Some(gray)).unwrap_err();
        assert!(err.contains("Win32 5"), "expected Win32 error in {err}");
    }

    #[test]
    fn gray_w1_r2_windows_worker_records_mag_returns_and_get_last_error() {
        let backend = MockMagBackend::new(true, false);
        let mut session = WindowsShaderSession::new(&backend);

        session.check_support().unwrap();
        assert!(session.last_support_error().is_none());
        assert!(session.last_diagnostic().contains("MagInitialize=true(gle=0)"));

        let gray = build_grayscale_color_matrix(1.0);
        session.apply(Some(gray)).unwrap();
        let diag = session.last_diagnostic();
        assert!(diag.contains("MagInitialize=true(gle=0)"), "got: {diag}");
        assert!(diag.contains("MagSetFullscreenColorEffect=false(gle=87)"), "got: {diag}");
        assert!(diag.contains("retry:MagSetFullscreenColorEffect=true(gle=0)"), "got: {diag}");

        let failing_backend = MockMagBackend::new(false, true);
        let mut failing_session = WindowsShaderSession::new(&failing_backend);
        let _ = failing_session.apply(Some(gray));
        let fail_diag = failing_session.last_diagnostic();
        assert!(fail_diag.contains("MagSetFullscreenColorEffect=false(gle=5)"), "got: {fail_diag}");

        let init_fail_backend = MockMagBackend::new(false, false);
        init_fail_backend.state.lock().unwrap().fail_mag_init = Some(1400);
        let mut init_fail_session = WindowsShaderSession::new(&init_fail_backend);
        assert!(init_fail_session.check_support().is_err());
        assert_eq!(
            init_fail_session.last_support_error(),
            Some("MagInitialize falhou (erro Win32 1400)")
        );
        assert!(init_fail_session.last_diagnostic().contains("MagInitialize=false(gle=1400)"));
    }
}
