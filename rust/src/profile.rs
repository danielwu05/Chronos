//! Release vs dev profile, so a development build can run side by side with the
//! installed release without sharing ports, data, services or system integrations.
//!
//! | | release | dev |
//! |---|---|---|
//! | API / proxy ports | 4545 / 4546 | 5545 / 5546 |
//! | data dir | `~/.local/share/chronos` | `~/.local/share/chronos-dev` |
//! | system integrations (guard, DNS, launcher wrappers, Lutris DB) | yes | no |
//!
//! The daemon learns its profile from `CHRONOS_PROFILE=dev` (set in its unit / dev script);
//! the app sets it through [`set_dev`] right after startup.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use parking_lot::RwLock;

// 0 = unknown (read env), 1 = release, 2 = dev, 3 = locked release
static PROFILE: AtomicU8 = AtomicU8::new(0);
static APP_DATA_DIR_OVERRIDE: RwLock<Option<PathBuf>> = RwLock::new(None);
static EXPORT_DIR_OVERRIDE: RwLock<Option<PathBuf>> = RwLock::new(None);

const SYSTEM_GUARD_DIR: &str = "/usr/local/lib/chronos";

#[cfg(unix)]
fn current_euid() -> Option<u32> {
    Some(unsafe { libc::geteuid() })
}

#[cfg(not(unix))]
fn current_euid() -> Option<u32> {
    None
}

fn path_inside_system_guard_dir(exe: &Path) -> bool {
    if exe.starts_with(SYSTEM_GUARD_DIR) {
        return true;
    }
    #[cfg(unix)]
    if let Ok(canon) = std::fs::canonicalize(exe) {
        if canon.starts_with(SYSTEM_GUARD_DIR) {
            return true;
        }
    }
    false
}

/// Returns `true` when the process is running in a privileged or system-installed
/// release context where `CHRONOS_PROFILE=dev` and vault/guard env overrides must
/// never take effect:
/// - running as root (`euid == 0`) outside unit tests, or
/// - executable lives inside the root-only `/usr/local/lib/chronos` directory.
///
/// Note: `debug_assertions` alone is NOT used here because the user's dev daemon
/// (`~/.local/share/chronos-dev/bin/chronos_proxy`) may be copied from a `--release`
/// build and started with `CHRONOS_PROFILE=dev`.
pub fn should_lock_release_for(
    is_test: bool,
    euid: Option<u32>,
    exe_path: Option<&Path>,
) -> bool {
    if !is_test && euid == Some(0) {
        return true;
    }
    if let Some(exe) = exe_path {
        if path_inside_system_guard_dir(exe) {
            return true;
        }
    }
    false
}

fn is_locked_release_env() -> bool {
    let exe = std::env::current_exe().ok();
    should_lock_release_for(cfg!(test), current_euid(), exe.as_deref())
}

/// Locks the process to release profile so `CHRONOS_PROFILE=dev` and vault env
/// overrides cannot be enabled.
pub fn lock_release() {
    PROFILE.store(3, Ordering::SeqCst);
}

pub fn is_locked_release() -> bool {
    PROFILE.load(Ordering::SeqCst) == 3 || is_locked_release_env()
}

pub fn resolve_is_dev_for(
    profile_state: u8,
    locked_release: bool,
    chronos_profile_env: Option<&str>,
) -> bool {
    if locked_release || profile_state == 3 {
        return false;
    }
    match profile_state {
        2 => true,
        1 => false,
        _ => chronos_profile_env.is_some_and(|v| v.trim().eq_ignore_ascii_case("dev")),
    }
}

pub fn set_app_data_dir(dir: &str) {
    let trimmed = dir.trim();
    if trimmed.is_empty() {
        return;
    }
    *APP_DATA_DIR_OVERRIDE.write() = Some(PathBuf::from(trimmed));
}

#[cfg(test)]
pub(crate) fn clear_app_data_dir_for_test() {
    *APP_DATA_DIR_OVERRIDE.write() = None;
}

pub fn set_export_dir(dir: &str) {
    let trimmed = dir.trim();
    if trimmed.is_empty() {
        return;
    }
    *EXPORT_DIR_OVERRIDE.write() = Some(PathBuf::from(trimmed));
}

pub fn set_dev(dev: bool) {
    if PROFILE.load(Ordering::SeqCst) == 3 {
        return;
    }
    if dev && is_locked_release_env() {
        PROFILE.store(3, Ordering::SeqCst);
        return;
    }
    PROFILE.store(if dev { 2 } else { 1 }, Ordering::SeqCst);
}

pub fn is_dev() -> bool {
    let state = PROFILE.load(Ordering::SeqCst);
    if state == 3 || is_locked_release_env() {
        if state != 3 {
            PROFILE.store(3, Ordering::SeqCst);
        }
        if std::env::var("CHRONOS_PROFILE").is_ok_and(|v| v.trim().eq_ignore_ascii_case("dev")) {
            static LOGGED: std::sync::Once = std::sync::Once::new();
            LOGGED.call_once(|| {
                eprintln!("[profile] ignoring CHRONOS_PROFILE=dev in release profile");
            });
        }
        return false;
    }
    match state {
        2 => true,
        1 => false,
        _ => {
            let raw = std::env::var("CHRONOS_PROFILE").ok();
            let dev = resolve_is_dev_for(0, false, raw.as_deref());
            set_dev(dev);
            dev
        }
    }
}

/// Divisor de tempo para QA no perfil dev (`CHRONOS_QA_TIMESCALE`).
/// No perfil release é SEMPRE 1, ignorando qualquer variável de ambiente.
pub fn qa_timescale_for(dev: bool, raw_env: Option<&str>) -> u64 {
    if !dev {
        return 1;
    }
    raw_env
        .and_then(|s| s.trim().parse::<u64>().ok())
        .filter(|&v| v >= 1)
        .unwrap_or(1)
}

pub fn qa_timescale() -> u64 {
    if !is_dev() {
        return 1;
    }
    let raw = std::env::var("CHRONOS_QA_TIMESCALE").ok();
    qa_timescale_for(true, raw.as_deref())
}

/// Divide um limite positivo em segundos pelo fator de QA (mínimo 1 s).
/// No perfil release devolve `secs` intacto.
pub fn scale_secs(secs: i64) -> i64 {
    if secs <= 0 {
        return secs;
    }
    let factor = qa_timescale() as i64;
    if factor <= 1 {
        return secs;
    }
    (secs / factor).max(1)
}

/// Divide uma `Duration` pelo fator de QA (mínimo 1 s para durações >= 1 s).
/// No perfil release devolve `d` intacto.
pub fn scale_duration(d: std::time::Duration) -> std::time::Duration {
    let secs = d.as_secs();
    if secs == 0 {
        return d;
    }
    let factor = qa_timescale();
    if factor <= 1 {
        return d;
    }
    std::time::Duration::from_secs((secs / factor).max(1))
}

pub fn api_port_for(dev: bool) -> u16 {
    if dev { 5545 } else { 4545 }
}

pub fn proxy_port_for(dev: bool) -> u16 {
    if dev { 5546 } else { 4546 }
}

pub fn sync_port_for(dev: bool) -> u16 {
    if dev { 5548 } else { 4548 }
}

pub fn data_dir_name_for(dev: bool) -> &'static str {
    if dev { "chronos-dev" } else { "chronos" }
}

/// Returns whether port override environment variables (`CHRONOS_*_BIND` / `CHRONOS_*_PORT`)
/// may take effect. Disabled in release builds and whenever Anti-Cheat or Parental
/// protection is active outside the database.
pub fn allow_port_env_for(
    debug_assertions: bool,
    is_test: bool,
    is_dev: bool,
    protection_state: &str,
) -> bool {
    (debug_assertions || is_test) && (is_dev || is_test) && protection_state == "none"
}

fn is_protected_for_ports(os: &str, protection_state: &str) -> bool {
    if os == "android" {
        protection_state.starts_with("ab:") || protection_state == "parental"
    } else {
        protection_state != "none"
    }
}

fn parse_port_from_bind(raw: &str) -> Option<u16> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(addr) = trimmed.parse::<std::net::SocketAddr>() {
        return (addr.port() > 0).then_some(addr.port());
    }
    let (_, port_str) = trimmed.rsplit_once(':')?;
    let port = port_str.trim().parse::<u16>().ok()?;
    (port > 0).then_some(port)
}

fn parse_port_str(raw: &str) -> Option<u16> {
    let port = raw.trim().parse::<u16>().ok()?;
    (port > 0).then_some(port)
}

#[allow(clippy::too_many_arguments)]
pub fn resolve_port_for(
    os: &str,
    default_release_port: u16,
    default_dev_port: u16,
    debug_assertions: bool,
    is_test: bool,
    is_dev: bool,
    protection_state: &str,
    bind_env: Option<&str>,
    port_env: Option<&str>,
) -> u16 {
    if is_protected_for_ports(os, protection_state) {
        return if is_dev {
            default_dev_port
        } else {
            default_release_port
        };
    }
    if allow_port_env_for(debug_assertions, is_test, is_dev, protection_state) {
        if let Some(p) = bind_env.and_then(parse_port_from_bind) {
            return p;
        }
        if let Some(p) = port_env.and_then(parse_port_str) {
            return p;
        }
    }
    if is_dev { default_dev_port } else { default_release_port }
}

#[allow(clippy::too_many_arguments)]
pub fn resolve_bind_addr_for(
    os: &str,
    default_release_port: u16,
    default_dev_port: u16,
    debug_assertions: bool,
    is_test: bool,
    is_dev: bool,
    protection_state: &str,
    bind_env: Option<&str>,
    port_env: Option<&str>,
) -> String {
    if !is_protected_for_ports(os, protection_state)
        && allow_port_env_for(debug_assertions, is_test, is_dev, protection_state)
    {
        if let Some(raw) = non_empty(bind_env) {
            if parse_port_from_bind(raw).is_some() {
                return raw.to_string();
            }
        }
    }
    let port = resolve_port_for(
        os,
        default_release_port,
        default_dev_port,
        debug_assertions,
        is_test,
        is_dev,
        protection_state,
        bind_env,
        port_env,
    );
    format!("127.0.0.1:{port}")
}

/// W-COUNT-SLOW (16/12): as funções de porta são chamadas várias vezes por comparação de site (`self_guard::chronos_ports`).
/// No Windows release o estado de proteção vem do serviço Guard por IPC; consultar a cada chamada levava o tick a 3–5 s
/// e o Guard a ~90% de CPU. As portas não mudam em execução: reaproveita o estado por `PORT_PROTECTION_TTL`.
pub(crate) const PORT_PROTECTION_TTL: std::time::Duration = std::time::Duration::from_secs(5);
static PORT_PROTECTION_CACHE: parking_lot::Mutex<Option<(std::time::Instant, String)>> = parking_lot::Mutex::new(None);

pub(crate) fn ttl_cached_state(
    cache: &parking_lot::Mutex<Option<(std::time::Instant, String)>>,
    now: std::time::Instant,
    ttl: std::time::Duration,
    provider: impl FnOnce() -> String,
) -> String {
    let mut guard = cache.lock();
    if let Some((at, state)) = guard.as_ref() {
        if now.saturating_duration_since(*at) < ttl {
            return state.clone();
        }
    }
    let state = provider();
    *guard = Some((now, state.clone()));
    state
}

fn port_protection_state() -> String {
    if cfg!(test) {
        return crate::protection_state_outside_db();
    }
    ttl_cached_state(&PORT_PROTECTION_CACHE, std::time::Instant::now(), PORT_PROTECTION_TTL, crate::protection_state_outside_db)
}

pub fn api_port() -> u16 {
    let bind_env = std::env::var("CHRONOS_API_BIND").ok();
    let port_env = std::env::var("CHRONOS_API_PORT").ok();
    let protection = port_protection_state();
    resolve_port_for(
        std::env::consts::OS,
        4545,
        5545,
        cfg!(debug_assertions),
        cfg!(test),
        is_dev(),
        &protection,
        bind_env.as_deref(),
        port_env.as_deref(),
    )
}

pub fn api_bind_addr() -> String {
    let bind_env = std::env::var("CHRONOS_API_BIND").ok();
    let port_env = std::env::var("CHRONOS_API_PORT").ok();
    let protection = port_protection_state();
    resolve_bind_addr_for(
        std::env::consts::OS,
        4545,
        5545,
        cfg!(debug_assertions),
        cfg!(test),
        is_dev(),
        &protection,
        bind_env.as_deref(),
        port_env.as_deref(),
    )
}

pub fn proxy_port() -> u16 {
    let bind_env = std::env::var("CHRONOS_PROXY_BIND").ok();
    let port_env = std::env::var("CHRONOS_PROXY_PORT").ok();
    let protection = port_protection_state();
    resolve_port_for(
        std::env::consts::OS,
        4546,
        5546,
        cfg!(debug_assertions),
        cfg!(test),
        is_dev(),
        &protection,
        bind_env.as_deref(),
        port_env.as_deref(),
    )
}

pub fn proxy_bind_addr() -> String {
    let bind_env = std::env::var("CHRONOS_PROXY_BIND").ok();
    let port_env = std::env::var("CHRONOS_PROXY_PORT").ok();
    let protection = port_protection_state();
    resolve_bind_addr_for(
        std::env::consts::OS,
        4546,
        5546,
        cfg!(debug_assertions),
        cfg!(test),
        is_dev(),
        &protection,
        bind_env.as_deref(),
        port_env.as_deref(),
    )
}

pub fn sync_port() -> u16 {
    let port_env = std::env::var("CHRONOS_SYNC_PORT").ok();
    let protection = port_protection_state();
    resolve_port_for(
        std::env::consts::OS,
        4548,
        5548,
        cfg!(debug_assertions),
        cfg!(test),
        is_dev(),
        &protection,
        None,
        port_env.as_deref(),
    )
}

/// `http://127.0.0.1:<api port>`
pub fn api_base() -> String {
    format!("http://127.0.0.1:{}", api_port())
}

/// `127.0.0.1:<api port>` (for "is this our own page?" checks).
pub fn api_host() -> String {
    format!("127.0.0.1:{}", api_port())
}

fn non_empty(v: Option<&str>) -> Option<&str> {
    v.map(str::trim).filter(|s| !s.is_empty())
}

pub fn resolve_home_dir_for(
    os: &str,
    home_env: Option<&str>,
    userprofile: Option<&str>,
    homedrive: Option<&str>,
    homepath: Option<&str>,
    temp_dir: &Path,
) -> PathBuf {
    if os == "windows" {
        if let Some(p) = non_empty(userprofile) {
            return PathBuf::from(p);
        }
        if let (Some(drive), Some(path)) = (non_empty(homedrive), non_empty(homepath)) {
            return PathBuf::from(format!("{drive}{path}"));
        }
        if let Some(p) = non_empty(home_env) {
            return PathBuf::from(p);
        }
        return temp_dir.to_path_buf();
    }
    if let Some(p) = non_empty(home_env) {
        return PathBuf::from(p);
    }
    PathBuf::from("/tmp")
}

pub fn home_dir() -> PathBuf {
    let home_env = std::env::var("HOME").ok();
    let userprofile = std::env::var("USERPROFILE").ok();
    let homedrive = std::env::var("HOMEDRIVE").ok();
    let homepath = std::env::var("HOMEPATH").ok();
    let tmp = std::env::temp_dir();
    resolve_home_dir_for(
        std::env::consts::OS,
        home_env.as_deref(),
        userprofile.as_deref(),
        homedrive.as_deref(),
        homepath.as_deref(),
        &tmp,
    )
}

pub fn resolve_data_dir_for(
    os: &str,
    is_dev: bool,
    app_data_override: Option<&Path>,
    home_dir: &Path,
    local_app_data: Option<&str>,
    temp_dir: &Path,
) -> PathBuf {
    let dir_name = data_dir_name_for(is_dev);
    if os == "android" {
        if let Some(dir) = app_data_override.filter(|p| !p.as_os_str().is_empty()) {
            return dir.to_path_buf();
        }
        return temp_dir.join(dir_name);
    }
    if os == "windows" {
        if let Some(local) = non_empty(local_app_data) {
            return PathBuf::from(local).join(dir_name);
        }
    }
    home_dir.join(".local").join("share").join(dir_name)
}

pub fn resolve_export_dir_for(
    os: &str,
    export_override: Option<&Path>,
    data_dir: &Path,
    home_dir: &Path,
) -> PathBuf {
    if os == "android" {
        if let Some(dir) = export_override.filter(|p| !p.as_os_str().is_empty()) {
            return dir.to_path_buf();
        }
        return data_dir.join("Documents");
    }
    home_dir.join("Documents")
}

pub fn resolve_backup_search_dirs_for(
    os: &str,
    export_override: Option<&Path>,
    data_dir: &Path,
    home_dir: &Path,
) -> Vec<PathBuf> {
    if os == "android" {
        let mut dirs = Vec::new();
        let primary = resolve_export_dir_for(os, export_override, data_dir, home_dir);
        dirs.push(primary);
        let fallback_docs = data_dir.join("Documents");
        if !dirs.contains(&fallback_docs) {
            dirs.push(fallback_docs);
        }
        if let Some(parent) = export_override.and_then(|p| p.parent()) {
            let downloads = parent.join("Download");
            if !dirs.contains(&downloads) {
                dirs.push(downloads);
            }
        }
        return dirs;
    }
    vec![home_dir.join("Documents"), home_dir.join("Downloads")]
}

fn active_app_data_override() -> Option<PathBuf> {
    if let Some(p) = APP_DATA_DIR_OVERRIDE.read().clone() {
        return Some(p);
    }
    #[cfg(target_os = "android")]
    if let Some(conn) = crate::db::try_get_conn() {
        let guard = conn.lock();
        if let Some(db_path) = guard.path() {
            if !db_path.is_empty() && db_path != ":memory:" {
                if let Some(parent) = Path::new(db_path).parent() {
                    return Some(parent.to_path_buf());
                }
            }
        }
    }
    None
}

/// App data directory (`~/.local/share/chronos[-dev]` on Linux, `%LOCALAPPDATA%\chronos[-dev]` on Windows,
/// or the private `app_data_dir` passed to `setup_database` on Android).
pub fn data_dir() -> PathBuf {
    let override_dir = active_app_data_override();
    #[cfg(test)]
    if let Some(dir) = override_dir.as_ref().filter(|p| !p.as_os_str().is_empty()) {
        return dir.to_path_buf();
    }
    let local_app_data = std::env::var("LOCALAPPDATA").ok();
    let home = home_dir();
    let tmp = std::env::temp_dir();
    resolve_data_dir_for(
        std::env::consts::OS,
        is_dev(),
        override_dir.as_deref(),
        &home,
        local_app_data.as_deref(),
        &tmp,
    )
}

/// Default writable export directory for backups and CSV history exports.
pub fn export_dir() -> PathBuf {
    let export_override = EXPORT_DIR_OVERRIDE.read().clone();
    let data = data_dir();
    let home = home_dir();
    resolve_export_dir_for(std::env::consts::OS, export_override.as_deref(), &data, &home)
}

/// Directories scanned for existing `chronos-backup-*.json` files.
pub fn backup_search_dirs() -> Vec<PathBuf> {
    let export_override = EXPORT_DIR_OVERRIDE.read().clone();
    let data = data_dir();
    let home = home_dir();
    resolve_backup_search_dirs_for(std::env::consts::OS, export_override.as_deref(), &data, &home)
}

/// System-wide side effects (launcher `.desktop` wrappers, Lutris DB edits, guard)
/// only belong to the release install.
pub fn allows_system_integrations() -> bool {
    !is_dev()
}

/// Returns true when enforcement policies should be applied: always in release,
/// and in dev only when `CHRONOS_DEV_APPLY_POLICIES=1` is explicitly set.
pub fn should_dev_apply_policies_for(dev: bool, raw_env: Option<&str>) -> bool {
    if !dev {
        return true;
    }
    raw_env.is_some_and(|v| v == "1")
}

pub fn should_dev_apply_policies() -> bool {
    if !is_dev() {
        return true;
    }
    let raw = std::env::var("CHRONOS_DEV_APPLY_POLICIES").ok();
    should_dev_apply_policies_for(true, raw.as_deref())
}

#[cfg(test)]
mod tests {
    // W-COUNT-SLOW: dentro do TTL o estado vem do cache (1 consulta ao Guard); depois do TTL consulta de novo.
    #[test]
    fn wcs_port_protection_state_cached_within_ttl() {
        let cache = parking_lot::Mutex::new(None);
        let calls = std::cell::Cell::new(0);
        let provider = || {
            calls.set(calls.get() + 1);
            format!("state{}", calls.get())
        };
        let t0 = std::time::Instant::now();
        let ttl = super::PORT_PROTECTION_TTL;
        assert_eq!(super::ttl_cached_state(&cache, t0, ttl, provider), "state1");
        assert_eq!(super::ttl_cached_state(&cache, t0 + std::time::Duration::from_millis(100), ttl, provider), "state1");
        assert_eq!(super::ttl_cached_state(&cache, t0 + ttl - std::time::Duration::from_millis(1), ttl, provider), "state1");
        assert_eq!(calls.get(), 1);
        assert_eq!(super::ttl_cached_state(&cache, t0 + ttl, ttl, provider), "state2");
        assert_eq!(calls.get(), 2);
    }

    use super::*;

    #[test]
    fn test_profile_ports_and_dirs() {
        assert_eq!((api_port_for(true), proxy_port_for(true), sync_port_for(true)), (5545, 5546, 5548));
        assert_eq!((api_port_for(false), proxy_port_for(false), sync_port_for(false)), (4545, 4546, 4548));
        assert_eq!(data_dir_name_for(true), "chronos-dev");
        assert_eq!(data_dir_name_for(false), "chronos");
    }

    #[test]
    fn test_platform_paths_linux_windows_android() {
        let tmp = Path::new("/tmp");

        // Linux: uses $HOME
        let linux_home = resolve_home_dir_for("linux", Some("/home/alice"), None, None, None, tmp);
        assert_eq!(linux_home, PathBuf::from("/home/alice"));
        assert_eq!(
            resolve_data_dir_for("linux", false, Some(Path::new("/home/alice/Documents")), &linux_home, None, tmp),
            PathBuf::from("/home/alice/.local/share/chronos")
        );
        assert_eq!(
            resolve_export_dir_for("linux", None, Path::new("/home/alice/.local/share/chronos"), &linux_home),
            PathBuf::from("/home/alice/Documents")
        );
        assert_eq!(
            resolve_backup_search_dirs_for("linux", None, Path::new("/home/alice/.local/share/chronos"), &linux_home),
            vec![
                PathBuf::from("/home/alice/Documents"),
                PathBuf::from("/home/alice/Downloads"),
            ]
        );

        // Windows: uses %USERPROFILE% (or %HOMEDRIVE%%HOMEPATH%), never /tmp
        let win_home = resolve_home_dir_for("windows", None, Some(r"C:\Users\Alice"), None, None, tmp);
        assert_eq!(win_home, PathBuf::from(r"C:\Users\Alice"));
        let win_home_fallback = resolve_home_dir_for("windows", None, Some(""), Some("D:"), Some(r"\Users\Bob"), tmp);
        assert_eq!(win_home_fallback, PathBuf::from(r"D:\Users\Bob"));
        assert_eq!(
            resolve_data_dir_for("windows", true, None, &win_home, Some(r"C:\Users\Alice\AppData\Local"), tmp),
            PathBuf::from(r"C:\Users\Alice\AppData\Local").join("chronos-dev")
        );
        assert_eq!(
            resolve_export_dir_for("windows", None, Path::new(r"C:\Users\Alice\AppData\Local\chronos"), &win_home),
            PathBuf::from(r"C:\Users\Alice").join("Documents")
        );
        assert_eq!(
            resolve_backup_search_dirs_for("windows", None, Path::new(r"C:\Users\Alice\AppData\Local\chronos"), &win_home),
            vec![
                PathBuf::from(r"C:\Users\Alice").join("Documents"),
                PathBuf::from(r"C:\Users\Alice").join("Downloads"),
            ]
        );

        // Android: data_dir uses app_data_dir (not "/" from $HOME), export uses external Documents or internal fallback
        let android_home = resolve_home_dir_for("android", Some("/"), None, None, None, tmp);
        let android_data = resolve_data_dir_for(
            "android",
            true,
            Some(Path::new("/data/user/0/io.github.danielwu05.chronos/app_flutter")),
            &android_home,
            None,
            tmp,
        );
        assert_eq!(
            android_data,
            PathBuf::from("/data/user/0/io.github.danielwu05.chronos/app_flutter")
        );
        let android_export = resolve_export_dir_for(
            "android",
            Some(Path::new("/storage/emulated/0/Android/data/io.github.danielwu05.chronos/files/Documents")),
            &android_data,
            &android_home,
        );
        assert_eq!(
            android_export,
            PathBuf::from("/storage/emulated/0/Android/data/io.github.danielwu05.chronos/files/Documents")
        );
        let android_export_fallback = resolve_export_dir_for("android", None, &android_data, &android_home);
        assert_eq!(
            android_export_fallback,
            PathBuf::from("/data/user/0/io.github.danielwu05.chronos/app_flutter/Documents")
        );
    }

    #[test]
    fn test_qa_timescale_always_one_in_release() {
        // Release nunca escala, mesmo com variável válida
        assert_eq!(qa_timescale_for(false, Some("60")), 1);
        assert_eq!(qa_timescale_for(false, Some("3600")), 1);
        assert_eq!(qa_timescale_for(false, None), 1);

        // Dev aceita fator >= 1 e ignora inválidos/zero/negativos
        assert_eq!(qa_timescale_for(true, Some("60")), 60);
        assert_eq!(qa_timescale_for(true, Some(" 120 ")), 120);
        assert_eq!(qa_timescale_for(true, Some("0")), 1);
        assert_eq!(qa_timescale_for(true, Some("-5")), 1);
        assert_eq!(qa_timescale_for(true, Some("abc")), 1);
        assert_eq!(qa_timescale_for(true, None), 1);

        // No perfil release ativo, scale_secs e scale_duration mantêm os valores originais
        let prev = is_dev();
        set_dev(false);
        assert_eq!(qa_timescale(), 1);
        assert_eq!(scale_secs(1800), 1800);
        assert_eq!(scale_secs(86400), 86400);
        assert_eq!(
            scale_duration(std::time::Duration::from_secs(60)),
            std::time::Duration::from_secs(60)
        );
        set_dev(prev);
    }

    #[test]
    fn test_port_env_guard_release_ab_and_test() {
        // (a) Env ignorada em binario release (!debug_assertions && !cfg!(test))
        assert!(!allow_port_env_for(false, false, false, "none"));
        assert!(!allow_port_env_for(false, false, true, "none"));
        assert_eq!(
            resolve_port_for("linux", 4545, 5545, false, false, false, "none", Some("127.0.0.1:19999"), Some("19998")),
            4545
        );
        assert_eq!(
            resolve_port_for("linux", 4545, 5545, false, false, true, "none", Some("127.0.0.1:19999"), Some("19998")),
            5545
        );
        assert_eq!(
            resolve_bind_addr_for("linux", 4546, 5546, false, false, false, "none", Some("127.0.0.1:19999"), None),
            "127.0.0.1:4546"
        );

        // (b1) dev + AB/parental ativo + env setada -> ignora env, mantem portas padrao do perfil DEV (5545/5546/5548)
        assert!(!allow_port_env_for(true, true, true, "ab:0"));
        assert!(!allow_port_env_for(true, false, true, "parental"));
        assert_eq!(
            resolve_port_for("linux", 4545, 5545, true, true, true, "ab:0", Some("127.0.0.1:19999"), Some("19998")),
            5545
        );
        assert_eq!(
            resolve_bind_addr_for("linux", 4545, 5545, true, true, true, "ab:0", Some("127.0.0.1:19999"), Some("19998")),
            "127.0.0.1:5545"
        );
        assert_eq!(
            resolve_port_for("linux", 4546, 5546, true, true, true, "parental", Some("127.0.0.1:19999"), None),
            5546
        );
        assert_eq!(
            resolve_bind_addr_for("linux", 4546, 5546, true, true, true, "parental", Some("127.0.0.1:19999"), None),
            "127.0.0.1:5546"
        );
        assert_eq!(
            resolve_port_for("linux", 4548, 5548, true, true, true, "ab:123", None, Some("19997")),
            5548
        );

        // (b2) release + AB/parental ativo + env setada -> ignora env, usa portas padrao RELEASE (4545/4546/4548)
        assert!(!allow_port_env_for(true, true, false, "ab:0"));
        assert!(!allow_port_env_for(false, false, false, "ab:0"));
        assert_eq!(
            resolve_port_for("linux", 4545, 5545, true, true, false, "ab:0", Some("127.0.0.1:19999"), Some("19998")),
            4545
        );
        assert_eq!(
            resolve_bind_addr_for("linux", 4546, 5546, true, true, false, "parental", Some("127.0.0.1:19999"), None),
            "127.0.0.1:4546"
        );
        assert_eq!(
            resolve_port_for("linux", 4548, 5548, false, false, false, "ab:123", None, Some("19997")),
            4548
        );

        // (c) dev sem AB + env (debug/test) -> usa porta da env
        assert!(allow_port_env_for(true, false, true, "none"));
        assert_eq!(
            resolve_port_for("linux", 4545, 5545, true, false, true, "none", Some("127.0.0.1:19991"), None),
            19991
        );
        assert_eq!(
            resolve_bind_addr_for("linux", 4546, 5546, true, false, true, "none", None, Some("19992")),
            "127.0.0.1:19992"
        );
        assert_eq!(
            resolve_port_for("linux", 4548, 5548, true, false, true, "none", None, Some("19993")),
            19993
        );
        let prev_dev = is_dev();
        set_dev(true);
        let prev_api_bind = std::env::var_os("CHRONOS_API_BIND");
        let prev_proxy_bind = std::env::var_os("CHRONOS_PROXY_BIND");
        let prev_sync_port = std::env::var_os("CHRONOS_SYNC_PORT");
        unsafe {
            std::env::set_var("CHRONOS_API_BIND", "127.0.0.1:18451");
            std::env::set_var("CHRONOS_PROXY_BIND", "127.0.0.1:18452");
            std::env::set_var("CHRONOS_SYNC_PORT", "18453");
        }
        assert_eq!(api_port(), 18451);
        assert_eq!(api_bind_addr(), "127.0.0.1:18451");
        assert_eq!(api_base(), "http://127.0.0.1:18451");
        assert_eq!(proxy_port(), 18452);
        assert_eq!(proxy_bind_addr(), "127.0.0.1:18452");
        assert_eq!(sync_port(), 18453);
        unsafe {
            match prev_api_bind {
                Some(v) => std::env::set_var("CHRONOS_API_BIND", v),
                None => std::env::remove_var("CHRONOS_API_BIND"),
            }
            match prev_proxy_bind {
                Some(v) => std::env::set_var("CHRONOS_PROXY_BIND", v),
                None => std::env::remove_var("CHRONOS_PROXY_BIND"),
            }
            match prev_sync_port {
                Some(v) => std::env::set_var("CHRONOS_SYNC_PORT", v),
                None => std::env::remove_var("CHRONOS_SYNC_PORT"),
            }
        }
        set_dev(prev_dev);
    }

    #[test]
    fn test_locked_release_ignores_chronos_profile_while_keeping_dev_daemon_working() {
        // Root (euid 0) outside tests locks release even when executable is elsewhere
        assert!(should_lock_release_for(false, Some(0), Some(Path::new("/tmp/chronos_vault"))));
        assert!(!resolve_is_dev_for(0, true, Some("dev")));
        assert!(!resolve_is_dev_for(2, true, Some("dev")));

        // Root-only Guard install & bundle paths lock release even for non-root callers
        assert!(should_lock_release_for(
            false,
            Some(1000),
            Some(Path::new("/usr/local/lib/chronos/chronos_vault")),
        ));
        assert!(should_lock_release_for(
            false,
            Some(1000),
            Some(Path::new("/usr/local/lib/chronos/bundle/chronos_proxy")),
        ));
        assert!(!resolve_is_dev_for(
            0,
            should_lock_release_for(
                false,
                Some(1000),
                Some(Path::new("/usr/local/lib/chronos/bundle/chronos_proxy")),
            ),
            Some("dev"),
        ));

        // Prefix lookalike must NOT match
        assert!(!should_lock_release_for(
            false,
            Some(1000),
            Some(Path::new("/usr/local/lib/chronos-fake/chronos_proxy")),
        ));

        // User dev daemon copied to ~/.local/share/chronos-dev/bin/chronos_proxy (even if compiled
        // with --release) is NOT locked and continues honoring CHRONOS_PROFILE=dev
        let dev_daemon = Path::new("/home/user/.local/share/chronos-dev/bin/chronos_proxy");
        let locked_dev_daemon = should_lock_release_for(false, Some(1000), Some(dev_daemon));
        assert!(!locked_dev_daemon);
        assert!(resolve_is_dev_for(0, locked_dev_daemon, Some("dev")));
        assert!(!resolve_is_dev_for(0, locked_dev_daemon, None));

        // Unit tests running as root keep cfg!(test) flexibility
        assert!(!should_lock_release_for(true, Some(0), Some(Path::new("/tmp/test_bin"))));
    }
}
