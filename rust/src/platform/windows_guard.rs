//! Windows `chronos-guard` service protocol, ACL named-pipe IPC, `%SystemRoot%\...\hosts`
//! blocker, elevated process termination helper, and Firefox Enterprise `policies.json`
//! installer (W2).
//!
//! Pure functions (hosts block assembly/removal, named-pipe SDDL ACL generation, JSON IPC
//! protocol parsing/dispatch, Firefox `policies.json` generation, and XPI signature/hash
//! checks) are compiled and unit-tested on Linux as well as Windows.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const GUARD_SERVICE_NAME: &str = "chronos-guard";
pub const GUARD_SERVICE_DISPLAY_NAME: &str = "Chronos Guard";
pub const GUARD_BINARY_FILENAME: &str = "chronos_guard_win.exe";
pub const GUARD_PIPE_NAME: &str = r"\\.\pipe\chronos-guard";
pub const HOSTS_BEGIN_MARKER: &str = "# >>> CHRONOS GUARD HOSTS BEGIN >>>";
pub const HOSTS_END_MARKER: &str = "# <<< CHRONOS GUARD HOSTS END <<<";
pub const FIREFOX_ADDON_ID: &str = "chronos-focus@chronos.local";
pub const GUARD_VERSION: &str = env!("CARGO_PKG_VERSION");

fn default_true() -> bool {
    true
}

// ---------------------------------------------------------------------------
// Named pipe IPC protocol

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum GuardRequest {
    /// Applies (or removes, when `domains` is empty) the Chronos block in
    /// `%SystemRoot%\System32\drivers\etc\hosts` and runs `ipconfig /flushdns`.
    ApplyHosts {
        #[serde(default)]
        domains: Vec<String>,
    },
    /// Terminates a target process by PID (used when the target is elevated and the
    /// user-session process gets `ERROR_ACCESS_DENIED`).
    KillProcess {
        pid: u32,
    },
    /// Queries service health, active hosts block count, and installed Firefox policies.
    Status,
    /// Stages the Mozilla-signed XPI into `%ProgramData%\Chronos\chronos-<hash>.xpi`
    /// and writes `<Firefox Install Dir>\distribution\policies.json` (or removes it when
    /// `remove` is true).
    ApplyFirefoxPolicy {
        #[serde(default)]
        install_dirs: Vec<String>,
        #[serde(default)]
        xpi_path: Option<String>,
        #[serde(default = "default_true")]
        block_private_browsing: bool,
        #[serde(default)]
        doh_provider_url: Option<String>,
        #[serde(default)]
        ca_cert_path: Option<String>,
        #[serde(default)]
        pac_file_url: Option<String>,
        #[serde(default)]
        remove: bool,
    },
    /// Applies the Windows Admin Contract (SELF_CONTROL or PARENTAL) and schedules
    /// the 60-second forced logoff of affected active user sessions.
    ContractApply {
        #[serde(default)]
        user: Option<String>,
        mode: String,
        #[serde(default)]
        until_utc: Option<i64>,
        #[serde(default)]
        guardian_token: Option<String>,
    },
    /// Queries Windows Admin Contract status and pending logoff countdown.
    ContractStatus {
        #[serde(default)]
        user: Option<String>,
    },
    /// Releases the Windows Admin Contract when authorized and restores exact original state.
    ContractRelease {
        #[serde(default)]
        user: Option<String>,
        authorization: String,
    },
    /// Applies or removes Chrome/Edge store `ExtensionInstallForcelist` registry policies.
    ApplyStoreExtensions {
        #[serde(default = "default_true")]
        chrome: bool,
        #[serde(default = "default_true")]
        edge: bool,
        #[serde(default)]
        remove: bool,
    },
    /// Verifies a signed release manifest + installer SHA-256 and launches the silent
    /// Inno Setup installer as `LocalSystem` (maintenance while Admin Contract is active).
    RunUpdate {
        installer_path: String,
        manifest_json: String,
        signature_b64: String,
    },
    /// Stores (or updates) the cloud account credentials in `%ProgramData%\Chronos\` with
    /// SYSTEM/Administrators-only ACL.
    CloudSetAccount {
        account: crate::sync::cloud::account::CloudAccount,
    },
    /// Returns non-secret cloud account summary (`connected`, `provider`, `label`).
    CloudStatus,
    /// Removes the cloud account credentials from `%ProgramData%\Chronos\` (authorized only).
    CloudDisconnect {
        #[serde(default)]
        guardian_password: Option<String>,
        #[serde(default)]
        from_guardian_journal: bool,
    },
    /// Probes the cloud credentials stored in the service without returning secrets.
    CloudProbe,
    /// Lists batch/registry filenames in `device_id` folder using the service credentials.
    CloudList {
        device_id: String,
    },
    /// Uploads an encrypted batch/record file (`data_b64`) using the service credentials.
    CloudPut {
        device_id: String,
        name: String,
        data_b64: String,
    },
    /// Downloads an encrypted batch/record file (`data_b64`) using the service credentials.
    CloudGet {
        device_id: String,
        name: String,
    },
    /// M3-4b (D5): ver `guard_ipc::CloudIpcRequest::CloudInviteLink`.
    CloudInviteLink {
        guardian_password: String,
        payload_json: String,
        code: String,
    },
    /// Notifies the guard that Anti-Burla was legitimately released in the app
    /// (challenge completed or Nuke expired) so `%ProgramData%\Chronos\ab_state.json`
    /// may transition from Active to OFF.
    AbReleased {
        #[serde(default)]
        typed: Option<String>,
        /// PGJ-2: filho no controle parental libera com a senha do responsável (conferida pelo guard).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        guardian_password: Option<String>,
    },
    /// Appends a tamper event to the privileged `%ProgramData%\Chronos\tamper.log`.
    LogTamper {
        kind: String,
        detail: String,
    },
    /// Registers or removes the Windows SafeBoot allowlist keys (`Minimal` & `Network`)
    /// for the `chronos-guard` service.
    ApplySafeBoot {
        #[serde(default)]
        remove: bool,
    },
    /// Enables or disables incognito/InPrivate blocking across Edge, Chrome, Brave,
    /// and Firefox (`DisablePrivateBrowsing`). Refuses `blocked=false` when Anti-Burla is active.
    SetIncognito {
        blocked: bool,
    },
    /// Enables or disables guest mode + new profile blocking across Edge, Chrome,
    /// and Brave. Refuses `blocked=false` when Anti-Burla is active.
    SetGuest {
        blocked: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct GuardStatusPayload {
    pub running: bool,
    pub version: String,
    pub hosts_active: bool,
    pub hosts_domains_count: usize,
    pub firefox_policies_applied: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_sid: Option<String>,
    #[serde(default)]
    pub anti_cheat_active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anti_cheat_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anti_cheat_nuke_until_utc: Option<i64>,
    #[serde(default)]
    pub anti_cheat_reapply_required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anti_cheat_unreadable: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anti_cheat_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uninstall_allowed: Option<bool>,
    #[serde(default)]
    pub contract_active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract_user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract_until_utc: Option<i64>,
    #[serde(default)]
    pub contract_remaining_seconds: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_logoff_seconds: Option<i64>,
    #[serde(default)]
    pub chrome_store_policy_applied: bool,
    #[serde(default)]
    pub edge_store_policy_applied: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuardResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<GuardStatusPayload>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_logoff_seconds: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_status: Option<crate::sync::cloud::account::CloudAccountSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_list: Option<crate::sync::cloud::backend::ListOutcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_data_b64: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_error_kind: Option<String>,
}

impl GuardResponse {
    pub fn success(message: impl Into<String>) -> Self {
        Self {
            ok: true,
            message: Some(message.into()),
            status: None,
            pending_logoff_seconds: None,
            cloud_status: None,
            cloud_list: None,
            cloud_data_b64: None,
            cloud_error_kind: None,
        }
    }

    pub fn success_with_logoff(
        message: impl Into<String>,
        pending_logoff_seconds: Option<i64>,
    ) -> Self {
        Self {
            ok: true,
            message: Some(message.into()),
            status: None,
            pending_logoff_seconds,
            cloud_status: None,
            cloud_list: None,
            cloud_data_b64: None,
            cloud_error_kind: None,
        }
    }

    pub fn with_status(status: GuardStatusPayload) -> Self {
        Self {
            ok: true,
            message: None,
            status: Some(status),
            pending_logoff_seconds: None,
            cloud_status: None,
            cloud_list: None,
            cloud_data_b64: None,
            cloud_error_kind: None,
        }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: Some(message.into()),
            status: None,
            pending_logoff_seconds: None,
            cloud_status: None,
            cloud_list: None,
            cloud_data_b64: None,
            cloud_error_kind: None,
        }
    }

    pub fn from_cloud_ipc(r: crate::sync::cloud::guard_ipc::CloudIpcResponse) -> Self {
        Self {
            ok: r.ok,
            message: r.message,
            status: None,
            pending_logoff_seconds: None,
            cloud_status: r.cloud_status,
            cloud_list: r.cloud_list,
            cloud_data_b64: r.cloud_data_b64,
            cloud_error_kind: r.cloud_error_kind,
        }
    }
}

pub fn parse_guard_request_line(line: &str) -> Result<GuardRequest, String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Err("empty guard request".to_string());
    }
    serde_json::from_str::<GuardRequest>(trimmed)
        .map_err(|e| format!("invalid guard request JSON: {e}"))
}

pub fn encode_guard_request_line(req: &GuardRequest) -> Result<String, String> {
    let mut s = serde_json::to_string(req).map_err(|e| e.to_string())?;
    s.push('\n');
    Ok(s)
}

pub fn encode_guard_response_line(resp: &GuardResponse) -> Result<String, String> {
    let mut s = serde_json::to_string(resp).map_err(|e| e.to_string())?;
    s.push('\n');
    Ok(s)
}

// ---------------------------------------------------------------------------
// Named pipe SDDL / ACL (LocalSystem + owner user SID only)

/// Validates a textual Windows SID (`S-1-<authority>-<subauthority>...`) so that
/// untrusted strings can never inject extra ACEs into the SDDL descriptor.
pub fn is_valid_windows_sid(sid: &str) -> bool {
    let s = sid.trim();
    let Some(rest) = s.strip_prefix("S-1-") else {
        return false;
    };
    if rest.is_empty() || s.len() > 184 {
        return false;
    }
    let parts: Vec<&str> = rest.split('-').collect();
    if parts.is_empty() || parts.len() > 16 {
        return false;
    }
    parts
        .iter()
        .all(|p| !p.is_empty() && p.len() <= 20 && p.chars().all(|c| c.is_ascii_digit()))
}

/// Builds a protected DACL SDDL string for `\\.\pipe\chronos-guard`:
/// - Always grants `GA` (Generic All) to `SY` (`LocalSystem`).
/// - Requires a valid `owner_sid` and grants `GRGW` (Generic Read + Generic Write) ONLY to
///   that specific user SID (`D:P(A;;GA;;;SY)(A;;GRGW;;;<SID>)`).
/// - Refuses to build a pipe ACL (`Err`) when `owner_sid` is `None`, empty, or invalid —
///   never falls back to `IU` (Interactive Users) or `BA` (Built-in Admins).
pub fn build_pipe_sddl(owner_sid: Option<&str>) -> Result<String, String> {
    match owner_sid.map(str::trim).filter(|s| !s.is_empty()) {
        Some(sid) => {
            if !is_valid_windows_sid(sid) {
                return Err(format!("invalid Windows SID: {sid}"));
            }
            Ok(format!("D:P(A;;GA;;;SY)(A;;GRGW;;;{sid})"))
        }
        None => Err("refusing to create chronos-guard pipe without a valid owner SID".to_string()),
    }
}

/// Parses a `KEY=VALUE` entry from `guard.conf` content.
pub fn parse_conf_value(conf_text: &str, key: &str) -> Option<String> {
    let prefix = format!("{key}=");
    for raw_line in conf_text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(val) = line.strip_prefix(&prefix) {
            let clean = val.trim().trim_matches('"').trim_matches('\'').trim();
            if !clean.is_empty() {
                return Some(clean.to_string());
            }
        }
    }
    None
}

/// Parses `OWNER_SID=S-1-...` from `guard.conf` content.
pub fn parse_owner_sid_from_conf(conf_text: &str) -> Option<String> {
    parse_conf_value(conf_text, "OWNER_SID").filter(|s| is_valid_windows_sid(s))
}

/// Generates the `%ProgramData%\Chronos\guard.conf` content recording the installing
/// user's SID (`OWNER_SID`), optional `DB_PATH`, and optional `OWNER_SESSION_ID`.
/// Fails if `owner_sid` is not a valid Windows SID (`S-1-...`).
pub fn render_guard_conf(
    owner_sid: &str,
    db_path: Option<&str>,
    owner_session_id: Option<u32>,
) -> Result<String, String> {
    let sid = owner_sid.trim();
    if !is_valid_windows_sid(sid) {
        return Err(format!(
            "refusing to generate guard.conf with invalid Windows SID: {sid}"
        ));
    }
    let mut out = String::from("# Chronos Guard Service Configuration\r\n");
    out.push_str(&format!("OWNER_SID=\"{sid}\"\r\n"));
    if let Some(db) = db_path.map(str::trim).filter(|s| !s.is_empty()) {
        let clean_db = db.replace(['"', '\r', '\n'], "");
        if !clean_db.is_empty() {
            out.push_str(&format!("DB_PATH=\"{clean_db}\"\r\n"));
        }
    }
    if let Some(sess) = owner_session_id {
        out.push_str(&format!("OWNER_SESSION_ID=\"{sess}\"\r\n"));
    }
    Ok(out)
}

/// Writes `guard.conf` inside `store_dir` (`%ProgramData%\Chronos\guard.conf`).
pub fn write_guard_conf_at(
    store_dir: &Path,
    owner_sid: &str,
    db_path: Option<&str>,
    owner_session_id: Option<u32>,
) -> Result<PathBuf, String> {
    let content = render_guard_conf(owner_sid, db_path, owner_session_id)?;
    std::fs::create_dir_all(store_dir)
        .map_err(|e| format!("failed creating {}: {e}", store_dir.display()))?;
    let conf_path = store_dir.join("guard.conf");
    std::fs::write(&conf_path, content.as_bytes())
        .map_err(|e| format!("failed writing {}: {e}", conf_path.display()))?;
    Ok(conf_path)
}

/// Resolves `(owner_sid, owner_session_id)` for `chronos_guard_win write-conf`:
/// 1. Explicit `--owner-sid` override (if valid).
/// 2. Interactive desktop shell `(sid, session_id)` (prefers logged-in user over UAC admin).
/// 3. `--fallback-sid` (e.g. from `whoami.exe` when no desktop shell window exists).
pub fn resolve_write_conf_owner(
    cli_owner_sid: Option<&str>,
    fallback_sid: Option<&str>,
    detected_interactive: Option<(String, u32)>,
    cli_session_id: Option<u32>,
) -> Result<(String, Option<u32>), String> {
    let cli_sid = cli_owner_sid
        .map(str::trim)
        .filter(|s| is_valid_windows_sid(s))
        .map(str::to_string);
    let fb_sid = fallback_sid
        .map(str::trim)
        .filter(|s| is_valid_windows_sid(s))
        .map(str::to_string);
    let (det_sid, det_sess) = match detected_interactive {
        Some((sid, sess)) if is_valid_windows_sid(sid.trim()) => {
            (Some(sid.trim().to_string()), (sess > 0).then_some(sess))
        }
        _ => (None, None),
    };
    let clean_cli_sess = cli_session_id.filter(|&id| id > 0);
    if let Some(sid) = cli_sid {
        return Ok((sid, clean_cli_sess.or(det_sess)));
    }
    if let Some(sid) = det_sid {
        return Ok((sid, clean_cli_sess.or(det_sess)));
    }
    if let Some(sid) = fb_sid {
        return Ok((sid, clean_cli_sess));
    }
    Err("could not resolve a valid installing user SID".to_string())
}

/// Formats the Windows Service binary command line (`binPath`) for `chronos-guard`:
/// `"<exe_path>" --service`
pub fn format_guard_service_command_line(guard_exe_path: &Path) -> String {
    let raw = guard_exe_path.to_string_lossy();
    let trimmed = raw.trim().trim_matches('"');
    format!("\"{trimmed}\" --service")
}

/// Builds `sc.exe create` arguments registering `chronos-guard` as a `LocalSystem`
/// auto-start Win32 service.
pub fn build_sc_create_service_args(guard_exe_path: &Path) -> Vec<String> {
    vec![
        "create".to_string(),
        GUARD_SERVICE_NAME.to_string(),
        "binPath=".to_string(),
        format_guard_service_command_line(guard_exe_path),
        "start=".to_string(),
        "auto".to_string(),
        "obj=".to_string(),
        "LocalSystem".to_string(),
        "DisplayName=".to_string(),
        GUARD_SERVICE_DISPLAY_NAME.to_string(),
    ]
}

/// Builds `sc.exe config` arguments for updating an existing `chronos-guard` service registration.
pub fn build_sc_config_service_args(guard_exe_path: &Path) -> Vec<String> {
    vec![
        "config".to_string(),
        GUARD_SERVICE_NAME.to_string(),
        "binPath=".to_string(),
        format_guard_service_command_line(guard_exe_path),
        "start=".to_string(),
        "auto".to_string(),
        "obj=".to_string(),
        "LocalSystem".to_string(),
        "DisplayName=".to_string(),
        GUARD_SERVICE_DISPLAY_NAME.to_string(),
    ]
}

/// Builds `sc.exe failure` recovery arguments (auto-restart after 5s on crash).
pub fn build_sc_failure_service_args() -> Vec<String> {
    vec![
        "failure".to_string(),
        GUARD_SERVICE_NAME.to_string(),
        "reset=".to_string(),
        "86400".to_string(),
        "actions=".to_string(),
        "restart/5000/restart/5000/restart/5000".to_string(),
    ]
}

pub fn build_sc_start_service_args() -> Vec<String> {
    vec!["start".to_string(), GUARD_SERVICE_NAME.to_string()]
}

pub fn build_sc_stop_service_args() -> Vec<String> {
    vec!["stop".to_string(), GUARD_SERVICE_NAME.to_string()]
}

pub fn build_sc_delete_service_args() -> Vec<String> {
    vec!["delete".to_string(), GUARD_SERVICE_NAME.to_string()]
}

pub const SAFEBOOT_MINIMAL_SUBKEY: &str =
    r"SYSTEM\CurrentControlSet\Control\SafeBoot\Minimal\chronos-guard";
pub const SAFEBOOT_NETWORK_SUBKEY: &str =
    r"SYSTEM\CurrentControlSet\Control\SafeBoot\Network\chronos-guard";
pub const SAFEBOOT_SERVICE_VALUE: &str = "Service";
pub const SAFE_MODE_TAMPER_KIND: &str = "safe_mode";
pub const SAFE_MODE_BOOT_STATE_FILE: &str = "safe_mode_boot.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafeBootRegistryEntry {
    pub subkey: String,
    pub value_name: String,
    pub value_data: String,
}

/// Pure builder returning the HKLM SafeBoot registry keys and `(Default)` values
/// required for Windows to start `chronos-guard` in Safe Mode (`Minimal` and `Network`).
pub fn build_safeboot_registry_entries() -> Vec<SafeBootRegistryEntry> {
    vec![
        SafeBootRegistryEntry {
            subkey: SAFEBOOT_MINIMAL_SUBKEY.to_string(),
            value_name: String::new(),
            value_data: SAFEBOOT_SERVICE_VALUE.to_string(),
        },
        SafeBootRegistryEntry {
            subkey: SAFEBOOT_NETWORK_SUBKEY.to_string(),
            value_name: String::new(),
            value_data: SAFEBOOT_SERVICE_VALUE.to_string(),
        },
    ]
}

/// Writes both HKLM SafeBoot keys (`Minimal` and `Network`) for `chronos-guard` with value `"Service"`.
pub fn apply_safeboot_keys_with(env: &dyn GuardEnv) -> Result<(), String> {
    for entry in build_safeboot_registry_entries() {
        env.write_safeboot_default(&entry.subkey, &entry.value_data)?;
    }
    Ok(())
}

/// Removes both HKLM SafeBoot keys (`Minimal` and `Network`) for `chronos-guard`.
pub fn remove_safeboot_keys_with(env: &dyn GuardEnv) -> Result<(), String> {
    for entry in build_safeboot_registry_entries() {
        env.delete_safeboot_key(&entry.subkey)?;
    }
    Ok(())
}

/// Registers `chronos-guard` with SCM (`sc.exe create/config/failure`) and writes both SafeBoot keys.
pub fn register_guard_service_with(
    guard_exe_path: &Path,
    env: &dyn GuardEnv,
) -> Result<(), String> {
    let create_res = env.run_sc(&build_sc_create_service_args(guard_exe_path));
    if let Err(config_err) = env.run_sc(&build_sc_config_service_args(guard_exe_path)) {
        if let Err(create_err) = create_res {
            return Err(format!("{create_err}; {config_err}"));
        }
        return Err(config_err);
    }
    env.run_sc(&build_sc_failure_service_args())?;
    apply_safeboot_keys_with(env)?;
    Ok(())
}

fn ensure_uninstall_permitted_for_env(env: &dyn GuardEnv) -> Result<(), String> {
    let store_state = check_uninstall_anti_cheat_from_store_dir(&env.store_dir());
    decide_uninstall_allowed(&store_state)?;
    let (env_active, env_mode) = env.anti_cheat_status();
    if env_active {
        decide_uninstall_allowed(&AntiCheatUninstallState::Active {
            mode: env_mode.unwrap_or_else(|| "ATIVO".to_string()),
        })?;
    }
    Ok(())
}

/// Uninstalls `chronos-guard` and removes both HKLM SafeBoot keys ONLY when Anti-Burla is inactive.
pub fn uninstall_guard_service_with(env: &dyn GuardEnv) -> Result<(), String> {
    ensure_uninstall_permitted_for_env(env)?;
    let _ = env.run_sc(&build_sc_stop_service_args());
    env.run_sc(&build_sc_delete_service_args())?;
    remove_safeboot_keys_with(env)?;
    Ok(())
}

/// Re-creates missing/tampered HKLM SafeBoot keys for `chronos-guard` when Anti-Burla is active.
/// Does nothing when Anti-Burla is inactive. Returns the number of repaired keys.
pub fn reconcile_safeboot_keys_with(
    anti_cheat_active: bool,
    env: &dyn GuardEnv,
) -> Result<usize, String> {
    if !anti_cheat_active {
        return Ok(0);
    }
    let mut repaired = 0usize;
    for entry in build_safeboot_registry_entries() {
        let current = env.read_safeboot_default(&entry.subkey)?;
        if current.as_deref().map(str::trim) != Some(entry.value_data.as_str()) {
            env.write_safeboot_default(&entry.subkey, &entry.value_data)?;
            repaired += 1;
        }
    }
    Ok(repaired)
}

pub fn is_safe_mode_metric(cleanboot: i32) -> bool {
    cleanboot != 0
}

pub fn is_safe_mode_with(env: &dyn GuardEnv) -> bool {
    is_safe_mode_metric(env.cleanboot_metric())
}

pub fn is_safe_mode() -> bool {
    is_safe_mode_with(&RealGuardEnv)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct SafeModeBootMarker {
    boot_id: String,
    cleanboot: i32,
    at_utc: i64,
}

fn parse_winboot_id(boot_id: &str) -> Option<(i64, u64)> {
    let rest = boot_id.strip_prefix("winboot:")?;
    let (at_raw, up_raw) = rest.split_once(':')?;
    Some((at_raw.parse::<i64>().ok()?, up_raw.parse::<u64>().ok()?))
}

fn same_safe_mode_boot(prev_boot_id: &str, cur_boot_id: &str) -> bool {
    if let (Some((prev_at, prev_up)), Some((cur_at, cur_up))) =
        (parse_winboot_id(prev_boot_id), parse_winboot_id(cur_boot_id))
    {
        return cur_up >= prev_up && (cur_at - prev_at).abs() <= 120;
    }
    !cur_boot_id.is_empty() && prev_boot_id == cur_boot_id
}

fn read_safe_mode_marker(path: &Path) -> Option<SafeModeBootMarker> {
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn write_safe_mode_marker(path: &Path, marker: &SafeModeBootMarker) -> bool {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let Ok(json) = serde_json::to_string(marker) else {
        return false;
    };
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    if std::fs::write(&tmp, json.as_bytes()).is_err() {
        return false;
    }
    if std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    true
}

/// Detects Safe Mode (`SM_CLEANBOOT != 0`) and records a `safe_mode` tamper event once per boot
/// when Anti-Burla is active.
pub fn check_and_log_safe_mode_with(
    env: &dyn GuardEnv,
    anti_cheat_active: bool,
    now_utc: i64,
) -> bool {
    if !anti_cheat_active {
        return false;
    }
    let cleanboot = env.cleanboot_metric();
    if !is_safe_mode_metric(cleanboot) {
        return false;
    }
    let boot_id = env.boot_id();
    let marker_path = env.store_dir().join(SAFE_MODE_BOOT_STATE_FILE);
    if let Some(prev) = read_safe_mode_marker(&marker_path) {
        if same_safe_mode_boot(&prev.boot_id, &boot_id) {
            return false;
        }
    }
    let mode_label = if cleanboot == 2 { "rede" } else { "mínimo" };
    let detail = format!(
        "Inicialização em Modo de Segurança ({mode_label}, SM_CLEANBOOT={cleanboot}) com Anti-Burla ativo"
    );
    if !env.log_tamper_event(now_utc, SAFE_MODE_TAMPER_KIND, &detail) {
        return false;
    }
    let marker = SafeModeBootMarker {
        boot_id,
        cleanboot,
        at_utc: now_utc,
    };
    let _ = write_safe_mode_marker(&marker_path, &marker);
    true
}

/// App-startup check for Windows Safe Mode: ensures `safe_mode` is logged once per boot when AB is
/// active even if `chronos-guard` was not able to write `%ProgramData%\Chronos\safe_mode_boot.json`.
pub fn check_and_log_safe_mode_on_app_startup() -> bool {
    if !is_safe_mode() {
        return false;
    }
    let ab_active = RealGuardEnv.anti_cheat_status().0
        || crate::protection_state_outside_db().starts_with("ab:");
    if !ab_active {
        return false;
    }
    let boot_id = RealGuardEnv.boot_id();
    let store_marker = RealGuardEnv.store_dir().join(SAFE_MODE_BOOT_STATE_FILE);
    if let Some(prev) = read_safe_mode_marker(&store_marker) {
        if same_safe_mode_boot(&prev.boot_id, &boot_id) {
            return false;
        }
    }
    let local_marker = crate::profile::data_dir().join(SAFE_MODE_BOOT_STATE_FILE);
    if let Some(prev) = read_safe_mode_marker(&local_marker) {
        if same_safe_mode_boot(&prev.boot_id, &boot_id) {
            return false;
        }
    }
    let cleanboot = RealGuardEnv.cleanboot_metric();
    let now_utc = crate::trusted_time::system_now_secs();
    let mode_label = if cleanboot == 2 { "rede" } else { "mínimo" };
    let detail = format!(
        "Inicialização em Modo de Segurança ({mode_label}, SM_CLEANBOOT={cleanboot}) com Anti-Burla ativo"
    );
    if !guard_log_tamper(SAFE_MODE_TAMPER_KIND, &detail) {
        return false;
    }
    let _ = write_safe_mode_marker(
        &local_marker,
        &SafeModeBootMarker {
            boot_id,
            cleanboot,
            at_utc: now_utc,
        },
    );
    true
}

/// Pure/testable app-rule enforcement loop used by the guard service when `chronos_app.exe`
/// is not running (e.g. during Safe Mode or respawn cooldown). Terminates non-system user
/// processes matching `active_patterns` in `active_session_id`.
pub fn enforce_blocked_apps_for_processes<F>(
    processes: &[GuardProcessInfo],
    active_patterns: &[String],
    owner_sid: Option<&str>,
    active_session_id: u32,
    mut kill: F,
) -> usize
where
    F: FnMut(u32) -> Result<(), String>,
{
    if active_patterns.is_empty() || active_session_id == 0 {
        return 0;
    }
    let valid_owner = owner_sid.filter(|s| is_valid_windows_sid(s));
    let mut killed = 0usize;
    for proc_info in processes {
        if proc_info.pid <= 4 || proc_info.pid == std::process::id() {
            continue;
        }
        if proc_info.is_critical_or_protected || proc_info.session_id != active_session_id {
            continue;
        }
        if let Some(expected_sid) = valid_owner {
            let Some(proc_sid) = proc_info.user_sid.as_deref() else {
                continue;
            };
            if !proc_sid.trim().eq_ignore_ascii_case(expected_sid.trim()) {
                continue;
            }
        }
        let exe_str = proc_info.exe_path.to_string_lossy();
        let exe_name = super::basename_from_windows_path(&exe_str);
        if exe_name.is_empty() || is_protected_system_process(exe_name, Some(&exe_str)) {
            continue;
        }
        if executable_matches_blocked_rules(exe_name, Some(&exe_str), active_patterns)
            && kill(proc_info.pid).is_ok()
        {
            killed += 1;
        }
    }
    killed
}

/// Evaluates whether Anti-Burla (`CHALLENGE` or unexpired `NUKE`) is currently active.
pub fn evaluate_anti_cheat_status(
    mode: Option<&str>,
    nuke_until_utc: Option<i64>,
    now_utc: i64,
) -> (bool, Option<String>) {
    let normalized = mode.unwrap_or("OFF").trim().to_ascii_uppercase();
    match normalized.as_str() {
        "CHALLENGE" => (true, Some("CHALLENGE".to_string())),
        "NUKE" if nuke_until_utc.unwrap_or(0) > now_utc => (true, Some("NUKE".to_string())),
        _ => (false, None),
    }
}

/// Pure evaluation of Windows protection state from a `GuardStatusPayload` without DB access.
/// Returns `"ab:<fim_utc>" | "parental" | "none" | "unknown"` (fail-closed on unreadable).
pub fn protection_state_from_guard_status(status: &GuardStatusPayload, now_utc: i64) -> String {
    if status.anti_cheat_mode.is_some() {
        let (active, mode) = evaluate_anti_cheat_status(
            status.anti_cheat_mode.as_deref(),
            status.anti_cheat_nuke_until_utc,
            now_utc,
        );
        if active {
            return if mode.as_deref() == Some("NUKE") {
                format!("ab:{}", status.anti_cheat_nuke_until_utc.unwrap_or(0))
            } else {
                "ab:0".to_string()
            };
        }
    } else if status.anti_cheat_active {
        if let Some(until) = status.anti_cheat_nuke_until_utc {
            if until > now_utc {
                return format!("ab:{until}");
            }
        } else {
            return "ab:0".to_string();
        }
    }

    if status.contract_active
        && status
            .contract_mode
            .as_deref()
            .is_some_and(|m| m.eq_ignore_ascii_case("PARENTAL"))
    {
        return "parental".to_string();
    }

    if status.anti_cheat_unreadable.is_some()
        || status.anti_cheat_status.as_deref() == Some("unreadable")
    {
        return "unknown".to_string();
    }

    "none".to_string()
}

/// Pure parser from a raw `GuardResponse` JSON string returned by the Windows guard `status` command.
pub fn protection_state_from_guard_status_json(raw_json: &str, now_utc: i64) -> String {
    let Ok(resp) = serde_json::from_str::<GuardResponse>(raw_json) else {
        return "unknown".to_string();
    };
    if !resp.ok {
        return "unknown".to_string();
    }
    match resp.status {
        Some(ref status) => protection_state_from_guard_status(status, now_utc),
        None => "unknown".to_string(),
    }
}

/// Queries the Windows guard service over the named pipe for protection state outside the DB.
/// F-6 W (15/12): `true` dentro do próprio `chronos_guard_win`. Lá NÃO se pode pedir `status` ao pipe do guard:
/// a única thread que atende o pipe está ocupada com o pedido atual → o guard esperava a si mesmo para sempre
/// (`kill_process` → `is_chronos_target` → `profile::api_port` → `protection_state_outside_db` → `guard_status`).
static IN_GUARD_PROCESS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn mark_in_guard_process() {
    IN_GUARD_PROCESS.store(true, std::sync::atomic::Ordering::SeqCst);
}

pub fn is_in_guard_process() -> bool {
    IN_GUARD_PROCESS.load(std::sync::atomic::Ordering::SeqCst)
}

/// Estado de proteção calculado só com o `ab_state.json` do guard (sem pipe), no mesmo formato de
/// [`protection_state_from_guard_status`].
pub fn protection_state_in_guard_at(store_dir: &Path, now_utc: i64) -> String {
    match read_persisted_ab_state(store_dir).and_then(|s| {
        let mode = s.active_mode_at(now_utc)?;
        Some((mode, s.nuke_until_utc))
    }) {
        Some((mode, until)) if mode == "NUKE" => format!("ab:{}", until.unwrap_or(0)),
        Some(_) => "ab:0".to_string(),
        None => "none".to_string(),
    }
}

#[cfg(test)]
static GUARD_PIPE_QUERY_OVERRIDE: parking_lot::Mutex<Option<Result<GuardStatusPayload, String>>> =
    parking_lot::Mutex::new(None);

#[cfg(test)]
pub(crate) struct GuardPipeQueryGuard {
    prev: Option<Result<GuardStatusPayload, String>>,
}

#[cfg(test)]
impl GuardPipeQueryGuard {
    pub(crate) fn set(result: Result<GuardStatusPayload, String>) -> Self {
        let mut slot = GUARD_PIPE_QUERY_OVERRIDE.lock();
        let prev = slot.replace(result);
        Self { prev }
    }
}

#[cfg(test)]
impl Drop for GuardPipeQueryGuard {
    fn drop(&mut self) {
        *GUARD_PIPE_QUERY_OVERRIDE.lock() = self.prev.take();
    }
}

fn guard_pipe_query() -> Result<GuardStatusPayload, String> {
    #[cfg(test)]
    if let Some(res) = GUARD_PIPE_QUERY_OVERRIDE.lock().clone() {
        return res;
    }
    guard_status()
}

pub fn protection_state_outside_db() -> String {
    if crate::profile::is_dev() {
        return "none".to_string();
    }
    if is_in_guard_process() {
        return protection_state_in_guard_at(
            &windows_program_data_dir(),
            crate::trusted_time::system_now_secs(),
        );
    }
    match guard_pipe_query() {
        Ok(status) => {
            protection_state_from_guard_status(&status, crate::trusted_time::system_now_secs())
        }
        Err(_) => "unknown".to_string(),
    }
}

/// Represents the resolved state of Anti-Burla when evaluating uninstallation safety.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AntiCheatUninstallState {
    /// Anti-Burla is confirmed inactive (e.g. mode is OFF or expired, or no rules/config active).
    Inactive,
    /// Anti-Burla is active (CHALLENGE or unexpired NUKE).
    Active { mode: String },
    /// State could not be reliably determined (missing required file, corrupt DB, SQLite error).
    Unreadable { reason: String },
}

/// Pure decision function on whether uninstallation is allowed or must be refused.
/// - `AntiCheatUninstallState::Inactive` -> `Ok(())` (uninstallation permitted)
/// - `AntiCheatUninstallState::Active` -> `Err(...)` (refuse: challenge/nuke is active)
/// - `AntiCheatUninstallState::Unreadable` -> `Err(...)` (refuse: fail-closed security policy)
pub fn decide_uninstall_allowed(state: &AntiCheatUninstallState) -> Result<(), String> {
    match state {
        AntiCheatUninstallState::Inactive => Ok(()),
        AntiCheatUninstallState::Active { mode } => Err(format!(
            "Anti-Burla ativo ({mode}). Conclua o desafio ou aguarde expirar antes de desinstalar o Chronos."
        )),
        AntiCheatUninstallState::Unreadable { reason } => Err(format!(
            "Estado do Anti-Burla ilegível ({reason}). A desinstalação foi recusada por segurança."
        )),
    }
}

pub const AB_STATE_FILE_NAME: &str = "ab_state.json";
pub const RULES_SNAPSHOT_FILE_NAME: &str = "rules_snapshot.json";
/// SYSTEM + Administrators full/write access, Users read-only (matches tamper.log/contract policy).
pub const RULES_SNAPSHOT_ACL_SDDL: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GR;;;BU)";

/// Returns `%ProgramData%\Chronos\rules_snapshot.json`.
pub fn rules_snapshot_path(store_dir: &Path) -> PathBuf {
    store_dir.join(RULES_SNAPSHOT_FILE_NAME)
}

/// Reads and parses `%ProgramData%\Chronos\rules_snapshot.json` if present and valid.
pub fn read_persisted_rules_snapshot(store_dir: &Path) -> Option<crate::rules_snapshot::RulesSnapshot> {
    let path = rules_snapshot_path(store_dir);
    if !path.is_file() {
        return None;
    }
    let content = std::fs::read_to_string(&path).ok()?;
    crate::rules_snapshot::RulesSnapshot::from_json(&content).ok()
}

fn rules_snapshots_match_content(
    a: &crate::rules_snapshot::RulesSnapshot,
    b: &crate::rules_snapshot::RulesSnapshot,
) -> bool {
    let mut b_cmp = b.clone();
    b_cmp.taken_at_utc = a.taken_at_utc;
    *a == b_cmp
}

fn enforce_rules_snapshot_acl(path: &Path) {
    #[cfg(target_os = "windows")]
    {
        let _ = super::admin_contract::RealWinAdminSystem::apply_file_acl_sddl(
            path,
            RULES_SNAPSHOT_ACL_SDDL,
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644));
    }
}

pub fn clock_state_path(store_dir: &Path) -> PathBuf {
    store_dir.join(crate::trusted_time::WINDOWS_CLOCK_STATE_FILE)
}

/// Runs one trusted-clock round against `store_dir/clock_state.json`:
/// reads existing state (defaulting on missing/corrupt), advances + checks network via
/// `trusted_time::sync_clock`, atomically writes `clock_state.json`, and logs any
/// `clock_changed` events to the privileged `tamper.log`.
pub fn sync_windows_clock_at<F>(
    store_dir: &Path,
    wall: i64,
    boot_id: &str,
    uptime: f64,
    fetch_net: F,
) -> Result<crate::trusted_time::ClockState, String>
where
    F: FnOnce() -> Result<i64, String>,
{
    let path = clock_state_path(store_dir);
    let prev = crate::trusted_time::read_clock_state_file(&path);
    let (next, events) = crate::trusted_time::sync_clock(&prev, wall, boot_id, uptime, fetch_net);

    std::fs::create_dir_all(store_dir)
        .map_err(|e| format!("failed creating {}: {e}", store_dir.display()))?;
    let json = serde_json::to_string_pretty(&next)
        .map_err(|e| format!("failed serializing clock_state: {e}"))?;
    let tmp_path = store_dir.join(format!(
        "{}.{}.tmp",
        crate::trusted_time::WINDOWS_CLOCK_STATE_FILE,
        std::process::id()
    ));
    if let Err(e) = std::fs::write(&tmp_path, json.as_bytes()) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("failed writing {}: {e}", tmp_path.display()));
    }
    enforce_rules_snapshot_acl(&tmp_path);
    if let Err(e) = std::fs::rename(&tmp_path, &path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("failed replacing {}: {e}", path.display()));
    }
    enforce_rules_snapshot_acl(&path);

    if !events.is_empty() {
        let tamper_path = super::admin_contract::contract_tamper_log_path(store_dir);
        let now_utc = wall + next.offset;
        for ev in events {
            let _ = crate::vault::log_tamper_to(&tamper_path, now_utc, "clock_changed", &ev);
        }
    }
    Ok(next)
}

/// Runs one trusted-clock round in `%ProgramData%\Chronos` using live OS clocks and network time.
pub fn sync_windows_clock() -> Result<crate::trusted_time::ClockState, String> {
    let store_dir = windows_program_data_dir();
    let wall = crate::trusted_time::system_now_secs();
    let boot_id = crate::trusted_time::read_boot_id();
    let uptime = crate::trusted_time::read_uptime();
    sync_windows_clock_at(&store_dir, wall, &boot_id, uptime, || {
        crate::steam_api::run_async_blocking(crate::steam_api::fetch_server_date(
            "www.google.com",
        ))
    })
}

/// Folga do guarda do banco: o app grava "Anti-Burla OFF" no banco antes de mandar `AbReleased` ao guard.
pub const DB_GUARD_GRACE_SECS: i64 = 8;

/// `%ProgramData%\Chronos\db_guard_<hash>.json`: foto protegida de um banco do usuário.
pub fn db_guard_snapshot_path(store_dir: &Path, db_path: &Path) -> PathBuf {
    let key = db_path.to_string_lossy().to_lowercase();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    store_dir.join(format!("db_guard_{h:016x}.json"))
}

/// CA-12 W: para cada banco candidato que existe, desfaz o que o app recusaria com o Anti-Burla
/// (regra apagada/afrouxada, AB desligado sem desafio, ...) e registra `db_edit` no `tamper.log` protegido.
/// `enforce` vem do `ab_state.json` do guard (só ele sabe se o desafio foi cumprido). Devolve quantos bancos restaurou.
pub fn sync_windows_db_guard_at(store_dir: &Path, dbs: &[PathBuf], now_utc: i64, enforce: bool) -> usize {
    let mut restored = 0;
    for db in dbs.iter().filter(|p| p.is_file()) {
        let snap = db_guard_snapshot_path(store_dir, db);
        match crate::rules_vault::guard_db_cycle(&snap, db, now_utc, enforce, DB_GUARD_GRACE_SECS) {
            Ok(out) if out.restored => {
                restored += 1;
                let tamper_path = super::admin_contract::contract_tamper_log_path(store_dir);
                let _ = crate::vault::log_tamper_to(&tamper_path, now_utc, "db_edit", &out.violations.join("; "));
            }
            _ => {}
        }
        if snap.is_file() {
            enforce_rules_snapshot_acl(&snap);
        }
    }
    restored
}

/// Ciclo do serviço (a cada 5 s).
pub fn sync_windows_db_guard() -> usize {
    let store_dir = windows_program_data_dir();
    let now_utc = crate::trusted_time::system_now_secs()
        + crate::trusted_time::read_clock_state_file(&clock_state_path(&store_dir)).offset;
    let enforce = read_persisted_ab_state(&store_dir).map(|s| s.is_active_at(now_utc)).unwrap_or(false);
    sync_windows_db_guard_at(&store_dir, &candidate_db_paths_from_store(&store_dir), now_utc, enforce)
}

/// Atomically writes `%ProgramData%\Chronos\rules_snapshot.json` via a temp file + rename,
/// enforcing SYSTEM/Admins write + Users read-only ACL on Windows and cleaning up on failure.
pub fn write_rules_snapshot_with_writer<F>(
    store_dir: &Path,
    snapshot: &crate::rules_snapshot::RulesSnapshot,
    write_tmp_fn: F,
) -> Result<PathBuf, String>
where
    F: FnOnce(&Path, &[u8]) -> std::io::Result<()>,
{
    std::fs::create_dir_all(store_dir)
        .map_err(|e| format!("failed creating {}: {e}", store_dir.display()))?;
    let json = snapshot.to_json()?;
    let path = rules_snapshot_path(store_dir);
    let tmp_path = store_dir.join(format!("{RULES_SNAPSHOT_FILE_NAME}.{}.tmp", std::process::id()));
    if let Err(e) = write_tmp_fn(&tmp_path, json.as_bytes()) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("failed writing {}: {e}", tmp_path.display()));
    }
    enforce_rules_snapshot_acl(&tmp_path);
    if let Err(e) = std::fs::rename(&tmp_path, &path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("failed replacing {}: {e}", path.display()));
    }
    enforce_rules_snapshot_acl(&path);
    Ok(path)
}

/// Atomically writes `%ProgramData%\Chronos\rules_snapshot.json`.
pub fn write_rules_snapshot_at(
    store_dir: &Path,
    snapshot: &crate::rules_snapshot::RulesSnapshot,
) -> Result<PathBuf, String> {
    write_rules_snapshot_with_writer(store_dir, snapshot, |tmp, bytes| {
        std::fs::write(tmp, bytes)
    })
}

#[cfg(test)]
static GUARD_SQLITE_OPEN_COUNT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

fn open_guard_sqlite_ro(db_path: &Path) -> Result<rusqlite::Connection, rusqlite::Error> {
    #[cfg(test)]
    GUARD_SQLITE_OPEN_COUNT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let flags =
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    rusqlite::Connection::open_with_flags(db_path, flags)
}

fn open_healthy_ro_db(db_path: &Path) -> Option<rusqlite::Connection> {
    if crate::db::check_sqlite_header_and_size(db_path).is_err() {
        return None;
    }
    let conn = open_guard_sqlite_ro(db_path).ok()?;
    let _ = conn.busy_timeout(std::time::Duration::from_millis(500));
    conn.query_row("SELECT COUNT(*) FROM rules", [], |r| r.get::<_, i64>(0))
        .ok()?;
    conn.query_row("SELECT COUNT(*) FROM app_config", [], |r| r.get::<_, i64>(0))
        .ok()?;
    let has_wl = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='whitelist_groups'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .is_ok();
    if has_wl {
        conn.query_row("SELECT COUNT(*) FROM whitelist_groups", [], |r| {
            r.get::<_, i64>(0)
        })
        .ok()?;
    }
    Some(conn)
}

/// Opens the first healthy candidate DB in short `READ_ONLY` mode and updates
/// `%ProgramData%\Chronos\rules_snapshot.json` only when its content changed.
pub fn sync_rules_snapshot_from_dbs_at(
    store_dir: &Path,
    candidate_dbs: &[PathBuf],
    now_utc: i64,
) -> Result<bool, String> {
    let mut snapshot = None;
    for db_path in candidate_dbs {
        let Some(conn) = open_healthy_ro_db(db_path) else {
            continue;
        };
        snapshot = Some(crate::rules_snapshot::snapshot_from_conn_at(&conn, now_utc));
        break;
    }
    let Some(snapshot) = snapshot else {
        return Ok(false);
    };
    if let Some(existing) = read_persisted_rules_snapshot(store_dir) {
        if rules_snapshots_match_content(&existing, &snapshot) {
            return Ok(false);
        }
    }
    write_rules_snapshot_at(store_dir, &snapshot)?;
    Ok(true)
}

/// Extracts active blocked app patterns from the first healthy candidate DB, or falls
/// back to `%ProgramData%\Chronos\rules_snapshot.json` when the DB is unreadable.
pub fn active_blocked_app_patterns_at(
    store_dir: &Path,
    candidate_dbs: &[PathBuf],
    now_utc: i64,
) -> Vec<String> {
    for db_path in candidate_dbs {
        let Some(conn) = open_healthy_ro_db(db_path) else {
            continue;
        };
        let rules = crate::engine::get_all_site_rules_status_on_conn(&conn, now_utc);
        let wl = crate::db::get_all_whitelist_groups_on_conn(&conn);
        return extract_blocked_app_patterns(&rules, &wl);
    }
    let Some(snap) = read_persisted_rules_snapshot(store_dir) else {
        return Vec::new();
    };
    let zero_usage = crate::rules_snapshot::DegradedUsage::new();
    let rules = crate::rules_snapshot::snapshot_site_rules_status_with_usage(
        &snap,
        now_utc,
        &zero_usage,
    );
    let wl = snap.whitelist_items();
    extract_blocked_app_patterns(&rules, &wl)
}

/// Loads `%ProgramData%\Chronos\rules_snapshot.json` into memory when `chronos.db`
/// cannot be opened and `protection` is neither `"none"` nor `"unknown"`.
pub fn load_snapshot_from_windows_guard_for_corrupt_db_with(
    store_dir: &Path,
    protection: &str,
) -> bool {
    if !crate::rules_snapshot::check_protection_allows_degraded_load(protection, "guard Windows") {
        return false;
    }
    let path = rules_snapshot_path(store_dir);
    let json = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) => {
            crate::rules_snapshot::clear_loaded_rules_snapshot();
            crate::rules_snapshot::record_degraded_load_log(format!(
                "[db-corrupt] proteção={protection}, mas não foi possível ler {}: {e}; seguindo sem bloqueio degradado",
                path.display()
            ));
            return false;
        }
    };
    match crate::rules_snapshot::load_rules_snapshot_json(&json) {
        Ok(()) => {
            let rule_count = crate::rules_snapshot::loaded_rules_snapshot()
                .map(|s| s.rules.len())
                .unwrap_or(0);
            crate::rules_snapshot::record_degraded_load_log(format!(
                "[db-corrupt] snapshot do guard Windows carregado em modo degradado (proteção={protection}, regras={rule_count})"
            ));
            true
        }
        Err(e) => {
            crate::rules_snapshot::clear_loaded_rules_snapshot();
            crate::rules_snapshot::record_degraded_load_log(format!(
                "[db-corrupt] proteção={protection}, mas {} está inválido ({e}); seguindo sem bloqueio degradado",
                path.display()
            ));
            false
        }
    }
}

/// Windows wrapper loading `%ProgramData%\Chronos\rules_snapshot.json` using live guard status.
pub fn load_snapshot_from_windows_guard_for_corrupt_db() -> bool {
    let store_dir = windows_program_data_dir();
    let protection = protection_state_outside_db();
    load_snapshot_from_windows_guard_for_corrupt_db_with(&store_dir, &protection)
}

/// Persisted Anti-Burla state cached by the guard in `%ProgramData%\Chronos\ab_state.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedAbState {
    pub mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nuke_until_utc: Option<i64>,
    pub updated_at_utc: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub challenge_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_texts: Option<String>,
}

impl PersistedAbState {
    /// Returns the active Anti-Burla mode (`CHALLENGE` or unexpired `NUKE`) at `now_utc`.
    pub fn active_mode_at(&self, now_utc: i64) -> Option<String> {
        let (active, mode) =
            evaluate_anti_cheat_status(Some(&self.mode), self.nuke_until_utc, now_utc);
        if active {
            Some(mode.unwrap_or_else(|| "ATIVO".to_string()))
        } else {
            None
        }
    }

    pub fn is_active_at(&self, now_utc: i64) -> bool {
        self.active_mode_at(now_utc).is_some()
    }
}

/// Detailed result of reading Anti-Burla configuration from Chronos SQLite database(s).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DbAntiCheatReading {
    Active {
        mode: String,
        nuke_until_utc: Option<i64>,
        challenge_text: Option<String>,
        custom_texts: Option<String>,
    },
    Inactive {
        mode: String,
        nuke_until_utc: Option<i64>,
    },
    Unreadable {
        reason: String,
    },
    NoDatabase,
}

/// Reads `%ProgramData%\Chronos\ab_state.json`. Missing or corrupt/invalid files return `None`.
pub fn read_persisted_ab_state(store_dir: &Path) -> Option<PersistedAbState> {
    let path = store_dir.join(AB_STATE_FILE_NAME);
    if !path.is_file() {
        return None;
    }
    let content = std::fs::read_to_string(&path).ok()?;
    let parsed: PersistedAbState = serde_json::from_str(&content).ok()?;
    let normalized_mode = parsed.mode.trim().to_ascii_uppercase();
    match normalized_mode.as_str() {
        "OFF" | "CHALLENGE" | "NUKE" => Some(PersistedAbState {
            mode: normalized_mode,
            nuke_until_utc: parsed.nuke_until_utc,
            updated_at_utc: parsed.updated_at_utc,
            challenge_text: parsed.challenge_text,
            custom_texts: parsed.custom_texts,
        }),
        _ => None,
    }
}

/// Atomically writes `%ProgramData%\Chronos\ab_state.json` and enforces SYSTEM/Admin ACL on Windows.
pub fn write_persisted_ab_state(
    store_dir: &Path,
    state: &PersistedAbState,
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(store_dir)
        .map_err(|e| format!("failed creating {}: {e}", store_dir.display()))?;
    let json = serde_json::to_string_pretty(state)
        .map_err(|e| format!("failed serializing {AB_STATE_FILE_NAME}: {e}"))?;
    let path = store_dir.join(AB_STATE_FILE_NAME);
    let tmp_path = store_dir.join(format!("{AB_STATE_FILE_NAME}.{}.tmp", std::process::id()));
    std::fs::write(&tmp_path, json.as_bytes())
        .map_err(|e| format!("failed writing {}: {e}", tmp_path.display()))?;
    #[cfg(target_os = "windows")]
    {
        use super::admin_contract::WinAdminSystem;
        let _ = super::admin_contract::RealWinAdminSystem.enforce_system_only_file_acl(&tmp_path);
    }
    if let Err(e) = std::fs::rename(&tmp_path, &path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("failed replacing {}: {e}", path.display()));
    }
    #[cfg(target_os = "windows")]
    {
        use super::admin_contract::WinAdminSystem;
        let _ = super::admin_contract::RealWinAdminSystem.enforce_system_only_file_acl(&path);
    }
    Ok(path)
}

fn sync_persisted_ab_state_from_reading(
    store_dir: &Path,
    reading: &DbAntiCheatReading,
    now_utc: i64,
) {
    let existing = read_persisted_ab_state(store_dir);
    let existing_active = existing
        .as_ref()
        .is_some_and(|state| state.is_active_at(now_utc));

    let (next_mode, next_nuke_until, next_challenge_text, next_custom_texts) = match reading {
        DbAntiCheatReading::Active {
            mode,
            nuke_until_utc,
            challenge_text,
            custom_texts,
        } => {
            if let Some(ref prev) = existing {
                if prev.is_active_at(now_utc) && prev.mode == "NUKE" {
                    // Never allow DB edits to downgrade an unexpired NUKE to CHALLENGE or a shorter NUKE.
                    if mode != "NUKE" {
                        return;
                    }
                    let prev_until = prev.nuke_until_utc.unwrap_or(0);
                    let read_until = nuke_until_utc.unwrap_or(0);
                    if read_until <= prev_until {
                        return;
                    }
                }
            }
            let clean_db_text = challenge_text
                .as_ref()
                .filter(|t| !t.trim().is_empty())
                .cloned();
            let prev_has_text = existing
                .as_ref()
                .and_then(|p| p.challenge_text.as_deref())
                .is_some_and(|t| !t.trim().is_empty());
            let (next_text, next_custom) = if !existing_active || !prev_has_text {
                (clean_db_text, custom_texts.clone())
            } else {
                let prev = existing.as_ref().expect("existing_active implies Some");
                let locked_custom = prev.custom_texts.clone();
                let pool = crate::engine::challenge_pool(
                    locked_custom.as_deref().unwrap_or(""),
                );
                let chosen_text = match clean_db_text {
                    Some(ref db_t)
                        if prev
                            .challenge_text
                            .as_deref()
                            .is_some_and(|p| p.trim() == db_t.trim())
                            || pool.iter().any(|t| t.trim() == db_t.trim()) =>
                    {
                        Some(db_t.clone())
                    }
                    _ => prev.challenge_text.clone(),
                };
                (chosen_text, locked_custom)
            };
            (mode.as_str(), *nuke_until_utc, next_text, next_custom)
        }
        DbAntiCheatReading::Inactive {
            mode,
            nuke_until_utc,
        } => {
            // An Active cache can ONLY transition to Inactive via an authorized `AbReleased`
            // pipe call (or natural Nuke expiration in `ab_state.json`), never from a DB reading.
            if existing_active {
                return;
            }
            (mode.as_str(), *nuke_until_utc, None, None)
        }
        DbAntiCheatReading::Unreadable { .. } | DbAntiCheatReading::NoDatabase => return,
    };

    if let Some(ref prev) = existing {
        if prev.mode == next_mode
            && prev.nuke_until_utc == next_nuke_until
            && prev.challenge_text == next_challenge_text
            && prev.custom_texts == next_custom_texts
        {
            return;
        }
    }

    let _ = write_persisted_ab_state(
        store_dir,
        &PersistedAbState {
            mode: next_mode.to_string(),
            nuke_until_utc: next_nuke_until,
            updated_at_utc: now_utc,
            challenge_text: next_challenge_text,
            custom_texts: next_custom_texts,
        },
    );
}

/// Authorized transition of `%ProgramData%\Chronos\ab_state.json` from Active to OFF.
/// Refuses if an unexpired NUKE is active in the cache, if CHALLENGE text does not match
/// the cached challenge text, or if the DB still reads Active.
pub fn release_persisted_ab_state_at(
    store_dir: &Path,
    extra_candidate_dbs: &[PathBuf],
    typed: Option<&str>,
    now_utc: i64,
) -> Result<(), String> {
    release_persisted_ab_state_auth_at(store_dir, extra_candidate_dbs, typed, false, None, now_utc)
}

/// PGJ-2: como `release_persisted_ab_state_at`, mas num filho no controle parental exige a senha do
/// responsável (`guardian_ok` = senha já conferida pelo guard) em vez do texto do desafio.
pub fn release_persisted_ab_state_auth_at(
    store_dir: &Path,
    extra_candidate_dbs: &[PathBuf],
    typed: Option<&str>,
    parental_child: bool,
    guardian_ok: Option<bool>,
    now_utc: i64,
) -> Result<(), String> {
    if let Some(cached) = read_persisted_ab_state(store_dir) {
        let active = if cached.mode == "NUKE" && cached.is_active_at(now_utc) {
            Some("NUKE".to_string())
        } else {
            cached.active_mode_at(now_utc).filter(|m| m == "CHALLENGE")
        };
        let expected = cached
            .challenge_text
            .as_deref()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or(crate::engine::STAYFOCUSD_CHALLENGE_TEXT);
        if let Err(e) =
            crate::engine::guard_ab_release_auth(active.as_deref(), parental_child, expected, typed, guardian_ok)
        {
            if active.as_deref() == Some("CHALLENGE") {
                let tamper_path = super::admin_contract::contract_tamper_log_path(store_dir);
                let detail = if parental_child {
                    "Liberação do Anti-Burla parental recusada no guard (senha do responsável ausente ou incorreta)"
                } else {
                    "Texto do desafio incorreto ao liberar Anti-Burla no guard"
                };
                let _ = crate::vault::log_tamper_to(&tamper_path, now_utc, "unlock_failed", detail);
            }
            return Err(e.to_string());
        }
    }
    let reading = read_store_db_anti_cheat_at(store_dir, extra_candidate_dbs, now_utc);
    if matches!(reading, DbAntiCheatReading::Active { .. }) {
        return Err("liberação recusada: Anti-Burla ainda está ativo no banco de dados".to_string());
    }
    write_persisted_ab_state(
        store_dir,
        &PersistedAbState {
            mode: "OFF".to_string(),
            nuke_until_utc: None,
            updated_at_utc: now_utc,
            challenge_text: None,
            custom_texts: None,
        },
    )?;
    Ok(())
}

/// Reads detailed Anti-Burla state directly from a Chronos SQLite database file on disk.
pub fn read_db_anti_cheat_detail_at(db_path: &Path, now_utc: i64) -> DbAntiCheatReading {
    if !db_path.is_file() {
        return DbAntiCheatReading::Unreadable {
            reason: format!(
                "arquivo do banco de dados não encontrado: {}",
                db_path.display()
            ),
        };
    }
    // Check SQLite header and expected page size from file metadata/header before opening SQLite,
    // so a damaged DB does not get opened with SQLite's restrictive Windows sharing flags.
    if let Err(health) = crate::db::check_sqlite_header_and_size(db_path) {
        return match health {
            crate::db::DbHealth::Missing => DbAntiCheatReading::Unreadable {
                reason: format!(
                    "arquivo do banco de dados não encontrado: {}",
                    db_path.display()
                ),
            },
            crate::db::DbHealth::Corrupt(reason) => DbAntiCheatReading::Unreadable { reason },
            crate::db::DbHealth::Ok => unreachable!(),
        };
    }
    let conn = match open_guard_sqlite_ro(db_path) {
        Ok(c) => c,
        Err(e) => {
            return DbAntiCheatReading::Unreadable {
                reason: format!("falha ao abrir banco sqlite em {}: {e}", db_path.display()),
            };
        }
    };
    let _ = conn.busy_timeout(std::time::Duration::from_millis(1500));
    let mut stmt = match conn.prepare(
        "SELECT key, value FROM app_config WHERE key IN ('anti_cheat_mode', 'anti_cheat_nuke_until_utc', 'anti_cheat_current_text', 'anti_cheat_custom_texts')",
    ) {
        Ok(s) => s,
        Err(e) => {
            return DbAntiCheatReading::Unreadable {
                reason: format!("tabela app_config indisponível em {}: {e}", db_path.display()),
            };
        }
    };
    let rows = match stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) {
        Ok(r) => r,
        Err(e) => {
            return DbAntiCheatReading::Unreadable {
                reason: format!("falha ao consultar app_config em {}: {e}", db_path.display()),
            };
        }
    };
    let mut mode: Option<String> = None;
    let mut nuke_until: Option<i64> = None;
    let mut challenge_text: Option<String> = None;
    let mut custom_texts: Option<String> = None;
    for item in rows {
        match item {
            Ok((k, v)) => match k.as_str() {
                "anti_cheat_mode" => mode = Some(v),
                "anti_cheat_nuke_until_utc" => nuke_until = v.trim().parse::<i64>().ok(),
                "anti_cheat_current_text" => challenge_text = Some(v),
                "anti_cheat_custom_texts" => custom_texts = Some(v),
                _ => {}
            },
            Err(e) => {
                return DbAntiCheatReading::Unreadable {
                    reason: format!("registro corrompido em app_config: {e}"),
                };
            }
        }
    }
    let normalized = mode.as_deref().unwrap_or("OFF").trim().to_ascii_uppercase();
    let (active, active_mode) = evaluate_anti_cheat_status(mode.as_deref(), nuke_until, now_utc);
    if active {
        DbAntiCheatReading::Active {
            mode: active_mode.unwrap_or_else(|| "ATIVO".to_string()),
            nuke_until_utc: nuke_until,
            challenge_text,
            custom_texts,
        }
    } else if normalized == "NUKE" {
        DbAntiCheatReading::Inactive {
            mode: "NUKE".to_string(),
            nuke_until_utc: nuke_until,
        }
    } else {
        DbAntiCheatReading::Inactive {
            mode: "OFF".to_string(),
            nuke_until_utc: None,
        }
    }
}

/// Reads Anti-Burla state directly from a Chronos SQLite database file on disk.
/// Distinguishes active, inactive, and unreadable (corrupt or unopenable) states.
pub fn check_db_anti_cheat_state_at(db_path: &Path, now_utc: i64) -> AntiCheatUninstallState {
    match read_db_anti_cheat_detail_at(db_path, now_utc) {
        DbAntiCheatReading::Active { mode, .. } => AntiCheatUninstallState::Active { mode },
        DbAntiCheatReading::Inactive { .. } | DbAntiCheatReading::NoDatabase => {
            AntiCheatUninstallState::Inactive
        }
        DbAntiCheatReading::Unreadable { reason } => {
            AntiCheatUninstallState::Unreadable { reason }
        }
    }
}

/// Reads `anti_cheat_mode` and `anti_cheat_nuke_until_utc` directly from a Chronos SQLite
/// database file on disk (defense-in-depth when the UI app is closed during uninstallation).
pub fn check_db_anti_cheat_status_at(db_path: &Path, now_utc: i64) -> (bool, Option<String>) {
    match check_db_anti_cheat_state_at(db_path, now_utc) {
        AntiCheatUninstallState::Active { mode } => (true, Some(mode)),
        AntiCheatUninstallState::Inactive | AntiCheatUninstallState::Unreadable { .. } => {
            (false, None)
        }
    }
}

/// Inspects `guard.conf`, `store_dir/chronos.db`, and `extra_candidate_dbs` to read Anti-Burla state.
pub fn read_store_db_anti_cheat_at(
    store_dir: &Path,
    extra_candidate_dbs: &[PathBuf],
    now_utc: i64,
) -> DbAntiCheatReading {
    let conf_path = store_dir.join("guard.conf");
    let mut candidate_dbs = Vec::new();

    if conf_path.is_file() {
        match std::fs::read_to_string(&conf_path) {
            Ok(content) => {
                if let Some(db_path) = parse_conf_value(&content, "DB_PATH") {
                    let p = PathBuf::from(db_path.trim());
                    if !p.as_os_str().is_empty() && !candidate_dbs.contains(&p) {
                        candidate_dbs.push(p);
                    }
                }
            }
            Err(e) => {
                return DbAntiCheatReading::Unreadable {
                    reason: format!("falha ao ler {}: {e}", conf_path.display()),
                };
            }
        }
    }

    let program_data_db = store_dir.join("chronos.db");
    if !candidate_dbs.contains(&program_data_db) {
        candidate_dbs.push(program_data_db);
    }

    for p in extra_candidate_dbs {
        if !p.as_os_str().is_empty() && !candidate_dbs.contains(p) {
            candidate_dbs.push(p.clone());
        }
    }

    let existing_dbs: Vec<PathBuf> = candidate_dbs.into_iter().filter(|p| p.is_file()).collect();
    if existing_dbs.is_empty() {
        return DbAntiCheatReading::NoDatabase;
    }

    let mut first_unreadable: Option<String> = None;
    let mut first_inactive: Option<(String, Option<i64>)> = None;
    for db_path in existing_dbs {
        match read_db_anti_cheat_detail_at(&db_path, now_utc) {
            DbAntiCheatReading::Active {
                mode,
                nuke_until_utc,
                challenge_text,
                custom_texts,
            } => {
                return DbAntiCheatReading::Active {
                    mode,
                    nuke_until_utc,
                    challenge_text,
                    custom_texts,
                };
            }
            DbAntiCheatReading::Unreadable { reason } => {
                if first_unreadable.is_none() {
                    first_unreadable = Some(reason);
                }
            }
            DbAntiCheatReading::Inactive {
                mode,
                nuke_until_utc,
            } => {
                if first_inactive.is_none() {
                    first_inactive = Some((mode, nuke_until_utc));
                }
            }
            DbAntiCheatReading::NoDatabase => {}
        }
    }

    if let Some(reason) = first_unreadable {
        DbAntiCheatReading::Unreadable { reason }
    } else if let Some((mode, nuke_until_utc)) = first_inactive {
        DbAntiCheatReading::Inactive {
            mode,
            nuke_until_utc,
        }
    } else {
        DbAntiCheatReading::NoDatabase
    }
}

/// Fail-closed watchdog resolution combining live DB reading with `%ProgramData%\Chronos\ab_state.json`.
/// - Active `ab_state.json` stays active even when the DB reads `Inactive` or `NoDatabase`.
/// - `Unreadable` -> uses last known state; no/corrupt state -> treats as active (fail-closed).
/// - `NoDatabase` -> active only if last known state is active (and Nuke not expired).
pub fn resolve_watchdog_anti_cheat_active(
    reading: &DbAntiCheatReading,
    cached: Option<&PersistedAbState>,
    now_utc: i64,
) -> bool {
    if cached.is_some_and(|state| state.is_active_at(now_utc)) {
        return true;
    }
    match reading {
        DbAntiCheatReading::Active { .. } => true,
        DbAntiCheatReading::Inactive { .. } | DbAntiCheatReading::NoDatabase => false,
        DbAntiCheatReading::Unreadable { .. } => match cached {
            Some(state) => state.is_active_at(now_utc),
            None => true,
        },
    }
}

/// Fail-closed uninstall resolution combining live DB reading with `%ProgramData%\Chronos\ab_state.json`.
pub fn resolve_uninstall_anti_cheat_state(
    reading: &DbAntiCheatReading,
    cached: Option<&PersistedAbState>,
    now_utc: i64,
) -> AntiCheatUninstallState {
    if let Some(mode) = cached.and_then(|s| s.active_mode_at(now_utc)) {
        if let DbAntiCheatReading::Active { mode: db_mode, .. } = reading {
            if db_mode == "NUKE" && mode != "NUKE" {
                return AntiCheatUninstallState::Active {
                    mode: db_mode.clone(),
                };
            }
        }
        return AntiCheatUninstallState::Active { mode };
    }
    match reading {
        DbAntiCheatReading::Active { mode, .. } => AntiCheatUninstallState::Active {
            mode: mode.clone(),
        },
        DbAntiCheatReading::Inactive { .. } | DbAntiCheatReading::NoDatabase => {
            AntiCheatUninstallState::Inactive
        }
        DbAntiCheatReading::Unreadable { reason } => AntiCheatUninstallState::Unreadable {
            reason: reason.clone(),
        },
    }
}

/// Snapshot returned by `evaluate_and_sync_guard_ab_snapshot_at` for guard `Status` IPC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardAbSnapshot {
    pub state: AntiCheatUninstallState,
    pub nuke_until_utc: Option<i64>,
    pub reapply_required: bool,
}

/// Syncs `ab_state.json` from DB reading (never turning Active off without `AbReleased`),
/// resolves the effective Anti-Burla state, and flags whether the app must reapply the
/// cached mode back into `chronos.db`.
pub fn evaluate_and_sync_guard_ab_snapshot_at(
    store_dir: &Path,
    extra_candidate_dbs: &[PathBuf],
    now_utc: i64,
) -> GuardAbSnapshot {
    let reading = read_store_db_anti_cheat_at(store_dir, extra_candidate_dbs, now_utc);
    sync_persisted_ab_state_from_reading(store_dir, &reading, now_utc);
    let cached = read_persisted_ab_state(store_dir);
    let state = resolve_uninstall_anti_cheat_state(&reading, cached.as_ref(), now_utc);
    let (nuke_until_utc, reapply_required) = match cached.as_ref() {
        Some(c) if c.is_active_at(now_utc) => {
            let needs_reapply = match &reading {
                DbAntiCheatReading::Inactive { .. } | DbAntiCheatReading::NoDatabase => true,
                DbAntiCheatReading::Active {
                    mode,
                    nuke_until_utc,
                    ..
                } => {
                    if c.mode == "NUKE" {
                        mode != "NUKE"
                            || nuke_until_utc.unwrap_or(0) < c.nuke_until_utc.unwrap_or(0)
                    } else {
                        false
                    }
                }
                DbAntiCheatReading::Unreadable { .. } => false,
            };
            (c.nuke_until_utc, needs_reapply)
        }
        _ => (
            match &reading {
                DbAntiCheatReading::Active { nuke_until_utc, .. } => *nuke_until_utc,
                _ => None,
            },
            false,
        ),
    };
    GuardAbSnapshot {
        state,
        nuke_until_utc,
        reapply_required,
    }
}

/// Evaluates whether the Windows watchdog must keep the app running, updating `ab_state.json`
/// whenever the database is successfully read (without downgrading Active to OFF).
pub fn evaluate_and_sync_watchdog_anti_cheat_at(
    store_dir: &Path,
    extra_candidate_dbs: &[PathBuf],
    now_utc: i64,
) -> bool {
    let reading = read_store_db_anti_cheat_at(store_dir, extra_candidate_dbs, now_utc);
    sync_persisted_ab_state_from_reading(store_dir, &reading, now_utc);
    let cached = read_persisted_ab_state(store_dir);
    resolve_watchdog_anti_cheat_active(&reading, cached.as_ref(), now_utc)
}

/// Reads Anti-Burla state from `store_dir` and `extra_candidate_dbs` at `now_utc` using `ab_state.json` fallback.
pub fn check_uninstall_anti_cheat_from_store_dir_at(
    store_dir: &Path,
    extra_candidate_dbs: &[PathBuf],
    now_utc: i64,
) -> AntiCheatUninstallState {
    let reading = read_store_db_anti_cheat_at(store_dir, extra_candidate_dbs, now_utc);
    let cached = read_persisted_ab_state(store_dir);
    resolve_uninstall_anti_cheat_state(&reading, cached.as_ref(), now_utc)
}

/// Reads Anti-Burla state directly from the store directory (`%ProgramData%\Chronos`) and
/// referenced database files without depending on the `chronos-guard` service running.
pub fn check_uninstall_anti_cheat_from_store_dir(store_dir: &Path) -> AntiCheatUninstallState {
    let now_utc = crate::trusted_time::system_now_secs();
    let candidate_dbs = candidate_db_paths_from_store(store_dir);
    check_uninstall_anti_cheat_from_store_dir_at(store_dir, &candidate_dbs, now_utc)
}

/// Returns `Ok(())` if uninstallation is permitted by `status`, or an `Err` message
/// (matching Linux's Anti-Burla refusal and fail-closed security policy).
pub fn validate_uninstall_allowed(status: &GuardStatusPayload) -> Result<(), String> {
    let state = if let Some(reason) = &status.anti_cheat_unreadable {
        AntiCheatUninstallState::Unreadable {
            reason: reason.clone(),
        }
    } else if let Some("unreadable") = status.anti_cheat_status.as_deref() {
        AntiCheatUninstallState::Unreadable {
            reason: status
                .anti_cheat_mode
                .clone()
                .unwrap_or_else(|| "estado ilegível".to_string()),
        }
    } else if status.anti_cheat_active {
        AntiCheatUninstallState::Active {
            mode: status
                .anti_cheat_mode
                .clone()
                .unwrap_or_else(|| "ATIVO".to_string()),
        }
    } else {
        AntiCheatUninstallState::Inactive
    };
    decide_uninstall_allowed(&state)
}

// ---------------------------------------------------------------------------
// Hosts file management (`%SystemRoot%\System32\drivers\etc\hosts`)

/// Normalizes a domain or URL pattern into a bare lowercase hostname suitable for `hosts`.
/// Rejects `localhost`, IP literals, wildcards, and malformed hostnames.
pub fn normalize_hosts_domain(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some((_, after_scheme)) = s.split_once("://") {
        s = after_scheme;
    }
    s = s.split(['/', '?', '#', ':']).next().unwrap_or("");
    let s = s
        .trim()
        .trim_start_matches("*.")
        .trim_matches('.')
        .to_ascii_lowercase();
    if s.is_empty() || s.len() > 253 || !s.contains('.') {
        return None;
    }
    if matches!(
        s.as_str(),
        "localhost" | "localhost.localdomain" | "local" | "broadcasthost"
    ) {
        return None;
    }
    let labels: Vec<&str> = s.split('.').collect();
    if labels.iter().any(|l| {
        l.is_empty()
            || l.len() > 63
            || l.starts_with('-')
            || l.ends_with('-')
            || !l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    }) {
        return None;
    }
    // Reject IPv4 literals (all labels numeric).
    if labels.iter().all(|l| l.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    Some(s)
}

/// Expands a list of raw domain patterns into a sorted, deduplicated list of hostnames,
/// automatically pairing root domains with their `www.` subdomain.
pub fn expand_hosts_domains(domains: &[String]) -> Vec<String> {
    let mut set = BTreeSet::new();
    for raw in domains {
        let Some(host) = normalize_hosts_domain(raw) else {
            continue;
        };
        if let Some(bare) = host.strip_prefix("www.") {
            if normalize_hosts_domain(bare).is_some() {
                set.insert(bare.to_string());
            }
            set.insert(host);
        } else {
            let www = format!("www.{host}");
            set.insert(host);
            set.insert(www);
        }
    }
    set.into_iter().collect()
}

/// Builds the Chronos hosts block (using `eol`, e.g. `"\r\n"` on Windows) for `domains`.
/// Returns an empty string when no valid domains remain after normalization.
pub fn build_hosts_block_with_eol(domains: &[String], eol: &str) -> String {
    let expanded = expand_hosts_domains(domains);
    if expanded.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    out.push_str(HOSTS_BEGIN_MARKER);
    out.push_str(eol);
    for host in &expanded {
        out.push_str("0.0.0.0 ");
        out.push_str(host);
        out.push_str(eol);
        out.push_str(":: ");
        out.push_str(host);
        out.push_str(eol);
    }
    out.push_str(HOSTS_END_MARKER);
    out.push_str(eol);
    out
}

pub fn build_hosts_block(domains: &[String]) -> String {
    build_hosts_block_with_eol(domains, "\r\n")
}

fn detect_eol(content: &str) -> &'static str {
    if content.contains("\r\n") {
        "\r\n"
    } else if cfg!(target_os = "windows") {
        "\r\n"
    } else {
        "\n"
    }
}

/// Strips any existing Chronos `BEGIN`..`END` block from `existing_content`.
pub fn remove_hosts_block(existing_content: &str) -> String {
    let eol = detect_eol(existing_content);
    let mut kept: Vec<&str> = Vec::new();
    let mut inside_block = false;
    for raw_line in existing_content.lines() {
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim();
        if trimmed == HOSTS_BEGIN_MARKER {
            inside_block = true;
            continue;
        }
        if trimmed == HOSTS_END_MARKER {
            inside_block = false;
            continue;
        }
        if !inside_block {
            kept.push(line);
        }
    }
    while kept.last().is_some_and(|l| l.trim().is_empty()) {
        kept.pop();
    }
    if kept.is_empty() {
        return String::new();
    }
    let mut out = kept.join(eol);
    out.push_str(eol);
    out
}

/// Applies (or removes, if `domains` has no valid entries) the Chronos hosts block on top
/// of `existing_content`, preserving all unrelated entries and line endings.
pub fn apply_hosts_block(existing_content: &str, domains: &[String]) -> String {
    let eol = detect_eol(existing_content);
    let base = remove_hosts_block(existing_content);
    let block = build_hosts_block_with_eol(domains, eol);
    if block.is_empty() {
        return base;
    }
    if base.is_empty() {
        return block;
    }
    format!("{base}{eol}{block}")
}

/// Parses the unique hostnames currently blocked inside the Chronos block of `content`.
pub fn parse_hosts_block_domains(content: &str) -> Vec<String> {
    let mut set = BTreeSet::new();
    let mut inside_block = false;
    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if trimmed == HOSTS_BEGIN_MARKER {
            inside_block = true;
            continue;
        }
        if trimmed == HOSTS_END_MARKER {
            break;
        }
        if !inside_block || trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(ip) = parts.next() else { continue };
        if ip != "0.0.0.0" && ip != "127.0.0.1" && ip != "::" && ip != "::1" {
            continue;
        }
        for host in parts {
            if host.starts_with('#') {
                break;
            }
            if let Some(norm) = normalize_hosts_domain(host) {
                set.insert(norm);
            }
        }
    }
    set.into_iter().collect()
}

pub fn windows_hosts_path() -> PathBuf {
    if let Some(override_path) = std::env::var_os("CHRONOS_WIN_HOSTS_PATH") {
        if !override_path.is_empty() {
            return PathBuf::from(override_path);
        }
    }
    let sys_root = std::env::var("SystemRoot")
        .or_else(|_| std::env::var("WINDIR"))
        .unwrap_or_else(|_| r"C:\Windows".to_string());
    PathBuf::from(sys_root)
        .join("System32")
        .join("drivers")
        .join("etc")
        .join("hosts")
}

pub fn windows_program_data_dir() -> PathBuf {
    if let Some(override_dir) = std::env::var_os("CHRONOS_PROGRAM_DATA_DIR") {
        if !override_dir.is_empty() {
            return PathBuf::from(override_dir);
        }
    }
    let base = std::env::var("ProgramData")
        .or_else(|_| std::env::var("ALLUSERSPROFILE"))
        .unwrap_or_else(|_| r"C:\ProgramData".to_string());
    PathBuf::from(base).join("Chronos")
}

/// Applies the Chronos hosts block to `hosts_path` on disk. Returns the number of
/// expanded hostnames active after the update.
pub fn write_hosts_file_at(hosts_path: &Path, domains: &[String]) -> Result<usize, String> {
    let existing = if hosts_path.exists() {
        std::fs::read_to_string(hosts_path)
            .map_err(|e| format!("failed reading {}: {e}", hosts_path.display()))?
    } else {
        String::new()
    };
    let next = apply_hosts_block(&existing, domains);
    if next != existing {
        if let Some(parent) = hosts_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("failed creating {}: {e}", parent.display()))?;
        }
        std::fs::write(hosts_path, next.as_bytes())
            .map_err(|e| format!("failed writing {}: {e}", hosts_path.display()))?;
    }
    Ok(parse_hosts_block_domains(&next).len())
}

pub fn flush_windows_dns() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let out = std::process::Command::new("ipconfig.exe")
            .arg("/flushdns")
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("ipconfig /flushdns failed to spawn: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "ipconfig /flushdns exited with {}: {}",
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Firefox Enterprise `policies.json` & signed XPI on Windows

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirefoxPolicyConfig {
    pub addon_id: String,
    pub xpi_install_url: Option<String>,
    pub disable_private_browsing: bool,
    pub doh_provider_url: Option<String>,
    pub ca_cert_path: Option<String>,
    pub pac_file_url: Option<String>,
}

impl Default for FirefoxPolicyConfig {
    fn default() -> Self {
        Self {
            addon_id: FIREFOX_ADDON_ID.to_string(),
            xpi_install_url: None,
            disable_private_browsing: true,
            doh_provider_url: None,
            ca_cert_path: None,
            pac_file_url: None,
        }
    }
}

/// Converts a Windows (`C:\ProgramData\Chronos\chronos.xpi`) or Unix (`/tmp/chronos.xpi`)
/// filesystem path into a standard `file:///` URL accepted by Firefox Enterprise Policies,
/// percent-encoding spaces, accents, and non-unreserved bytes while preserving `/` and
/// the Windows drive colon (`C:`).
pub fn windows_path_to_file_url(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.starts_with("file://") || trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return trimmed.to_string();
    }
    let normalized = trimmed.replace('\\', "/");
    let without_leading = normalized.trim_start_matches('/');
    let mut encoded = String::with_capacity(without_leading.len() + 16);
    let bytes = without_leading.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        let is_drive_colon = i == 1
            && b == b':'
            && bytes[0].is_ascii_alphabetic()
            && (bytes.get(2).is_none() || bytes.get(2) == Some(&b'/'));
        let is_unreserved = matches!(
            b,
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/'
        );
        if is_unreserved || is_drive_colon {
            encoded.push(b as char);
        } else {
            use std::fmt::Write;
            let _ = write!(&mut encoded, "%{b:02X}");
        }
    }
    format!("file:///{encoded}")
}

/// Verifies that `bytes` is a ZIP archive containing `META-INF/mozilla.rsa`
/// (Mozilla's add-on signature required by Firefox Release on Windows).
pub fn xpi_bytes_have_mozilla_signature(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
        && bytes
            .windows(b"META-INF/mozilla.rsa".len())
            .any(|w| w == b"META-INF/mozilla.rsa")
}

pub fn xpi_file_has_mozilla_signature(path: &Path) -> bool {
    std::fs::read(path)
        .map(|b| xpi_bytes_have_mozilla_signature(&b))
        .unwrap_or(false)
}

/// Returns the first 12 lowercase hex characters of the SHA-256 digest of `bytes`.
/// Firefox only reinstalls a policy add-on when `install_url` changes, so staging
/// `chronos-<hash>.xpi` ensures updates take effect immediately.
pub fn xpi_content_hash_prefix(bytes: &[u8]) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, bytes);
    let mut hex = String::with_capacity(12);
    for &b in digest.as_ref().iter().take(6) {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

/// Verifies that `xpi_source` is Mozilla-signed and copies it into
/// `<store_dir>/chronos-<hash>.xpi`, removing older `chronos-*.xpi` copies.
pub fn stage_versioned_xpi(xpi_source: &Path, store_dir: &Path) -> Result<PathBuf, String> {
    let bytes = std::fs::read(xpi_source)
        .map_err(|e| format!("failed reading XPI {}: {e}", xpi_source.display()))?;
    if !xpi_bytes_have_mozilla_signature(&bytes) {
        return Err(format!(
            "XPI {} is not signed by Mozilla (missing META-INF/mozilla.rsa)",
            xpi_source.display()
        ));
    }
    std::fs::create_dir_all(store_dir)
        .map_err(|e| format!("failed creating store dir {}: {e}", store_dir.display()))?;
    let hash = xpi_content_hash_prefix(&bytes);
    let file_name = format!("chronos-{hash}.xpi");
    let target = store_dir.join(&file_name);
    if !target.is_file() {
        let tmp = store_dir.join(format!(".{file_name}.tmp"));
        std::fs::write(&tmp, &bytes)
            .map_err(|e| format!("failed writing staged XPI {}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &target)
            .map_err(|e| format!("failed renaming staged XPI {}: {e}", target.display()))?;
    }
    if let Ok(entries) = std::fs::read_dir(store_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with("chronos-") && name.ends_with(".xpi") && name != file_name {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    Ok(target)
}

/// Builds the JSON object for `<Firefox Install Dir>\distribution\policies.json`.
pub fn build_firefox_policies_value(cfg: &FirefoxPolicyConfig) -> serde_json::Value {
    let mut policies = serde_json::Map::new();

    if let Some(raw_url) = cfg.xpi_install_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let install_url = windows_path_to_file_url(raw_url);
        let addon_id = if cfg.addon_id.trim().is_empty() {
            FIREFOX_ADDON_ID
        } else {
            cfg.addon_id.trim()
        };
        let mut ext_settings = serde_json::Map::new();
        ext_settings.insert(
            addon_id.to_string(),
            serde_json::json!({
                "installation_mode": "force_installed",
                "install_url": install_url,
                "private_browsing": true
            }),
        );
        policies.insert(
            "ExtensionSettings".to_string(),
            serde_json::Value::Object(ext_settings),
        );
    }

    if cfg.disable_private_browsing {
        policies.insert(
            "DisablePrivateBrowsing".to_string(),
            serde_json::Value::Bool(true),
        );
    }

    if let Some(doh) = cfg.doh_provider_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        policies.insert(
            "DNSOverHTTPS".to_string(),
            serde_json::json!({
                "Enabled": true,
                "ProviderURL": doh,
                "Fallback": false,
                "Locked": true
            }),
        );
    }

    if let Some(ca_cert) = cfg.ca_cert_path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        policies.insert(
            "Certificates".to_string(),
            serde_json::json!({
                "ImportEnterpriseRoots": true,
                "Install": [ca_cert]
            }),
        );
        if let Some(pac) = cfg.pac_file_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            policies.insert(
                "Proxy".to_string(),
                serde_json::json!({
                    "Mode": "autoConfig",
                    "AutoConfigURL": windows_path_to_file_url(pac),
                    "Locked": true
                }),
            );
        }
        policies.insert(
            "Preferences".to_string(),
            serde_json::json!({
                "network.http.http3.enabled": {
                    "Value": false,
                    "Status": "locked"
                },
                "extensions.update.requireBuiltInCerts": {
                    "Value": false,
                    "Status": "locked"
                },
                "extensions.install.requireBuiltInCerts": {
                    "Value": false,
                    "Status": "locked"
                }
            }),
        );
    }

    serde_json::json!({
        "policies": serde_json::Value::Object(policies)
    })
}

pub fn render_firefox_policies_json(cfg: &FirefoxPolicyConfig) -> String {
    let val = build_firefox_policies_value(cfg);
    let mut pretty = serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{\"policies\":{}}".to_string());
    pretty.push('\n');
    pretty
}

/// Checks whether a `policies.json` file was generated by Chronos.
pub fn is_chronos_firefox_policy(content: &str) -> bool {
    content.contains(FIREFOX_ADDON_ID)
        || content.contains("chronos_blocker@chronos.local")
        || content.contains("DisablePrivateBrowsing")
}

pub fn firefox_policy_path_for_install_dir(install_dir: &Path) -> PathBuf {
    install_dir.join("distribution").join("policies.json")
}

/// Discovers installed Firefox-family directories on Windows under `%ProgramFiles%`,
/// `%ProgramFiles(x86)%`, and `%LOCALAPPDATA%`.
pub fn default_windows_firefox_install_dirs() -> Vec<PathBuf> {
    let pf = std::env::var("ProgramFiles")
        .or_else(|_| std::env::var("PROGRAMFILES"))
        .unwrap_or_else(|_| r"C:\Program Files".to_string());
    let pf86 = std::env::var("ProgramFiles(x86)")
        .or_else(|_| std::env::var("PROGRAMFILES(X86)"))
        .unwrap_or_else(|_| r"C:\Program Files (x86)".to_string());
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();

    let rels = [
        ("Mozilla Firefox", "firefox.exe"),
        ("LibreWolf", "librewolf.exe"),
        ("Zen Browser", "zen.exe"),
        ("Ablaze Floorp", "floorp.exe"),
        ("Waterfox", "waterfox.exe"),
    ];
    let mut bases = vec![PathBuf::from(pf), PathBuf::from(pf86)];
    if !local.trim().is_empty() {
        bases.push(PathBuf::from(local));
    }

    let mut out = Vec::new();
    for base in bases {
        for (folder, exe) in rels {
            let dir = base.join(folder);
            if dir.join(exe).is_file() && !out.contains(&dir) {
                out.push(dir);
            }
        }
    }
    out
}

/// Writes `<install_dir>/distribution/policies.json` for every directory in `install_dirs`
/// that exists on disk. Returns the list of `policies.json` paths written.
pub fn apply_firefox_policies_to_dirs(
    install_dirs: &[PathBuf],
    cfg: &FirefoxPolicyConfig,
) -> Result<Vec<PathBuf>, String> {
    let rendered = render_firefox_policies_json(cfg);
    let mut applied = Vec::new();
    for dir in install_dirs {
        if !dir.is_dir() {
            continue;
        }
        let policy_path = firefox_policy_path_for_install_dir(dir);
        if let Some(parent) = policy_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("failed creating {}: {e}", parent.display()))?;
        }
        let unchanged = std::fs::read_to_string(&policy_path)
            .map(|cur| cur == rendered)
            .unwrap_or(false);
        if !unchanged {
            std::fs::write(&policy_path, rendered.as_bytes())
                .map_err(|e| format!("failed writing {}: {e}", policy_path.display()))?;
        }
        applied.push(policy_path);
    }
    Ok(applied)
}

/// Removes Chronos-managed `<install_dir>/distribution/policies.json` files.
pub fn remove_firefox_policies_from_dirs(install_dirs: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let mut removed = Vec::new();
    for dir in install_dirs {
        let policy_path = firefox_policy_path_for_install_dir(dir);
        if !policy_path.is_file() {
            continue;
        }
        let content = std::fs::read_to_string(&policy_path).unwrap_or_default();
        if is_chronos_firefox_policy(&content) {
            std::fs::remove_file(&policy_path)
                .map_err(|e| format!("failed removing {}: {e}", policy_path.display()))?;
            removed.push(policy_path);
        }
    }
    Ok(removed)
}

pub const PRIVATE_CONF_FILE_NAME: &str = "private.conf";
pub const GUEST_CONF_FILE_NAME: &str = "guest.conf";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowserPolicyOp {
    SetDword {
        subkey: &'static str,
        value_name: &'static str,
        value: u32,
    },
    DeleteValue {
        subkey: &'static str,
        value_name: &'static str,
    },
}

/// Pure builder returning the HKLM policy registry operations for incognito/InPrivate
/// across Edge, Chrome, and Brave.
pub fn build_incognito_policy_ops(block: bool) -> Vec<BrowserPolicyOp> {
    const TARGETS: [(&str, &str); 3] = [
        (super::admin_contract::EDGE_POLICY_SUBKEY, "InPrivateModeAvailability"),
        (super::admin_contract::CHROME_POLICY_SUBKEY, "IncognitoModeAvailability"),
        (super::admin_contract::BRAVE_POLICY_SUBKEY, "IncognitoModeAvailability"),
    ];
    TARGETS
        .into_iter()
        .map(|(subkey, value_name)| {
            if block {
                BrowserPolicyOp::SetDword {
                    subkey,
                    value_name,
                    value: 1,
                }
            } else {
                BrowserPolicyOp::DeleteValue { subkey, value_name }
            }
        })
        .collect()
}

/// Pure builder returning the HKLM policy registry operations for guest mode and
/// adding new profiles across Edge, Chrome, and Brave.
pub fn build_guest_policy_ops(block: bool) -> Vec<BrowserPolicyOp> {
    const SUBKEYS: [&str; 3] = [
        super::admin_contract::EDGE_POLICY_SUBKEY,
        super::admin_contract::CHROME_POLICY_SUBKEY,
        super::admin_contract::BRAVE_POLICY_SUBKEY,
    ];
    const VALUES: [&str; 2] = ["BrowserGuestModeEnabled", "BrowserAddPersonEnabled"];
    let mut ops = Vec::with_capacity(SUBKEYS.len() * VALUES.len());
    for subkey in SUBKEYS {
        for value_name in VALUES {
            if block {
                ops.push(BrowserPolicyOp::SetDword {
                    subkey,
                    value_name,
                    value: 0,
                });
            } else {
                ops.push(BrowserPolicyOp::DeleteValue { subkey, value_name });
            }
        }
    }
    ops
}

/// Pure builder returning the combined Chromium HKLM policy operations for
/// `incognito` and `guest` across Edge, Chrome, and Brave.
pub fn build_chromium_browser_policy_ops(
    block_incognito: bool,
    block_guest: bool,
) -> Vec<BrowserPolicyOp> {
    let mut ops = build_incognito_policy_ops(block_incognito);
    ops.extend(build_guest_policy_ops(block_guest));
    ops
}

fn read_flag_conf(path: &Path, key: &str) -> bool {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return true;
    };
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(val) = trimmed.strip_prefix(key).and_then(|s| s.strip_prefix('=')) {
            return val.trim() != "0";
        }
    }
    true
}

fn write_flag_conf(path: &Path, key: &str, blocked: bool) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("failed creating {}: {e}", parent.display()))?;
    }
    let content = format!("{key}={}\n", if blocked { 1 } else { 0 });
    if std::fs::read_to_string(path).ok().as_deref() == Some(content.as_str()) {
        return Ok(());
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, content.as_bytes())
        .map_err(|e| format!("failed writing {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path)
        .map_err(|e| format!("failed renaming {}: {e}", path.display()))
}

pub fn read_private_block_conf(store_dir: &Path) -> bool {
    read_flag_conf(&store_dir.join(PRIVATE_CONF_FILE_NAME), "BLOCK_PRIVATE")
}

pub fn read_guest_block_conf(store_dir: &Path) -> bool {
    read_flag_conf(&store_dir.join(GUEST_CONF_FILE_NAME), "BLOCK_GUEST")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FirefoxPolicyFileAction {
    Unchanged,
    Write(String),
    RemoveFile,
}

/// Pure merger for Firefox `distribution/policies.json`: adds or removes
/// `policies.DisablePrivateBrowsing` without dropping any other existing keys.
pub fn merge_firefox_disable_private_browsing_json(
    existing_json: Option<&str>,
    disable_private_browsing: bool,
) -> Result<FirefoxPolicyFileAction, String> {
    let existing_trimmed = existing_json.map(str::trim).filter(|s| !s.is_empty());
    if !disable_private_browsing {
        let Some(raw) = existing_trimmed else {
            return Ok(FirefoxPolicyFileAction::Unchanged);
        };
        let mut root: serde_json::Value = serde_json::from_str(raw)
            .map_err(|e| format!("invalid Firefox policies.json: {e}"))?;
        let Some(root_obj) = root.as_object_mut() else {
            return Ok(FirefoxPolicyFileAction::Unchanged);
        };
        let Some(policies_obj) = root_obj.get_mut("policies").and_then(|v| v.as_object_mut())
        else {
            return Ok(FirefoxPolicyFileAction::Unchanged);
        };
        if policies_obj.remove("DisablePrivateBrowsing").is_none() {
            return Ok(FirefoxPolicyFileAction::Unchanged);
        }
        if policies_obj.is_empty() && root_obj.len() == 1 {
            return Ok(FirefoxPolicyFileAction::RemoveFile);
        }
        let mut pretty = serde_json::to_string_pretty(&root)
            .map_err(|e| format!("failed serializing Firefox policies.json: {e}"))?;
        pretty.push('\n');
        return Ok(FirefoxPolicyFileAction::Write(pretty));
    }

    let mut root: serde_json::Value = match existing_trimmed {
        None => serde_json::json!({ "policies": {} }),
        Some(raw) => serde_json::from_str(raw)
            .map_err(|e| format!("invalid Firefox policies.json: {e}"))?,
    };
    let root_obj = root
        .as_object_mut()
        .ok_or_else(|| "Firefox policies.json root must be a JSON object".to_string())?;
    if !root_obj.contains_key("policies") {
        root_obj.insert("policies".to_string(), serde_json::json!({}));
    }
    let policies_obj = root_obj
        .get_mut("policies")
        .and_then(|v| v.as_object_mut())
        .ok_or_else(|| "Firefox policies.json 'policies' must be a JSON object".to_string())?;

    if policies_obj.get("DisablePrivateBrowsing") == Some(&serde_json::Value::Bool(true)) {
        return Ok(FirefoxPolicyFileAction::Unchanged);
    }
    policies_obj.insert(
        "DisablePrivateBrowsing".to_string(),
        serde_json::Value::Bool(true),
    );
    let mut pretty = serde_json::to_string_pretty(&root)
        .map_err(|e| format!("failed serializing Firefox policies.json: {e}"))?;
    pretty.push('\n');
    Ok(FirefoxPolicyFileAction::Write(pretty))
}

/// Applies or removes `DisablePrivateBrowsing` in `<install_dir>/distribution/policies.json`
/// while preserving any other existing policy keys.
pub fn apply_firefox_private_browsing_to_dirs(
    install_dirs: &[PathBuf],
    disable_private_browsing: bool,
) -> Result<usize, String> {
    let mut changed = 0usize;
    for dir in install_dirs {
        if !dir.is_dir() {
            continue;
        }
        let policy_path = firefox_policy_path_for_install_dir(dir);
        let existing = if policy_path.is_file() {
            Some(
                std::fs::read_to_string(&policy_path)
                    .map_err(|e| format!("failed reading {}: {e}", policy_path.display()))?,
            )
        } else {
            None
        };
        match merge_firefox_disable_private_browsing_json(
            existing.as_deref(),
            disable_private_browsing,
        )? {
            FirefoxPolicyFileAction::Unchanged => {}
            FirefoxPolicyFileAction::Write(rendered) => {
                if let Some(parent) = policy_path.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| format!("failed creating {}: {e}", parent.display()))?;
                }
                std::fs::write(&policy_path, rendered.as_bytes())
                    .map_err(|e| format!("failed writing {}: {e}", policy_path.display()))?;
                changed += 1;
            }
            FirefoxPolicyFileAction::RemoveFile => {
                std::fs::remove_file(&policy_path)
                    .map_err(|e| format!("failed removing {}: {e}", policy_path.display()))?;
                changed += 1;
            }
        }
    }
    Ok(changed)
}

fn apply_chromium_policy_ops(
    sys: &dyn super::admin_contract::WinAdminSystem,
    ops: &[BrowserPolicyOp],
) -> Result<usize, String> {
    let mut changed = 0usize;
    for op in ops {
        match *op {
            BrowserPolicyOp::SetDword {
                subkey,
                value_name,
                value,
            } => {
                if sys.reg_get_dword(subkey, value_name)? != Some(value) {
                    sys.reg_set_dword(subkey, value_name, value)?;
                    changed += 1;
                }
            }
            BrowserPolicyOp::DeleteValue { subkey, value_name } => {
                if sys.reg_get_dword(subkey, value_name)?.is_some() {
                    sys.reg_delete_value(subkey, value_name)?;
                    changed += 1;
                }
            }
        }
    }
    Ok(changed)
}

fn check_anti_cheat_inactive_for_privacy_unlock(env: &dyn GuardEnv) -> Result<(), String> {
    let now_utc = crate::trusted_time::system_now_secs();
    let snap = evaluate_and_sync_guard_ab_snapshot_at(
        &env.store_dir(),
        &env.anti_cheat_candidate_dbs(),
        now_utc,
    );
    decide_uninstall_allowed(&snap.state)?;
    let (env_active, env_mode) = env.anti_cheat_status();
    if env_active {
        decide_uninstall_allowed(&AntiCheatUninstallState::Active {
            mode: env_mode.unwrap_or_else(|| "ATIVO".to_string()),
        })?;
    }
    Ok(())
}

/// Re-applies deleted/tampered browser privacy policies (incognito/InPrivate, guest mode,
/// Firefox `DisablePrivateBrowsing`) when Anti-Burla is active and the saved guard config
/// has the corresponding block enabled (`1`). Does nothing when Anti-Burla is inactive or
/// the saved config is `0`.
pub fn reconcile_browser_privacy_policies_with(
    anti_cheat_active: bool,
    env: &dyn GuardEnv,
) -> Result<usize, String> {
    if !anti_cheat_active {
        return Ok(0);
    }
    let store_dir = env.store_dir();
    let block_incognito = read_private_block_conf(&store_dir);
    let block_guest = read_guest_block_conf(&store_dir);

    let mut repaired = 0usize;
    if let Some(sys) = env.admin_system() {
        if block_incognito {
            repaired += apply_chromium_policy_ops(sys, &build_incognito_policy_ops(true))?;
        }
        if block_guest {
            repaired += apply_chromium_policy_ops(sys, &build_guest_policy_ops(true))?;
        }
    }
    if block_incognito {
        repaired += apply_firefox_private_browsing_to_dirs(&env.default_firefox_dirs(), true)?;
    }
    Ok(repaired)
}

// ---------------------------------------------------------------------------
// Process verification & service request execution environment (mockable on Linux)

/// Target process metadata inspected by `chronos-guard` before allowing `kill_process`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardProcessInfo {
    pub pid: u32,
    pub exe_path: PathBuf,
    pub user_sid: Option<String>,
    pub session_id: u32,
    pub is_critical_or_protected: bool,
}

const PROTECTED_SYSTEM_EXES: &[&str] = &[
    "system",
    "idle",
    "registry",
    "memcompression",
    "smss",
    "csrss",
    "wininit",
    "services",
    "lsass",
    "lsm",
    "lsaiso",
    "svchost",
    "winlogon",
    "logonui",
    "userinit",
    "dwm",
    "fontdrvhost",
    "sihost",
    "taskhostw",
    "explorer",
    "ctfmon",
    "conhost",
    "dllhost",
    "rundll32",
    "msiexec",
    "spoolsv",
    "searchindexer",
    "audiodg",
    "wudfhost",
    "werfault",
    "vssvc",
    "wmiprvse",
    "msmpeng",
    "nissrv",
    "securityhealthservice",
    "securityhealthsystray",
    "securityhealthhost",
    "mpcmdrun",
    "mpdefendercoreservice",
    "smartscreen",
    "sgrmbroker",
    "uhssvc",
    "chronos",
    "chronos_app",
    "chronos_guard_win",
    "chronos-guard",
    "chronos_proxy",
    "chronos_vault",
];

/// Returns `true` if `exe_name` or `exe_path` belongs to a critical Windows system binary,
/// Windows Defender / security service, `%SystemRoot%\System32`/`SysWOW64`/`WinSxS`, or Chronos itself.
pub fn is_protected_system_process(exe_name: &str, exe_path: Option<&str>) -> bool {
    let base = super::basename_from_windows_path(exe_name).to_ascii_lowercase();
    let stem = base.strip_suffix(".exe").unwrap_or(&base);
    if stem.is_empty()
        || crate::self_guard::is_chronos_app_target(exe_name)
        || PROTECTED_SYSTEM_EXES.contains(&stem)
    {
        return true;
    }
    if let Some(raw_path) = exe_path {
        let p_base = super::basename_from_windows_path(raw_path).to_ascii_lowercase();
        let p_stem = p_base.strip_suffix(".exe").unwrap_or(&p_base);
        if crate::self_guard::is_chronos_app_target(raw_path)
            || PROTECTED_SYSTEM_EXES.contains(&p_stem)
        {
            return true;
        }
        let norm = raw_path.replace('/', "\\").to_ascii_lowercase();
        if norm.contains(r"\windows\system32\")
            || norm.contains(r"\windows\syswow64\")
            || norm.contains(r"\windows\winsxs\")
            || norm.contains(r"\windows defender\")
            || norm.contains(r"\microsoft\windows defender\")
        {
            return true;
        }
    }
    false
}

/// Extracts non-whitelisted app patterns from rules that are currently active and blocked.
pub fn extract_blocked_app_patterns(
    rules: &[crate::engine::SiteStatusItem],
    wl_groups: &[crate::db::WhitelistGroupItem],
) -> Vec<String> {
    let mut out = BTreeSet::new();
    let mut push_pat = |s: &str| {
        let t = s.trim();
        if t.len() >= 2
            && !crate::self_guard::is_chronos_target(t)
            && !crate::db::is_item_in_whitelist_groups(wl_groups, t)
        {
            out.insert(t.to_ascii_lowercase());
        }
    };

    for r in rules.iter().filter(|r| r.is_blocked) {
        if crate::db::is_item_in_whitelist_groups(wl_groups, &r.entity_id) {
            continue;
        }
        match r.target_type.as_str() {
            "GROUP" => {
                let (apps, _sites) = crate::engine::parse_group_pattern_rich(&r.pattern);
                for app in apps {
                    if crate::db::is_item_in_whitelist_groups(wl_groups, &app.name)
                        || crate::db::is_item_in_whitelist_groups(wl_groups, &app.exec)
                    {
                        continue;
                    }
                    push_pat(&app.exec);
                    push_pat(&app.name);
                }
            }
            "APP" if r.entity_id != "youtube"
                && !crate::self_guard::is_chronos_target(&r.entity_id) =>
            {
                if crate::db::is_item_in_whitelist_groups(wl_groups, &r.display_name)
                    || (!r.pattern.trim().is_empty()
                        && crate::db::is_item_in_whitelist_groups(wl_groups, r.pattern.trim()))
                {
                    continue;
                }
                if r.pattern.trim().is_empty() {
                    push_pat(&r.entity_id);
                } else {
                    for part in r.pattern.split(',') {
                        push_pat(part);
                    }
                }
                push_pat(&r.display_name);
            }
            _ => {}
        }
    }
    out.into_iter().collect()
}

/// Checks whether a target executable matches at least one active blocking rule pattern.
pub fn executable_matches_blocked_rules(
    exe_name: &str,
    exe_path: Option<&str>,
    active_patterns: &[String],
) -> bool {
    if active_patterns.is_empty() || is_protected_system_process(exe_name, exe_path) {
        return false;
    }
    let name_base = super::basename_from_windows_path(exe_name).to_ascii_lowercase();
    let name_stem = name_base.strip_suffix(".exe").unwrap_or(&name_base);
    if name_stem.is_empty() {
        return false;
    }
    for raw_pat in active_patterns {
        let pat = raw_pat.trim().to_ascii_lowercase();
        if pat.len() < 2 {
            continue;
        }
        if super::process_matches_pattern(&name_base, exe_path, &pat) {
            return true;
        }
        let pat_base = super::basename_from_windows_path(&pat);
        let pat_stem = pat_base.strip_suffix(".exe").unwrap_or(pat_base);
        if pat_stem.len() >= 2 && name_stem == pat_stem {
            return true;
        }
    }
    false
}

/// Validates that the service has a valid owner SID and returns the pipe SDDL descriptor.
pub fn ensure_pipe_sddl_for_env(env: &dyn GuardEnv) -> Result<String, String> {
    build_pipe_sddl(env.owner_sid().as_deref())
}

/// Enforces all S2 security invariants before allowing `chronos-guard` (`LocalSystem`) to
/// terminate `pid`:
/// 1. Never PIDs `<= 4` or the service's own PID.
/// 2. Service must have a valid `owner_sid` configured.
/// 3. Target process must belong to the owner user SID and run in the owner's interactive
///    session (never Session 0 or another user's session).
/// 4. Target process must not be critical/protected or a Windows system/security executable.
/// 5. Target executable must match an active blocking rule verified by the service.
pub fn validate_and_kill_process(pid: u32, env: &dyn GuardEnv) -> Result<(), String> {
    if pid <= 4 || pid == std::process::id() {
        return Err(format!("refusing to kill protected PID {pid}"));
    }
    let Some(owner_sid) = env.owner_sid().filter(|s| is_valid_windows_sid(s)) else {
        return Err("refusing to kill process: missing or invalid owner SID".to_string());
    };
    let proc_info = env.inspect_process(pid)?;
    if proc_info.is_critical_or_protected {
        return Err(format!("refusing to kill critical/protected process PID {pid}"));
    }
    let exe_str = proc_info.exe_path.to_string_lossy();
    let exe_name = super::basename_from_windows_path(&exe_str);
    if exe_name.is_empty() {
        return Err(format!("refusing to kill PID {pid}: empty executable name"));
    }
    if is_protected_system_process(exe_name, Some(&exe_str)) {
        return Err(format!(
            "refusing to kill protected system process '{}' (PID {pid})",
            exe_name
        ));
    }
    if proc_info.session_id == 0 {
        return Err(format!(
            "refusing to kill session 0 service/system process '{}' (PID {pid})",
            exe_name
        ));
    }
    if let Some(expected_session) = env.owner_session_id() {
        if expected_session == 0 || proc_info.session_id != expected_session {
            return Err(format!(
                "refusing to kill PID {pid}: session {} does not match owner session {expected_session}",
                proc_info.session_id
            ));
        }
    }
    let Some(proc_sid) = proc_info.user_sid.as_deref() else {
        return Err(format!(
            "refusing to kill PID {pid}: could not determine process owner SID"
        ));
    };
    if !proc_sid.trim().eq_ignore_ascii_case(owner_sid.trim()) {
        return Err(format!(
            "refusing to kill PID {pid}: process SID {proc_sid} does not belong to owner SID {owner_sid}"
        ));
    }
    let active_patterns = env.active_blocked_app_patterns();
    if !executable_matches_blocked_rules(exe_name, Some(&exe_str), &active_patterns) {
        return Err(format!(
            "refusing to kill '{}' (PID {pid}): executable does not match any active blocking rule",
            exe_name
        ));
    }
    env.kill_process(pid)
}

pub trait GuardEnv {
    fn hosts_path(&self) -> PathBuf;
    fn store_dir(&self) -> PathBuf;
    fn default_firefox_dirs(&self) -> Vec<PathBuf>;
    fn flush_dns(&self) -> Result<(), String>;
    fn inspect_process(&self, pid: u32) -> Result<GuardProcessInfo, String>;
    fn active_blocked_app_patterns(&self) -> Vec<String>;
    fn kill_process(&self, pid: u32) -> Result<(), String>;
    fn owner_sid(&self) -> Option<String>;
    fn owner_session_id(&self) -> Option<u32> {
        None
    }
    fn anti_cheat_status(&self) -> (bool, Option<String>) {
        (false, None)
    }
    fn anti_cheat_candidate_dbs(&self) -> Vec<PathBuf> {
        Vec::new()
    }
    fn admin_system(&self) -> Option<&dyn super::admin_contract::WinAdminSystem> {
        None
    }
    fn read_safeboot_default(&self, _subkey: &str) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn write_safeboot_default(&self, _subkey: &str, _value: &str) -> Result<(), String> {
        Err(crate::platform::UNSUPPORTED_MSG.to_string())
    }
    fn delete_safeboot_key(&self, _subkey: &str) -> Result<(), String> {
        Err(crate::platform::UNSUPPORTED_MSG.to_string())
    }
    fn run_sc(&self, _args: &[String]) -> Result<(), String> {
        Err(crate::platform::UNSUPPORTED_MSG.to_string())
    }
    fn cleanboot_metric(&self) -> i32 {
        0
    }
    fn boot_id(&self) -> String {
        String::new()
    }
    fn log_tamper_event(&self, _now_utc: i64, _kind: &str, _detail: &str) -> bool {
        false
    }
}

#[cfg(test)]
static USERS_ROOT_OVERRIDE: parking_lot::Mutex<Option<PathBuf>> = parking_lot::Mutex::new(None);
#[cfg(test)]
static USER_PROFILE_OVERRIDE: parking_lot::Mutex<Option<Option<PathBuf>>> =
    parking_lot::Mutex::new(None);
#[cfg(test)]
static LOCAL_APP_DATA_OVERRIDE: parking_lot::Mutex<Option<Option<PathBuf>>> =
    parking_lot::Mutex::new(None);

#[cfg(test)]
pub(crate) struct DbRootsGuard {
    prev_users_root: Option<PathBuf>,
    prev_user_profile: Option<Option<PathBuf>>,
    prev_local_app_data: Option<Option<PathBuf>>,
}

#[cfg(test)]
impl DbRootsGuard {
    pub(crate) fn isolated_empty(users_dir: &Path) -> Self {
        let prev_users_root = USERS_ROOT_OVERRIDE.lock().replace(users_dir.to_path_buf());
        let prev_user_profile = USER_PROFILE_OVERRIDE.lock().replace(None);
        let prev_local_app_data = LOCAL_APP_DATA_OVERRIDE.lock().replace(None);
        Self {
            prev_users_root,
            prev_user_profile,
            prev_local_app_data,
        }
    }
}

#[cfg(test)]
impl Drop for DbRootsGuard {
    fn drop(&mut self) {
        *USERS_ROOT_OVERRIDE.lock() = self.prev_users_root.take();
        *USER_PROFILE_OVERRIDE.lock() = self.prev_user_profile.take();
        *LOCAL_APP_DATA_OVERRIDE.lock() = self.prev_local_app_data.take();
    }
}

fn users_root() -> PathBuf {
    #[cfg(test)]
    if let Some(dir) = USERS_ROOT_OVERRIDE.lock().clone() {
        return dir;
    }
    let sys_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string());
    PathBuf::from(&sys_drive).join("Users")
}

fn env_user_profile_dir() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(over) = USER_PROFILE_OVERRIDE.lock().clone() {
        return over;
    }
    std::env::var("USERPROFILE").ok().map(PathBuf::from)
}

fn env_local_app_data_dir() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(over) = LOCAL_APP_DATA_OVERRIDE.lock().clone() {
        return over;
    }
    std::env::var("LOCALAPPDATA").ok().map(PathBuf::from)
}

pub(crate) fn candidate_db_paths_from_store(store_dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut push_unique = |p: PathBuf| {
        if !p.as_os_str().is_empty() && !out.contains(&p) {
            out.push(p);
        }
    };
    if let Ok(env_db) = std::env::var("CHRONOS_DB_PATH") {
        let trimmed = env_db.trim();
        if !trimmed.is_empty() {
            push_unique(PathBuf::from(trimmed));
        }
    }
    if let Ok(conf) = std::fs::read_to_string(store_dir.join("guard.conf")) {
        if let Some(conf_db) = parse_conf_value(&conf, "DB_PATH") {
            push_unique(PathBuf::from(conf_db));
        }
    }
    push_unique(store_dir.join("chronos.db"));
    if let Some(base) = env_user_profile_dir() {
        push_unique(base.join("Documents").join("chronos.db"));
        push_unique(
            base.join("AppData")
                .join("Local")
                .join("Chronos")
                .join("chronos.db"),
        );
    }
    if let Some(local) = env_local_app_data_dir() {
        push_unique(local.join("Chronos").join("chronos.db"));
    }
    let users_dir = users_root();
    if let Ok(entries) = std::fs::read_dir(users_dir) {
        for entry in entries.flatten() {
            let u = entry.path();
            if u.is_dir() {
                push_unique(u.join("Documents").join("chronos.db"));
                push_unique(
                    u.join("AppData")
                        .join("Local")
                        .join("Chronos")
                        .join("chronos.db"),
                );
            }
        }
    }
    out
}

pub struct RealGuardEnv;

impl RealGuardEnv {
    fn read_guard_conf(&self) -> Option<String> {
        std::fs::read_to_string(self.store_dir().join("guard.conf")).ok()
    }
}

impl GuardEnv for RealGuardEnv {
    fn hosts_path(&self) -> PathBuf {
        windows_hosts_path()
    }

    fn store_dir(&self) -> PathBuf {
        windows_program_data_dir()
    }

    fn default_firefox_dirs(&self) -> Vec<PathBuf> {
        default_windows_firefox_install_dirs()
    }

    fn flush_dns(&self) -> Result<(), String> {
        flush_windows_dns()
    }

    fn inspect_process(&self, pid: u32) -> Result<GuardProcessInfo, String> {
        if pid <= 4 {
            return Err(format!("refusing to inspect system PID {pid}"));
        }
        #[cfg(target_os = "windows")]
        {
            use std::ffi::c_void;
            use std::mem::size_of;
            use windows::core::PWSTR;
            use windows::Win32::Foundation::{CloseHandle, LocalFree, BOOL, HANDLE, HLOCAL};
            use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
            use windows::Win32::Security::{
                GetTokenInformation, TokenSessionId, TokenUser, TOKEN_QUERY, TOKEN_USER,
            };
            use windows::Win32::System::Threading::{
                IsProcessCritical, OpenProcess, OpenProcessToken, QueryFullProcessImageNameW,
                PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
            };

            struct HandleGuard(HANDLE);
            impl Drop for HandleGuard {
                fn drop(&mut self) {
                    unsafe {
                        let _ = CloseHandle(self.0);
                    }
                }
            }

            let proc_handle =
                unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
                    .map_err(|e| format!("OpenProcess({pid}) failed: {e}"))?;
            let _proc_guard = HandleGuard(proc_handle);

            let mut exe_buf = vec![0u16; 1024];
            let mut exe_len = exe_buf.len() as u32;
            unsafe {
                QueryFullProcessImageNameW(
                    proc_handle,
                    PROCESS_NAME_WIN32,
                    PWSTR(exe_buf.as_mut_ptr()),
                    &mut exe_len,
                )
            }
            .map_err(|e| format!("QueryFullProcessImageNameW({pid}) failed: {e}"))?;
            if exe_len == 0 {
                return Err(format!("empty image name for PID {pid}"));
            }
            let exe_path = PathBuf::from(String::from_utf16_lossy(&exe_buf[..exe_len as usize]));

            let mut crit = BOOL(0);
            let is_critical_or_protected =
                unsafe { IsProcessCritical(proc_handle, &mut crit) }.is_ok() && crit.as_bool();

            let mut token_handle = HANDLE::default();
            unsafe { OpenProcessToken(proc_handle, TOKEN_QUERY, &mut token_handle) }
                .map_err(|e| format!("OpenProcessToken({pid}) failed: {e}"))?;
            let _token_guard = HandleGuard(token_handle);

            let mut session_id = 0u32;
            let mut ret_len = 0u32;
            unsafe {
                GetTokenInformation(
                    token_handle,
                    TokenSessionId,
                    Some(&mut session_id as *mut u32 as *mut c_void),
                    size_of::<u32>() as u32,
                    &mut ret_len,
                )
            }
            .map_err(|e| format!("GetTokenInformation(TokenSessionId, {pid}) failed: {e}"))?;

            let mut user_len = 0u32;
            let _ = unsafe { GetTokenInformation(token_handle, TokenUser, None, 0, &mut user_len) };
            if user_len == 0 {
                return Err(format!("GetTokenInformation(TokenUser, {pid}) returned 0 length"));
            }
            let mut user_buf = vec![0u8; user_len as usize];
            unsafe {
                GetTokenInformation(
                    token_handle,
                    TokenUser,
                    Some(user_buf.as_mut_ptr() as *mut c_void),
                    user_len,
                    &mut user_len,
                )
            }
            .map_err(|e| format!("GetTokenInformation(TokenUser, {pid}) failed: {e}"))?;

            let token_user = unsafe { &*(user_buf.as_ptr() as *const TOKEN_USER) };
            let mut sid_pwstr = PWSTR::null();
            unsafe { ConvertSidToStringSidW(token_user.User.Sid, &mut sid_pwstr) }
                .map_err(|e| format!("ConvertSidToStringSidW({pid}) failed: {e}"))?;
            let user_sid = if !sid_pwstr.is_null() {
                let s = unsafe { sid_pwstr.to_string() }.ok();
                unsafe {
                    let _ = LocalFree(HLOCAL(sid_pwstr.0 as *mut c_void));
                }
                s
            } else {
                None
            };

            return Ok(GuardProcessInfo {
                pid,
                exe_path,
                user_sid,
                session_id,
                is_critical_or_protected,
            });
        }
        #[cfg(not(target_os = "windows"))]
        {
            Err(crate::platform::UNSUPPORTED_MSG.to_string())
        }
    }

    fn active_blocked_app_patterns(&self) -> Vec<String> {
        let now_utc = crate::trusted_time::system_now_secs();
        // Never initialize or hold open global crate::db in the guard process:
        // keeping a handle on the user's chronos.db blocks backup restoration on Windows (os error 32).
        active_blocked_app_patterns_at(&self.store_dir(), &self.anti_cheat_candidate_dbs(), now_utc)
    }

    fn kill_process(&self, pid: u32) -> Result<(), String> {
        if pid <= 4 || pid == std::process::id() {
            return Err(format!("refusing to terminate protected PID {pid}"));
        }
        #[cfg(target_os = "windows")]
        {
            use windows::Win32::Foundation::CloseHandle;
            use windows::Win32::System::Threading::{
                OpenProcess, TerminateProcess, PROCESS_TERMINATE,
            };
            let handle = unsafe { OpenProcess(PROCESS_TERMINATE, false, pid) }
                .map_err(|e| format!("OpenProcess({pid}) failed: {e}"))?;
            let res = unsafe { TerminateProcess(handle, 1) }
                .map_err(|e| format!("TerminateProcess({pid}) failed: {e}"));
            unsafe {
                let _ = CloseHandle(handle);
            }
            return res;
        }
        #[cfg(not(target_os = "windows"))]
        {
            Err(crate::platform::UNSUPPORTED_MSG.to_string())
        }
    }

    fn owner_sid(&self) -> Option<String> {
        if let Ok(sid) = std::env::var("CHRONOS_OWNER_SID") {
            if is_valid_windows_sid(sid.trim()) {
                return Some(sid.trim().to_string());
            }
        }
        self.read_guard_conf()
            .and_then(|t| parse_owner_sid_from_conf(&t))
    }

    fn owner_session_id(&self) -> Option<u32> {
        if let Ok(s) = std::env::var("CHRONOS_OWNER_SESSION_ID") {
            if let Ok(id) = s.trim().parse::<u32>() {
                return Some(id);
            }
        }
        self.read_guard_conf()
            .and_then(|c| parse_conf_value(&c, "OWNER_SESSION_ID"))
            .and_then(|v| v.parse::<u32>().ok())
    }

    fn anti_cheat_status(&self) -> (bool, Option<String>) {
        let now_utc = crate::trusted_time::system_now_secs();
        if crate::db::try_get_conn().is_some() {
            let mode = crate::db::get_config("anti_cheat_mode");
            let nuke = crate::db::get_config("anti_cheat_nuke_until_utc")
                .and_then(|s| s.trim().parse::<i64>().ok());
            let (active, active_mode) = evaluate_anti_cheat_status(mode.as_deref(), nuke, now_utc);
            if active {
                return (true, active_mode);
            }
        }
        match check_uninstall_anti_cheat_from_store_dir(&self.store_dir()) {
            AntiCheatUninstallState::Active { mode } => (true, Some(mode)),
            AntiCheatUninstallState::Inactive | AntiCheatUninstallState::Unreadable { .. } => {
                (false, None)
            }
        }
    }

    fn anti_cheat_candidate_dbs(&self) -> Vec<PathBuf> {
        candidate_db_paths_from_store(&self.store_dir())
    }

    fn admin_system(&self) -> Option<&dyn super::admin_contract::WinAdminSystem> {
        #[cfg(target_os = "windows")]
        {
            Some(&super::admin_contract::RealWinAdminSystem)
        }
        #[cfg(not(target_os = "windows"))]
        {
            None
        }
    }

    fn read_safeboot_default(&self, subkey: &str) -> Result<Option<String>, String> {
        #[cfg(target_os = "windows")]
        {
            use windows::core::PCWSTR;
            use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
            use windows::Win32::System::Registry::{
                RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
                REG_SZ, REG_VALUE_TYPE,
            };

            let subkey_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
            let mut hkey = HKEY::default();
            let rc = unsafe {
                RegOpenKeyExW(
                    HKEY_LOCAL_MACHINE,
                    PCWSTR(subkey_w.as_ptr()),
                    0,
                    KEY_READ,
                    &mut hkey,
                )
            };
            if rc == ERROR_FILE_NOT_FOUND {
                return Ok(None);
            }
            if rc != ERROR_SUCCESS {
                return Err(format!("RegOpenKeyExW({subkey}) failed: {rc:?}"));
            }
            let mut val_type = REG_VALUE_TYPE::default();
            let mut data_len = 0u32;
            let qrc = unsafe {
                RegQueryValueExW(
                    hkey,
                    PCWSTR::null(),
                    None,
                    Some(&mut val_type),
                    None,
                    Some(&mut data_len),
                )
            };
            if qrc == ERROR_FILE_NOT_FOUND || data_len == 0 {
                unsafe {
                    let _ = RegCloseKey(hkey);
                }
                return Ok(None);
            }
            if qrc != ERROR_SUCCESS {
                unsafe {
                    let _ = RegCloseKey(hkey);
                }
                return Err(format!("RegQueryValueExW({subkey}) failed: {qrc:?}"));
            }
            let mut buf = vec![0u8; data_len as usize];
            let qrc2 = unsafe {
                RegQueryValueExW(
                    hkey,
                    PCWSTR::null(),
                    None,
                    Some(&mut val_type),
                    Some(buf.as_mut_ptr()),
                    Some(&mut data_len),
                )
            };
            unsafe {
                let _ = RegCloseKey(hkey);
            }
            if qrc2 != ERROR_SUCCESS {
                return Err(format!("RegQueryValueExW({subkey}) failed: {qrc2:?}"));
            }
            if val_type != REG_SZ {
                return Ok(None);
            }
            let u16_count = (data_len as usize) / 2;
            let mut u16_vals = Vec::with_capacity(u16_count);
            for chunk in buf[..u16_count * 2].chunks_exact(2) {
                u16_vals.push(u16::from_le_bytes([chunk[0], chunk[1]]));
            }
            while u16_vals.last() == Some(&0) {
                u16_vals.pop();
            }
            return Ok(Some(String::from_utf16_lossy(&u16_vals)));
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = subkey;
            Ok(None)
        }
    }

    fn write_safeboot_default(&self, subkey: &str, value: &str) -> Result<(), String> {
        #[cfg(target_os = "windows")]
        {
            use super::admin_contract::WinAdminSystem;
            return super::admin_contract::RealWinAdminSystem.reg_set_sz(subkey, "", value);
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (subkey, value);
            Err(crate::platform::UNSUPPORTED_MSG.to_string())
        }
    }

    fn delete_safeboot_key(&self, subkey: &str) -> Result<(), String> {
        #[cfg(target_os = "windows")]
        {
            use windows::core::PCWSTR;
            use windows::Win32::Foundation::{
                ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS,
            };
            use windows::Win32::System::Registry::{RegDeleteKeyW, HKEY_LOCAL_MACHINE};

            let subkey_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
            let rc = unsafe { RegDeleteKeyW(HKEY_LOCAL_MACHINE, PCWSTR(subkey_w.as_ptr())) };
            if rc == ERROR_SUCCESS || rc == ERROR_FILE_NOT_FOUND || rc == ERROR_PATH_NOT_FOUND {
                return Ok(());
            }
            return Err(format!("RegDeleteKeyW({subkey}) failed: {rc:?}"));
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = subkey;
            Err(crate::platform::UNSUPPORTED_MSG.to_string())
        }
    }

    fn run_sc(&self, args: &[String]) -> Result<(), String> {
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let out = std::process::Command::new("sc.exe")
                .args(args)
                .creation_flags(CREATE_NO_WINDOW)
                .output()
                .map_err(|e| format!("sc.exe failed to spawn: {e}"))?;
            if out.status.success() {
                return Ok(());
            }
            let stderr = String::from_utf8_lossy(&out.stderr);
            let stdout = String::from_utf8_lossy(&out.stdout);
            return Err(format!(
                "sc.exe {:?} failed ({}): {} {}",
                args,
                out.status,
                stdout.trim(),
                stderr.trim()
            ));
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = args;
            Err(crate::platform::UNSUPPORTED_MSG.to_string())
        }
    }

    fn cleanboot_metric(&self) -> i32 {
        #[cfg(target_os = "windows")]
        {
            use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CLEANBOOT};
            let metric = unsafe { GetSystemMetrics(SM_CLEANBOOT) };
            if metric != 0 {
                return metric;
            }
            if let Some(sys) = self.admin_system() {
                if let Ok(Some(v)) = sys.reg_get_dword(
                    r"SYSTEM\CurrentControlSet\Control\SafeBoot\Option",
                    "OptionValue",
                ) {
                    if v > 0 {
                        return v as i32;
                    }
                }
            }
            return 0;
        }
        #[cfg(not(target_os = "windows"))]
        {
            0
        }
    }

    fn boot_id(&self) -> String {
        #[cfg(target_os = "windows")]
        {
            use windows::Win32::System::SystemInformation::GetTickCount64;
            let uptime_secs = unsafe { GetTickCount64() } / 1000;
            let now_utc = crate::trusted_time::system_now_secs();
            return format!("winboot:{}:{}", now_utc - uptime_secs as i64, uptime_secs);
        }
        #[cfg(not(target_os = "windows"))]
        {
            String::new()
        }
    }

    fn log_tamper_event(&self, now_utc: i64, kind: &str, detail: &str) -> bool {
        let path = super::admin_contract::contract_tamper_log_path(&self.store_dir());
        crate::vault::log_tamper_to(&path, now_utc, kind, detail)
    }
}

/// Resolves the interactive desktop user's `(SID, session_id)` on Windows.
/// When running elevated via UAC, prefers the desktop shell process (`GetShellWindow`)
/// so `guard.conf` records the SID of the logged-in interactive user rather than a
/// separate administrator account used only for elevation; falls back to the current
/// process token if no shell window is present.
pub fn current_interactive_user_sid_and_session() -> Option<(String, u32)> {
    if let Ok(sid) = std::env::var("CHRONOS_OWNER_SID") {
        let trimmed = sid.trim();
        if is_valid_windows_sid(trimmed) {
            let sess = std::env::var("CHRONOS_OWNER_SESSION_ID")
                .ok()
                .and_then(|s| s.trim().parse::<u32>().ok())
                .unwrap_or(1);
            return Some((trimmed.to_string(), sess));
        }
    }
    #[cfg(target_os = "windows")]
    {
        use std::ffi::c_void;
        use std::mem::size_of;
        use windows::core::PWSTR;
        use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
        use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
        use windows::Win32::Security::{
            GetTokenInformation, TokenSessionId, TokenUser, TOKEN_QUERY, TOKEN_USER,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};

        let shell_hwnd = unsafe { GetShellWindow() };
        if shell_hwnd.0 != 0 {
            let mut shell_pid = 0u32;
            unsafe {
                let _ = GetWindowThreadProcessId(shell_hwnd, Some(&mut shell_pid));
            }
            if shell_pid > 4 {
                if let Ok(info) = RealGuardEnv.inspect_process(shell_pid) {
                    if let Some(sid) = info.user_sid.filter(|s| is_valid_windows_sid(s)) {
                        if info.session_id > 0 {
                            return Some((sid, info.session_id));
                        }
                    }
                }
            }
        }

        let mut token_handle = HANDLE::default();
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token_handle) }.is_ok()
        {
            let mut session_id = 0u32;
            let mut ret_len = 0u32;
            let _ = unsafe {
                GetTokenInformation(
                    token_handle,
                    TokenSessionId,
                    Some(&mut session_id as *mut u32 as *mut c_void),
                    size_of::<u32>() as u32,
                    &mut ret_len,
                )
            };
            let mut user_len = 0u32;
            let _ =
                unsafe { GetTokenInformation(token_handle, TokenUser, None, 0, &mut user_len) };
            let mut user_sid = None;
            if user_len > 0 {
                let mut user_buf = vec![0u8; user_len as usize];
                if unsafe {
                    GetTokenInformation(
                        token_handle,
                        TokenUser,
                        Some(user_buf.as_mut_ptr() as *mut c_void),
                        user_len,
                        &mut user_len,
                    )
                }
                .is_ok()
                {
                    let token_user = unsafe { &*(user_buf.as_ptr() as *const TOKEN_USER) };
                    let mut sid_pwstr = PWSTR::null();
                    if unsafe { ConvertSidToStringSidW(token_user.User.Sid, &mut sid_pwstr) }
                        .is_ok()
                        && !sid_pwstr.is_null()
                    {
                        user_sid = unsafe { sid_pwstr.to_string() }.ok();
                        unsafe {
                            let _ = LocalFree(HLOCAL(sid_pwstr.0 as *mut c_void));
                        }
                    }
                }
            }
            unsafe {
                let _ = CloseHandle(token_handle);
            }
            if let Some(sid) = user_sid.filter(|s| is_valid_windows_sid(s)) {
                return Some((sid, session_id));
            }
        }
    }
    None
}

fn resolve_target_firefox_dirs(env: &dyn GuardEnv, requested: &[String]) -> Vec<PathBuf> {
    if requested.is_empty() {
        return env.default_firefox_dirs();
    }
    let mut out = Vec::new();
    for raw in requested {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let p = PathBuf::from(trimmed);
        // Accept either the install folder (`C:\Program Files\Mozilla Firefox`),
        // the browser executable (`...\firefox.exe`), or `...\distribution\policies.json`.
        let dir = if p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case("policies.json")) {
            p.parent().and_then(|d| d.parent()).map(Path::to_path_buf).unwrap_or(p)
        } else if p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
            p.parent().map(Path::to_path_buf).unwrap_or(p)
        } else {
            p
        };
        if !out.contains(&dir) {
            out.push(dir);
        }
    }
    out
}

pub fn handle_guard_request_with(req: GuardRequest, env: &dyn GuardEnv) -> GuardResponse {
    match req {
        GuardRequest::ApplyHosts { domains } => {
            let path = env.hosts_path();
            match write_hosts_file_at(&path, &domains) {
                Ok(count) => {
                    if let Err(e) = env.flush_dns() {
                        return GuardResponse::error(format!(
                            "hosts updated ({count} entries) but DNS flush failed: {e}"
                        ));
                    }
                    GuardResponse::success(format!("hosts applied ({count} entries)"))
                }
                Err(e) => GuardResponse::error(e),
            }
        }
        GuardRequest::KillProcess { pid } => {
            let r = validate_and_kill_process(pid, env);
            match r {
                Ok(()) => GuardResponse::success(format!("terminated PID {pid}")),
                Err(e) => GuardResponse::error(e),
            }
        }
        GuardRequest::Status => {
            let hosts_content = std::fs::read_to_string(env.hosts_path()).unwrap_or_default();
            let active_domains = parse_hosts_block_domains(&hosts_content);
            let mut ff_applied = Vec::new();
            for dir in env.default_firefox_dirs() {
                let p = firefox_policy_path_for_install_dir(&dir);
                if p.is_file() {
                    if let Ok(txt) = std::fs::read_to_string(&p) {
                        if is_chronos_firefox_policy(&txt) {
                            ff_applied.push(p.to_string_lossy().into_owned());
                        }
                    }
                }
            }
            let now_utc = crate::trusted_time::system_now_secs();
            let snap = evaluate_and_sync_guard_ab_snapshot_at(
                &env.store_dir(),
                &env.anti_cheat_candidate_dbs(),
                now_utc,
            );
            let (env_active, env_mode) = env.anti_cheat_status();
            let (
                anti_cheat_active,
                anti_cheat_mode,
                anti_cheat_nuke_until_utc,
                anti_cheat_reapply_required,
                anti_cheat_unreadable,
                anti_cheat_status,
                uninstall_allowed,
            ) = match &snap.state {
                AntiCheatUninstallState::Active { mode } => (
                    true,
                    Some(mode.clone()),
                    snap.nuke_until_utc,
                    snap.reapply_required,
                    None,
                    Some("active".to_string()),
                    Some(false),
                ),
                AntiCheatUninstallState::Unreadable { reason } => (
                    false,
                    None,
                    None,
                    false,
                    Some(reason.clone()),
                    Some("unreadable".to_string()),
                    Some(false),
                ),
                AntiCheatUninstallState::Inactive => {
                    if env_active {
                        (
                            true,
                            env_mode,
                            snap.nuke_until_utc,
                            snap.reapply_required,
                            None,
                            Some("active".to_string()),
                            Some(false),
                        )
                    } else {
                        (
                            false,
                            None,
                            None,
                            false,
                            None,
                            Some("inactive".to_string()),
                            Some(true),
                        )
                    }
                }
            };
            let (
                contract_active,
                contract_mode,
                contract_user,
                contract_until_utc,
                contract_remaining_seconds,
                pending_logoff_seconds,
                chrome_store_policy_applied,
                edge_store_policy_applied,
            ) = if let Some(sys) = env.admin_system() {
                let (c_st, pending) = match super::admin_contract::resolve_contract_user(sys, None)
                {
                    Ok(user) => super::admin_contract::execute_contract_status(sys, &user)
                        .unwrap_or_default(),
                    Err(_) => Default::default(),
                };
                let (chrome_ok, edge_ok) = super::admin_contract::store_extensions_status(sys);
                (
                    c_st.active,
                    c_st.mode.map(|m| m.as_str().to_string()),
                    (!c_st.user.is_empty()).then_some(c_st.user),
                    c_st.until_utc,
                    c_st.remaining_seconds,
                    pending,
                    chrome_ok,
                    edge_ok,
                )
            } else {
                (false, None, None, None, 0, None, false, false)
            };
            GuardResponse::with_status(GuardStatusPayload {
                running: true,
                version: GUARD_VERSION.to_string(),
                hosts_active: !active_domains.is_empty(),
                hosts_domains_count: active_domains.len(),
                firefox_policies_applied: ff_applied,
                owner_sid: env.owner_sid(),
                anti_cheat_active,
                anti_cheat_mode,
                anti_cheat_nuke_until_utc,
                anti_cheat_reapply_required,
                anti_cheat_unreadable,
                anti_cheat_status,
                uninstall_allowed,
                contract_active,
                contract_mode,
                contract_user,
                contract_until_utc,
                contract_remaining_seconds,
                pending_logoff_seconds,
                chrome_store_policy_applied,
                edge_store_policy_applied,
            })
        }
        GuardRequest::ApplyFirefoxPolicy {
            install_dirs,
            xpi_path,
            block_private_browsing,
            doh_provider_url,
            ca_cert_path,
            pac_file_url,
            remove,
        } => {
            let dirs = resolve_target_firefox_dirs(env, &install_dirs);
            if remove {
                return match remove_firefox_policies_from_dirs(&dirs) {
                    Ok(removed) => GuardResponse::success(format!(
                        "removed {} Firefox policies.json file(s)",
                        removed.len()
                    )),
                    Err(e) => GuardResponse::error(e),
                };
            }

            let store = env.store_dir();
            let resolved_xpi_src = xpi_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .or_else(|| {
                    for name in ["chronos-signed.xpi", "chronos.xpi"] {
                        let cand = store.join(name);
                        if cand.is_file() {
                            return Some(cand);
                        }
                    }
                    None
                });

            let staged_url = match resolved_xpi_src {
                Some(src) => match stage_versioned_xpi(&src, &store) {
                    Ok(staged) => Some(windows_path_to_file_url(&staged.to_string_lossy())),
                    Err(e) => return GuardResponse::error(e),
                },
                None => return GuardResponse::error("missing signed Firefox XPI path"),
            };

            let cfg = FirefoxPolicyConfig {
                addon_id: FIREFOX_ADDON_ID.to_string(),
                xpi_install_url: staged_url,
                disable_private_browsing: block_private_browsing,
                doh_provider_url,
                ca_cert_path,
                pac_file_url,
            };
            match apply_firefox_policies_to_dirs(&dirs, &cfg) {
                Ok(applied) => GuardResponse::success(format!(
                    "applied {} Firefox policies.json file(s)",
                    applied.len()
                )),
                Err(e) => GuardResponse::error(e),
            }
        }
        GuardRequest::ContractApply {
            user,
            mode,
            until_utc,
            guardian_token,
        } => {
            let Some(sys) = env.admin_system() else {
                return GuardResponse::error(crate::platform::UNSUPPORTED_MSG);
            };
            let parsed_mode = match mode.trim().to_ascii_uppercase().as_str() {
                "SELF_CONTROL" | "SELF-CONTROL" => crate::platform::ContractMode::SelfControl,
                "PARENTAL" => crate::platform::ContractMode::Parental,
                other => {
                    return GuardResponse::error(format!(
                        "modo de contrato inválido: {other} (use SELF_CONTROL ou PARENTAL)"
                    ))
                }
            };
            let target_user =
                match super::admin_contract::resolve_contract_user(sys, user.as_deref()) {
                    Ok(u) => u,
                    Err(e) => return GuardResponse::error(e),
                };
            match super::admin_contract::execute_contract_apply(
                sys,
                &target_user,
                parsed_mode,
                until_utc,
                guardian_token.as_deref(),
            ) {
                Ok(outcome) => GuardResponse::success_with_logoff(
                    format!(
                        "contrato aplicado para {} (modo={})",
                        outcome.state.user, outcome.state.mode
                    ),
                    outcome.pending_logoff_seconds,
                ),
                Err(e) => GuardResponse::error(e),
            }
        }
        GuardRequest::ContractStatus { user } => {
            let Some(sys) = env.admin_system() else {
                return GuardResponse::error(crate::platform::UNSUPPORTED_MSG);
            };
            let target_user =
                match super::admin_contract::resolve_contract_user(sys, user.as_deref()) {
                    Ok(u) => u,
                    Err(e) => return GuardResponse::error(e),
                };
            match super::admin_contract::execute_contract_status(sys, &target_user) {
                Ok((c_st, pending)) => {
                    let (chrome_ok, edge_ok) = super::admin_contract::store_extensions_status(sys);
                    let mut resp = GuardResponse::with_status(GuardStatusPayload {
                        running: true,
                        version: GUARD_VERSION.to_string(),
                        contract_active: c_st.active,
                        contract_mode: c_st.mode.map(|m| m.as_str().to_string()),
                        contract_user: (!c_st.user.is_empty()).then_some(c_st.user),
                        contract_until_utc: c_st.until_utc,
                        contract_remaining_seconds: c_st.remaining_seconds,
                        pending_logoff_seconds: pending,
                        chrome_store_policy_applied: chrome_ok,
                        edge_store_policy_applied: edge_ok,
                        ..Default::default()
                    });
                    resp.pending_logoff_seconds = pending;
                    resp
                }
                Err(e) => GuardResponse::error(e),
            }
        }
        GuardRequest::ContractRelease {
            user,
            authorization,
        } => {
            let Some(sys) = env.admin_system() else {
                return GuardResponse::error(crate::platform::UNSUPPORTED_MSG);
            };
            let target_user =
                match super::admin_contract::resolve_contract_user(sys, user.as_deref()) {
                    Ok(u) => u,
                    Err(e) => return GuardResponse::error(e),
                };
            let auth = parse_contract_authorization_arg(&authorization);
            match super::admin_contract::execute_contract_release(sys, &target_user, &auth) {
                Ok(plan) => GuardResponse::success(format!(
                    "contrato encerrado para {}",
                    plan.user
                )),
                Err(e) => GuardResponse::error(e),
            }
        }
        GuardRequest::ApplyStoreExtensions { chrome, edge, .. } => {
            let Some(sys) = env.admin_system() else {
                return GuardResponse::error(crate::platform::UNSUPPORTED_MSG);
            };
            // W-STORE-FORCELIST: nunca grava a política de loja (a extensão não está nas lojas) e apaga mesmo com o Anti-Burla
            // ligado — apagar não afrouxa nada, a política só impedia a cópia sem pacote de carregar. Pedido de gravar = apagar.
            match super::admin_contract::execute_apply_store_extensions(sys, chrome, edge, true) {
                Ok(outcome) => GuardResponse::success(outcome.message),
                Err(e) => GuardResponse::error(e),
            }
        }
        GuardRequest::RunUpdate {
            installer_path,
            manifest_json,
            signature_b64,
        } => {
            let Some(sys) = env.admin_system() else {
                return GuardResponse::error(crate::platform::UNSUPPORTED_MSG);
            };
            match super::admin_contract::execute_run_update(
                sys,
                &installer_path,
                &manifest_json,
                &signature_b64,
            ) {
                Ok(msg) => GuardResponse::success(msg),
                Err(e) => GuardResponse::error(e),
            }
        }
        GuardRequest::CloudSetAccount { account } => GuardResponse::from_cloud_ipc(
            crate::sync::cloud::guard_ipc::handle_cloud_ipc_with(
                crate::sync::cloud::guard_ipc::CloudIpcRequest::CloudSetAccount { account },
                &WinGuardCloudStore(env),
            ),
        ),
        GuardRequest::CloudStatus => GuardResponse::from_cloud_ipc(
            crate::sync::cloud::guard_ipc::handle_cloud_ipc_with(
                crate::sync::cloud::guard_ipc::CloudIpcRequest::CloudStatus,
                &WinGuardCloudStore(env),
            ),
        ),
        GuardRequest::CloudDisconnect {
            guardian_password,
            from_guardian_journal,
        } => GuardResponse::from_cloud_ipc(
            crate::sync::cloud::guard_ipc::handle_cloud_ipc_with(
                crate::sync::cloud::guard_ipc::CloudIpcRequest::CloudDisconnect {
                    guardian_password,
                    from_guardian_journal,
                },
                &WinGuardCloudStore(env),
            ),
        ),
        GuardRequest::CloudProbe => GuardResponse::from_cloud_ipc(
            crate::sync::cloud::guard_ipc::handle_cloud_ipc_with(
                crate::sync::cloud::guard_ipc::CloudIpcRequest::CloudProbe,
                &WinGuardCloudStore(env),
            ),
        ),
        GuardRequest::CloudInviteLink { guardian_password, payload_json, code } => GuardResponse::from_cloud_ipc(
            crate::sync::cloud::guard_ipc::handle_cloud_ipc_with(
                crate::sync::cloud::guard_ipc::CloudIpcRequest::CloudInviteLink { guardian_password, payload_json, code },
                &WinGuardCloudStore(env),
            ),
        ),
        GuardRequest::CloudList { device_id } => GuardResponse::from_cloud_ipc(
            crate::sync::cloud::guard_ipc::handle_cloud_ipc_with(
                crate::sync::cloud::guard_ipc::CloudIpcRequest::CloudList { device_id },
                &WinGuardCloudStore(env),
            ),
        ),
        GuardRequest::CloudPut {
            device_id,
            name,
            data_b64,
        } => GuardResponse::from_cloud_ipc(
            crate::sync::cloud::guard_ipc::handle_cloud_ipc_with(
                crate::sync::cloud::guard_ipc::CloudIpcRequest::CloudPut {
                    device_id,
                    name,
                    data_b64,
                },
                &WinGuardCloudStore(env),
            ),
        ),
        GuardRequest::CloudGet { device_id, name } => GuardResponse::from_cloud_ipc(
            crate::sync::cloud::guard_ipc::handle_cloud_ipc_with(
                crate::sync::cloud::guard_ipc::CloudIpcRequest::CloudGet { device_id, name },
                &WinGuardCloudStore(env),
            ),
        ),
        GuardRequest::AbReleased { typed, guardian_password } => {
            use crate::sync::cloud::guard_ipc::PrivilegedCloudStore;
            let now_utc = crate::trusted_time::system_now_secs();
            let store_dir = env.store_dir();
            let extra = env.anti_cheat_candidate_dbs();
            let store = WinGuardCloudStore(env);
            let parental_child = store.is_parental_child();
            let guardian_ok = guardian_password
                .as_deref()
                .filter(|p| !p.trim().is_empty())
                .map(|p| guardian_attempt_allowed(now_utc) && note_guardian_attempt(store.verify_guardian_password(p), now_utc));
            match release_persisted_ab_state_auth_at(
                &store_dir,
                &extra,
                typed.as_deref(),
                parental_child,
                guardian_ok,
                now_utc,
            ) {
                Ok(()) => {
                    if let Some(sys) = env.admin_system() {
                        let _ =
                            super::admin_contract::release_self_control_contracts_on_ab_off(sys);
                    }
                    GuardResponse::success("anti-cheat released")
                }
                Err(e) => GuardResponse::error(e),
            }
        }
        GuardRequest::LogTamper { kind, detail } => {
            let now_utc = crate::trusted_time::system_now_secs();
            let path = super::admin_contract::contract_tamper_log_path(&env.store_dir());
            if crate::vault::log_tamper_to(&path, now_utc, &kind, &detail) {
                GuardResponse::success("tamper logged")
            } else {
                GuardResponse::error("failed writing tamper log")
            }
        }
        GuardRequest::ApplySafeBoot { remove } => {
            if remove {
                if let Err(msg) = ensure_uninstall_permitted_for_env(env) {
                    return GuardResponse::error(format!(
                        "remoção das chaves SafeBoot recusada: {msg}"
                    ));
                }
                match remove_safeboot_keys_with(env) {
                    Ok(()) => GuardResponse::success("SafeBoot keys removed"),
                    Err(e) => GuardResponse::error(e),
                }
            } else {
                match apply_safeboot_keys_with(env) {
                    Ok(()) => GuardResponse::success("SafeBoot keys applied"),
                    Err(e) => GuardResponse::error(e),
                }
            }
        }
        GuardRequest::SetIncognito { blocked } => {
            let store_dir = env.store_dir();
            if !blocked && read_private_block_conf(&store_dir) {
                if let Err(msg) = check_anti_cheat_inactive_for_privacy_unlock(env) {
                    return GuardResponse::error(format!(
                        "liberação da guia anônima recusada: {msg}"
                    ));
                }
            }
            let Some(sys) = env.admin_system() else {
                return GuardResponse::error(crate::platform::UNSUPPORTED_MSG);
            };
            if let Err(e) = apply_chromium_policy_ops(sys, &build_incognito_policy_ops(blocked)) {
                return GuardResponse::error(e);
            }
            if let Err(e) =
                apply_firefox_private_browsing_to_dirs(&env.default_firefox_dirs(), blocked)
            {
                return GuardResponse::error(e);
            }
            if let Err(e) =
                write_flag_conf(&store_dir.join(PRIVATE_CONF_FILE_NAME), "BLOCK_PRIVATE", blocked)
            {
                return GuardResponse::error(e);
            }
            GuardResponse::success(if blocked {
                "guia anônima bloqueada nas políticas dos navegadores"
            } else {
                "guia anônima liberada nas políticas dos navegadores"
            })
        }
        GuardRequest::SetGuest { blocked } => {
            let store_dir = env.store_dir();
            if !blocked && read_guest_block_conf(&store_dir) {
                if let Err(msg) = check_anti_cheat_inactive_for_privacy_unlock(env) {
                    return GuardResponse::error(format!(
                        "liberação do modo convidado recusada: {msg}"
                    ));
                }
            }
            let Some(sys) = env.admin_system() else {
                return GuardResponse::error(crate::platform::UNSUPPORTED_MSG);
            };
            if let Err(e) = apply_chromium_policy_ops(sys, &build_guest_policy_ops(blocked)) {
                return GuardResponse::error(e);
            }
            if let Err(e) =
                write_flag_conf(&store_dir.join(GUEST_CONF_FILE_NAME), "BLOCK_GUEST", blocked)
            {
                return GuardResponse::error(e);
            }
            GuardResponse::success(if blocked {
                "modo convidado bloqueado nas políticas dos navegadores"
            } else {
                "modo convidado liberado nas políticas dos navegadores"
            })
        }
    }
}

struct WinGuardCloudStore<'a>(&'a dyn GuardEnv);

impl WinGuardCloudStore<'_> {
    fn account_path(&self) -> PathBuf {
        self.0.store_dir().join("cloud_account.json")
    }
}

impl crate::sync::cloud::guard_ipc::PrivilegedCloudStore for WinGuardCloudStore<'_> {
    fn load_account(&self) -> Result<Option<crate::sync::cloud::account::CloudAccount>, crate::sync::SyncError> {
        crate::sync::cloud::account::load_privileged_account(&self.account_path())
    }

    fn save_account(&self, account: &crate::sync::cloud::account::CloudAccount) -> Result<(), crate::sync::SyncError> {
        let path = self.account_path();
        crate::sync::cloud::account::save_privileged_account(&path, account)?;
        if let Some(sys) = self.0.admin_system() {
            sys.enforce_system_only_file_acl(&path)
                .map_err(crate::sync::SyncError::Io)?;
        }
        Ok(())
    }

    fn clear_account(&self) -> Result<(), crate::sync::SyncError> {
        crate::sync::cloud::account::clear_account(&self.account_path())
    }

    fn save_hook(&self) -> crate::sync::cloud::backend::AccountSaveHook {
        let path = self.account_path();
        std::sync::Arc::new(move |acc| {
            crate::sync::cloud::account::save_privileged_account(&path, acc)?;
            #[cfg(target_os = "windows")]
            {
                use super::admin_contract::WinAdminSystem;
                super::admin_contract::RealWinAdminSystem
                    .enforce_system_only_file_acl(&path)
                    .map_err(crate::sync::SyncError::Io)?;
            }
            Ok(())
        })
    }

    fn is_anti_cheat_active(&self) -> bool {
        if self.0.anti_cheat_status().0 {
            return true;
        }
        if let Some(sys) = self.0.admin_system() {
            let user = sys.active_console_session_user().unwrap_or_default();
            let now = sys.trusted_now_secs(&user);
            if sys.is_anti_cheat_active(&user, now) == Some(true) {
                return true;
            }
        }
        false
    }

    fn is_parental_child(&self) -> bool {
        self.0
            .admin_system()
            .is_some_and(|sys| sys.is_parental_child_mode())
    }

    fn verify_guardian_password(&self, candidate: &str) -> bool {
        self.0
            .admin_system()
            .is_some_and(|sys| sys.verify_guardian_password(candidate))
    }

    fn has_guardian_disconnect_entry(&self) -> bool {
        for db_path in candidate_db_paths_from_store(&self.0.store_dir()) {
            if crate::db::check_sqlite_header_and_size(&db_path).is_err() {
                continue;
            }
            let Ok(conn) = open_guard_sqlite_ro(&db_path) else {
                continue;
            };
            let Ok(mut stmt) = conn.prepare(
                "SELECT r.payload_json FROM sync_journal_remote r
                 JOIN paired_devices d ON d.device_id = r.device_id
                 WHERE r.payload_type = ?1 AND r.applied = 1 AND d.revoked = 0
                   AND UPPER(d.role) = 'PARENT'",
            ) else {
                continue;
            };
            let Ok(rows) = stmt.query_map([crate::sync::journal::PAYLOAD_CLOUD_ACCOUNT_UPDATE], |r| {
                r.get::<_, String>(0)
            }) else {
                continue;
            };
            let mut best: Option<(i64, bool)> = None;
            for raw in rows.flatten() {
                if let Ok(crate::sync::journal::JournalPayload::CloudAccountUpdate {
                    revision_utc,
                    account,
                }) = serde_json::from_str::<crate::sync::journal::JournalPayload>(&raw)
                {
                    if best.is_none_or(|(r, _)| revision_utc > r) {
                        best = Some((revision_utc, account.is_none()));
                    }
                }
            }
            if best.is_some_and(|(_, is_none)| is_none) {
                return true;
            }
        }
        false
    }
}

pub fn parse_contract_authorization_arg(raw: &str) -> crate::platform::ContractAuthorization {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.is_empty() || lower == "none" {
        crate::platform::ContractAuthorization::None
    } else if lower == "expired" {
        crate::platform::ContractAuthorization::Expired
    } else if lower == "anti-cheat" || lower == "anti_cheat" || lower == "challenge" {
        crate::platform::ContractAuthorization::AntiCheatDisabled
    } else if let Some(tok) = trimmed.strip_prefix("guardian:") {
        crate::platform::ContractAuthorization::Guardian(tok.trim().to_string())
    } else {
        crate::platform::ContractAuthorization::None
    }
}

pub fn handle_guard_request_json_line(line: &str, env: &dyn GuardEnv) -> String {
    let resp = match parse_guard_request_line(line) {
        Ok(req) => handle_guard_request_with(req, env),
        Err(e) => GuardResponse::error(e),
    };
    encode_guard_response_line(&resp)
        .unwrap_or_else(|_| "{\"ok\":false,\"message\":\"serialization error\"}\n".to_string())
}

// ---------------------------------------------------------------------------
// Elevated process termination fallback helper (pure logic + Windows client)

/// Tries `direct_kill(pid)` first; if it fails (e.g. `ERROR_ACCESS_DENIED` on an
/// elevated target process), escalates to `guard_kill(pid)` via the `chronos-guard`
/// Windows service named pipe.
pub fn terminate_pid_with_fallback<D, G>(
    pid: u32,
    self_pid: u32,
    mut direct_kill: D,
    mut guard_kill: G,
) -> Result<(), String>
where
    D: FnMut(u32) -> Result<(), String>,
    G: FnMut(u32) -> Result<(), String>,
{
    if pid <= 4 || pid == self_pid {
        return Ok(());
    }
    match direct_kill(pid) {
        Ok(()) => Ok(()),
        Err(direct_err) => guard_kill(pid).map_err(|guard_err| {
            format!("direct terminate failed ({direct_err}); guard fallback failed ({guard_err})")
        }),
    }
}

/// Sends a single [`GuardRequest`] to `\\.\pipe\chronos-guard` and reads the [`GuardResponse`].
pub fn send_guard_request(req: &GuardRequest) -> Result<GuardResponse, String> {
    send_guard_request_to_pipe(GUARD_PIPE_NAME, req)
}

pub const PIPE_ERROR_FILE_NOT_FOUND: i32 = 2;
pub const PIPE_ERROR_ACCESS_DENIED: i32 = 5;
pub const PIPE_ERROR_PIPE_BUSY: i32 = 231;
pub const PIPE_RETRY_MAX_ELAPSED_MS: u64 = 3_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PipeRetryDecision {
    Retry(u64),
    Fail,
}

/// Pure retry decision for named-pipe client connections.
/// Retries on `ERROR_PIPE_BUSY` (231) and `ERROR_FILE_NOT_FOUND` (2) with
/// increasing backoff delays up to `PIPE_RETRY_MAX_ELAPSED_MS` (~3 s total).
pub fn pipe_retry_decision(os_error: Option<i32>, elapsed_ms: u64) -> PipeRetryDecision {
    let retryable = matches!(
        os_error,
        Some(PIPE_ERROR_FILE_NOT_FOUND) | Some(PIPE_ERROR_PIPE_BUSY)
    );
    if !retryable || elapsed_ms >= PIPE_RETRY_MAX_ELAPSED_MS {
        return PipeRetryDecision::Fail;
    }
    let step_delay = if elapsed_ms < 50 {
        50
    } else if elapsed_ms < 150 {
        100
    } else if elapsed_ms < 350 {
        200
    } else if elapsed_ms < 750 {
        400
    } else if elapsed_ms < 1_550 {
        800
    } else {
        1_450
    };
    let remaining = PIPE_RETRY_MAX_ELAPSED_MS - elapsed_ms;
    PipeRetryDecision::Retry(step_delay.min(remaining))
}

fn open_pipe_with_retry<T, O, E, S>(
    mut open_fn: O,
    mut elapsed_ms_fn: E,
    mut sleep_fn: S,
) -> Result<T, std::io::Error>
where
    O: FnMut() -> std::io::Result<T>,
    E: FnMut() -> u64,
    S: FnMut(u64),
{
    loop {
        match open_fn() {
            Ok(val) => return Ok(val),
            Err(err) => {
                let elapsed_ms = elapsed_ms_fn();
                match pipe_retry_decision(err.raw_os_error(), elapsed_ms) {
                    PipeRetryDecision::Retry(delay_ms) => sleep_fn(delay_ms),
                    PipeRetryDecision::Fail => return Err(err),
                }
            }
        }
    }
}

/// Sends a raw JSON line to a named pipe (or file path in tests) and returns the raw
/// single-line JSON response without spawning PowerShell.
pub fn send_raw_pipe_request(pipe_path: &str, request_line: &str) -> Result<String, String> {
    use std::io::{BufRead, BufReader, Write};
    #[cfg(test)]
    if pipe_path == GUARD_PIPE_NAME {
        return Err("unit tests do not talk to the machine's Guard".to_string());
    }
    let line = if request_line.ends_with('\n') {
        request_line.to_string()
    } else {
        format!("{request_line}\n")
    };
    let start = std::time::Instant::now();
    let mut file = open_pipe_with_retry(
        || std::fs::OpenOptions::new().read(true).write(true).open(pipe_path),
        || start.elapsed().as_millis() as u64,
        |delay_ms| std::thread::sleep(std::time::Duration::from_millis(delay_ms)),
    )
    .map_err(|e| format!("failed connecting to guard pipe {pipe_path}: {e}"))?;
    file.write_all(line.as_bytes())
        .map_err(|e| format!("failed writing to guard pipe: {e}"))?;
    let _ = file.flush();
    let mut reader = BufReader::new(file);
    let mut resp_line = String::new();
    reader
        .read_line(&mut resp_line)
        .map_err(|e| format!("failed reading from guard pipe: {e}"))?;
    let trimmed = resp_line.trim().to_string();
    if trimmed.is_empty() {
        return Err("empty response from chronos-guard pipe".to_string());
    }
    Ok(trimmed)
}

pub fn send_guard_request_to_pipe(pipe_path: &str, req: &GuardRequest) -> Result<GuardResponse, String> {
    let line = encode_guard_request_line(req)?;
    let resp_line = send_raw_pipe_request(pipe_path, &line)?;
    let resp: GuardResponse = serde_json::from_str(&resp_line)
        .map_err(|e| format!("invalid response JSON from chronos-guard: {e}"))?;
    if !resp.ok {
        return Err(resp
            .message
            .unwrap_or_else(|| "chronos-guard returned ok=false".to_string()));
    }
    Ok(resp)
}

/// Tempo máximo esperando o guard matar um processo. F-6 W (15/12): o fechamento do navegador roda na thread da
/// UI (chamada síncrona do Flutter); sem limite, um guard ocupado congelava o app inteiro.
pub const GUARD_KILL_TIMEOUT_MS: u64 = 3_000;

/// Roda `f` numa thread e espera até `timeout_ms`; se estourar, devolve erro (a thread fica para trás e termina sozinha).
pub fn run_with_timeout<T: Send + 'static>(
    timeout_ms: u64,
    what: &str,
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    match rx.recv_timeout(std::time::Duration::from_millis(timeout_ms)) {
        Ok(r) => r,
        Err(_) => Err(format!("{what}: sem resposta em {timeout_ms} ms")),
    }
}

pub fn guard_kill_process(pid: u32) -> Result<(), String> {
    run_with_timeout(GUARD_KILL_TIMEOUT_MS, "guard kill_process", move || {
        send_guard_request(&GuardRequest::KillProcess { pid }).map(|_| ())
    })
}

pub fn guard_apply_hosts(domains: Vec<String>) -> Result<GuardResponse, String> {
    send_guard_request(&GuardRequest::ApplyHosts { domains })
}

pub fn guard_apply_firefox_policy(
    install_dirs: Vec<String>,
    xpi_path: Option<String>,
    block_private_browsing: bool,
    doh_provider_url: Option<String>,
    remove: bool,
) -> Result<GuardResponse, String> {
    send_guard_request(&GuardRequest::ApplyFirefoxPolicy {
        install_dirs,
        xpi_path,
        block_private_browsing,
        doh_provider_url,
        ca_cert_path: None,
        pac_file_url: None,
        remove,
    })
}

pub fn guard_status() -> Result<GuardStatusPayload, String> {
    let resp = send_guard_request(&GuardRequest::Status)?;
    resp.status
        .ok_or_else(|| "chronos-guard status response missing payload".to_string())
}

pub fn guard_contract_apply(
    user: Option<String>,
    mode: String,
    until_utc: Option<i64>,
    guardian_token: Option<String>,
) -> Result<GuardResponse, String> {
    send_guard_request(&GuardRequest::ContractApply {
        user,
        mode,
        until_utc,
        guardian_token,
    })
}

pub fn guard_contract_status(user: Option<String>) -> Result<GuardStatusPayload, String> {
    let resp = send_guard_request(&GuardRequest::ContractStatus { user })?;
    resp.status
        .ok_or_else(|| "chronos-guard contract_status response missing payload".to_string())
}

pub fn guard_contract_release(
    user: Option<String>,
    authorization: String,
) -> Result<GuardResponse, String> {
    send_guard_request(&GuardRequest::ContractRelease {
        user,
        authorization,
    })
}

pub fn guard_apply_store_extensions(
    chrome: bool,
    edge: bool,
    remove: bool,
) -> Result<GuardResponse, String> {
    send_guard_request(&GuardRequest::ApplyStoreExtensions {
        chrome,
        edge,
        remove,
    })
}

pub fn guard_run_update(
    installer_path: String,
    manifest_json: String,
    signature_b64: String,
) -> Result<GuardResponse, String> {
    send_guard_request(&GuardRequest::RunUpdate {
        installer_path,
        manifest_json,
        signature_b64,
    })
}

pub fn guard_ab_released(typed: Option<&str>) -> Result<GuardResponse, String> {
    send_guard_request(&GuardRequest::AbReleased {
        typed: typed.map(str::to_string),
        guardian_password: None,
    })
}

/// PGJ-2: filho no controle parental libera o Anti-Burla no guard com a senha do responsável.
pub fn guard_ab_released_by_guardian(password: &str) -> Result<GuardResponse, String> {
    send_guard_request(&GuardRequest::AbReleased {
        typed: None,
        guardian_password: Some(password.to_string()),
    })
}

/// PGJ-2: limite de tentativas da senha do responsável pedidas direto ao guard (10 erros → 15 min).
static GUARDIAN_ATTEMPTS: std::sync::Mutex<(u32, i64)> = std::sync::Mutex::new((0, 0));

fn guardian_attempt_allowed(now_utc: i64) -> bool {
    let g = GUARDIAN_ATTEMPTS.lock().unwrap_or_else(|e| e.into_inner());
    g.1 <= now_utc
}

fn note_guardian_attempt(ok: bool, now_utc: i64) -> bool {
    let mut g = GUARDIAN_ATTEMPTS.lock().unwrap_or_else(|e| e.into_inner());
    if ok {
        *g = (0, 0);
    } else {
        g.0 += 1;
        if g.0 >= 10 {
            *g = (0, now_utc + 15 * 60);
        }
    }
    ok
}

pub fn guard_apply_safeboot(remove: bool) -> Result<GuardResponse, String> {
    send_guard_request(&GuardRequest::ApplySafeBoot { remove })
}

pub fn guard_set_incognito(blocked: bool) -> Result<GuardResponse, String> {
    send_guard_request(&GuardRequest::SetIncognito { blocked })
}

pub fn guard_set_guest(blocked: bool) -> Result<GuardResponse, String> {
    send_guard_request(&GuardRequest::SetGuest { blocked })
}

pub fn guard_log_tamper(kind: &str, detail: &str) -> bool {
    let now_utc = crate::trusted_time::system_now_secs();
    if !crate::profile::is_dev()
        && send_guard_request(&GuardRequest::LogTamper {
            kind: kind.to_string(),
            detail: detail.to_string(),
        })
        .is_ok_and(|r| r.ok)
    {
        return true;
    }
    crate::vault::log_tamper_to(
        &crate::profile::data_dir().join("tamper.log"),
        now_utc,
        kind,
        detail,
    )
}

// ---------------------------------------------------------------------------
// Win32 Named Pipe Server with SDDL ACL (compiled on Windows)

#[cfg(target_os = "windows")]
pub mod win_pipe_server {
    use std::mem::size_of;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{
        CloseHandle, GetLastError, LocalFree, ERROR_BROKEN_PIPE, ERROR_NO_DATA,
        ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, INVALID_HANDLE_VALUE,
    };
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows::Win32::Storage::FileSystem::{
        FlushFileBuffers, ReadFile, WriteFile, PIPE_ACCESS_DUPLEX,
    };
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
        PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };

    use super::{
        build_pipe_sddl, handle_guard_request_json_line, GuardEnv, RealGuardEnv, GUARD_PIPE_NAME,
    };

    fn to_wide_nul(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct SecurityDescriptorGuard(PSECURITY_DESCRIPTOR);
    impl Drop for SecurityDescriptorGuard {
        fn drop(&mut self) {
            if !self.0 .0.is_null() {
                unsafe {
                    let _ = LocalFree(HLOCAL(self.0 .0));
                }
            }
        }
    }

    fn create_acl_named_pipe(pipe_name: &str, owner_sid: Option<&str>) -> Result<HANDLE, String> {
        let sddl = build_pipe_sddl(owner_sid)?;
        let sddl_w = to_wide_nul(&sddl);
        let mut sd = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(sddl_w.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
        }
        .map_err(|e| format!("ConvertStringSecurityDescriptorToSecurityDescriptorW failed: {e}"))?;
        let _sd_guard = SecurityDescriptorGuard(sd);

        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: false.into(),
        };
        let pipe_w = to_wide_nul(pipe_name);
        let handle = unsafe {
            CreateNamedPipeW(
                PCWSTR(pipe_w.as_ptr()),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                PIPE_UNLIMITED_INSTANCES,
                64 * 1024,
                64 * 1024,
                0,
                Some(&sa),
            )
        };
        if handle == INVALID_HANDLE_VALUE || handle.0 == 0 {
            return Err(format!("CreateNamedPipeW({pipe_name}) failed: {:?}", unsafe {
                GetLastError()
            }));
        }
        Ok(handle)
    }

    fn read_line_from_pipe(pipe: HANDLE, max_bytes: usize) -> Result<String, String> {
        let mut buf = Vec::with_capacity(512);
        let mut byte = [0u8; 1];
        loop {
            let mut read = 0u32;
            let res = unsafe { ReadFile(pipe, Some(&mut byte), Some(&mut read), None) };
            if res.is_err() {
                let err = unsafe { GetLastError() };
                if err == ERROR_BROKEN_PIPE || err == ERROR_NO_DATA {
                    break;
                }
                return Err(format!("ReadFile on pipe failed: {err:?}"));
            }
            if read == 0 {
                break;
            }
            buf.push(byte[0]);
            if byte[0] == b'\n' || buf.len() >= max_bytes {
                break;
            }
        }
        String::from_utf8(buf).map_err(|e| format!("invalid UTF-8 on guard pipe: {e}"))
    }

    fn write_all_to_pipe(pipe: HANDLE, mut data: &[u8]) -> Result<(), String> {
        while !data.is_empty() {
            let mut written = 0u32;
            unsafe { WriteFile(pipe, Some(data), Some(&mut written), None) }
                .map_err(|e| format!("WriteFile on pipe failed: {e}"))?;
            if written == 0 {
                break;
            }
            data = &data[written as usize..];
        }
        unsafe {
            let _ = FlushFileBuffers(pipe);
        }
        Ok(())
    }

    fn close_pipe_handle(pipe: HANDLE) {
        unsafe {
            let _ = DisconnectNamedPipe(pipe);
            let _ = CloseHandle(pipe);
        }
    }

    fn run_pipe_server_loop_with<C>(
        pipe_name: &str,
        stop_flag: Arc<AtomicBool>,
        env: &dyn GuardEnv,
        mut create_pipe: C,
    ) -> Result<(), String>
    where
        C: FnMut(&str, Option<&str>) -> Result<HANDLE, String>,
    {
        let mut pending_pipe: Option<HANDLE> = None;
        while !stop_flag.load(Ordering::SeqCst) {
            let pipe = match pending_pipe.take() {
                Some(p) => p,
                None => {
                    let owner_sid = env.owner_sid();
                    create_pipe(pipe_name, owner_sid.as_deref())?
                }
            };
            let connected = match unsafe { ConnectNamedPipe(pipe, None) } {
                Ok(()) => true,
                Err(_) => unsafe { GetLastError() == ERROR_PIPE_CONNECTED },
            };

            if connected && !stop_flag.load(Ordering::SeqCst) {
                // Pre-create the next pipe instance before servicing the current
                // request so there is no gap without a listening pipe instance.
                let next_owner_sid = env.owner_sid();
                pending_pipe = create_pipe(pipe_name, next_owner_sid.as_deref()).ok();

                if let Ok(line) = read_line_from_pipe(pipe, 16 * 1024 * 1024) {
                    if !line.trim().is_empty() {
                        let response = handle_guard_request_json_line(&line, env);
                        let _ = write_all_to_pipe(pipe, response.as_bytes());
                    }
                }
            }

            close_pipe_handle(pipe);
        }

        if let Some(p) = pending_pipe.take() {
            close_pipe_handle(p);
        }
        Ok(())
    }

    /// Runs the synchronous named-pipe server loop until `stop_flag` becomes `true`.
    pub fn run_pipe_server_loop(stop_flag: Arc<AtomicBool>) -> Result<(), String> {
        let env = RealGuardEnv;
        run_pipe_server_loop_with(GUARD_PIPE_NAME, stop_flag, &env, create_acl_named_pipe)
    }

    /// Opens a dummy connection to `\\.\pipe\chronos-guard` to unblock `ConnectNamedPipe`
    /// when the Windows Service Control Manager requests `SERVICE_CONTROL_STOP`.
    pub fn unblock_pipe_server() {
        unblock_pipe_server_on(GUARD_PIPE_NAME);
    }

    fn unblock_pipe_server_on(pipe_name: &str) {
        let _ = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(pipe_name);
    }

    #[cfg(test)]
    pub(crate) fn create_test_named_pipe(
        pipe_name: &str,
        _owner_sid: Option<&str>,
    ) -> Result<HANDLE, String> {
        let pipe_w = to_wide_nul(pipe_name);
        let handle = unsafe {
            CreateNamedPipeW(
                PCWSTR(pipe_w.as_ptr()),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                PIPE_UNLIMITED_INSTANCES,
                64 * 1024,
                64 * 1024,
                0,
                None,
            )
        };
        if handle == INVALID_HANDLE_VALUE || handle.0 == 0 {
            return Err(format!("CreateNamedPipeW({pipe_name}) failed: {:?}", unsafe {
                GetLastError()
            }));
        }
        Ok(handle)
    }

    #[cfg(test)]
    pub(crate) fn run_test_pipe_server_loop(
        pipe_name: &str,
        stop_flag: Arc<AtomicBool>,
        env: &dyn GuardEnv,
    ) -> Result<(), String> {
        run_pipe_server_loop_with(pipe_name, stop_flag, env, create_test_named_pipe)
    }

    #[cfg(test)]
    pub(crate) fn unblock_test_pipe_server(pipe_name: &str) {
        unblock_pipe_server_on(pipe_name);
    }
}

// ---------------------------------------------------------------------------
// Windows Release App Watchdog (W-5)

pub const WIN_WATCHDOG_RESPAWN_MIN_INTERVAL_SECS: u64 = 20;
pub const WIN_WATCHDOG_RESPAWN_MAX_INTERVAL_SECS: u64 = 300;
pub const WIN_WATCHDOG_HEALTHY_UPTIME_SECS: u64 = 300;

/// Returns the respawn cooldown (in monotonic seconds) for `consecutive_spawns`:
/// 20 s, 40 s, 80 s, 160 s, capped at 300 s (5 min), never giving up while AB is active.
pub fn win_watchdog_cooldown_secs(consecutive_spawns: u32) -> u64 {
    if consecutive_spawns == 0 {
        return 0;
    }
    let shift = consecutive_spawns.saturating_sub(1).min(10);
    let secs = WIN_WATCHDOG_RESPAWN_MIN_INTERVAL_SECS.saturating_mul(1u64 << shift);
    secs.min(WIN_WATCHDOG_RESPAWN_MAX_INTERVAL_SECS)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WinWatchdogInput {
    pub is_dev: bool,
    pub is_dev_exe: bool,
    pub anti_cheat_active: bool,
    pub uninstalling: bool,
    pub exe_exists: bool,
    pub active_session_id: Option<u32>,
    pub app_running_in_session: bool,
    pub monotonic_now_secs: u64,
    pub last_spawn_monotonic_secs: Option<u64>,
    pub consecutive_spawns: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WinWatchdogState {
    pub last_spawn_monotonic_secs: Option<u64>,
    pub consecutive_spawns: u32,
}

impl WinWatchdogState {
    pub fn reset(&mut self) {
        self.last_spawn_monotonic_secs = None;
        self.consecutive_spawns = 0;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WinWatchdogTickInput {
    pub is_dev: bool,
    pub is_dev_exe: bool,
    pub anti_cheat_active: bool,
    pub uninstalling: bool,
    pub exe_exists: bool,
    pub active_session_id: Option<u32>,
    pub app_running_in_session: bool,
    pub monotonic_now_secs: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WinWatchdogStepOutcome {
    Relaunched { session_id: u32 },
    LaunchFailed { session_id: u32 },
    Skipped(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WinWatchdogDecision {
    Relaunch { session_id: u32 },
    Skip(&'static str),
}

/// Returns `true` when `exe` points to a dev/cargo build directory rather than an installed release.
pub fn is_dev_chronos_exe_path(exe: &Path) -> bool {
    let norm = exe.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
    norm.contains("/build/windows/")
        || norm.contains("/chronos-dev/")
        || norm.ends_with("/chronos-dev")
        || norm.contains("/target/debug/")
        || norm.contains("/target/release/")
}

/// Pure decision function for the Windows guard watchdog:
/// relaunches `chronos_app.exe --background` only in release mode with Anti-Burla active,
/// not uninstalling, an active user session present, the app not running in that session,
/// and outside the monotonic respawn cooldown.
pub fn decide_win_watchdog(input: WinWatchdogInput) -> WinWatchdogDecision {
    if input.is_dev || input.is_dev_exe {
        return WinWatchdogDecision::Skip("dev_profile");
    }
    if !input.anti_cheat_active {
        return WinWatchdogDecision::Skip("anti_cheat_inactive");
    }
    if input.uninstalling {
        return WinWatchdogDecision::Skip("uninstalling");
    }
    if !input.exe_exists {
        return WinWatchdogDecision::Skip("exe_missing");
    }
    let Some(session_id) = input.active_session_id.filter(|&id| id > 0) else {
        return WinWatchdogDecision::Skip("no_active_session");
    };
    if input.app_running_in_session {
        return WinWatchdogDecision::Skip("already_running");
    }
    let cooldown_secs = win_watchdog_cooldown_secs(input.consecutive_spawns.max(1));
    if input.last_spawn_monotonic_secs.is_some_and(|last| {
        input.monotonic_now_secs.saturating_sub(last) < cooldown_secs
    }) {
        return WinWatchdogDecision::Skip("cooldown");
    }
    WinWatchdogDecision::Relaunch { session_id }
}

/// Evaluates one watchdog tick against `state` using monotonic timestamps.
/// Updates `last_spawn_monotonic_secs` and `consecutive_spawns` only when `launch` succeeds;
/// launch failures do not record `last_spawn` so the next tick retries promptly.
pub fn step_win_watchdog<F>(
    state: &mut WinWatchdogState,
    tick: WinWatchdogTickInput,
    launch: F,
) -> WinWatchdogStepOutcome
where
    F: FnOnce(u32) -> Result<(), String>,
{
    if !tick.anti_cheat_active || tick.uninstalling {
        state.reset();
    } else if tick.app_running_in_session
        && state.last_spawn_monotonic_secs.is_some_and(|last| {
            tick.monotonic_now_secs.saturating_sub(last) >= WIN_WATCHDOG_HEALTHY_UPTIME_SECS
        })
    {
        state.reset();
    }

    match decide_win_watchdog(WinWatchdogInput {
        is_dev: tick.is_dev,
        is_dev_exe: tick.is_dev_exe,
        anti_cheat_active: tick.anti_cheat_active,
        uninstalling: tick.uninstalling,
        exe_exists: tick.exe_exists,
        active_session_id: tick.active_session_id,
        app_running_in_session: tick.app_running_in_session,
        monotonic_now_secs: tick.monotonic_now_secs,
        last_spawn_monotonic_secs: state.last_spawn_monotonic_secs,
        consecutive_spawns: state.consecutive_spawns,
    }) {
        WinWatchdogDecision::Relaunch { session_id } => match launch(session_id) {
            Ok(()) => {
                state.last_spawn_monotonic_secs = Some(tick.monotonic_now_secs);
                state.consecutive_spawns = state.consecutive_spawns.saturating_add(1);
                WinWatchdogStepOutcome::Relaunched { session_id }
            }
            Err(_) => WinWatchdogStepOutcome::LaunchFailed { session_id },
        },
        WinWatchdogDecision::Skip(reason) => WinWatchdogStepOutcome::Skipped(reason),
    }
}

#[cfg(target_os = "windows")]
mod win_watchdog {
    use super::*;
    use std::ffi::c_void;
    use std::mem::size_of;

    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::{
        DuplicateTokenEx, GetTokenInformation, SecurityImpersonation, TokenPrimary, TokenUser,
        TOKEN_ALL_ACCESS, TOKEN_QUERY, TOKEN_USER,
    };
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
    use windows::Win32::System::RemoteDesktop::{
        ProcessIdToSessionId, WTSActive, WTSEnumerateSessionsW, WTSFreeMemory,
        WTSGetActiveConsoleSessionId, WTSQueryUserToken, WTS_CURRENT_SERVER_HANDLE,
        WTS_SESSION_INFOW,
    };
    use windows::Win32::System::SystemInformation::GetTickCount64;
    use windows::Win32::System::Threading::{
        CreateProcessAsUserW, CREATE_UNICODE_ENVIRONMENT, NORMAL_PRIORITY_CLASS,
        PROCESS_INFORMATION, STARTUPINFOW,
    };
    use windows::Win32::UI::Shell::GetUserProfileDirectoryW;

    static WIN_WATCHDOG_STATE: parking_lot::Mutex<WinWatchdogState> =
        parking_lot::Mutex::new(WinWatchdogState {
            last_spawn_monotonic_secs: None,
            consecutive_spawns: 0,
        });

    fn monotonic_now_secs() -> u64 {
        // GetTickCount64 counts elapsed ms since boot (including suspend/hibernation)
        // and is immune to wall-clock, date, or timezone changes.
        unsafe { GetTickCount64() / 1000 }
    }

    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() && self.0 .0 != 0 {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    struct EnvBlockGuard(*mut c_void);
    impl Drop for EnvBlockGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = DestroyEnvironmentBlock(self.0);
                }
            }
        }
    }

    fn to_wide_nul(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn decode_utf16_nul(buf: &[u16]) -> String {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..len])
    }

    fn token_user_sid(token: HANDLE) -> Option<String> {
        let mut needed = 0u32;
        let _ = unsafe { GetTokenInformation(token, TokenUser, None, 0, &mut needed) };
        if needed == 0 {
            return None;
        }
        let mut buf = vec![0u8; needed as usize];
        unsafe {
            GetTokenInformation(
                token,
                TokenUser,
                Some(buf.as_mut_ptr() as *mut c_void),
                needed,
                &mut needed,
            )
        }
        .ok()?;
        let tu = unsafe { &*(buf.as_ptr() as *const TOKEN_USER) };
        let mut sid_w = PWSTR::null();
        unsafe { ConvertSidToStringSidW(tu.User.Sid, &mut sid_w) }.ok()?;
        if sid_w.is_null() {
            return None;
        }
        let s = unsafe { sid_w.to_string() }.ok();
        unsafe {
            let _ = LocalFree(HLOCAL(sid_w.0 as *mut c_void));
        }
        s
    }

    fn token_profile_dir(token: HANDLE) -> Option<PathBuf> {
        let mut len = 0u32;
        let _ = unsafe { GetUserProfileDirectoryW(token, PWSTR::null(), &mut len) };
        if len == 0 {
            return None;
        }
        let mut buf = vec![0u16; len as usize];
        unsafe { GetUserProfileDirectoryW(token, PWSTR(buf.as_mut_ptr()), &mut len) }.ok()?;
        let s = decode_utf16_nul(&buf);
        let trimmed = s.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(PathBuf::from(trimmed))
        }
    }

    fn find_active_user_session(owner_sid: Option<&str>) -> Option<(u32, Option<PathBuf>)> {
        let mut sess_ptr: *mut WTS_SESSION_INFOW = core::ptr::null_mut();
        let mut count = 0u32;
        unsafe { WTSEnumerateSessionsW(WTS_CURRENT_SERVER_HANDLE, 0, 1, &mut sess_ptr, &mut count) }
            .ok()?;
        if sess_ptr.is_null() {
            return None;
        }
        let mut active_ids = Vec::new();
        let slice = unsafe { core::slice::from_raw_parts(sess_ptr, count as usize) };
        for s in slice {
            if s.SessionId > 0 && s.State == WTSActive {
                active_ids.push(s.SessionId);
            }
        }
        unsafe { WTSFreeMemory(sess_ptr as *mut c_void) };
        if active_ids.is_empty() {
            return None;
        }

        let console_id = unsafe { WTSGetActiveConsoleSessionId() };
        // Prefer console session first when ordering candidates.
        active_ids.sort_by_key(|&id| if id == console_id { 0 } else { 1 });

        for session_id in active_ids {
            let mut tok = HANDLE::default();
            if unsafe { WTSQueryUserToken(session_id, &mut tok) }.is_err() {
                continue;
            }
            let _tok_guard = HandleGuard(tok);
            if let Some(expected) = owner_sid {
                let Some(sid) = token_user_sid(tok) else {
                    continue;
                };
                if !sid.trim().eq_ignore_ascii_case(expected.trim()) {
                    continue;
                }
            }
            let profile_dir = token_profile_dir(tok);
            return Some((session_id, profile_dir));
        }
        None
    }

    fn is_app_running_in_session(session_id: u32) -> bool {
        let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
            return false;
        };
        let _guard = HandleGuard(snapshot);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if unsafe { Process32FirstW(snapshot, &mut entry) }.is_err() {
            return false;
        }
        loop {
            let pid = entry.th32ProcessID;
            if pid > 4 {
                let exe_name = decode_utf16_nul(&entry.szExeFile);
                if exe_name.eq_ignore_ascii_case("chronos_app.exe") {
                    let mut proc_sess = 0u32;
                    if unsafe { ProcessIdToSessionId(pid, &mut proc_sess) }.is_ok()
                        && proc_sess == session_id
                    {
                        return true;
                    }
                }
            }
            if unsafe { Process32NextW(snapshot, &mut entry) }.is_err() {
                break;
            }
        }
        false
    }

    fn resolve_release_app_exe(profile_dir: Option<&Path>) -> Option<PathBuf> {
        if let Ok(cur) = std::env::current_exe() {
            if let Some(dir) = cur.parent() {
                let sibling = dir.join("chronos_app.exe");
                if sibling.is_file() {
                    return Some(sibling);
                }
            }
        }
        if let Some(prof) = profile_dir {
            let app_json = prof
                .join("AppData")
                .join("Local")
                .join("chronos")
                .join("app.json");
            if let Ok(raw) = std::fs::read_to_string(app_json) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                    if let Some(exe) = v.get("exe").and_then(|e| e.as_str()) {
                        let p = PathBuf::from(exe);
                        if p.is_file() {
                            return Some(p);
                        }
                    }
                }
            }
        }
        None
    }

    fn launch_app_in_session(session_id: u32, exe: &Path) -> Result<(), String> {
        let mut user_token = HANDLE::default();
        unsafe { WTSQueryUserToken(session_id, &mut user_token) }
            .map_err(|e| format!("WTSQueryUserToken(session={session_id}) failed: {e}"))?;
        let _user_guard = HandleGuard(user_token);

        let mut primary_token = HANDLE::default();
        unsafe {
            DuplicateTokenEx(
                user_token,
                TOKEN_ALL_ACCESS | TOKEN_QUERY,
                None,
                SecurityImpersonation,
                TokenPrimary,
                &mut primary_token,
            )
        }
        .map_err(|e| format!("DuplicateTokenEx(session={session_id}) failed: {e}"))?;
        let _primary_guard = HandleGuard(primary_token);

        let mut env_block: *mut c_void = core::ptr::null_mut();
        unsafe { CreateEnvironmentBlock(&mut env_block, primary_token, false) }
            .map_err(|e| format!("CreateEnvironmentBlock(session={session_id}) failed: {e}"))?;
        let _env_guard = EnvBlockGuard(env_block);

        let exe_w = to_wide_nul(&exe.to_string_lossy());
        let mut cmd_w = to_wide_nul(&format!("\"{}\" --background", exe.display()));
        let dir_w = exe
            .parent()
            .map(|p| to_wide_nul(&p.to_string_lossy()));
        let dir_ptr = dir_w
            .as_ref()
            .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr()));
        let mut desktop_w = to_wide_nul(r"winsta0\default");

        let si = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            lpDesktop: PWSTR(desktop_w.as_mut_ptr()),
            ..Default::default()
        };
        let mut pi = PROCESS_INFORMATION::default();

        unsafe {
            CreateProcessAsUserW(
                primary_token,
                PCWSTR(exe_w.as_ptr()),
                PWSTR(cmd_w.as_mut_ptr()),
                None,
                None,
                false,
                CREATE_UNICODE_ENVIRONMENT | NORMAL_PRIORITY_CLASS,
                Some(env_block),
                dir_ptr,
                &si,
                &mut pi,
            )
        }
        .map_err(|e| format!("CreateProcessAsUserW(session={session_id}) failed: {e}"))?;

        let _proc_guard = HandleGuard(pi.hProcess);
        let _thread_guard = HandleGuard(pi.hThread);
        Ok(())
    }

    fn snapshot_session_processes(session_id: u32) -> Vec<GuardProcessInfo> {
        let mut out = Vec::new();
        let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
            return out;
        };
        let _guard = HandleGuard(snapshot);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if unsafe { Process32FirstW(snapshot, &mut entry) }.is_err() {
            return out;
        }
        let my_pid = std::process::id();
        loop {
            let pid = entry.th32ProcessID;
            if pid > 4 && pid != my_pid {
                let mut proc_sess = 0u32;
                if unsafe { ProcessIdToSessionId(pid, &mut proc_sess) }.is_ok()
                    && proc_sess == session_id
                {
                    if let Ok(info) = RealGuardEnv.inspect_process(pid) {
                        out.push(info);
                    }
                }
            }
            if unsafe { Process32NextW(snapshot, &mut entry) }.is_err() {
                break;
            }
        }
        out
    }

    fn enforce_blocked_apps_in_session(session_id: u32, owner_sid: Option<&str>) -> usize {
        let patterns = RealGuardEnv.active_blocked_app_patterns();
        if patterns.is_empty() {
            return 0;
        }
        let procs = snapshot_session_processes(session_id);
        enforce_blocked_apps_for_processes(&procs, &patterns, owner_sid, session_id, |pid| {
            RealGuardEnv.kill_process(pid)
        })
    }

    pub fn ensure_windows_app_running() -> bool {
        if crate::profile::is_dev() {
            return false;
        }
        if std::env::current_exe()
            .ok()
            .is_some_and(|p| is_dev_chronos_exe_path(&p))
        {
            return false;
        }
        let store_dir = windows_program_data_dir();
        let now_secs = crate::trusted_time::system_now_secs();
        let candidate_dbs = candidate_db_paths_from_store(&store_dir);
        let anti_cheat_active =
            evaluate_and_sync_watchdog_anti_cheat_at(&store_dir, &candidate_dbs, now_secs);
        let _ = sync_rules_snapshot_from_dbs_at(&store_dir, &candidate_dbs, now_secs);
        let _ = reconcile_safeboot_keys_with(anti_cheat_active, &RealGuardEnv);
        let _ = reconcile_browser_privacy_policies_with(anti_cheat_active, &RealGuardEnv);
        let _ = check_and_log_safe_mode_with(&RealGuardEnv, anti_cheat_active, now_secs);
        if !anti_cheat_active {
            WIN_WATCHDOG_STATE.lock().reset();
            return false;
        }

        let owner_sid = RealGuardEnv.owner_sid();
        let Some((session_id, profile_dir)) = find_active_user_session(owner_sid.as_deref())
        else {
            return false;
        };

        let uninstalling = store_dir.join(".uninstalling").exists()
            || profile_dir.as_ref().is_some_and(|p| {
                p.join("AppData")
                    .join("Local")
                    .join("chronos")
                    .join(".uninstalling")
                    .exists()
            });

        let exe_opt = resolve_release_app_exe(profile_dir.as_deref());
        let is_dev_exe = exe_opt.as_ref().is_some_and(|p| is_dev_chronos_exe_path(p));
        let exe_exists = exe_opt.as_ref().is_some_and(|p| p.is_file());
        let app_running_in_session = is_app_running_in_session(session_id);
        if !uninstalling && !app_running_in_session {
            let _ = enforce_blocked_apps_in_session(session_id, owner_sid.as_deref());
        }
        let mono_now = monotonic_now_secs();
        let mut state = WIN_WATCHDOG_STATE.lock();
        match step_win_watchdog(
            &mut state,
            WinWatchdogTickInput {
                is_dev: false,
                is_dev_exe,
                anti_cheat_active,
                uninstalling,
                exe_exists,
                active_session_id: Some(session_id),
                app_running_in_session,
                monotonic_now_secs: mono_now,
            },
            |sid| {
                let exe = exe_opt
                    .as_ref()
                    .ok_or_else(|| "missing release exe".to_string())?;
                match launch_app_in_session(sid, exe) {
                    Ok(()) => {
                        eprintln!(
                            "chronos-guard watchdog: relaunched {} in session {}",
                            exe.display(),
                            sid
                        );
                        Ok(())
                    }
                    Err(e) => {
                        eprintln!("chronos-guard watchdog error: {e}");
                        Err(e)
                    }
                }
            },
        ) {
            WinWatchdogStepOutcome::Relaunched { .. } => true,
            WinWatchdogStepOutcome::LaunchFailed { .. }
            | WinWatchdogStepOutcome::Skipped(_) => false,
        }
    }
}

/// Checks whether the Windows release app must be relaunched into the active logged-in
/// user session (when Anti-Burla is active) and spawns `chronos_app.exe --background`.
#[cfg(target_os = "windows")]
pub fn ensure_windows_app_running() -> bool {
    win_watchdog::ensure_windows_app_running()
}

// ---------------------------------------------------------------------------
// Unit tests (run on Linux and Windows)

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn build_fake_xpi_bytes(signed: bool) -> Vec<u8> {
        let mut bytes = b"PK\x03\x04manifest.json{\"version\":\"1.1.0\"}".to_vec();
        if signed {
            bytes.extend_from_slice(b"META-INF/mozilla.rsaPKCS7_SIGNATURE");
        }
        bytes
    }

    use std::collections::HashMap;

    #[derive(Default)]
    struct FakeGuardEnv {
        hosts_file: PathBuf,
        store: PathBuf,
        ff_dirs: Vec<PathBuf>,
        owner_sid: Option<String>,
        owner_session: Option<u32>,
        processes: HashMap<u32, GuardProcessInfo>,
        blocked_patterns: Vec<String>,
        flushed_dns: RefCell<usize>,
        killed_pids: RefCell<Vec<u32>>,
        admin_system: Option<super::super::admin_contract::tests::FakeWinAdminSystem>,
        anti_cheat: (bool, Option<String>),
        safeboot_keys: RefCell<HashMap<String, String>>,
        sc_calls: RefCell<Vec<Vec<String>>>,
        cleanboot: i32,
        boot_id: String,
        tamper_events: RefCell<Vec<(i64, String, String)>>,
    }

    impl GuardEnv for FakeGuardEnv {
        fn hosts_path(&self) -> PathBuf {
            self.hosts_file.clone()
        }
        fn store_dir(&self) -> PathBuf {
            self.store.clone()
        }
        fn default_firefox_dirs(&self) -> Vec<PathBuf> {
            self.ff_dirs.clone()
        }
        fn flush_dns(&self) -> Result<(), String> {
            *self.flushed_dns.borrow_mut() += 1;
            Ok(())
        }
        fn inspect_process(&self, pid: u32) -> Result<GuardProcessInfo, String> {
            self.processes
                .get(&pid)
                .cloned()
                .ok_or_else(|| format!("process {pid} not found"))
        }
        fn active_blocked_app_patterns(&self) -> Vec<String> {
            self.blocked_patterns.clone()
        }
        fn kill_process(&self, pid: u32) -> Result<(), String> {
            if pid == 9999 {
                return Err("process not found".to_string());
            }
            self.killed_pids.borrow_mut().push(pid);
            Ok(())
        }
        fn owner_sid(&self) -> Option<String> {
            self.owner_sid.clone()
        }
        fn owner_session_id(&self) -> Option<u32> {
            self.owner_session
        }
        fn anti_cheat_status(&self) -> (bool, Option<String>) {
            self.anti_cheat.clone()
        }
        fn admin_system(&self) -> Option<&dyn super::super::admin_contract::WinAdminSystem> {
            self.admin_system
                .as_ref()
                .map(|s| s as &dyn super::super::admin_contract::WinAdminSystem)
        }
        fn read_safeboot_default(&self, subkey: &str) -> Result<Option<String>, String> {
            Ok(self.safeboot_keys.borrow().get(subkey).cloned())
        }
        fn write_safeboot_default(&self, subkey: &str, value: &str) -> Result<(), String> {
            self.safeboot_keys
                .borrow_mut()
                .insert(subkey.to_string(), value.to_string());
            Ok(())
        }
        fn delete_safeboot_key(&self, subkey: &str) -> Result<(), String> {
            self.safeboot_keys.borrow_mut().remove(subkey);
            Ok(())
        }
        fn run_sc(&self, args: &[String]) -> Result<(), String> {
            self.sc_calls.borrow_mut().push(args.to_vec());
            Ok(())
        }
        fn cleanboot_metric(&self) -> i32 {
            self.cleanboot
        }
        fn boot_id(&self) -> String {
            self.boot_id.clone()
        }
        fn log_tamper_event(&self, now_utc: i64, kind: &str, detail: &str) -> bool {
            self.tamper_events
                .borrow_mut()
                .push((now_utc, kind.to_string(), detail.to_string()));
            true
        }
    }

    #[test]
    fn sid_validation_and_pipe_sddl_generation() {
        assert!(is_valid_windows_sid("S-1-5-21-3623811015-3361044348-30300820-1013"));
        assert!(is_valid_windows_sid("S-1-5-18"));
        assert!(!is_valid_windows_sid(""));
        assert!(!is_valid_windows_sid("S-2-5-18"));
        assert!(!is_valid_windows_sid("S-1-5-21-abc"));
        assert!(!is_valid_windows_sid("S-1-5-21-100)(A;;GA;;;WD"));

        let sddl_owner =
            build_pipe_sddl(Some("S-1-5-21-3623811015-3361044348-30300820-1013")).unwrap();
        assert_eq!(
            sddl_owner,
            "D:P(A;;GA;;;SY)(A;;GRGW;;;S-1-5-21-3623811015-3361044348-30300820-1013)"
        );
        assert!(!sddl_owner.contains(";;;IU)"));
        assert!(!sddl_owner.contains(";;;BA)"));

        // S1: Missing, empty, or invalid owner SID must fail and never fall back to IU/BA.
        assert!(build_pipe_sddl(None).is_err());
        assert!(build_pipe_sddl(Some("")).is_err());
        assert!(build_pipe_sddl(Some("   ")).is_err());
        assert!(build_pipe_sddl(Some("invalid-sid")).is_err());

        let conf = "# Guard config\nOWNER_SID=\"S-1-5-21-111-222-333-1001\"\n";
        assert_eq!(
            parse_owner_sid_from_conf(conf).as_deref(),
            Some("S-1-5-21-111-222-333-1001")
        );
    }

    #[test]
    fn hosts_block_assembly_application_and_removal_preserve_user_entries() {
        let initial = "# Copyright (c) Microsoft Corp.\r\n127.0.0.1 localhost\r\n::1 localhost\r\n10.0.0.5 intranet.corp\r\n";
        let domains = vec![
            "https://www.YouTube.com/watch?v=1".to_string(),
            "instagram.com".to_string(),
            "localhost".to_string(),
            "127.0.0.1".to_string(),
            "invalid host name".to_string(),
        ];

        let applied = apply_hosts_block(initial, &domains);
        assert!(applied.contains("10.0.0.5 intranet.corp\r\n"));
        assert!(applied.contains(HOSTS_BEGIN_MARKER));
        assert!(applied.contains(HOSTS_END_MARKER));
        assert!(applied.contains("0.0.0.0 instagram.com\r\n"));
        assert!(applied.contains(":: instagram.com\r\n"));
        assert!(applied.contains("0.0.0.0 www.instagram.com\r\n"));
        assert!(applied.contains("0.0.0.0 youtube.com\r\n"));
        assert!(applied.contains("0.0.0.0 www.youtube.com\r\n"));

        let parsed = parse_hosts_block_domains(&applied);
        assert_eq!(
            parsed,
            vec![
                "instagram.com".to_string(),
                "www.instagram.com".to_string(),
                "www.youtube.com".to_string(),
                "youtube.com".to_string(),
            ]
        );

        // Re-applying with a different set replaces the block idempotently without duplicating markers.
        let updated = apply_hosts_block(&applied, &["reddit.com".to_string()]);
        assert_eq!(updated.matches(HOSTS_BEGIN_MARKER).count(), 1);
        assert_eq!(updated.matches(HOSTS_END_MARKER).count(), 1);
        assert!(!updated.contains("instagram.com"));
        assert!(updated.contains("0.0.0.0 reddit.com\r\n"));
        assert!(updated.contains("0.0.0.0 www.reddit.com\r\n"));

        // Passing empty domains removes the Chronos block and restores the original content.
        let cleared = apply_hosts_block(&updated, &[]);
        assert!(!cleared.contains(HOSTS_BEGIN_MARKER));
        assert!(!cleared.contains(HOSTS_END_MARKER));
        assert!(!cleared.contains("reddit.com"));
        assert_eq!(cleared, initial);
    }

    #[test]
    fn firefox_policies_json_and_signed_xpi_staging() {
        let tmp = std::env::temp_dir().join(format!("chronos_win_w2_ff_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let unsigned_xpi = tmp.join("unsigned.xpi");
        std::fs::write(&unsigned_xpi, build_fake_xpi_bytes(false)).unwrap();
        assert!(!xpi_file_has_mozilla_signature(&unsigned_xpi));

        let signed_xpi = tmp.join("signed.xpi");
        std::fs::write(&signed_xpi, build_fake_xpi_bytes(true)).unwrap();
        assert!(xpi_file_has_mozilla_signature(&signed_xpi));

        let store_dir = tmp.join("ProgramData_Chronos");
        // Unsigned XPI must be rejected.
        assert!(stage_versioned_xpi(&unsigned_xpi, &store_dir).is_err());

        // Signed XPI is staged under a content-hashed filename.
        let staged = stage_versioned_xpi(&signed_xpi, &store_dir).unwrap();
        assert!(staged.is_file());
        let fname = staged.file_name().unwrap().to_str().unwrap();
        assert!(fname.starts_with("chronos-") && fname.ends_with(".xpi"));

        let cfg = FirefoxPolicyConfig {
            addon_id: FIREFOX_ADDON_ID.to_string(),
            xpi_install_url: Some(r"C:\ProgramData\Chronos\chronos-123456abcdef.xpi".to_string()),
            disable_private_browsing: true,
            doh_provider_url: Some("https://family.cloudflare-dns.com/dns-query".to_string()),
            ca_cert_path: None,
            pac_file_url: None,
        };
        let rendered = render_firefox_policies_json(&cfg);
        let parsed: serde_json::Value = serde_json::from_str(&rendered).unwrap();
        assert_eq!(
            parsed["policies"]["ExtensionSettings"][FIREFOX_ADDON_ID]["installation_mode"],
            "force_installed"
        );
        assert_eq!(
            parsed["policies"]["ExtensionSettings"][FIREFOX_ADDON_ID]["install_url"],
            "file:///C:/ProgramData/Chronos/chronos-123456abcdef.xpi"
        );
        assert_eq!(
            parsed["policies"]["ExtensionSettings"][FIREFOX_ADDON_ID]["private_browsing"],
            true
        );
        assert_eq!(parsed["policies"]["DisablePrivateBrowsing"], true);
        assert_eq!(
            parsed["policies"]["DNSOverHTTPS"]["ProviderURL"],
            "https://family.cloudflare-dns.com/dns-query"
        );
        assert_eq!(
            parsed["policies"]["DNSOverHTTPS"]["Locked"],
            true
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn firefox_policy_xpi_resolution_errors_and_escaped_file_url() {
        let tmp = std::env::temp_dir().join(format!("chronos_win_fx_url_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let store_empty = tmp.join("empty_store");
        let ff_dir = tmp.join("Mozilla Firefox");
        std::fs::create_dir_all(&store_empty).unwrap();
        std::fs::create_dir_all(&ff_dir).unwrap();

        let make_env = |store_path: PathBuf| FakeGuardEnv {
            hosts_file: tmp.join("hosts"),
            store: store_path,
            ff_dirs: vec![ff_dir.clone()],
            owner_sid: Some("S-1-5-21-100-200-300-1001".to_string()),
            owner_session: Some(1),
            processes: HashMap::new(),
            blocked_patterns: vec![],
            flushed_dns: RefCell::new(0),
            killed_pids: RefCell::new(Vec::new()),
            admin_system: None,
            ..Default::default()
        };

        let policy_file = ff_dir.join("distribution").join("policies.json");

        // 1. Empty / whitespace xpi_path + empty store -> error, no policies.json
        for raw_xpi in [None, Some(""), Some("   ")] {
            let resp = handle_guard_request_with(
                GuardRequest::ApplyFirefoxPolicy {
                    install_dirs: vec![ff_dir.to_string_lossy().into_owned()],
                    xpi_path: raw_xpi.map(str::to_string),
                    block_private_browsing: true,
                    doh_provider_url: None,
                    ca_cert_path: None,
                    pac_file_url: None,
                    remove: false,
                },
                &make_env(store_empty.clone()),
            );
            assert!(!resp.ok, "expected failure for xpi_path={raw_xpi:?}");
            assert!(
                resp.message
                    .as_deref()
                    .unwrap_or("")
                    .contains("missing signed Firefox XPI"),
                "unexpected message: {:?}",
                resp.message
            );
            assert!(!policy_file.exists());
        }

        // 2. Non-existent xpi_path -> clear error, no policies.json
        let missing_xpi = tmp.join("nao_existe.xpi");
        let missing_resp = handle_guard_request_with(
            GuardRequest::ApplyFirefoxPolicy {
                install_dirs: vec![ff_dir.to_string_lossy().into_owned()],
                xpi_path: Some(missing_xpi.to_string_lossy().into_owned()),
                block_private_browsing: true,
                doh_provider_url: None,
                ca_cert_path: None,
                pac_file_url: None,
                remove: false,
            },
            &make_env(store_empty),
        );
        assert!(!missing_resp.ok);
        let msg = missing_resp.message.unwrap_or_default();
        assert!(
            msg.contains("nao_existe.xpi") || msg.contains("failed reading XPI"),
            "expected clear error mentioning missing path, got: {msg}"
        );
        assert!(!policy_file.exists());

        // 3. XPI in store_dir with spaces & accents -> force_installed with valid escaped file:/// URL
        let store_special = tmp.join("ProgramData Café Área");
        std::fs::create_dir_all(&store_special).unwrap();
        std::fs::write(
            store_special.join("chronos-signed.xpi"),
            build_fake_xpi_bytes(true),
        )
        .unwrap();

        let ok_resp = handle_guard_request_with(
            GuardRequest::ApplyFirefoxPolicy {
                install_dirs: vec![ff_dir.to_string_lossy().into_owned()],
                xpi_path: None,
                block_private_browsing: true,
                doh_provider_url: None,
                ca_cert_path: None,
                pac_file_url: None,
                remove: false,
            },
            &make_env(store_special),
        );
        assert!(ok_resp.ok, "unexpected error: {:?}", ok_resp.message);
        assert!(policy_file.is_file());

        let parsed: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&policy_file).unwrap()).unwrap();
        let addon = &parsed["policies"]["ExtensionSettings"][FIREFOX_ADDON_ID];
        assert_eq!(addon["installation_mode"], "force_installed");
        let install_url = addon["install_url"].as_str().unwrap();
        assert!(install_url.starts_with("file:///"), "url={install_url}");
        assert!(!install_url.contains(' '), "unencoded space in {install_url}");
        assert!(!install_url.contains('é'), "unencoded accent in {install_url}");
        assert!(install_url.contains("%20"), "expected %20 in {install_url}");
        assert!(install_url.contains("%C3%A9"), "expected %C3%A9 in {install_url}");
        assert!(install_url.ends_with(".xpi"), "url={install_url}");

        // 4. Direct Windows path conversion escapes spaces and accents while preserving drive colon
        assert_eq!(
            windows_path_to_file_url(
                r"C:\ProgramData\Chronos Café\Área 1\chronos-123456abcdef.xpi"
            ),
            "file:///C:/ProgramData/Chronos%20Caf%C3%A9/%C3%81rea%201/chronos-123456abcdef.xpi"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn guard_ipc_protocol_roundtrip_and_dispatch() {
        let tmp = std::env::temp_dir().join(format!("chronos_win_w2_ipc_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let store = tmp.join("ProgramData");
        let ff_dir = tmp.join("Mozilla Firefox");
        std::fs::create_dir_all(&store).unwrap();
        std::fs::create_dir_all(&ff_dir).unwrap();

        let signed_xpi = store.join("chronos-signed.xpi");
        std::fs::write(&signed_xpi, build_fake_xpi_bytes(true)).unwrap();

        let hosts_file = tmp.join("hosts");
        std::fs::write(&hosts_file, "127.0.0.1 localhost\r\n").unwrap();

        let owner_sid = "S-1-5-21-100-200-300-1001".to_string();
        let mut processes = HashMap::new();
        processes.insert(
            4321,
            GuardProcessInfo {
                pid: 4321,
                exe_path: PathBuf::from(r"C:\Users\Alice\AppData\Local\Discord\app-1.0.9000\Discord.exe"),
                user_sid: Some(owner_sid.clone()),
                session_id: 1,
                is_critical_or_protected: false,
            },
        );

        let env = FakeGuardEnv {
            hosts_file: hosts_file.clone(),
            store: store.clone(),
            ff_dirs: vec![ff_dir.clone()],
            owner_sid: Some(owner_sid),
            owner_session: Some(1),
            processes,
            blocked_patterns: vec!["discord".to_string()],
            flushed_dns: RefCell::new(0),
            killed_pids: RefCell::new(Vec::new()),
            admin_system: None,
            ..Default::default()
        };

        // 1. apply_hosts
        let req_line = r#"{"cmd":"apply_hosts","domains":["tiktok.com","x.com"]}"#;
        let resp_line = handle_guard_request_json_line(req_line, &env);
        let resp: GuardResponse = serde_json::from_str(resp_line.trim()).unwrap();
        assert!(resp.ok);
        assert_eq!(*env.flushed_dns.borrow(), 1);
        assert!(std::fs::read_to_string(&hosts_file)
            .unwrap()
            .contains("0.0.0.0 tiktok.com"));

        // 2. apply_firefox_policy
        let ff_req = GuardRequest::ApplyFirefoxPolicy {
            install_dirs: vec![ff_dir.to_string_lossy().into_owned()],
            xpi_path: None,
            block_private_browsing: true,
            doh_provider_url: None,
            ca_cert_path: None,
            pac_file_url: None,
            remove: false,
        };
        let ff_resp = handle_guard_request_with(ff_req, &env);
        assert!(ff_resp.ok);
        let policy_file = ff_dir.join("distribution").join("policies.json");
        assert!(policy_file.is_file());
        let policy_txt = std::fs::read_to_string(&policy_file).unwrap();
        assert!(policy_txt.contains(FIREFOX_ADDON_ID));

        // 3. kill_process
        let kill_resp_line =
            handle_guard_request_json_line(r#"{"cmd":"kill_process","pid":4321}"#, &env);
        let kill_resp: GuardResponse = serde_json::from_str(kill_resp_line.trim()).unwrap();
        assert!(kill_resp.ok);
        assert_eq!(*env.killed_pids.borrow(), vec![4321]);

        // System PID 4 must be rejected.
        let sys_kill: GuardResponse = serde_json::from_str(
            handle_guard_request_json_line(r#"{"cmd":"kill_process","pid":4}"#, &env).trim(),
        )
        .unwrap();
        assert!(!sys_kill.ok);

        // 4. status
        let status_resp: GuardResponse = serde_json::from_str(
            handle_guard_request_json_line(r#"{"cmd":"status"}"#, &env).trim(),
        )
        .unwrap();
        assert!(status_resp.ok);
        let st = status_resp.status.unwrap();
        assert!(st.running);
        assert!(st.hosts_active);
        assert_eq!(st.hosts_domains_count, 4); // tiktok.com, www.tiktok.com, x.com, www.x.com
        assert_eq!(st.firefox_policies_applied.len(), 1);
        assert_eq!(
            st.owner_sid.as_deref(),
            Some("S-1-5-21-100-200-300-1001")
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn terminate_pid_with_fallback_escalates_to_guard_only_on_direct_failure() {
        let mut direct_calls = Vec::new();
        let mut guard_calls = Vec::new();

        // Protected PIDs (<= 4 or self) do nothing.
        assert!(terminate_pid_with_fallback(
            4,
            1000,
            |p| {
                direct_calls.push(p);
                Ok(())
            },
            |p| {
                guard_calls.push(p);
                Ok(())
            }
        )
        .is_ok());
        assert!(direct_calls.is_empty() && guard_calls.is_empty());

        // Normal user process: direct TerminateProcess succeeds -> guard not called.
        assert!(terminate_pid_with_fallback(
            2000,
            1000,
            |p| {
                direct_calls.push(p);
                Ok(())
            },
            |p| {
                guard_calls.push(p);
                Ok(())
            }
        )
        .is_ok());
        assert_eq!(direct_calls, vec![2000]);
        assert!(guard_calls.is_empty());

        // Elevated process: direct OpenProcess fails with Access Denied -> escalates to guard.
        assert!(terminate_pid_with_fallback(
            3000,
            1000,
            |p| {
                direct_calls.push(p);
                Err("Access is denied (0x80070005)".to_string())
            },
            |p| {
                guard_calls.push(p);
                Ok(())
            }
        )
        .is_ok());
        assert_eq!(direct_calls, vec![2000, 3000]);
        assert_eq!(guard_calls, vec![3000]);
    }

    #[test]
    fn security_s1_and_s2_pipe_acl_and_kill_process_restrictions_in_fake_env() {
        let owner_sid = "S-1-5-21-1111-2222-3333-1001".to_string();
        let other_sid = "S-1-5-21-1111-2222-3333-1002".to_string();
        let system_sid = "S-1-5-18".to_string();

        let mut processes = HashMap::new();
        // 1) Critical / system processes (csrss, lsass, wininit, svchost, Defender MsMpEng)
        processes.insert(
            600,
            GuardProcessInfo {
                pid: 600,
                exe_path: PathBuf::from(r"C:\Windows\System32\csrss.exe"),
                user_sid: Some(system_sid.clone()),
                session_id: 0,
                is_critical_or_protected: true,
            },
        );
        processes.insert(
            700,
            GuardProcessInfo {
                pid: 700,
                exe_path: PathBuf::from(r"C:\Windows\System32\lsass.exe"),
                user_sid: Some(system_sid.clone()),
                session_id: 0,
                is_critical_or_protected: true,
            },
        );
        processes.insert(
            800,
            GuardProcessInfo {
                pid: 800,
                exe_path: PathBuf::from(r"C:\ProgramData\Microsoft\Windows Defender\Platform\MsMpEng.exe"),
                user_sid: Some(system_sid),
                session_id: 0,
                is_critical_or_protected: false,
            },
        );
        // Spoofed system binary or critical process inside owner's session
        processes.insert(
            900,
            GuardProcessInfo {
                pid: 900,
                exe_path: PathBuf::from(r"C:\Windows\System32\wininit.exe"),
                user_sid: Some(owner_sid.clone()),
                session_id: 1,
                is_critical_or_protected: false,
            },
        );
        processes.insert(
            950,
            GuardProcessInfo {
                pid: 950,
                exe_path: PathBuf::from(r"C:\Games\Hades\Hades.exe"),
                user_sid: Some(owner_sid.clone()),
                session_id: 1,
                is_critical_or_protected: true,
            },
        );
        // 2) Blocked app running in another user's session / under another user SID
        processes.insert(
            1200,
            GuardProcessInfo {
                pid: 1200,
                exe_path: PathBuf::from(r"C:\Games\Hades\Hades.exe"),
                user_sid: Some(other_sid),
                session_id: 1,
                is_critical_or_protected: false,
            },
        );
        processes.insert(
            1300,
            GuardProcessInfo {
                pid: 1300,
                exe_path: PathBuf::from(r"C:\Games\Hades\Hades.exe"),
                user_sid: Some(owner_sid.clone()),
                session_id: 2, // wrong interactive session
                is_critical_or_protected: false,
            },
        );
        processes.insert(
            1400,
            GuardProcessInfo {
                pid: 1400,
                exe_path: PathBuf::from(r"C:\Games\Hades\Hades.exe"),
                user_sid: Some(owner_sid.clone()),
                session_id: 0, // Session 0 services
                is_critical_or_protected: false,
            },
        );
        // 3) Unblocked app in owner's session (not matching any active block rule)
        processes.insert(
            1500,
            GuardProcessInfo {
                pid: 1500,
                exe_path: PathBuf::from(r"C:\Users\Alice\AppData\Local\Programs\Microsoft VS Code\Code.exe"),
                user_sid: Some(owner_sid.clone()),
                session_id: 1,
                is_critical_or_protected: false,
            },
        );
        // 4) Legitimate blocked app in owner's session matching active rule ("hades.exe")
        processes.insert(
            1600,
            GuardProcessInfo {
                pid: 1600,
                exe_path: PathBuf::from(r"C:\Games\Hades\Hades.exe"),
                user_sid: Some(owner_sid.clone()),
                session_id: 1,
                is_critical_or_protected: false,
            },
        );

        // S1 check with FakeGuardEnv: without owner_sid, pipe SDDL and kill_process both fail
        let env_no_owner = FakeGuardEnv {
            hosts_file: PathBuf::new(),
            store: PathBuf::new(),
            ff_dirs: Vec::new(),
            owner_sid: None,
            owner_session: Some(1),
            processes: processes.clone(),
            blocked_patterns: vec!["hades".to_string()],
            flushed_dns: RefCell::new(0),
            killed_pids: RefCell::new(Vec::new()),
            admin_system: None,
            ..Default::default()
        };
        assert!(ensure_pipe_sddl_for_env(&env_no_owner).is_err());
        assert!(!handle_guard_request_with(GuardRequest::KillProcess { pid: 1600 }, &env_no_owner).ok);
        assert!(env_no_owner.killed_pids.borrow().is_empty());

        // Active rules extraction: even if a rule maliciously lists csrss/lsass/msmpeng, only blocked
        // non-whitelisted app rules are extracted and protected executables are never killed.
        let rules = vec![
            crate::engine::SiteStatusItem {
                entity_id: "rule_hades".to_string(),
                display_name: "Hades".to_string(),
                target_type: "APP".to_string(),
                pattern: "hades.exe,csrss.exe,msmpeng.exe".to_string(),
                daily_quota_seconds: 1800,
                consumed_seconds: 1800,
                remaining_seconds: 0,
                is_blocked: true,
                emergency_tokens_remaining: 0,
                is_weekend: false,
                weekend_quota_seconds: None,
                breath_seconds: 0,
                is_active_day: true,
                is_whitelisted: false,
            },
            crate::engine::SiteStatusItem {
                entity_id: "rule_code".to_string(),
                display_name: "Code".to_string(),
                target_type: "APP".to_string(),
                pattern: "Code.exe".to_string(),
                daily_quota_seconds: 3600,
                consumed_seconds: 600,
                remaining_seconds: 3000,
                is_blocked: false, // NOT blocked currently
                emergency_tokens_remaining: 2,
                is_weekend: false,
                weekend_quota_seconds: None,
                breath_seconds: 0,
                is_active_day: true,
                is_whitelisted: false,
            },
        ];
        let active_patterns = extract_blocked_app_patterns(&rules, &[]);
        assert!(active_patterns.contains(&"hades.exe".to_string()));
        assert!(!active_patterns.contains(&"code.exe".to_string()));

        let env = FakeGuardEnv {
            hosts_file: PathBuf::new(),
            store: PathBuf::new(),
            ff_dirs: Vec::new(),
            owner_sid: Some(owner_sid.clone()),
            owner_session: Some(1),
            processes,
            blocked_patterns: active_patterns,
            flushed_dns: RefCell::new(0),
            killed_pids: RefCell::new(Vec::new()),
            admin_system: None,
            ..Default::default()
        };

        // S1 with valid owner SID succeeds and restricts strictly to SY + owner_sid
        let sddl = ensure_pipe_sddl_for_env(&env).unwrap();
        assert_eq!(sddl, format!("D:P(A;;GA;;;SY)(A;;GRGW;;;{owner_sid})"));

        // S2: all invalid/critical/protected/wrong-session/wrong-user/unblocked PIDs must be rejected
        for forbidden_pid in [0, 4, 600, 700, 800, 900, 950, 1200, 1300, 1400, 1500] {
            let resp = handle_guard_request_with(GuardRequest::KillProcess { pid: forbidden_pid }, &env);
            assert!(
                !resp.ok,
                "PID {forbidden_pid} should have been rejected, got: {resp:?}"
            );
        }
        assert!(env.killed_pids.borrow().is_empty());

        // S2: PID 1600 (owner's session, owner SID, non-critical, matches active blocked rule) is terminated
        let ok_resp = handle_guard_request_with(GuardRequest::KillProcess { pid: 1600 }, &env);
        assert!(ok_resp.ok, "expected PID 1600 to be terminated: {ok_resp:?}");
        assert_eq!(*env.killed_pids.borrow(), vec![1600]);
    }

    #[test]
    fn guard_conf_generation_roundtrip_and_invalid_sid_rejection() {
        let sid = "S-1-5-21-3623811015-3361044348-30300820-1013";
        let db = r"C:\Users\Alice\Documents\chronos.db";
        let conf = render_guard_conf(sid, Some(db), Some(1)).unwrap();
        assert!(conf.contains("OWNER_SID=\"S-1-5-21-3623811015-3361044348-30300820-1013\"\r\n"));
        assert!(conf.contains("DB_PATH=\"C:\\Users\\Alice\\Documents\\chronos.db\"\r\n"));
        assert!(conf.contains("OWNER_SESSION_ID=\"1\"\r\n"));

        assert_eq!(parse_owner_sid_from_conf(&conf).as_deref(), Some(sid));
        assert_eq!(parse_conf_value(&conf, "DB_PATH").as_deref(), Some(db));
        assert_eq!(
            parse_conf_value(&conf, "OWNER_SESSION_ID").as_deref(),
            Some("1")
        );

        // Pipe SDDL can be built directly from the parsed owner SID.
        let sddl = build_pipe_sddl(parse_owner_sid_from_conf(&conf).as_deref()).unwrap();
        assert_eq!(sddl, format!("D:P(A;;GA;;;SY)(A;;GRGW;;;{sid})"));

        // Invalid or empty SID must be rejected when generating guard.conf.
        assert!(render_guard_conf("", Some(db), None).is_err());
        assert!(render_guard_conf("not-a-sid", Some(db), None).is_err());
        assert!(render_guard_conf("S-1-5-21-100)(A;;GA;;;WD", None, None).is_err());

        let tmp = std::env::temp_dir().join(format!("chronos_win_w4a_conf_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let written_path = write_guard_conf_at(&tmp, sid, Some(db), None).unwrap();
        assert_eq!(written_path, tmp.join("guard.conf"));
        let disk_txt = std::fs::read_to_string(&written_path).unwrap();
        assert_eq!(parse_owner_sid_from_conf(&disk_txt).as_deref(), Some(sid));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn service_command_line_and_sc_exe_arguments() {
        let exe = Path::new(r"C:\Program Files\Chronos\chronos_guard_win.exe");
        let cmdline = format_guard_service_command_line(exe);
        assert_eq!(
            cmdline,
            r#""C:\Program Files\Chronos\chronos_guard_win.exe" --service"#
        );

        let create_args = build_sc_create_service_args(exe);
        assert_eq!(
            create_args,
            vec![
                "create",
                "chronos-guard",
                "binPath=",
                r#""C:\Program Files\Chronos\chronos_guard_win.exe" --service"#,
                "start=",
                "auto",
                "obj=",
                "LocalSystem",
                "DisplayName=",
                "Chronos Guard",
            ]
        );

        let config_args = build_sc_config_service_args(exe);
        assert_eq!(config_args[0], "config");
        assert_eq!(config_args[1], "chronos-guard");

        let failure_args = build_sc_failure_service_args();
        assert_eq!(
            failure_args,
            vec![
                "failure",
                "chronos-guard",
                "reset=",
                "86400",
                "actions=",
                "restart/5000/restart/5000/restart/5000",
            ]
        );
        assert_eq!(build_sc_start_service_args(), vec!["start", "chronos-guard"]);
        assert_eq!(build_sc_stop_service_args(), vec!["stop", "chronos-guard"]);
        assert_eq!(
            build_sc_delete_service_args(),
            vec!["delete", "chronos-guard"]
        );
    }

    #[test]
    fn anti_cheat_status_evaluation_db_query_and_uninstall_refusal() {
        assert_eq!(evaluate_anti_cheat_status(None, None, 1000), (false, None));
        assert_eq!(
            evaluate_anti_cheat_status(Some("OFF"), Some(9999), 1000),
            (false, None)
        );
        assert_eq!(
            evaluate_anti_cheat_status(Some("challenge"), None, 1000),
            (true, Some("CHALLENGE".to_string()))
        );
        assert_eq!(
            evaluate_anti_cheat_status(Some("NUKE"), Some(2000), 1000),
            (true, Some("NUKE".to_string()))
        );
        assert_eq!(
            evaluate_anti_cheat_status(Some("NUKE"), Some(1000), 1000),
            (false, None)
        );

        let tmp = std::env::temp_dir().join(format!("chronos_win_w4a_ac_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let db_path = tmp.join("chronos.db");

        {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            conn.execute(
                "CREATE TABLE app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_utc INTEGER)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('anti_cheat_mode', 'CHALLENGE', 100)",
                [],
            )
            .unwrap();
        }

        let (active, mode) = check_db_anti_cheat_status_at(&db_path, 500);
        assert!(active);
        assert_eq!(mode.as_deref(), Some("CHALLENGE"));

        let active_status = GuardStatusPayload {
            running: true,
            version: GUARD_VERSION.to_string(),
            hosts_active: false,
            hosts_domains_count: 0,
            firefox_policies_applied: Vec::new(),
            owner_sid: Some("S-1-5-21-1-2-3-1001".to_string()),
            anti_cheat_active: active,
            anti_cheat_mode: mode,
            anti_cheat_unreadable: None,
            anti_cheat_status: Some("active".to_string()),
            uninstall_allowed: Some(false),
            ..Default::default()
        };
        assert!(validate_uninstall_allowed(&active_status).is_err());

        {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            conn.execute(
                "UPDATE app_config SET value = 'OFF' WHERE key = 'anti_cheat_mode'",
                [],
            )
            .unwrap();
        }
        let (active_after, mode_after) = check_db_anti_cheat_status_at(&db_path, 500);
        assert!(!active_after);
        assert!(mode_after.is_none());

        let inactive_status = GuardStatusPayload {
            anti_cheat_active: active_after,
            anti_cheat_mode: mode_after,
            ..active_status
        };
        assert!(validate_uninstall_allowed(&inactive_status).is_ok());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn uninstall_decision_function_covers_active_inactive_and_unreadable_fail_closed() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // Pure decision function: active and unreadable states MUST be refused.
        let active = AntiCheatUninstallState::Active {
            mode: "CHALLENGE".to_string(),
        };
        let inactive = AntiCheatUninstallState::Inactive;
        let unreadable = AntiCheatUninstallState::Unreadable {
            reason: "banco corrompido ou inacessível".to_string(),
        };

        assert!(decide_uninstall_allowed(&active).is_err());
        assert!(decide_uninstall_allowed(&inactive).is_ok());
        assert!(decide_uninstall_allowed(&unreadable).is_err());

        // Validate uninstall allowed with GuardStatusPayload
        let unreadable_status = GuardStatusPayload {
            running: false,
            version: GUARD_VERSION.to_string(),
            hosts_active: false,
            hosts_domains_count: 0,
            firefox_policies_applied: Vec::new(),
            owner_sid: None,
            anti_cheat_active: false,
            anti_cheat_mode: None,
            anti_cheat_unreadable: Some("permissão negada".to_string()),
            anti_cheat_status: Some("unreadable".to_string()),
            uninstall_allowed: Some(false),
            ..Default::default()
        };
        assert!(validate_uninstall_allowed(&unreadable_status).is_err());

        // Verify direct inspection from store_dir with guard.conf and SQLite
        let tmp = std::env::temp_dir().join(format!("chronos_win_w4a_store_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let empty_users = crate::platform::windows::admin_contract::tests::TempDirGuard::new(
            "chronos_w4a_empty_users",
        );
        let _roots = DbRootsGuard::isolated_empty(empty_users.path());

        // 1. Clean store_dir with no DB or guard.conf (e.g. never installed/created)
        let clean_state = check_uninstall_anti_cheat_from_store_dir(&tmp);
        assert_eq!(clean_state, AntiCheatUninstallState::Inactive);
        assert!(decide_uninstall_allowed(&clean_state).is_ok());

        // 2. Point guard.conf to an active DB
        let db_path = tmp.join("test_chronos.db");
        {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            conn.execute(
                "CREATE TABLE app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_utc INTEGER)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('anti_cheat_mode', 'CHALLENGE', 100)",
                [],
            )
            .unwrap();
        }
        let conf_content = format!("OWNER_SID=\"S-1-5-21-1\"\nDB_PATH=\"{}\"\n", db_path.display());
        std::fs::write(tmp.join("guard.conf"), conf_content.as_bytes()).unwrap();

        let active_state = check_uninstall_anti_cheat_from_store_dir(&tmp);
        assert!(matches!(active_state, AntiCheatUninstallState::Active { .. }));
        assert!(decide_uninstall_allowed(&active_state).is_err());

        // 3. Update DB to OFF -> Inactive
        {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            conn.execute(
                "UPDATE app_config SET value = 'OFF' WHERE key = 'anti_cheat_mode'",
                [],
            )
            .unwrap();
        }
        let inactive_state = check_uninstall_anti_cheat_from_store_dir(&tmp);
        assert_eq!(inactive_state, AntiCheatUninstallState::Inactive);
        assert!(decide_uninstall_allowed(&inactive_state).is_ok());

        // 4. Corrupt the DB file -> Unreadable -> MUST refuse (fail closed)
        std::fs::write(&db_path, b"not a valid sqlite file").unwrap();
        let unreadable_state = check_uninstall_anti_cheat_from_store_dir(&tmp);
        assert!(matches!(unreadable_state, AntiCheatUninstallState::Unreadable { .. }));
        assert!(decide_uninstall_allowed(&unreadable_state).is_err());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn r2_candidate_db_scan_finds_challenge_in_fake_users_root_and_refuses_uninstall() {
        use crate::platform::windows::admin_contract::tests::TempDirGuard;

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = TempDirGuard::new("chronos_r2_scan_active");
        let store_dir = dir.path().join("store");
        let users_dir = dir.path().join("users");
        let user_db = users_dir
            .join("alice")
            .join("AppData")
            .join("Local")
            .join("Chronos")
            .join("chronos.db");
        std::fs::create_dir_all(&store_dir).unwrap();
        std::fs::create_dir_all(user_db.parent().unwrap()).unwrap();
        {
            let conn = rusqlite::Connection::open(&user_db).unwrap();
            conn.execute(
                "CREATE TABLE app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_utc INTEGER)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('anti_cheat_mode', 'CHALLENGE', 100)",
                [],
            )
            .unwrap();
        }

        let _roots = DbRootsGuard::isolated_empty(&users_dir);
        let candidates = candidate_db_paths_from_store(&store_dir);
        assert!(
            candidates.contains(&user_db),
            "candidate_db_paths_from_store must scan fake users root, got {candidates:?}"
        );
        let state = check_uninstall_anti_cheat_from_store_dir(&store_dir);
        assert_eq!(
            state,
            AntiCheatUninstallState::Active {
                mode: "CHALLENGE".to_string()
            }
        );
        assert!(decide_uninstall_allowed(&state).is_err());
    }

    #[test]
    fn r2_candidate_db_scan_empty_fake_users_root_allows_uninstall() {
        use crate::platform::windows::admin_contract::tests::TempDirGuard;

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = TempDirGuard::new("chronos_r2_scan_empty");
        let store_dir = dir.path().join("store");
        let users_dir = dir.path().join("empty_users");
        std::fs::create_dir_all(&store_dir).unwrap();
        std::fs::create_dir_all(&users_dir).unwrap();

        let _roots = DbRootsGuard::isolated_empty(&users_dir);
        let state = check_uninstall_anti_cheat_from_store_dir(&store_dir);
        assert_eq!(state, AntiCheatUninstallState::Inactive);
        assert!(decide_uninstall_allowed(&state).is_ok());
    }

    #[test]
    fn r2_protection_state_outside_db_uses_guard_pipe_query_and_handles_no_pipe() {
        struct DevModeResetGuard(bool);
        impl Drop for DevModeResetGuard {
            fn drop(&mut self) {
                crate::profile::set_dev(self.0);
            }
        }

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _dev_guard = DevModeResetGuard(crate::profile::is_dev());
        crate::profile::set_dev(false);

        let future_ts = crate::trusted_time::system_now_secs() + 3600;
        {
            let _pipe = GuardPipeQueryGuard::set(Ok(GuardStatusPayload {
                running: true,
                anti_cheat_active: true,
                anti_cheat_mode: Some("NUKE".to_string()),
                anti_cheat_nuke_until_utc: Some(future_ts),
                ..Default::default()
            }));
            assert_eq!(protection_state_outside_db(), format!("ab:{future_ts}"));
        }
        {
            let _pipe = GuardPipeQueryGuard::set(Ok(GuardStatusPayload {
                running: true,
                anti_cheat_active: true,
                anti_cheat_mode: Some("CHALLENGE".to_string()),
                ..Default::default()
            }));
            assert_eq!(protection_state_outside_db(), "ab:0");
        }
        {
            let _pipe = GuardPipeQueryGuard::set(Err("sem pipe".to_string()));
            assert_eq!(protection_state_outside_db(), "unknown");
        }
        {
            let _pipe = GuardPipeQueryGuard::set(Ok(GuardStatusPayload {
                running: true,
                anti_cheat_active: false,
                anti_cheat_mode: Some("OFF".to_string()),
                ..Default::default()
            }));
            assert_eq!(protection_state_outside_db(), "none");
        }
    }

    #[test]
    fn write_conf_owner_resolution_prefers_interactive_over_fallback_and_allows_explicit_override() {
        let interactive_sid = "S-1-5-21-100-200-300-1001".to_string();
        let uac_admin_sid = "S-1-5-21-100-200-300-500";
        let explicit_sid = "S-1-5-21-100-200-300-1002";

        // Interactive shell SID wins over UAC admin fallback SID.
        assert_eq!(
            resolve_write_conf_owner(
                None,
                Some(uac_admin_sid),
                Some((interactive_sid.clone(), 2)),
                None,
            )
            .unwrap(),
            (interactive_sid.clone(), Some(2))
        );

        // Falls back to --fallback-sid when no interactive shell window is present.
        assert_eq!(
            resolve_write_conf_owner(None, Some(uac_admin_sid), None, Some(1)).unwrap(),
            (uac_admin_sid.to_string(), Some(1))
        );

        // Explicit --owner-sid overrides detected interactive SID.
        assert_eq!(
            resolve_write_conf_owner(
                Some(explicit_sid),
                Some(uac_admin_sid),
                Some((interactive_sid, 3)),
                None,
            )
            .unwrap(),
            (explicit_sid.to_string(), Some(3))
        );

        // Invalid/missing SIDs fail cleanly.
        assert!(resolve_write_conf_owner(Some("bad"), Some("also-bad"), None, None).is_err());
    }

    #[test]
    fn w4b_guard_request_json_roundtrip_and_dispatch() {
        let apply_line = encode_guard_request_line(&GuardRequest::ContractApply {
            user: Some("alice".to_string()),
            mode: "SELF_CONTROL".to_string(),
            until_utc: Some(2000),
            guardian_token: None,
        })
        .unwrap();
        assert_eq!(
            parse_guard_request_line(&apply_line).unwrap(),
            GuardRequest::ContractApply {
                user: Some("alice".to_string()),
                mode: "SELF_CONTROL".to_string(),
                until_utc: Some(2000),
                guardian_token: None,
            }
        );

        let parental_line = encode_guard_request_line(&GuardRequest::ContractApply {
            user: Some("alice".to_string()),
            mode: "PARENTAL".to_string(),
            until_utc: None,
            guardian_token: Some("parent-secret".to_string()),
        })
        .unwrap();
        assert_eq!(
            parse_guard_request_line(&parental_line).unwrap(),
            GuardRequest::ContractApply {
                user: Some("alice".to_string()),
                mode: "PARENTAL".to_string(),
                until_utc: None,
                guardian_token: Some("parent-secret".to_string()),
            }
        );

        let store_line = encode_guard_request_line(&GuardRequest::ApplyStoreExtensions {
            chrome: true,
            edge: true,
            remove: false,
        })
        .unwrap();
        assert_eq!(
            parse_guard_request_line(&store_line).unwrap(),
            GuardRequest::ApplyStoreExtensions {
                chrome: true,
                edge: true,
                remove: false,
            }
        );

        let update_line = encode_guard_request_line(&GuardRequest::RunUpdate {
            installer_path: r"C:\Temp\Chronos-Setup-1.4.0.exe".to_string(),
            manifest_json: "{}".to_string(),
            signature_b64: "SIG".to_string(),
        })
        .unwrap();
        assert!(matches!(
            parse_guard_request_line(&update_line).unwrap(),
            GuardRequest::RunUpdate { .. }
        ));

        assert_eq!(
            parse_contract_authorization_arg("expired"),
            crate::platform::ContractAuthorization::Expired
        );
        assert_eq!(
            parse_contract_authorization_arg("anti-cheat"),
            crate::platform::ContractAuthorization::AntiCheatDisabled
        );
        assert_eq!(
            parse_contract_authorization_arg("guardian:tok123"),
            crate::platform::ContractAuthorization::Guardian("tok123".to_string())
        );
        assert_eq!(
            parse_contract_authorization_arg("none"),
            crate::platform::ContractAuthorization::None
        );
    }

    #[test]
    fn windows_watchdog_decision_enforces_release_anticheat_session_and_cooldown() {
        let base = WinWatchdogInput {
            is_dev: false,
            is_dev_exe: false,
            anti_cheat_active: true,
            uninstalling: false,
            exe_exists: true,
            active_session_id: Some(1),
            app_running_in_session: false,
            monotonic_now_secs: 1_000,
            last_spawn_monotonic_secs: None,
            consecutive_spawns: 0,
        };

        // Release + Anti-Burla active + no running process in active session -> relaunch.
        assert_eq!(
            decide_win_watchdog(base),
            WinWatchdogDecision::Relaunch { session_id: 1 }
        );

        // Dev profile or dev exe path -> never relaunch.
        assert_eq!(
            decide_win_watchdog(WinWatchdogInput { is_dev: true, ..base }),
            WinWatchdogDecision::Skip("dev_profile")
        );
        assert_eq!(
            decide_win_watchdog(WinWatchdogInput { is_dev_exe: true, ..base }),
            WinWatchdogDecision::Skip("dev_profile")
        );
        assert!(is_dev_chronos_exe_path(Path::new(
            r"C:\src\chronos\build\windows\x64\runner\Debug\chronos_app.exe"
        )));
        assert!(is_dev_chronos_exe_path(Path::new(
            r"C:\src\chronos\rust\target\release\chronos_guard_win.exe"
        )));
        assert!(!is_dev_chronos_exe_path(Path::new(
            r"C:\Program Files\Chronos\chronos_app.exe"
        )));

        // Anti-Burla off -> never relaunch.
        assert_eq!(
            decide_win_watchdog(WinWatchdogInput {
                anti_cheat_active: false,
                ..base
            }),
            WinWatchdogDecision::Skip("anti_cheat_inactive")
        );

        // Uninstalling or missing exe -> never relaunch.
        assert_eq!(
            decide_win_watchdog(WinWatchdogInput {
                uninstalling: true,
                ..base
            }),
            WinWatchdogDecision::Skip("uninstalling")
        );
        assert_eq!(
            decide_win_watchdog(WinWatchdogInput {
                exe_exists: false,
                ..base
            }),
            WinWatchdogDecision::Skip("exe_missing")
        );

        // No logged-in active session (or session 0) -> skip.
        assert_eq!(
            decide_win_watchdog(WinWatchdogInput {
                active_session_id: None,
                ..base
            }),
            WinWatchdogDecision::Skip("no_active_session")
        );
        assert_eq!(
            decide_win_watchdog(WinWatchdogInput {
                active_session_id: Some(0),
                ..base
            }),
            WinWatchdogDecision::Skip("no_active_session")
        );

        // Already running in the user's session -> skip.
        assert_eq!(
            decide_win_watchdog(WinWatchdogInput {
                app_running_in_session: true,
                ..base
            }),
            WinWatchdogDecision::Skip("already_running")
        );

        // Cooldown suppresses immediate respawn; expires after WIN_WATCHDOG_RESPAWN_MIN_INTERVAL_SECS.
        assert_eq!(
            decide_win_watchdog(WinWatchdogInput {
                monotonic_now_secs: 1_019,
                last_spawn_monotonic_secs: Some(1_000),
                consecutive_spawns: 1,
                ..base
            }),
            WinWatchdogDecision::Skip("cooldown")
        );
        assert_eq!(
            decide_win_watchdog(WinWatchdogInput {
                monotonic_now_secs: 1_020,
                last_spawn_monotonic_secs: Some(1_000),
                consecutive_spawns: 1,
                ..base
            }),
            WinWatchdogDecision::Relaunch { session_id: 1 }
        );
    }

    #[test]
    fn windows_watchdog_and_uninstall_fail_closed_with_corrupt_or_missing_db() {
        let tmp = std::env::temp_dir().join(format!(
            "chronos_db_corrupt_w_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let db_path = tmp.join("user_docs").join("chronos.db");
        std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        let conf_content = format!("OWNER_SID=\"S-1-5-21-1\"\nDB_PATH=\"{}\"\n", db_path.display());
        std::fs::write(tmp.join("guard.conf"), conf_content.as_bytes()).unwrap();

        let base_wd = |anti_cheat_active: bool, now_secs: i64| WinWatchdogInput {
            is_dev: false,
            is_dev_exe: false,
            anti_cheat_active,
            uninstalling: false,
            exe_exists: true,
            active_session_id: Some(1),
            app_running_in_session: false,
            monotonic_now_secs: now_secs as u64,
            last_spawn_monotonic_secs: None,
            consecutive_spawns: 0,
        };

        let write_db_ab = |path: &Path, mode: &str, nuke_until: Option<i64>| {
            let conn = rusqlite::Connection::open(path).unwrap();
            conn.execute(
                "CREATE TABLE IF NOT EXISTS app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_utc INTEGER)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT OR REPLACE INTO app_config (key, value, updated_at_utc) VALUES ('anti_cheat_mode', ?1, 100)",
                [mode],
            )
            .unwrap();
            if let Some(until) = nuke_until {
                conn.execute(
                    "INSERT OR REPLACE INTO app_config (key, value, updated_at_utc) VALUES ('anti_cheat_nuke_until_utc', ?1, 100)",
                    [until.to_string()],
                )
                .unwrap();
            } else {
                conn.execute(
                    "DELETE FROM app_config WHERE key = 'anti_cheat_nuke_until_utc'",
                    [],
                )
                .unwrap();
            }
        };

        // Tick com banco válido em CHALLENGE -> grava ab_state.json com modo CHALLENGE.
        write_db_ab(&db_path, "CHALLENGE", None);
        let candidates = vec![db_path.clone()];
        assert!(evaluate_and_sync_watchdog_anti_cheat_at(&tmp, &candidates, 1_000));
        let cached = read_persisted_ab_state(&tmp).expect("ab_state.json deve ser gravado");
        assert_eq!(cached.mode, "CHALLENGE");
        assert_eq!(cached.nuke_until_utc, None);

        // 1. Estado conhecido Active + banco Unreadable (truncado/corrompido) -> decisão = relançar + desinstalação recusada.
        std::fs::write(&db_path, b"truncated-corrupt-db").unwrap();
        let active1 = evaluate_and_sync_watchdog_anti_cheat_at(&tmp, &candidates, 1_005);
        assert_eq!(
            decide_win_watchdog(base_wd(active1, 1_005)),
            WinWatchdogDecision::Relaunch { session_id: 1 },
            "caso 1: banco corrompido com ab_state Active deve relançar"
        );
        let st1 = check_uninstall_anti_cheat_from_store_dir_at(&tmp, &candidates, 1_005);
        assert!(matches!(st1, AntiCheatUninstallState::Active { .. }));
        assert!(decide_uninstall_allowed(&st1).is_err());

        // 2. Estado conhecido Active + nenhum banco -> relançar + desinstalação recusada.
        std::fs::remove_file(&db_path).unwrap();
        let active2 = evaluate_and_sync_watchdog_anti_cheat_at(&tmp, &candidates, 1_010);
        assert_eq!(
            decide_win_watchdog(base_wd(active2, 1_010)),
            WinWatchdogDecision::Relaunch { session_id: 1 },
            "caso 2: banco sumido com ab_state Active deve relançar"
        );
        let st2 = check_uninstall_anti_cheat_from_store_dir_at(&tmp, &candidates, 1_010);
        assert!(matches!(st2, AntiCheatUninstallState::Active { .. }));
        assert!(decide_uninstall_allowed(&st2).is_err());

        // 3. Sem estado conhecido + Unreadable -> relançar (fail closed) + desinstalação recusada.
        std::fs::remove_file(tmp.join(AB_STATE_FILE_NAME)).unwrap();
        std::fs::write(&db_path, b"truncated-corrupt-db").unwrap();
        let active3 = evaluate_and_sync_watchdog_anti_cheat_at(&tmp, &candidates, 1_020);
        assert_eq!(
            decide_win_watchdog(base_wd(active3, 1_020)),
            WinWatchdogDecision::Relaunch { session_id: 1 },
            "caso 3: sem estado conhecido + Unreadable deve relançar (fail closed)"
        );
        let st3 = check_uninstall_anti_cheat_from_store_dir_at(&tmp, &candidates, 1_020);
        assert!(matches!(st3, AntiCheatUninstallState::Unreadable { .. }));
        assert!(decide_uninstall_allowed(&st3).is_err());

        // 4. Estado conhecido Inactive + nenhum banco (AB nunca ligado / desligado) -> NÃO relançar + desinstalação liberada.
        let _ = std::fs::remove_file(&db_path);
        write_db_ab(&db_path, "OFF", None);
        assert!(!evaluate_and_sync_watchdog_anti_cheat_at(&tmp, &candidates, 1_030));
        let cached_off = read_persisted_ab_state(&tmp).unwrap();
        assert_eq!(cached_off.mode, "OFF");
        std::fs::remove_file(&db_path).unwrap();
        let active4 = evaluate_and_sync_watchdog_anti_cheat_at(&tmp, &candidates, 1_035);
        assert_eq!(
            decide_win_watchdog(base_wd(active4, 1_035)),
            WinWatchdogDecision::Skip("anti_cheat_inactive"),
            "caso 4: estado conhecido Inactive + nenhum banco não deve relançar"
        );
        let st4 = check_uninstall_anti_cheat_from_store_dir_at(&tmp, &candidates, 1_035);
        assert_eq!(st4, AntiCheatUninstallState::Inactive);
        assert!(decide_uninstall_allowed(&st4).is_ok());

        // 5. Nuke expirado no estado conhecido + banco sumido -> NÃO relançar + desinstalação liberada.
        write_db_ab(&db_path, "NUKE", Some(2_000));
        assert!(evaluate_and_sync_watchdog_anti_cheat_at(&tmp, &candidates, 1_500));
        let cached_nuke = read_persisted_ab_state(&tmp).unwrap();
        assert_eq!(cached_nuke.mode, "NUKE");
        assert_eq!(cached_nuke.nuke_until_utc, Some(2_000));
        std::fs::remove_file(&db_path).unwrap();
        // Antes de expirar (1999) ainda relança e recusa desinstalar; após expirar (2000) não relança e libera.
        assert!(evaluate_and_sync_watchdog_anti_cheat_at(&tmp, &candidates, 1_999));
        let active5 = evaluate_and_sync_watchdog_anti_cheat_at(&tmp, &candidates, 2_000);
        assert_eq!(
            decide_win_watchdog(base_wd(active5, 2_000)),
            WinWatchdogDecision::Skip("anti_cheat_inactive"),
            "caso 5: Nuke expirado + banco sumido não deve relançar"
        );
        let st5 = check_uninstall_anti_cheat_from_store_dir_at(&tmp, &candidates, 2_000);
        assert_eq!(st5, AntiCheatUninstallState::Inactive);
        assert!(decide_uninstall_allowed(&st5).is_ok());

        // 6. Arquivo de estado corrompido -> trata como sem estado (regra 3: com Unreadable relança + recusa desinstalar).
        std::fs::write(tmp.join(AB_STATE_FILE_NAME), b"{corrupted-ab-state-json").unwrap();
        assert!(read_persisted_ab_state(&tmp).is_none());
        std::fs::write(&db_path, b"truncated-corrupt-db").unwrap();
        let active6 = evaluate_and_sync_watchdog_anti_cheat_at(&tmp, &candidates, 2_010);
        assert_eq!(
            decide_win_watchdog(base_wd(active6, 2_010)),
            WinWatchdogDecision::Relaunch { session_id: 1 },
            "caso 6: ab_state.json corrompido deve tratar como sem estado (fail closed no Unreadable)"
        );
        let st6 = check_uninstall_anti_cheat_from_store_dir_at(&tmp, &candidates, 2_010);
        assert!(matches!(st6, AntiCheatUninstallState::Unreadable { .. }));
        assert!(decide_uninstall_allowed(&st6).is_err());

        // Modo inválido dentro de JSON válido também é tratado como corrompido (sem estado).
        std::fs::write(
            tmp.join(AB_STATE_FILE_NAME),
            r#"{"mode":"UNKNOWN","nuke_until_utc":null,"updated_at_utc":100}"#,
        )
        .unwrap();
        assert!(read_persisted_ab_state(&tmp).is_none());
        assert!(evaluate_and_sync_watchdog_anti_cheat_at(&tmp, &candidates, 2_020));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn windows_ab_cache_blocks_unauthorized_off_and_recovers_only_on_release_or_expiry() {
        let tmp = std::env::temp_dir().join(format!(
            "chronos_db_corrupt_w_r2_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        let db_path = tmp.join("user_docs").join("chronos.db");
        std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        let conf_content = format!("OWNER_SID=\"S-1-5-21-1\"\nDB_PATH=\"{}\"\n", db_path.display());
        std::fs::write(tmp.join("guard.conf"), conf_content.as_bytes()).unwrap();

        let write_db_ab = |path: &Path, mode: Option<&str>, nuke_until: Option<i64>| {
            let conn = rusqlite::Connection::open(path).unwrap();
            conn.execute(
                "CREATE TABLE IF NOT EXISTS app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_utc INTEGER)",
                [],
            )
            .unwrap();
            if let Some(m) = mode {
                conn.execute(
                    "INSERT OR REPLACE INTO app_config (key, value, updated_at_utc) VALUES ('anti_cheat_mode', ?1, 100)",
                    [m],
                )
                .unwrap();
            } else {
                conn.execute("DELETE FROM app_config WHERE key = 'anti_cheat_mode'", [])
                    .unwrap();
            }
            if let Some(until) = nuke_until {
                conn.execute(
                    "INSERT OR REPLACE INTO app_config (key, value, updated_at_utc) VALUES ('anti_cheat_nuke_until_utc', ?1, 100)",
                    [until.to_string()],
                )
                .unwrap();
            } else {
                conn.execute(
                    "DELETE FROM app_config WHERE key = 'anti_cheat_nuke_until_utc'",
                    [],
                )
                .unwrap();
            }
        };

        let candidates = vec![db_path.clone()];

        // (a) Cache Active + banco novo OFF (ou editado para OFF) -> continua ATIVO e preserva ab_state.json
        write_db_ab(&db_path, Some("CHALLENGE"), None);
        assert!(evaluate_and_sync_watchdog_anti_cheat_at(&tmp, &candidates, 1_000));
        assert_eq!(read_persisted_ab_state(&tmp).unwrap().mode, "CHALLENGE");

        // Simula apagar o banco e o app criar um banco novo (sem anti_cheat_mode = OFF).
        let _ = std::fs::remove_file(&db_path);
        write_db_ab(&db_path, None, None);
        assert!(
            evaluate_and_sync_watchdog_anti_cheat_at(&tmp, &candidates, 1_005),
            "(a) cache Active + banco novo sem anti_cheat_mode deve continuar ATIVO"
        );
        assert_eq!(
            read_persisted_ab_state(&tmp).unwrap().mode,
            "CHALLENGE",
            "(a) leitura Inactive sem AbReleased não pode sobrescrever ab_state.json"
        );
        assert!(matches!(
            check_uninstall_anti_cheat_from_store_dir_at(&tmp, &candidates, 1_005),
            AntiCheatUninstallState::Active { .. }
        ));

        // Simula sqlite3 UPDATE anti_cheat_mode = 'OFF'.
        write_db_ab(&db_path, Some("OFF"), None);
        assert!(
            evaluate_and_sync_watchdog_anti_cheat_at(&tmp, &candidates, 1_010),
            "(a) cache Active + sqlite UPDATE OFF deve continuar ATIVO"
        );
        assert_eq!(read_persisted_ab_state(&tmp).unwrap().mode, "CHALLENGE");

        // GuardStatusPayload pede ao app para reaplicar o modo do cache.
        let snap_a = evaluate_and_sync_guard_ab_snapshot_at(&tmp, &candidates, 1_010);
        assert_eq!(
            snap_a.state,
            AntiCheatUninstallState::Active {
                mode: "CHALLENGE".to_string()
            }
        );
        assert!(snap_a.reapply_required);

        // Pipe Status também sinaliza anti_cheat_active=true e anti_cheat_reapply_required=true.
        let env1 = FakeGuardEnv {
            hosts_file: tmp.join("hosts"),
            store: tmp.clone(),
            ..Default::default()
        };
        let status_a = handle_guard_request_with(GuardRequest::Status, &env1)
            .status
            .unwrap();
        assert!(status_a.anti_cheat_active);
        assert_eq!(status_a.anti_cheat_mode.as_deref(), Some("CHALLENGE"));
        assert!(status_a.anti_cheat_reapply_required);
        assert_eq!(status_a.uninstall_allowed, Some(false));

        // (d) Reinício do guard no meio (novo FakeGuardEnv sem estado em memória) mantém cache Active + reapply.
        let env_restarted = FakeGuardEnv {
            hosts_file: tmp.join("hosts"),
            store: tmp.clone(),
            ..Default::default()
        };
        let status_restarted: GuardResponse = serde_json::from_str(
            handle_guard_request_json_line(r#"{"cmd":"status"}"#, &env_restarted).trim(),
        )
        .unwrap();
        assert!(status_restarted.ok);
        let payload_restarted = status_restarted.status.unwrap();
        assert!(payload_restarted.anti_cheat_active);
        assert_eq!(payload_restarted.anti_cheat_mode.as_deref(), Some("CHALLENGE"));
        assert!(payload_restarted.anti_cheat_reapply_required);
        assert!(evaluate_and_sync_watchdog_anti_cheat_at(&tmp, &candidates, 1_015));

        // Enquanto DB ainda está Active, AbReleased é recusado.
        write_db_ab(&db_path, Some("CHALLENGE"), None);
        let denied_active_db = handle_guard_request_with(
            GuardRequest::AbReleased { typed: None, guardian_password: None },
            &env_restarted,
        );
        assert!(!denied_active_db.ok);
        assert_eq!(read_persisted_ab_state(&tmp).unwrap().mode, "CHALLENGE");

        // (b) Cache Active + AbReleased (via pipe JSON) + banco OFF -> grava OFF e fica inativo (inclusive após reinício).
        write_db_ab(&db_path, Some("OFF"), None);
        let rel_req = serde_json::json!({
            "cmd": "ab_released",
            "typed": crate::engine::STAYFOCUSD_CHALLENGE_TEXT,
        })
        .to_string();
        let rel_resp: GuardResponse = serde_json::from_str(
            handle_guard_request_json_line(&rel_req, &env_restarted).trim(),
        )
        .unwrap();
        assert!(rel_resp.ok, "(b) AbReleased deve suceder com banco OFF: {rel_resp:?}");
        assert_eq!(read_persisted_ab_state(&tmp).unwrap().mode, "OFF");
        assert!(!evaluate_and_sync_watchdog_anti_cheat_at(&tmp, &candidates, 1_020));
        assert_eq!(
            check_uninstall_anti_cheat_from_store_dir_at(&tmp, &candidates, 1_020),
            AntiCheatUninstallState::Inactive
        );
        let env_after_restart = FakeGuardEnv {
            hosts_file: tmp.join("hosts"),
            store: tmp.clone(),
            ..Default::default()
        };
        let status_after = handle_guard_request_with(GuardRequest::Status, &env_after_restart)
            .status
            .unwrap();
        assert!(!status_after.anti_cheat_active);
        assert!(!status_after.anti_cheat_reapply_required);
        assert_eq!(status_after.uninstall_allowed, Some(true));

        // (c) Nuke expirado no cache + banco OFF -> inativo sem aviso (sem AbReleased);
        // Nuke NÃO expirado recusa AbReleased e pede reapply com nuke_until_utc.
        write_persisted_ab_state(
            &tmp,
            &PersistedAbState {
                mode: "NUKE".to_string(),
                nuke_until_utc: Some(2_000),
                updated_at_utc: 1_500,
                challenge_text: None,
                custom_texts: None,
            },
        )
        .unwrap();
        write_db_ab(&db_path, Some("OFF"), None);
        assert!(
            evaluate_and_sync_watchdog_anti_cheat_at(&tmp, &candidates, 1_999),
            "Nuke ainda não expirado deve permanecer ativo mesmo com banco OFF"
        );
        let snap_nuke = evaluate_and_sync_guard_ab_snapshot_at(&tmp, &candidates, 1_999);
        assert!(snap_nuke.reapply_required);
        assert_eq!(snap_nuke.nuke_until_utc, Some(2_000));
        assert!(release_persisted_ab_state_at(&tmp, &candidates, None, 1_999).is_err());

        assert!(
            !evaluate_and_sync_watchdog_anti_cheat_at(&tmp, &candidates, 2_000),
            "(c) Nuke expirado no cache + banco OFF deve liberar sem AbReleased"
        );
        assert_eq!(
            check_uninstall_anti_cheat_from_store_dir_at(&tmp, &candidates, 2_000),
            AntiCheatUninstallState::Inactive
        );
        assert_eq!(read_persisted_ab_state(&tmp).unwrap().mode, "OFF");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn cloud_cred_windows_service_stores_with_system_admin_acl_and_enforces_disconnect_auth() {
        use crate::platform::windows::admin_contract::tests::{
            base_fake_state, FakeWinAdminSystem, TempDirGuard,
        };
        use crate::sync::auth::hash_guardian_password;
        use crate::sync::cloud::account::CloudAccount;
        use crate::sync::cloud::guard_ipc::SERVICE_ACL_SDDL;

        let dir = TempDirGuard::new("win_cloud_cred");
        let mut st = base_fake_state();
        st.guardian_password_hash = Some(hash_guardian_password("PaiSenha123").unwrap());
        st.is_parental_child = true;
        let sys = FakeWinAdminSystem::new(dir.path().to_path_buf(), st);
        let env = FakeGuardEnv {
            hosts_file: dir.path().join("hosts"),
            store: dir.path().to_path_buf(),
            owner_sid: Some("S-1-5-21-1-2-3-1001".to_string()),
            admin_system: Some(sys),
            ..Default::default()
        };

        let acc = CloudAccount::webdav("https://dav.win.exemplo/dav", "pai", "win-secret-pw");
        let set_resp = handle_guard_request_with(
            GuardRequest::CloudSetAccount { account: acc.clone() },
            &env,
        );
        assert!(set_resp.ok, "{set_resp:?}");

        let service_file = dir.path().join("cloud_account.json");
        assert!(service_file.is_file(), "credencial deve existir em ProgramData\\Chronos");
        let recorded_acls = env.admin_system.as_ref().unwrap().recorded_system_only_acls();
        assert!(
            recorded_acls.iter().any(|(p, sddl)| p == &service_file && sddl == SERVICE_ACL_SDDL),
            "ACL deve ser só SYSTEM/Administradores ({SERVICE_ACL_SDDL}), obtido: {recorded_acls:?}"
        );

        // Status não vaza segredos no JSON de resposta.
        let status_line = handle_guard_request_json_line(r#"{"cmd":"cloud_status"}"#, &env);
        assert!(!status_line.contains("win-secret-pw"), "senha vazou no IPC: {status_line}");
        assert!(!status_line.contains("https://dav.win.exemplo"), "URL vazou no IPC: {status_line}");
        let status_resp: GuardResponse = serde_json::from_str(&status_line).unwrap();
        assert!(status_resp.ok);
        let summary = status_resp.cloud_status.unwrap();
        assert!(summary.connected);
        assert_eq!(summary.provider, "webdav");
        assert_eq!(summary.label, "dav.win.exemplo");

        // Desconectar sem senha ou com senha errada no modo filho é recusado pelo próprio serviço.
        let no_pw = handle_guard_request_with(
            GuardRequest::CloudDisconnect {
                guardian_password: None,
                from_guardian_journal: false,
            },
            &env,
        );
        assert!(!no_pw.ok);
        assert!(service_file.is_file());

        let wrong_pw = handle_guard_request_with(
            GuardRequest::CloudDisconnect {
                guardian_password: Some("errada".to_string()),
                from_guardian_journal: false,
            },
            &env,
        );
        assert!(!wrong_pw.ok);
        assert!(service_file.is_file());

        // Com senha certa do responsável, desconecta e apaga do serviço.
        let ok_disc = handle_guard_request_with(
            GuardRequest::CloudDisconnect {
                guardian_password: Some("PaiSenha123".to_string()),
                from_guardian_journal: false,
            },
            &env,
        );
        assert!(ok_disc.ok, "{ok_disc:?}");
        assert!(!service_file.exists());

        // Arquivo corrompido no serviço retorna erro "corrupt".
        std::fs::write(&service_file, b"{corrupt-win").unwrap();
        let corrupt_resp = handle_guard_request_with(GuardRequest::CloudStatus, &env);
        assert!(!corrupt_resp.ok);
        assert_eq!(corrupt_resp.cloud_error_kind.as_deref(), Some("corrupt"));
    }

    #[test]
    fn cloud_cred_windows_service_syncs_batches_via_guard_ipc_with_fake_dav() {
        use crate::platform::windows::admin_contract::tests::{
            base_fake_state, FakeWinAdminSystem, TempDirGuard,
        };
        use crate::sync::cloud::account::CloudAccount;
        use crate::sync::cloud::backend::ListOutcome;
        use crate::sync::cloud::http::{base64_decode, base64_encode};
        use crate::sync::cloud::tests::{rt, FakeDav};

        let runtime = rt();
        let dav = runtime.block_on(FakeDav::start(Some(format!(
            "Basic {}",
            base64_encode(b"pai:win-dav-pw")
        ))));

        let dir = TempDirGuard::new("win_cloud_dav");
        let mut st = base_fake_state();
        st.is_parental_child = true;
        let sys = FakeWinAdminSystem::new(dir.path().to_path_buf(), st);
        let env = FakeGuardEnv {
            hosts_file: dir.path().join("hosts"),
            store: dir.path().to_path_buf(),
            owner_sid: Some("S-1-5-21-1-2-3-1001".to_string()),
            admin_system: Some(sys),
            ..Default::default()
        };

        let acc = CloudAccount::webdav(&dav.url(), "pai", "win-dav-pw");
        let set_resp = handle_guard_request_with(GuardRequest::CloudSetAccount { account: acc }, &env);
        assert!(set_resp.ok, "{set_resp:?}");

        let probe_resp = handle_guard_request_with(GuardRequest::CloudProbe, &env);
        assert!(probe_resp.ok, "{probe_resp:?}");

        let payload = b"encrypted-child-batch-bytes";
        let put_resp = handle_guard_request_with(
            GuardRequest::CloudPut {
                device_id: "DEV-CHILD".to_string(),
                name: "1-2.chronos".to_string(),
                data_b64: base64_encode(payload),
            },
            &env,
        );
        assert!(put_resp.ok, "{put_resp:?}");
        assert_eq!(dav.names("DEV-CHILD"), vec!["1-2.chronos".to_string()]);

        let list_resp = handle_guard_request_with(
            GuardRequest::CloudList {
                device_id: "DEV-CHILD".to_string(),
            },
            &env,
        );
        assert!(list_resp.ok, "{list_resp:?}");
        assert_eq!(
            list_resp.cloud_list,
            Some(ListOutcome {
                exists: true,
                names: vec!["1-2.chronos".to_string()],
            })
        );

        let get_resp = handle_guard_request_with(
            GuardRequest::CloudGet {
                device_id: "DEV-CHILD".to_string(),
                name: "1-2.chronos".to_string(),
            },
            &env,
        );
        assert!(get_resp.ok, "{get_resp:?}");
        let got_bytes = base64_decode(get_resp.cloud_data_b64.as_deref().unwrap()).unwrap();
        assert_eq!(got_bytes, payload);
    }

    #[test]
    fn contract_user_t4_missing_user_uses_console_session_owner_never_machine_account() {
        use crate::platform::windows::admin_contract::tests::{
            base_fake_state, FakeWinAdminSystem, TempDirGuard,
        };
        use crate::platform::windows::admin_contract::WinLocalUser;

        let dir = TempDirGuard::new("win_contract_user_t4");
        let mut st = base_fake_state();
        st.current_user = "DWU$".to_string(); // SYSTEM service env USERNAME
        st.active_console_user = Some("daniel".to_string());
        st.anti_cheat_active = Some(true);
        st.users.push(WinLocalUser {
            username: "daniel".to_string(),
            rid: 1004,
            disabled: false,
            sid: Some("S-1-5-21-1-2-3-1004".to_string()),
        });
        st.admin_members.push("WINPC\\daniel".to_string());
        let sys = FakeWinAdminSystem::new(dir.path().to_path_buf(), st);
        let env = FakeGuardEnv {
            hosts_file: dir.path().join("hosts"),
            store: dir.path().to_path_buf(),
            admin_system: Some(sys),
            ..Default::default()
        };

        let apply_resp = handle_guard_request_with(
            GuardRequest::ContractApply {
                user: None,
                mode: "SELF_CONTROL".to_string(),
                until_utc: None,
                guardian_token: None,
            },
            &env,
        );
        assert!(apply_resp.ok, "{apply_resp:?}");
        assert!(
            apply_resp
                .message
                .as_deref()
                .unwrap_or("")
                .contains("daniel"),
            "expected contract applied for console user daniel, got: {:?}",
            apply_resp.message
        );
        assert!(
            !apply_resp
                .message
                .as_deref()
                .unwrap_or("")
                .contains("DWU$"),
            "must never use DWU$: {:?}",
            apply_resp.message
        );

        let status_resp = handle_guard_request_with(GuardRequest::Status, &env);
        assert!(status_resp.ok, "{status_resp:?}");
        let payload = status_resp.status.unwrap();
        assert!(payload.contract_active);
        assert_eq!(payload.contract_user.as_deref(), Some("daniel"));

        let cstatus_resp =
            handle_guard_request_with(GuardRequest::ContractStatus { user: None }, &env);
        assert!(cstatus_resp.ok, "{cstatus_resp:?}");
        let cpayload = cstatus_resp.status.unwrap();
        assert!(cpayload.contract_active);
        assert_eq!(cpayload.contract_user.as_deref(), Some("daniel"));

        env.admin_system.as_ref().unwrap().set_anti_cheat_active(Some(false));
        let rel_resp = handle_guard_request_with(
            GuardRequest::ContractRelease {
                user: None,
                authorization: "anti-cheat".to_string(),
            },
            &env,
        );
        assert!(rel_resp.ok, "{rel_resp:?}");
        assert!(rel_resp.message.as_deref().unwrap_or("").contains("daniel"));

        // When no console session is active, ContractApply(user: None) fails and Status reports no user (never DWU$).
        let mut no_console = base_fake_state();
        no_console.current_user = "DWU$".to_string();
        no_console.active_console_user = None;
        let no_console_env = FakeGuardEnv {
            hosts_file: dir.path().join("hosts"),
            store: dir.path().to_path_buf(),
            admin_system: Some(FakeWinAdminSystem::new(
                dir.path().to_path_buf(),
                no_console,
            )),
            ..Default::default()
        };
        let no_sess_apply = handle_guard_request_with(
            GuardRequest::ContractApply {
                user: None,
                mode: "SELF_CONTROL".to_string(),
                until_utc: None,
                guardian_token: None,
            },
            &no_console_env,
        );
        assert!(!no_sess_apply.ok);
        let no_sess_status = handle_guard_request_with(GuardRequest::Status, &no_console_env);
        assert!(no_sess_status.ok);
        let no_sess_payload = no_sess_status.status.unwrap();
        assert!(!no_sess_payload.contract_active);
        assert_eq!(no_sess_payload.contract_user, None);
    }

    #[test]
    fn contract_user_t5_guard_ipc_rejects_machine_service_and_blank_users_with_no_side_effects() {
        use crate::platform::windows::admin_contract::tests::{
            base_fake_state, FakeWinAdminSystem, TempDirGuard,
        };
        use crate::platform::windows::admin_contract::WinAdminSystem;

        let dir = TempDirGuard::new("win_contract_user_t5");
        let mut st = base_fake_state();
        st.current_user = "DWU$".to_string();
        st.active_console_user = Some("alice".to_string());
        let initial_admins = st.admin_members.clone();
        let sys = FakeWinAdminSystem::new(dir.path().to_path_buf(), st);
        let env = FakeGuardEnv {
            hosts_file: dir.path().join("hosts"),
            store: dir.path().to_path_buf(),
            admin_system: Some(sys),
            ..Default::default()
        };

        for bad in ["DWU$", "WORKGROUP\\DWU$", "", "   ", "SYSTEM", "LOCAL SERVICE", "NETWORK SERVICE"] {
            let apply_resp = handle_guard_request_with(
                GuardRequest::ContractApply {
                    user: Some(bad.to_string()),
                    mode: "SELF_CONTROL".to_string(),
                    until_utc: Some(2_000),
                    guardian_token: None,
                },
                &env,
            );
            assert!(
                !apply_resp.ok,
                "ContractApply({bad:?}) must be rejected, got: {apply_resp:?}"
            );

            let status_resp = handle_guard_request_with(
                GuardRequest::ContractStatus {
                    user: Some(bad.to_string()),
                },
                &env,
            );
            assert!(
                !status_resp.ok,
                "ContractStatus({bad:?}) must be rejected, got: {status_resp:?}"
            );

            let rel_resp = handle_guard_request_with(
                GuardRequest::ContractRelease {
                    user: Some(bad.to_string()),
                    authorization: "anti-cheat".to_string(),
                },
                &env,
            );
            assert!(
                !rel_resp.ok,
                "ContractRelease({bad:?}) must be rejected, got: {rel_resp:?}"
            );
        }

        let admins = env
            .admin_system
            .as_ref()
            .unwrap()
            .list_administrators_members()
            .unwrap();
        assert_eq!(admins, initial_admins);
        assert!(
            !dir.path().join("contract").exists(),
            "rejected contract requests must not create contract state files"
        );
    }

    /// Unit tests must not reach the machine's Guard: with it installed they would act on the real
    /// service, without it (CI) each query would burn the 3 s pipe retry.
    #[test]
    fn unit_tests_never_reach_the_real_guard_pipe() {
        let start = std::time::Instant::now();
        for _ in 0..5 {
            assert!(send_guard_request(&GuardRequest::Status).is_err());
        }
        assert!(start.elapsed().as_millis() < 1_000, "took {:?}", start.elapsed());
    }

    #[test]
    fn contract_pipe_retry_decision_handles_busy_not_found_and_non_retryable() {
        // 1. 231 (ERROR_PIPE_BUSY) at 0 ms -> Retry
        assert!(matches!(
            pipe_retry_decision(Some(PIPE_ERROR_PIPE_BUSY), 0),
            PipeRetryDecision::Retry(d) if d > 0
        ));
        // 2. 2 (ERROR_FILE_NOT_FOUND) at 0 ms -> Retry
        assert!(matches!(
            pipe_retry_decision(Some(PIPE_ERROR_FILE_NOT_FOUND), 0),
            PipeRetryDecision::Retry(d) if d > 0
        ));
        // 3. 231 at 3000+ ms -> Fail (cap)
        assert_eq!(
            pipe_retry_decision(Some(PIPE_ERROR_PIPE_BUSY), 3_000),
            PipeRetryDecision::Fail
        );
        assert_eq!(
            pipe_retry_decision(Some(PIPE_ERROR_FILE_NOT_FOUND), 3_500),
            PipeRetryDecision::Fail
        );
        // 4. 5 (ERROR_ACCESS_DENIED) -> Fail immediately
        assert_eq!(
            pipe_retry_decision(Some(PIPE_ERROR_ACCESS_DENIED), 0),
            PipeRetryDecision::Fail
        );
        // 5. Any other error (or None) -> Fail immediately
        assert_eq!(pipe_retry_decision(Some(1), 0), PipeRetryDecision::Fail);
        assert_eq!(pipe_retry_decision(Some(6), 0), PipeRetryDecision::Fail);
        assert_eq!(pipe_retry_decision(None, 0), PipeRetryDecision::Fail);
    }

    #[test]
    fn contract_pipe_retry_delays_increase_and_sum_within_3s() {
        let mut elapsed = 0u64;
        let mut delays = Vec::new();
        while let PipeRetryDecision::Retry(delay) =
            pipe_retry_decision(Some(PIPE_ERROR_PIPE_BUSY), elapsed)
        {
            delays.push(delay);
            elapsed += delay;
            assert!(delays.len() <= 20, "retry loop did not terminate");
        }
        assert!(
            delays.len() >= 3,
            "expected multiple retry steps, got {delays:?}"
        );
        for win in delays.windows(2) {
            assert!(
                win[1] > win[0],
                "expected strictly increasing delays, got {delays:?}"
            );
        }
        let total: u64 = delays.iter().sum();
        assert!(
            total <= PIPE_RETRY_MAX_ELAPSED_MS,
            "total retry delay {total}ms exceeded cap"
        );
    }

    #[test]
    fn contract_pipe_open_with_retry_recovers_from_busy_and_not_found() {
        let mut attempts = 0usize;
        let elapsed = std::cell::Cell::new(0u64);
        let mut sleeps = Vec::new();

        let res = open_pipe_with_retry(
            || {
                attempts += 1;
                match attempts {
                    1 => Err(std::io::Error::from_raw_os_error(PIPE_ERROR_PIPE_BUSY)),
                    2 => Err(std::io::Error::from_raw_os_error(PIPE_ERROR_FILE_NOT_FOUND)),
                    _ => Ok("connected"),
                }
            },
            || elapsed.get(),
            |delay_ms| {
                sleeps.push(delay_ms);
                elapsed.set(elapsed.get() + delay_ms);
            },
        );

        assert_eq!(res.unwrap(), "connected");
        assert_eq!(attempts, 3);
        assert_eq!(sleeps.len(), 2);
        assert!(sleeps[1] > sleeps[0]);
    }

    #[test]
    fn contract_pipe_open_with_retry_fails_immediately_on_access_denied() {
        let mut attempts = 0usize;
        let mut slept = false;

        let err = open_pipe_with_retry::<(), _, _, _>(
            || {
                attempts += 1;
                Err(std::io::Error::from_raw_os_error(PIPE_ERROR_ACCESS_DENIED))
            },
            || 0,
            |_| slept = true,
        )
        .unwrap_err();

        assert_eq!(err.raw_os_error(), Some(PIPE_ERROR_ACCESS_DENIED));
        assert_eq!(attempts, 1);
        assert!(!slept);
    }

    #[test]
    fn contract_pipe_open_with_retry_gives_up_after_3s_budget() {
        let mut attempts = 0usize;
        let elapsed = std::cell::Cell::new(0u64);

        let err = open_pipe_with_retry::<(), _, _, _>(
            || {
                attempts += 1;
                Err(std::io::Error::from_raw_os_error(PIPE_ERROR_PIPE_BUSY))
            },
            || elapsed.get(),
            |delay_ms| elapsed.set(elapsed.get() + delay_ms),
        )
        .unwrap_err();

        assert_eq!(err.raw_os_error(), Some(PIPE_ERROR_PIPE_BUSY));
        assert_eq!(elapsed.get(), PIPE_RETRY_MAX_ELAPSED_MS);
        assert!(attempts >= 4);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn contract_pipe_concurrent_clients_both_receive_responses() {
        use crate::platform::windows::admin_contract::tests::TempDirGuard;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Barrier};

        let dir = TempDirGuard::new("win_contract_pipe_concurrent");
        let pipe_name = format!(
            r"\\.\pipe\chronos-guard-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let stop = Arc::new(AtomicBool::new(false));

        let server_pipe = pipe_name.clone();
        let server_stop = Arc::clone(&stop);
        let server_store = dir.path().to_path_buf();
        let server_handle = std::thread::spawn(move || {
            let env = FakeGuardEnv {
                hosts_file: server_store.join("hosts"),
                store: server_store,
                ..Default::default()
            };
            super::win_pipe_server::run_test_pipe_server_loop(&server_pipe, server_stop, &env)
        });

        let barrier = Arc::new(Barrier::new(2));
        let mut client_handles = Vec::new();
        for _ in 0..2 {
            let c_pipe = pipe_name.clone();
            let c_barrier = Arc::clone(&barrier);
            client_handles.push(std::thread::spawn(move || {
                c_barrier.wait();
                send_guard_request_to_pipe(&c_pipe, &GuardRequest::Status)
            }));
        }

        for h in client_handles {
            let resp = h.join().expect("client thread panicked");
            assert!(resp.is_ok(), "concurrent pipe client failed: {resp:?}");
        }

        stop.store(true, Ordering::SeqCst);
        super::win_pipe_server::unblock_test_pipe_server(&pipe_name);
        let server_res = server_handle.join().expect("server thread panicked");
        assert!(server_res.is_ok(), "server loop returned err: {server_res:?}");
    }

    #[test]
    fn e3a_6_protection_state_from_guard_status_json_handles_active_expired_invalid() {
        let now = 1_800_000_000i64;

        let active_nuke = serde_json::to_string(&GuardResponse::with_status(GuardStatusPayload {
            running: true,
            anti_cheat_active: true,
            anti_cheat_mode: Some("NUKE".to_string()),
            anti_cheat_nuke_until_utc: Some(now + 3600),
            anti_cheat_status: Some("active".to_string()),
            ..Default::default()
        }))
        .unwrap();
        assert_eq!(
            protection_state_from_guard_status_json(&active_nuke, now),
            format!("ab:{}", now + 3600)
        );

        let active_challenge = serde_json::to_string(&GuardResponse::with_status(GuardStatusPayload {
            running: true,
            anti_cheat_active: true,
            anti_cheat_mode: Some("CHALLENGE".to_string()),
            anti_cheat_status: Some("active".to_string()),
            ..Default::default()
        }))
        .unwrap();
        assert_eq!(
            protection_state_from_guard_status_json(&active_challenge, now),
            "ab:0"
        );

        let expired_nuke = serde_json::to_string(&GuardResponse::with_status(GuardStatusPayload {
            running: true,
            anti_cheat_active: false,
            anti_cheat_mode: Some("NUKE".to_string()),
            anti_cheat_nuke_until_utc: Some(now - 10),
            anti_cheat_status: Some("inactive".to_string()),
            ..Default::default()
        }))
        .unwrap();
        assert_eq!(
            protection_state_from_guard_status_json(&expired_nuke, now),
            "none"
        );

        let parental_contract = serde_json::to_string(&GuardResponse::with_status(GuardStatusPayload {
            running: true,
            contract_active: true,
            contract_mode: Some("PARENTAL".to_string()),
            anti_cheat_status: Some("inactive".to_string()),
            ..Default::default()
        }))
        .unwrap();
        assert_eq!(
            protection_state_from_guard_status_json(&parental_contract, now),
            "parental"
        );

        let unreadable = serde_json::to_string(&GuardResponse::with_status(GuardStatusPayload {
            running: true,
            anti_cheat_unreadable: Some("corrupt".to_string()),
            anti_cheat_status: Some("unreadable".to_string()),
            ..Default::default()
        }))
        .unwrap();
        assert_eq!(
            protection_state_from_guard_status_json(&unreadable, now),
            "unknown"
        );

        assert_eq!(
            protection_state_from_guard_status_json("{not-valid-json", now),
            "unknown"
        );
    }

    #[test]
    fn e3a_guard_log_tamper_request_writes_to_store_tamper_log() {
        let dir = std::env::temp_dir().join(format!("chronos_e3a_guard_log_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let env = FakeGuardEnv {
            hosts_file: dir.join("hosts"),
            store: dir.clone(),
            ..Default::default()
        };
        let resp = handle_guard_request_with(
            GuardRequest::LogTamper {
                kind: "db_corrupt".to_string(),
                detail: "banco corrompido".to_string(),
            },
            &env,
        );
        assert!(resp.ok);
        let events = crate::vault::read_tamper_events_from(
            &crate::platform::windows::admin_contract::contract_tamper_log_path(&dir),
            10,
        );
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, "db_corrupt");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn safeboot_1_pure_registry_entries_exact() {
        let entries = build_safeboot_registry_entries();
        assert_eq!(
            entries,
            vec![
                SafeBootRegistryEntry {
                    subkey: r"SYSTEM\CurrentControlSet\Control\SafeBoot\Minimal\chronos-guard"
                        .to_string(),
                    value_name: String::new(),
                    value_data: "Service".to_string(),
                },
                SafeBootRegistryEntry {
                    subkey: r"SYSTEM\CurrentControlSet\Control\SafeBoot\Network\chronos-guard"
                        .to_string(),
                    value_name: String::new(),
                    value_data: "Service".to_string(),
                },
            ]
        );
    }

    #[test]
    fn safeboot_2_register_writes_and_uninstall_removes_keys_only_without_ab() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("chronos_safeboot_2_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let empty_users = crate::platform::windows::admin_contract::tests::TempDirGuard::new(
            "chronos_safeboot2_empty_users",
        );
        let _roots = DbRootsGuard::isolated_empty(empty_users.path());

        let mut env = FakeGuardEnv {
            hosts_file: dir.join("hosts"),
            store: dir.clone(),
            ..Default::default()
        };
        let exe = Path::new(r"C:\Program Files\Chronos\chronos_guard_win.exe");
        register_guard_service_with(exe, &env).unwrap();

        assert_eq!(
            env.safeboot_keys.borrow().get(SAFEBOOT_MINIMAL_SUBKEY).map(String::as_str),
            Some("Service")
        );
        assert_eq!(
            env.safeboot_keys.borrow().get(SAFEBOOT_NETWORK_SUBKEY).map(String::as_str),
            Some("Service")
        );

        // Regression: with Anti-Burla active, uninstall MUST refuse and keep both SafeBoot keys.
        env.anti_cheat = (true, Some("CHALLENGE".to_string()));
        assert!(uninstall_guard_service_with(&env).is_err());
        assert!(env.safeboot_keys.borrow().contains_key(SAFEBOOT_MINIMAL_SUBKEY));
        assert!(env.safeboot_keys.borrow().contains_key(SAFEBOOT_NETWORK_SUBKEY));

        // Without Anti-Burla, uninstall succeeds and removes both SafeBoot keys.
        env.anti_cheat = (false, None);
        uninstall_guard_service_with(&env).unwrap();
        assert!(!env.safeboot_keys.borrow().contains_key(SAFEBOOT_MINIMAL_SUBKEY));
        assert!(!env.safeboot_keys.borrow().contains_key(SAFEBOOT_NETWORK_SUBKEY));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn safeboot_3_watchdog_recreates_missing_keys_only_when_ab_active() {
        let env = FakeGuardEnv::default();

        // AB inactive: missing keys must NOT be touched.
        assert_eq!(reconcile_safeboot_keys_with(false, &env).unwrap(), 0);
        assert!(env.safeboot_keys.borrow().is_empty());

        // AB active: both missing keys are recreated with "Service".
        assert_eq!(reconcile_safeboot_keys_with(true, &env).unwrap(), 2);
        assert_eq!(
            env.safeboot_keys.borrow().get(SAFEBOOT_MINIMAL_SUBKEY).map(String::as_str),
            Some("Service")
        );
        assert_eq!(
            env.safeboot_keys.borrow().get(SAFEBOOT_NETWORK_SUBKEY).map(String::as_str),
            Some("Service")
        );

        // Idempotent when already present.
        assert_eq!(reconcile_safeboot_keys_with(true, &env).unwrap(), 0);

        // Delete one key while AB is active -> recreated.
        env.safeboot_keys.borrow_mut().remove(SAFEBOOT_NETWORK_SUBKEY);
        assert_eq!(reconcile_safeboot_keys_with(true, &env).unwrap(), 1);
        assert_eq!(
            env.safeboot_keys.borrow().get(SAFEBOOT_NETWORK_SUBKEY).map(String::as_str),
            Some("Service")
        );
    }

    #[test]
    fn safeboot_4_is_safe_mode_logs_once_per_boot_for_cleanboot_1_and_2() {
        let dir = std::env::temp_dir().join(format!("chronos_safeboot_4_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // SM_CLEANBOOT == 0 -> not safe mode, nothing logged even with AB active.
        let mut env = FakeGuardEnv {
            hosts_file: dir.join("hosts"),
            store: dir.clone(),
            cleanboot: 0,
            boot_id: "boot-1".to_string(),
            ..Default::default()
        };
        assert!(!is_safe_mode_with(&env));
        assert!(!check_and_log_safe_mode_with(&env, true, 1_800_000_000));
        assert!(env.tamper_events.borrow().is_empty());

        // SM_CLEANBOOT == 1 (Minimal) with AB off -> does not log.
        env.cleanboot = 1;
        assert!(is_safe_mode_with(&env));
        assert!(!check_and_log_safe_mode_with(&env, false, 1_800_000_005));
        assert!(env.tamper_events.borrow().is_empty());

        // SM_CLEANBOOT == 1 with AB active -> logs once for boot-1.
        assert!(check_and_log_safe_mode_with(&env, true, 1_800_000_010));
        assert_eq!(env.tamper_events.borrow().len(), 1);
        assert_eq!(env.tamper_events.borrow()[0].1, "safe_mode");

        // Second check on same boot-1 -> does NOT log again.
        assert!(!check_and_log_safe_mode_with(&env, true, 1_800_000_015));
        assert_eq!(env.tamper_events.borrow().len(), 1);

        // New boot (boot-2) with SM_CLEANBOOT == 2 (Network) -> logs once for boot-2.
        env.cleanboot = 2;
        env.boot_id = "boot-2".to_string();
        assert!(is_safe_mode_with(&env));
        assert!(check_and_log_safe_mode_with(&env, true, 1_800_000_100));
        assert_eq!(env.tamper_events.borrow().len(), 2);
        assert_eq!(env.tamper_events.borrow()[1].1, "safe_mode");
        assert!(!check_and_log_safe_mode_with(&env, true, 1_800_000_105));
        assert_eq!(env.tamper_events.borrow().len(), 2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn safeboot_5_enforce_blocked_apps_without_app_and_apply_safeboot_ipc() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("chronos_safeboot_5_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let empty_users = crate::platform::windows::admin_contract::tests::TempDirGuard::new(
            "chronos_safeboot5_empty_users",
        );
        let _roots = DbRootsGuard::isolated_empty(empty_users.path());

        let owner_sid = "S-1-5-21-100-200-300-1001".to_string();
        let procs = vec![
            GuardProcessInfo {
                pid: 2001,
                exe_path: PathBuf::from(r"C:\Program Files\WindowsApps\Microsoft.WindowsNotepad\Notepad.exe"),
                user_sid: Some(owner_sid.clone()),
                session_id: 1,
                is_critical_or_protected: false,
            },
            GuardProcessInfo {
                pid: 2002,
                exe_path: PathBuf::from(r"C:\Windows\System32\csrss.exe"),
                user_sid: Some(owner_sid.clone()),
                session_id: 1,
                is_critical_or_protected: false,
            },
            GuardProcessInfo {
                pid: 2003,
                exe_path: PathBuf::from(r"C:\Program Files\WindowsApps\Microsoft.WindowsNotepad\Notepad.exe"),
                user_sid: Some("S-1-5-21-999-999-999-1002".to_string()),
                session_id: 1,
                is_critical_or_protected: false,
            },
            GuardProcessInfo {
                pid: 2004,
                exe_path: PathBuf::from(r"C:\Program Files\Chronos\chronos_app.exe"),
                user_sid: Some(owner_sid.clone()),
                session_id: 1,
                is_critical_or_protected: false,
            },
        ];
        let mut killed = Vec::new();
        let count = enforce_blocked_apps_for_processes(
            &procs,
            &["notepad.exe".to_string()],
            Some(&owner_sid),
            1,
            |pid| {
                killed.push(pid);
                Ok(())
            },
        );
        assert_eq!(count, 1);
        assert_eq!(killed, vec![2001]);

        let mut env = FakeGuardEnv {
            hosts_file: dir.join("hosts"),
            store: dir.clone(),
            ..Default::default()
        };
        let add_resp = handle_guard_request_with(GuardRequest::ApplySafeBoot { remove: false }, &env);
        assert!(add_resp.ok);
        assert_eq!(
            env.safeboot_keys.borrow().get(SAFEBOOT_MINIMAL_SUBKEY).map(String::as_str),
            Some("Service")
        );

        env.anti_cheat = (true, Some("NUKE".to_string()));
        let deny_resp = handle_guard_request_with(GuardRequest::ApplySafeBoot { remove: true }, &env);
        assert!(!deny_resp.ok);
        assert!(env.safeboot_keys.borrow().contains_key(SAFEBOOT_NETWORK_SUBKEY));

        env.anti_cheat = (false, None);
        let ok_resp = handle_guard_request_with(GuardRequest::ApplySafeBoot { remove: true }, &env);
        assert!(ok_resp.ok);
        assert!(env.safeboot_keys.borrow().is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn private_w_1_and_2_pure_policy_ops_exact_and_incognito_zero_only_removes() {
        use crate::platform::windows::admin_contract::{
            BRAVE_POLICY_SUBKEY, CHROME_POLICY_SUBKEY, EDGE_POLICY_SUBKEY,
        };
        let all_on = build_chromium_browser_policy_ops(true, true);
        assert_eq!(
            all_on,
            vec![
                BrowserPolicyOp::SetDword {
                    subkey: EDGE_POLICY_SUBKEY,
                    value_name: "InPrivateModeAvailability",
                    value: 1,
                },
                BrowserPolicyOp::SetDword {
                    subkey: CHROME_POLICY_SUBKEY,
                    value_name: "IncognitoModeAvailability",
                    value: 1,
                },
                BrowserPolicyOp::SetDword {
                    subkey: BRAVE_POLICY_SUBKEY,
                    value_name: "IncognitoModeAvailability",
                    value: 1,
                },
                BrowserPolicyOp::SetDword {
                    subkey: EDGE_POLICY_SUBKEY,
                    value_name: "BrowserGuestModeEnabled",
                    value: 0,
                },
                BrowserPolicyOp::SetDword {
                    subkey: EDGE_POLICY_SUBKEY,
                    value_name: "BrowserAddPersonEnabled",
                    value: 0,
                },
                BrowserPolicyOp::SetDword {
                    subkey: CHROME_POLICY_SUBKEY,
                    value_name: "BrowserGuestModeEnabled",
                    value: 0,
                },
                BrowserPolicyOp::SetDword {
                    subkey: CHROME_POLICY_SUBKEY,
                    value_name: "BrowserAddPersonEnabled",
                    value: 0,
                },
                BrowserPolicyOp::SetDword {
                    subkey: BRAVE_POLICY_SUBKEY,
                    value_name: "BrowserGuestModeEnabled",
                    value: 0,
                },
                BrowserPolicyOp::SetDword {
                    subkey: BRAVE_POLICY_SUBKEY,
                    value_name: "BrowserAddPersonEnabled",
                    value: 0,
                },
            ]
        );

        let inc_off = build_incognito_policy_ops(false);
        assert_eq!(
            inc_off,
            vec![
                BrowserPolicyOp::DeleteValue {
                    subkey: EDGE_POLICY_SUBKEY,
                    value_name: "InPrivateModeAvailability",
                },
                BrowserPolicyOp::DeleteValue {
                    subkey: CHROME_POLICY_SUBKEY,
                    value_name: "IncognitoModeAvailability",
                },
                BrowserPolicyOp::DeleteValue {
                    subkey: BRAVE_POLICY_SUBKEY,
                    value_name: "IncognitoModeAvailability",
                },
            ]
        );
    }

    #[test]
    fn private_w_3_fake_env_preserves_extension_install_forcelist_on_apply_and_remove() {
        use crate::platform::windows::admin_contract::tests::{
            base_fake_state, FakeWinAdminSystem, TempDirGuard,
        };
        use crate::platform::windows::admin_contract::{
            execute_apply_store_extensions, store_extensions_status, WinAdminSystem,
            BRAVE_POLICY_SUBKEY, CHROME_FORCELIST_SUBKEY, CHROME_POLICY_SUBKEY,
            EDGE_FORCELIST_SUBKEY, EDGE_POLICY_SUBKEY,
        };

        let dir = TempDirGuard::new("chronos_private_w_forcelist");
        let sys = FakeWinAdminSystem::new(dir.path().to_path_buf(), base_fake_state());
        execute_apply_store_extensions(&sys, true, true, false).unwrap();
        assert_eq!(store_extensions_status(&sys), (true, true));
        let edge_before = sys.reg_list_sz_values(EDGE_FORCELIST_SUBKEY).unwrap();
        let chrome_before = sys.reg_list_sz_values(CHROME_FORCELIST_SUBKEY).unwrap();

        let env = FakeGuardEnv {
            hosts_file: dir.path().join("hosts"),
            store: dir.path().to_path_buf(),
            admin_system: Some(sys),
            ..Default::default()
        };

        assert!(handle_guard_request_with(GuardRequest::SetIncognito { blocked: true }, &env).ok);
        assert!(handle_guard_request_with(GuardRequest::SetGuest { blocked: true }, &env).ok);

        let sys_ref = env.admin_system().unwrap();
        assert_eq!(store_extensions_status(sys_ref), (true, true));
        assert_eq!(sys_ref.reg_list_sz_values(EDGE_FORCELIST_SUBKEY).unwrap(), edge_before);
        assert_eq!(sys_ref.reg_list_sz_values(CHROME_FORCELIST_SUBKEY).unwrap(), chrome_before);
        assert_eq!(sys_ref.reg_get_dword(EDGE_POLICY_SUBKEY, "InPrivateModeAvailability").unwrap(), Some(1));
        assert_eq!(sys_ref.reg_get_dword(CHROME_POLICY_SUBKEY, "IncognitoModeAvailability").unwrap(), Some(1));
        assert_eq!(sys_ref.reg_get_dword(BRAVE_POLICY_SUBKEY, "IncognitoModeAvailability").unwrap(), Some(1));
        assert_eq!(sys_ref.reg_get_dword(EDGE_POLICY_SUBKEY, "BrowserGuestModeEnabled").unwrap(), Some(0));
        assert_eq!(sys_ref.reg_get_dword(EDGE_POLICY_SUBKEY, "BrowserAddPersonEnabled").unwrap(), Some(0));

        // Turning off removes only privacy values and preserves ExtensionInstallForcelist.
        assert!(handle_guard_request_with(GuardRequest::SetIncognito { blocked: false }, &env).ok);
        assert!(handle_guard_request_with(GuardRequest::SetGuest { blocked: false }, &env).ok);
        assert_eq!(store_extensions_status(sys_ref), (true, true));
        assert_eq!(sys_ref.reg_list_sz_values(EDGE_FORCELIST_SUBKEY).unwrap(), edge_before);
        assert_eq!(sys_ref.reg_list_sz_values(CHROME_FORCELIST_SUBKEY).unwrap(), chrome_before);
        assert_eq!(sys_ref.reg_get_dword(EDGE_POLICY_SUBKEY, "InPrivateModeAvailability").unwrap(), None);
        assert_eq!(sys_ref.reg_get_dword(CHROME_POLICY_SUBKEY, "IncognitoModeAvailability").unwrap(), None);
        assert_eq!(sys_ref.reg_get_dword(BRAVE_POLICY_SUBKEY, "IncognitoModeAvailability").unwrap(), None);
        assert_eq!(sys_ref.reg_get_dword(EDGE_POLICY_SUBKEY, "BrowserGuestModeEnabled").unwrap(), None);
        assert_eq!(sys_ref.reg_get_dword(EDGE_POLICY_SUBKEY, "BrowserAddPersonEnabled").unwrap(), None);
    }

    #[test]
    fn private_w_4_set_incognito_and_set_guest_zero_refused_with_anti_cheat_accepted_without() {
        use crate::platform::windows::admin_contract::tests::{
            base_fake_state, FakeWinAdminSystem, TempDirGuard,
        };
        use crate::platform::windows::admin_contract::{WinAdminSystem, EDGE_POLICY_SUBKEY};

        let dir = TempDirGuard::new("chronos_private_w_ab");
        let mut env = FakeGuardEnv {
            hosts_file: dir.path().join("hosts"),
            store: dir.path().to_path_buf(),
            admin_system: Some(FakeWinAdminSystem::new(
                dir.path().to_path_buf(),
                base_fake_state(),
            )),
            anti_cheat: (true, Some("CHALLENGE".to_string())),
            ..Default::default()
        };

        assert!(handle_guard_request_with(GuardRequest::SetIncognito { blocked: true }, &env).ok);
        assert!(handle_guard_request_with(GuardRequest::SetGuest { blocked: true }, &env).ok);

        let deny_inc = handle_guard_request_with(GuardRequest::SetIncognito { blocked: false }, &env);
        assert!(!deny_inc.ok);
        assert_eq!(
            env.admin_system().unwrap().reg_get_dword(EDGE_POLICY_SUBKEY, "InPrivateModeAvailability").unwrap(),
            Some(1)
        );

        let deny_guest = handle_guard_request_with(GuardRequest::SetGuest { blocked: false }, &env);
        assert!(!deny_guest.ok);
        assert_eq!(
            env.admin_system().unwrap().reg_get_dword(EDGE_POLICY_SUBKEY, "BrowserGuestModeEnabled").unwrap(),
            Some(0)
        );

        env.anti_cheat = (false, None);
        assert!(handle_guard_request_with(GuardRequest::SetIncognito { blocked: false }, &env).ok);
        assert!(handle_guard_request_with(GuardRequest::SetGuest { blocked: false }, &env).ok);
        assert_eq!(
            env.admin_system().unwrap().reg_get_dword(EDGE_POLICY_SUBKEY, "InPrivateModeAvailability").unwrap(),
            None
        );
        assert_eq!(
            env.admin_system().unwrap().reg_get_dword(EDGE_POLICY_SUBKEY, "BrowserGuestModeEnabled").unwrap(),
            None
        );
    }

    #[test]
    fn private_w_5_watchdog_reapplies_when_ab_on_and_config_1_skips_when_config_0() {
        use crate::platform::windows::admin_contract::tests::{
            base_fake_state, FakeWinAdminSystem, TempDirGuard,
        };
        use crate::platform::windows::admin_contract::{
            WinAdminSystem, BRAVE_POLICY_SUBKEY, CHROME_POLICY_SUBKEY, EDGE_POLICY_SUBKEY,
        };

        let dir = TempDirGuard::new("chronos_private_w_watchdog");
        let ff_dir = dir.path().join("Mozilla Firefox");
        std::fs::create_dir_all(&ff_dir).unwrap();
        let env = FakeGuardEnv {
            hosts_file: dir.path().join("hosts"),
            store: dir.path().to_path_buf(),
            ff_dirs: vec![ff_dir.clone()],
            admin_system: Some(FakeWinAdminSystem::new(
                dir.path().to_path_buf(),
                base_fake_state(),
            )),
            anti_cheat: (false, None),
            ..Default::default()
        };

        // 1. Config=1, apply initially then delete Edge/Firefox values externally.
        assert!(handle_guard_request_with(GuardRequest::SetIncognito { blocked: true }, &env).ok);
        assert!(handle_guard_request_with(GuardRequest::SetGuest { blocked: true }, &env).ok);
        let sys_ref = env.admin_system().unwrap();
        sys_ref.reg_delete_value(EDGE_POLICY_SUBKEY, "InPrivateModeAvailability").unwrap();
        sys_ref.reg_delete_value(BRAVE_POLICY_SUBKEY, "BrowserGuestModeEnabled").unwrap();
        let ff_policy = firefox_policy_path_for_install_dir(&ff_dir);
        std::fs::remove_file(&ff_policy).unwrap();

        // With AB off -> does not repair.
        assert_eq!(reconcile_browser_privacy_policies_with(false, &env).unwrap(), 0);
        assert_eq!(sys_ref.reg_get_dword(EDGE_POLICY_SUBKEY, "InPrivateModeAvailability").unwrap(), None);

        // With AB on + config=1 -> repairs deleted values and becomes idempotent.
        assert_eq!(reconcile_browser_privacy_policies_with(true, &env).unwrap(), 3);
        assert_eq!(sys_ref.reg_get_dword(EDGE_POLICY_SUBKEY, "InPrivateModeAvailability").unwrap(), Some(1));
        assert_eq!(sys_ref.reg_get_dword(CHROME_POLICY_SUBKEY, "IncognitoModeAvailability").unwrap(), Some(1));
        assert_eq!(sys_ref.reg_get_dword(BRAVE_POLICY_SUBKEY, "BrowserGuestModeEnabled").unwrap(), Some(0));
        assert!(std::fs::read_to_string(&ff_policy).unwrap().contains("DisablePrivateBrowsing"));
        assert_eq!(reconcile_browser_privacy_policies_with(true, &env).unwrap(), 0);

        // 2. Config=0 -> watchdog with AB on does NOT reapply.
        assert!(handle_guard_request_with(GuardRequest::SetIncognito { blocked: false }, &env).ok);
        assert!(handle_guard_request_with(GuardRequest::SetGuest { blocked: false }, &env).ok);
        assert_eq!(reconcile_browser_privacy_policies_with(true, &env).unwrap(), 0);
        assert_eq!(sys_ref.reg_get_dword(EDGE_POLICY_SUBKEY, "InPrivateModeAvailability").unwrap(), None);
        assert_eq!(sys_ref.reg_get_dword(EDGE_POLICY_SUBKEY, "BrowserGuestModeEnabled").unwrap(), None);
        assert!(!ff_policy.exists());
    }

    #[test]
    fn private_w_6_firefox_policies_json_preserves_existing_keys_and_creates_when_missing() {
        use crate::platform::windows::admin_contract::tests::{
            base_fake_state, FakeWinAdminSystem, TempDirGuard,
        };

        let dir = TempDirGuard::new("chronos_private_w_ff");
        let ff_existing_dir = dir.path().join("Mozilla Firefox");
        let ff_missing_dir = dir.path().join("LibreWolf");
        std::fs::create_dir_all(ff_existing_dir.join("distribution")).unwrap();
        std::fs::create_dir_all(&ff_missing_dir).unwrap();

        let existing_policy_path = firefox_policy_path_for_install_dir(&ff_existing_dir);
        let missing_policy_path = firefox_policy_path_for_install_dir(&ff_missing_dir);
        std::fs::write(
            &existing_policy_path,
            r#"{
  "policies": {
    "DisableTelemetry": true,
    "ExtensionSettings": {
      "chronos-focus@chronos.local": {
        "installation_mode": "force_installed"
      }
    }
  }
}
"#,
        )
        .unwrap();

        let env = FakeGuardEnv {
            hosts_file: dir.path().join("hosts"),
            store: dir.path().to_path_buf(),
            ff_dirs: vec![ff_existing_dir, ff_missing_dir],
            admin_system: Some(FakeWinAdminSystem::new(
                dir.path().to_path_buf(),
                base_fake_state(),
            )),
            ..Default::default()
        };

        assert!(handle_guard_request_with(GuardRequest::SetIncognito { blocked: true }, &env).ok);

        let existing_parsed: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&existing_policy_path).unwrap()).unwrap();
        assert_eq!(existing_parsed["policies"]["DisablePrivateBrowsing"], true);
        assert_eq!(existing_parsed["policies"]["DisableTelemetry"], true);
        assert_eq!(
            existing_parsed["policies"]["ExtensionSettings"]["chronos-focus@chronos.local"]["installation_mode"],
            "force_installed"
        );

        let missing_parsed: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&missing_policy_path).unwrap()).unwrap();
        assert_eq!(missing_parsed["policies"]["DisablePrivateBrowsing"], true);

        // Disabling removes only DisablePrivateBrowsing and preserves other keys.
        assert!(handle_guard_request_with(GuardRequest::SetIncognito { blocked: false }, &env).ok);
        let after_off: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&existing_policy_path).unwrap()).unwrap();
        assert!(after_off["policies"].get("DisablePrivateBrowsing").is_none());
        assert_eq!(after_off["policies"]["DisableTelemetry"], true);
        assert_eq!(
            after_off["policies"]["ExtensionSettings"]["chronos-focus@chronos.local"]["installation_mode"],
            "force_installed"
        );
        assert!(!missing_policy_path.exists());
    }

    #[test]
    fn private_w_7_pipe_set_incognito_and_set_guest_roundtrip() {
        use crate::platform::windows::admin_contract::tests::{
            base_fake_state, FakeWinAdminSystem, TempDirGuard,
        };
        let dir = TempDirGuard::new("chronos_private_w_pipe");
        let ff_dir = dir.path().join("Mozilla Firefox");
        std::fs::create_dir_all(&ff_dir).unwrap();
        let env = FakeGuardEnv {
            hosts_file: dir.path().join("hosts"),
            store: dir.path().to_path_buf(),
            ff_dirs: vec![ff_dir],
            admin_system: Some(FakeWinAdminSystem::new(
                dir.path().to_path_buf(),
                base_fake_state(),
            )),
            ..Default::default()
        };
        let inc_resp: GuardResponse = serde_json::from_str(
            handle_guard_request_json_line(r#"{"cmd":"set_incognito","blocked":true}"#, &env)
                .trim(),
        )
        .unwrap();
        assert!(inc_resp.ok, "set_incognito pipe failed: {inc_resp:?}");

        let guest_resp: GuardResponse = serde_json::from_str(
            handle_guard_request_json_line(r#"{"cmd":"set_guest","blocked":true}"#, &env).trim(),
        )
        .unwrap();
        assert!(guest_resp.ok, "set_guest pipe failed: {guest_resp:?}");
    }

    struct EnvVarGuard {
        key: &'static str,
        prev: Option<std::ffi::OsString>,
    }

    impl EnvVarGuard {
        fn set(key: &'static str, val: &std::ffi::OsStr) -> Self {
            let prev = std::env::var_os(key);
            std::env::set_var(key, val);
            Self { key, prev }
        }
    }

    impl Drop for EnvVarGuard {
        fn drop(&mut self) {
            match &self.prev {
                Some(v) => std::env::set_var(self.key, v),
                None => std::env::remove_var(self.key),
            }
        }
    }

    #[test]
    fn db_restore_w_1_corrupt_candidate_db_returns_empty_without_touching_global_db() {
        use crate::platform::windows::admin_contract::tests::TempDirGuard;

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = TempDirGuard::new("chronos_db_restore_w_1");
        let store_dir = dir.path().join("store");
        let empty_users = dir.path().join("empty_users");
        std::fs::create_dir_all(&store_dir).unwrap();
        std::fs::create_dir_all(&empty_users).unwrap();
        let _roots = DbRootsGuard::isolated_empty(&empty_users);

        let corrupt_db = dir.path().join("corrupt_chronos.db");
        std::fs::write(&corrupt_db, b"not-a-valid-sqlite-database").unwrap();

        let no_rules_db = dir.path().join("no_rules_chronos.db");
        {
            let conn = rusqlite::Connection::open(&no_rules_db).unwrap();
            conn.execute("CREATE TABLE dummy (id INTEGER PRIMARY KEY)", []).unwrap();
        }

        let _store_guard = EnvVarGuard::set("CHRONOS_PROGRAM_DATA_DIR", store_dir.as_os_str());
        let conn_was_none = crate::db::try_get_conn().is_none();
        let prev_db_health = crate::db::current_db_health();

        {
            let _db_guard = EnvVarGuard::set("CHRONOS_DB_PATH", corrupt_db.as_os_str());
            let patterns = RealGuardEnv.active_blocked_app_patterns();
            assert!(patterns.is_empty(), "corrupt DB must yield empty blocked patterns");
            if conn_was_none {
                assert!(
                    crate::db::try_get_conn().is_none(),
                    "guard must not initialize global crate::db on corrupt DB"
                );
            }
            assert_eq!(
                crate::db::current_db_health(),
                prev_db_health,
                "guard must not call init_db / mutate global LAST_DB_HEALTH on corrupt DB"
            );
        }

        {
            let _db_guard = EnvVarGuard::set("CHRONOS_DB_PATH", no_rules_db.as_os_str());
            let patterns = RealGuardEnv.active_blocked_app_patterns();
            assert!(patterns.is_empty(), "DB without rules table must yield empty blocked patterns");
            if conn_was_none {
                assert!(
                    crate::db::try_get_conn().is_none(),
                    "guard must not initialize global crate::db when rules table is missing"
                );
            }
            assert_eq!(
                crate::db::current_db_health(),
                prev_db_health,
                "guard must not call init_db / mutate global LAST_DB_HEALTH when rules table is missing"
            );
            let check_conn = rusqlite::Connection::open(&no_rules_db).unwrap();
            let rules_created = check_conn
                .query_row(
                    "SELECT 1 FROM sqlite_master WHERE type='table' AND name='rules'",
                    [],
                    |r| r.get::<_, i64>(0),
                )
                .is_ok();
            assert!(
                !rules_created,
                "guard must not open/migrate user DB with init_db"
            );
        }

        let renamed_corrupt = dir.path().join("corrupt_chronos.db.corrupt-test");
        std::fs::rename(&corrupt_db, &renamed_corrupt).unwrap();
        assert!(renamed_corrupt.exists());

        let renamed_no_rules = dir.path().join("no_rules_chronos.db.corrupt-test");
        std::fs::rename(&no_rules_db, &renamed_no_rules).unwrap();
        assert!(renamed_no_rules.exists());
    }

    #[test]
    fn db_restore_w_2_valid_candidate_db_returns_patterns_and_leaves_no_global_handle() {
        use crate::platform::windows::admin_contract::tests::TempDirGuard;

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = TempDirGuard::new("chronos_db_restore_w_2");
        let store_dir = dir.path().join("store");
        let empty_users = dir.path().join("empty_users");
        std::fs::create_dir_all(&store_dir).unwrap();
        std::fs::create_dir_all(&empty_users).unwrap();
        let _roots = DbRootsGuard::isolated_empty(&empty_users);
        let db_path = dir.path().join("valid_chronos.db");

        let write_valid_db = |path: &Path, entity_id: &str, display_name: &str, pattern: &str| {
            let conn = rusqlite::Connection::open(path).unwrap();
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_utc INTEGER NOT NULL);
                 CREATE TABLE IF NOT EXISTS rules (
                     entity_id TEXT PRIMARY KEY,
                     display_name TEXT NOT NULL,
                     daily_quota_seconds INTEGER NOT NULL,
                     is_blocked_completely INTEGER NOT NULL DEFAULT 0,
                     mode TEXT NOT NULL DEFAULT 'SELF_CONTROL',
                     target_type TEXT NOT NULL DEFAULT 'APP',
                     pattern TEXT,
                     weekend_quota_seconds INTEGER,
                     schedule_json TEXT,
                     breath_seconds INTEGER NOT NULL DEFAULT 0,
                     device_scope_json TEXT
                 );
                 CREATE TABLE IF NOT EXISTS usage_intervals (
                     interval_id TEXT PRIMARY KEY,
                     entity_id TEXT NOT NULL,
                     device_id TEXT NOT NULL,
                     started_at_utc INTEGER NOT NULL,
                     ended_at_utc INTEGER NOT NULL
                 );
                 CREATE TABLE IF NOT EXISTS emergency_tokens (
                     id INTEGER PRIMARY KEY CHECK (id = 1),
                     remaining_tokens INTEGER NOT NULL DEFAULT 2,
                     leisure_locked_until_utc INTEGER NOT NULL DEFAULT 0
                 );
                 CREATE TABLE IF NOT EXISTS whitelist_groups (
                     group_id TEXT PRIMARY KEY,
                     display_name TEXT NOT NULL,
                     items TEXT NOT NULL,
                     created_at_utc INTEGER NOT NULL DEFAULT 0
                 );",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, target_type, pattern)
                 VALUES (?1, ?2, 0, 1, 'APP', ?3)",
                rusqlite::params![entity_id, display_name, pattern],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, target_type, pattern)
                 VALUES ('notepad', 'Notepad', 3600, 0, 'APP', 'notepad.exe')",
                [],
            )
            .unwrap();
        };

        write_valid_db(&db_path, "discord", "Discord", "discord.exe");

        let _store_guard = EnvVarGuard::set("CHRONOS_PROGRAM_DATA_DIR", store_dir.as_os_str());
        let _db_guard = EnvVarGuard::set("CHRONOS_DB_PATH", db_path.as_os_str());
        let conn_was_none = crate::db::try_get_conn().is_none();
        let prev_db_health = crate::db::current_db_health();

        let patterns = RealGuardEnv.active_blocked_app_patterns();
        assert!(patterns.contains(&"discord.exe".to_string()));
        assert!(patterns.contains(&"discord".to_string()));
        assert!(!patterns.contains(&"notepad.exe".to_string()));
        if conn_was_none {
            assert!(
                crate::db::try_get_conn().is_none(),
                "guard must not initialize global crate::db on valid DB"
            );
        }
        assert_eq!(crate::db::current_db_health(), prev_db_health);

        let renamed = dir.path().join("valid_chronos.db.corrupt-20261206-1850");
        std::fs::rename(&db_path, &renamed).unwrap();
        assert!(renamed.exists());
        assert!(!db_path.exists());

        // Replacing the DB at the same path immediately reflects new rules (no stale handle).
        write_valid_db(&db_path, "steam", "Steam", "steam.exe");
        let patterns_after = RealGuardEnv.active_blocked_app_patterns();
        assert!(patterns_after.contains(&"steam.exe".to_string()));
        assert!(!patterns_after.contains(&"discord.exe".to_string()));
    }

    fn init_e3b3_db_file(db_path: &Path) {
        let conn = rusqlite::Connection::open(db_path).expect("open test db");
        crate::db::init_schema_on_conn(&conn).expect("init schema");
        conn.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, updated_at_utc, target_type, pattern)
             VALUES ('discord', 'Discord', 0, 1, 'SELF_CONTROL', 100, 'APP', 'discord.exe')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, updated_at_utc, target_type, pattern)
             VALUES ('yt', 'YouTube', 3600, 0, 'SELF_CONTROL', 100, 'SITE', 'youtube.com')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, updated_at_utc, target_type, pattern)
             VALUES ('reddit', 'Reddit', 0, 1, 'SELF_CONTROL', 100, 'SITE', 'reddit.com')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, updated_at_utc, target_type, pattern)
             VALUES ('notepad', 'Notepad', 3600, 0, 'SELF_CONTROL', 100, 'APP', 'notepad.exe')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO whitelist_groups (group_id, display_name, items, created_at_utc)
             VALUES ('wl1', 'Estudos', 'docs.rs', 100)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO app_config (key, value, updated_at_utc)
             VALUES ('anti_cheat_mode', 'CHALLENGE', 100)
             ON CONFLICT(key) DO UPDATE SET value = 'CHALLENGE'",
            [],
        )
        .unwrap();
    }

    #[test]
    fn e3b3_1_guard_cycle_writes_snapshot_and_skips_when_unchanged() {
        use crate::platform::windows::admin_contract::tests::TempDirGuard;

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = TempDirGuard::new("chronos_e3b3_1");
        let store_dir = dir.path().join("store");
        std::fs::create_dir_all(&store_dir).unwrap();
        let db_path = dir.path().join("chronos.db");
        init_e3b3_db_file(&db_path);

        let now_utc = 1_700_000_100i64;
        let conn_was_none = crate::db::try_get_conn().is_none();
        let wrote_first =
            sync_rules_snapshot_from_dbs_at(&store_dir, std::slice::from_ref(&db_path), now_utc)
                .expect("first guard sync must succeed");
        assert!(wrote_first, "first cycle with healthy DB must write rules_snapshot.json");

        let snap_file = rules_snapshot_path(&store_dir);
        assert!(snap_file.is_file(), "rules_snapshot.json must exist");
        let raw_first = std::fs::read(&snap_file).unwrap();
        let parsed = crate::rules_snapshot::RulesSnapshot::from_json(
            std::str::from_utf8(&raw_first).unwrap(),
        )
        .expect("saved rules_snapshot.json must be valid");
        let expected = {
            let conn = rusqlite::Connection::open_with_flags(
                &db_path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .unwrap();
            crate::rules_snapshot::snapshot_from_conn_at(&conn, now_utc)
        };
        assert_eq!(parsed, expected);

        let mtime_before = std::fs::metadata(&snap_file).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));

        let wrote_second = sync_rules_snapshot_from_dbs_at(
            &store_dir,
            std::slice::from_ref(&db_path),
            now_utc + 10,
        )
        .expect("second guard sync must succeed");
        assert!(!wrote_second, "unchanged DB must not rewrite rules_snapshot.json");
        assert_eq!(std::fs::read(&snap_file).unwrap(), raw_first);
        assert_eq!(
            std::fs::metadata(&snap_file).unwrap().modified().unwrap(),
            mtime_before
        );

        // Truncated real DB must never overwrite the persisted snapshot.
        let full_db = std::fs::read(&db_path).unwrap();
        std::fs::write(&db_path, &full_db[..full_db.len() / 2]).unwrap();
        let wrote_corrupt = sync_rules_snapshot_from_dbs_at(
            &store_dir,
            std::slice::from_ref(&db_path),
            now_utc + 20,
        )
        .expect("corrupt DB sync must not error");
        assert!(!wrote_corrupt, "corrupt DB must not overwrite rules_snapshot.json");
        assert_eq!(std::fs::read(&snap_file).unwrap(), raw_first);

        if conn_was_none {
            assert!(crate::db::try_get_conn().is_none());
        }
    }

    #[test]
    fn e3b3_2_atomic_write_preserves_existing_file_on_write_failure() {
        use crate::platform::windows::admin_contract::tests::TempDirGuard;

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = TempDirGuard::new("chronos_e3b3_2");
        let store_dir = dir.path().join("store");
        std::fs::create_dir_all(&store_dir).unwrap();
        let db_path = dir.path().join("chronos.db");
        init_e3b3_db_file(&db_path);

        let old_snap = {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            crate::rules_snapshot::snapshot_from_conn_at(&conn, 1_700_000_000)
        };
        let mut new_snap = old_snap.clone();
        new_snap.anti_cheat_mode = "NUKE".to_string();

        let snap_file = rules_snapshot_path(&store_dir);
        let old_bytes = old_snap.to_json().unwrap().into_bytes();
        std::fs::write(&snap_file, &old_bytes).unwrap();

        let res = write_rules_snapshot_with_writer(&store_dir, &new_snap, |tmp_path, _| {
            std::fs::write(tmp_path, b"partial-corrupt-bytes")?;
            Err(std::io::Error::new(
                std::io::ErrorKind::Other,
                "simulated write failure",
            ))
        });
        assert!(res.is_err(), "simulated write failure must return Err");
        assert_eq!(
            std::fs::read(&snap_file).unwrap(),
            old_bytes,
            "existing rules_snapshot.json must remain intact after failed atomic write"
        );
        let leftovers: Vec<_> = std::fs::read_dir(&store_dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "temp file must be cleaned up on failure");
    }

    #[test]
    fn e3b3_3_corrupt_db_with_snapshot_returns_total_blocked_apps() {
        use crate::platform::windows::admin_contract::tests::TempDirGuard;

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = TempDirGuard::new("chronos_e3b3_3");
        let store_dir = dir.path().join("store");
        let empty_users = dir.path().join("empty_users");
        std::fs::create_dir_all(&store_dir).unwrap();
        std::fs::create_dir_all(&empty_users).unwrap();
        let _roots = DbRootsGuard::isolated_empty(&empty_users);
        let db_path = dir.path().join("chronos.db");
        init_e3b3_db_file(&db_path);

        let snap = {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            crate::rules_snapshot::snapshot_from_conn_at(&conn, 1_700_000_000)
        };
        std::fs::write(rules_snapshot_path(&store_dir), snap.to_json().unwrap()).unwrap();
        // Cut/truncate the real database on disk (valid SQLite header, truncated body)
        let full_db = std::fs::read(&db_path).unwrap();
        std::fs::write(&db_path, &full_db[..full_db.len() / 2]).unwrap();

        let _store_guard = EnvVarGuard::set("CHRONOS_PROGRAM_DATA_DIR", store_dir.as_os_str());
        let _db_guard = EnvVarGuard::set("CHRONOS_DB_PATH", db_path.as_os_str());
        let conn_was_none = crate::db::try_get_conn().is_none();

        let patterns = RealGuardEnv.active_blocked_app_patterns();
        assert!(
            patterns.contains(&"discord.exe".to_string()),
            "corrupt DB + snapshot must block discord.exe, got {patterns:?}"
        );
        assert!(
            patterns.contains(&"discord".to_string()),
            "corrupt DB + snapshot must block discord, got {patterns:?}"
        );
        assert!(
            !patterns.contains(&"notepad.exe".to_string()),
            "non-blocked quota app must not be in active_blocked_app_patterns: {patterns:?}"
        );
        if conn_was_none {
            assert!(crate::db::try_get_conn().is_none());
        }
    }

    #[test]
    fn e3b3_4_missing_or_corrupt_snapshot_returns_empty_without_panic() {
        use crate::platform::windows::admin_contract::tests::TempDirGuard;

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = TempDirGuard::new("chronos_e3b3_4");
        let store_dir = dir.path().join("store");
        let empty_users = dir.path().join("empty_users");
        std::fs::create_dir_all(&store_dir).unwrap();
        std::fs::create_dir_all(&empty_users).unwrap();
        let _roots = DbRootsGuard::isolated_empty(&empty_users);
        let db_path = dir.path().join("chronos.db");
        std::fs::write(&db_path, b"corrupt-db").unwrap();

        let _store_guard = EnvVarGuard::set("CHRONOS_PROGRAM_DATA_DIR", store_dir.as_os_str());
        let _db_guard = EnvVarGuard::set("CHRONOS_DB_PATH", db_path.as_os_str());

        let missing_res = std::panic::catch_unwind(|| RealGuardEnv.active_blocked_app_patterns());
        assert_eq!(missing_res.expect("missing snapshot must not panic"), Vec::<String>::new());

        std::fs::write(rules_snapshot_path(&store_dir), b"{corrupt json").unwrap();
        let corrupt_res = std::panic::catch_unwind(|| RealGuardEnv.active_blocked_app_patterns());
        assert_eq!(corrupt_res.expect("corrupt snapshot must not panic"), Vec::<String>::new());
    }

    #[test]
    fn e3b3_5_app_corrupt_db_with_protection_and_snapshot_loads_snapshot() {
        use crate::platform::windows::admin_contract::tests::TempDirGuard;

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::rules_snapshot::clear_loaded_rules_snapshot();
        let dir = TempDirGuard::new("chronos_e3b3_5");
        let store_dir = dir.path().join("store");
        std::fs::create_dir_all(&store_dir).unwrap();
        let db_path = dir.path().join("chronos.db");
        init_e3b3_db_file(&db_path);
        {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            let (bak, _) = crate::db::backup_paths_for(&db_path);
            conn.execute("VACUUM INTO ?1", [&bak.to_string_lossy().into_owned()])
                .expect("create backup");
            let snap = crate::rules_snapshot::snapshot_from_conn_at(&conn, 1_700_000_000);
            std::fs::write(rules_snapshot_path(&store_dir), snap.to_json().unwrap()).unwrap();
        }

        // Cut the DB so init_db fails with Corrupt
        std::fs::write(&db_path, b"corrupt-truncated-db").unwrap();
        let mut absent = Some(crate::db::DbAbsentGuard::new());
        assert!(crate::db::init_db(&db_path.to_string_lossy()).is_err());

        let loaded = load_snapshot_from_windows_guard_for_corrupt_db_with(&store_dir, "ab:0");
        assert!(loaded, "corrupt DB + protection + valid JSON must load snapshot");
        assert!(crate::api::simple::has_loaded_rules_snapshot());

        let statuses = crate::engine::get_all_site_rules_status();
        let reddit = statuses.iter().find(|s| s.entity_id == "reddit").unwrap();
        assert!(reddit.is_blocked);
        let yt = statuses.iter().find(|s| s.entity_id == "yt").unwrap();
        assert_eq!(yt.daily_quota_seconds, 1800, "degraded quota must be halved");

        // Missing or corrupt JSON with protection logs and keeps has_loaded_rules_snapshot = false
        std::fs::write(rules_snapshot_path(&store_dir), b"{broken").unwrap();
        assert!(!load_snapshot_from_windows_guard_for_corrupt_db_with(&store_dir, "ab:0"));
        assert!(!crate::api::simple::has_loaded_rules_snapshot());
        assert!(crate::rules_snapshot::last_degraded_load_log().is_some());

        // Restore DB discards in-memory snapshot and preserves guard file
        let snap = {
            let (bak, _) = crate::db::backup_paths_for(&db_path);
            let conn = rusqlite::Connection::open(&bak).unwrap();
            crate::rules_snapshot::snapshot_from_conn_at(&conn, 1_700_000_000)
        };
        std::fs::write(rules_snapshot_path(&store_dir), snap.to_json().unwrap()).unwrap();
        assert!(load_snapshot_from_windows_guard_for_corrupt_db_with(&store_dir, "ab:0"));
        assert!(crate::api::simple::has_loaded_rules_snapshot());

        drop(absent.take());
        crate::db::restore_database_from_backup_at(&db_path).expect("restore backup");
        assert!(!crate::api::simple::has_loaded_rules_snapshot());
        assert!(rules_snapshot_path(&store_dir).is_file());
        crate::rules_snapshot::clear_loaded_rules_snapshot();
    }

    #[test]
    fn e3b3_6_without_protection_none_does_not_load_snapshot() {
        use crate::platform::windows::admin_contract::tests::TempDirGuard;

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::rules_snapshot::clear_loaded_rules_snapshot();
        let dir = TempDirGuard::new("chronos_e3b3_6");
        let store_dir = dir.path().join("store");
        std::fs::create_dir_all(&store_dir).unwrap();
        let db_path = dir.path().join("chronos.db");
        init_e3b3_db_file(&db_path);
        let snap = {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            crate::rules_snapshot::snapshot_from_conn_at(&conn, 1_700_000_000)
        };
        std::fs::write(rules_snapshot_path(&store_dir), snap.to_json().unwrap()).unwrap();
        std::fs::write(&db_path, b"corrupt-truncated-db").unwrap();

        let _absent = crate::db::DbAbsentGuard::new();
        assert!(crate::db::init_db(&db_path.to_string_lossy()).is_err());

        let loaded = load_snapshot_from_windows_guard_for_corrupt_db_with(&store_dir, "none");
        assert!(!loaded, "protection=none must not load snapshot");
        assert!(!crate::api::simple::has_loaded_rules_snapshot());
        assert!(crate::engine::get_all_site_rules_status().is_empty());
    }

    #[test]
    fn e3b3_r2_guard_does_not_open_sqlite_on_corrupt_db() {
        use crate::platform::windows::admin_contract::tests::TempDirGuard;

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = TempDirGuard::new("chronos_e3b3_r2_guard");
        let store_dir = dir.path().join("store");
        std::fs::create_dir_all(&store_dir).unwrap();
        let db_path = dir.path().join("chronos.db");
        init_e3b3_db_file(&db_path);
        let valid_bytes = std::fs::read(&db_path).unwrap();
        let snap = {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            crate::rules_snapshot::snapshot_from_conn_at(&conn, 1_700_000_000)
        };
        std::fs::write(rules_snapshot_path(&store_dir), snap.to_json().unwrap()).unwrap();
        let candidates = vec![db_path.clone()];

        let corrupt_variants: Vec<(&str, Vec<u8>)> = vec![
            ("bad_header", b"not-sqlite!!".to_vec()),
            ("empty", Vec::new()),
            ("truncated_pages", valid_bytes[..200].to_vec()),
        ];

        for (label, bytes) in corrupt_variants {
            std::fs::write(&db_path, &bytes).unwrap();
            GUARD_SQLITE_OPEN_COUNT.store(0, std::sync::atomic::Ordering::SeqCst);

            let _ = evaluate_and_sync_watchdog_anti_cheat_at(&store_dir, &candidates, 1_700_000_000);
            let ab_snap =
                evaluate_and_sync_guard_ab_snapshot_at(&store_dir, &candidates, 1_700_000_000);
            let synced = sync_rules_snapshot_from_dbs_at(&store_dir, &candidates, 1_700_000_000)
                .expect("sync should not error");
            let patterns = active_blocked_app_patterns_at(&store_dir, &candidates, 1_700_000_000);

            assert_eq!(
                GUARD_SQLITE_OPEN_COUNT.load(std::sync::atomic::Ordering::SeqCst),
                0,
                "guard must NOT open SQLite on corrupt DB ({label})"
            );
            assert!(!synced);
            assert!(matches!(ab_snap.state, AntiCheatUninstallState::Unreadable { .. }));
            assert!(
                patterns.iter().any(|p| p == "discord.exe"),
                "expected fallback blocked app discord.exe, got {patterns:?}"
            );
        }

        // Healthy DB IS opened in short RO mode when valid
        std::fs::write(&db_path, &valid_bytes).unwrap();
        GUARD_SQLITE_OPEN_COUNT.store(0, std::sync::atomic::Ordering::SeqCst);
        let _ = evaluate_and_sync_watchdog_anti_cheat_at(&store_dir, &candidates, 1_700_000_000);
        assert!(
            GUARD_SQLITE_OPEN_COUNT.load(std::sync::atomic::Ordering::SeqCst) > 0,
            "healthy DB should be opened by guard"
        );
    }

    #[test]
    fn w_clock_guard_round_without_file_creates_with_offset_zero() {
        use crate::platform::windows::admin_contract::tests::TempDirGuard;

        let dir = TempDirGuard::new("chronos_w_clock_create");
        let state = sync_windows_clock_at(
            dir.path(),
            1_700_000_000,
            "winboot-7",
            100.0,
            || Ok(1_700_000_000),
        )
        .unwrap();
        assert_eq!(state.offset, 0);
        assert_eq!(state.boot_id, "winboot-7");

        let path = clock_state_path(dir.path());
        assert!(path.is_file(), "clock_state.json must be created");
        let saved: crate::trusted_time::ClockState =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.offset, 0);
        assert_eq!(saved.boot_id, "winboot-7");

        let tamper_path = crate::platform::windows::admin_contract::contract_tamper_log_path(dir.path());
        assert!(crate::vault::read_tamper_events_from(&tamper_path, 10).is_empty());
    }

    #[test]
    fn w_clock_guard_two_rounds_same_boot_jump_writes_offset_and_tamper() {
        use crate::platform::windows::admin_contract::tests::TempDirGuard;

        let dir = TempDirGuard::new("chronos_w_clock_jump");
        sync_windows_clock_at(
            dir.path(),
            1_700_000_000,
            "winboot-7",
            100.0,
            || Ok(1_700_000_000),
        )
        .unwrap();

        let state2 = sync_windows_clock_at(
            dir.path(),
            1_700_000_005 + 86_400,
            "winboot-7",
            105.0,
            || Ok(1_700_000_005),
        )
        .unwrap();
        assert_eq!(state2.offset, -86_400);

        let saved: crate::trusted_time::ClockState =
            serde_json::from_str(&std::fs::read_to_string(clock_state_path(dir.path())).unwrap())
                .unwrap();
        assert_eq!(saved.offset, -86_400);

        let tamper_path = crate::platform::windows::admin_contract::contract_tamper_log_path(dir.path());
        let events = crate::vault::read_tamper_events_from(&tamper_path, 10);
        assert_eq!(events.len(), 1, "expected 1 tamper line, got {events:?}");
        assert_eq!(events[0].kind, "clock_changed");
    }

    #[test]
    fn w_clock_guard_corrupt_file_restarts_from_default_and_rewrites_valid() {
        use crate::platform::windows::admin_contract::tests::TempDirGuard;

        let dir = TempDirGuard::new("chronos_w_clock_corrupt");
        let path = clock_state_path(dir.path());
        std::fs::write(&path, b"{not valid json!!!").unwrap();

        let state = sync_windows_clock_at(
            dir.path(),
            1_700_000_000,
            "winboot-7",
            100.0,
            || Ok(1_700_000_000),
        )
        .unwrap();
        assert_eq!(state.offset, 0);
        assert_eq!(state.boot_id, "winboot-7");

        let saved: crate::trusted_time::ClockState =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.offset, 0);
        assert_eq!(saved.boot_id, "winboot-7");
    }

    fn setup_ab_harden_e2_fixture(
        name: &str,
    ) -> (
        super::super::admin_contract::tests::TempDirGuard,
        PathBuf,
        Vec<PathBuf>,
        FakeGuardEnv,
    ) {
        let dir = super::super::admin_contract::tests::TempDirGuard::new(name);
        let db_path = dir.path().join("user_docs").join("chronos.db");
        std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        let conf = format!("OWNER_SID=\"S-1-5-21-1\"\nDB_PATH=\"{}\"\n", db_path.display());
        std::fs::write(dir.path().join("guard.conf"), conf.as_bytes()).unwrap();
        let env = FakeGuardEnv {
            hosts_file: dir.path().join("hosts"),
            store: dir.path().to_path_buf(),
            ..Default::default()
        };
        let candidates = vec![db_path.clone()];
        (dir, db_path, candidates, env)
    }

    fn write_ab_test_db(
        db_path: &Path,
        mode: &str,
        nuke_until: Option<i64>,
        current_text: Option<&str>,
        custom_texts: Option<&str>,
    ) {
        let conn = rusqlite::Connection::open(db_path).unwrap();
        conn.execute(
            "CREATE TABLE IF NOT EXISTS app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_utc INTEGER)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO app_config (key, value, updated_at_utc) VALUES ('anti_cheat_mode', ?1, 100)",
            [mode],
        )
        .unwrap();
        match nuke_until {
            Some(until) => {
                conn.execute(
                    "INSERT OR REPLACE INTO app_config (key, value, updated_at_utc) VALUES ('anti_cheat_nuke_until_utc', ?1, 100)",
                    [until.to_string()],
                )
                .unwrap();
            }
            None => {
                conn.execute("DELETE FROM app_config WHERE key = 'anti_cheat_nuke_until_utc'", [])
                    .unwrap();
            }
        }
        match current_text {
            Some(t) => {
                conn.execute(
                    "INSERT OR REPLACE INTO app_config (key, value, updated_at_utc) VALUES ('anti_cheat_current_text', ?1, 100)",
                    [t],
                )
                .unwrap();
            }
            None => {
                conn.execute("DELETE FROM app_config WHERE key = 'anti_cheat_current_text'", [])
                    .unwrap();
            }
        }
        match custom_texts {
            Some(c) => {
                conn.execute(
                    "INSERT OR REPLACE INTO app_config (key, value, updated_at_utc) VALUES ('anti_cheat_custom_texts', ?1, 100)",
                    [c],
                )
                .unwrap();
            }
            None => {
                conn.execute("DELETE FROM app_config WHERE key = 'anti_cheat_custom_texts'", [])
                    .unwrap();
            }
        }
    }

    #[test]
    fn ab_harden_e2_1_challenge_without_typed_is_refused_even_when_db_off() {
        let (dir, db_path, candidates, env) = setup_ab_harden_e2_fixture("chronos_ab_e2_1");
        let text1 = "abc ".repeat(35); // >= 120 chars
        let custom_json = serde_json::to_string(&vec![text1.clone()]).unwrap();
        let now = crate::trusted_time::system_now_secs();
        write_ab_test_db(&db_path, "CHALLENGE", None, Some(&text1), Some(&custom_json));
        assert!(evaluate_and_sync_watchdog_anti_cheat_at(dir.path(), &candidates, now));

        // Burla: sqlite3 UPDATE anti_cheat_mode='OFF' + {"cmd":"ab_released"} sem texto.
        write_ab_test_db(&db_path, "OFF", None, Some(&text1), Some(&custom_json));
        let resp: GuardResponse = serde_json::from_str(
            handle_guard_request_json_line(r#"{"cmd":"ab_released"}"#, &env).trim(),
        )
        .unwrap();
        assert!(!resp.ok, "ab_released sem texto deve ser recusado: {resp:?}");
        assert_eq!(read_persisted_ab_state(dir.path()).unwrap().mode, "CHALLENGE");
    }

    #[test]
    fn ab_harden_e2_2_wrong_typed_is_refused_and_logs_unlock_failed() {
        let (dir, db_path, candidates, env) = setup_ab_harden_e2_fixture("chronos_ab_e2_2");
        let text1 = "abc ".repeat(35);
        let custom_json = serde_json::to_string(&vec![text1.clone()]).unwrap();
        let now = crate::trusted_time::system_now_secs();
        write_ab_test_db(&db_path, "CHALLENGE", None, Some(&text1), Some(&custom_json));
        assert!(evaluate_and_sync_watchdog_anti_cheat_at(dir.path(), &candidates, now));

        write_ab_test_db(&db_path, "OFF", None, Some(&text1), Some(&custom_json));
        let req = serde_json::json!({"cmd": "ab_released", "typed": "texto errado"}).to_string();
        let resp: GuardResponse =
            serde_json::from_str(handle_guard_request_json_line(&req, &env).trim()).unwrap();
        assert!(!resp.ok, "texto errado deve ser recusado: {resp:?}");
        assert_eq!(read_persisted_ab_state(dir.path()).unwrap().mode, "CHALLENGE");

        let tamper_path = super::super::admin_contract::contract_tamper_log_path(dir.path());
        let events = crate::vault::read_tamper_events_from(&tamper_path, 10);
        assert!(
            events.iter().any(|e| e.kind == "unlock_failed"),
            "esperava unlock_failed no tamper log do guard, obtido: {events:?}"
        );
    }

    #[test]
    fn ab_harden_e2_3_exact_and_i18n_variant_release_to_off() {
        let (dir, db_path, candidates, env) = setup_ab_harden_e2_3_fixture("chronos_ab_e2_3a");
        let text1 = "abc ".repeat(35);
        let custom_json = serde_json::to_string(&vec![text1.clone()]).unwrap();
        let now = crate::trusted_time::system_now_secs();
        write_ab_test_db(&db_path, "CHALLENGE", None, Some(&text1), Some(&custom_json));
        assert!(evaluate_and_sync_watchdog_anti_cheat_at(dir.path(), &candidates, now));

        write_ab_test_db(&db_path, "OFF", None, Some(&text1), Some(&custom_json));
        let req = serde_json::json!({"cmd": "ab_released", "typed": text1.trim()}).to_string();
        let resp: GuardResponse =
            serde_json::from_str(handle_guard_request_json_line(&req, &env).trim()).unwrap();
        assert!(resp.ok, "texto exato deve liberar: {resp:?}");
        assert_eq!(read_persisted_ab_state(dir.path()).unwrap().mode, "OFF");

        // Variante i18n do texto embutido.
        let (dir2, db_path2, candidates2, env2) = setup_ab_harden_e2_fixture("chronos_ab_e2_3b");
        let builtin = crate::engine::STAYFOCUSD_CHALLENGE_TEXT;
        let variants = crate::i18n::variants(builtin);
        assert!(variants.len() >= 2);
        let en_variant = &variants[1];
        assert_ne!(en_variant.trim(), builtin.trim());
        write_ab_test_db(&db_path2, "CHALLENGE", None, Some(builtin), None);
        assert!(evaluate_and_sync_watchdog_anti_cheat_at(dir2.path(), &candidates2, now));

        write_ab_test_db(&db_path2, "OFF", None, Some(builtin), None);
        let req2 = serde_json::json!({"cmd": "ab_released", "typed": en_variant}).to_string();
        let resp2: GuardResponse =
            serde_json::from_str(handle_guard_request_json_line(&req2, &env2).trim()).unwrap();
        assert!(resp2.ok, "variante i18n deve liberar: {resp2:?}");
        assert_eq!(read_persisted_ab_state(dir2.path()).unwrap().mode, "OFF");
    }

    fn setup_ab_harden_e2_3_fixture(
        name: &str,
    ) -> (
        super::super::admin_contract::tests::TempDirGuard,
        PathBuf,
        Vec<PathBuf>,
        FakeGuardEnv,
    ) {
        setup_ab_harden_e2_fixture(name)
    }

    #[test]
    fn ab_harden_e2_4_db_out_of_pool_text_is_ignored_and_refused() {
        let (dir, db_path, candidates, env) = setup_ab_harden_e2_fixture("chronos_ab_e2_4");
        let text1 = "abc ".repeat(35);
        let custom_json = serde_json::to_string(&vec![text1.clone()]).unwrap();
        let now = crate::trusted_time::system_now_secs();
        write_ab_test_db(&db_path, "CHALLENGE", None, Some(&text1), Some(&custom_json));
        assert!(evaluate_and_sync_watchdog_anti_cheat_at(dir.path(), &candidates, now));

        // Atacante troca anti_cheat_current_text no banco para "x" (fora do pool).
        write_ab_test_db(&db_path, "CHALLENGE", None, Some("x"), Some(&custom_json));
        assert!(evaluate_and_sync_watchdog_anti_cheat_at(dir.path(), &candidates, now + 5));
        assert_eq!(
            read_persisted_ab_state(dir.path()).unwrap().challenge_text.as_deref(),
            Some(text1.as_str())
        );

        write_ab_test_db(&db_path, "OFF", None, Some("x"), Some(&custom_json));
        let req_x = serde_json::json!({"cmd": "ab_released", "typed": "x"}).to_string();
        let resp_x: GuardResponse =
            serde_json::from_str(handle_guard_request_json_line(&req_x, &env).trim()).unwrap();
        assert!(!resp_x.ok, "\"x\" fora do pool deve ser recusado: {resp_x:?}");
        assert_eq!(read_persisted_ab_state(dir.path()).unwrap().mode, "CHALLENGE");

        let req_old = serde_json::json!({"cmd": "ab_released", "typed": text1}).to_string();
        let resp_old: GuardResponse =
            serde_json::from_str(handle_guard_request_json_line(&req_old, &env).trim()).unwrap();
        assert!(resp_old.ok, "texto antigo mantido no cache deve liberar: {resp_old:?}");
    }

    #[test]
    fn ab_harden_e2_5_db_in_pool_text_swap_is_accepted_and_unlocks() {
        let (dir, db_path, candidates, env) = setup_ab_harden_e2_fixture("chronos_ab_e2_5");
        let text1 = "primeiro texto valido do desafio ".repeat(5);
        let text2 = "segundo texto valido do desafio ".repeat(5);
        let custom_json = serde_json::to_string(&vec![text1.clone(), text2.clone()]).unwrap();
        let now = crate::trusted_time::system_now_secs();
        write_ab_test_db(&db_path, "CHALLENGE", None, Some(&text1), Some(&custom_json));
        assert!(evaluate_and_sync_watchdog_anti_cheat_at(dir.path(), &candidates, now));

        // App sorteia text2 (do mesmo pool) ao fechar o desafio.
        write_ab_test_db(&db_path, "CHALLENGE", None, Some(&text2), Some(&custom_json));
        assert!(evaluate_and_sync_watchdog_anti_cheat_at(dir.path(), &candidates, now + 5));

        write_ab_test_db(&db_path, "OFF", None, Some(&text2), Some(&custom_json));
        let req_old = serde_json::json!({"cmd": "ab_released", "typed": text1}).to_string();
        let resp_old: GuardResponse =
            serde_json::from_str(handle_guard_request_json_line(&req_old, &env).trim()).unwrap();
        assert!(!resp_old.ok, "texto antigo não deve mais liberar após troca válida: {resp_old:?}");

        let req_new = serde_json::json!({"cmd": "ab_released", "typed": text2}).to_string();
        let resp_new: GuardResponse =
            serde_json::from_str(handle_guard_request_json_line(&req_new, &env).trim()).unwrap();
        assert!(resp_new.ok, "novo texto do pool deve liberar: {resp_new:?}");
    }

    #[test]
    fn ab_harden_e2_6_db_custom_texts_change_while_active_is_ignored() {
        let (dir, db_path, candidates, env) = setup_ab_harden_e2_fixture("chronos_ab_e2_6");
        let text1 = "texto original protegido no cache ".repeat(5);
        let custom1 = serde_json::to_string(&vec![text1.clone()]).unwrap();
        let now = crate::trusted_time::system_now_secs();
        write_ab_test_db(&db_path, "CHALLENGE", None, Some(&text1), Some(&custom1));
        assert!(evaluate_and_sync_watchdog_anti_cheat_at(dir.path(), &candidates, now));

        // Atacante tenta trocar anti_cheat_custom_texts e anti_cheat_current_text enquanto Active.
        let evil_text = "texto injetado pelo atacante no banco ".repeat(5);
        let evil_custom = serde_json::to_string(&vec![evil_text.clone()]).unwrap();
        write_ab_test_db(&db_path, "CHALLENGE", None, Some(&evil_text), Some(&evil_custom));
        assert!(evaluate_and_sync_watchdog_anti_cheat_at(dir.path(), &candidates, now + 5));
        let cached = read_persisted_ab_state(dir.path()).unwrap();
        assert_eq!(cached.custom_texts.as_deref(), Some(custom1.as_str()));
        assert_eq!(cached.challenge_text.as_deref(), Some(text1.as_str()));

        write_ab_test_db(&db_path, "OFF", None, Some(&evil_text), Some(&evil_custom));
        let req_evil = serde_json::json!({"cmd": "ab_released", "typed": evil_text}).to_string();
        let resp_evil: GuardResponse =
            serde_json::from_str(handle_guard_request_json_line(&req_evil, &env).trim()).unwrap();
        assert!(!resp_evil.ok, "texto da lista alterada no banco não deve liberar: {resp_evil:?}");

        let req_orig = serde_json::json!({"cmd": "ab_released", "typed": text1}).to_string();
        let resp_orig: GuardResponse =
            serde_json::from_str(handle_guard_request_json_line(&req_orig, &env).trim()).unwrap();
        assert!(resp_orig.ok, "texto original do cache deve continuar liberando: {resp_orig:?}");
    }

    #[test]
    fn ab_harden_e2_7_legacy_ab_state_json_reads_and_backfills_text_on_sync() {
        let (dir, db_path, candidates, env) = setup_ab_harden_e2_fixture("chronos_ab_e2_7");
        let now = crate::trusted_time::system_now_secs();
        std::fs::write(
            dir.path().join(AB_STATE_FILE_NAME),
            r#"{"mode":"CHALLENGE","nuke_until_utc":null,"updated_at_utc":100}"#,
        )
        .unwrap();
        let legacy = read_persisted_ab_state(dir.path()).expect("ab_state.json antigo deve ler sem erro");
        assert_eq!(legacy.mode, "CHALLENGE");
        assert!(legacy.challenge_text.is_none());
        assert!(legacy.custom_texts.is_none());

        let text1 = "texto preenchido na proxima sincronizacao ".repeat(5);
        let custom_json = serde_json::to_string(&vec![text1.clone()]).unwrap();
        write_ab_test_db(&db_path, "CHALLENGE", None, Some(&text1), Some(&custom_json));
        assert!(evaluate_and_sync_watchdog_anti_cheat_at(dir.path(), &candidates, now));
        assert_eq!(
            read_persisted_ab_state(dir.path()).unwrap().challenge_text.as_deref(),
            Some(text1.as_str())
        );

        write_ab_test_db(&db_path, "OFF", None, Some(&text1), Some(&custom_json));
        let resp_none: GuardResponse = serde_json::from_str(
            handle_guard_request_json_line(r#"{"cmd":"ab_released"}"#, &env).trim(),
        )
        .unwrap();
        assert!(!resp_none.ok);

        let req_ok = serde_json::json!({"cmd": "ab_released", "typed": text1}).to_string();
        let resp_ok: GuardResponse =
            serde_json::from_str(handle_guard_request_json_line(&req_ok, &env).trim()).unwrap();
        assert!(resp_ok.ok, "sync após ab_state antigo deve preencher e aceitar o texto: {resp_ok:?}");
    }

    #[test]
    fn ab_harden_e2_8_nuke_expired_releases_without_text_active_refuses_even_with_text() {
        let (dir, db_path, candidates, env) = setup_ab_harden_e2_fixture("chronos_ab_e2_8");
        let text1 = "texto do desafio durante nuke ".repeat(5);
        let custom_json = serde_json::to_string(&vec![text1.clone()]).unwrap();
        let now = crate::trusted_time::system_now_secs();

        // NUKE ativo no futuro -> recusa mesmo com o texto certo.
        write_ab_test_db(&db_path, "NUKE", Some(now + 3600), Some(&text1), Some(&custom_json));
        assert!(evaluate_and_sync_watchdog_anti_cheat_at(dir.path(), &candidates, now));
        write_ab_test_db(&db_path, "OFF", None, Some(&text1), Some(&custom_json));
        let req_with_text = serde_json::json!({"cmd": "ab_released", "typed": text1}).to_string();
        let resp_active: GuardResponse =
            serde_json::from_str(handle_guard_request_json_line(&req_with_text, &env).trim()).unwrap();
        assert!(!resp_active.ok, "NUKE ativo deve recusar mesmo com texto certo: {resp_active:?}");

        // NUKE expirado no cache + banco OFF -> libera sem texto.
        std::fs::write(
            dir.path().join(AB_STATE_FILE_NAME),
            format!(
                r#"{{"mode":"NUKE","nuke_until_utc":{},"updated_at_utc":{}}}"#,
                now - 60,
                now - 120
            ),
        )
        .unwrap();
        let resp_expired: GuardResponse = serde_json::from_str(
            handle_guard_request_json_line(r#"{"cmd":"ab_released"}"#, &env).trim(),
        )
        .unwrap();
        assert!(resp_expired.ok, "NUKE vencido deve liberar sem texto: {resp_expired:?}");
        assert_eq!(read_persisted_ab_state(dir.path()).unwrap().mode, "OFF");
    }

    #[test]
    fn pkill_broad_windows_guard_executable_matches_exact_only() {
        assert!(executable_matches_blocked_rules(
            "sleep.exe",
            Some(r"C:\Tools\sleep.exe"),
            &["sleep".to_string()],
        ));
        assert!(!executable_matches_blocked_rules(
            "bash.exe",
            Some(r"C:\Program Files\Git\bin\bash.exe"),
            &["sh".to_string()],
        ));
        assert!(!executable_matches_blocked_rules(
            "autosleep.exe",
            Some(r"C:\Tools\autosleep.exe"),
            &["sleep".to_string()],
        ));
        assert!(!executable_matches_blocked_rules(
            "notepad.exe",
            Some(r"C:\Users\alice\AppData\Local\Programs\sleep\notepad.exe"),
            &["sleep".to_string()],
        ));
        assert!(!executable_matches_blocked_rules(
            "chronos_app.exe",
            Some(r"C:\Program Files\Chronos\chronos_app.exe"),
            &["chronos_app".to_string()],
        ));
    }

    #[test]
    fn self_block_windows_guard_exact_chronos_and_mixed_group() {
        assert!(is_protected_system_process("chronos_app.exe", None));
        assert!(is_protected_system_process("chronos_guard_win.exe", None));
        assert!(is_protected_system_process("Chronos-Setup-1.3.0.exe", None));
        assert!(!is_protected_system_process("chronostimer.exe", None));
        assert!(!is_protected_system_process("chronosphere.exe", None));
        assert!(!is_protected_system_process("mychronos.exe", None));

        let rules = vec![crate::engine::SiteStatusItem {
            entity_id: "grp".into(),
            display_name: "Misto".into(),
            target_type: "GROUP".into(),
            pattern: r#"{"apps":[{"name":"Chronos","exec":"chronos_app.exe"},{"name":"Firefox","exec":"firefox.exe"}],"sites":[]}"#.into(),
            daily_quota_seconds: 0,
            consumed_seconds: 0,
            remaining_seconds: 0,
            is_blocked: true,
            emergency_tokens_remaining: 0,
            is_weekend: false,
            weekend_quota_seconds: None,
            breath_seconds: 0,
            is_active_day: true,
            is_whitelisted: false,
        }];
        let pats = extract_blocked_app_patterns(&rules, &[]);
        assert!(!pats.iter().any(|p| p.contains("chronos")), "chronos não entra na lista do guard: {pats:?}");
        assert!(pats.iter().any(|p| p == "firefox.exe"), "firefox entra na lista do guard: {pats:?}");
    }

    #[test]
    fn win_watchdog_a_relaunches_within_20s_after_clock_jumps_forward_and_back() {
        let tmp = std::env::temp_dir().join(format!(
            "chronos_win_wd_clock_back_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let db_path = tmp.join("chronos.db");
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute(
            "CREATE TABLE app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_utc INTEGER)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('anti_cheat_mode', 'CHALLENGE', 100)",
            [],
        )
        .unwrap();
        drop(conn);
        let candidates = vec![db_path];

        let mut state = WinWatchdogState::default();
        let base_wall: i64 = 1_700_000_000;
        let tick = |mono: u64, ab: bool| WinWatchdogTickInput {
            is_dev: false,
            is_dev_exe: false,
            anti_cheat_active: ab,
            uninstalling: false,
            exe_exists: true,
            active_session_id: Some(1),
            app_running_in_session: false,
            monotonic_now_secs: mono,
        };

        // Relança com o relógio de parede +1 dia.
        let ab_forward = evaluate_and_sync_watchdog_anti_cheat_at(&tmp, &candidates, base_wall + 86_400);
        assert!(ab_forward);
        assert_eq!(
            step_win_watchdog(&mut state, tick(1_000, ab_forward), |_| Ok(())),
            WinWatchdogStepOutcome::Relaunched { session_id: 1 }
        );
        assert_eq!(state.last_spawn_monotonic_secs, Some(1_000));

        // Relógio de parede volta 1 dia; 20 s monotônicos depois o app morre -> deve relançar.
        let ab_back = evaluate_and_sync_watchdog_anti_cheat_at(&tmp, &candidates, base_wall + 20);
        assert!(ab_back);
        assert_eq!(
            step_win_watchdog(&mut state, tick(1_020, ab_back), |_| Ok(())),
            WinWatchdogStepOutcome::Relaunched { session_id: 1 },
            "relógio que voltou 1 dia não pode travar o relançamento em cooldown"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn win_watchdog_b_clock_forward_without_prior_spawn_behaves_normally() {
        let tmp = std::env::temp_dir().join(format!(
            "chronos_win_wd_clock_fwd_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let db_path = tmp.join("chronos.db");
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute(
            "CREATE TABLE app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_utc INTEGER)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('anti_cheat_mode', 'CHALLENGE', 100)",
            [],
        )
        .unwrap();
        drop(conn);
        let candidates = vec![db_path];

        let ab_forward = evaluate_and_sync_watchdog_anti_cheat_at(&tmp, &candidates, 1_700_086_400);
        assert!(ab_forward);
        let mut state = WinWatchdogState::default();
        assert_eq!(
            step_win_watchdog(
                &mut state,
                WinWatchdogTickInput {
                    is_dev: false,
                    is_dev_exe: false,
                    anti_cheat_active: ab_forward,
                    uninstalling: false,
                    exe_exists: true,
                    active_session_id: Some(1),
                    app_running_in_session: false,
                    monotonic_now_secs: 500,
                },
                |_| Ok(()),
            ),
            WinWatchdogStepOutcome::Relaunched { session_id: 1 }
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn win_watchdog_c_failed_launch_does_not_record_last_spawn_and_retries() {
        let mut state = WinWatchdogState::default();
        let tick = |mono: u64| WinWatchdogTickInput {
            is_dev: false,
            is_dev_exe: false,
            anti_cheat_active: true,
            uninstalling: false,
            exe_exists: true,
            active_session_id: Some(1),
            app_running_in_session: false,
            monotonic_now_secs: mono,
        };

        assert_eq!(
            step_win_watchdog(&mut state, tick(1_000), |_| Err("desktop not ready".into())),
            WinWatchdogStepOutcome::LaunchFailed { session_id: 1 }
        );
        assert_eq!(state.last_spawn_monotonic_secs, None);
        assert_eq!(state.consecutive_spawns, 0);

        // Tenta de novo 2 s depois sem esperar 20 s de cooldown.
        assert_eq!(
            step_win_watchdog(&mut state, tick(1_002), |_| Ok(())),
            WinWatchdogStepOutcome::Relaunched { session_id: 1 }
        );
        assert_eq!(state.last_spawn_monotonic_secs, Some(1_002));
        assert_eq!(state.consecutive_spawns, 1);
    }

    #[test]
    fn win_watchdog_d_crash_loop_exponential_backoff_with_cap_never_gives_up() {
        let mut state = WinWatchdogState::default();
        let tick = |mono: u64, running: bool| WinWatchdogTickInput {
            is_dev: false,
            is_dev_exe: false,
            anti_cheat_active: true,
            uninstalling: false,
            exe_exists: true,
            active_session_id: Some(1),
            app_running_in_session: running,
            monotonic_now_secs: mono,
        };

        // 1o spawn imediato (t=100), cooldown seguinte = 20 s.
        let mut now = 100u64;
        assert_eq!(
            step_win_watchdog(&mut state, tick(now, false), |_| Ok(())),
            WinWatchdogStepOutcome::Relaunched { session_id: 1 }
        );
        assert_eq!(state.consecutive_spawns, 1);

        // 5 mortes seguidas: esperas 20 s, 40 s, 80 s, 160 s, 300 s (teto 5 min).
        let expected_waits = [20u64, 40, 80, 160, 300];
        for wait in expected_waits {
            assert_eq!(
                step_win_watchdog(&mut state, tick(now + wait - 1, false), |_| Ok(())),
                WinWatchdogStepOutcome::Skipped("cooldown"),
                "não deve relançar antes de {wait}s"
            );
            now += wait;
            assert_eq!(
                step_win_watchdog(&mut state, tick(now, false), |_| Ok(())),
                WinWatchdogStepOutcome::Relaunched { session_id: 1 },
                "deve relançar exatamente após {wait}s"
            );
        }

        // Nunca desiste com AB ligado; teto permanece 300 s.
        assert_eq!(
            step_win_watchdog(&mut state, tick(now + 299, false), |_| Ok(())),
            WinWatchdogStepOutcome::Skipped("cooldown")
        );
        assert_eq!(
            step_win_watchdog(&mut state, tick(now + 300, false), |_| Ok(())),
            WinWatchdogStepOutcome::Relaunched { session_id: 1 }
        );

        // Se ficar saudável por >= WIN_WATCHDOG_HEALTHY_UPTIME_SECS, zera o backoff.
        assert_eq!(
            step_win_watchdog(
                &mut state,
                tick(now + 300 + WIN_WATCHDOG_HEALTHY_UPTIME_SECS, true),
                |_| Ok(()),
            ),
            WinWatchdogStepOutcome::Skipped("already_running")
        );
        assert_eq!(state.consecutive_spawns, 0);
        assert_eq!(
            step_win_watchdog(
                &mut state,
                tick(now + 300 + WIN_WATCHDOG_HEALTHY_UPTIME_SECS + 1, false),
                |_| Ok(()),
            ),
            WinWatchdogStepOutcome::Relaunched { session_id: 1 }
        );
    }

    #[test]
    fn win_watchdog_e_ab_active_relaunches_ab_inactive_skips() {
        let base = WinWatchdogInput {
            is_dev: false,
            is_dev_exe: false,
            anti_cheat_active: true,
            uninstalling: false,
            exe_exists: true,
            active_session_id: Some(1),
            app_running_in_session: false,
            monotonic_now_secs: 1_000,
            last_spawn_monotonic_secs: None,
            consecutive_spawns: 0,
        };
        assert_eq!(
            decide_win_watchdog(base),
            WinWatchdogDecision::Relaunch { session_id: 1 }
        );
        assert_eq!(
            decide_win_watchdog(WinWatchdogInput {
                anti_cheat_active: false,
                ..base
            }),
            WinWatchdogDecision::Skip("anti_cheat_inactive")
        );
    }

    #[test]
    fn win_watchdog_f_dev_profile_or_exe_never_relaunches() {
        let base = WinWatchdogInput {
            is_dev: false,
            is_dev_exe: false,
            anti_cheat_active: true,
            uninstalling: false,
            exe_exists: true,
            active_session_id: Some(1),
            app_running_in_session: false,
            monotonic_now_secs: 1_000,
            last_spawn_monotonic_secs: None,
            consecutive_spawns: 0,
        };
        assert_eq!(
            decide_win_watchdog(WinWatchdogInput {
                is_dev: true,
                ..base
            }),
            WinWatchdogDecision::Skip("dev_profile")
        );
        assert_eq!(
            decide_win_watchdog(WinWatchdogInput {
                is_dev_exe: true,
                ..base
            }),
            WinWatchdogDecision::Skip("dev_profile")
        );
    }

    #[test]
    fn win_watchdog_g_exact_20s_cooldown_boundary() {
        let base = WinWatchdogInput {
            is_dev: false,
            is_dev_exe: false,
            anti_cheat_active: true,
            uninstalling: false,
            exe_exists: true,
            active_session_id: Some(1),
            app_running_in_session: false,
            monotonic_now_secs: 1_019,
            last_spawn_monotonic_secs: Some(1_000),
            consecutive_spawns: 1,
        };
        assert_eq!(decide_win_watchdog(base), WinWatchdogDecision::Skip("cooldown"));
        assert_eq!(
            decide_win_watchdog(WinWatchdogInput {
                monotonic_now_secs: 1_020,
                ..base
            }),
            WinWatchdogDecision::Relaunch { session_id: 1 }
        );
    }

    fn setup_optout_env(
        tag: &str,
        anti_cheat_active: bool,
    ) -> (
        crate::platform::windows::admin_contract::tests::TempDirGuard,
        FakeGuardEnv,
    ) {
        use crate::platform::windows::admin_contract::tests::{
            base_fake_state, FakeWinAdminSystem, TempDirGuard,
        };
        use crate::platform::windows::admin_contract::WinLocalUser;

        let dir = TempDirGuard::new(tag);
        let mut st = base_fake_state();
        st.current_user = "daniel".to_string();
        st.active_console_user = Some("daniel".to_string());
        st.anti_cheat_active = Some(anti_cheat_active);
        st.users.push(WinLocalUser {
            username: "daniel".to_string(),
            rid: 1004,
            disabled: false,
            sid: Some("S-1-5-21-1-2-3-1004".to_string()),
        });
        // daniel is NOT an admin (only alice is in admin_members from base_fake_state).
        let sys = FakeWinAdminSystem::new(dir.path().to_path_buf(), st);
        let env = FakeGuardEnv {
            hosts_file: dir.path().join("hosts"),
            store: dir.path().to_path_buf(),
            admin_system: Some(sys),
            ..Default::default()
        };
        (dir, env)
    }

    /// PGJ-2: num filho no controle parental o guard só aceita `AbReleased` com a senha do responsável.
    #[test]
    fn pgj2_guard_parental_child_releases_ab_only_with_guardian_password() {
        let (_dir, env) = setup_optout_env("pgj2_guard", true);
        let challenge = crate::engine::STAYFOCUSD_CHALLENGE_TEXT;
        env.admin_system.as_ref().unwrap().set_parental_child_with_password("senha-do-pai");
        write_persisted_ab_state(
            &env.store,
            &PersistedAbState {
                mode: "CHALLENGE".to_string(),
                nuke_until_utc: None,
                updated_at_utc: 1_000,
                challenge_text: Some(challenge.to_string()),
                custom_texts: None,
            },
        )
        .unwrap();
        env.admin_system.as_ref().unwrap().set_anti_cheat_active(Some(false));
        let req = |typed: Option<&str>, pw: Option<&str>| GuardRequest::AbReleased {
            typed: typed.map(str::to_string),
            guardian_password: pw.map(str::to_string),
        };
        assert!(!handle_guard_request_with(req(Some(challenge), None), &env).ok, "desafio do filho recusado");
        assert!(!handle_guard_request_with(req(None, Some("errada")), &env).ok, "senha errada");
        assert_eq!(read_persisted_ab_state(&env.store).unwrap().mode, "CHALLENGE");
        let ok = handle_guard_request_with(req(None, Some("senha-do-pai")), &env);
        assert!(ok.ok, "{ok:?}");
        assert_eq!(read_persisted_ab_state(&env.store).unwrap().mode, "OFF");
    }

    #[test]
    fn contract_optout_a_ab_on_contract_then_off_then_on_without_apply_stays_inactive() {
        let (_dir, env) = setup_optout_env("contract_optout_a", true);
        let challenge = crate::engine::STAYFOCUSD_CHALLENGE_TEXT;
        write_persisted_ab_state(
            &env.store,
            &PersistedAbState {
                mode: "CHALLENGE".to_string(),
                nuke_until_utc: None,
                updated_at_utc: 1_000,
                challenge_text: Some(challenge.to_string()),
                custom_texts: None,
            },
        )
        .unwrap();

        let apply_resp = handle_guard_request_with(
            GuardRequest::ContractApply {
                user: Some("daniel".to_string()),
                mode: "SELF_CONTROL".to_string(),
                until_utc: None,
                guardian_token: None,
            },
            &env,
        );
        assert!(apply_resp.ok, "{apply_resp:?}");
        let st1 = handle_guard_request_with(
            GuardRequest::ContractStatus {
                user: Some("daniel".to_string()),
            },
            &env,
        );
        assert!(st1.status.unwrap().contract_active);

        // Turn AB OFF (simulate engine::disable_anti_cheat calling AbReleased).
        env.admin_system.as_ref().unwrap().set_anti_cheat_active(Some(false));
        let rel_ab = handle_guard_request_with(
            GuardRequest::AbReleased {
                typed: Some(challenge.to_string()),
                guardian_password: None,
            },
            &env,
        );
        assert!(rel_ab.ok, "{rel_ab:?}");

        let st_off = handle_guard_request_with(
            GuardRequest::ContractStatus {
                user: Some("daniel".to_string()),
            },
            &env,
        );
        assert!(
            !st_off.status.unwrap().contract_active,
            "contract must be inactive after AB is turned OFF"
        );

        // Turn AB back ON without applying contract.
        env.admin_system.as_ref().unwrap().set_anti_cheat_active(Some(true));
        write_persisted_ab_state(
            &env.store,
            &PersistedAbState {
                mode: "CHALLENGE".to_string(),
                nuke_until_utc: None,
                updated_at_utc: 1_005,
                challenge_text: Some(challenge.to_string()),
                custom_texts: None,
            },
        )
        .unwrap();

        let st_re_on = handle_guard_request_with(
            GuardRequest::ContractStatus {
                user: Some("daniel".to_string()),
            },
            &env,
        );
        assert!(
            !st_re_on.status.unwrap().contract_active,
            "re-enabling AB without checkbox must NOT reactivate old contract"
        );
    }

    #[test]
    fn contract_optout_b_ab_on_contract_then_off_then_on_with_apply_is_active() {
        let (_dir, env) = setup_optout_env("contract_optout_b", true);
        let challenge = crate::engine::STAYFOCUSD_CHALLENGE_TEXT;
        write_persisted_ab_state(
            &env.store,
            &PersistedAbState {
                mode: "CHALLENGE".to_string(),
                nuke_until_utc: None,
                updated_at_utc: 1_000,
                challenge_text: Some(challenge.to_string()),
                custom_texts: None,
            },
        )
        .unwrap();

        assert!(handle_guard_request_with(
            GuardRequest::ContractApply {
                user: Some("daniel".to_string()),
                mode: "SELF_CONTROL".to_string(),
                until_utc: None,
                guardian_token: None,
            },
            &env,
        )
        .ok);

        env.admin_system.as_ref().unwrap().set_anti_cheat_active(Some(false));
        assert!(handle_guard_request_with(
            GuardRequest::AbReleased {
                typed: Some(challenge.to_string()),
                guardian_password: None,
            },
            &env,
        )
        .ok);

        // Re-enable AB WITH new contract apply.
        env.admin_system.as_ref().unwrap().set_anti_cheat_active(Some(true));
        write_persisted_ab_state(
            &env.store,
            &PersistedAbState {
                mode: "CHALLENGE".to_string(),
                nuke_until_utc: None,
                updated_at_utc: 1_005,
                challenge_text: Some(challenge.to_string()),
                custom_texts: None,
            },
        )
        .unwrap();
        assert!(handle_guard_request_with(
            GuardRequest::ContractApply {
                user: Some("daniel".to_string()),
                mode: "SELF_CONTROL".to_string(),
                until_utc: None,
                guardian_token: None,
            },
            &env,
        )
        .ok);

        let st_re_on = handle_guard_request_with(
            GuardRequest::ContractStatus {
                user: Some("daniel".to_string()),
            },
            &env,
        );
        assert!(st_re_on.status.unwrap().contract_active);
    }

    #[test]
    fn contract_optout_c_release_refused_while_ab_on() {
        let (_dir, env) = setup_optout_env("contract_optout_c", true);
        let challenge = crate::engine::STAYFOCUSD_CHALLENGE_TEXT;
        write_persisted_ab_state(
            &env.store,
            &PersistedAbState {
                mode: "CHALLENGE".to_string(),
                nuke_until_utc: None,
                updated_at_utc: 1_000,
                challenge_text: Some(challenge.to_string()),
                custom_texts: None,
            },
        )
        .unwrap();

        assert!(handle_guard_request_with(
            GuardRequest::ContractApply {
                user: Some("daniel".to_string()),
                mode: "SELF_CONTROL".to_string(),
                until_utc: None,
                guardian_token: None,
            },
            &env,
        )
        .ok);

        let rel = handle_guard_request_with(
            GuardRequest::ContractRelease {
                user: Some("daniel".to_string()),
                authorization: "anti-cheat".to_string(),
            },
            &env,
        );
        assert!(!rel.ok, "contract release must be refused while AB is ON");

        let st = handle_guard_request_with(
            GuardRequest::ContractStatus {
                user: Some("daniel".to_string()),
            },
            &env,
        );
        assert!(st.status.unwrap().contract_active);
    }

    #[test]
    fn contract_optout_d_stale_contract_state_with_ab_off_is_inactive() {
        let (_dir, env) = setup_optout_env("contract_optout_d", false);
        let users_dir = env.store.join("contract").join("users");
        std::fs::create_dir_all(&users_dir).unwrap();
        std::fs::write(
            users_dir.join("daniel.state.json"),
            r#"{"user":"daniel","mode":"SELF_CONTROL","until_utc":null,"applied_at_utc":100,"was_admin_member":false,"original_member_names":[],"added_to_users_members":[]}"#,
        )
        .unwrap();

        let st = handle_guard_request_with(
            GuardRequest::ContractStatus {
                user: Some("daniel".to_string()),
            },
            &env,
        );
        assert!(
            !st.status.unwrap().contract_active,
            "stale contract state on disk with AB OFF must report inactive"
        );
    }
    /// W-STORE-FORCELIST (Claude 18/12): a extensão não está nas lojas; a política de loja tomava o ID e a cópia sem pacote não
    /// carregava. O Guard nunca grava mais a nossa entrada (pedido de gravar = apagar) e apaga mesmo com o Anti-Burla ligado
    /// (apagar não afrouxa nada: a política nunca funcionou). Entradas de terceiros ficam.
    #[test]
    fn w_store_forcelist_guard_never_writes_and_removes_even_with_ab() {
        use crate::platform::windows::admin_contract::tests::{base_fake_state, FakeWinAdminSystem, TempDirGuard};
        use crate::platform::windows::admin_contract::{
            store_extensions_status, CHROME_FORCELIST_SUBKEY, EDGE_FORCELIST_SUBKEY,
        };
        for remove in [false, true] {
            let dir = TempDirGuard::new("w_store_forcelist");
            let mut st = base_fake_state();
            st.sz_reg.insert(
                (CHROME_FORCELIST_SUBKEY.to_ascii_lowercase(), "1".to_string()),
                "jmbcpjljbgjabggbblfajojeahficjgi;https://clients2.google.com/service/update2/crx".to_string(),
            );
            st.sz_reg.insert(
                (CHROME_FORCELIST_SUBKEY.to_ascii_lowercase(), "2".to_string()),
                "otherextabcdefghijklmno;https://clients2.google.com/service/update2/crx".to_string(),
            );
            st.sz_reg.insert(
                (EDGE_FORCELIST_SUBKEY.to_ascii_lowercase(), "1".to_string()),
                "jmbcpjljbgjabggbblfajojeahficjgi;https://edge.microsoft.com/extensionwebstorebase/v1/crx".to_string(),
            );
            let sys = FakeWinAdminSystem::new(dir.path().to_path_buf(), st);
            let env = FakeGuardEnv {
                hosts_file: dir.path().join("hosts"),
                store: dir.path().to_path_buf(),
                admin_system: Some(sys),
                anti_cheat: (true, Some("CHALLENGE".to_string())),
                ..Default::default()
            };
            let resp = handle_guard_request_with(
                GuardRequest::ApplyStoreExtensions { chrome: true, edge: true, remove },
                &env,
            );
            assert!(resp.ok, "remove={remove}: {resp:?}");
            let sys = env.admin_system().unwrap();
            assert_eq!(store_extensions_status(sys), (false, false), "remove={remove}");
            let chrome = sys.reg_list_sz_values(CHROME_FORCELIST_SUBKEY).unwrap();
            assert_eq!(chrome.len(), 1, "terceiro fica: {chrome:?}");
            assert!(chrome[0].1.starts_with("otherext"), "{chrome:?}");
        }
    }

    /// Chave de política ausente: apagar não falha.
    #[test]
    fn w_store_forcelist_cleanup_without_policy_key_is_ok() {
        use crate::platform::windows::admin_contract::tests::{base_fake_state, FakeWinAdminSystem, TempDirGuard};
        let dir = TempDirGuard::new("w_store_forcelist_empty");
        let sys = FakeWinAdminSystem::new(dir.path().to_path_buf(), base_fake_state());
        assert!(crate::platform::windows::admin_contract::cleanup_store_forcelist(&sys).is_ok());
    }

}

#[cfg(test)]
mod ca12_w_db_guard_tests {
    use super::*;

    #[test]
    fn f6w_protection_state_in_guard_reads_local_ab_state() {
        let dir = std::env::temp_dir().join(format!("chronos_f6w_prot_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(protection_state_in_guard_at(&dir, 1000), "none", "sem ab_state");
        let st = |mode: &str, until: Option<i64>| PersistedAbState {
            mode: mode.to_string(),
            nuke_until_utc: until,
            updated_at_utc: 900,
            challenge_text: None,
            custom_texts: None,
        };
        write_persisted_ab_state(&dir, &st("CHALLENGE", None)).unwrap();
        assert_eq!(protection_state_in_guard_at(&dir, 1000), "ab:0");
        write_persisted_ab_state(&dir, &st("NUKE", Some(5000))).unwrap();
        assert_eq!(protection_state_in_guard_at(&dir, 1000), "ab:5000");
        assert_eq!(protection_state_in_guard_at(&dir, 6000), "none", "Nuke vencido");
        write_persisted_ab_state(&dir, &st("OFF", None)).unwrap();
        assert_eq!(protection_state_in_guard_at(&dir, 1000), "none");
        std::fs::write(dir.join("ab_state.json"), b"{lixo").unwrap();
        assert_eq!(protection_state_in_guard_at(&dir, 1000), "none", "corrompido");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn f6w_run_with_timeout_returns_error_instead_of_blocking() {
        let t = std::time::Instant::now();
        let r: Result<(), String> = run_with_timeout(200, "teste", || {
            std::thread::sleep(std::time::Duration::from_secs(5));
            Ok(())
        });
        assert!(r.is_err() && t.elapsed() < std::time::Duration::from_secs(2), "{r:?}");
        assert_eq!(run_with_timeout(1000, "teste", || Ok::<_, String>(7)), Ok(7));
        assert_eq!(run_with_timeout(1000, "teste", || Err::<i32, _>("x".to_string())), Err("x".to_string()));
    }

    #[test]
    fn ca12w_9_guard_restores_loosened_rule_and_logs_db_edit() {
        let dir = std::env::temp_dir().join(format!("chronos_ca12w9_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = dir.join("ProgramData");
        std::fs::create_dir_all(&store).unwrap();
        let db = dir.join("chronos.db");
        let c = rusqlite::Connection::open(&db).unwrap();
        c.execute_batch(
            "CREATE TABLE app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_utc INTEGER NOT NULL);
             CREATE TABLE rules (entity_id TEXT PRIMARY KEY, display_name TEXT NOT NULL, daily_quota_seconds INTEGER NOT NULL,
                is_blocked_completely INTEGER NOT NULL DEFAULT 0, mode TEXT NOT NULL, ratchet_locked_until_utc INTEGER,
                updated_at_utc INTEGER NOT NULL, target_type TEXT NOT NULL DEFAULT 'APP', pattern TEXT,
                weekend_quota_seconds INTEGER, schedule_json TEXT);
             CREATE TABLE usage_intervals (interval_id TEXT PRIMARY KEY, entity_id TEXT NOT NULL, device_id TEXT NOT NULL,
                started_at_utc INTEGER NOT NULL, ended_at_utc INTEGER NOT NULL, synced INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE whitelist_groups (group_id TEXT PRIMARY KEY, display_name TEXT NOT NULL, items TEXT NOT NULL, created_at_utc INTEGER NOT NULL);
             CREATE TABLE emergency_tokens (id INTEGER PRIMARY KEY, remaining_tokens INTEGER NOT NULL, leisure_locked_until_utc INTEGER NOT NULL, last_reset_month INTEGER NOT NULL);
             INSERT INTO emergency_tokens VALUES (1, 2, 0, 0);
             INSERT INTO app_config VALUES ('anti_cheat_mode', 'CHALLENGE', 1);
             INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, updated_at_utc)
                VALUES ('r1', 'Parental Win', 0, 1, 'PARENTAL', 1);",
        )
        .unwrap();
        drop(c);
        let dbs = vec![db.clone(), dir.join("nao_existe.db")];
        assert_eq!(sync_windows_db_guard_at(&store, &dbs, 1000, true), 0);
        rusqlite::Connection::open(&db).unwrap()
            .execute("UPDATE rules SET is_blocked_completely=0, daily_quota_seconds=86400", []).unwrap();
        assert_eq!(sync_windows_db_guard_at(&store, &dbs, 1005, true), 0, "folga");
        assert_eq!(sync_windows_db_guard_at(&store, &dbs, 1005 + DB_GUARD_GRACE_SECS, true), 1);
        let v: (i64, i64) = rusqlite::Connection::open(&db).unwrap()
            .query_row("SELECT is_blocked_completely, daily_quota_seconds FROM rules", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(v, (1, 0));
        let log = std::fs::read_to_string(super::super::admin_contract::contract_tamper_log_path(&store)).unwrap();
        assert!(log.contains("\"kind\":\"db_edit\"") && log.contains("Parental Win"), "{log}");
        assert_ne!(db_guard_snapshot_path(&store, &db), db_guard_snapshot_path(&store, &dir.join("outro.db")));
        let _ = std::fs::remove_dir_all(dir);
    }

}
