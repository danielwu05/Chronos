//! Flutter bridge for grayscale (manual and scheduled "hora de desacelerar").

use crate::api::simple::{trigger_daemon_nudge, ActionFeedback};
use crate::grayscale::{self, GrayscaleConfig, GrayscaleMode, GrayscaleScope};

#[derive(Debug, Clone)]
pub struct GrayscaleConfigDto {
    /// `"off"`, `"manual"`, or `"scheduled"`.
    pub mode: String,
    /// `"browser"` or `"system"`.
    pub scope: String,
    /// Target wind-down hour (`0..23`).
    pub schedule_hour: u8,
    /// Target wind-down minute (`0..59`).
    pub schedule_minute: u8,
    /// Ramp duration before target time in minutes (default 60).
    pub transition_minutes: u16,
    /// Scheduled end hour (`0..23`, default 6).
    pub end_hour: u8,
    /// Scheduled end minute (`0..59`, default 0).
    pub end_minute: u8,
    /// Whether system-wide screen shader is supported on this platform/session.
    pub system_supported: bool,
    /// Current effective grayscale intensity (`0.0..=1.0`).
    pub current_intensity: f64,
}

fn to_dto(cfg: &GrayscaleConfig) -> GrayscaleConfigDto {
    let now_m = grayscale::local_minutes_now();
    GrayscaleConfigDto {
        mode: cfg.mode.as_str().to_string(),
        scope: cfg.scope.as_str().to_string(),
        schedule_hour: cfg.schedule_hour,
        schedule_minute: cfg.schedule_minute,
        transition_minutes: cfg.transition_minutes,
        end_hour: cfg.end_hour,
        end_minute: cfg.end_minute,
        system_supported: grayscale::is_system_supported(),
        current_intensity: grayscale::intensity_at_minutes(cfg, now_m),
    }
}

pub fn get_grayscale_config() -> GrayscaleConfigDto {
    to_dto(&grayscale::get_config())
}

pub fn set_grayscale_config(config: GrayscaleConfigDto) -> ActionFeedback {
    let next = GrayscaleConfig {
        mode: GrayscaleMode::parse(&config.mode),
        scope: GrayscaleScope::parse(&config.scope),
        schedule_hour: config.schedule_hour,
        schedule_minute: config.schedule_minute,
        transition_minutes: config.transition_minutes,
        end_hour: config.end_hour,
        end_minute: config.end_minute,
    };
    let anti_cheat = crate::engine::get_anti_cheat_state().is_active;
    match grayscale::set_config_checked(&next, anti_cheat) {
        Ok(_) => {
            #[cfg(target_os = "windows")]
            grayscale::apply_current_from("api", true);
            trigger_daemon_nudge();
            ActionFeedback {
                success: true,
                message: crate::i18n::tr_msg("Configuração de tons de cinza salva."),
            }
        }
        Err(msg) => ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&msg),
        },
    }
}

/// Restores system screen shader to normal colors if Chronos activated grayscale.
#[flutter_rust_bridge::frb(sync)]
pub fn restore_system_grayscale() {
    grayscale::restore_system();
}
