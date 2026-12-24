//! Standalone persistent daemon serving both Chronos selective proxy (`127.0.0.1:4546`)
//! and local Web API / blocked page (`127.0.0.1:4545`).

#[cfg(target_os = "linux")]
use std::path::PathBuf;
#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(target_os = "linux")]
use rust_lib_chronos_app::{db, grayscale, launchers, local_api, proxy};

#[cfg(target_os = "linux")]
static SHUTDOWN_REQUESTED: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "linux")]
extern "C" fn handle_shutdown_signal(_sig: libc::c_int) {
    SHUTDOWN_REQUESTED.store(true, Ordering::SeqCst);
}

#[cfg(target_os = "linux")]
fn install_signal_handlers() {
    unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = handle_shutdown_signal as *const () as usize;
        libc::sigemptyset(&mut sa.sa_mask);
        sa.sa_flags = libc::SA_RESTART;
        libc::sigaction(libc::SIGINT, &sa, std::ptr::null_mut());
        libc::sigaction(libc::SIGTERM, &sa, std::ptr::null_mut());
    }
}

#[cfg(target_os = "linux")]
struct GrayscaleRestoreGuard;

#[cfg(target_os = "linux")]
impl Drop for GrayscaleRestoreGuard {
    fn drop(&mut self) {
        grayscale::restore_system();
        rust_lib_chronos_app::dnd::restore_on_shutdown();
    }
}

#[cfg(target_os = "linux")]
fn parse_arg(args: &[String], flag: &str) -> Option<String> {
    args.windows(2)
        .find(|w| w[0] == flag)
        .map(|w| w[1].clone())
}

#[cfg(target_os = "linux")]
fn default_db_path() -> String {
    if let Ok(p) = std::env::var("CHRONOS_DB_PATH") {
        if !p.trim().is_empty() {
            return p;
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    let docs_db = PathBuf::from(&home).join("Documents/chronos.db");
    docs_db.to_string_lossy().into_owned()
}

/// `chronos_proxy --toggle-pill`: asks the running daemon to show/hide the desktop pill
/// (bound to Alt+Shift+C in Hyprland).
#[cfg(target_os = "linux")]
fn toggle_pill_via_daemon() -> i32 {
    use std::io::{Read, Write};
    let addr = format!("127.0.0.1:{}", rust_lib_chronos_app::profile::api_port());
    let Ok(mut s) = std::net::TcpStream::connect_timeout(&addr.parse().expect("addr"), std::time::Duration::from_secs(2))
    else {
        eprintln!("chronos: daemon not running on {addr}");
        return 1;
    };
    let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(3)));
    let req = format!("GET /api/pill/toggle HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    if s.write_all(req.as_bytes()).is_err() {
        return 1;
    }
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    println!("{}", out.split("\r\n\r\n").nth(1).unwrap_or("").trim());
    0
}

#[cfg(target_os = "linux")]
fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--toggle-pill") {
        std::process::exit(toggle_pill_via_daemon());
    }
    if let Some(ca_dir) = parse_arg(&args, "--ca-dir") {
        std::env::set_var("CHRONOS_CA_DIR", ca_dir);
    }
    let db_path = parse_arg(&args, "--db").unwrap_or_else(default_db_path);
    if let Some(parent) = std::path::Path::new(&db_path).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Err(err) = db::init_db(&db_path) {
        eprintln!("chronos_proxy: SQLite unavailable ({err}); checking vault degraded mode");
        if !rust_lib_chronos_app::rules_snapshot::load_snapshot_from_vault_for_corrupt_db() {
            eprintln!("chronos_proxy: running without DB and without vault snapshot");
        }
    }
    let db_path_for_recovery = db_path.clone();
    rust_lib_chronos_app::sync::service::ensure_sync_running();
    install_signal_handlers();
    let _grayscale_guard = GrayscaleRestoreGuard;

    let api_bind = rust_lib_chronos_app::profile::api_bind_addr();
    let proxy_cfg = proxy::ProxyConfig::from_env();
    let ff_ca_dir = proxy_cfg.ca_dir.clone();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .expect("chronos_proxy: failed building Tokio runtime");

    rt.block_on(async move {
        let api_handle = tokio::spawn(async move {
            rust_lib_chronos_app::api_port_guard::run_api_server_with_retry(
                &api_bind,
                &SHUTDOWN_REQUESTED,
            )
            .await;
        });
        // Firefox extension updates (HTTPS, release profile only: fixed port 4547).
        if !rust_lib_chronos_app::profile::is_dev() {
            tokio::spawn(async move {
                for attempt in 1..=60u32 {
                    match rust_lib_chronos_app::firefox_updates::run_firefox_update_server(ff_ca_dir.clone()).await {
                        Err(e) if e.contains("Address already in use") => {
                            if attempt == 1 || attempt % 10 == 0 {
                                eprintln!("chronos_proxy firefox update server: {e}; retrying ({attempt}/60)");
                            }
                            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                        }
                        Err(e) => {
                            eprintln!("chronos_proxy firefox update server: {e}");
                            break;
                        }
                        Ok(()) => break,
                    }
                }
            });
        }
        let proxy_handle = tokio::spawn(async move {
            // The port may still be held for a moment (previous instance shutting down, or
            // an older app's in-process fallback proxy): keep retrying for ~2 minutes
            // instead of exiting at once, which made systemd give up (start-limit-hit) and
            // left browsers without the update server.
            for attempt in 1..=60u32 {
                match proxy::run_proxy_server(proxy_cfg.clone()).await {
                    Err(e) if e.contains("Address already in use") => {
                        if attempt == 1 || attempt % 10 == 0 {
                            eprintln!("chronos_proxy proxy: {e}; retrying ({attempt}/60)");
                        }
                        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                    }
                    Err(e) => {
                        eprintln!("chronos_proxy proxy error: {e}");
                        std::process::exit(1);
                    }
                    Ok(()) => break,
                }
            }
            eprintln!("chronos_proxy proxy stopped unexpectedly");
            std::process::exit(1);
        });
        let _launcher_sync_handle = tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(900)).await;
            let _ = tokio::task::spawn_blocking(|| {
                let _ = launchers::sync_launcher_proxy_if_configured();
            })
            .await;
        });
        let launcher_watchdog_handle = tokio::spawn(async move {
            let notify = local_api::subscribe_watchdog_notify();
            let mut last_rev = db::get_state_revision();
            let mut last_periodic = std::time::Instant::now();
            let mut last_proxy_sync = std::time::Instant::now();
            let mut last_lutris_hide_sync: Option<std::time::Instant> = None;
            let mut last_grayscale_sync: Option<std::time::Instant> = None;
            let mut last_grayscale_focus_sync: Option<std::time::Instant> = None;
            // Whole-screen +18 detector (idle unless enabled in the adult filter).
            rust_lib_chronos_app::screen_guard::spawn();
            // Time-left pill outside the browser (Wayland layer-shell overlay).
            rust_lib_chronos_app::desktop_pill::spawn();
            let mut last_app_check = std::time::Instant::now();
            loop {
                if SHUTDOWN_REQUESTED.load(Ordering::SeqCst) {
                    let _ = tokio::task::spawn_blocking(|| {
                        grayscale::restore_system();
                        rust_lib_chronos_app::dnd::restore_on_shutdown();
                    })
                    .await;
                    std::process::exit(0);
                }
                let notified = tokio::time::timeout(
                    std::time::Duration::from_millis(250),
                    notify.notified(),
                )
                .await
                .is_ok();
                if SHUTDOWN_REQUESTED.load(Ordering::SeqCst) {
                    let _ = tokio::task::spawn_blocking(|| {
                        grayscale::restore_system();
                        rust_lib_chronos_app::dnd::restore_on_shutdown();
                    })
                    .await;
                    std::process::exit(0);
                }
                let (rev_changed, next_rev, fast_gs_needed) = tokio::task::spawn_blocking(move || {
                    let current_rev = db::get_state_revision();
                    let changed = current_rev != last_rev;
                    if changed {
                        local_api::notify_state_changed();
                    }
                    let fast_gs = grayscale::needs_fast_grayscale_tick();
                    (changed, current_rev, fast_gs)
                })
                .await
                .unwrap_or((false, last_rev, false));
                if rev_changed {
                    last_rev = next_rev;
                    rust_lib_chronos_app::sync::service::notify_local_change();
                }
                if notified {
                    rust_lib_chronos_app::sync::service::notify_local_change();
                }
                let force = notified || rev_changed;
                let periodic_grayscale_sync = last_grayscale_sync
                    .map_or(true, |t| t.elapsed() >= std::time::Duration::from_secs(60));
                let fast_grayscale_focus = !force
                    && !periodic_grayscale_sync
                    && last_grayscale_focus_sync
                        .map_or(true, |t| t.elapsed() >= std::time::Duration::from_millis(750))
                    && fast_gs_needed;
                if force || periodic_grayscale_sync || fast_grayscale_focus {
                    if force || periodic_grayscale_sync {
                        last_grayscale_sync = Some(std::time::Instant::now());
                    }
                    last_grayscale_focus_sync = Some(std::time::Instant::now());
                    let reapply_active = force || periodic_grayscale_sync;
                    let _ = tokio::task::spawn_blocking(move || {
                        grayscale::apply_current_with_origin("tick", force, reapply_active);
                    })
                    .await;
                }
                if force || last_periodic.elapsed() >= std::time::Duration::from_secs(2) {
                    last_periodic = std::time::Instant::now();
                    let db_path_rec = db_path_for_recovery.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        if db::try_get_conn().is_none()
                            && matches!(
                                db::diagnose_db_file(std::path::Path::new(&db_path_rec)),
                                db::DbHealth::Ok
                            )
                            && db::init_db(&db_path_rec).is_ok()
                        {
                            eprintln!("chronos_proxy: SQLite database recovered; exiting degraded mode");
                            local_api::notify_state_changed();
                        }
                        let _ = launchers::detect_and_enforce_launcher_filters_with_options(force);
                        let now = rust_lib_chronos_app::trusted_time::now_secs();
                        let _ = rust_lib_chronos_app::reminders::evaluate_active_rules_at(now);
                        rust_lib_chronos_app::dnd::sync_focus_dnd(
                            rust_lib_chronos_app::pomodoro::is_focus_active(now),
                        );
                    })
                    .await;
                }
                if rev_changed
                    || last_lutris_hide_sync
                        .map_or(true, |t| t.elapsed() >= std::time::Duration::from_secs(30))
                {
                    last_lutris_hide_sync = Some(std::time::Instant::now());
                    let _ = tokio::task::spawn_blocking(|| {
                        let _ = launchers::sync_lutris_hidden_games();
                    })
                    .await;
                }
                if last_app_check.elapsed() >= std::time::Duration::from_secs(5) {
                    last_app_check = std::time::Instant::now();
                    let _ = tokio::task::spawn_blocking(|| {
                        rust_lib_chronos_app::app_watchdog::ensure_app_running();
                        rust_lib_chronos_app::engine::enforce_rejected_quarantine();
                    })
                    .await;
                }
                if last_proxy_sync.elapsed() >= std::time::Duration::from_secs(10) {
                    last_proxy_sync = std::time::Instant::now();
                    let _ = tokio::task::spawn_blocking(|| {
                        let _ = launchers::sync_launcher_proxy_if_needed();
                    })
                    .await;
                }
            }
        });

        let _ = api_handle.await;
        let _ = proxy_handle.await;
        let _ = launcher_watchdog_handle.await;
    });
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("unsupported platform");
    std::process::exit(1);
}
