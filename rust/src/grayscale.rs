//! Grayscale (tons de cinza): manual or scheduled ("hora de desacelerar") across
//! browser (`FocusFilters.global_grayscale`), whole system (Hyprland screen shader), or both.

use std::sync::atomic::{AtomicI32, Ordering};

use crate::db;
use crate::platform::ScreenShader;

pub const CONFIG_KEY: &str = "grayscale_config";
pub const DAY_MINUTES: u16 = 24 * 60;
pub const DEFAULT_SCHEDULE_HOUR: u8 = 22;
pub const DEFAULT_SCHEDULE_MINUTE: u8 = 0;
pub const DEFAULT_TRANSITION_MINUTES: u16 = 60;
pub const DEFAULT_END_HOUR: u8 = 6;
pub const DEFAULT_END_MINUTE: u8 = 0;
pub const MAX_TRANSITION_MINUTES: u16 = 240;

static LAST_APPLIED_SYSTEM_PCT: AtomicI32 = AtomicI32::new(-1);
static APPLY_LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrayscaleMode {
    #[default]
    Off,
    Manual,
    #[serde(alias = "agendado")]
    Scheduled,
}

impl GrayscaleMode {
    pub fn as_str(self) -> &'static str {
        match self {
            GrayscaleMode::Off => "off",
            GrayscaleMode::Manual => "manual",
            GrayscaleMode::Scheduled => "scheduled",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "manual" => GrayscaleMode::Manual,
            "scheduled" | "agendado" => GrayscaleMode::Scheduled,
            _ => GrayscaleMode::Off,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrayscaleScope {
    #[default]
    Browser,
    #[serde(alias = "both", alias = "ambos")]
    System,
}

impl GrayscaleScope {
    pub fn as_str(self) -> &'static str {
        match self {
            GrayscaleScope::Browser => "browser",
            GrayscaleScope::System => "system",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "system" | "pc" | "both" | "ambos" => GrayscaleScope::System,
            _ => GrayscaleScope::Browser,
        }
    }

    pub fn includes_browser(self) -> bool {
        // "Navegador | PC inteiro" (o PC inteiro já cobre o navegador).
        matches!(self, GrayscaleScope::Browser | GrayscaleScope::System)
    }

    pub fn includes_system(self) -> bool {
        matches!(self, GrayscaleScope::System)
    }
}

fn default_schedule_hour() -> u8 {
    DEFAULT_SCHEDULE_HOUR
}
fn default_schedule_minute() -> u8 {
    DEFAULT_SCHEDULE_MINUTE
}
fn default_transition_minutes() -> u16 {
    DEFAULT_TRANSITION_MINUTES
}
fn default_end_hour() -> u8 {
    DEFAULT_END_HOUR
}
fn default_end_minute() -> u8 {
    DEFAULT_END_MINUTE
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GrayscaleConfig {
    #[serde(default)]
    pub mode: GrayscaleMode,
    #[serde(default)]
    pub scope: GrayscaleScope,
    #[serde(default = "default_schedule_hour")]
    pub schedule_hour: u8,
    #[serde(default = "default_schedule_minute")]
    pub schedule_minute: u8,
    #[serde(default = "default_transition_minutes")]
    pub transition_minutes: u16,
    #[serde(default = "default_end_hour")]
    pub end_hour: u8,
    #[serde(default = "default_end_minute")]
    pub end_minute: u8,
}

impl Default for GrayscaleConfig {
    fn default() -> Self {
        Self {
            mode: GrayscaleMode::Off,
            scope: GrayscaleScope::Browser,
            schedule_hour: DEFAULT_SCHEDULE_HOUR,
            schedule_minute: DEFAULT_SCHEDULE_MINUTE,
            transition_minutes: DEFAULT_TRANSITION_MINUTES,
            end_hour: DEFAULT_END_HOUR,
            end_minute: DEFAULT_END_MINUTE,
        }
    }
}

impl GrayscaleConfig {
    pub fn normalized(&self) -> Self {
        Self {
            mode: self.mode,
            scope: self.scope,
            schedule_hour: self.schedule_hour.min(23),
            schedule_minute: self.schedule_minute.min(59),
            transition_minutes: self.transition_minutes.min(MAX_TRANSITION_MINUTES),
            end_hour: self.end_hour.min(23),
            end_minute: self.end_minute.min(59),
        }
    }

    pub fn schedule_minutes(&self) -> u16 {
        (self.schedule_hour.min(23) as u16) * 60 + (self.schedule_minute.min(59) as u16)
    }

    pub fn end_minutes(&self) -> u16 {
        (self.end_hour.min(23) as u16) * 60 + (self.end_minute.min(59) as u16)
    }
}

/// Computes grayscale intensity in `0.0..=1.0` at `now_minutes` (`0..1440` from midnight).
///
/// In `Scheduled` mode:
/// - During `[schedule - transition, schedule)` (wrapping across midnight), intensity ramps linearly
///   from `0.0` at `schedule - transition` up to `1.0` at `schedule`.
/// - During `[schedule, end)` (wrapping across midnight, e.g. `22:00..06:00`), intensity is `1.0`.
/// - Outside those intervals, intensity is `0.0`.
pub fn intensity_at_minutes(cfg: &GrayscaleConfig, now_minutes: u16) -> f64 {
    let cfg = cfg.normalized();
    match cfg.mode {
        GrayscaleMode::Off => 0.0,
        GrayscaleMode::Manual => 1.0,
        GrayscaleMode::Scheduled => {
            let now = now_minutes % DAY_MINUTES;
            let target = cfg.schedule_minutes();
            let end = cfg.end_minutes();
            let plateau_len = (end + DAY_MINUTES - target) % DAY_MINUTES;
            if plateau_len > 0 && ((now + DAY_MINUTES - target) % DAY_MINUTES) < plateau_len {
                return 1.0;
            }
            if cfg.transition_minutes > 0 {
                let until_target = (target + DAY_MINUTES - now) % DAY_MINUTES;
                if until_target > 0 && until_target <= cfg.transition_minutes {
                    return (cfg.transition_minutes - until_target) as f64
                        / cfg.transition_minutes as f64;
                }
            }
            0.0
        }
    }
}

pub fn intensity_at_hm(cfg: &GrayscaleConfig, hour: u8, minute: u8) -> f64 {
    let mins = (hour.min(23) as u16) * 60 + (minute.min(59) as u16);
    intensity_at_minutes(cfg, mins)
}

pub fn system_intensity_at_minutes(cfg: &GrayscaleConfig, now_minutes: u16) -> f64 {
    if cfg.scope.includes_system() {
        intensity_at_minutes(cfg, now_minutes)
    } else {
        0.0
    }
}

/// Effective whole-screen shader intensity (`0.0..=1.0`) for `cfg` at `now_minutes`.
///
/// - `GrayscaleScope::System`: applies `intensity` regardless of focused window.
/// - `GrayscaleScope::Browser`: returns `intensity` only when the focused window is a browser
///   whose extension recently (`<= 10 s`) reported an internal/uninjectable active tab (`chrome:`,
///   `edge:`, `about:`, stores, etc.); otherwise returns `0.0` (extension CSS handles normal
///   sites, and non-browser apps or extensionless browsers stay in color).
pub fn effective_system_intensity_with(
    cfg: &GrayscaleConfig,
    now_minutes: u16,
    active_window: Option<&crate::detector::ActiveWindowDetails>,
    _extension_reports: &[(String, String, i64)],
    internal_tab_reports: &[(String, bool, i64)],
) -> f64 {
    let base = intensity_at_minutes(cfg, now_minutes);
    if base <= 0.001 {
        return 0.0;
    }
    match cfg.scope {
        GrayscaleScope::System => base,
        GrayscaleScope::Browser => {
            let Some(active) = active_window else {
                return 0.0;
            };
            let Some(family) = crate::engine::browser_family_for_window(active) else {
                return 0.0;
            };
            let internal_focused = internal_tab_reports.iter().any(|(browser, is_internal, age_ms)| {
                *is_internal
                    && browser.trim().eq_ignore_ascii_case(family)
                    && *age_ms >= -5_000
                    && *age_ms <= crate::local_api::INTERNAL_TAB_MAX_AGE_MS
            });
            if internal_focused { base } else { 0.0 }
        }
    }
}

pub fn browser_active_at_minutes(cfg: &GrayscaleConfig, now_minutes: u16) -> bool {
    cfg.scope.includes_browser() && intensity_at_minutes(cfg, now_minutes) > 0.0
}

fn plateau_len(cfg: &GrayscaleConfig) -> u16 {
    (cfg.end_minutes() + DAY_MINUTES - cfg.schedule_minutes()) % DAY_MINUTES
}

/// Position of `schedule_minutes` after `end_minutes` in `1..=1440` (`1440` when equal = 0 plateau).
/// Smaller means earlier start (longer plateau until `end`); larger means later start (shorter plateau).
fn schedule_pos_after_end(cfg: &GrayscaleConfig) -> u16 {
    let diff = (cfg.schedule_minutes() + DAY_MINUTES - cfg.end_minutes()) % DAY_MINUTES;
    if diff == 0 { DAY_MINUTES } else { diff }
}

/// Enforces Anti-Burla rules: while active, changes can only tighten restrictions
/// (turn on, widen scope, move wind-down earlier, increase transition).
/// Turning off, narrowing scope, or delaying wind-down is refused.
pub fn validate_anti_cheat(
    current: &GrayscaleConfig,
    next: &GrayscaleConfig,
    anti_cheat_active: bool,
) -> Result<(), String> {
    if !anti_cheat_active {
        return Ok(());
    }
    let cur = current.normalized();
    let nxt = next.normalized();

    if cur.mode != GrayscaleMode::Off && nxt.mode == GrayscaleMode::Off {
        return Err(
            "Modo Anti-Burla está ativo! Não é possível desligar os tons de cinza.".to_string(),
        );
    }
    if cur.mode == GrayscaleMode::Manual && nxt.mode == GrayscaleMode::Scheduled {
        return Err(
            "Modo Anti-Burla está ativo! Não é possível trocar de modo manual para agendado."
                .to_string(),
        );
    }
    if cur.mode != GrayscaleMode::Off && nxt.mode != GrayscaleMode::Off {
        if cur.scope == GrayscaleScope::System && nxt.scope == GrayscaleScope::Browser {
            return Err(
                "Modo Anti-Burla está ativo! Não é possível reduzir o alcance dos tons de cinza."
                    .to_string(),
            );
        }
    }
    if cur.mode == GrayscaleMode::Scheduled && nxt.mode == GrayscaleMode::Scheduled {
        if schedule_pos_after_end(&nxt) > schedule_pos_after_end(&cur) {
            return Err(
                "Modo Anti-Burla está ativo! Não é possível atrasar o horário da hora de desacelerar."
                    .to_string(),
            );
        }
        if nxt.transition_minutes < cur.transition_minutes {
            return Err(
                "Modo Anti-Burla está ativo! Não é possível reduzir a duração da transição."
                    .to_string(),
            );
        }
        if nxt.end_minutes() != cur.end_minutes() && plateau_len(&nxt) < plateau_len(&cur) {
            return Err(
                "Modo Anti-Burla está ativo! Não é possível encurtar o período dos tons de cinza."
                    .to_string(),
            );
        }
    }
    Ok(())
}

pub fn get_config() -> GrayscaleConfig {
    let raw = db::try_get_conn().and_then(|_| db::get_config(CONFIG_KEY));
    match raw {
        Some(s) => serde_json::from_str::<GrayscaleConfig>(&s)
            .unwrap_or_default()
            .normalized(),
        None => GrayscaleConfig::default(),
    }
}

pub fn set_config(cfg: &GrayscaleConfig) -> bool {
    let normalized = cfg.normalized();
    let json = serde_json::to_string(&normalized).unwrap_or_default();
    let ok = db::set_config(CONFIG_KEY, &json).is_ok();
    if ok {
        let _ = db::bump_state_revision();
    }
    ok
}

fn sync_browser_filter_at(prev: &GrayscaleConfig, next: &GrayscaleConfig, now_minutes: u16) {
    let desired = browser_active_at_minutes(next, now_minutes);
    let was_browser = prev.mode != GrayscaleMode::Off && prev.scope.includes_browser();
    if next.mode == GrayscaleMode::Off && !was_browser {
        return;
    }
    let mut filters = db::get_focus_filters();
    if filters.global_grayscale != desired {
        filters.global_grayscale = desired;
        let _ = db::set_focus_filters(&filters);
    }
}

/// Validates against Anti-Burla, saves the grayscale config, and syncs browser `global_grayscale`.
pub fn set_config_checked(
    cfg: &GrayscaleConfig,
    anti_cheat_active: bool,
) -> Result<GrayscaleConfig, String> {
    let current = get_config();
    let normalized = cfg.normalized();
    validate_anti_cheat(&current, &normalized, anti_cheat_active)?;
    if !set_config(&normalized) {
        return Err("Falha ao salvar configuração de tons de cinza.".to_string());
    }
    let now_m = local_minutes_now();
    sync_browser_filter_at(&current, &normalized, now_m);
    Ok(normalized)
}

/// Returns `true` when grayscale currently requires the browser `global_grayscale` filter ON.
pub fn is_browser_enforced_now() -> bool {
    let cfg = get_config();
    browser_active_at_minutes(&cfg, local_minutes_now())
}

/// Called when `FocusFilters.global_grayscale` is turned off directly (without Anti-Burla)
/// so the daemon does not turn it back on in the next tick.
pub fn on_browser_filter_disabled() {
    let current = get_config();
    if current.mode == GrayscaleMode::Off || !current.scope.includes_browser() {
        return;
    }
    if !browser_active_at_minutes(&current, local_minutes_now()) {
        return;
    }
    let mut updated = current.clone();
    match current.scope {
        GrayscaleScope::Browser => updated.mode = GrayscaleMode::Off,
        GrayscaleScope::System => updated.mode = GrayscaleMode::Off,
    }
    let _ = set_config(&updated);
}

/// Called when `FocusFilters.global_grayscale` is turned on directly (e.g. from the pill
/// or local API) so unified grayscale config stays in sync.
pub fn on_browser_filter_enabled() {
    let current = get_config();
    if browser_active_at_minutes(&current, local_minutes_now()) {
        return;
    }
    let mut updated = current.clone();
    updated.mode = GrayscaleMode::Manual;
    let _ = set_config(&updated);
}

pub fn local_minutes_now() -> u16 {
    let info = crate::locked_tz::local_time_info_at(crate::trusted_time::now_secs());
    (info.cur_h.clamp(0, 23) as u16) * 60 + (info.cur_m.clamp(0, 59) as u16)
}

pub const GRAYSCALE_LOG_MAX_BYTES: u64 = 256 * 1024;

static DIAG_LOG: parking_lot::Mutex<GrayscaleLogWriter> =
    parking_lot::Mutex::new(GrayscaleLogWriter::new(GRAYSCALE_LOG_MAX_BYTES));

pub(crate) struct GrayscaleLogWriter {
    max_bytes: u64,
    last_path: Option<std::path::PathBuf>,
    last_payload: Option<String>,
}

impl GrayscaleLogWriter {
    pub(crate) const fn new(max_bytes: u64) -> Self {
        Self {
            max_bytes,
            last_path: None,
            last_payload: None,
        }
    }

    /// Appends `<timestamp> <payload>\n` to `path` only when the payload differs from the
    /// previous entry written to the same path, rotating `path` to `<path>.1` at `max_bytes`.
    pub(crate) fn write_change_to(
        &mut self,
        path: &std::path::Path,
        timestamp: &str,
        payload: &str,
    ) -> bool {
        use std::io::Write;
        if self.last_path.as_deref() == Some(path)
            && self.last_payload.as_deref() == Some(payload)
        {
            return false;
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let line = format!("{timestamp} {payload}\n");
        let line_len = line.len() as u64;
        if let Ok(meta) = std::fs::metadata(path) {
            if meta.len() >= self.max_bytes || meta.len().saturating_add(line_len) > self.max_bytes {
                let mut rotated_os = path.as_os_str().to_os_string();
                rotated_os.push(".1");
                let rotated = std::path::PathBuf::from(rotated_os);
                let _ = std::fs::remove_file(&rotated);
                let _ = std::fs::rename(path, &rotated);
            }
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = f.write_all(line.as_bytes());
        }
        self.last_path = Some(path.to_path_buf());
        self.last_payload = Some(payload.to_string());
        true
    }
}

#[cfg(test)]
pub(crate) fn reset_diag_log_for_test() {
    let mut guard = DIAG_LOG.lock();
    guard.last_path = None;
    guard.last_payload = None;
}

pub(crate) fn format_diag_timestamp() -> String {
    crate::locked_tz::format_local(crate::trusted_time::now_secs(), "%Y-%m-%d %H:%M:%S")
}

struct ShaderApplyDetail {
    intensity: f64,
    called: &'static str,
    result: Result<(), String>,
}

fn apply_system_shader_with_detail(
    cfg: &GrayscaleConfig,
    now_minutes: u16,
    force_clear_if_scheduled: bool,
    force_reapply_active: bool,
    active_window: Option<&crate::detector::ActiveWindowDetails>,
    extension_reports: &[(String, String, i64)],
    internal_tab_reports: &[(String, bool, i64)],
    shader: &dyn ScreenShader,
) -> ShaderApplyDetail {
    let intensity = effective_system_intensity_with(
        cfg,
        now_minutes,
        active_window,
        extension_reports,
        internal_tab_reports,
    );
    if intensity > 0.001 {
        let pct = (intensity * 100.0).round().clamp(1.0, 100.0) as i32;
        let prev = LAST_APPLIED_SYSTEM_PCT.load(Ordering::SeqCst);
        if force_reapply_active || pct != prev {
            let res = shader.set_grayscale(intensity);
            if res.is_ok() {
                LAST_APPLIED_SYSTEM_PCT.store(pct, Ordering::SeqCst);
            }
            ShaderApplyDetail {
                intensity,
                called: "set_grayscale",
                result: res,
            }
        } else {
            ShaderApplyDetail {
                intensity,
                called: "none(unchanged)",
                result: Ok(()),
            }
        }
    } else {
        let prev = LAST_APPLIED_SYSTEM_PCT.load(Ordering::SeqCst);
        let should_clear =
            prev > 0 || (force_clear_if_scheduled && cfg.mode != GrayscaleMode::Off);
        if should_clear {
            let res = shader.clear();
            if res.is_ok() {
                LAST_APPLIED_SYSTEM_PCT.store(0, Ordering::SeqCst);
            }
            ShaderApplyDetail {
                intensity,
                called: "clear",
                result: res,
            }
        } else {
            ShaderApplyDetail {
                intensity,
                called: "none(already_clear)",
                result: Ok(()),
            }
        }
    }
}

/// Applies system screen shader for `cfg` at `now_minutes` via `shader`.
/// Avoids clearing an unrelated user shader when Chronos grayscale has not been active,
/// while re-applying when active (if `force_reapply_active` or intensity changed) and
/// clearing when transitioning back to 0%.
#[cfg(test)]
fn apply_system_shader_with(
    cfg: &GrayscaleConfig,
    now_minutes: u16,
    force_clear_if_scheduled: bool,
    force_reapply_active: bool,
    active_window: Option<&crate::detector::ActiveWindowDetails>,
    extension_reports: &[(String, String, i64)],
    internal_tab_reports: &[(String, bool, i64)],
    shader: &dyn ScreenShader,
) -> Result<(), String> {
    if !shader.is_supported() {
        return Ok(());
    }
    apply_system_shader_with_detail(
        cfg,
        now_minutes,
        force_clear_if_scheduled,
        force_reapply_active,
        active_window,
        extension_reports,
        internal_tab_reports,
        shader,
    )
    .result
}

pub fn grayscale_log_path() -> std::path::PathBuf {
    crate::profile::data_dir().join("grayscale.log")
}

pub(crate) fn log_grayscale_error_to(path: &std::path::Path, msg: &str) {
    let ts = format_diag_timestamp();
    let payload = format!("chronos grayscale: {msg}");
    DIAG_LOG.lock().write_change_to(path, &ts, &payload);
}

pub fn log_grayscale_error(msg: &str) {
    eprintln!("chronos grayscale: {msg}");
    log_grayscale_error_to(&grayscale_log_path(), msg);
}

fn format_diag_payload(
    origin: &str,
    cfg: &GrayscaleConfig,
    intensity: f64,
    supported: bool,
    support_err: Option<String>,
    called: &str,
    result_str: &str,
    worker_diag: Option<String>,
) -> String {
    let sup_err = support_err
        .map(|s| s.replace('\n', " "))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "none".to_string());
    let worker = worker_diag
        .map(|s| s.replace('\n', " "))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "none".to_string());
    format!(
        "origin={origin} mode={} scope={} intensity={intensity:.3} supported={supported} support_err={sup_err} called={called} result={result_str} worker={worker}",
        cfg.mode.as_str(),
        cfg.scope.as_str(),
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_system_shader_and_log_with_origin(
    origin: &str,
    cfg: &GrayscaleConfig,
    now_minutes: u16,
    force_clear_if_scheduled: bool,
    force_reapply_active: bool,
    active_window: Option<&crate::detector::ActiveWindowDetails>,
    internal_tab_reports: &[(String, bool, i64)],
    shader: &dyn ScreenShader,
    log_path: &std::path::Path,
) -> Result<(), String> {
    let supported = shader.is_supported();
    if !supported {
        let intensity = effective_system_intensity_with(
            cfg,
            now_minutes,
            active_window,
            &[],
            internal_tab_reports,
        );
        let payload = format_diag_payload(
            origin,
            cfg,
            intensity,
            false,
            shader.last_support_error(),
            "none",
            "early_exit(unsupported)",
            shader.last_worker_diagnostic(),
        );
        let ts = format_diag_timestamp();
        DIAG_LOG.lock().write_change_to(log_path, &ts, &payload);
        return Ok(());
    }

    let detail = apply_system_shader_with_detail(
        cfg,
        now_minutes,
        force_clear_if_scheduled,
        force_reapply_active,
        active_window,
        &[],
        internal_tab_reports,
        shader,
    );
    let result_str = match &detail.result {
        Ok(()) => "Ok".to_string(),
        Err(e) => format!("Err({})", e.replace('\n', " ")),
    };
    let payload = format_diag_payload(
        origin,
        cfg,
        detail.intensity,
        true,
        shader.last_support_error(),
        detail.called,
        &result_str,
        shader.last_worker_diagnostic(),
    );
    let ts = format_diag_timestamp();
    DIAG_LOG.lock().write_change_to(log_path, &ts, &payload);
    if let Err(ref e) = detail.result {
        eprintln!("chronos grayscale: {e}");
    }
    detail.result
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_system_shader_and_log(
    cfg: &GrayscaleConfig,
    now_minutes: u16,
    force_clear_if_scheduled: bool,
    force_reapply_active: bool,
    active_window: Option<&crate::detector::ActiveWindowDetails>,
    internal_tab_reports: &[(String, bool, i64)],
    shader: &dyn ScreenShader,
    log_path: &std::path::Path,
) -> Result<(), String> {
    apply_system_shader_and_log_with_origin(
        "tick",
        cfg,
        now_minutes,
        force_clear_if_scheduled,
        force_reapply_active,
        active_window,
        internal_tab_reports,
        shader,
        log_path,
    )
}

/// Returns `true` when grayscale needs sub-minute polling: while a system shader is applied or
/// while an extension reports an active internal tab (`Browser` scope may need to follow focus).
pub fn needs_fast_grayscale_tick() -> bool {
    LAST_APPLIED_SYSTEM_PCT.load(Ordering::SeqCst) > 0
        || crate::local_api::has_fresh_internal_tab_report()
}

/// Applies grayscale immediately with explicit origin (`"api"` or `"tick"`).
pub fn apply_current_from(origin: &str, force: bool) {
    apply_current_with_origin(origin, force, force);
}

/// Daemon tick: syncs browser filter when active/scheduled and applies/re-applies system shader.
pub fn apply_current(force: bool) {
    apply_current_with_origin("tick", force, force);
}

/// Applies browser filter sync and system shader with separate flags for clearing inactive
/// scheduled shaders vs forcing a re-apply when already active (e.g. Hyprland reload).
pub fn apply_current_with_options(force_clear_if_scheduled: bool, force_reapply_active: bool) {
    apply_current_with_origin("tick", force_clear_if_scheduled, force_reapply_active);
}

/// Same as [`apply_current_with_options`], tagging diagnostic logs with `origin` (`"api"` / `"tick"`).
pub fn apply_current_with_origin(
    origin: &str,
    force_clear_if_scheduled: bool,
    force_reapply_active: bool,
) {
    let cfg = get_config();
    let now_m = local_minutes_now();

    if cfg.mode != GrayscaleMode::Off {
        let desired_browser = browser_active_at_minutes(&cfg, now_m);
        let mut filters = db::get_focus_filters();
        if filters.global_grayscale != desired_browser {
            filters.global_grayscale = desired_browser;
            let _ = db::set_focus_filters(&filters);
        }
    }

    let _guard = APPLY_LOCK.lock();
    let shader = crate::platform::current().screen_shader();
    let supported = shader.is_supported();
    let (active_window, internal_reports) = if supported
        && cfg.scope == GrayscaleScope::Browser
        && intensity_at_minutes(&cfg, now_m) > 0.001
        && (crate::local_api::has_fresh_internal_tab_report()
            || LAST_APPLIED_SYSTEM_PCT.load(Ordering::SeqCst) > 0)
    {
        (
            Some(crate::detector::ActivityDetector::get_active_window_details()),
            crate::local_api::internal_tab_reports(),
        )
    } else {
        (None, Vec::new())
    };
    let _ = apply_system_shader_and_log_with_origin(
        origin,
        &cfg,
        now_m,
        force_clear_if_scheduled,
        force_reapply_active,
        active_window.as_ref(),
        &internal_reports,
        shader,
        &grayscale_log_path(),
    );
}

/// Returns `true` when whole-screen grayscale shader is supported on this platform/session.
pub fn is_system_supported() -> bool {
    crate::platform::current().screen_shader().is_supported()
}

fn restore_system_inner(
    cfg: &GrayscaleConfig,
    shader: &dyn ScreenShader,
    log_path: Option<&std::path::Path>,
) {
    let prev = LAST_APPLIED_SYSTEM_PCT.swap(0, Ordering::SeqCst);
    let should_clear = prev > 0 || (cfg.mode != GrayscaleMode::Off && cfg.scope.includes_system());
    let supported = shader.is_supported();
    let (called, result_str) = if !should_clear {
        ("none(already_clear)", "Ok".to_string())
    } else if !supported {
        ("none", "early_exit(unsupported)".to_string())
    } else {
        match shader.clear() {
            Ok(()) => ("clear", "Ok".to_string()),
            Err(e) => {
                eprintln!("chronos grayscale: {e}");
                ("clear", format!("Err({})", e.replace('\n', " ")))
            }
        }
    };
    if let Some(path) = log_path {
        let payload = format_diag_payload(
            "restore",
            cfg,
            0.0,
            supported,
            shader.last_support_error(),
            called,
            &result_str,
            shader.last_worker_diagnostic(),
        );
        let ts = format_diag_timestamp();
        DIAG_LOG.lock().write_change_to(path, &ts, &payload);
    }
}

pub(crate) fn restore_system_with_log(
    cfg: &GrayscaleConfig,
    shader: &dyn ScreenShader,
    log_path: &std::path::Path,
) {
    restore_system_inner(cfg, shader, Some(log_path));
}

#[cfg(test)]
pub(crate) fn restore_system_with(cfg: &GrayscaleConfig, shader: &dyn ScreenShader) {
    restore_system_inner(cfg, shader, None);
}

/// Clears the system screen shader on daemon exit if Chronos activated it.
pub fn restore_system() {
    let _guard = APPLY_LOCK.lock();
    let cfg = get_config();
    let shader = crate::platform::current().screen_shader();
    restore_system_with_log(&cfg, shader, &grayscale_log_path());
}

#[cfg(test)]
mod tests {
    use super::*;
    use parking_lot::Mutex;

    fn sched_cfg(hour: u8, minute: u8, transition: u16) -> GrayscaleConfig {
        GrayscaleConfig {
            mode: GrayscaleMode::Scheduled,
            scope: GrayscaleScope::System,
            schedule_hour: hour,
            schedule_minute: minute,
            transition_minutes: transition,
            end_hour: 6,
            end_minute: 0,
        }
    }

    #[test]
    fn intensity_before_ramp_during_ramp_after_and_midnight() {
        let cfg = sched_cfg(22, 0, 60); // Ramp 21:00..22:00, 100% 22:00..06:00

        // Before ramp
        assert_eq!(intensity_at_hm(&cfg, 12, 0), 0.0);
        assert_eq!(intensity_at_hm(&cfg, 20, 59), 0.0);
        assert_eq!(intensity_at_hm(&cfg, 21, 0), 0.0);

        // During ramp
        assert!((intensity_at_hm(&cfg, 21, 15) - 0.25).abs() < 1e-6);
        assert!((intensity_at_hm(&cfg, 21, 30) - 0.50).abs() < 1e-6);
        assert!((intensity_at_hm(&cfg, 21, 45) - 0.75).abs() < 1e-6);
        assert!((intensity_at_hm(&cfg, 21, 59) - 59.0 / 60.0).abs() < 1e-6);

        // At and after target until 06:00 (across midnight)
        assert_eq!(intensity_at_hm(&cfg, 22, 0), 1.0);
        assert_eq!(intensity_at_hm(&cfg, 23, 59), 1.0);
        assert_eq!(intensity_at_hm(&cfg, 0, 0), 1.0);
        assert_eq!(intensity_at_hm(&cfg, 3, 30), 1.0);
        assert_eq!(intensity_at_hm(&cfg, 5, 59), 1.0);

        // At and after 06:00
        assert_eq!(intensity_at_hm(&cfg, 6, 0), 0.0);
        assert_eq!(intensity_at_hm(&cfg, 6, 1), 0.0);
    }

    #[test]
    fn intensity_handles_midnight_crossing_inside_ramp() {
        // Bedtime 00:30, 60-min ramp starts at 23:30 and crosses 00:00
        let cfg = sched_cfg(0, 30, 60);

        assert_eq!(intensity_at_hm(&cfg, 23, 29), 0.0);
        assert_eq!(intensity_at_hm(&cfg, 23, 30), 0.0);
        assert!((intensity_at_hm(&cfg, 23, 45) - 0.25).abs() < 1e-6);
        assert!((intensity_at_hm(&cfg, 0, 0) - 0.50).abs() < 1e-6);
        assert!((intensity_at_hm(&cfg, 0, 15) - 0.75).abs() < 1e-6);
        assert_eq!(intensity_at_hm(&cfg, 0, 30), 1.0);
        assert_eq!(intensity_at_hm(&cfg, 5, 59), 1.0);
        assert_eq!(intensity_at_hm(&cfg, 6, 0), 0.0);
    }

    #[test]
    fn intensity_handles_manual_off_and_zero_transition() {
        let mut cfg = sched_cfg(22, 0, 0);
        assert_eq!(intensity_at_hm(&cfg, 21, 59), 0.0);
        assert_eq!(intensity_at_hm(&cfg, 22, 0), 1.0);

        cfg.mode = GrayscaleMode::Manual;
        assert_eq!(intensity_at_hm(&cfg, 14, 0), 1.0);

        cfg.mode = GrayscaleMode::Off;
        assert_eq!(intensity_at_hm(&cfg, 23, 0), 0.0);
    }

    #[test]
    fn anti_cheat_allows_tightening_and_blocks_loosening() {
        let off = GrayscaleConfig::default();
        let browser_sched = GrayscaleConfig {
            mode: GrayscaleMode::Scheduled,
            scope: GrayscaleScope::Browser,
            schedule_hour: 22,
            schedule_minute: 0,
            transition_minutes: 60,
            end_hour: 6,
            end_minute: 0,
        };
        let system_sched = GrayscaleConfig {
            scope: GrayscaleScope::System,
            ..browser_sched.clone()
        };
        let earlier_sched = GrayscaleConfig {
            schedule_hour: 21,
            schedule_minute: 0,
            ..system_sched.clone()
        };
        let later_sched = GrayscaleConfig {
            schedule_hour: 23,
            schedule_minute: 0,
            ..system_sched.clone()
        };
        let after_midnight_later = GrayscaleConfig {
            schedule_hour: 0,
            schedule_minute: 30,
            ..system_sched.clone()
        };
        let system_manual = GrayscaleConfig {
            mode: GrayscaleMode::Manual,
            ..system_sched.clone()
        };

        // Turning on from Off is allowed
        assert!(validate_anti_cheat(&off, &browser_sched, true).is_ok());
        assert!(validate_anti_cheat(&off, &system_manual, true).is_ok());

        // Turning off is refused
        assert!(validate_anti_cheat(&browser_sched, &off, true).is_err());
        assert!(validate_anti_cheat(&system_manual, &off, true).is_err());

        // Scope change: Navegador -> PC inteiro é apertar (permitido)
        assert!(validate_anti_cheat(&browser_sched, &system_sched, true).is_ok());

        // PC inteiro -> Navegador é afrouxar (bloqueado)
        assert!(validate_anti_cheat(&system_sched, &browser_sched, true).is_err());

        // Same scope is allowed
        assert!(validate_anti_cheat(&browser_sched, &browser_sched, true).is_ok());
        assert!(validate_anti_cheat(&system_sched, &system_sched, true).is_ok());

        // Moving bedtime earlier is allowed; later (including across midnight) is refused
        assert!(validate_anti_cheat(&system_sched, &earlier_sched, true).is_ok());
        assert!(validate_anti_cheat(&system_sched, &later_sched, true).is_err());
        assert!(validate_anti_cheat(&system_sched, &after_midnight_later, true).is_err());
        assert!(validate_anti_cheat(&after_midnight_later, &system_sched, true).is_ok());

        // Scheduled -> Manual is allowed; Manual -> Scheduled is refused
        assert!(validate_anti_cheat(&system_sched, &system_manual, true).is_ok());
        assert!(validate_anti_cheat(&system_manual, &system_sched, true).is_err());

        // Reducing transition is refused; increasing is allowed
        let shorter_ramp = GrayscaleConfig { transition_minutes: 30, ..system_sched.clone() };
        let longer_ramp = GrayscaleConfig { transition_minutes: 90, ..system_sched.clone() };
        assert!(validate_anti_cheat(&system_sched, &shorter_ramp, true).is_err());
        assert!(validate_anti_cheat(&system_sched, &longer_ramp, true).is_ok());

        // Everything is allowed when Anti-Burla is inactive
        assert!(validate_anti_cheat(&system_manual, &off, false).is_ok());
        assert!(validate_anti_cheat(&system_sched, &later_sched, false).is_ok());
        assert!(validate_anti_cheat(&system_sched, &browser_sched, false).is_ok());

        // Migration: both / ambos normalizes to System
        assert_eq!(GrayscaleScope::parse("both"), GrayscaleScope::System);
        assert_eq!(GrayscaleScope::parse("ambos"), GrayscaleScope::System);
        let parsed_cfg: GrayscaleConfig = serde_json::from_str(r#"{"scope":"both"}"#).unwrap();
        assert_eq!(parsed_cfg.scope, GrayscaleScope::System);
    }

    struct FakeShader {
        calls: Mutex<Vec<Option<f64>>>,
    }

    impl ScreenShader for FakeShader {
        fn is_supported(&self) -> bool {
            true
        }
        fn set_grayscale(&self, intensity: f64) -> Result<(), String> {
            self.calls.lock().push(Some(intensity));
            Ok(())
        }
        fn clear(&self) -> Result<(), String> {
            self.calls.lock().push(None);
            Ok(())
        }
    }

    #[test]
    fn apply_system_shader_transitions_and_clears_only_when_needed() {
        let _guard = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        LAST_APPLIED_SYSTEM_PCT.store(-1, Ordering::SeqCst);
        let shader = FakeShader {
            calls: Mutex::new(Vec::new()),
        };

        // Off from cold start does not clobber user shader
        let off = GrayscaleConfig::default();
        apply_system_shader_with(&off, 12 * 60, false, false, None, &[], &[], &shader).unwrap();
        assert!(shader.calls.lock().is_empty());

        // Scheduled at 21:30 with System scope applies 0.50
        let sched = sched_cfg(22, 0, 60);
        apply_system_shader_with(&sched, 21 * 60 + 30, false, false, None, &[], &[], &shader).unwrap();
        assert_eq!(shader.calls.lock().as_slice(), &[Some(0.5)]);

        // Transitioning back to Off clears once
        apply_system_shader_with(&off, 21 * 60 + 31, true, true, None, &[], &[], &shader).unwrap();
        assert_eq!(shader.calls.lock().as_slice(), &[Some(0.5), None]);

        // Subsequent Off tick does not spam clear
        apply_system_shader_with(&off, 21 * 60 + 32, false, false, None, &[], &[], &shader).unwrap();
        assert_eq!(shader.calls.lock().len(), 2);

        // Browser-only scope without a focused internal-tab browser does not apply system shader
        let browser_only = GrayscaleConfig {
            mode: GrayscaleMode::Manual,
            scope: GrayscaleScope::Browser,
            ..GrayscaleConfig::default()
        };
        apply_system_shader_with(&browser_only, 12 * 60, false, false, None, &[], &[], &shader).unwrap();
        assert_eq!(shader.calls.lock().len(), 2);
    }

    #[test]
    fn set_config_checked_syncs_browser_filter_and_enforces_anti_cheat_in_db() {
        let _guard = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let db_file = std::env::temp_dir().join(format!("chronos_gray_db_{}_{}.db", std::process::id(), nanos));
        db::init_db(db_file.to_str().unwrap()).unwrap();

        assert_eq!(get_config(), GrayscaleConfig::default());
        assert!(!db::get_focus_filters().global_grayscale);

        // Enabling manual + browser turns global_grayscale ON
        let manual_browser = GrayscaleConfig {
            mode: GrayscaleMode::Manual,
            scope: GrayscaleScope::Browser,
            ..GrayscaleConfig::default()
        };
        set_config_checked(&manual_browser, false).unwrap();
        assert!(db::get_focus_filters().global_grayscale);

        // Under Anti-Burla: tightening to System works; turning off or loosening back to Browser fails
        let manual_system = GrayscaleConfig {
            scope: GrayscaleScope::System,
            ..manual_browser.clone()
        };
        assert!(set_config_checked(&manual_system, true).is_ok());
        assert!(set_config_checked(&GrayscaleConfig::default(), true).is_err());
        assert!(set_config_checked(&manual_browser, true).is_err());
        // Cannot turn off browser global_grayscale directly under Anti-Burla
        let mut ff = db::get_focus_filters();
        ff.global_grayscale = false;
        assert!(db::set_focus_filters_checked(&ff, true).is_err());

        // Without Anti-Burla: turning off syncs global_grayscale back to false
        assert!(set_config_checked(&GrayscaleConfig::default(), false).is_ok());
        assert!(!db::get_focus_filters().global_grayscale);

        // Turning global_grayscale ON directly syncs unified grayscale config to Manual + Browser
        let mut ff_on = db::get_focus_filters();
        ff_on.global_grayscale = true;
        assert!(db::set_focus_filters_checked(&ff_on, false).is_ok());
        let synced = get_config();
        assert_eq!(synced.mode, GrayscaleMode::Manual);
        assert_eq!(synced.scope, GrayscaleScope::Browser);

        // Turning global_grayscale OFF directly syncs unified grayscale config back to Off
        let mut ff_off = db::get_focus_filters();
        ff_off.global_grayscale = false;
        assert!(db::set_focus_filters_checked(&ff_off, false).is_ok());
        assert_eq!(get_config().mode, GrayscaleMode::Off);

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn apply_system_shader_cycle_applies_and_removes_on_scope_and_mode_changes() {
        let _guard = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        LAST_APPLIED_SYSTEM_PCT.store(-1, Ordering::SeqCst);
        let shader = FakeShader {
            calls: Mutex::new(Vec::new()),
        };

        let manual_system = GrayscaleConfig {
            mode: GrayscaleMode::Manual,
            scope: GrayscaleScope::System,
            ..GrayscaleConfig::default()
        };
        apply_system_shader_with(&manual_system, 12 * 60, true, true, None, &[], &[], &shader).unwrap();
        assert_eq!(shader.calls.lock().as_slice(), &[Some(1.0)]);

        // Switching scope to Browser (when not focused on an internal tab) clears the system shader
        let manual_browser = GrayscaleConfig {
            scope: GrayscaleScope::Browser,
            ..manual_system.clone()
        };
        apply_system_shader_with(&manual_browser, 12 * 60, true, true, None, &[], &[], &shader).unwrap();
        assert_eq!(shader.calls.lock().as_slice(), &[Some(1.0), None]);

        // Re-enabling System and then turning Off clears the system shader
        let manual_system_again = GrayscaleConfig {
            scope: GrayscaleScope::System,
            ..manual_system.clone()
        };
        apply_system_shader_with(&manual_system_again, 12 * 60, true, true, None, &[], &[], &shader).unwrap();
        apply_system_shader_with(&GrayscaleConfig::default(), 12 * 60, true, true, None, &[], &[], &shader).unwrap();
        assert_eq!(
            shader.calls.lock().as_slice(),
            &[Some(1.0), None, Some(1.0), None]
        );
    }

    fn win(class: &str, title: &str, is_browser: bool) -> crate::detector::ActiveWindowDetails {
        crate::detector::ActiveWindowDetails {
            class: class.to_string(),
            initial_class: class.to_string(),
            title: title.to_string(),
            pid: 123,
            is_browser,
        }
    }

    #[test]
    fn decision_matrix_browser_x_extension_x_scope() {
        let edge_win = win("msedge", "Tab - Microsoft Edge", true);
        let fx_win = win("firefox", "Tab — Mozilla Firefox", true);
        let chrome_win = win("chrome", "Tab - Google Chrome", true);
        let code_win = win("code", "main.rs - Visual Studio Code", false);

        let no_reports: Vec<(String, String, i64)> = vec![];
        let edge_only = vec![("edge".to_string(), "1.1.200".to_string(), 1_500)];
        let fx_stale = vec![("firefox".to_string(), "1.1.200".to_string(), 75_000)];
        let both_fresh = vec![
            ("edge".to_string(), "1.1.200".to_string(), 1_500),
            ("firefox".to_string(), "1.1.200".to_string(), 5_000),
        ];

        // 1. Mode Off -> always 0.0 across every scope / window / extension combination
        let off_browser = GrayscaleConfig::default();
        let off_system = GrayscaleConfig {
            scope: GrayscaleScope::System,
            ..GrayscaleConfig::default()
        };
        for cfg in [&off_browser, &off_system] {
            for w in [None, Some(&code_win), Some(&edge_win), Some(&fx_win)] {
                for reps in [&no_reports, &edge_only, &both_fresh] {
                    assert_eq!(effective_system_intensity_with(cfg, 12 * 60, w, reps, &[]), 0.0);
                }
            }
        }

        // 2. Scope System -> applies configured intensity regardless of window or extension
        let manual_system = GrayscaleConfig {
            mode: GrayscaleMode::Manual,
            scope: GrayscaleScope::System,
            ..GrayscaleConfig::default()
        };
        let sched_system = sched_cfg(22, 0, 60); // 21:30 => 0.5
        for w in [None, Some(&code_win), Some(&edge_win), Some(&fx_win)] {
            for reps in [&no_reports, &edge_only, &both_fresh] {
                assert_eq!(
                    effective_system_intensity_with(&manual_system, 12 * 60, w, reps, &[]),
                    1.0
                );
                assert!(
                    (effective_system_intensity_with(&sched_system, 21 * 60 + 30, w, reps, &[]) - 0.5)
                        .abs()
                        < 1e-6
                );
            }
        }

        // 3. GRAY-1 (sem relato de guia interna): escopo Browser nao liga shader em site normal / sem extensao
        let manual_browser = GrayscaleConfig {
            mode: GrayscaleMode::Manual,
            scope: GrayscaleScope::Browser,
            ..GrayscaleConfig::default()
        };
        let sched_browser = GrayscaleConfig {
            scope: GrayscaleScope::Browser,
            ..sched_system
        };
        let fx_stale_only = fx_stale.clone();
        for w in [None, Some(&code_win), Some(&edge_win), Some(&fx_win), Some(&chrome_win)] {
            for reps in [&no_reports, &edge_only, &fx_stale_only, &both_fresh] {
                assert_eq!(effective_system_intensity_with(&manual_browser, 12 * 60, w, reps, &[]), 0.0);
                assert_eq!(effective_system_intensity_with(&sched_browser, 21 * 60 + 30, w, reps, &[]), 0.0);
            }
        }
    }

    #[test]
    fn apply_system_shader_browser_scope_follows_focus_and_extension_status() {
        let _guard = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        LAST_APPLIED_SYSTEM_PCT.store(-1, Ordering::SeqCst);
        let shader = FakeShader {
            calls: Mutex::new(Vec::new()),
        };

        let manual_browser = GrayscaleConfig {
            mode: GrayscaleMode::Manual,
            scope: GrayscaleScope::Browser,
            ..GrayscaleConfig::default()
        };
        let edge_win = win("msedge", "Microsoft Edge", true);
        let fx_win = win("firefox", "Mozilla Firefox", true);
        let notepad_win = win("notepad", "notes.txt - Notepad", false);
        let edge_only = vec![("edge".to_string(), "1.1.200".to_string(), 1_500)];
        let edge_and_fx = vec![
            ("edge".to_string(), "1.1.200".to_string(), 1_500),
            ("firefox".to_string(), "1.1.200".to_string(), 1_000),
        ];

        // GRAY-1: sem guia interna o escopo Browser nao liga o shader de tela inteira
        for (w, reps) in [
            (&notepad_win, &edge_only),
            (&edge_win, &edge_only),
            (&fx_win, &edge_only),
            (&fx_win, &edge_and_fx),
        ] {
            apply_system_shader_with(&manual_browser, 12 * 60, false, false, Some(w), reps, &[], &shader).unwrap();
        }
        assert!(shader.calls.lock().is_empty(), "{:?}", shader.calls.lock());

        // Shader deixado ligado pela versão antiga (atualização com Firefox em foco) -> limpa uma vez
        LAST_APPLIED_SYSTEM_PCT.store(100, Ordering::SeqCst);
        apply_system_shader_with(&manual_browser, 12 * 60, false, false, Some(&fx_win), &edge_only, &[], &shader).unwrap();
        apply_system_shader_with(&manual_browser, 12 * 60, false, false, Some(&fx_win), &edge_only, &[], &shader).unwrap();
        assert_eq!(shader.calls.lock().as_slice(), &[None]);
    }

    #[test]
    fn gray_newtab_browser_scope_follows_internal_tab_focus_and_ttl() {
        let _guard = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        LAST_APPLIED_SYSTEM_PCT.store(-1, Ordering::SeqCst);
        let shader = FakeShader {
            calls: Mutex::new(Vec::new()),
        };

        let edge_win = win("msedge", "New tab - Microsoft Edge", true);
        let fx_win = win("firefox", "New Tab — Mozilla Firefox", true);
        let code_win = win("code", "main.rs - Visual Studio Code", false);

        let manual_browser = GrayscaleConfig {
            mode: GrayscaleMode::Manual,
            scope: GrayscaleScope::Browser,
            ..GrayscaleConfig::default()
        };
        let off_browser = GrayscaleConfig::default();
        let manual_system = GrayscaleConfig {
            mode: GrayscaleMode::Manual,
            scope: GrayscaleScope::System,
            ..GrayscaleConfig::default()
        };

        let edge_internal_fresh = vec![("edge".to_string(), true, 800)];
        let edge_internal_stale = vec![("edge".to_string(), true, 10_500)];
        let edge_normal = vec![("edge".to_string(), false, 800)];

        // Browser scope + internal report + matching browser focused -> ON
        assert_eq!(
            effective_system_intensity_with(&manual_browser, 12 * 60, Some(&edge_win), &[], &edge_internal_fresh),
            1.0
        );
        // Same report + non-browser app focused -> OFF
        assert_eq!(
            effective_system_intensity_with(&manual_browser, 12 * 60, Some(&code_win), &[], &edge_internal_fresh),
            0.0
        );
        // Same report + different browser focused -> OFF
        assert_eq!(
            effective_system_intensity_with(&manual_browser, 12 * 60, Some(&fx_win), &[], &edge_internal_fresh),
            0.0
        );
        // Normal site -> OFF
        assert_eq!(
            effective_system_intensity_with(&manual_browser, 12 * 60, Some(&edge_win), &[], &edge_normal),
            0.0
        );
        // Stale (>10s) -> OFF
        assert_eq!(
            effective_system_intensity_with(&manual_browser, 12 * 60, Some(&edge_win), &[], &edge_internal_stale),
            0.0
        );
        // Mode Off -> OFF
        assert_eq!(
            effective_system_intensity_with(&off_browser, 12 * 60, Some(&edge_win), &[], &edge_internal_fresh),
            0.0
        );
        // System scope -> always ON regardless
        assert_eq!(
            effective_system_intensity_with(&manual_system, 12 * 60, Some(&code_win), &[], &edge_normal),
            1.0
        );

        // No flicker when already on; clears once on app switch; turns on again on return
        apply_system_shader_with(&manual_browser, 12 * 60, false, false, Some(&edge_win), &[], &edge_internal_fresh, &shader).unwrap();
        apply_system_shader_with(&manual_browser, 12 * 60, false, false, Some(&edge_win), &[], &edge_internal_fresh, &shader).unwrap();
        assert_eq!(shader.calls.lock().as_slice(), &[Some(1.0)]);

        apply_system_shader_with(&manual_browser, 12 * 60, false, false, Some(&code_win), &[], &edge_internal_fresh, &shader).unwrap();
        assert_eq!(shader.calls.lock().as_slice(), &[Some(1.0), None]);

        apply_system_shader_with(&manual_browser, 12 * 60, false, false, Some(&edge_win), &[], &edge_internal_fresh, &shader).unwrap();
        apply_system_shader_with(&manual_browser, 12 * 60, false, false, Some(&edge_win), &[], &edge_normal, &shader).unwrap();
        assert_eq!(shader.calls.lock().as_slice(), &[Some(1.0), None, Some(1.0), None]);
    }

    struct FailingShader {
        supported: bool,
        fail_msg: &'static str,
        calls: Mutex<Vec<Option<f64>>>,
    }

    impl ScreenShader for FailingShader {
        fn is_supported(&self) -> bool {
            self.supported
        }
        fn set_grayscale(&self, intensity: f64) -> Result<(), String> {
            self.calls.lock().push(Some(intensity));
            Err(self.fail_msg.to_string())
        }
        fn clear(&self) -> Result<(), String> {
            self.calls.lock().push(None);
            Err(self.fail_msg.to_string())
        }
    }

    struct ToggleReadyShader {
        ready: std::sync::atomic::AtomicBool,
        calls: Mutex<Vec<Option<f64>>>,
    }

    impl ScreenShader for ToggleReadyShader {
        fn is_supported(&self) -> bool {
            self.ready.load(Ordering::SeqCst)
        }
        fn set_grayscale(&self, intensity: f64) -> Result<(), String> {
            self.calls.lock().push(Some(intensity));
            Ok(())
        }
        fn clear(&self) -> Result<(), String> {
            self.calls.lock().push(None);
            Ok(())
        }
    }

    #[test]
    fn gray_w1_browser_scope_and_system_scope_decision_and_apply() {
        let _guard = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        LAST_APPLIED_SYSTEM_PCT.store(-1, Ordering::SeqCst);

        let edge_win = win("msedge", "New tab - Microsoft Edge", true);
        let manual_browser = GrayscaleConfig {
            mode: GrayscaleMode::Manual,
            scope: GrayscaleScope::Browser,
            ..GrayscaleConfig::default()
        };
        let fresh_edge = vec![("edge".to_string(), true, 500)];

        // Browser scope + fresh internal report + active browser -> > 0; no report -> 0
        assert!(
            effective_system_intensity_with(&manual_browser, 12 * 60, Some(&edge_win), &[], &fresh_edge)
                > 0.0
        );
        assert_eq!(
            effective_system_intensity_with(&manual_browser, 12 * 60, Some(&edge_win), &[], &[]),
            0.0
        );

        // System scope, manual -> apply_system_shader_with calls set_grayscale
        let shader = FakeShader {
            calls: Mutex::new(Vec::new()),
        };
        let manual_system = GrayscaleConfig {
            mode: GrayscaleMode::Manual,
            scope: GrayscaleScope::System,
            ..GrayscaleConfig::default()
        };
        apply_system_shader_with(&manual_system, 12 * 60, false, false, None, &[], &[], &shader)
            .unwrap();
        assert_eq!(shader.calls.lock().as_slice(), &[Some(1.0)]);
    }

    #[test]
    fn gray_w1_shader_error_is_written_to_app_log() {
        let _guard = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        LAST_APPLIED_SYSTEM_PCT.store(-1, Ordering::SeqCst);

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let log_path = std::env::temp_dir()
            .join(format!("chronos_gray_w1_err_{}_{}.log", std::process::id(), nanos));
        let _ = std::fs::remove_file(&log_path);

        let shader = FailingShader {
            supported: true,
            fail_msg: "MagSetFullscreenColorEffect falhou (erro Win32 5)",
            calls: Mutex::new(Vec::new()),
        };
        let manual_system = GrayscaleConfig {
            mode: GrayscaleMode::Manual,
            scope: GrayscaleScope::System,
            ..GrayscaleConfig::default()
        };
        let res = apply_system_shader_and_log(
            &manual_system,
            12 * 60,
            false,
            false,
            None,
            &[],
            &shader,
            &log_path,
        );
        assert!(res.is_err());
        let logged = std::fs::read_to_string(&log_path).expect("grayscale error log should exist");
        assert!(
            logged.contains("MagSetFullscreenColorEffect falhou (erro Win32 5)"),
            "expected Win32 error in log, got: {logged}"
        );
        let _ = std::fs::remove_file(&log_path);
    }

    #[test]
    fn gray_w1_edge_cases_midnight_shutdown_two_browsers_not_ready_and_unsupported() {
        let _guard = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        // 1. Virada da meia-noite com agenda até 00:00 -> limpa
        LAST_APPLIED_SYSTEM_PCT.store(-1, Ordering::SeqCst);
        let shader = FakeShader {
            calls: Mutex::new(Vec::new()),
        };
        let sched_until_midnight = GrayscaleConfig {
            mode: GrayscaleMode::Scheduled,
            scope: GrayscaleScope::System,
            schedule_hour: 22,
            schedule_minute: 0,
            transition_minutes: 60,
            end_hour: 0,
            end_minute: 0,
        };
        apply_system_shader_with(
            &sched_until_midnight,
            23 * 60 + 59,
            false,
            false,
            None,
            &[],
            &[],
            &shader,
        )
        .unwrap();
        apply_system_shader_with(
            &sched_until_midnight,
            0,
            false,
            false,
            None,
            &[],
            &[],
            &shader,
        )
        .unwrap();
        assert_eq!(shader.calls.lock().as_slice(), &[Some(1.0), None]);

        // 2. Cinza desligado com o app fechando (restaura identidade se estava aplicado; não mexe se já estava limpo)
        let off = GrayscaleConfig::default();
        let close_shader = FakeShader {
            calls: Mutex::new(Vec::new()),
        };
        LAST_APPLIED_SYSTEM_PCT.store(100, Ordering::SeqCst);
        restore_system_with(&off, &close_shader);
        assert_eq!(close_shader.calls.lock().as_slice(), &[None]);
        // Já limpo -> não chama clear() de novo
        restore_system_with(&off, &close_shader);
        assert_eq!(close_shader.calls.lock().as_slice(), &[None]);

        // 3. Dois navegadores reportando ao mesmo tempo
        let manual_browser = GrayscaleConfig {
            mode: GrayscaleMode::Manual,
            scope: GrayscaleScope::Browser,
            ..GrayscaleConfig::default()
        };
        let edge_win = win("msedge", "New tab - Microsoft Edge", true);
        let fx_win = win("firefox", "Mozilla Firefox", true);
        let both_reports = vec![
            ("edge".to_string(), true, 400),
            ("firefox".to_string(), false, 400),
        ];
        assert_eq!(
            effective_system_intensity_with(
                &manual_browser,
                12 * 60,
                Some(&edge_win),
                &[],
                &both_reports
            ),
            1.0
        );
        assert_eq!(
            effective_system_intensity_with(
                &manual_browser,
                12 * 60,
                Some(&fx_win),
                &[],
                &both_reports
            ),
            0.0
        );

        // 4. Aviso chegando antes do shader estar pronto -> não falha nem perde estado; aplica quando ficar pronto
        LAST_APPLIED_SYSTEM_PCT.store(-1, Ordering::SeqCst);
        let toggle_shader = ToggleReadyShader {
            ready: std::sync::atomic::AtomicBool::new(false),
            calls: Mutex::new(Vec::new()),
        };
        let fresh_edge = vec![("edge".to_string(), true, 200)];
        apply_system_shader_with(
            &manual_browser,
            12 * 60,
            false,
            false,
            Some(&edge_win),
            &[],
            &fresh_edge,
            &toggle_shader,
        )
        .unwrap();
        assert!(toggle_shader.calls.lock().is_empty());
        toggle_shader.ready.store(true, Ordering::SeqCst);
        apply_system_shader_with(
            &manual_browser,
            12 * 60,
            false,
            false,
            Some(&edge_win),
            &[],
            &fresh_edge,
            &toggle_shader,
        )
        .unwrap();
        assert_eq!(toggle_shader.calls.lock().as_slice(), &[Some(1.0)]);

        // 5. Plataforma sem suporte (Android/Linux sem shader): nada muda, sem pânico
        LAST_APPLIED_SYSTEM_PCT.store(-1, Ordering::SeqCst);
        let unsupported = FailingShader {
            supported: false,
            fail_msg: "unreachable",
            calls: Mutex::new(Vec::new()),
        };
        apply_system_shader_with(
            &GrayscaleConfig {
                mode: GrayscaleMode::Manual,
                scope: GrayscaleScope::System,
                ..GrayscaleConfig::default()
            },
            12 * 60,
            false,
            false,
            None,
            &[],
            &[],
            &unsupported,
        )
        .unwrap();
        assert!(unsupported.calls.lock().is_empty());
        restore_system_with(&GrayscaleConfig {
            mode: GrayscaleMode::Manual,
            scope: GrayscaleScope::System,
            ..GrayscaleConfig::default()
        }, &unsupported);
        assert!(unsupported.calls.lock().is_empty());
    }

    struct DiagFakeShader {
        supported: bool,
        support_err: Option<&'static str>,
        worker_diag: Option<&'static str>,
        fail_msg: Option<&'static str>,
        calls: Mutex<Vec<Option<f64>>>,
    }

    impl ScreenShader for DiagFakeShader {
        fn is_supported(&self) -> bool {
            self.supported
        }
        fn set_grayscale(&self, intensity: f64) -> Result<(), String> {
            self.calls.lock().push(Some(intensity));
            match self.fail_msg {
                Some(e) => Err(e.to_string()),
                None => Ok(()),
            }
        }
        fn clear(&self) -> Result<(), String> {
            self.calls.lock().push(None);
            match self.fail_msg {
                Some(e) => Err(e.to_string()),
                None => Ok(()),
            }
        }
        fn last_support_error(&self) -> Option<String> {
            self.support_err.map(str::to_string)
        }
        fn last_worker_diagnostic(&self) -> Option<String> {
            self.worker_diag.map(str::to_string)
        }
    }

    #[test]
    fn gray_w1_r2_diag_log_deduplicates_consecutive_identical_lines_and_rotates_to_dot1() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("chronos_gray_r2_rot_{}_{}", std::process::id(), nanos));
        let log_path = dir.join("grayscale.log");
        let rotated_path = dir.join("grayscale.log.1");
        let _ = std::fs::remove_dir_all(&dir);

        let mut writer = GrayscaleLogWriter::new(GRAYSCALE_LOG_MAX_BYTES);
        assert!(writer.write_change_to(&log_path, "2026-12-03 18:00:00", "origin=tick mode=manual scope=system"));
        assert!(!writer.write_change_to(&log_path, "2026-12-03 18:00:01", "origin=tick mode=manual scope=system"));
        assert!(writer.write_change_to(&log_path, "2026-12-03 18:00:02", "origin=tick mode=off scope=system"));

        let content = std::fs::read_to_string(&log_path).unwrap();
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(lines.len(), 2, "expected deduplication to keep 2 lines, got: {content}");
        assert!(lines[0].contains("2026-12-03 18:00:00"));
        assert!(lines[1].contains("2026-12-03 18:00:02"));

        // Exceed 256 KB -> rotates to grayscale.log.1
        for i in 0..3200 {
            let payload = format!("origin=tick idx={i:04} mode=manual scope=system intensity=1.000 supported=true padding=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
            assert!(writer.write_change_to(&log_path, "2026-12-03 18:01:00", &payload));
        }
        assert!(rotated_path.exists(), "expected grayscale.log.1 after exceeding 256 KB");
        let active_len = std::fs::metadata(&log_path).unwrap().len();
        let rotated_len = std::fs::metadata(&rotated_path).unwrap().len();
        assert!(active_len <= GRAYSCALE_LOG_MAX_BYTES);
        assert!(rotated_len > 0 && rotated_len <= GRAYSCALE_LOG_MAX_BYTES);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gray_w1_r2_always_on_diag_log_records_api_tick_restore_and_early_exit() {
        let _guard = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_diag_log_for_test();
        LAST_APPLIED_SYSTEM_PCT.store(-1, Ordering::SeqCst);

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("chronos_gray_r2_diag_{}_{}", std::process::id(), nanos));
        let log_path = dir.join("grayscale.log");
        let _ = std::fs::remove_dir_all(&dir);

        let manual_system = GrayscaleConfig {
            mode: GrayscaleMode::Manual,
            scope: GrayscaleScope::System,
            ..GrayscaleConfig::default()
        };

        // 1. Early exit when is_supported() == false -> still logged with CheckSupport error
        let unsupported = DiagFakeShader {
            supported: false,
            support_err: Some("MagInitialize falhou (erro Win32 5)"),
            worker_diag: Some("MagInitialize=false(gle=5)"),
            fail_msg: None,
            calls: Mutex::new(Vec::new()),
        };
        apply_system_shader_and_log_with_origin(
            "api",
            &manual_system,
            12 * 60,
            true,
            true,
            None,
            &[],
            &unsupported,
            &log_path,
        )
        .unwrap();

        // 2. Supported call via api -> logs Ok + worker details
        let ok_shader = DiagFakeShader {
            supported: true,
            support_err: None,
            worker_diag: Some("MagInitialize=true(gle=0) MagSetFullscreenColorEffect=true(gle=0)"),
            fail_msg: None,
            calls: Mutex::new(Vec::new()),
        };
        apply_system_shader_and_log_with_origin(
            "api",
            &manual_system,
            12 * 60,
            true,
            true,
            None,
            &[],
            &ok_shader,
            &log_path,
        )
        .unwrap();

        // 3. Repeated identical tick calls -> logged once only
        for _ in 0..3 {
            apply_system_shader_and_log_with_origin(
                "tick",
                &manual_system,
                12 * 60,
                false,
                false,
                None,
                &[],
                &ok_shader,
                &log_path,
            )
            .unwrap();
        }

        // 4. Restore -> logged with origin=restore
        restore_system_with_log(&manual_system, &ok_shader, &log_path);

        let content = std::fs::read_to_string(&log_path).expect("diag log must exist");
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(lines.len(), 4, "expected 4 distinct state lines, got:\n{content}");
        assert!(lines[0].contains("origin=api") && lines[0].contains("supported=false") && lines[0].contains("MagInitialize falhou (erro Win32 5)") && lines[0].contains("called=none"));
        assert!(lines[1].contains("origin=api") && lines[1].contains("mode=manual") && lines[1].contains("scope=system") && lines[1].contains("intensity=1.000") && lines[1].contains("supported=true") && lines[1].contains("called=set_grayscale") && lines[1].contains("result=Ok") && lines[1].contains("MagSetFullscreenColorEffect=true(gle=0)"));
        assert!(lines[2].contains("origin=tick") && lines[2].contains("called=none(unchanged)"));
        assert!(lines[3].contains("origin=restore") && lines[3].contains("called=clear") && lines[3].contains("result=Ok"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn tz_lock_e3b2_2_scheduled_grayscale_follows_locked_tz() {
        extern "C" {
            fn tzset();
        }
        struct Guard(Option<std::ffi::OsString>);
        impl Drop for Guard {
            fn drop(&mut self) {
                extern "C" {
                    fn tzset();
                }
                crate::trusted_time::clear_runtime_offset();
                crate::locked_tz::invalidate_cache();
                match &self.0 {
                    Some(v) => std::env::set_var("TZ", v),
                    None => std::env::remove_var("TZ"),
                }
                unsafe {
                    tzset();
                }
            }
        }

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _guard = Guard(std::env::var_os("TZ"));
        std::env::set_var("TZ", "Europe/Lisbon");
        unsafe {
            tzset();
        }

        db::init_db(":memory:").unwrap();
        db::set_config(crate::locked_tz::CONFIG_KEY, "America/Sao_Paulo").unwrap();
        crate::locked_tz::set_cache_for_test(
            jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap(),
        );

        let cfg = GrayscaleConfig {
            mode: GrayscaleMode::Scheduled,
            scope: GrayscaleScope::Browser,
            schedule_hour: 21,
            schedule_minute: 0,
            transition_minutes: 0,
            end_hour: 23,
            end_minute: 0,
        };
        assert!(set_config(&cfg));

        // 2026-07-17 22:00 SP (-03:00) = 2026-07-18 01:00 UTC = 2026-07-18 02:00 Lisbon (+01:00)
        let jul_2200_sp = jiff::civil::date(2026, 7, 18)
            .at(1, 0, 0, 0)
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .unwrap()
            .timestamp()
            .as_second();
        let sys = crate::trusted_time::system_now_secs();
        let dev = crate::trusted_time::dev_time_offset_secs();
        crate::trusted_time::set_runtime_offset(jul_2200_sp - sys - dev);

        assert_eq!(local_minutes_now(), 22 * 60);
        assert!(is_browser_enforced_now());
        let diag_ts = format_diag_timestamp();
        assert!(
            diag_ts.starts_with("2026-07-17 22:00:"),
            "expected SP diag timestamp, got {diag_ts}"
        );
    }
}
