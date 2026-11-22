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
    let now = crate::trusted_time::now_secs();
    if let Some(conn_mtx) = db::try_get_conn() {
        let conn = conn_mtx.lock();
        if let Ok((h, m)) = conn.query_row(
            "SELECT CAST(strftime('%H', ?1, 'unixepoch', 'localtime') AS INTEGER), \
             CAST(strftime('%M', ?1, 'unixepoch', 'localtime') AS INTEGER)",
            [now],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
        ) {
            return (h.clamp(0, 23) as u16) * 60 + (m.clamp(0, 59) as u16);
        }
    }
    fallback_local_minutes(now)
}

#[cfg(unix)]
fn fallback_local_minutes(ts: i64) -> u16 {
    let t = ts as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ok = unsafe { !libc::localtime_r(&t, &mut tm).is_null() };
    if ok {
        return (tm.tm_hour.clamp(0, 23) as u16) * 60 + (tm.tm_min.clamp(0, 59) as u16);
    }
    ((ts.rem_euclid(86400)) / 60) as u16
}

#[cfg(not(unix))]
fn fallback_local_minutes(ts: i64) -> u16 {
    ((ts.rem_euclid(86400)) / 60) as u16
}

/// Applies system screen shader for `cfg` at `now_minutes` via `shader`.
/// Avoids clearing an unrelated user shader when Chronos grayscale has not been active,
/// while always re-applying when active (survives `hyprctl reload`) and clearing when
/// transitioning back to 0%.
fn apply_system_shader_with(
    cfg: &GrayscaleConfig,
    now_minutes: u16,
    force_clear_if_scheduled: bool,
    shader: &dyn ScreenShader,
) -> Result<(), String> {
    if !shader.is_supported() {
        return Ok(());
    }
    let intensity = system_intensity_at_minutes(cfg, now_minutes);
    if intensity > 0.001 {
        shader.set_grayscale(intensity)?;
        let pct = (intensity * 100.0).round().clamp(1.0, 100.0) as i32;
        LAST_APPLIED_SYSTEM_PCT.store(pct, Ordering::SeqCst);
    } else {
        let prev = LAST_APPLIED_SYSTEM_PCT.load(Ordering::SeqCst);
        let should_clear =
            prev > 0 || (force_clear_if_scheduled && cfg.mode != GrayscaleMode::Off);
        if should_clear {
            shader.clear()?;
            LAST_APPLIED_SYSTEM_PCT.store(0, Ordering::SeqCst);
        }
    }
    Ok(())
}

/// Daemon tick: syncs browser filter when active/scheduled and applies/re-applies system shader.
pub fn apply_current(force: bool) {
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

    let shader = crate::platform::current().screen_shader();
    if let Err(e) = apply_system_shader_with(&cfg, now_m, force, shader) {
        eprintln!("chronos grayscale: {e}");
    }
}

/// Returns `true` when whole-screen grayscale shader is supported on this platform/session.
pub fn is_system_supported() -> bool {
    crate::platform::current().screen_shader().is_supported()
}

/// Clears the system screen shader on daemon exit if Chronos activated it.
pub fn restore_system() {
    let prev = LAST_APPLIED_SYSTEM_PCT.swap(0, Ordering::SeqCst);
    let cfg = get_config();
    if prev > 0 || (cfg.mode != GrayscaleMode::Off && cfg.scope.includes_system()) {
        let shader = crate::platform::current().screen_shader();
        if shader.is_supported() {
            let _ = shader.clear();
        }
    }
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
        apply_system_shader_with(&off, 12 * 60, false, &shader).unwrap();
        assert!(shader.calls.lock().is_empty());

        // Scheduled at 21:30 with Both scope applies 0.50
        let sched = sched_cfg(22, 0, 60);
        apply_system_shader_with(&sched, 21 * 60 + 30, false, &shader).unwrap();
        assert_eq!(shader.calls.lock().as_slice(), &[Some(0.5)]);

        // Transitioning back to Off clears once
        apply_system_shader_with(&off, 21 * 60 + 31, true, &shader).unwrap();
        assert_eq!(shader.calls.lock().as_slice(), &[Some(0.5), None]);

        // Subsequent Off tick does not spam clear
        apply_system_shader_with(&off, 21 * 60 + 32, false, &shader).unwrap();
        assert_eq!(shader.calls.lock().len(), 2);

        // Browser-only scope never applies system shader
        let browser_only = GrayscaleConfig {
            mode: GrayscaleMode::Manual,
            scope: GrayscaleScope::Browser,
            ..GrayscaleConfig::default()
        };
        apply_system_shader_with(&browser_only, 12 * 60, false, &shader).unwrap();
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
        apply_system_shader_with(&manual_system, 12 * 60, true, &shader).unwrap();
        assert_eq!(shader.calls.lock().as_slice(), &[Some(1.0)]);

        // Switching scope to Browser clears the system shader
        let manual_browser = GrayscaleConfig {
            scope: GrayscaleScope::Browser,
            ..manual_system.clone()
        };
        apply_system_shader_with(&manual_browser, 12 * 60, true, &shader).unwrap();
        assert_eq!(shader.calls.lock().as_slice(), &[Some(1.0), None]);

        // Re-enabling System and then turning Off clears the system shader
        let manual_system_again = GrayscaleConfig {
            scope: GrayscaleScope::System,
            ..manual_system.clone()
        };
        apply_system_shader_with(&manual_system_again, 12 * 60, true, &shader).unwrap();
        apply_system_shader_with(&GrayscaleConfig::default(), 12 * 60, true, &shader).unwrap();
        assert_eq!(
            shader.calls.lock().as_slice(),
            &[Some(1.0), None, Some(1.0), None]
        );
    }
}
