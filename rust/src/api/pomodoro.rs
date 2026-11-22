//! Pomodoro API for the app (see `crate::pomodoro`).

use crate::pomodoro::{self, PomodoroConfig, PomodoroStatus};

pub struct PomodoroStateDto {
    /// "OFF", "FOCUS" or "BREAK".
    pub phase: String,
    /// 1-based (0 when off).
    pub cycle: u32,
    pub total_cycles: u32,
    pub remaining_seconds: i64,
    pub focus_minutes: u32,
    pub break_minutes: u32,
}

pub struct PomodoroActionResult {
    pub success: bool,
    /// "", or an error code: "anti_cheat", "focus", "break", "cycles", or a storage error.
    pub error: String,
    pub state: PomodoroStateDto,
}

fn dto(s: PomodoroStatus) -> PomodoroStateDto {
    let cfg = pomodoro::stored_config();
    PomodoroStateDto {
        phase: s.phase.as_str().to_string(),
        cycle: s.cycle,
        total_cycles: s.total_cycles,
        remaining_seconds: s.remaining_secs,
        focus_minutes: (cfg.focus_secs / 60) as u32,
        break_minutes: (cfg.break_secs / 60) as u32,
    }
}

pub fn get_pomodoro_state() -> PomodoroStateDto {
    dto(pomodoro::current())
}

pub fn start_pomodoro(focus_minutes: u32, break_minutes: u32, cycles: u32) -> PomodoroActionResult {
    let cfg = PomodoroConfig {
        focus_secs: focus_minutes as i64 * 60,
        break_secs: break_minutes as i64 * 60,
        cycles,
    };
    match pomodoro::start(cfg, crate::trusted_time::now_secs()) {
        Ok(s) => {
            crate::api::simple::trigger_daemon_nudge();
            PomodoroActionResult { success: true, error: String::new(), state: dto(s) }
        }
        Err(e) => PomodoroActionResult { success: false, error: e, state: get_pomodoro_state() },
    }
}

pub fn stop_pomodoro() -> PomodoroActionResult {
    match pomodoro::stop() {
        Ok(()) => {
            crate::api::simple::trigger_daemon_nudge();
            PomodoroActionResult { success: true, error: String::new(), state: get_pomodoro_state() }
        }
        Err(e) => PomodoroActionResult { success: false, error: e, state: get_pomodoro_state() },
    }
}
