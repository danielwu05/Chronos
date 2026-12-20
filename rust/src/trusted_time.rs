//! Trusted wall clock. The root vault (`chronos_vault sync`) tracks system time against
//! the boot clock (and the network `Date` header) and stores a correction offset when
//! the clock is changed; the engine uses `now_secs()` = system time + that offset, so
//! moving the clock neither ends a Nuke early nor resets the daily quota.

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

/// A jump bigger than this (seconds) between wall clock and boot clock is a clock change.
pub const CLOCK_JUMP_TOLERANCE_S: i64 = 120;
/// Network time disagreement that triggers a correction.
pub const NETWORK_TOLERANCE_S: i64 = 300;
/// Minimum interval between network time checks (seconds).
pub const NETWORK_CHECK_EVERY_S: i64 = 1800;
/// File name of the Windows guard-maintained clock state in `%ProgramData%\Chronos`.
pub const WINDOWS_CLOCK_STATE_FILE: &str = "clock_state.json";

pub fn system_now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

static OFFSET_CACHE: Mutex<(i64, i64)> = Mutex::new((i64::MIN, 0)); // (read at, offset)
static HAS_RUNTIME_OFFSET: AtomicBool = AtomicBool::new(false);
static RUNTIME_OFFSET: AtomicI64 = AtomicI64::new(0);
static DEV_OFFSET_CACHE: Mutex<Option<(std::time::Instant, i64)>> = Mutex::new(None);

const DEV_TIME_OFFSET_FILENAME: &str = "dev_time_offset_secs";

fn dev_time_offset_path() -> std::path::PathBuf {
    crate::profile::data_dir().join(DEV_TIME_OFFSET_FILENAME)
}

fn read_dev_time_offset_from_disk() -> i64 {
    std::fs::read_to_string(dev_time_offset_path())
        .ok()
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(0)
}

fn write_dev_time_offset_to_disk(offset: i64) {
    let path = dev_time_offset_path();
    if offset == 0 {
        let _ = std::fs::remove_file(&path);
        return;
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&path, offset.to_string());
}

/// Clears the in-process cache for the dev time offset so the next read hits disk.
pub fn clear_dev_time_offset_cache() {
    *DEV_OFFSET_CACHE.lock() = None;
}

/// Dev-only simulated time offset (seconds), persisted in `data_dir` so app and
/// daemon share it, with a ~1 s in-process cache. Always 0 in release.
pub fn dev_time_offset_secs() -> i64 {
    if !crate::profile::is_dev() {
        return 0;
    }
    {
        let cache = DEV_OFFSET_CACHE.lock();
        if let Some((read_at, val)) = *cache {
            if read_at.elapsed() < std::time::Duration::from_secs(1) {
                return val;
            }
        }
    }
    let val = read_dev_time_offset_from_disk();
    *DEV_OFFSET_CACHE.lock() = Some((std::time::Instant::now(), val));
    val
}

/// Adds `delta_secs` to the dev-only simulated time offset and persists it.
/// No-op (returns 0) in release.
pub fn add_dev_time_offset_secs(delta_secs: i64) -> i64 {
    if !crate::profile::is_dev() {
        return 0;
    }
    let next = read_dev_time_offset_from_disk().saturating_add(delta_secs);
    write_dev_time_offset_to_disk(next);
    *DEV_OFFSET_CACHE.lock() = Some((std::time::Instant::now(), next));
    next
}

/// Resets the dev-only simulated time offset to 0.
pub fn reset_dev_time_offset() {
    if !crate::profile::is_dev() {
        return;
    }
    write_dev_time_offset_to_disk(0);
    *DEV_OFFSET_CACHE.lock() = Some((std::time::Instant::now(), 0));
}

/// Sets an in-process clock correction offset (used on Android where there is no root vault).
pub fn set_runtime_offset(offset: i64) {
    RUNTIME_OFFSET.store(offset, Ordering::Release);
    HAS_RUNTIME_OFFSET.store(true, Ordering::Release);
    *OFFSET_CACHE.lock() = (system_now_secs(), offset);
}

/// Clears the runtime clock correction offset (falling back to vault state).
pub fn clear_runtime_offset() {
    HAS_RUNTIME_OFFSET.store(false, Ordering::Release);
    RUNTIME_OFFSET.store(0, Ordering::Release);
    *OFFSET_CACHE.lock() = (i64::MIN, 0);
}

/// Reads and parses `clock_state.json`, returning `ClockState::default()` if missing or corrupt.
pub fn read_clock_state_file(path: &std::path::Path) -> ClockState {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Reads the trusted clock offset from `%ProgramData%\Chronos\clock_state.json` (Windows),
/// returning `0` in dev profile or when missing/corrupt.
pub fn read_windows_clock_offset_from(store_dir: &std::path::Path, is_dev: bool) -> i64 {
    if is_dev {
        return 0;
    }
    read_clock_state_file(&store_dir.join(WINDOWS_CLOCK_STATE_FILE)).offset
}

fn read_platform_offset() -> i64 {
    #[cfg(windows)]
    {
        if crate::profile::is_dev()
            || (cfg!(test)
                && std::env::var_os("CHRONOS_PROGRAM_DATA_DIR")
                    .filter(|v| !v.is_empty())
                    .is_none())
        {
            return 0;
        }
        let dir = crate::platform::windows::guard::windows_program_data_dir();
        read_windows_clock_offset_from(&dir, false)
    }
    #[cfg(not(windows))]
    {
        crate::vault::read_published_state()
            .map(|s| s.clock.offset)
            .unwrap_or(0)
    }
}

/// Correction offset published by the root vault (or Windows guard clock_state / runtime Android tracker).
pub fn offset_secs() -> i64 {
    if HAS_RUNTIME_OFFSET.load(Ordering::Acquire) {
        return RUNTIME_OFFSET.load(Ordering::Acquire);
    }
    let now = system_now_secs();
    {
        let c = OFFSET_CACHE.lock();
        if c.0 != i64::MIN && (now - c.0).abs() < 5 {
            return c.1;
        }
    }
    let offset = read_platform_offset();
    *OFFSET_CACHE.lock() = (now, offset);
    offset
}

/// Trusted "now" (unix seconds).
pub fn now_secs() -> i64 {
    system_now_secs() + offset_secs() + dev_time_offset_secs()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ClockState {
    #[serde(default)]
    pub boot_id: String,
    /// Raw system time at the last check.
    #[serde(default)]
    pub last_wall: i64,
    /// Boot clock (/proc/uptime, includes suspend) at the last check.
    #[serde(default)]
    pub last_uptime: f64,
    /// trusted = wall + offset
    #[serde(default)]
    pub offset: i64,
    /// Highest trusted time seen (time never goes back across reboots).
    #[serde(default)]
    pub last_trusted: i64,
    #[serde(default)]
    pub last_network_check: i64,
}

/// Advances the clock state with a new reading; returns a description when the system
/// clock was moved (the offset then compensates it).
pub fn advance(prev: &ClockState, boot_id: &str, wall: i64, uptime: f64) -> (ClockState, Option<String>) {
    let mut s = prev.clone();
    let mut event = None;
    let valid_reading = !boot_id.is_empty() && uptime.is_finite() && uptime > 0.0;
    if !valid_reading {
        if prev.boot_id.is_empty() && prev.last_trusted == 0 && prev.last_wall == 0 {
            return (
                ClockState {
                    boot_id: boot_id.to_string(),
                    last_wall: wall,
                    last_uptime: 0.0,
                    offset: 0,
                    last_trusted: wall,
                    last_network_check: 0,
                },
                None,
            );
        }
        // Keep prior boot_id, last_wall, last_uptime, and offset intact on failed/zero reads,
        // while still preventing the trusted clock from moving backwards.
        let trusted = wall + s.offset;
        if prev.last_trusted > 0 && trusted < prev.last_trusted - CLOCK_JUMP_TOLERANCE_S {
            let back = prev.last_trusted - trusted;
            s.offset += back;
            event = Some(format!("Relógio voltou {} desde a última sessão", human_duration(back)));
        }
        return (s, event);
    }

    if prev.boot_id.is_empty() {
        s.boot_id = boot_id.to_string();
        if prev.last_trusted > 0 {
            let trusted = wall + s.offset;
            if trusted < prev.last_trusted - CLOCK_JUMP_TOLERANCE_S {
                let back = prev.last_trusted - trusted;
                s.offset += back;
                event = Some(format!("Relógio voltou {} desde a última sessão", human_duration(back)));
            }
            s.last_trusted = s.last_trusted.max(wall + s.offset);
        } else {
            s.offset = 0;
            s.last_trusted = wall;
        }
        s.last_wall = wall;
        s.last_uptime = uptime;
        return (s, event);
    }

    let fast_windows_reboot = prev.boot_id == boot_id
        && ((parse_windows_boot_secs(boot_id).is_some() && uptime + 1.0 < prev.last_uptime)
            || (is_windows_registry_boot_id(boot_id) && uptime < prev.last_uptime));
    let same_boot = !fast_windows_reboot
        && (prev.boot_id == boot_id || same_windows_boot(&prev.boot_id, boot_id, prev.last_uptime, uptime));

    if same_boot {
        let expected = prev.last_wall + (uptime - prev.last_uptime).round() as i64;
        let delta = wall - expected;
        if delta.abs() > CLOCK_JUMP_TOLERANCE_S {
            s.offset -= delta;
            event = Some(format!(
                "Relógio do sistema {} em {}",
                if delta > 0 { "adiantado" } else { "atrasado" },
                human_duration(delta.abs())
            ));
        }
    } else {
        // New boot: time can't be earlier than what was already seen.
        let trusted = wall + s.offset;
        if trusted < prev.last_trusted - CLOCK_JUMP_TOLERANCE_S {
            let back = prev.last_trusted - trusted;
            s.offset += back;
            event = Some(format!("Relógio voltou {} desde a última sessão", human_duration(back)));
        }
        s.boot_id = boot_id.to_string();
    }
    s.last_wall = wall;
    s.last_uptime = uptime;
    s.last_trusted = s.last_trusted.max(wall + s.offset);
    (s, event)
}

/// Advances the clock state using a monotonic boot-relative reference in milliseconds
/// (such as Android `SystemClock.elapsedRealtime()`).
///
/// If `elapsed_ms` drops below `prev.last_uptime` while `boot_id` appears unchanged
/// (for instance when `BOOT_COUNT` is unavailable), forces a new-boot check so
/// `last_trusted` is preserved across reboots.
pub fn advance_monotonic(
    prev: &ClockState,
    boot_id: &str,
    wall: i64,
    elapsed_ms: i64,
) -> (ClockState, Option<String>) {
    let uptime = (elapsed_ms.max(0) as f64) / 1000.0;
    if !prev.boot_id.is_empty() && prev.boot_id == boot_id && uptime + 1.0 < prev.last_uptime {
        let mut prev_boot = prev.clone();
        prev_boot.boot_id = format!("{boot_id}#prev");
        return advance(&prev_boot, boot_id, wall, uptime);
    }
    advance(prev, boot_id, wall, uptime)
}

/// Applies a network time reading (ground truth).
pub fn apply_network(prev: &ClockState, wall: i64, network: i64) -> (ClockState, Option<String>) {
    let mut s = prev.clone();
    s.last_network_check = wall;
    let trusted = wall + s.offset;
    if (trusted - network).abs() > NETWORK_TOLERANCE_S {
        let old = s.offset;
        s.offset = network - wall;
        s.last_trusted = network;
        let drift = network - (wall + old);
        // A wrong system clock without an earlier correction is a manual change.
        if (network - wall).abs() > NETWORK_TOLERANCE_S {
            return (
                s,
                Some(format!(
                    "Relógio do sistema difere da hora da internet em {}",
                    human_duration(drift.abs())
                )),
            );
        }
    }
    (s, None)
}

/// Runs one trusted-clock sync round (boot-clock jump detection + periodic network check
/// with 5-minute retry on network failure).
pub fn sync_clock<F, E>(
    prev: &ClockState,
    wall: i64,
    boot_id: &str,
    uptime: f64,
    fetch_net: F,
) -> (ClockState, Vec<String>)
where
    F: FnOnce() -> Result<i64, E>,
{
    let mut events = Vec::new();
    let (mut clock, ev) = advance(prev, boot_id, wall, uptime);
    if let Some(e) = ev {
        events.push(e);
    }
    if wall - clock.last_network_check > NETWORK_CHECK_EVERY_S
        || clock.last_network_check > wall + 60
    {
        match fetch_net() {
            Ok(t) => {
                let (c2, ev2) = apply_network(&clock, wall, t);
                clock = c2;
                if let Some(e) = ev2 {
                    events.push(e);
                }
            }
            Err(_) => {
                clock.last_network_check = wall - NETWORK_CHECK_EVERY_S + 300;
            }
        }
    }
    (clock, events)
}

fn human_duration(secs: i64) -> String {
    if secs >= 86400 {
        format!("{} dia(s)", secs / 86400)
    } else if secs >= 3600 {
        format!("{} h", secs / 3600)
    } else if secs >= 60 {
        format!("{} min", secs / 60)
    } else {
        format!("{secs} s")
    }
}

#[cfg(windows)]
static WIN_BOOT_ID: Mutex<Option<(String, f64)>> = Mutex::new(None);
#[cfg(windows)]
static WARNED_BOOT_ID_FALLBACK: AtomicBool = AtomicBool::new(false);

fn is_windows_registry_boot_id(boot_id: &str) -> bool {
    boot_id.starts_with("winboot-")
}

fn parse_windows_boot_secs(boot_id: &str) -> Option<i64> {
    boot_id.strip_prefix("win-")?.parse::<i64>().ok()
}

fn same_windows_boot(prev_id: &str, new_id: &str, prev_uptime: f64, new_uptime: f64) -> bool {
    if new_uptime + 1.0 < prev_uptime {
        return false;
    }
    let (Some(a), Some(b)) = (parse_windows_boot_secs(prev_id), parse_windows_boot_secs(new_id)) else {
        return false;
    };
    (b - a).abs() <= CLOCK_JUMP_TOLERANCE_S
}

/// Computes a Windows boot identifier from wall clock (unix seconds) and uptime (seconds),
/// rounded to the nearest minute. Returns an empty string on invalid or zero uptime.
pub fn windows_boot_id(wall_secs: i64, uptime_secs: f64) -> String {
    if !uptime_secs.is_finite() || uptime_secs <= 0.0 {
        return String::new();
    }
    let boot_secs = wall_secs.saturating_sub(uptime_secs.round() as i64);
    let rounded = boot_secs.saturating_add(30).div_euclid(60).saturating_mul(60);
    format!("win-{rounded}")
}

/// Resolves the Windows boot identifier for a running session, keeping it anchored
/// across wall-clock jumps while uptime increases monotonically, and resetting it
/// if uptime drops (reboot).
pub fn resolve_windows_boot_id(
    anchored: &mut Option<(String, f64)>,
    wall_secs: i64,
    uptime_secs: f64,
) -> String {
    if !uptime_secs.is_finite() || uptime_secs <= 0.0 {
        return String::new();
    }
    if let Some((ref id, prev_u)) = *anchored {
        if uptime_secs + 1.0 >= prev_u {
            let id = id.clone();
            *anchored = Some((id.clone(), uptime_secs));
            return id;
        }
    }
    let id = windows_boot_id(wall_secs, uptime_secs);
    if !id.is_empty() {
        *anchored = Some((id.clone(), uptime_secs));
    }
    id
}

fn no_registry_boot_id() -> Option<String> {
    None
}

/// Stateful trusted-clock tracker using injectable wall-clock, uptime, and optional boot_id sources.
pub struct TrustedClockSession<W, U, B = fn() -> Option<String>> {
    pub state: ClockState,
    anchored_boot: Option<(String, f64)>,
    wall_fn: W,
    uptime_fn: U,
    boot_id_fn: B,
}

impl<W, U> TrustedClockSession<W, U, fn() -> Option<String>>
where
    W: FnMut() -> i64,
    U: FnMut() -> f64,
{
    pub fn new(initial_state: ClockState, wall_fn: W, uptime_fn: U) -> Self {
        Self::with_boot_id(initial_state, wall_fn, uptime_fn, no_registry_boot_id)
    }
}

impl<W, U, B> TrustedClockSession<W, U, B>
where
    W: FnMut() -> i64,
    U: FnMut() -> f64,
    B: FnMut() -> Option<String>,
{
    pub fn with_boot_id(
        initial_state: ClockState,
        wall_fn: W,
        uptime_fn: U,
        boot_id_fn: B,
    ) -> Self {
        Self {
            state: initial_state,
            anchored_boot: None,
            wall_fn,
            uptime_fn,
            boot_id_fn,
        }
    }

    pub fn tick(&mut self) -> Option<String> {
        let wall = (self.wall_fn)();
        let uptime = (self.uptime_fn)();
        let boot_id = match (self.boot_id_fn)() {
            Some(id) => id,
            None => resolve_windows_boot_id(&mut self.anchored_boot, wall, uptime),
        };
        let (next, event) = advance(&self.state, &boot_id, wall, uptime);
        self.state = next;
        if parse_windows_boot_secs(&self.state.boot_id).is_some()
            && uptime.is_finite()
            && uptime > 0.0
        {
            self.anchored_boot = Some((self.state.boot_id.clone(), uptime));
        }
        event
    }

    pub fn now_secs(&mut self) -> i64 {
        (self.wall_fn)() + self.state.offset
    }

    pub fn apply_network(&mut self, network_secs: i64) -> Option<String> {
        let wall = (self.wall_fn)();
        let (next, event) = apply_network(&self.state, wall, network_secs);
        self.state = next;
        event
    }
}

#[cfg(windows)]
fn read_windows_registry_boot_id() -> Option<u32> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
        REG_DWORD, REG_VALUE_TYPE,
    };

    const SUBKEY: &str =
        r"SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management\PrefetchParameters";
    const VALUE_NAME: &str = "BootId";

    let subkey_w: Vec<u16> = SUBKEY.encode_utf16().chain(Some(0)).collect();
    let value_w: Vec<u16> = VALUE_NAME.encode_utf16().chain(Some(0)).collect();

    let mut hkey = HKEY::default();
    let open_err = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey_w.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
    };
    if open_err.0 != 0 {
        return None;
    }

    let mut val_type = REG_VALUE_TYPE::default();
    let mut val = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let query_err = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(value_w.as_ptr()),
            None,
            Some(&mut val_type),
            Some(&mut val as *mut u32 as *mut u8),
            Some(&mut size),
        )
    };
    let _ = unsafe { RegCloseKey(hkey) };

    if query_err.0 == 0 && val_type == REG_DWORD && size == std::mem::size_of::<u32>() as u32 {
        Some(val)
    } else {
        None
    }
}

pub fn read_boot_id() -> String {
    #[cfg(target_os = "android")]
    {
        return String::new();
    }
    #[cfg(windows)]
    {
        if let Some(boot_id) = read_windows_registry_boot_id() {
            return format!("winboot-{boot_id}");
        }
        if !WARNED_BOOT_ID_FALLBACK.swap(true, Ordering::Relaxed) {
            eprintln!(
                "chronos: failed to read Windows Registry BootId; falling back to wall-uptime boot_id"
            );
        }
        let uptime = read_uptime();
        let mut anchored = WIN_BOOT_ID.lock();
        return resolve_windows_boot_id(&mut anchored, system_now_secs(), uptime);
    }
    #[cfg(not(any(target_os = "android", windows)))]
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

pub fn read_uptime() -> f64 {
    #[cfg(target_os = "android")]
    {
        return 0.0;
    }
    #[cfg(windows)]
    {
        // GetTickCount64 counts elapsed ms since boot including suspend/hibernation.
        // SAFETY: GetTickCount64 takes no arguments and has no preconditions.
        let ms = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() };
        return (ms as f64) / 1000.0;
    }
    #[cfg(not(any(target_os = "android", windows)))]
    std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next().and_then(|v| v.parse().ok()))
        .unwrap_or(0.0)
}

/// Parses an HTTP `Date` header (RFC 7231: "Wed, 19 Nov 2026 15:04:05 GMT").
pub fn parse_http_date(s: &str) -> Option<i64> {
    let parts: Vec<&str> = s.split_whitespace().collect();
    if parts.len() < 5 {
        return None;
    }
    let day: i64 = parts[1].parse().ok()?;
    let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
        .iter()
        .position(|m| m.eq_ignore_ascii_case(parts[2]))? as i64
        + 1;
    let year: i64 = parts[3].parse().ok()?;
    let hms: Vec<i64> = parts[4].split(':').filter_map(|v| v.parse().ok()).collect();
    if hms.len() != 3 {
        return None;
    }
    // days from civil (Howard Hinnant)
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + hms[0] * 3600 + hms[1] * 60 + hms[2])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_jumps_are_compensated() {
        let (s0, e) = advance(&ClockState::default(), "b1", 1_000_000, 100.0);
        assert!(e.is_none());
        // normal flow: 60 s later
        let (s1, e) = advance(&s0, "b1", 1_000_060, 160.0);
        assert!(e.is_none());
        assert_eq!(s1.offset, 0);
        // clock moved forward 1 day
        let (s2, e) = advance(&s1, "b1", 1_000_060 + 86_400 + 5, 165.0);
        assert!(e.unwrap().contains("adiantado"));
        assert_eq!(1_000_060 + 86_400 + 5 + s2.offset, 1_000_065, "trusted keeps real time");
        // clock moved back 2 h
        let (s3, e) = advance(&s2, "b1", 1_000_070 - 7_200, 175.0);
        assert!(e.unwrap().contains("atrasado"));
        assert_eq!(1_000_070 - 7_200 + s3.offset, 1_000_075);
        // reboot with clock set to the past
        let (s4, e) = advance(&s3, "b2", 900_000, 10.0);
        assert!(e.unwrap().contains("voltou"));
        assert!(900_000 + s4.offset >= s3.last_trusted - CLOCK_JUMP_TOLERANCE_S);
        // network corrects
        let (s5, e) = apply_network(&s4, 2_000_000, 2_000_000);
        assert_eq!(s5.offset, 0);
        assert!(e.is_none(), "system clock right: correction only");
    }

    #[test]
    fn http_date_parses() {
        assert_eq!(parse_http_date("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        assert_eq!(parse_http_date("Wed, 19 Nov 2026 15:04:05 GMT"), Some(1795100645));
        assert!(parse_http_date("garbage").is_none());
    }

    #[test]
    fn monotonic_elapsed_realtime_compensates_clock_jumps_and_reboots() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_runtime_offset();

        // Initial reading: elapsedRealtime = 120_000 ms (120 s)
        let (s0, ev) = advance_monotonic(&ClockState::default(), "android", 1_700_000_000, 120_000);
        assert!(ev.is_none());
        assert_eq!(s0.offset, 0);

        // Normal progression (+300 s monotonic, +300 s wall) -> no jump
        let (s1, ev) = advance_monotonic(&s0, "android", 1_700_000_300, 420_000);
        assert!(ev.is_none());
        assert_eq!(s1.offset, 0);

        // User moves wall clock forward by +3 hours while elapsedRealtime only advances +10 s
        let (s2, ev) = advance_monotonic(&s1, "android", 1_700_000_310 + 10_800, 430_000);
        assert!(ev.unwrap().contains("adiantado"));
        assert_eq!(1_700_000_310 + 10_800 + s2.offset, 1_700_000_310);

        // Runtime offset updates trusted_time::now_secs()
        set_runtime_offset(s2.offset);
        assert_eq!(offset_secs(), s2.offset);
        let wall_now = system_now_secs();
        assert!((now_secs() - (wall_now + s2.offset)).abs() <= 1);

        // Reboot detected via monotonic reset even with identical boot_id and clock set backwards
        let (s3, ev) = advance_monotonic(&s2, "android", 1_699_900_000, 5_000);
        assert!(ev.unwrap().contains("voltou"));
        assert!(1_699_900_000 + s3.offset >= s2.last_trusted - CLOCK_JUMP_TOLERANCE_S);

        // Next tick after reboot stays in the same boot session
        let (s4, ev) = advance_monotonic(&s3, "android", 1_699_900_060, 65_000);
        assert!(ev.is_none());
        assert_eq!(s4.offset, s3.offset);

        clear_runtime_offset();
    }

    #[test]
    fn dev_time_offset_is_always_zero_in_release() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev = crate::profile::is_dev();
        crate::profile::set_dev(false);
        clear_dev_time_offset_cache();
        assert_eq!(add_dev_time_offset_secs(86_400), 0);
        assert_eq!(dev_time_offset_secs(), 0);
        reset_dev_time_offset();
        crate::profile::set_dev(prev);
        clear_dev_time_offset_cache();
    }

    #[test]
    fn dev_time_offset_persists_across_cache_clear_and_resets_daily_quota() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev_dev = crate::profile::is_dev();
        crate::profile::set_dev(true);

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp_dir = std::env::temp_dir().join(format!("chronos_dev_offset_test_{nanos}"));
        let _ = std::fs::create_dir_all(&temp_dir);
        crate::profile::set_app_data_dir(temp_dir.to_str().unwrap());
        clear_runtime_offset();
        reset_dev_time_offset();
        clear_dev_time_offset_cache();

        let db_file = temp_dir.join("chronos-dev.db");
        crate::db::init_db(db_file.to_str().unwrap()).unwrap();

        struct RuntimeClockReset;
        impl Drop for RuntimeClockReset {
            fn drop(&mut self) {
                clear_runtime_offset();
            }
        }
        // Fixa o relógio base ao meio-dia UTC (longe da meia-noite em UTC, BRT e JST)
        // para que (now_before - 1800) não atravesse a meia-noite local antes do avanço.
        const FIXED_NOON_UTC: i64 = 1_797_336_000; // 2026-12-15 12:00:00 UTC
        set_runtime_offset(FIXED_NOON_UTC - system_now_secs());
        let _clock_guard = RuntimeClockReset;

        let now_before = now_secs();
        {
            let conn = crate::db::get_conn().lock();
            conn.execute(
                "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, updated_at_utc, target_type, pattern)
                 VALUES ('qa_test_app', 'QA App', 1800, 0, 'SELF_CONTROL', ?1, 'APP', 'qa_test_app')
                 ON CONFLICT(entity_id) DO UPDATE SET daily_quota_seconds = 1800, is_blocked_completely = 0",
                [now_before],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc)
                 VALUES ('qa_int_1', 'qa_test_app', 'dev_local', ?1, ?2)",
                (now_before - 1800, now_before),
            )
            .unwrap();
        }

        let tick_before = crate::engine::tick_entity("qa_test_app").unwrap();
        assert_eq!(tick_before.consumed_seconds, 1800);
        assert_eq!(tick_before.remaining_seconds, 0);

        // "Processo 1" grava o avanço de dia no disco.
        let fb = crate::api::simple::dev_advance_day();
        assert!(fb.success, "{}", fb.message);

        // "Processo 2" (cache zerado) lê o novo deslocamento e vê o novo now_secs().
        clear_dev_time_offset_cache();
        let offset_after = dev_time_offset_secs();
        assert!(offset_after >= 60, "expected positive offset, got {offset_after}");
        let now_after = now_secs();
        assert!(now_after >= now_before + 60);

        // Cota do dia zera depois do avanço.
        let tick_after = crate::engine::tick_entity("qa_test_app").unwrap();
        assert_eq!(tick_after.consumed_seconds, 0);
        assert_eq!(tick_after.remaining_seconds, 1800);

        // "Voltar ao relógio real" zera o deslocamento.
        let reset_fb = crate::api::simple::dev_reset_clock();
        assert!(reset_fb.success, "{}", reset_fb.message);
        clear_dev_time_offset_cache();
        assert_eq!(dev_time_offset_secs(), 0);

        crate::profile::clear_app_data_dir_for_test();
        crate::profile::set_dev(prev_dev);
        clear_dev_time_offset_cache();
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn windows_clock_jump_forward_keeps_now_secs_advancing_by_uptime() {
        let wall = std::rc::Rc::new(std::cell::Cell::new(1_700_000_000_i64));
        let uptime = std::rc::Rc::new(std::cell::Cell::new(100.0_f64));
        let w = wall.clone();
        let u = uptime.clone();
        let mut session = TrustedClockSession::new(
            ClockState::default(),
            move || w.get(),
            move || u.get(),
        );

        assert!(session.tick().is_none());
        let t0 = session.now_secs();

        // Uptime advances 100 s (100 -> 200), system clock jumps +1 day (+86400 s).
        uptime.set(200.0);
        wall.set(1_700_000_000 + 86_400 + 100);
        let ev = session.tick();
        assert!(
            ev.as_deref().is_some_and(|s| s.contains("adiantado")),
            "expected forward clock jump event, got {ev:?}"
        );
        assert_eq!(session.now_secs() - t0, 100, "now_secs must advance ~100 s, not 1 day");
        assert_eq!(session.state.offset, -86_400);

        // Moving clock backwards (-2 h relative to real time) also compensates positively.
        uptime.set(220.0);
        wall.set(1_700_000_120 - 7_200);
        let ev_back = session.tick();
        assert!(ev_back.as_deref().is_some_and(|s| s.contains("atrasado")));
        assert_eq!(session.state.offset, 7_200);
        assert_eq!(session.now_secs() - t0, 120);

        // Network/NTP time corrects when system clock is later synced back to real time.
        wall.set(1_700_000_130);
        let ev_net = session.apply_network(1_700_000_130);
        assert!(ev_net.is_none());
        assert_eq!(session.state.offset, 0);
        assert_eq!(session.now_secs(), 1_700_000_130);
    }

    #[test]
    fn windows_reboot_with_clock_behind_last_trusted_never_goes_back() {
        let wall = std::rc::Rc::new(std::cell::Cell::new(1_700_000_000_i64));
        let uptime = std::rc::Rc::new(std::cell::Cell::new(200.0_f64));
        let w = wall.clone();
        let u = uptime.clone();
        let mut session = TrustedClockSession::new(
            ClockState::default(),
            move || w.get(),
            move || u.get(),
        );

        assert!(session.tick().is_none());
        let trusted_before = session.state.last_trusted;
        let boot_before = session.state.boot_id.clone();
        assert!(!boot_before.is_empty());

        // Reboot (uptime drops to 10 s) with system clock behind last_trusted.
        uptime.set(10.0);
        wall.set(1_699_900_000);
        let ev = session.tick();
        assert!(
            ev.as_deref().is_some_and(|s| s.contains("voltou")),
            "expected backwards clock event on reboot, got {ev:?}"
        );
        assert_ne!(session.state.boot_id, boot_before);
        assert!(
            session.now_secs() >= trusted_before - CLOCK_JUMP_TOLERANCE_S,
            "now_secs {} must never go behind {}",
            session.now_secs(),
            trusted_before
        );

        // Fresh session with persisted state (simulating reboot even if uptime >= prev_uptime).
        let persisted = session.state.clone();
        let mut after_reboot = TrustedClockSession::new(
            persisted.clone(),
            || 1_699_800_000,
            || 250.0,
        );
        let ev2 = after_reboot.tick();
        assert!(
            ev2.as_deref().is_some_and(|s| s.contains("voltou")),
            "expected backwards clock event in new session, got {ev2:?}"
        );
        assert_ne!(after_reboot.state.boot_id, persisted.boot_id);
        assert!(after_reboot.now_secs() >= persisted.last_trusted - CLOCK_JUMP_TOLERANCE_S);
    }

    #[test]
    fn windows_small_ntp_jump_under_two_minutes_accepted_without_tamper() {
        let wall = std::rc::Rc::new(std::cell::Cell::new(1_700_000_000_i64));
        let uptime = std::rc::Rc::new(std::cell::Cell::new(100.0_f64));
        let w = wall.clone();
        let u = uptime.clone();
        let mut session = TrustedClockSession::new(
            ClockState::default(),
            move || w.get(),
            move || u.get(),
        );

        assert!(session.tick().is_none());

        // +90 s (< 120 s tolerance) NTP adjustment.
        uptime.set(160.0);
        wall.set(1_700_000_060 + 90);
        let ev1 = session.tick();
        assert!(ev1.is_none(), "small NTP jump +90 s must not trigger tamper: {ev1:?}");
        assert_eq!(session.state.offset, 0);

        // -60 s (< 120 s tolerance) NTP adjustment.
        uptime.set(220.0);
        wall.set(1_700_000_210 - 60);
        let ev2 = session.tick();
        assert!(ev2.is_none(), "small NTP jump -60 s must not trigger tamper: {ev2:?}");
        assert_eq!(session.state.offset, 0);
    }

    #[test]
    fn windows_uptime_zero_or_read_failure_does_not_reset_day_or_panic() {
        assert!(windows_boot_id(1_700_000_000, 0.0).is_empty());
        assert!(windows_boot_id(1_700_000_000, -10.0).is_empty());
        assert!(windows_boot_id(1_700_000_000, f64::NAN).is_empty());

        let wall = std::rc::Rc::new(std::cell::Cell::new(1_700_000_000_i64));
        let uptime = std::rc::Rc::new(std::cell::Cell::new(100.0_f64));
        let w = wall.clone();
        let u = uptime.clone();
        let mut session = TrustedClockSession::new(
            ClockState::default(),
            move || w.get(),
            move || u.get(),
        );

        assert!(session.tick().is_none());
        // Simulate clock +1 day first so offset is -86400.
        uptime.set(200.0);
        wall.set(1_700_086_500);
        assert!(session.tick().is_some());
        assert_eq!(session.state.offset, -86_400);
        let boot_before = session.state.boot_id.clone();
        assert!(!boot_before.is_empty());

        // Read failure: uptime = 0.0 (repeated twice) must not wipe boot_id, offset, or day.
        uptime.set(0.0);
        wall.set(1_700_086_510);
        let _ = session.tick();
        let _ = session.tick();
        assert_eq!(session.state.offset, -86_400, "offset must not reset to 0 on uptime=0");
        assert_eq!(session.state.boot_id, boot_before, "boot_id must not be cleared on read failure");
        assert_eq!(session.now_secs(), 1_700_000_110);

        // NaN uptime must not panic or corrupt state either.
        uptime.set(f64::NAN);
        let _ = session.tick();
        assert_eq!(session.state.offset, -86_400);

        // Recovery after transient failure works seamlessly.
        uptime.set(250.0);
        wall.set(1_700_086_550);
        let ev = session.tick();
        assert!(ev.is_none(), "recovery after read failure must not emit false tamper: {ev:?}");
        assert_eq!(session.now_secs(), 1_700_000_150);

        // Direct advance() with empty boot_id and uptime=0 also preserves offset across repeated calls.
        let (s_fail1, _) = advance(&session.state, "", 1_700_086_560, 0.0);
        let (s_fail2, _) = advance(&s_fail1, "", 1_700_086_570, 0.0);
        assert_eq!(s_fail2.offset, -86_400);
        assert_eq!(s_fail2.boot_id, boot_before);
    }

    #[test]
    fn windows_boot_id_with_one_second_jitter_is_same_boot() {
        let id_a = windows_boot_id(1_700_000_000, 100.0);
        let id_b = windows_boot_id(1_700_000_060, 161.0);
        assert!(!id_a.is_empty());
        assert_eq!(id_a, id_b, "1 s jitter away from boundary must give identical boot_id");

        // Even right across a minute rounding boundary (boot_secs 1_699_999_950 vs 1_699_999_949),
        // advance() must recognize it as the same boot and keep the original boot_id.
        let id_edge_1 = windows_boot_id(1_700_000_050, 100.0);
        let id_edge_2 = windows_boot_id(1_700_000_111, 162.0);
        let (s0, ev0) = advance(&ClockState::default(), &id_edge_1, 1_700_000_050, 100.0);
        assert!(ev0.is_none());
        let (s1, ev1) = advance(&s0, &id_edge_2, 1_700_000_111, 162.0);
        assert!(ev1.is_none(), "1 s jitter across minute boundary must be same boot: {ev1:?}");
        assert_eq!(s1.boot_id, s0.boot_id);
        assert_eq!(s1.offset, 0);
    }

    #[test]
    fn windows_clock_plus_one_day_and_back_records_no_skipped_day() {
        let day_of = |ts: i64| ts.div_euclid(86_400);

        let wall = std::rc::Rc::new(std::cell::Cell::new(1_700_000_000_i64));
        let uptime = std::rc::Rc::new(std::cell::Cell::new(100.0_f64));
        let w = wall.clone();
        let u = uptime.clone();
        let mut session = TrustedClockSession::new(
            ClockState::default(),
            move || w.get(),
            move || u.get(),
        );

        assert!(session.tick().is_none());
        let day0 = day_of(session.now_secs());
        assert_eq!(day_of(session.state.last_trusted), day0);

        // User moves clock +1 day.
        uptime.set(150.0);
        wall.set(1_700_000_000 + 86_400 + 50);
        let ev_fwd = session.tick();
        assert!(ev_fwd.is_some());
        assert_eq!(day_of(session.now_secs()), day0, "now_secs must stay on day0");
        assert_eq!(day_of(session.state.last_trusted), day0, "last_trusted must not skip a day");

        // User moves clock back to real time.
        uptime.set(200.0);
        wall.set(1_700_000_100);
        let ev_back = session.tick();
        assert!(ev_back.as_deref().is_some_and(|s| s.contains("atrasado")));
        assert_eq!(session.state.offset, 0);
        assert_eq!(session.now_secs(), 1_700_000_100);
        assert_eq!(day_of(session.now_secs()), day0);
        assert_eq!(day_of(session.state.last_trusted), day0, "no skipped day recorded");
    }

    #[test]
    fn windows_restart_same_boot_after_clock_jump_keeps_trusted_time() {
        let mut s1 = TrustedClockSession::with_boot_id(
            ClockState::default(),
            || 1_000_500,
            || 500.0,
            || Some("winboot-7".to_string()),
        );
        assert!(s1.tick().is_none());
        let saved = s1.state.clone();
        assert_eq!(saved.boot_id, "winboot-7");

        let mut s2 = TrustedClockSession::with_boot_id(
            saved,
            || 1_000_500 + 86_400 + 10,
            || 510.0,
            || Some("winboot-7".to_string()),
        );
        let ev = s2.tick();
        assert!(
            ev.as_deref().is_some_and(|s| s.contains("adiantado")),
            "expected adiantado event, got {ev:?}"
        );
        assert_eq!(s2.now_secs(), 1_000_510);
        assert_eq!(s2.state.offset, -86_400);
        assert_eq!(s2.state.boot_id, "winboot-7");
    }

    #[test]
    fn windows_winboot_increment_with_clock_behind_never_goes_back() {
        let mut s1 = TrustedClockSession::with_boot_id(
            ClockState::default(),
            || 1_000_500,
            || 500.0,
            || Some("winboot-7".to_string()),
        );
        assert!(s1.tick().is_none());
        let last_trusted = s1.state.last_trusted;

        let mut s2 = TrustedClockSession::with_boot_id(
            s1.state.clone(),
            || 900_000,
            || 10.0,
            || Some("winboot-8".to_string()),
        );
        let ev2 = s2.tick();
        assert!(
            ev2.as_deref().is_some_and(|s| s.contains("voltou")),
            "expected voltou event, got {ev2:?}"
        );
        assert_eq!(s2.state.boot_id, "winboot-8");
        assert!(s2.now_secs() >= last_trusted - CLOCK_JUMP_TOLERANCE_S);
        assert!(s2.state.last_trusted >= last_trusted);
    }

    #[test]
    fn windows_same_winboot_with_smaller_uptime_treated_as_new_boot_never_goes_back() {
        let mut s1 = TrustedClockSession::with_boot_id(
            ClockState::default(),
            || 1_000_500,
            || 500.0,
            || Some("winboot-7".to_string()),
        );
        assert!(s1.tick().is_none());
        let last_trusted = s1.state.last_trusted;

        let mut s2_back = TrustedClockSession::with_boot_id(
            s1.state.clone(),
            || 900_000,
            || 10.0,
            || Some("winboot-7".to_string()),
        );
        let ev_back = s2_back.tick();
        assert!(
            ev_back.as_deref().is_some_and(|s| s.contains("voltou")),
            "expected new-boot voltou event when uptime drops under same winboot, got {ev_back:?}"
        );
        assert!(
            s2_back.now_secs() >= last_trusted - CLOCK_JUMP_TOLERANCE_S,
            "trusted time {} must not go behind {}",
            s2_back.now_secs(),
            last_trusted
        );

        let mut s2_fwd = TrustedClockSession::with_boot_id(
            s1.state,
            || 1_000_600,
            || 10.0,
            || Some("winboot-7".to_string()),
        );
        let ev_fwd = s2_fwd.tick();
        assert!(
            ev_fwd.is_none(),
            "smaller uptime with normal forward clock treated as new boot without false jump: {ev_fwd:?}"
        );
        assert_eq!(s2_fwd.now_secs(), 1_000_600);
    }

    #[test]
    fn windows_app_reader_reads_offset_and_defaults_on_missing_or_corrupt() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("chronos_w_clock_reader_{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();

        // Missing -> 0
        assert_eq!(read_windows_clock_offset_from(&dir, false), 0);

        // Corrupt -> 0
        let path = dir.join(WINDOWS_CLOCK_STATE_FILE);
        std::fs::write(&path, b"{corrupt-json").unwrap();
        assert_eq!(read_windows_clock_offset_from(&dir, false), 0);

        // Valid with offset -86400 -> -86400
        let state = ClockState {
            boot_id: "winboot-7".to_string(),
            last_wall: 1_700_086_400,
            last_uptime: 100.0,
            offset: -86_400,
            last_trusted: 1_700_000_000,
            last_network_check: 0,
        };
        std::fs::write(&path, serde_json::to_vec_pretty(&state).unwrap()).unwrap();
        assert_eq!(read_windows_clock_offset_from(&dir, false), -86_400);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn windows_app_reader_ignores_clock_state_in_dev() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev_dev = crate::profile::is_dev();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("chronos_w_clock_reader_dev_{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();

        let state = ClockState {
            boot_id: "winboot-7".to_string(),
            last_wall: 1_700_086_400,
            last_uptime: 100.0,
            offset: -86_400,
            last_trusted: 1_700_000_000,
            last_network_check: 0,
        };
        std::fs::write(
            dir.join(WINDOWS_CLOCK_STATE_FILE),
            serde_json::to_vec_pretty(&state).unwrap(),
        )
        .unwrap();

        crate::profile::set_dev(true);
        assert_eq!(
            read_windows_clock_offset_from(&dir, crate::profile::is_dev()),
            0
        );

        crate::profile::set_dev(false);
        assert_eq!(
            read_windows_clock_offset_from(&dir, crate::profile::is_dev()),
            -86_400
        );

        crate::profile::set_dev(prev_dev);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sync_clock_retries_network_after_five_minutes_on_failure() {
        let mut calls = 0usize;
        let t0 = 1_700_000_000_i64;
        let (s1, ev1) = sync_clock(&ClockState::default(), t0, "b1", 100.0, || {
            calls += 1;
            Err::<i64, &str>("offline")
        });
        assert_eq!(calls, 1, "first round must attempt network check");
        assert!(ev1.is_empty());
        assert_eq!(s1.last_network_check, t0 - NETWORK_CHECK_EVERY_S + 300);

        // 299 s later (< 5 min): must NOT retry yet
        let (s2, _) = sync_clock(&s1, t0 + 299, "b1", 399.0, || {
            calls += 1;
            Ok::<i64, &str>(t0 + 299)
        });
        assert_eq!(calls, 1, "must wait 5 min before retrying network");

        // 301 s later (> 5 min): MUST retry
        let (s3, _) = sync_clock(&s2, t0 + 301, "b1", 401.0, || {
            calls += 1;
            Ok::<i64, &str>(t0 + 301)
        });
        assert_eq!(calls, 2, "must retry network after 5 min");
        assert_eq!(s3.last_network_check, t0 + 301);
    }
}
