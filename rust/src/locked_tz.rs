//! Locked IANA timezone core (TZ-LOCK).
//!
//! All local-day, schedule, and SQL date/time calculations use the locked IANA
//! timezone stored in `app_config["tz_locked"]`, independent of OS TZ changes.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::Timestamp;
use rusqlite::functions::{Context, FunctionFlags};
use rusqlite::types::ValueRef;
use rusqlite::Connection;

use crate::db;
use crate::holidays;
use crate::rules_snapshot::LocalTimeInfo;

pub(crate) const CONFIG_KEY: &str = "tz_locked";
pub(crate) const NOTICE_PENDING_KEY: &str = "tz_notice_pending";
const SYSTEM_TZ_CACHE_TTL_SECS: i64 = 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TzChange {
    pub old: String,
    pub new: String,
}

static CACHED_LOCKED_TZ: RwLock<Option<TimeZone>> = RwLock::new(None);
static SYSTEM_TZ_CACHE: Mutex<Option<(i64, Option<String>)>> = Mutex::new(None);
static LAST_REPORTED_PAIR: Mutex<Option<(String, String)>> = Mutex::new(None);
static NOTICE_MAY_BE_SET: AtomicBool = AtomicBool::new(true);
static ANDROID_SYSTEM_TZ_IANA: RwLock<Option<String>> = RwLock::new(None);

pub(crate) fn set_android_system_tz_iana(iana: Option<&str>) {
    let next = iana
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(parse_iana_tz)
        .and_then(|tz| tz.iana_name().map(str::to_string));
    let mut guard = ANDROID_SYSTEM_TZ_IANA
        .write()
        .unwrap_or_else(|e| e.into_inner());
    if *guard != next {
        crate::platform::android_log_tz(&format!(
            "pid={} rust set_android_system_tz_iana {:?} -> {next:?}",
            std::process::id(),
            *guard
        ));
        *guard = next;
    }
    drop(guard);
    invalidate_system_tz_cache();
}

/// Clears the cached system timezone (used on OS timezone broadcast or in tests).
pub fn invalidate_system_tz_cache() {
    *SYSTEM_TZ_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Clears the cached locked timezone and system-change tracking state.
/// Keeps `ANDROID_SYSTEM_TZ_IANA`, which holds the OS timezone reported by Kotlin.
pub fn invalidate_cache() {
    *CACHED_LOCKED_TZ.write().unwrap_or_else(|e| e.into_inner()) = None;
    let current_iana = ANDROID_SYSTEM_TZ_IANA
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    crate::platform::android_log_tz(&format!(
        "pid={} rust invalidate_cache kept_iana={current_iana:?}",
        std::process::id()
    ));
    invalidate_system_tz_cache();
    *LAST_REPORTED_PAIR.lock().unwrap_or_else(|e| e.into_inner()) = None;
    NOTICE_MAY_BE_SET.store(true, Ordering::SeqCst);
}

#[cfg(test)]
pub(crate) fn set_cache_for_test(tz: TimeZone) {
    *CACHED_LOCKED_TZ.write().unwrap_or_else(|e| e.into_inner()) = Some(tz);
    *LAST_REPORTED_PAIR.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Updates the cached locked timezone after `app_config["tz_locked"]` is written.
pub fn refresh_cache_from_str(iana: &str) {
    let parsed = parse_iana_tz(iana);
    *CACHED_LOCKED_TZ.write().unwrap_or_else(|e| e.into_inner()) = parsed;
    *LAST_REPORTED_PAIR.lock().unwrap_or_else(|e| e.into_inner()) = None;
    invalidate_system_tz_cache();
}

/// Warms the cache from an existing `app_config["tz_locked"]` without mutating the DB.
pub(crate) fn warm_cache_from_conn(conn: &Connection) {
    let parsed = read_tz_config(conn).and_then(|v| parse_iana_tz(&v));
    *CACHED_LOCKED_TZ.write().unwrap_or_else(|e| e.into_inner()) = parsed;
}

fn read_system_tz_cached_with(
    now: i64,
    sys_name_fn: impl FnOnce() -> Option<String>,
) -> Option<String> {
    {
        let cache = SYSTEM_TZ_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((checked_at, cached)) = cache.as_ref() {
            if now >= *checked_at && now - *checked_at < SYSTEM_TZ_CACHE_TTL_SECS {
                return cached.clone();
            }
        }
    }
    let fresh = sys_name_fn()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    *SYSTEM_TZ_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some((now, fresh.clone()));
    fresh
}

fn check_system_tz_change_inner(
    now: i64,
    sys_name_fn: impl FnOnce() -> Option<String>,
) -> (Option<TzChange>, bool) {
    let locked = locked_tz();
    let Some(old) = locked.iana_name().map(str::to_string) else {
        return (None, false);
    };
    let Some(new) = read_system_tz_cached_with(now, sys_name_fn) else {
        return (None, false);
    };
    if new == old {
        *LAST_REPORTED_PAIR.lock().unwrap_or_else(|e| e.into_inner()) = None;
        return (None, true);
    }
    let mut last = LAST_REPORTED_PAIR.lock().unwrap_or_else(|e| e.into_inner());
    if last.as_ref().is_some_and(|(o, n)| o == &old && n == &new) {
        return (None, false);
    }
    *last = Some((old.clone(), new.clone()));
    (Some(TzChange { old, new }), false)
}

/// Checks whether the OS IANA timezone changed relative to `locked_tz()`.
/// Reads the OS timezone at most once every 30 s and emits at most once per `(old, new)` pair
/// until the OS timezone changes again or returns to `old`.
pub fn check_system_tz_change(now: i64) -> Option<TzChange> {
    check_system_tz_change_with(now, system_tz_name)
}

pub(crate) fn check_system_tz_change_with(
    now: i64,
    sys_name_fn: impl FnOnce() -> Option<String>,
) -> Option<TzChange> {
    check_system_tz_change_inner(now, sys_name_fn).0
}

pub(crate) fn is_tz_change_protected() -> bool {
    if crate::engine::get_anti_cheat_state().is_active {
        return true;
    }
    if db::try_get_conn().is_some() {
        let mode = db::get_config("app_mode").unwrap_or_default();
        let role = db::get_config("device_role").unwrap_or_default();
        return mode.eq_ignore_ascii_case("PARENTAL")
            && !role.eq_ignore_ascii_case("PARENT");
    }
    crate::adult::is_parental_mode()
}

/// Same protection check as `is_tz_change_protected`, using an already-locked connection
/// so callers holding `db::get_conn()` do not deadlock.
pub(crate) fn is_tz_change_protected_on_conn(conn: &rusqlite::Connection) -> bool {
    let get = |k: &str| -> Option<String> {
        conn.query_row("SELECT value FROM app_config WHERE key = ?1", [k], |r| r.get(0))
            .ok()
    };
    let ac_mode = get("anti_cheat_mode").unwrap_or_else(|| "OFF".to_string());
    let ac_active = if ac_mode == "NUKE" {
        let nuke_until = get("anti_cheat_nuke_until_utc")
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0);
        crate::trusted_time::now_secs() < nuke_until
    } else {
        ac_mode == "CHALLENGE"
    };
    if ac_active {
        return true;
    }
    let mode = get("app_mode").unwrap_or_default();
    let role = get("device_role").unwrap_or_default();
    mode.eq_ignore_ascii_case("PARENTAL") && !role.eq_ignore_ascii_case("PARENT")
}

pub(crate) fn check_and_handle_system_tz_change_with(
    now: i64,
    sys_name_fn: impl FnOnce() -> Option<String>,
    is_protected: bool,
    log_tamper: impl FnOnce(&str, &str) -> bool,
) -> Option<TzChange> {
    let (change, sys_matches_locked) = check_system_tz_change_inner(now, sys_name_fn);
    if sys_matches_locked && NOTICE_MAY_BE_SET.load(Ordering::SeqCst) {
        if db::try_get_conn().is_some() {
            if db::get_config(NOTICE_PENDING_KEY).is_some() {
                let _ = db::delete_config(NOTICE_PENDING_KEY);
            }
            NOTICE_MAY_BE_SET.store(false, Ordering::SeqCst);
        }
    }
    if let Some(ref ch) = change {
        if is_protected {
            let detail = format!(
                "Fuso do sistema mudou de {} para {}; o Chronos continua em {}",
                ch.old, ch.new, ch.old
            );
            let _ = log_tamper("tz_changed", &detail);
        } else if db::try_get_conn().is_some() {
            let val = format!("{}|{}", ch.old, ch.new);
            let _ = db::set_config(NOTICE_PENDING_KEY, &val);
            NOTICE_MAY_BE_SET.store(true, Ordering::SeqCst);
        }
    }
    change
}

pub(crate) fn check_and_handle_system_tz_change(now: i64) -> Option<TzChange> {
    let protected = is_tz_change_protected();
    let ch = check_and_handle_system_tz_change_with(
        now,
        system_tz_name,
        protected,
        crate::log_tamper_platform,
    );
    if let Some(ref c) = ch {
        crate::platform::android_log_tz(&format!(
            "rust check_and_handle_system_tz_change detected={c:?} protected={protected}"
        ));
    }
    ch
}

pub(crate) fn set_locked_tz_core(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    let Some(tz) = parse_iana_tz(trimmed) else {
        return Err("Fuso horário inválido.".to_string());
    };
    let canonical = tz.iana_name().unwrap_or(trimmed).to_string();
    if is_tz_change_protected() {
        return Err("Desative o Anti-Burla para trocar o fuso".to_string());
    }
    if db::try_get_conn().is_none() {
        return Err("Banco de dados não foi inicializado!".to_string());
    }
    db::set_config(CONFIG_KEY, &canonical).map_err(|e| e.to_string())?;
    let _ = db::delete_config(NOTICE_PENDING_KEY);
    NOTICE_MAY_BE_SET.store(false, Ordering::SeqCst);
    Ok(canonical)
}

pub(crate) fn tz_status_parts() -> (String, Option<String>, bool) {
    let locked = locked_tz().iana_name().unwrap_or("UTC").to_string();
    let iana = ANDROID_SYSTEM_TZ_IANA
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let system = system_tz_name();
    let differs = system.as_ref().is_some_and(|sys| sys != &locked);
    crate::platform::android_log_tz(&format!(
        "pid={} rust get_tz_status iana={iana:?} locked={locked} system={system:?} differs={differs}",
        std::process::id()
    ));
    (locked, system, differs)
}

fn current_system_tz() -> Option<TimeZone> {
    if let Ok(tz_env) = std::env::var("TZ") {
        let trimmed = tz_env.trim();
        if !trimmed.is_empty() {
            if let Ok(tz) = TimeZone::get(trimmed) {
                return Some(tz);
            }
            if let Ok(tz) = TimeZone::posix(trimmed) {
                return Some(tz);
            }
        }
    }
    if let Some(iana) = ANDROID_SYSTEM_TZ_IANA
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .as_deref()
    {
        if let Some(tz) = parse_iana_tz(iana) {
            return Some(tz);
        }
    }
    TimeZone::try_system().ok()
}

/// Returns the current system IANA timezone name via `jiff` (or Android OS IANA override), if readable.
pub fn system_tz_name() -> Option<String> {
    let tz = current_system_tz()?;
    tz.iana_name().map(str::to_string)
}

fn parse_iana_tz(name: &str) -> Option<TimeZone> {
    if name.is_empty() {
        return None;
    }
    let tz = TimeZone::get(name).ok()?;
    tz.iana_name().is_some().then_some(tz)
}

fn system_or_utc_tz() -> TimeZone {
    current_system_tz().unwrap_or(TimeZone::UTC)
}

fn read_tz_config(conn: &Connection) -> Option<String> {
    conn.query_row(
        "SELECT value FROM app_config WHERE key = ?1",
        [CONFIG_KEY],
        |r| r.get(0),
    )
    .ok()
}

/// `false` = banco ocupado, nada gravado: quem chamou não pode guardar o fuso como definitivo.
fn write_tz_config(conn: &Connection, iana: &str) -> bool {
    let _bt = crate::attempts::BusyTimeoutGuard::new(conn, 0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let saved = conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
        (CONFIG_KEY, iana, now),
    );
    !saved.is_err_and(|e| crate::attempts::is_sqlite_busy(&e))
}

#[cfg(test)]
fn resolve_locked_tz_with<R, W>(
    read_cfg: R,
    write_cfg: W,
    sys_name: Option<String>,
) -> TimeZone
where
    R: FnOnce() -> Option<String>,
    W: FnOnce(&str),
{
    if let Some(raw) = read_cfg() {
        if let Some(tz) = parse_iana_tz(&raw) {
            return tz;
        }
    }
    if let Some(sys) = sys_name {
        if let Some(tz) = parse_iana_tz(&sys) {
            let canonical = tz.iana_name().unwrap_or(sys.as_str()).to_string();
            write_cfg(&canonical);
            return tz;
        }
    }
    TimeZone::UTC
}

/// Devolve o fuso e se ele já está gravado (só então pode ir para o cache).
fn resolve_on_conn_inner(conn: &Connection, sys_name: Option<String>) -> (TimeZone, bool) {
    if let Some(raw) = read_tz_config(conn) {
        if let Some(tz) = parse_iana_tz(&raw) {
            return (tz, true);
        }
    }
    if let Some(sys) = sys_name {
        if let Some(tz) = parse_iana_tz(&sys) {
            let canonical = tz.iana_name().unwrap_or(sys.as_str()).to_string();
            let saved = write_tz_config(conn, &canonical);
            return (tz, saved);
        }
    }
    (system_or_utc_tz(), true)
}

/// Returns the locked IANA `TimeZone` from `app_config["tz_locked"]`.
///
/// - Missing `tz_locked`: persists and returns the current system IANA timezone.
/// - Invalid/corrupted `tz_locked`: falls back to the system timezone and rewrites `tz_locked`.
/// - Unreadable system timezone: falls back to `UTC`.
pub fn locked_tz() -> TimeZone {
    if let Some(tz) = CACHED_LOCKED_TZ
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    {
        return tz;
    }
    if let Some(conn_mutex) = db::try_get_conn() {
        // Use try_lock so callers holding DB_CONN (including SQLite UDFs) never deadlock.
        if let Some(conn) = conn_mutex.try_lock() {
            let (tz, saved) = resolve_on_conn_inner(&conn, system_tz_name());
            drop(conn);
            if saved && tz.iana_name().is_some() {
                *CACHED_LOCKED_TZ.write().unwrap_or_else(|e| e.into_inner()) = Some(tz.clone());
            }
            return tz;
        }
    }
    system_or_utc_tz()
}

/// Resolves the locked `TimeZone` on a specific SQLite connection (without touching `DB_CONN`).
pub fn locked_tz_on_conn(conn: &Connection) -> TimeZone {
    resolve_on_conn_inner(conn, system_tz_name()).0
}

/// Returns the cached locked `TimeZone`, or reads `app_config["tz_locked"]` from `conn` if cold.
/// Does not mutate `app_config` (so `init_db` migrations keep `tz_locked` unset until `locked_tz()`).
pub(crate) fn locked_tz_for_conn(conn: &Connection) -> TimeZone {
    if let Some(tz) = CACHED_LOCKED_TZ
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    {
        return tz;
    }
    read_tz_config(conn)
        .and_then(|v| parse_iana_tz(&v))
        .unwrap_or_else(system_or_utc_tz)
}

fn day_bounds_for_date(tz: &TimeZone, date: Date, fallback_utc: i64) -> (i64, i64) {
    let start = date
        .at(0, 0, 0, 0)
        .to_zoned_datetime(tz.clone())
        .map(|z| z.timestamp().as_second())
        .unwrap_or_else(|_| fallback_utc - fallback_utc.rem_euclid(86400));
    let end = date
        .tomorrow()
        .and_then(|next| next.at(0, 0, 0, 0).to_zoned_datetime(tz.clone()))
        .map(|z| z.timestamp().as_second())
        .unwrap_or(start + 86400)
        .max(start + 1);
    (start, end)
}

fn fallback_utc_info(utc_secs: i64) -> LocalTimeInfo {
    let days = utc_secs.div_euclid(86400);
    let secs_in_day = utc_secs.rem_euclid(86400);
    let ymd = holidays::from_days(days);
    let day_start = utc_secs - secs_in_day;
    let day_end = day_start + 86400;
    let dow = (days + 4).rem_euclid(7) as i32;
    LocalTimeInfo {
        day_start,
        day_end,
        today_date: format!("{:04}-{:02}-{:02}", ymd.0, ymd.1, ymd.2),
        ymd,
        dow,
        cur_h: (secs_in_day / 3600) as i32,
        cur_m: ((secs_in_day % 3600) / 60) as i32,
        cur_s: (secs_in_day % 60) as i32,
        is_weekend: dow == 0 || dow == 6,
    }
}

/// Computes `LocalTimeInfo` at `utc_secs` using the locked timezone.
pub(crate) fn local_time_info_at(utc_secs: i64) -> LocalTimeInfo {
    local_time_info_in(&locked_tz(), utc_secs)
}

/// Computes `LocalTimeInfo` at `utc_secs` using cached locked tz or `conn` when cache is cold.
pub(crate) fn local_time_info_for_conn(conn: &Connection, utc_secs: i64) -> LocalTimeInfo {
    local_time_info_in(&locked_tz_for_conn(conn), utc_secs)
}

/// Returns `[start_utc, end_utc)` and `"YYYY-MM-DD"` using cached locked tz or `conn` when cold.
pub(crate) fn day_bounds_and_date_for_conn(conn: &Connection, utc_secs: i64) -> (i64, i64, String) {
    let tz = locked_tz_for_conn(conn);
    let (start, end) = day_bounds_in(&tz, utc_secs);
    let date_str = local_date_str_in(&tz, utc_secs);
    (start, end, date_str)
}

/// Computes `LocalTimeInfo` at `utc_secs` in an explicit `TimeZone`.
pub(crate) fn local_time_info_in(tz: &TimeZone, utc_secs: i64) -> LocalTimeInfo {
    let Ok(ts) = Timestamp::from_second(utc_secs) else {
        return fallback_utc_info(utc_secs);
    };
    let zdt = ts.to_zoned_datetime(tz.clone());
    let date = zdt.date();
    let y = i32::from(date.year());
    let m = u32::from(date.month() as u8);
    let d = u32::from(date.day() as u8);
    let dow = i32::from(date.weekday().to_sunday_zero_offset());
    let (day_start, day_end) = day_bounds_for_date(tz, date, utc_secs);
    LocalTimeInfo {
        day_start,
        day_end,
        today_date: format!("{y:04}-{m:02}-{d:02}"),
        ymd: (y, m, d),
        dow,
        cur_h: i32::from(zdt.hour()),
        cur_m: i32::from(zdt.minute()),
        cur_s: i32::from(zdt.second()),
        is_weekend: dow == 0 || dow == 6,
    }
}

/// Returns `[start_utc, end_utc)` for the local day containing `utc_secs` in the locked timezone.
pub fn day_bounds(utc_secs: i64) -> (i64, i64) {
    day_bounds_in(&locked_tz(), utc_secs)
}

/// Returns `[start_utc, end_utc)` for the local day containing `utc_secs` in `tz`.
pub fn day_bounds_in(tz: &TimeZone, utc_secs: i64) -> (i64, i64) {
    let Ok(ts) = Timestamp::from_second(utc_secs) else {
        let start = utc_secs - utc_secs.rem_euclid(86400);
        return (start, start + 86400);
    };
    let zdt = ts.to_zoned_datetime(tz.clone());
    day_bounds_for_date(tz, zdt.date(), utc_secs)
}

/// Returns `"YYYY-MM-DD"` for `utc_secs` in the locked timezone.
pub fn local_date_str(utc_secs: i64) -> String {
    local_date_str_in(&locked_tz(), utc_secs)
}

/// Returns `"YYYY-MM-DD"` for `utc_secs` in `tz`.
pub fn local_date_str_in(tz: &TimeZone, utc_secs: i64) -> String {
    let Ok(ts) = Timestamp::from_second(utc_secs) else {
        return fallback_utc_info(utc_secs).today_date;
    };
    let date = ts.to_zoned_datetime(tz.clone()).date();
    format!(
        "{:04}-{:02}-{:02}",
        date.year(),
        date.month() as u8,
        date.day() as u8
    )
}

/// Formats `utc_secs` with `strftime`-style `fmt` in the locked timezone.
pub fn format_local(utc_secs: i64, fmt: &str) -> String {
    format_local_in(&locked_tz(), utc_secs, fmt)
}

/// Formats `utc_secs` with `strftime`-style `fmt` in `tz`.
pub fn format_local_in(tz: &TimeZone, utc_secs: i64, fmt: &str) -> String {
    try_format_local_in(tz, utc_secs, fmt).unwrap_or_else(|_| local_date_str_in(tz, utc_secs))
}

fn try_format_local_in(tz: &TimeZone, utc_secs: i64, fmt: &str) -> Result<String, String> {
    let ts = Timestamp::from_second(utc_secs).map_err(|e| e.to_string())?;
    let zdt = ts.to_zoned_datetime(tz.clone());
    jiff::fmt::strtime::format(fmt, &zdt).map_err(|e| e.to_string())
}

fn extract_ts_arg(ctx: &Context<'_>, idx: usize) -> rusqlite::Result<Option<i64>> {
    match ctx.get_raw(idx) {
        ValueRef::Null => Ok(None),
        ValueRef::Integer(v) => Ok(Some(v)),
        ValueRef::Real(v) if v.is_finite() => Ok(Some(v as i64)),
        ValueRef::Text(bytes) => {
            let s = std::str::from_utf8(bytes)
                .map_err(|e| rusqlite::Error::UserFunctionError(Box::new(e)))?;
            let v = s
                .trim()
                .parse::<i64>()
                .map_err(|e| rusqlite::Error::UserFunctionError(Box::new(e)))?;
            Ok(Some(v))
        }
        other => Err(rusqlite::Error::InvalidFunctionParameterType(
            idx,
            other.data_type(),
        )),
    }
}

fn register_sqlite_functions_inner<F>(conn: &Connection, tz_provider: F) -> rusqlite::Result<()>
where
    F: Fn() -> TimeZone + Send + Sync + Clone + 'static,
{
    let flags = FunctionFlags::SQLITE_UTF8;
    let p_date = tz_provider.clone();
    conn.create_scalar_function("chronos_localdate", 1, flags, move |ctx| {
        let Some(ts) = extract_ts_arg(ctx, 0)? else {
            return Ok(None::<String>);
        };
        let tz = p_date();
        Ok(Some(local_date_str_in(&tz, ts)))
    })?;

    conn.create_scalar_function("chronos_localtime_fmt", 2, flags, move |ctx| {
        let Some(fmt) = ctx.get::<Option<String>>(0)? else {
            return Ok(None::<String>);
        };
        let Some(ts) = extract_ts_arg(ctx, 1)? else {
            return Ok(None::<String>);
        };
        let tz = tz_provider();
        let formatted = try_format_local_in(&tz, ts, &fmt)
            .map_err(|e| rusqlite::Error::UserFunctionError(e.into()))?;
        Ok(Some(formatted))
    })?;
    Ok(())
}

/// Registers `chronos_localdate(ts)` and `chronos_localtime_fmt(fmt, ts)` using the global locked timezone.
pub fn register_sqlite_functions(conn: &Connection) -> rusqlite::Result<()> {
    register_sqlite_functions_inner(conn, locked_tz)
}

/// Registers `chronos_localdate(ts)` and `chronos_localtime_fmt(fmt, ts)` bound to `tz` on `conn`.
pub fn register_sqlite_functions_with_tz(conn: &Connection, tz: TimeZone) -> rusqlite::Result<()> {
    register_sqlite_functions_inner(conn, move || tz.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc_ts(y: i16, m: i8, d: i8, h: i8, min: i8, s: i8) -> i64 {
        jiff::civil::date(y, m, d)
            .at(h, min, s, 0)
            .to_zoned_datetime(TimeZone::UTC)
            .unwrap()
            .timestamp()
            .as_second()
    }

    #[test]
    fn tz_lock_1_sao_paulo_keeps_sp_date_when_lisbon_is_next_day() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::init_db(":memory:").unwrap();
        db::set_config(CONFIG_KEY, "America/Sao_Paulo").unwrap();

        // 2026-12-08 00:30:00 UTC == 2026-12-07 21:30:00 SP == 2026-12-08 00:30:00 Lisbon
        let utc = utc_ts(2026, 12, 8, 0, 30, 0);
        assert_eq!(local_date_str(utc), "2026-12-07");

        let info = local_time_info_at(utc);
        assert_eq!(info.today_date, "2026-12-07");
        assert_eq!(info.ymd, (2026, 12, 7));
        assert_eq!(info.cur_h, 21);
        assert_eq!(info.cur_m, 30);
        assert_eq!(info.cur_s, 0);
        assert_eq!(info.dow, 1); // Monday
        assert!(!info.is_weekend);

        let lisbon = TimeZone::get("Europe/Lisbon").unwrap();
        assert_eq!(local_date_str_in(&lisbon, utc), "2026-12-08");
    }

    #[test]
    fn tz_lock_2_new_york_dst_transition_days_are_23h_and_25h() {
        let ny = TimeZone::get("America/New_York").unwrap();

        // Spring forward 2026-03-08 (23 hours)
        let spring_noon = utc_ts(2026, 3, 8, 17, 0, 0);
        let (s_start, s_end) = day_bounds_in(&ny, spring_noon);
        assert_eq!(s_end - s_start, 23 * 3600);
        assert_eq!(local_date_str_in(&ny, spring_noon), "2026-03-08");

        // Fall back 2026-11-01 (25 hours)
        let fall_noon = utc_ts(2026, 11, 1, 17, 0, 0);
        let (f_start, f_end) = day_bounds_in(&ny, fall_noon);
        assert_eq!(f_end - f_start, 25 * 3600);
        assert_eq!(local_date_str_in(&ny, fall_noon), "2026-11-01");
    }

    #[test]
    fn tz_lock_3_missing_config_persists_system_tz() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::init_db(":memory:").unwrap();
        assert_eq!(db::get_config(CONFIG_KEY), None);

        let sys = system_tz_name().expect("test host should have a readable IANA system timezone");
        let tz = locked_tz();
        assert_eq!(tz.iana_name(), Some(sys.as_str()));
        assert_eq!(db::get_config(CONFIG_KEY), Some(sys));

        // Deterministic fallback check when system timezone is unreadable -> UTC
        let mut written: Option<String> = None;
        let utc_fallback = resolve_locked_tz_with(|| None, |v| written = Some(v.to_string()), None);
        assert_eq!(utc_fallback.iana_name(), Some("UTC"));
        assert_eq!(written, None);
    }

    #[test]
    fn tz_lock_4_corrupt_config_falls_back_to_system_and_rewrites() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::init_db(":memory:").unwrap();
        db::set_config(CONFIG_KEY, "lixo").unwrap();

        let sys = system_tz_name().expect("test host should have a readable IANA system timezone");
        let tz = locked_tz();
        assert_eq!(tz.iana_name(), Some(sys.as_str()));
        assert_eq!(db::get_config(CONFIG_KEY), Some(sys));

        // Deterministic check with simulated system tz
        let mut written: Option<String> = None;
        let resolved = resolve_locked_tz_with(
            || Some("lixo".to_string()),
            |v| written = Some(v.to_string()),
            Some("America/Sao_Paulo".to_string()),
        );
        assert_eq!(resolved.iana_name(), Some("America/Sao_Paulo"));
        assert_eq!(written.as_deref(), Some("America/Sao_Paulo"));
    }

    #[test]
    fn tz_lock_5_day_bounds_exact_midnight_inclusive_start_exclusive_end() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::init_db(":memory:").unwrap();
        db::set_config(CONFIG_KEY, "America/Sao_Paulo").unwrap();

        // 2026-12-07 00:00:00-03:00 == 2026-12-07 03:00:00 UTC
        let midnight = utc_ts(2026, 12, 7, 3, 0, 0);
        let (start, end) = day_bounds(midnight);
        assert_eq!(start, midnight);
        assert_eq!(end, midnight + 86400);
        assert!(midnight >= start && midnight < end);
        assert_eq!(local_date_str(midnight), "2026-12-07");

        let before = midnight - 1;
        let (prev_start, prev_end) = day_bounds(before);
        assert_eq!(prev_start, midnight - 86400);
        assert_eq!(prev_end, midnight);
        assert!(before >= prev_start && before < prev_end);
        assert_eq!(local_date_str(before), "2026-12-06");
    }

    #[test]
    fn tz_lock_6_sqlite_functions_match_rust_helpers() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::init_db(":memory:").unwrap();
        db::set_config(CONFIG_KEY, "America/Sao_Paulo").unwrap();

        let utc = utc_ts(2026, 12, 8, 0, 30, 0);
        let conn = db::get_conn().lock();
        let sql_date: String = conn
            .query_row("SELECT chronos_localdate(?1)", [utc], |r| r.get(0))
            .unwrap();
        assert_eq!(sql_date, local_date_str(utc));
        assert_eq!(sql_date, "2026-12-07");

        let sql_fmt: String = conn
            .query_row(
                "SELECT chronos_localtime_fmt('%Y-%m-%d %H:%M', ?1)",
                [utc],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(sql_fmt, format_local(utc, "%Y-%m-%d %H:%M"));
        assert_eq!(sql_fmt, "2026-12-07 21:30");

        let sql_dow: String = conn
            .query_row("SELECT chronos_localtime_fmt('%w', ?1)", [utc], |r| r.get(0))
            .unwrap();
        assert_eq!(sql_dow, "1");

        let sql_null: Option<String> = conn
            .query_row("SELECT chronos_localdate(NULL)", [], |r| r.get(0))
            .unwrap();
        assert_eq!(sql_null, None);

        // Using the already-held connection directly and cold-cache locked_tz() must not deadlock.
        let conn_tz = locked_tz_on_conn(&conn);
        assert_eq!(local_date_str_in(&conn_tz, utc), "2026-12-07");
        invalidate_cache();
        let _ = local_date_str(utc);
        drop(conn);
        assert_eq!(local_date_str(utc), "2026-12-07");
    }

    #[test]
    fn tz_lock_e4_1_system_tz_change_with_ab_logs_once_per_pair() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::init_db(":memory:").unwrap();
        db::set_config(CONFIG_KEY, "America/Sao_Paulo").unwrap();
        set_cache_for_test(TimeZone::get("America/Sao_Paulo").unwrap());
        invalidate_system_tz_cache();

        let mut events: Vec<(String, String)> = Vec::new();
        let c1 = check_and_handle_system_tz_change_with(
            1_000,
            || Some("Europe/Lisbon".to_string()),
            true,
            |k, d| {
                events.push((k.to_string(), d.to_string()));
                true
            },
        );
        assert_eq!(
            c1,
            Some(TzChange {
                old: "America/Sao_Paulo".to_string(),
                new: "Europe/Lisbon".to_string(),
            })
        );
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].0, "tz_changed");
        assert!(events[0].1.contains("America/Sao_Paulo"));
        assert!(events[0].1.contains("Europe/Lisbon"));

        // 2nd tick (even > 30s later) with same pair -> no new event
        let c2 = check_and_handle_system_tz_change_with(
            1_040,
            || Some("Europe/Lisbon".to_string()),
            true,
            |k, d| {
                events.push((k.to_string(), d.to_string()));
                true
            },
        );
        assert_eq!(c2, None);
        assert_eq!(events.len(), 1);
        assert_eq!(db::get_config(NOTICE_PENDING_KEY), None);
    }

    #[test]
    fn tz_lock_e4_2_and_3_without_ab_records_notice_and_clears_when_returning_to_locked() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::init_db(":memory:").unwrap();
        db::set_config(CONFIG_KEY, "America/Sao_Paulo").unwrap();
        set_cache_for_test(TimeZone::get("America/Sao_Paulo").unwrap());
        invalidate_system_tz_cache();

        let mut events: Vec<(String, String)> = Vec::new();
        let c1 = check_and_handle_system_tz_change_with(
            2_000,
            || Some("Europe/Lisbon".to_string()),
            false,
            |k, d| {
                events.push((k.to_string(), d.to_string()));
                true
            },
        );
        assert!(c1.is_some());
        assert!(events.is_empty(), "without AB/parental no tamper event is logged");
        assert_eq!(
            db::get_config(NOTICE_PENDING_KEY).as_deref(),
            Some("America/Sao_Paulo|Europe/Lisbon")
        );

        // (3) System returns to SP -> no event and notice is cleared
        let c2 = check_and_handle_system_tz_change_with(
            2_040,
            || Some("America/Sao_Paulo".to_string()),
            false,
            |k, d| {
                events.push((k.to_string(), d.to_string()));
                true
            },
        );
        assert_eq!(c2, None);
        assert!(events.is_empty());
        assert_eq!(db::get_config(NOTICE_PENDING_KEY), None);
    }

    #[test]
    fn tz_lock_e4_6_non_iana_system_tz_emits_no_event() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::init_db(":memory:").unwrap();
        db::set_config(CONFIG_KEY, "America/Sao_Paulo").unwrap();
        set_cache_for_test(TimeZone::get("America/Sao_Paulo").unwrap());
        invalidate_system_tz_cache();

        let brt3_iana = TimeZone::posix("BRT3")
            .ok()
            .and_then(|tz| tz.iana_name().map(str::to_string));
        assert_eq!(brt3_iana, None);

        let mut events = 0usize;
        let ch = check_and_handle_system_tz_change_with(
            3_000,
            || brt3_iana.clone(),
            true,
            |_, _| {
                events += 1;
                true
            },
        );
        assert_eq!(ch, None);
        assert_eq!(events, 0);
    }

    #[test]
    fn tz_lock_e4_7_system_tz_read_cached_for_30s() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::init_db(":memory:").unwrap();
        db::set_config(CONFIG_KEY, "America/Sao_Paulo").unwrap();
        set_cache_for_test(TimeZone::get("America/Sao_Paulo").unwrap());
        invalidate_system_tz_cache();

        let mut reads = 0usize;
        let first = check_system_tz_change_with(4_000, || {
            reads += 1;
            Some("Europe/Lisbon".to_string())
        });
        assert!(first.is_some());
        assert_eq!(reads, 1);

        // Within 30 s -> cached, closure not called
        let cached = check_system_tz_change_with(4_029, || {
            reads += 1;
            Some("Asia/Tokyo".to_string())
        });
        assert_eq!(cached, None);
        assert_eq!(reads, 1);

        // At +30 s -> cache expired, fresh read detects new change
        let refreshed = check_system_tz_change_with(4_030, || {
            reads += 1;
            Some("Asia/Tokyo".to_string())
        });
        assert_eq!(
            refreshed,
            Some(TzChange {
                old: "America/Sao_Paulo".to_string(),
                new: "Asia/Tokyo".to_string(),
            })
        );
        assert_eq!(reads, 2);
    }

    #[test]
    fn tz_lock_e4_8_parental_mode_protects_and_rechange_emits_again() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::init_db(":memory:").unwrap();
        db::set_config(CONFIG_KEY, "America/Sao_Paulo").unwrap();
        set_cache_for_test(TimeZone::get("America/Sao_Paulo").unwrap());
        invalidate_system_tz_cache();

        db::set_config("app_mode", "PARENTAL").unwrap();
        db::set_config("device_role", "CHILD").unwrap();
        assert!(is_tz_change_protected());
        let err = set_locked_tz_core("Europe/Lisbon").unwrap_err();
        assert!(err.contains("Anti-Burla"));

        db::set_config("device_role", "PARENT").unwrap();
        assert!(!is_tz_change_protected());

        // Change to Lisbon -> return to SP -> change to Lisbon again emits twice total
        let mut count = 0usize;
        assert!(check_and_handle_system_tz_change_with(
            5_000,
            || Some("Europe/Lisbon".to_string()),
            true,
            |_, _| {
                count += 1;
                true
            },
        )
        .is_some());
        assert!(check_and_handle_system_tz_change_with(
            5_035,
            || Some("America/Sao_Paulo".to_string()),
            true,
            |_, _| {
                count += 1;
                true
            },
        )
        .is_none());
        assert!(check_and_handle_system_tz_change_with(
            5_070,
            || Some("Europe/Lisbon".to_string()),
            true,
            |_, _| {
                count += 1;
                true
            },
        )
        .is_some());
        assert_eq!(count, 2);
    }

    #[test]
    fn tz_lock_e4_9_tick_entity_logs_tz_changed_via_log_tamper_platform() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let nanos = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("chronos_e4_vault_{}_{}", std::process::id(), nanos));

        struct VaultEnvGuard {
            prev_vault: Option<std::ffi::OsString>,
            prev_prog_data: Option<std::ffi::OsString>,
            prev_dev: bool,
            dir: std::path::PathBuf,
        }
        impl Drop for VaultEnvGuard {
            fn drop(&mut self) {
                match &self.prev_vault {
                    Some(v) => unsafe { std::env::set_var("CHRONOS_VAULT_DIR", v) },
                    None => unsafe { std::env::remove_var("CHRONOS_VAULT_DIR") },
                }
                match &self.prev_prog_data {
                    Some(v) => unsafe { std::env::set_var("CHRONOS_PROGRAM_DATA_DIR", v) },
                    None => unsafe { std::env::remove_var("CHRONOS_PROGRAM_DATA_DIR") },
                }
                crate::profile::clear_app_data_dir_for_test();
                crate::profile::set_dev(self.prev_dev);
                invalidate_cache();
                let _ = std::fs::remove_dir_all(&self.dir);
            }
        }
        let prev_dev = crate::profile::is_dev();
        let _vault_guard = VaultEnvGuard {
            prev_vault: std::env::var_os("CHRONOS_VAULT_DIR"),
            prev_prog_data: std::env::var_os("CHRONOS_PROGRAM_DATA_DIR"),
            prev_dev,
            dir: dir.clone(),
        };
        unsafe { std::env::set_var("CHRONOS_VAULT_DIR", &dir) };
        unsafe { std::env::set_var("CHRONOS_PROGRAM_DATA_DIR", &dir) };
        crate::profile::set_app_data_dir(&dir.to_string_lossy());
        crate::profile::set_dev(true);

        db::init_db(":memory:").unwrap();
        crate::engine::enable_anti_cheat("CHALLENGE", None).unwrap();

        let Some(sys) = system_tz_name() else {
            return;
        };
        let locked_name = if sys == "Europe/Lisbon" {
            "America/Sao_Paulo"
        } else {
            "Europe/Lisbon"
        };
        db::set_config(CONFIG_KEY, locked_name).unwrap();
        set_cache_for_test(TimeZone::get(locked_name).unwrap());
        invalidate_system_tz_cache();

        // 1st tick_entity detects mismatch and logs tz_changed via log_tamper_platform
        let _ = crate::engine::tick_entity("nonexistent_e4_rule");
        // 2nd tick_entity does not duplicate
        let _ = crate::engine::tick_entity("nonexistent_e4_rule");

        let user = crate::vault::current_user();
        let events = crate::vault::read_tamper_events(&user, 10);
        let tz_events: Vec<_> = events.iter().filter(|e| e.kind == "tz_changed").collect();
        assert_eq!(tz_events.len(), 1, "expected 1 tz_changed event, got {tz_events:?}");
        assert!(tz_events[0].detail.contains(locked_name));
        assert!(tz_events[0].detail.contains(&sys));
    }

    #[test]
    fn tz_lock_e6_injected_android_iana_tokyo_with_locked_sp_logs_tz_changed_with_ab() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        struct Guard(Option<std::ffi::OsString>);
        impl Drop for Guard {
            fn drop(&mut self) {
                match &self.0 {
                    Some(v) => unsafe { std::env::set_var("TZ", v) },
                    None => unsafe { std::env::remove_var("TZ") },
                }
                set_android_system_tz_iana(None);
                invalidate_cache();
            }
        }
        let _guard = Guard(std::env::var_os("TZ"));
        unsafe { std::env::remove_var("TZ") };
        invalidate_cache();

        db::init_db(":memory:").unwrap();
        db::set_config(CONFIG_KEY, "America/Sao_Paulo").unwrap();
        set_cache_for_test(TimeZone::get("America/Sao_Paulo").unwrap());
        crate::engine::enable_anti_cheat("CHALLENGE", None).unwrap();

        set_android_system_tz_iana(Some("Asia/Tokyo"));
        assert_eq!(system_tz_name().as_deref(), Some("Asia/Tokyo"));
        let (locked, sys, differs) = tz_status_parts();
        assert_eq!(locked, "America/Sao_Paulo");
        assert_eq!(sys.as_deref(), Some("Asia/Tokyo"));
        assert!(differs);

        let mut events: Vec<(String, String)> = Vec::new();
        let ch = check_and_handle_system_tz_change_with(
            6_000,
            system_tz_name,
            is_tz_change_protected(),
            |k, d| {
                events.push((k.to_string(), d.to_string()));
                true
            },
        );
        assert_eq!(
            ch,
            Some(TzChange {
                old: "America/Sao_Paulo".to_string(),
                new: "Asia/Tokyo".to_string(),
            })
        );
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].0, "tz_changed");
        assert!(events[0].1.contains("America/Sao_Paulo"));
        assert!(events[0].1.contains("Asia/Tokyo"));
    }

    #[test]
    fn tz_lock_e7_invalidate_cache_preserves_android_system_tz_iana() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        struct Guard(Option<std::ffi::OsString>);
        impl Drop for Guard {
            fn drop(&mut self) {
                match &self.0 {
                    Some(v) => unsafe { std::env::set_var("TZ", v) },
                    None => unsafe { std::env::remove_var("TZ") },
                }
                set_android_system_tz_iana(None);
                invalidate_cache();
            }
        }
        let _guard = Guard(std::env::var_os("TZ"));
        unsafe { std::env::remove_var("TZ") };

        set_android_system_tz_iana(Some("Asia/Tokyo"));
        invalidate_cache();
        assert_eq!(system_tz_name().as_deref(), Some("Asia/Tokyo"));
    }

    #[test]
    fn db_lock_first_tz_save_does_not_hold_the_db_and_is_retried() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let file = std::env::temp_dir().join(format!("chronos_tz_locked_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&file);
        db::init_db(file.to_str().unwrap()).unwrap();
        let _ = db::delete_config(CONFIG_KEY);
        invalidate_cache();
        let ext = Connection::open(&file).unwrap();
        ext.execute_batch("BEGIN IMMEDIATE; INSERT OR REPLACE INTO app_config (key, value, updated_at_utc) VALUES ('ext_lock', '1', 1);")
            .unwrap();
        let t0 = std::time::Instant::now();
        let tz = locked_tz();
        eprintln!("[hold] locked_tz={:?}", t0.elapsed());
        assert!(t0.elapsed() < std::time::Duration::from_millis(300), "{:?}", t0.elapsed());
        crate::attempts::lock_probe::assert_busy_timeout_restored();
        ext.execute_batch("ROLLBACK;").unwrap();
        assert_eq!(locked_tz(), tz);
        assert_eq!(
            db::get_config(CONFIG_KEY).as_deref(),
            tz.iana_name(),
            "o fuso travado precisa ser gravado assim que o banco liberar"
        );
        let _ = std::fs::remove_file(&file);
    }
}
