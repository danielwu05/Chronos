//! Relaunches the Chronos desktop app when its process is killed.
//!
//! The app records `{pid, exe}` in `~/.local/share/chronos/app.json` at startup. The
//! `chronos_proxy` daemon (a `Restart=always` systemd user service) checks it every few
//! seconds and relaunches `exe --background` when that pid is gone, unless the
//! `.uninstalling` marker exists. The app, in turn, keeps the daemon running.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const RESPAWN_MIN_INTERVAL_SECS: u64 = 20;
const RESPAWN_MAX_INTERVAL_SECS: u64 = 300;
const HEALTHY_UPTIME_SECS: u64 = 300;
pub const GUARD_BUNDLE_APP_PATH: &str = "/usr/local/lib/chronos/bundle/chronos_app";

/// Resolves `(known_pid, executable_path)` from `app.json`, falling back to
/// `bundle_app` when `app.json` is missing/corrupt or points to a non-existent file.
pub fn resolve_app_target(app_json: &Path, bundle_app: &Path) -> Option<(u32, PathBuf)> {
    if let Ok(raw) = std::fs::read_to_string(app_json) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
            let pid = v.get("pid").and_then(|p| p.as_u64()).unwrap_or(0) as u32;
            if let Some(exe) = v.get("exe").and_then(|e| e.as_str()).map(PathBuf::from) {
                if exe.is_file() {
                    return Some((pid, exe));
                }
            }
        }
    }
    if bundle_app.is_file() {
        return Some((0, bundle_app.to_path_buf()));
    }
    None
}

fn data_dir() -> PathBuf {
    crate::profile::data_dir()
}

#[derive(Debug)]
struct WatchdogState {
    last_spawn: Option<Instant>,
    alive_since: Option<Instant>,
    backoff_secs: u64,
}

impl WatchdogState {
    const fn new() -> Self {
        Self {
            last_spawn: None,
            alive_since: None,
            backoff_secs: RESPAWN_MIN_INTERVAL_SECS,
        }
    }
}

static WATCHDOG_STATE: Mutex<WatchdogState> = Mutex::new(WatchdogState::new());

fn spawn_app(exe: &Path) -> bool {
    let unit_suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    // A transient unit gets the session environment from the user manager and is not
    // killed when this daemon restarts (it is outside our cgroup).
    let systemd_ok = std::process::Command::new("systemd-run")
        .args(["--user", "--collect", "--quiet", "--unit"])
        .arg(format!("chronos-app-{unit_suffix}"))
        .arg(exe)
        .arg("--background")
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    let spawned = if systemd_ok {
        true
    } else {
        std::process::Command::new(exe)
            .arg("--background")
            .spawn()
            .is_ok()
    };
    if spawned {
        eprintln!("chronos watchdog: relaunched app {}", exe.display());
    }
    spawned
}

fn ensure_app_running_with(
    state: &mut WatchdogState,
    is_dev: bool,
    is_alive: bool,
    now: Instant,
    spawn: &mut dyn FnMut() -> bool,
) -> bool {
    // Dev builds can be closed normally and are never relaunched.
    if is_dev {
        return false;
    }
    if is_alive {
        let since = *state.alive_since.get_or_insert(now);
        if now.saturating_duration_since(since) >= Duration::from_secs(HEALTHY_UPTIME_SECS) {
            state.backoff_secs = RESPAWN_MIN_INTERVAL_SECS;
            state.last_spawn = None;
        }
        return false;
    }
    state.alive_since = None;
    if let Some(last) = state.last_spawn {
        if now.saturating_duration_since(last) < Duration::from_secs(state.backoff_secs) {
            return false;
        }
    }
    if !spawn() {
        return false;
    }
    let was_first_spawn = state.last_spawn.is_none();
    state.last_spawn = Some(now);
    if !was_first_spawn {
        state.backoff_secs = (state.backoff_secs * 2).min(RESPAWN_MAX_INTERVAL_SECS);
    }
    true
}

/// Checks the app and relaunches it in the background if needed. Returns true if a
/// relaunch was attempted and succeeded.
pub fn ensure_app_running() -> bool {
    if crate::profile::is_dev() {
        return false;
    }
    let dir = data_dir();
    if dir.join(".uninstalling").exists() {
        return false;
    }
    let Some((pid, exe)) = resolve_app_target(&dir.join("app.json"), Path::new(GUARD_BUNDLE_APP_PATH)) else {
        return false;
    };
    let alive = if pid > 0 {
        app_is_alive(pid, &exe)
    } else {
        crate::platform::current().process_info().is_exe_running(&exe)
    };
    if !exe.is_file() || !graphical_session_available() {
        return false;
    }
    let now = Instant::now();
    let mut state = WATCHDOG_STATE.lock().unwrap_or_else(|e| e.into_inner());
    ensure_app_running_with(&mut state, false, alive, now, &mut || spawn_app(&exe))
}

/// True when `pid` is alive and still runs `exe` (guards against pid reuse).
pub fn app_is_alive(pid: u32, exe: &Path) -> bool {
    let Ok(Some(target)) = crate::platform::current().process_info().exe_path(pid) else {
        return false;
    };
    let canon_exe = std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
    let target_str = target.to_string_lossy();
    // A replaced binary (rebuild/update) shows up as "<path> (deleted)".
    target == canon_exe || target_str.trim_end_matches(" (deleted)") == canon_exe.to_string_lossy()
}

fn graphical_session_available() -> bool {
    if std::env::var("WAYLAND_DISPLAY").is_ok() || std::env::var("DISPLAY").is_ok() {
        return true;
    }
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
    std::fs::read_dir(&runtime)
        .map(|it| it.flatten().any(|e| e.file_name().to_string_lossy().starts_with("wayland-")))
        .unwrap_or(false)
}



#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_app_is_alive_checks_pid_and_exe() {
        let me = std::process::id();
        let my_exe = std::env::current_exe().unwrap();
        assert!(app_is_alive(me, &my_exe));
        assert!(!app_is_alive(me, Path::new("/usr/bin/definitely-not-chronos")), "pid reuse guard");
        assert!(!app_is_alive(u32::MAX - 7, &my_exe), "dead pid");
    }

    #[test]
    fn test_2a_resolve_app_target_falls_back_to_bundle() {
        let dir = std::env::temp_dir().join(format!("chronos_watchdog_2a_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let app_json = dir.join("app.json");
        let bundle_app = dir.join("bundle/chronos_app");
        std::fs::create_dir_all(bundle_app.parent().unwrap()).unwrap();
        std::fs::write(&bundle_app, b"#!/bin/sh\n").unwrap();

        // Missing app.json -> bundle fallback
        assert_eq!(
            resolve_app_target(&app_json, &bundle_app),
            Some((0, bundle_app.clone()))
        );

        // Deleted exe referenced in app.json -> bundle fallback
        let deleted_home_exe = dir.join("home_deleted/chronos_app");
        std::fs::write(
            &app_json,
            format!(r#"{{"pid": 1234, "exe": "{}"}}"#, deleted_home_exe.display()),
        )
        .unwrap();
        assert_eq!(
            resolve_app_target(&app_json, &bundle_app),
            Some((0, bundle_app.clone()))
        );

        // Existing exe in app.json -> keeps app.json target
        let home_exe = dir.join("home_ok/chronos_app");
        std::fs::create_dir_all(home_exe.parent().unwrap()).unwrap();
        std::fs::write(&home_exe, b"#!/bin/sh\n").unwrap();
        std::fs::write(
            &app_json,
            format!(r#"{{"pid": 4321, "exe": "{}"}}"#, home_exe.display()),
        )
        .unwrap();
        assert_eq!(
            resolve_app_target(&app_json, &bundle_app),
            Some((4321, home_exe))
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_watchdog_a_monotonic_ignores_wall_clock_rollback() {
        let mut state = WatchdogState::new();
        let base = Instant::now();
        let mut spawns = 0;

        assert!(ensure_app_running_with(&mut state, false, false, base, &mut || {
            spawns += 1;
            true
        }));
        assert_eq!(spawns, 1);

        // Even if wall clock were rolled back 1h, monotonic Instant advances +20s and relaunches.
        assert!(ensure_app_running_with(
            &mut state,
            false,
            false,
            base + Duration::from_secs(20),
            &mut || {
                spawns += 1;
                true
            }
        ));
        assert_eq!(spawns, 2);
    }

    #[test]
    fn test_watchdog_b_exponential_backoff_caps_at_300s() {
        let mut state = WatchdogState::new();
        let mut t = Instant::now();
        let mut spawns = 0;

        // Initial launch at t=0.
        assert!(ensure_app_running_with(&mut state, false, false, t, &mut || {
            spawns += 1;
            true
        }));

        for expected_wait in [20u64, 40, 80, 160, 300, 300] {
            assert!(!ensure_app_running_with(
                &mut state,
                false,
                false,
                t + Duration::from_secs(expected_wait - 1),
                &mut || {
                    spawns += 1;
                    true
                }
            ));
            t += Duration::from_secs(expected_wait);
            assert!(ensure_app_running_with(&mut state, false, false, t, &mut || {
                spawns += 1;
                true
            }));
        }
        assert_eq!(spawns, 7);
    }

    #[test]
    fn test_watchdog_c_healthy_uptime_resets_backoff_to_20s() {
        let mut state = WatchdogState::new();
        let mut t = Instant::now();

        assert!(ensure_app_running_with(&mut state, false, false, t, &mut || true));
        t += Duration::from_secs(20);
        assert!(ensure_app_running_with(&mut state, false, false, t, &mut || true));
        assert_eq!(state.backoff_secs, 40);

        // App stays alive for >= 5 min (300s).
        assert!(!ensure_app_running_with(&mut state, false, true, t, &mut || true));
        t += Duration::from_secs(300);
        assert!(!ensure_app_running_with(&mut state, false, true, t, &mut || true));
        assert_eq!(state.backoff_secs, 20);

        // Dies -> relaunches immediately, then next wait is 20s (not 40s).
        assert!(ensure_app_running_with(&mut state, false, false, t, &mut || true));
        assert!(!ensure_app_running_with(
            &mut state,
            false,
            false,
            t + Duration::from_secs(19),
            &mut || true
        ));
        assert!(ensure_app_running_with(
            &mut state,
            false,
            false,
            t + Duration::from_secs(20),
            &mut || true
        ));
    }

    #[test]
    fn test_watchdog_d_failed_spawn_retries_next_cycle_without_waiting() {
        let mut state = WatchdogState::new();
        let t = Instant::now();
        let mut attempts = 0;

        assert!(!ensure_app_running_with(&mut state, false, false, t, &mut || {
            attempts += 1;
            false
        }));
        assert_eq!(attempts, 1);
        assert!(state.last_spawn.is_none());

        // Next cycle (1s later) retries immediately without waiting 20s.
        assert!(ensure_app_running_with(
            &mut state,
            false,
            false,
            t + Duration::from_secs(1),
            &mut || {
                attempts += 1;
                true
            }
        ));
        assert_eq!(attempts, 2);
        assert!(state.last_spawn.is_some());
    }

    #[test]
    fn test_watchdog_e_dev_profile_never_relaunches() {
        let mut state = WatchdogState::new();
        let t = Instant::now();
        let mut spawns = 0;

        assert!(!ensure_app_running_with(&mut state, true, false, t, &mut || {
            spawns += 1;
            true
        }));
        assert_eq!(spawns, 0);
    }
}
