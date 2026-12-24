//! Pomodoro focus cycles. The state is derived from the clock: only the start time and the
//! parameters are stored, so the current phase survives restarts and needs no timer thread.
//! During a FOCUS phase every rule is blocked (same exemptions as the leisure lock).

use crate::db;

const STARTED_KEY: &str = "pomodoro_started_utc";
const FOCUS_KEY: &str = "pomodoro_focus_secs";
const BREAK_KEY: &str = "pomodoro_break_secs";
const CYCLES_KEY: &str = "pomodoro_cycles";

pub const DEFAULT_FOCUS_SECS: i64 = 25 * 60;
pub const DEFAULT_BREAK_SECS: i64 = 5 * 60;
pub const DEFAULT_CYCLES: u32 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PomodoroConfig {
    pub focus_secs: i64,
    pub break_secs: i64,
    pub cycles: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Off,
    Focus,
    Break,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Off => "OFF",
            Phase::Focus => "FOCUS",
            Phase::Break => "BREAK",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PomodoroStatus {
    pub phase: Phase,
    /// 1-based cycle number (0 when off).
    pub cycle: u32,
    pub total_cycles: u32,
    pub remaining_secs: i64,
    pub phase_ends_utc: i64,
}

impl PomodoroStatus {
    fn off(total_cycles: u32) -> Self {
        Self { phase: Phase::Off, cycle: 0, total_cycles, remaining_secs: 0, phase_ends_utc: 0 }
    }
}

/// Validates user-chosen durations: focus 1–180 min, break 1–60 min, 1–12 cycles.
pub fn validate(cfg: PomodoroConfig) -> Result<PomodoroConfig, String> {
    if !(60..=180 * 60).contains(&cfg.focus_secs) {
        return Err("focus".into());
    }
    if !(60..=60 * 60).contains(&cfg.break_secs) {
        return Err("break".into());
    }
    if !(1..=12).contains(&cfg.cycles) {
        return Err("cycles".into());
    }
    Ok(cfg)
}

/// Phase at `now` for a session started at `started`. Cycle k (0-based) is FOCUS for
/// `focus_secs` then BREAK for `break_secs`; the last cycle has no break and the session ends
/// when its focus ends. A clock earlier than the start counts as the very start.
pub fn status_at(started: i64, now: i64, cfg: PomodoroConfig) -> PomodoroStatus {
    if started <= 0 || cfg.cycles == 0 || cfg.focus_secs <= 0 {
        return PomodoroStatus::off(cfg.cycles);
    }
    let elapsed = (now - started).max(0);
    let period = cfg.focus_secs + cfg.break_secs.max(0);
    let total = period * (cfg.cycles as i64) - cfg.break_secs.max(0);
    if elapsed >= total {
        return PomodoroStatus::off(cfg.cycles);
    }
    let k = elapsed / period;
    let into = elapsed % period;
    let cycle_start = started + k * period;
    let (phase, ends) = if into < cfg.focus_secs {
        (Phase::Focus, cycle_start + cfg.focus_secs)
    } else {
        (Phase::Break, cycle_start + period)
    };
    let now_eff = started + elapsed;
    PomodoroStatus {
        phase,
        cycle: k as u32 + 1,
        total_cycles: cfg.cycles,
        remaining_secs: ends - now_eff,
        phase_ends_utc: ends,
    }
}

fn cfg_i64(key: &str) -> Option<i64> {
    db::try_get_conn()
        .and_then(|_| db::get_config(key))
        .and_then(|v| v.trim().parse::<i64>().ok())
}

fn config_from(read: &dyn Fn(&str) -> Option<i64>) -> PomodoroConfig {
    PomodoroConfig {
        focus_secs: read(FOCUS_KEY).unwrap_or(DEFAULT_FOCUS_SECS),
        break_secs: read(BREAK_KEY).unwrap_or(DEFAULT_BREAK_SECS),
        cycles: read(CYCLES_KEY).map(|c| c.clamp(1, 12) as u32).unwrap_or(DEFAULT_CYCLES),
    }
}

/// Stored parameters (defaults when unset).
pub fn stored_config() -> PomodoroConfig {
    config_from(&cfg_i64)
}

/// [`current_at`] for callers that already hold a connection.
pub fn current_at_on_conn(conn: &rusqlite::Connection, now: i64) -> PomodoroStatus {
    let read = |key: &str| db::get_config_on_conn(conn, key).and_then(|v| v.trim().parse::<i64>().ok());
    status_at(read(STARTED_KEY).unwrap_or(0), now, config_from(&read))
}

pub fn current_at(now: i64) -> PomodoroStatus {
    status_at(cfg_i64(STARTED_KEY).unwrap_or(0), now, stored_config())
}

pub fn current() -> PomodoroStatus {
    current_at(crate::trusted_time::now_secs())
}

/// True while a FOCUS phase is running: the engine then blocks every rule.
pub fn is_focus_active(now: i64) -> bool {
    current_at(now).phase == Phase::Focus
}

pub fn start(cfg: PomodoroConfig, now: i64) -> Result<PomodoroStatus, String> {
    let cfg = validate(cfg)?;
    db::set_config(FOCUS_KEY, &cfg.focus_secs.to_string()).map_err(|e| e.to_string())?;
    db::set_config(BREAK_KEY, &cfg.break_secs.to_string()).map_err(|e| e.to_string())?;
    db::set_config(CYCLES_KEY, &cfg.cycles.to_string()).map_err(|e| e.to_string())?;
    db::set_config(STARTED_KEY, &now.to_string()).map_err(|e| e.to_string())?;
    let _ = db::bump_state_revision();
    crate::dnd::sync_focus_dnd(true);
    Ok(status_at(now, now, cfg))
}

/// Stops the session. Refused while Anti-Burla is active (it would be a way around blocks).
pub fn stop() -> Result<(), String> {
    if crate::engine::get_anti_cheat_state().is_active {
        return Err("anti_cheat".into());
    }
    db::set_config(STARTED_KEY, "0").map_err(|e| e.to_string())?;
    let _ = db::bump_state_revision();
    crate::dnd::sync_focus_dnd(false);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CFG: PomodoroConfig = PomodoroConfig { focus_secs: 1500, break_secs: 300, cycles: 4 };
    const T0: i64 = 1_000_000;

    #[test]
    fn not_started_is_off() {
        assert_eq!(status_at(0, T0, CFG).phase, Phase::Off);
    }

    #[test]
    fn starts_in_focus_cycle_one() {
        let s = status_at(T0, T0, CFG);
        assert_eq!((s.phase, s.cycle, s.total_cycles, s.remaining_secs), (Phase::Focus, 1, 4, 1500));
        assert_eq!(s.phase_ends_utc, T0 + 1500);
    }

    #[test]
    fn exact_boundaries() {
        assert_eq!(status_at(T0, T0 + 1499, CFG).phase, Phase::Focus);
        let b = status_at(T0, T0 + 1500, CFG);
        assert_eq!((b.phase, b.cycle, b.remaining_secs), (Phase::Break, 1, 300));
        let f2 = status_at(T0, T0 + 1800, CFG);
        assert_eq!((f2.phase, f2.cycle, f2.remaining_secs), (Phase::Focus, 2, 1500));
    }

    #[test]
    fn last_cycle_has_no_break_and_then_off() {
        // 3 full periods (3 × 1800) + last focus (1500) = 6900.
        let last = status_at(T0, T0 + 5400, CFG);
        assert_eq!((last.phase, last.cycle), (Phase::Focus, 4));
        assert_eq!(status_at(T0, T0 + 6899, CFG).phase, Phase::Focus);
        assert_eq!(status_at(T0, T0 + 6900, CFG).phase, Phase::Off);
        assert_eq!(status_at(T0, T0 + 100_000, CFG).phase, Phase::Off);
    }

    #[test]
    fn clock_before_start_counts_as_start() {
        let s = status_at(T0, T0 - 500, CFG);
        assert_eq!((s.phase, s.cycle, s.remaining_secs), (Phase::Focus, 1, 1500));
    }

    #[test]
    fn single_cycle_session() {
        let one = PomodoroConfig { cycles: 1, ..CFG };
        assert_eq!(status_at(T0, T0 + 1499, one).phase, Phase::Focus);
        assert_eq!(status_at(T0, T0 + 1500, one).phase, Phase::Off);
    }

    #[test]
    fn validation_limits() {
        assert!(validate(CFG).is_ok());
        assert!(validate(PomodoroConfig { focus_secs: 59, ..CFG }).is_err());
        assert!(validate(PomodoroConfig { break_secs: 3601, ..CFG }).is_err());
        assert!(validate(PomodoroConfig { cycles: 0, ..CFG }).is_err());
        assert!(validate(PomodoroConfig { cycles: 13, ..CFG }).is_err());
    }

    #[test]
    fn start_stop_round_trip_with_db() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir().join(format!(
            "chronos_pomodoro_test_{}.db",
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        assert!(db::init_db(db_file.to_str().unwrap()).is_ok());

        assert_eq!(current_at(T0).phase, Phase::Off);
        start(CFG, T0).unwrap();
        assert!(is_focus_active(T0 + 10));
        assert!(!is_focus_active(T0 + 1600)); // break
        assert_eq!(current_at(T0 + 1600).phase, Phase::Break);

        // Anti-Burla active → stop refused, session keeps running.
        db::set_config("anti_cheat_mode", "CHALLENGE").unwrap();
        assert_eq!(stop().unwrap_err(), "anti_cheat");
        assert!(is_focus_active(T0 + 10));

        db::set_config("anti_cheat_mode", "OFF").unwrap();
        stop().unwrap();
        assert_eq!(current_at(T0 + 10).phase, Phase::Off);

        let _ = std::fs::remove_file(db_file);
    }
}
