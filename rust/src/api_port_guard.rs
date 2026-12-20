use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicBool, Ordering};

pub const TAMPER_API_PORT_BUSY: &str = "api_port_busy";
pub const TAMPER_API_PORT_BUSY_MIN_SECS: u64 = 15;
pub const API_RETRY_MAX_BACKOFF_SECS: u64 = 30;
const PROXY_ERROR_LOG_MAX_BYTES: u64 = 256 * 1024;
const PROXY_ERROR_MAX_LINE_BYTES: usize = 1024;
static API_ERROR_LOG_LOCK: Mutex<()> = Mutex::new(());

const CHRONOS_BUNDLE_DIR: &str = "/usr/local/lib/chronos/bundle";
const CHRONOS_INSTALL_DIR: &str = "/usr/local/lib/chronos";
const CHRONOS_PROCESS_NAMES: &[&str] = &[
    "chronos_app",
    "chronos-app",
    "chronos_app.dev",
    "chronos_proxy",
    "chronos-proxy",
    "chronos_vault",
    "chronos-vault",
    "chronos-guard",
    "chronos_guard",
    "chronos_guard_win",
    "chronos",
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PortOwner {
    pub pid: Option<u32>,
    pub name: Option<String>,
    pub uid: Option<u32>,
    pub inode: u64,
    pub exe: Option<PathBuf>,
}

impl PortOwner {
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if let Some(pid) = self.pid {
            parts.push(format!("pid={pid}"));
        }
        if let Some(ref name) = self.name {
            if !name.is_empty() {
                parts.push(format!("name={name}"));
            }
        }
        if let Some(uid) = self.uid {
            parts.push(format!("uid={uid}"));
        }
        if parts.is_empty() {
            format!("inode={}", self.inode)
        } else {
            parts.join(" ")
        }
    }
}

/// Exponential backoff in seconds: `1 -> 2 -> 4 -> 8 -> 16 -> 30 -> 30 ...`
pub fn api_retry_backoff_secs(failure_count: u32) -> u64 {
    if failure_count == 0 {
        return 0;
    }
    let shift = failure_count.saturating_sub(1).min(5);
    (1u64 << shift).min(API_RETRY_MAX_BACKOFF_SECS)
}

pub fn is_port_busy_error(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("address already in use")
        || lower.contains("os error 98")
        || lower.contains("eaddrinuse")
}

pub fn extract_port_from_bind(bind_addr: &str) -> Option<u16> {
    if let Ok(sock) = bind_addr.parse::<std::net::SocketAddr>() {
        return Some(sock.port());
    }
    bind_addr.rsplit(':').next()?.trim().parse::<u16>().ok()
}

fn sanitize_error_line(message: &str) -> String {
    let mut out = String::with_capacity(message.len().min(PROXY_ERROR_MAX_LINE_BYTES));
    for ch in message.chars() {
        let mapped = if matches!(ch, '\r' | '\n' | '\0') { ' ' } else { ch };
        if out.len() + mapped.len_utf8() > PROXY_ERROR_MAX_LINE_BYTES {
            break;
        }
        out.push(mapped);
    }
    out.trim().to_string()
}

pub fn append_proxy_error_line_to(path: &Path, message: &str) {
    use std::io::Write;
    let clean = sanitize_error_line(message);
    if clean.is_empty() {
        return;
    }
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let line = format!("{ts} {clean}\n");
    let bytes = line.as_bytes();

    let _guard = API_ERROR_LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(meta) = std::fs::metadata(path) {
        if meta.len() >= PROXY_ERROR_LOG_MAX_BYTES
            || meta.len().saturating_add(bytes.len() as u64) > PROXY_ERROR_LOG_MAX_BYTES
        {
            let mut rotated_os = path.as_os_str().to_os_string();
            rotated_os.push(".1");
            let rotated = PathBuf::from(rotated_os);
            let _ = std::fs::remove_file(&rotated);
            let _ = std::fs::rename(path, &rotated);
        }
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(bytes);
    }
}

pub fn format_api_port_busy_detail(
    bind_addr: &str,
    owner: Option<&PortOwner>,
    retry_secs: u64,
    err: &str,
) -> String {
    let port_label = extract_port_from_bind(bind_addr)
        .map(|p| p.to_string())
        .unwrap_or_else(|| bind_addr.to_string());
    let owner_label = owner
        .map(PortOwner::summary)
        .unwrap_or_else(|| "unknown".to_string());
    format!(
        "API port {port_label} busy (owner: {owner_label}); retrying in {retry_secs}s: {err}"
    )
}

fn normalize_exe_path(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(stripped) = s.strip_suffix(" (deleted)") {
        PathBuf::from(stripped)
    } else {
        path.to_path_buf()
    }
}

fn is_chronos_process_name(name: &str) -> bool {
    let trimmed = name.trim().to_ascii_lowercase();
    let stem = trimmed.strip_suffix(".exe").unwrap_or(&trimmed);
    CHRONOS_PROCESS_NAMES.contains(&stem)
}

fn is_shell_exe(exe: &Path) -> bool {
    let norm = normalize_exe_path(exe);
    let Some(file_name) = norm.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    matches!(
        file_name.to_ascii_lowercase().as_str(),
        "bash" | "sh" | "dash"
    )
}

#[cfg(unix)]
fn current_uid() -> Option<u32> {
    Some(unsafe { libc::geteuid() })
}

#[cfg(not(unix))]
fn current_uid() -> Option<u32> {
    None
}

fn is_chronos_exe_path(exe: &Path, self_exe: Option<&Path>) -> bool {
    let norm_exe = normalize_exe_path(exe);
    if norm_exe.starts_with(CHRONOS_BUNDLE_DIR) || norm_exe.starts_with(CHRONOS_INSTALL_DIR) {
        return true;
    }
    if let Some(se) = self_exe {
        let norm_se = normalize_exe_path(se);
        if norm_exe == norm_se {
            return true;
        }
        if let (Ok(c_exe), Ok(c_se)) = (std::fs::canonicalize(&norm_exe), std::fs::canonicalize(&norm_se)) {
            if c_exe == c_se {
                return true;
            }
            if let (Some(d_exe), Some(d_se)) = (c_exe.parent(), c_se.parent()) {
                if d_exe == d_se {
                    return true;
                }
            }
        }
        if let (Some(d_exe), Some(d_se)) = (norm_exe.parent(), norm_se.parent()) {
            if d_exe == d_se {
                return true;
            }
        }
    }
    false
}

/// Returns `true` when the socket owner is a known Chronos process (`chronos_app`,
/// `chronos_proxy`, `chronos_vault`, `chronos-guard`, or the same bundle executable).
pub fn is_chronos_port_owner(owner: Option<&PortOwner>, self_exe: Option<&Path>) -> bool {
    let Some(owner) = owner else {
        return false;
    };
    if owner.pid.is_some_and(|pid| pid == std::process::id()) {
        return true;
    }
    if let Some(ref exe) = owner.exe {
        if is_chronos_exe_path(exe, self_exe) {
            return true;
        }
        if is_shell_exe(exe) {
            let different_user = match (owner.uid, current_uid()) {
                (Some(owner_uid), Some(me)) => owner_uid != me,
                _ => false,
            };
            return different_user && owner.name.as_deref().is_some_and(is_chronos_process_name);
        }
        return false;
    }
    owner.name.as_deref().is_some_and(is_chronos_process_name)
}

/// Runs the local API server loop with endless exponential backoff (`1..=30s`) on failures.
pub async fn run_api_server_with_retry_hooks<
    Serve,
    ServeFut,
    Sleep,
    SleepFut,
    Now,
    Inspect,
    LogErr,
    LogTamper,
    ShouldStop,
>(
    bind_addr: &str,
    mut serve_fn: Serve,
    mut sleep_fn: Sleep,
    mut now_fn: Now,
    self_exe: Option<&Path>,
    mut inspect_owner_fn: Inspect,
    mut log_error_fn: LogErr,
    mut log_tamper_fn: LogTamper,
    mut should_stop_fn: ShouldStop,
) where
    Serve: FnMut(String) -> ServeFut,
    ServeFut: Future<Output = Result<(), String>>,
    Sleep: FnMut(Duration) -> SleepFut,
    SleepFut: Future<Output = ()>,
    Now: FnMut() -> Instant,
    Inspect: FnMut(u16) -> Option<PortOwner>,
    LogErr: FnMut(&str),
    LogTamper: FnMut(&str, &str),
    ShouldStop: FnMut() -> bool,
{
    let port = extract_port_from_bind(bind_addr);
    let mut failure_count: u32 = 0;
    let mut last_err_owner: Option<Option<u32>> = None;
    let mut non_chronos_since: Option<(Option<u32>, Instant)> = None;
    let mut tamper_logged_for_episode = false;

    loop {
        if should_stop_fn() {
            return;
        }
        match serve_fn(bind_addr.to_string()).await {
            Ok(()) => return,
            Err(err) => {
                if should_stop_fn() {
                    return;
                }
                failure_count = failure_count.saturating_add(1);
                let delay_secs = api_retry_backoff_secs(failure_count);
                if is_port_busy_error(&err) {
                    let owner = port.and_then(&mut inspect_owner_fn);
                    let owner_pid = owner.as_ref().and_then(|o| o.pid);
                    let detail = format_api_port_busy_detail(
                        bind_addr,
                        owner.as_ref(),
                        delay_secs,
                        &err,
                    );
                    let err_owner_changed = last_err_owner.as_ref() != Some(&owner_pid);
                    if failure_count == 1 || failure_count % 10 == 0 || err_owner_changed {
                        log_error_fn(&detail);
                        eprintln!("chronos_proxy API: {detail}");
                        last_err_owner = Some(owner_pid);
                    }

                    if is_chronos_port_owner(owner.as_ref(), self_exe) {
                        non_chronos_since = None;
                        tamper_logged_for_episode = false;
                    } else {
                        let now = now_fn();
                        let same_episode = non_chronos_since
                            .as_ref()
                            .is_some_and(|(prev_pid, _)| *prev_pid == owner_pid);
                        if !same_episode {
                            non_chronos_since = Some((owner_pid, now));
                            tamper_logged_for_episode = false;
                        }
                        if !tamper_logged_for_episode {
                            if let Some((_, since)) = non_chronos_since {
                                if now.saturating_duration_since(since)
                                    >= Duration::from_secs(TAMPER_API_PORT_BUSY_MIN_SECS)
                                {
                                    log_tamper_fn(TAMPER_API_PORT_BUSY, &detail);
                                    tamper_logged_for_episode = true;
                                }
                            }
                        }
                    }
                } else {
                    non_chronos_since = None;
                    tamper_logged_for_episode = false;
                    let detail = format!(
                        "API server error on {bind_addr}; retrying in {delay_secs}s: {err}"
                    );
                    if failure_count == 1 || failure_count % 10 == 0 {
                        log_error_fn(&detail);
                        eprintln!("chronos_proxy API: {detail}");
                    }
                }
                sleep_fn(Duration::from_secs(delay_secs)).await;
            }
        }
    }
}

#[cfg(target_os = "linux")]
pub async fn run_api_server_with_retry(bind_addr: &str, shutdown_requested: &AtomicBool) {
    let error_log_path = crate::profile::data_dir().join("proxy-errors.log");
    let self_exe = std::env::current_exe().ok();
    run_api_server_with_retry_hooks(
        bind_addr,
        |addr| async move { crate::local_api::run_local_api_server(&addr).await },
        tokio::time::sleep,
        Instant::now,
        self_exe.as_deref(),
        crate::platform::linux::port_owner::find_tcp_port_owner,
        |msg| append_proxy_error_line_to(&error_log_path, msg),
        |kind, detail| {
            let _ = crate::log_tamper_platform(kind, detail);
        },
        || shutdown_requested.load(Ordering::SeqCst),
    )
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    #[test]
    fn backoff_doubles_and_caps_at_30s() {
        let got: Vec<u64> = (1..=9).map(api_retry_backoff_secs).collect();
        assert_eq!(got, vec![1, 2, 4, 8, 16, 30, 30, 30, 30]);
        assert_eq!(api_retry_backoff_secs(100), 30);
    }

    #[test]
    fn retry_with_fake_clock_logs_tamper_and_recovers_on_port_release() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        rt.block_on(async {
            let attempts = Rc::new(AtomicU32::new(0));
            let fake_clock_secs = Rc::new(RefCell::new(0u64));
            let sleeps = Rc::new(RefCell::new(Vec::<u64>::new()));
            let err_logs = Rc::new(RefCell::new(Vec::<String>::new()));
            let tamper_logs = Rc::new(RefCell::new(Vec::<(String, String)>::new()));

            let base = Instant::now();
            let attempts_c = Rc::clone(&attempts);
            let fake_clock_c = Rc::clone(&fake_clock_secs);
            let fake_clock_now = Rc::clone(&fake_clock_secs);
            let sleeps_c = Rc::clone(&sleeps);
            let err_logs_c = Rc::clone(&err_logs);
            let tamper_logs_c = Rc::clone(&tamper_logs);

            run_api_server_with_retry_hooks(
                "127.0.0.1:4545",
                move |_addr| {
                    let n = attempts_c.fetch_add(1, Ordering::SeqCst) + 1;
                    async move {
                        if n <= 7 {
                            Err("Failed binding local API on 127.0.0.1:4545: Address already in use (os error 98)".to_string())
                        } else {
                            Ok(())
                        }
                    }
                },
                move |d| {
                    let secs = d.as_secs();
                    sleeps_c.borrow_mut().push(secs);
                    *fake_clock_c.borrow_mut() += secs;
                    async {}
                },
                move || base + Duration::from_secs(*fake_clock_now.borrow()),
                None,
                |port| {
                    assert_eq!(port, 4545);
                    Some(PortOwner {
                        pid: Some(4242),
                        name: Some("python3".to_string()),
                        uid: Some(1000),
                        inode: 987654,
                        exe: None,
                    })
                },
                move |msg| err_logs_c.borrow_mut().push(msg.to_string()),
                move |kind, detail| {
                    tamper_logs_c
                        .borrow_mut()
                        .push((kind.to_string(), detail.to_string()));
                },
                || false,
            )
            .await;

            assert_eq!(attempts.load(Ordering::SeqCst), 8);
            assert_eq!(*sleeps.borrow(), vec![1, 2, 4, 8, 16, 30, 30]);
            assert_eq!(*fake_clock_secs.borrow(), 91);

            let tlogs = tamper_logs.borrow();
            assert_eq!(tlogs.len(), 1, "tamper must be logged once per owner episode");
            assert_eq!(tlogs[0].0, TAMPER_API_PORT_BUSY);
            assert!(tlogs[0].1.contains("4545"));
            assert!(tlogs[0].1.contains("pid=4242"));
            assert!(tlogs[0].1.contains("name=python3"));

            let elogs = err_logs.borrow();
            assert_eq!(elogs.len(), 1);
            assert!(elogs[0].contains("pid=4242") && elogs[0].contains("name=python3"));
        });
    }

    #[test]
    fn non_busy_error_retries_without_tamper_and_stops_on_shutdown() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        rt.block_on(async {
            let stop = Rc::new(AtomicBool::new(false));
            let attempts = Rc::new(AtomicU32::new(0));
            let err_logs = Rc::new(RefCell::new(Vec::<String>::new()));
            let tamper_logs = Rc::new(RefCell::new(Vec::<(String, String)>::new()));

            let stop_c = Rc::clone(&stop);
            let stop_c2 = Rc::clone(&stop);
            let attempts_c = Rc::clone(&attempts);
            let err_logs_c = Rc::clone(&err_logs);
            let tamper_logs_c = Rc::clone(&tamper_logs);

            run_api_server_with_retry_hooks(
                "127.0.0.1:4545",
                move |_addr| {
                    let n = attempts_c.fetch_add(1, Ordering::SeqCst) + 1;
                    async move { Err(format!("transient error #{n}")) }
                },
                move |_d| {
                    stop_c.store(true, Ordering::SeqCst);
                    async {}
                },
                Instant::now,
                None,
                |_| None,
                move |msg| err_logs_c.borrow_mut().push(msg.to_string()),
                move |k, d| tamper_logs_c.borrow_mut().push((k.to_string(), d.to_string())),
                move || stop_c2.load(Ordering::SeqCst),
            )
            .await;

            assert_eq!(attempts.load(Ordering::SeqCst), 1);
            assert!(tamper_logs.borrow().is_empty());
            assert_eq!(err_logs.borrow().len(), 1);
        });
    }

    #[test]
    fn chronos_proxy_owner_releasing_in_3s_logs_zero_tamper() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        rt.block_on(async {
            let base = Instant::now();
            let clock = Rc::new(RefCell::new(0u64));
            let clock_s = Rc::clone(&clock);
            let clock_n = Rc::clone(&clock);
            let clock_now = Rc::clone(&clock);
            let err_logs = Rc::new(RefCell::new(Vec::<String>::new()));
            let err_logs_c = Rc::clone(&err_logs);
            let tamper_logs = Rc::new(RefCell::new(Vec::<(String, String)>::new()));
            let tamper_logs_c = Rc::clone(&tamper_logs);

            run_api_server_with_retry_hooks(
                "127.0.0.1:4545",
                move |_| {
                    let t = *clock_s.borrow();
                    async move {
                        if t < 3 {
                            Err("Address already in use (os error 98)".to_string())
                        } else {
                            Ok(())
                        }
                    }
                },
                move |d| {
                    *clock_n.borrow_mut() += d.as_secs();
                    async {}
                },
                move || base + Duration::from_secs(*clock_now.borrow()),
                None,
                |_| {
                    Some(PortOwner {
                        pid: Some(7777),
                        name: Some("chronos_proxy".to_string()),
                        uid: Some(1000),
                        inode: 111,
                        exe: None,
                    })
                },
                move |msg| err_logs_c.borrow_mut().push(msg.to_string()),
                move |k, d| tamper_logs_c.borrow_mut().push((k.to_string(), d.to_string())),
                || false,
            )
            .await;

            assert!(!err_logs.borrow().is_empty());
            assert_eq!(tamper_logs.borrow().len(), 0, "chronos_proxy owner must never log tamper");
        });
    }

    #[test]
    fn python3_owner_for_20s_logs_one_tamper() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        rt.block_on(async {
            let base = Instant::now();
            let clock = Rc::new(RefCell::new(0u64));
            let clock_s = Rc::clone(&clock);
            let clock_n = Rc::clone(&clock);
            let clock_now = Rc::clone(&clock);
            let tamper_logs = Rc::new(RefCell::new(Vec::<(String, String)>::new()));
            let tamper_logs_c = Rc::clone(&tamper_logs);

            run_api_server_with_retry_hooks(
                "127.0.0.1:4545",
                move |_| {
                    let t = *clock_s.borrow();
                    async move {
                        if t < 20 {
                            Err("Address already in use (os error 98)".to_string())
                        } else {
                            Ok(())
                        }
                    }
                },
                move |d| {
                    *clock_n.borrow_mut() += d.as_secs();
                    async {}
                },
                move || base + Duration::from_secs(*clock_now.borrow()),
                None,
                |_| {
                    Some(PortOwner {
                        pid: Some(4242),
                        name: Some("python3".to_string()),
                        uid: Some(1000),
                        inode: 222,
                        exe: Some(PathBuf::from("/usr/bin/python3")),
                    })
                },
                |_| {},
                move |k, d| tamper_logs_c.borrow_mut().push((k.to_string(), d.to_string())),
                || false,
            )
            .await;

            assert_eq!(tamper_logs.borrow().len(), 1);
            assert_eq!(tamper_logs.borrow()[0].0, TAMPER_API_PORT_BUSY);
        });
    }

    #[test]
    fn python3_owner_for_5s_logs_zero_tamper() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        rt.block_on(async {
            let base = Instant::now();
            let clock = Rc::new(RefCell::new(0u64));
            let clock_s = Rc::clone(&clock);
            let clock_n = Rc::clone(&clock);
            let clock_now = Rc::clone(&clock);
            let err_logs = Rc::new(RefCell::new(Vec::<String>::new()));
            let err_logs_c = Rc::clone(&err_logs);
            let tamper_logs = Rc::new(RefCell::new(Vec::<(String, String)>::new()));
            let tamper_logs_c = Rc::clone(&tamper_logs);

            run_api_server_with_retry_hooks(
                "127.0.0.1:4545",
                move |_| {
                    let t = *clock_s.borrow();
                    async move {
                        if t < 5 {
                            Err("Address already in use (os error 98)".to_string())
                        } else {
                            Ok(())
                        }
                    }
                },
                move |d| {
                    *clock_n.borrow_mut() += d.as_secs();
                    async {}
                },
                move || base + Duration::from_secs(*clock_now.borrow()),
                None,
                |_| {
                    Some(PortOwner {
                        pid: Some(4242),
                        name: Some("python3".to_string()),
                        uid: Some(1000),
                        inode: 222,
                        exe: Some(PathBuf::from("/usr/bin/python3")),
                    })
                },
                move |msg| err_logs_c.borrow_mut().push(msg.to_string()),
                move |k, d| tamper_logs_c.borrow_mut().push((k.to_string(), d.to_string())),
                || false,
            )
            .await;

            assert!(!err_logs.borrow().is_empty());
            assert_eq!(tamper_logs.borrow().len(), 0, "transient <15s busy must not log tamper");
        });
    }

    #[test]
    fn unknown_owner_without_pid_for_20s_logs_one_tamper() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        rt.block_on(async {
            let base = Instant::now();
            let clock = Rc::new(RefCell::new(0u64));
            let clock_s = Rc::clone(&clock);
            let clock_n = Rc::clone(&clock);
            let clock_now = Rc::clone(&clock);
            let tamper_logs = Rc::new(RefCell::new(Vec::<(String, String)>::new()));
            let tamper_logs_c = Rc::clone(&tamper_logs);

            run_api_server_with_retry_hooks(
                "127.0.0.1:4545",
                move |_| {
                    let t = *clock_s.borrow();
                    async move {
                        if t < 20 {
                            Err("Address already in use (os error 98)".to_string())
                        } else {
                            Ok(())
                        }
                    }
                },
                move |d| {
                    *clock_n.borrow_mut() += d.as_secs();
                    async {}
                },
                move || base + Duration::from_secs(*clock_now.borrow()),
                None,
                |_| None,
                |_| {},
                move |k, d| tamper_logs_c.borrow_mut().push((k.to_string(), d.to_string())),
                || false,
            )
            .await;

            assert_eq!(tamper_logs.borrow().len(), 1);
            assert_eq!(tamper_logs.borrow()[0].0, TAMPER_API_PORT_BUSY);
        });
    }

    #[test]
    fn chronos_app_and_bundle_exe_never_log_tamper_even_past_15s() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        rt.block_on(async {
            let mut owners = vec![
                PortOwner {
                    pid: Some(5001),
                    name: Some("chronos_app".to_string()),
                    uid: Some(1000),
                    inode: 1,
                    exe: Some(PathBuf::from("/usr/local/lib/chronos/bundle/chronos_app")),
                },
                PortOwner {
                    pid: Some(5003),
                    name: Some("renamed_old_bin".to_string()),
                    uid: Some(1000),
                    inode: 3,
                    exe: Some(PathBuf::from("/opt/custom/chronos_proxy (deleted)")),
                },
            ];
            // Unix-only: is_shell_exe checks current_uid() (#[cfg(unix)] geteuid, None on Windows),
            // and chronos-guard running as root under /usr/bin/bash only exists on Unix/Linux.
            #[cfg(unix)]
            owners.push(PortOwner {
                pid: Some(5002),
                name: Some("chronos-guard".to_string()),
                uid: Some(0),
                inode: 2,
                exe: Some(PathBuf::from("/usr/bin/bash")),
            });
            for owner in owners {
                let base = Instant::now();
                let clock = Rc::new(RefCell::new(0u64));
                let clock_s = Rc::clone(&clock);
                let clock_n = Rc::clone(&clock);
                let clock_now = Rc::clone(&clock);
                let err_logs = Rc::new(RefCell::new(Vec::<String>::new()));
                let err_logs_c = Rc::clone(&err_logs);
                let tamper_logs = Rc::new(RefCell::new(Vec::<(String, String)>::new()));
                let tamper_logs_c = Rc::clone(&tamper_logs);
                let self_exe = PathBuf::from("/opt/custom/chronos_proxy");

                run_api_server_with_retry_hooks(
                    "127.0.0.1:4545",
                    move |_| {
                        let t = *clock_s.borrow();
                        async move {
                            if t < 35 {
                                Err("Address already in use (os error 98)".to_string())
                            } else {
                                Ok(())
                            }
                        }
                    },
                    move |d| {
                        *clock_n.borrow_mut() += d.as_secs();
                        async {}
                    },
                    move || base + Duration::from_secs(*clock_now.borrow()),
                    Some(&self_exe),
                    move |_| Some(owner.clone()),
                    move |msg| err_logs_c.borrow_mut().push(msg.to_string()),
                    move |k, d| tamper_logs_c.borrow_mut().push((k.to_string(), d.to_string())),
                    || false,
                )
                .await;

                assert!(!err_logs.borrow().is_empty());
                assert_eq!(tamper_logs.borrow().len(), 0);
            }
        });
    }

    #[test]
    fn spoofed_comm_with_non_chronos_exe_logs_tamper_after_15s() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        rt.block_on(async {
            let base = Instant::now();
            let clock = Rc::new(RefCell::new(0u64));
            let clock_s = Rc::clone(&clock);
            let clock_n = Rc::clone(&clock);
            let clock_now = Rc::clone(&clock);
            let tamper_logs = Rc::new(RefCell::new(Vec::<(String, String)>::new()));
            let tamper_logs_c = Rc::clone(&tamper_logs);

            run_api_server_with_retry_hooks(
                "127.0.0.1:4545",
                move |_| {
                    let t = *clock_s.borrow();
                    async move {
                        if t < 20 {
                            Err("Address already in use (os error 98)".to_string())
                        } else {
                            Ok(())
                        }
                    }
                },
                move |d| {
                    *clock_n.borrow_mut() += d.as_secs();
                    async {}
                },
                move || base + Duration::from_secs(*clock_now.borrow()),
                None,
                |_| {
                    Some(PortOwner {
                        pid: Some(4242),
                        name: Some("chronos_proxy".to_string()),
                        uid: Some(1000),
                        inode: 222,
                        exe: Some(PathBuf::from("/usr/bin/python3")),
                    })
                },
                |_| {},
                move |k, d| tamper_logs_c.borrow_mut().push((k.to_string(), d.to_string())),
                || false,
            )
            .await;

            assert_eq!(tamper_logs.borrow().len(), 1);
        });
    }

    #[test]
    fn spoofed_exe_with_chronos_name_outside_bundle_logs_tamper_after_15s() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        rt.block_on(async {
            let base = Instant::now();
            let clock = Rc::new(RefCell::new(0u64));
            let clock_s = Rc::clone(&clock);
            let clock_n = Rc::clone(&clock);
            let clock_now = Rc::clone(&clock);
            let tamper_logs = Rc::new(RefCell::new(Vec::<(String, String)>::new()));
            let tamper_logs_c = Rc::clone(&tamper_logs);
            let self_exe = PathBuf::from("/opt/custom/chronos_proxy");

            run_api_server_with_retry_hooks(
                "127.0.0.1:4545",
                move |_| {
                    let t = *clock_s.borrow();
                    async move {
                        if t < 20 {
                            Err("Address already in use (os error 98)".to_string())
                        } else {
                            Ok(())
                        }
                    }
                },
                move |d| {
                    *clock_n.borrow_mut() += d.as_secs();
                    async {}
                },
                move || base + Duration::from_secs(*clock_now.borrow()),
                Some(&self_exe),
                |_| {
                    Some(PortOwner {
                        pid: Some(4343),
                        name: Some("chronos_proxy".to_string()),
                        uid: Some(1000),
                        inode: 333,
                        exe: Some(PathBuf::from("/home/u/chronos_proxy")),
                    })
                },
                |_| {},
                move |k, d| tamper_logs_c.borrow_mut().push((k.to_string(), d.to_string())),
                || false,
            )
            .await;

            assert_eq!(tamper_logs.borrow().len(), 1);
        });
    }

    #[test]
    fn owner_exe_in_same_dir_as_self_exe_never_logs_tamper() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        rt.block_on(async {
            let base = Instant::now();
            let clock = Rc::new(RefCell::new(0u64));
            let clock_s = Rc::clone(&clock);
            let clock_n = Rc::clone(&clock);
            let clock_now = Rc::clone(&clock);
            let tamper_logs = Rc::new(RefCell::new(Vec::<(String, String)>::new()));
            let tamper_logs_c = Rc::clone(&tamper_logs);
            let self_exe = PathBuf::from("/opt/custom/chronos_proxy");

            run_api_server_with_retry_hooks(
                "127.0.0.1:4545",
                move |_| {
                    let t = *clock_s.borrow();
                    async move {
                        if t < 25 {
                            Err("Address already in use (os error 98)".to_string())
                        } else {
                            Ok(())
                        }
                    }
                },
                move |d| {
                    *clock_n.borrow_mut() += d.as_secs();
                    async {}
                },
                move || base + Duration::from_secs(*clock_now.borrow()),
                Some(&self_exe),
                |_| {
                    Some(PortOwner {
                        pid: Some(4444),
                        name: Some("chronos_app".to_string()),
                        uid: Some(1000),
                        inode: 444,
                        exe: Some(PathBuf::from("/opt/custom/chronos_app")),
                    })
                },
                |_| {},
                move |k, d| tamper_logs_c.borrow_mut().push((k.to_string(), d.to_string())),
                || false,
            )
            .await;

            assert_eq!(tamper_logs.borrow().len(), 0);
        });
    }
}
