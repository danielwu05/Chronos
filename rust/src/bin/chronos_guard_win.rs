//! Windows `chronos-guard` LocalSystem service binary (`rust/src/bin/chronos_guard_win.rs`).
//!
//! Runs as a Windows Service (`chronos-guard`, `LocalSystem`) exposing the ACL-protected
//! named pipe `\\.\pipe\chronos-guard` (accessible only to `SYSTEM` and the owner user SID).
//! Handles IPC commands:
//! - `apply_hosts`: updates `%SystemRoot%\System32\drivers\etc\hosts` (BEGIN/END markers) + `ipconfig /flushdns`
//! - `kill_process`: terminates elevated processes via `TerminateProcess`
//! - `status`: returns service status, active hosts count, and Firefox policy paths
//! - `apply_firefox_policy`: stages signed XPI and writes `<Firefox Install Dir>\distribution\policies.json`

#[cfg(target_os = "windows")]
mod win_service {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use std::sync::{Arc, OnceLock};

    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{GetLastError, ERROR_FAILED_SERVICE_CONTROLLER_CONNECT, NO_ERROR};
    use windows::Win32::System::Services::{
        RegisterServiceCtrlHandlerExW, SetServiceStatus, StartServiceCtrlDispatcherW,
        SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP, SERVICE_CONTROL_INTERROGATE,
        SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP, SERVICE_RUNNING, SERVICE_START_PENDING,
        SERVICE_STATUS, SERVICE_STATUS_CURRENT_STATE, SERVICE_STATUS_HANDLE, SERVICE_STOPPED,
        SERVICE_STOP_PENDING, SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS,
    };

    use std::path::PathBuf;

    use rust_lib_chronos_app::platform::windows::admin_contract::{
        execute_contract_tick, process_pending_logoffs, RealWinAdminSystem,
    };
    use rust_lib_chronos_app::platform::windows::guard::{
        check_uninstall_anti_cheat_from_store_dir, current_interactive_user_sid_and_session,
        decide_uninstall_allowed, encode_guard_response_line, ensure_windows_app_running,
        guard_ab_released, guard_apply_firefox_policy, guard_apply_hosts, guard_apply_safeboot,
        guard_apply_store_extensions, guard_contract_apply, guard_contract_release,
        guard_contract_status, guard_kill_process, guard_run_update, guard_set_guest,
        guard_set_incognito, guard_status, handle_guard_request_with,
        read_private_block_conf, register_guard_service_with, resolve_write_conf_owner,
        sync_windows_clock, sync_windows_db_guard, uninstall_guard_service_with,
        win_pipe_server::{run_pipe_server_loop, unblock_pipe_server},
        windows_program_data_dir, write_guard_conf_for_setup, AntiCheatUninstallState, GuardRequest,
        GuardResponse, RealGuardEnv, GUARD_SERVICE_NAME,
    };

    static STOP_FLAG: OnceLock<Arc<AtomicBool>> = OnceLock::new();
    static STATUS_HANDLE_RAW: AtomicIsize = AtomicIsize::new(0);
    static SERVICE_FAILED: AtomicBool = AtomicBool::new(false);

    fn stop_flag() -> &'static Arc<AtomicBool> {
        STOP_FLAG.get_or_init(|| Arc::new(AtomicBool::new(false)))
    }

    fn to_wide_nul(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn report_service_status(
        state: SERVICE_STATUS_CURRENT_STATE,
        win32_exit_code: u32,
        wait_hint_ms: u32,
    ) {
        let raw = STATUS_HANDLE_RAW.load(Ordering::SeqCst);
        if raw == 0 {
            return;
        }
        let controls_accepted = if state == SERVICE_RUNNING {
            SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
        } else {
            0
        };
        let status = SERVICE_STATUS {
            dwServiceType: SERVICE_WIN32_OWN_PROCESS,
            dwCurrentState: state,
            dwControlsAccepted: controls_accepted,
            dwWin32ExitCode: win32_exit_code,
            dwServiceSpecificExitCode: 0,
            dwCheckPoint: 0,
            dwWaitHint: wait_hint_ms,
        };
        unsafe {
            let _ = SetServiceStatus(SERVICE_STATUS_HANDLE(raw), &status);
        }
    }

    unsafe extern "system" fn service_ctrl_handler(
        control: u32,
        _event_type: u32,
        _event_data: *mut c_void,
        _context: *mut c_void,
    ) -> u32 {
        match control {
            SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
                report_service_status(SERVICE_STOP_PENDING, NO_ERROR.0, 3000);
                stop_flag().store(true, Ordering::SeqCst);
                unblock_pipe_server();
                NO_ERROR.0
            }
            SERVICE_CONTROL_INTERROGATE => NO_ERROR.0,
            _ => NO_ERROR.0,
        }
    }

    fn run_service_with_ticker(stop: Arc<AtomicBool>) -> Result<(), String> {
        let _ = execute_contract_tick(&RealWinAdminSystem);
        let _ = process_pending_logoffs(&RealWinAdminSystem);
        // W-STORE-FORCELIST: limpa a política de loja que versões antigas gravaram.
        let _ = rust_lib_chronos_app::platform::windows::admin_contract::cleanup_store_forcelist(&RealWinAdminSystem);
        let _ = ensure_windows_app_running();
        let ticker_stop = Arc::clone(&stop);
        let ticker = std::thread::spawn(move || {
            let mut ticks = 0u64;
            while !ticker_stop.load(Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_secs(1));
                if ticker_stop.load(Ordering::SeqCst) {
                    break;
                }
                let _ = process_pending_logoffs(&RealWinAdminSystem);
                ticks = ticks.wrapping_add(1);
                if ticks % 2 == 0 {
                    let _ = ensure_windows_app_running();
                }
                if ticks % 5 == 0 {
                    let _ = execute_contract_tick(&RealWinAdminSystem);
                    let _ = sync_windows_clock();
                    let _ = sync_windows_db_guard();
                }
            }
        });
        let res = run_pipe_server_loop(Arc::clone(&stop));
        stop.store(true, Ordering::SeqCst);
        let _ = ticker.join();
        res
    }

    unsafe extern "system" fn service_main(_argc: u32, _argv: *mut PWSTR) {
        let svc_name = to_wide_nul(GUARD_SERVICE_NAME);
        let Ok(handle) = RegisterServiceCtrlHandlerExW(
            PCWSTR(svc_name.as_ptr()),
            Some(service_ctrl_handler),
            None,
        ) else {
            return;
        };
        STATUS_HANDLE_RAW.store(handle.0, Ordering::SeqCst);
        stop_flag().store(false, Ordering::SeqCst);
        SERVICE_FAILED.store(false, Ordering::SeqCst);
        report_service_status(SERVICE_START_PENDING, NO_ERROR.0, 3000);
        report_service_status(SERVICE_RUNNING, NO_ERROR.0, 0);

        let exit_code = match run_service_with_ticker(Arc::clone(stop_flag())) {
            Ok(()) => NO_ERROR.0,
            Err(e) => {
                eprintln!("chronos-guard pipe server error: {e}");
                SERVICE_FAILED.store(true, Ordering::SeqCst);
                1
            }
        };
        report_service_status(SERVICE_STOPPED, exit_code, 0);
    }

    fn run_scm_or_console() -> Result<(), String> {
        let mut svc_name = to_wide_nul(GUARD_SERVICE_NAME);
        let table = [
            SERVICE_TABLE_ENTRYW {
                lpServiceName: PWSTR(svc_name.as_mut_ptr()),
                lpServiceProc: Some(service_main),
            },
            SERVICE_TABLE_ENTRYW {
                lpServiceName: PWSTR(core::ptr::null_mut()),
                lpServiceProc: None,
            },
        ];
        if unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) }.is_err() {
            let err = unsafe { GetLastError() };
            if err == ERROR_FAILED_SERVICE_CONTROLLER_CONNECT {
                // Launched interactively rather than from the SCM: run pipe loop in foreground.
                return run_service_with_ticker(Arc::clone(stop_flag()));
            }
            return Err(format!("StartServiceCtrlDispatcherW failed: {err:?}"));
        }
        Ok(())
    }

    pub fn entry() -> i32 {
        rust_lib_chronos_app::platform::windows::guard::mark_in_guard_process();
        let args: Vec<String> = std::env::args().collect();
        let cmd = args.get(1).map(String::as_str).unwrap_or("");
        match cmd {
            "" | "--service" => match run_scm_or_console() {
                Ok(()) if !SERVICE_FAILED.load(Ordering::SeqCst) => 0,
                Ok(()) => 1,
                Err(e) => {
                    eprintln!("chronos-guard: {e}");
                    1
                }
            },
            "--console" => match run_service_with_ticker(Arc::clone(stop_flag())) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("chronos-guard: {e}");
                    1
                }
            },
            "status" => {
                let check_uninstall = args
                    .iter()
                    .skip(2)
                    .any(|a| a == "--check-uninstall" || a == "--assert-inactive");
                if check_uninstall {
                    let store_dir = windows_program_data_dir();
                    let state = check_uninstall_anti_cheat_from_store_dir(&store_dir);
                    match decide_uninstall_allowed(&state) {
                        Ok(()) => {
                            let payload = serde_json::json!({
                                "running": false,
                                "anti_cheat_active": false,
                                "anti_cheat_status": "inactive",
                                "uninstall_allowed": true
                            });
                            println!(
                                "{}",
                                serde_json::to_string_pretty(&payload).unwrap_or_default()
                            );
                            0
                        }
                        Err(msg) => {
                            let (code, status_str, active) = match &state {
                                AntiCheatUninstallState::Active { .. } => (10, "active", true),
                                AntiCheatUninstallState::Unreadable { .. } => {
                                    (11, "unreadable", false)
                                }
                                AntiCheatUninstallState::Inactive => (1, "error", false),
                            };
                            let payload = serde_json::json!({
                                "running": false,
                                "anti_cheat_active": active,
                                "anti_cheat_status": status_str,
                                "uninstall_allowed": false,
                                "error": msg
                            });
                            eprintln!("chronos-guard: {msg}");
                            println!(
                                "{}",
                                serde_json::to_string_pretty(&payload).unwrap_or_default()
                            );
                            code
                        }
                    }
                } else {
                    let resolved_status = match guard_status() {
                        Ok(st) => {
                            println!(
                                "{}",
                                serde_json::to_string_pretty(&st).unwrap_or_default()
                            );
                            Some(st)
                        }
                        Err(_) => {
                            let resp = handle_guard_request_with(GuardRequest::Status, &RealGuardEnv);
                            if let Some(st) = resp.status.clone() {
                                println!(
                                    "{}",
                                    serde_json::to_string_pretty(&st).unwrap_or_default()
                                );
                                Some(st)
                            } else {
                                print!(
                                    "{}",
                                    encode_guard_response_line(&resp).unwrap_or_default()
                                );
                                None
                            }
                        }
                    };
                    let Some(_) = resolved_status else {
                        return 1;
                    };
                    0
                }
            }
            "write_conf" | "write-conf" => {
                let cli_sid = args
                    .iter()
                    .position(|a| a == "--owner-sid")
                    .and_then(|i| args.get(i + 1).map(String::as_str));
                let fallback_sid = args
                    .iter()
                    .position(|a| a == "--fallback-sid")
                    .and_then(|i| args.get(i + 1).map(String::as_str));
                let cli_session = args
                    .iter()
                    .position(|a| a == "--session-id")
                    .and_then(|i| args.get(i + 1))
                    .and_then(|s| s.parse::<u32>().ok());
                let db_path = args
                    .iter()
                    .position(|a| a == "--db-path")
                    .and_then(|i| args.get(i + 1).cloned());
                let store_dir = args
                    .iter()
                    .position(|a| a == "--store-dir")
                    .and_then(|i| args.get(i + 1).map(PathBuf::from))
                    .unwrap_or_else(windows_program_data_dir);

                let detected = current_interactive_user_sid_and_session();
                let (owner_sid, session_id) = match resolve_write_conf_owner(
                    cli_sid,
                    fallback_sid,
                    detected,
                    cli_session,
                ) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("chronos-guard: {e}");
                        return 1;
                    }
                };
                match write_guard_conf_for_setup(&store_dir, &owner_sid, db_path.as_deref(), session_id) {
                    Ok(path) => {
                        println!("{}", path.display());
                        0
                    }
                    Err(e) => {
                        eprintln!("chronos-guard: {e}");
                        1
                    }
                }
            }
            "apply_hosts" | "apply-hosts" => {
                let domains: Vec<String> = args.iter().skip(2).cloned().collect();
                match guard_apply_hosts(domains.clone()) {
                    Ok(resp) => {
                        println!("{}", resp.message.unwrap_or_else(|| "ok".to_string()));
                        0
                    }
                    Err(_) => {
                        let resp = handle_guard_request_with(
                            GuardRequest::ApplyHosts { domains },
                            &RealGuardEnv,
                        );
                        if resp.ok {
                            println!("{}", resp.message.unwrap_or_else(|| "ok".to_string()));
                            0
                        } else {
                            eprintln!(
                                "chronos-guard: {}",
                                resp.message.unwrap_or_else(|| "failed".to_string())
                            );
                            1
                        }
                    }
                }
            }
            "kill_process" | "kill-process" => {
                let Some(pid) = args.get(2).and_then(|s| s.parse::<u32>().ok()) else {
                    eprintln!("usage: chronos_guard_win kill_process <pid>");
                    return 2;
                };
                match guard_kill_process(pid) {
                    Ok(()) => 0,
                    Err(e) => {
                        eprintln!("chronos-guard: {e}");
                        1
                    }
                }
            }
            "apply_firefox_policy" | "apply-firefox-policy" => {
                let remove = args.iter().any(|a| a == "--remove");
                let xpi_path = args
                    .iter()
                    .position(|a| a == "--xpi")
                    .and_then(|i| args.get(i + 1).cloned());
                let install_dirs: Vec<String> = args
                    .iter()
                    .enumerate()
                    .filter_map(|(i, a)| (a == "--dir").then(|| args.get(i + 1).cloned()).flatten())
                    .collect();
                let block_private_browsing = read_private_block_conf(&windows_program_data_dir());
                match guard_apply_firefox_policy(
                    install_dirs.clone(),
                    xpi_path.clone(),
                    block_private_browsing,
                    None,
                    remove,
                ) {
                    Ok(resp) => {
                        println!("{}", resp.message.unwrap_or_else(|| "ok".to_string()));
                        0
                    }
                    Err(_) => {
                        let resp = handle_guard_request_with(
                            GuardRequest::ApplyFirefoxPolicy {
                                install_dirs,
                                xpi_path,
                                block_private_browsing,
                                doh_provider_url: None,
                                ca_cert_path: None,
                                pac_file_url: None,
                                remove,
                            },
                            &RealGuardEnv,
                        );
                        if resp.ok {
                            println!("{}", resp.message.unwrap_or_else(|| "ok".to_string()));
                            0
                        } else {
                            eprintln!(
                                "chronos-guard: {}",
                                resp.message.unwrap_or_else(|| "failed".to_string())
                            );
                            1
                        }
                    }
                }
            }
            "apply_store_extensions" | "apply-store-extensions" => {
                let remove = args.iter().any(|a| a == "--remove");
                let chrome_only = args.iter().any(|a| a == "--chrome-only");
                let edge_only = args.iter().any(|a| a == "--edge-only");
                let chrome = !edge_only;
                let edge = !chrome_only;
                match guard_apply_store_extensions(chrome, edge, remove) {
                    Ok(resp) => {
                        println!("{}", resp.message.unwrap_or_else(|| "ok".to_string()));
                        0
                    }
                    Err(_) => {
                        let resp = handle_guard_request_with(
                            GuardRequest::ApplyStoreExtensions {
                                chrome,
                                edge,
                                remove,
                            },
                            &RealGuardEnv,
                        );
                        if resp.ok {
                            println!("{}", resp.message.unwrap_or_else(|| "ok".to_string()));
                            0
                        } else {
                            eprintln!(
                                "chronos-guard: {}",
                                resp.message.unwrap_or_else(|| "failed".to_string())
                            );
                            1
                        }
                    }
                }
            }
            "contract_apply" | "contract-apply" => {
                let Some(user) = args.get(2).cloned() else {
                    eprintln!("usage: chronos_guard_win contract_apply <user> <SELF_CONTROL|PARENTAL> [until_utc] [--guardian-token TOKEN]");
                    return 2;
                };
                let Some(mode) = args.get(3).cloned() else {
                    eprintln!("usage: chronos_guard_win contract_apply <user> <SELF_CONTROL|PARENTAL> [until_utc] [--guardian-token TOKEN]");
                    return 2;
                };
                let guardian_token = args
                    .iter()
                    .position(|a| a == "--guardian-token")
                    .and_then(|i| args.get(i + 1).cloned())
                    .or_else(|| {
                        args.iter()
                            .find_map(|a| a.strip_prefix("--guardian-token=").map(str::to_string))
                    });
                let until_utc = args
                    .get(4)
                    .filter(|a| !a.starts_with("--"))
                    .and_then(|s| s.parse::<i64>().ok())
                    .filter(|&v| v > 0);
                match guard_contract_apply(
                    Some(user.clone()),
                    mode.clone(),
                    until_utc,
                    guardian_token.clone(),
                ) {
                    Ok(resp) => {
                        println!("{}", resp.message.unwrap_or_else(|| "ok".to_string()));
                        0
                    }
                    Err(_) => {
                        let resp = handle_guard_request_with(
                            GuardRequest::ContractApply {
                                user: Some(user),
                                mode,
                                until_utc,
                                guardian_token,
                            },
                            &RealGuardEnv,
                        );
                        if resp.ok {
                            println!("{}", resp.message.unwrap_or_else(|| "ok".to_string()));
                            0
                        } else {
                            eprintln!(
                                "chronos-guard: {}",
                                resp.message.unwrap_or_else(|| "failed".to_string())
                            );
                            1
                        }
                    }
                }
            }
            "contract_release" | "contract-release" => {
                let Some(user) = args.get(2).cloned() else {
                    eprintln!("usage: chronos_guard_win contract_release <user> <authorization>");
                    return 2;
                };
                let Some(authorization) = args.get(3).cloned() else {
                    eprintln!("usage: chronos_guard_win contract_release <user> <authorization>");
                    return 2;
                };
                match guard_contract_release(Some(user.clone()), authorization.clone()) {
                    Ok(resp) => {
                        println!("{}", resp.message.unwrap_or_else(|| "ok".to_string()));
                        0
                    }
                    Err(_) => {
                        let resp = handle_guard_request_with(
                            GuardRequest::ContractRelease {
                                user: Some(user),
                                authorization,
                            },
                            &RealGuardEnv,
                        );
                        if resp.ok {
                            println!("{}", resp.message.unwrap_or_else(|| "ok".to_string()));
                            0
                        } else {
                            eprintln!(
                                "chronos-guard: {}",
                                resp.message.unwrap_or_else(|| "failed".to_string())
                            );
                            1
                        }
                    }
                }
            }
            "contract_status" | "contract-status" => {
                let user = args.get(2).cloned();
                match guard_contract_status(user.clone()) {
                    Ok(st) => {
                        println!("{}", serde_json::to_string_pretty(&st).unwrap_or_default());
                        0
                    }
                    Err(_) => {
                        let resp = handle_guard_request_with(
                            GuardRequest::ContractStatus { user },
                            &RealGuardEnv,
                        );
                        if let Some(st) = resp.status {
                            println!("{}", serde_json::to_string_pretty(&st).unwrap_or_default());
                            0
                        } else {
                            eprintln!(
                                "chronos-guard: {}",
                                resp.message.unwrap_or_else(|| "failed".to_string())
                            );
                            1
                        }
                    }
                }
            }
            "contract_tick" | "contract-tick" => {
                let _ = process_pending_logoffs(&RealWinAdminSystem);
                match execute_contract_tick(&RealWinAdminSystem) {
                    Ok(()) => 0,
                    Err(e) => {
                        eprintln!("chronos-guard: {e}");
                        1
                    }
                }
            }
            "run_update" | "run-update" => {
                let installer_path = args
                    .iter()
                    .position(|a| a == "--installer")
                    .and_then(|i| args.get(i + 1).cloned())
                    .unwrap_or_default();
                let manifest_path = args
                    .iter()
                    .position(|a| a == "--manifest")
                    .and_then(|i| args.get(i + 1).cloned())
                    .unwrap_or_default();
                let sig_path = args
                    .iter()
                    .position(|a| a == "--sig")
                    .and_then(|i| args.get(i + 1).cloned())
                    .unwrap_or_default();
                if installer_path.is_empty() || manifest_path.is_empty() || sig_path.is_empty() {
                    eprintln!("usage: chronos_guard_win run_update --installer PATH --manifest JSON_PATH --sig SIG_PATH");
                    return 2;
                }
                let manifest_json = match std::fs::read_to_string(&manifest_path) {
                    Ok(s) => s,
                    Err(e) => {
                        eprintln!("chronos-guard: failed reading manifest {manifest_path}: {e}");
                        return 1;
                    }
                };
                let signature_b64 = match std::fs::read_to_string(&sig_path) {
                    Ok(s) => s,
                    Err(e) => {
                        eprintln!("chronos-guard: failed reading signature {sig_path}: {e}");
                        return 1;
                    }
                };
                match guard_run_update(installer_path.clone(), manifest_json.clone(), signature_b64.clone()) {
                    Ok(resp) => {
                        println!("{}", resp.message.unwrap_or_else(|| "ok".to_string()));
                        0
                    }
                    Err(_) => {
                        let resp = handle_guard_request_with(
                            GuardRequest::RunUpdate {
                                installer_path,
                                manifest_json,
                                signature_b64,
                            },
                            &RealGuardEnv,
                        );
                        if resp.ok {
                            println!("{}", resp.message.unwrap_or_else(|| "ok".to_string()));
                            0
                        } else {
                            eprintln!(
                                "chronos-guard: {}",
                                resp.message.unwrap_or_else(|| "failed".to_string())
                            );
                            1
                        }
                    }
                }
            }
            "ab_released" | "ab-released" => {
                let typed = (args.len() > 2).then(|| args[2..].join(" "));
                finish_cli_privacy_cmd(
                    guard_ab_released(typed.as_deref()),
                    GuardRequest::AbReleased { typed, guardian_password: None },
                )
            }
            "apply_safeboot" | "apply-safeboot" => {
                let remove = args.iter().any(|a| a == "--remove");
                match guard_apply_safeboot(remove) {
                    Ok(resp) => {
                        println!("{}", resp.message.unwrap_or_else(|| "ok".to_string()));
                        0
                    }
                    Err(_) => {
                        let resp = handle_guard_request_with(
                            GuardRequest::ApplySafeBoot { remove },
                            &RealGuardEnv,
                        );
                        if resp.ok {
                            println!("{}", resp.message.unwrap_or_else(|| "ok".to_string()));
                            0
                        } else {
                            eprintln!(
                                "chronos-guard: {}",
                                resp.message.unwrap_or_else(|| "failed".to_string())
                            );
                            1
                        }
                    }
                }
            }
            "set_incognito" | "set-incognito" => {
                let Some(blocked) = args.get(2).and_then(|s| match s.trim() {
                    "0" => Some(false),
                    "1" => Some(true),
                    _ => None,
                }) else {
                    eprintln!("usage: chronos_guard_win set-incognito <0|1>");
                    return 2;
                };
                finish_cli_privacy_cmd(
                    guard_set_incognito(blocked),
                    GuardRequest::SetIncognito { blocked },
                )
            }
            "set_guest" | "set-guest" => {
                let Some(blocked) = args.get(2).and_then(|s| match s.trim() {
                    "0" => Some(false),
                    "1" => Some(true),
                    _ => None,
                }) else {
                    eprintln!("usage: chronos_guard_win set-guest <0|1>");
                    return 2;
                };
                finish_cli_privacy_cmd(
                    guard_set_guest(blocked),
                    GuardRequest::SetGuest { blocked },
                )
            }
            "register_service" | "register-service" => {
                let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("chronos_guard_win.exe"));
                match register_guard_service_with(&exe, &RealGuardEnv) {
                    Ok(()) => {
                        println!("chronos-guard registered with SafeBoot");
                        0
                    }
                    Err(e) => {
                        eprintln!("chronos-guard: {e}");
                        1
                    }
                }
            }
            "uninstall_service" | "uninstall-service" => {
                match uninstall_guard_service_with(&RealGuardEnv) {
                    Ok(()) => {
                        println!("chronos-guard uninstalled and SafeBoot removed");
                        0
                    }
                    Err(e) => {
                        eprintln!("chronos-guard: {e}");
                        1
                    }
                }
            }
            _ => {
                eprintln!(
                    "usage: chronos_guard_win [--service|--console|status [--check-uninstall]|write_conf [--owner-sid SID] [--fallback-sid SID] [--db-path PATH] [--store-dir DIR]|apply_hosts [domain...]|kill_process <pid>|apply_firefox_policy [--xpi PATH] [--dir DIR] [--remove]|apply_store_extensions [--remove] [--chrome-only|--edge-only]|apply_safeboot [--remove]|set-incognito <0|1>|set-guest <0|1>|register_service|uninstall_service|contract_apply <user> <mode> [until]|contract_release <user> <auth>|contract_status [user]|contract_tick|ab_released [texto]|run_update --installer PATH --manifest JSON --sig SIG]"
                );
                2
            }
        }
    }

    fn finish_cli_privacy_cmd(
        pipe_res: Result<GuardResponse, String>,
        fallback_req: GuardRequest,
    ) -> i32 {
        match pipe_res {
            Ok(resp) => {
                println!("{}", resp.message.unwrap_or_else(|| "ok".to_string()));
                0
            }
            Err(pipe_err) => {
                if !pipe_err.contains("failed connecting to guard pipe") {
                    eprintln!("chronos-guard: {pipe_err}");
                    return 1;
                }
                let resp = handle_guard_request_with(fallback_req, &RealGuardEnv);
                if resp.ok {
                    println!("{}", resp.message.unwrap_or_else(|| "ok".to_string()));
                    0
                } else {
                    eprintln!(
                        "chronos-guard: {}",
                        resp.message.unwrap_or_else(|| "failed".to_string())
                    );
                    1
                }
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn main() {
    std::process::exit(win_service::entry());
}

#[cfg(not(target_os = "windows"))]
fn main() {
    eprintln!("unsupported platform");
    std::process::exit(1);
}
