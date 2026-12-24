//! Windows Admin Contract, 60-second forced session logoff, Store Extension policies
//! (`ExtensionInstallForcelist`), and service-mediated silent self-update (W4b).
//!
//! All Win32 / NetAPI / Registry / WTS calls are isolated behind [`WinAdminSystem`] so the
//! full lifecycle (save-before-mutate, 2 human admins + built-in Administrator + UAC,
//! 60 s logoff countdown, reboot-mid-restore idempotency, parental vs self-control,
//! store extensions, and signed update staging) is unit-tested on Linux with a mock.

use std::collections::BTreeSet;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ring::constant_time::verify_slices_are_equal;
use ring::pbkdf2::{derive as pbkdf2_derive, PBKDF2_HMAC_SHA256};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};

use crate::api::updater::{sha256_file, verify_release_manifest};
use crate::platform::{
    AdminContract, ContractArtifacts, ContractAuthorization, ContractMode, ContractReleasePlan,
    ContractStatus, GuardCommand,
};

pub const CONTRACT_DIR_NAME: &str = "contract";
pub const CONTRACT_SYSTEM_DIR_NAME: &str = "system";
pub const CONTRACT_USERS_DIR_NAME: &str = "users";
pub const CONTRACT_LOGOFF_DELAY_SECS: i64 = 60;
pub const CONTRACT_CHALLENGE_GRACE_SECS: i64 = 15;
pub const GUARDIAN_TOKEN_PBKDF2_ITERS: u32 = 100_000;
pub const PARENTAL_MAX_FREE_ATTEMPTS: u32 = 5;
pub const PARENTAL_BASE_BACKOFF_SECS: i64 = 30;
pub const PARENTAL_MAX_BACKOFF_SECS: i64 = 3600;

pub const UAC_POLICY_SUBKEY: &str =
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System";
pub const UAC_CONSENT_PROMPT_BEHAVIOR_USER: &str = "ConsentPromptBehaviorUser";

/// Store extension IDs and official update URLs for Chrome Web Store and Microsoft Edge Add-ons.
/// Placeholder IDs match `ExtensionPackager.defaultChromeExtensionId` until store publication.
pub const CHROME_STORE_EXTENSION_ID: &str = "jmbcpjljbgjabggbblfajojeahficjgi";
pub const CHROME_STORE_UPDATE_URL: &str = "https://clients2.google.com/service/update2/crx";
pub const CHROME_POLICY_SUBKEY: &str = r"SOFTWARE\Policies\Google\Chrome";
pub const CHROME_FORCELIST_SUBKEY: &str =
    r"SOFTWARE\Policies\Google\Chrome\ExtensionInstallForcelist";

/// Placeholder ID until Microsoft Edge Add-ons Store publication.
pub const EDGE_STORE_EXTENSION_ID: &str = "jmbcpjljbgjabggbblfajojeahficjgi";
pub const EDGE_STORE_UPDATE_URL: &str =
    "https://edge.microsoft.com/extensionwebstorebase/v1/crx";
pub const EDGE_POLICY_SUBKEY: &str = r"SOFTWARE\Policies\Microsoft\Edge";
pub const EDGE_FORCELIST_SUBKEY: &str =
    r"SOFTWARE\Policies\Microsoft\Edge\ExtensionInstallForcelist";
pub const BRAVE_POLICY_SUBKEY: &str = r"SOFTWARE\Policies\BraveSoftware\Brave";

pub const BUILTIN_ADMIN_RID: u32 = 500;
pub const BUILTIN_GUEST_RID: u32 = 501;
pub const BUILTIN_DEFAULT_ACCOUNT_RID: u32 = 503;
pub const BUILTIN_WDAG_RID: u32 = 504;

pub const SID_SYSTEM: &str = "S-1-5-18";
pub const SID_ADMINISTRATORS: &str = "S-1-5-32-544";

pub const SILENT_UPDATE_ARGS: &[&str] = &[
    "/VERYSILENT",
    "/SUPPRESSMSGBOXES",
    "/NORESTART",
    "/SP-",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WinLocalUser {
    pub username: String,
    pub rid: u32,
    pub disabled: bool,
    pub sid: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WinSessionInfo {
    pub session_id: u32,
    pub username: String,
    pub domain: String,
    pub is_active: bool,
    pub logon_time: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WinContractState {
    pub user: String,
    pub mode: String,
    pub until_utc: Option<i64>,
    pub applied_at_utc: i64,
    pub was_admin_member: bool,
    pub original_member_names: Vec<String>,
    #[serde(default)]
    pub added_to_users_members: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guardian_token_hash: Option<String>,
    #[serde(default)]
    pub failed_release_attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_locked_until_utc: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSystemAccount {
    pub key: String,
    pub member_names: Vec<String>,
    #[serde(default)]
    pub added_to_users_members: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedBuiltinAdminState {
    pub was_disabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedUacState {
    pub previous_consent_prompt_behavior_user: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingLogoffSession {
    pub session_id: u32,
    pub username: String,
    pub logon_time: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingLogoff {
    pub scheduled_at_utc: i64,
    pub logoff_at_utc: i64,
    pub sessions: Vec<PendingLogoffSession>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractApplyOutcome {
    pub state: WinContractState,
    pub system_accounts: Vec<(String, Vec<String>)>,
    pub pending_logoff_seconds: Option<i64>,
    pub notified_sessions: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreExtensionsOutcome {
    pub chrome_applied: bool,
    pub edge_applied: bool,
    pub message: String,
}

/// Abstraction over Windows user/group management, Registry, WTS sessions, and installer launch.
pub trait WinAdminSystem: Send + Sync {
    fn store_dir(&self) -> PathBuf;
    fn current_user(&self) -> String;
    fn active_console_session_user(&self) -> Option<String> {
        None
    }
    fn trusted_now_secs(&self, target_user: &str) -> i64;
    fn is_anti_cheat_active(&self, target_user: &str, now_utc: i64) -> Option<bool>;

    fn list_local_users(&self) -> Result<Vec<WinLocalUser>, String>;
    fn list_administrators_members(&self) -> Result<Vec<String>, String>;
    fn remove_from_administrators(&self, member: &str) -> Result<(), String>;
    fn add_to_administrators(&self, member: &str) -> Result<(), String>;
    fn list_users_members(&self) -> Result<Vec<String>, String>;
    fn add_to_users(&self, member: &str) -> Result<(), String>;
    fn remove_from_users(&self, member: &str) -> Result<(), String>;
    fn is_builtin_admin_disabled(&self) -> Result<bool, String>;
    fn set_builtin_admin_disabled(&self, disabled: bool) -> Result<(), String>;

    fn reg_get_dword(&self, subkey: &str, value_name: &str) -> Result<Option<u32>, String>;
    fn reg_set_dword(&self, subkey: &str, value_name: &str, value: u32) -> Result<(), String>;
    fn reg_delete_value(&self, subkey: &str, value_name: &str) -> Result<(), String>;
    fn reg_list_sz_values(&self, subkey: &str) -> Result<Vec<(String, String)>, String>;
    fn reg_set_sz(&self, subkey: &str, value_name: &str, value: &str) -> Result<(), String>;

    fn list_sessions(&self) -> Result<Vec<WinSessionInfo>, String>;
    fn send_session_warning(
        &self,
        session_id: u32,
        title: &str,
        message: &str,
        timeout_secs: u32,
    ) -> Result<(), String>;
    fn logoff_session(&self, session_id: u32) -> Result<(), String>;

    fn spawn_verified_installer(&self, installer_path: &Path, args: &[&str]) -> Result<(), String>;

    fn enforce_system_only_file_acl(&self, _path: &Path) -> Result<(), String> {
        Ok(())
    }

    /// Gives `path` to Administrators and closes it to SYSTEM/Administrators (owner first: whoever created a folder can
    /// always change its permissions back). For a folder, also what is created inside.
    fn secure_system_path(&self, _path: &Path) -> Result<(), String> {
        Ok(())
    }

    /// Creates `path` already closed, so nobody can open it before `secure_system_path`.
    fn create_system_dir(&self, path: &Path) -> std::io::Result<()> {
        std::fs::create_dir(path)
    }

    /// SID of the owner of an open file.
    fn file_owner_sid(&self, _path: &Path, _file: &std::fs::File) -> Result<String, String> {
        Ok(SID_SYSTEM.to_string())
    }

    fn is_parental_child_mode(&self) -> bool {
        false
    }

    fn verify_guardian_password(&self, _candidate: &str) -> bool {
        false
    }
}

// ---------------------------------------------------------------------------
// Path, filename & account helpers

fn contract_dir(store_dir: &Path) -> PathBuf {
    store_dir.join(CONTRACT_DIR_NAME)
}

fn contract_users_dir(store_dir: &Path) -> PathBuf {
    contract_dir(store_dir).join(CONTRACT_USERS_DIR_NAME)
}

fn contract_system_dir(store_dir: &Path) -> PathBuf {
    contract_dir(store_dir).join(CONTRACT_SYSTEM_DIR_NAME)
}

fn pending_logoff_path(store_dir: &Path) -> PathBuf {
    contract_dir(store_dir).join("pending_logoff.json")
}

pub fn contract_tamper_log_path(store_dir: &Path) -> PathBuf {
    store_dir.join("tamper.log")
}

fn encode_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    let clean = hex.trim();
    if clean.is_empty() || clean.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(clean.len() / 2);
    for chunk in clean.as_bytes().chunks_exact(2) {
        let s = std::str::from_utf8(chunk).ok()?;
        let byte = u8::from_str_radix(s, 16).ok()?;
        out.push(byte);
    }
    Some(out)
}

/// Hashes a guardian authorization token with PBKDF2-HMAC-SHA256 + 16-byte CSPRNG salt.
/// Only the resulting salted hash is ever persisted to disk.
pub fn hash_guardian_token(token: &str) -> Result<String, String> {
    let clean = token.trim();
    if clean.is_empty() {
        return Err("token do responsável vazio".into());
    }
    let mut salt = [0u8; 16];
    SystemRandom::new()
        .fill(&mut salt)
        .map_err(|_| "falha ao gerar sal aleatório para token do responsável".to_string())?;
    let mut dk = [0u8; 32];
    let iters = NonZeroU32::new(GUARDIAN_TOKEN_PBKDF2_ITERS)
        .ok_or_else(|| "contagem de iterações PBKDF2 inválida".to_string())?;
    pbkdf2_derive(PBKDF2_HMAC_SHA256, iters, &salt, clean.as_bytes(), &mut dk);
    Ok(format!(
        "pbkdf2-sha256${GUARDIAN_TOKEN_PBKDF2_ITERS}${}${}",
        encode_hex(&salt),
        encode_hex(&dk)
    ))
}

/// Verifies a candidate guardian token against a stored PBKDF2-HMAC-SHA256 hash
/// in constant time.
pub fn verify_guardian_token(token: &str, stored_hash: &str) -> bool {
    let clean = token.trim();
    if clean.is_empty() {
        return false;
    }
    let parts: Vec<&str> = stored_hash.trim().split('$').collect();
    if parts.len() != 4 || parts[0] != "pbkdf2-sha256" {
        return false;
    }
    let Ok(iters_raw) = parts[1].parse::<u32>() else {
        return false;
    };
    if iters_raw < 10_000 {
        return false;
    }
    let Some(iters) = NonZeroU32::new(iters_raw) else {
        return false;
    };
    let Some(salt) = decode_hex(parts[2]) else {
        return false;
    };
    let Some(expected) = decode_hex(parts[3]) else {
        return false;
    };
    if salt.len() < 8 || expected.len() != 32 {
        return false;
    }
    let mut derived = [0u8; 32];
    pbkdf2_derive(
        PBKDF2_HMAC_SHA256,
        iters,
        &salt,
        clean.as_bytes(),
        &mut derived,
    );
    verify_slices_are_equal(&derived, &expected).is_ok()
}

fn compute_parental_backoff_secs(failed_attempts: u32) -> i64 {
    let excess = failed_attempts.saturating_sub(PARENTAL_MAX_FREE_ATTEMPTS);
    PARENTAL_BASE_BACKOFF_SECS
        .saturating_mul(1i64 << excess.min(10))
        .min(PARENTAL_MAX_BACKOFF_SECS)
}

fn account_file_slug(account: &str) -> String {
    let lower = account.trim().to_ascii_lowercase();
    let digest = ring::digest::digest(&ring::digest::SHA256, lower.as_bytes());
    let mut hex = String::with_capacity(16);
    for &b in digest.as_ref().iter().take(8) {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    let clean: String = lower
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(32)
        .collect();
    if clean.is_empty() {
        format!("acc_{hex}")
    } else {
        format!("{clean}_{hex}")
    }
}

fn user_state_path(store_dir: &Path, user: &str) -> PathBuf {
    contract_users_dir(store_dir).join(format!("{}.state.json", account_file_slug(user)))
}

fn system_account_path(store_dir: &Path, key: &str) -> PathBuf {
    contract_system_dir(store_dir).join(format!("acc_{}.json", account_file_slug(key)))
}

fn builtin_admin_state_path(store_dir: &Path) -> PathBuf {
    contract_system_dir(store_dir).join("builtin_admin.json")
}

fn uac_state_path(store_dir: &Path) -> PathBuf {
    contract_system_dir(store_dir).join("uac.json")
}

// Contract files decide who becomes administrator, and users can create files under %ProgramData%. So the folders belong
// to the system, and a file only counts when SYSTEM/Administrators own it (nobody else can give a file to them).

fn is_trusted_owner(sid: &str) -> bool {
    sid == SID_SYSTEM || sid == SID_ADMINISTRATORS
}

/// Moves something the service did not write out of the way (kept as evidence) and records it once.
fn quarantine(sys: &dyn WinAdminSystem, path: &Path) {
    static LOGGED: parking_lot::Mutex<BTreeSet<PathBuf>> = parking_lot::Mutex::new(BTreeSet::new());
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let target = (0..1000)
        .map(|n| path.with_file_name(if n == 0 { format!("{name}.untrusted") } else { format!("{name}.untrusted{n}") }))
        .find(|t| t.symlink_metadata().is_err());
    let moved = target.is_some_and(|t| std::fs::rename(path, t).is_ok());
    if moved || LOGGED.lock().insert(path.to_path_buf()) {
        crate::vault::log_tamper_to(
            &contract_tamper_log_path(&sys.store_dir()),
            sys.trusted_now_secs(""),
            "contract_state_untrusted",
            &format!("path={} moved={moved}", path.display()),
        );
    }
}

/// Text of a contract file, or `None` when it does not exist or is not trusted. A passing error (file in use) is `Err`,
/// never "no contract": that would give admin back.
fn read_trusted(sys: &dyn WinAdminSystem, path: &Path) -> Result<Option<String>, String> {
    use std::io::{ErrorKind, Read};
    let fail = |e: String| format!("falha ao ler {}: {e}", path.display());
    match path.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(fail(e.to_string())),
        Ok(meta) if !meta.is_file() => {
            quarantine(sys, path);
            return Ok(None);
        }
        Ok(_) => {}
    }
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        // The service never writes a file that it cannot open itself.
        Err(e) if e.kind() == ErrorKind::PermissionDenied => {
            quarantine(sys, path);
            return Ok(None);
        }
        Err(e) => return Err(fail(e.to_string())),
    };
    if !is_trusted_owner(&sys.file_owner_sid(path, &file).map_err(fail)?) {
        drop(file);
        quarantine(sys, path);
        return Ok(None);
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(|e| fail(e.to_string()))?;
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

/// Takes over one contract folder. Links and files in its place are moved away, not followed.
fn secure_state_dir(sys: &dyn WinAdminSystem, dir: &Path, create: bool) -> Result<(), String> {
    match dir.symlink_metadata() {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => quarantine(sys, dir),
        Err(_) if !create => return Ok(()),
        Err(_) => {}
    }
    if create {
        std::fs::create_dir_all(dir).map_err(|e| format!("falha ao criar diretório {}: {e}", dir.display()))?;
    }
    if dir.is_dir() {
        sys.secure_system_path(dir)?;
    }
    Ok(())
}

fn write_state<T: Serialize>(sys: &dyn WinAdminSystem, path: &Path, value: &T) -> Result<(), String> {
    use std::io::Write;
    let root = contract_dir(&sys.store_dir());
    secure_state_dir(sys, &root, true)?;
    if let Some(parent) = path.parent().filter(|p| *p != root) {
        secure_state_dir(sys, parent, true)?;
    }
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|e| format!("falha ao serializar {}: {e}", path.display()))?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("state.json");
    let tmp = path.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .and_then(|mut f| f.write_all(&bytes))
        .map_err(|e| format!("falha ao gravar arquivo temporário {}: {e}", tmp.display()))?;
    // An elevated administrator (CLI) would own the file personally, and the service would refuse it later.
    let done = sys.secure_system_path(&tmp).and_then(|()| {
        read_trusted(sys, path)?; // moves a planted file away instead of overwriting it
        std::fs::rename(&tmp, path).map_err(|e| format!("falha ao mover para {}: {e}", path.display()))
    });
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

fn leaf_username(account: &str) -> &str {
    let trimmed = account.trim();
    trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed)
}

fn accounts_match(a: &str, b: &str) -> bool {
    let ta = a.trim();
    let tb = b.trim();
    if ta.is_empty() || tb.is_empty() {
        return false;
    }
    if ta.eq_ignore_ascii_case(tb) {
        return true;
    }
    // If either has an explicit domain (`MicrosoftAccount\...` or `PC\Alice`),
    // match on leaf only when at least one side has no domain or both share the same domain.
    let la = leaf_username(ta);
    let lb = leaf_username(tb);
    let dom_a = ta.rsplit_once(['\\', '/']).map(|(d, _)| d);
    let dom_b = tb.rsplit_once(['\\', '/']).map(|(d, _)| d);
    match (dom_a, dom_b) {
        (Some(da), Some(db)) => da.eq_ignore_ascii_case(db) && la.eq_ignore_ascii_case(lb),
        _ => la.eq_ignore_ascii_case(lb),
    }
}

pub fn validate_windows_username(user: &str) -> Result<String, String> {
    let trimmed = user.trim();
    if trimmed.is_empty() || trimmed.len() > 256 {
        return Err("usuário inválido para contrato de administrador".into());
    }
    if trimmed.contains('\0')
        || trimmed.contains('\r')
        || trimmed.contains('\n')
        || trimmed.chars().any(|c| c.is_control())
    {
        return Err(format!("nome de usuário inválido: {trimmed}"));
    }
    let (domain, leaf) = match trimmed.rsplit_once(['\\', '/']) {
        Some((d, l)) => (Some(d.trim()), l.trim()),
        None => (None, trimmed),
    };
    if leaf.is_empty() {
        return Err("usuário inválido para contrato de administrador".into());
    }
    if leaf.ends_with('$') {
        return Err(format!(
            "conta de máquina não pode receber contrato: {trimmed}"
        ));
    }
    if leaf.eq_ignore_ascii_case("SYSTEM")
        || leaf.eq_ignore_ascii_case("LOCAL SERVICE")
        || leaf.eq_ignore_ascii_case("LOCALSERVICE")
        || leaf.eq_ignore_ascii_case("NETWORK SERVICE")
        || leaf.eq_ignore_ascii_case("NETWORKSERVICE")
        || domain.is_some_and(|d| {
            d.eq_ignore_ascii_case("NT AUTHORITY") || d.eq_ignore_ascii_case("NT SERVICE")
        })
    {
        return Err(format!(
            "conta de sistema/serviço não pode receber contrato: {trimmed}"
        ));
    }
    Ok(trimmed.to_string())
}

pub(crate) fn resolve_contract_user(
    sys: &dyn WinAdminSystem,
    requested: Option<&str>,
) -> Result<String, String> {
    match requested {
        Some(raw) => validate_windows_username(raw),
        None => {
            let console_user = sys
                .active_console_session_user()
                .map(|u| u.trim().to_string())
                .filter(|u| !u.is_empty())
                .ok_or_else(|| {
                    "nenhuma sessão de console ativa encontrada para identificar o usuário"
                        .to_string()
                })?;
            validate_windows_username(&console_user)
        }
    }
}

/// Local accounts are judged by RID, which nobody can choose. Names only decide for members that are not local accounts
/// (domain groups): otherwise a human admin called "Administrator" or "Convidado" would escape the contract.
fn local_user<'a>(member: &str, users: &'a [WinLocalUser]) -> Option<&'a WinLocalUser> {
    users.iter().find(|u| accounts_match(member, &u.username))
}

fn is_builtin_admin_name(member: &str, users: &[WinLocalUser]) -> bool {
    if let Some(user) = local_user(member, users) {
        return user.rid == BUILTIN_ADMIN_RID;
    }
    let leaf = leaf_username(member);
    leaf.eq_ignore_ascii_case("Administrator") || leaf.eq_ignore_ascii_case("Administrador")
}

fn is_non_human_builtin_user(user: &WinLocalUser) -> bool {
    matches!(
        user.rid,
        BUILTIN_ADMIN_RID | BUILTIN_GUEST_RID | BUILTIN_DEFAULT_ACCOUNT_RID | BUILTIN_WDAG_RID
    )
}

fn is_non_human_group_member(member: &str, users: &[WinLocalUser]) -> bool {
    if let Some(user) = local_user(member, users) {
        return is_non_human_builtin_user(user);
    }
    let leaf = leaf_username(member);
    is_builtin_admin_name(member, users)
        || leaf.eq_ignore_ascii_case("Domain Admins")
        || leaf.eq_ignore_ascii_case("Enterprise Admins")
        || leaf.eq_ignore_ascii_case("SYSTEM")
}

fn matching_admin_members(members: &[String], account: &str) -> Vec<String> {
    let mut out = Vec::new();
    for m in members {
        if accounts_match(m, account) && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(m)) {
            out.push(m.clone());
        }
    }
    out
}

/// Trusted `*suffix` files of a contract folder that parse as `T`.
fn read_state_files<T: serde::de::DeserializeOwned>(
    sys: &dyn WinAdminSystem,
    dir: &Path,
    prefix: &str,
    suffix: &str,
) -> Result<Vec<(PathBuf, T)>, String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("falha ao ler {}: {e}", dir.display())),
    };
    let mut out = Vec::new();
    for entry in entries {
        let path = entry.map_err(|e| format!("falha ao ler {}: {e}", dir.display()))?.path();
        let ours = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with(prefix) && n.ends_with(suffix) && !n.starts_with('.'));
        if !ours {
            continue;
        }
        if let Some(value) = read_trusted(sys, &path)?.and_then(|text| serde_json::from_str(&text).ok()) {
            out.push((path, value));
        }
    }
    Ok(out)
}

fn read_all_contract_states(
    sys: &dyn WinAdminSystem,
    store_dir: &Path,
) -> Result<Vec<(PathBuf, WinContractState)>, String> {
    let mut out: Vec<(PathBuf, WinContractState)> =
        read_state_files(sys, &contract_users_dir(store_dir), "", ".state.json")?;
    out.sort_by(|a, b| a.1.user.cmp(&b.1.user));
    Ok(out)
}

fn read_user_contract_state(
    sys: &dyn WinAdminSystem,
    store_dir: &Path,
    user: &str,
) -> Result<Option<(PathBuf, WinContractState)>, String> {
    let exact = user_state_path(store_dir, user);
    if let Some(st) = read_trusted(sys, &exact)?.and_then(|text| serde_json::from_str(&text).ok()) {
        return Ok(Some((exact, st)));
    }
    Ok(read_all_contract_states(sys, store_dir)?
        .into_iter()
        .find(|(_, st)| accounts_match(&st.user, user)))
}

fn read_saved_system_accounts(
    sys: &dyn WinAdminSystem,
    store_dir: &Path,
) -> Result<Vec<(PathBuf, SavedSystemAccount)>, String> {
    let mut out: Vec<(PathBuf, SavedSystemAccount)> =
        read_state_files(sys, &contract_system_dir(store_dir), "acc_", ".json")?;
    out.sort_by(|a, b| a.1.key.cmp(&b.1.key));
    Ok(out)
}

fn parse_contract_mode(raw: &str) -> Option<ContractMode> {
    match raw.trim().to_ascii_uppercase().as_str() {
        "SELF_CONTROL" | "SELF-CONTROL" => Some(ContractMode::SelfControl),
        "PARENTAL" => Some(ContractMode::Parental),
        _ => None,
    }
}

fn any_self_control_active(
    sys: &dyn WinAdminSystem,
    store_dir: &Path,
    skip_user: Option<&str>,
) -> Result<bool, String> {
    Ok(read_all_contract_states(sys, store_dir)?.into_iter().any(|(_, st)| {
        let is_sc = parse_contract_mode(&st.mode) == Some(ContractMode::SelfControl);
        let skipped = skip_user.is_some_and(|u| accounts_match(&st.user, u));
        is_sc && !skipped
    }))
}

fn has_other_admin_account(sys: &dyn WinAdminSystem, skip_user: &str) -> Result<bool, String> {
    let users = sys.list_local_users()?;
    let members = sys.list_administrators_members()?;
    let other_human_admin = members.iter().any(|m| {
        !accounts_match(m, skip_user) && !is_builtin_admin_name(m, &users)
    });
    if other_human_admin {
        return Ok(true);
    }
    let builtin_disabled = sys.is_builtin_admin_disabled()?;
    Ok(!builtin_disabled)
}

fn collect_other_human_admin_targets(
    sys: &dyn WinAdminSystem,
    store_dir: &Path,
    skip_user: &str,
) -> Result<Vec<(String, Vec<String>)>, String> {
    let users = sys.list_local_users()?;
    let members = sys.list_administrators_members()?;
    let active_states = read_all_contract_states(sys, store_dir)?;
    let existing_saved = read_saved_system_accounts(sys, store_dir)?;

    let mut keys: Vec<String> = Vec::new();
    let mut push_key = |candidate: &str| {
        if accounts_match(candidate, skip_user) {
            return;
        }
        if active_states
            .iter()
            .any(|(_, st)| accounts_match(&st.user, candidate))
        {
            return;
        }
        if is_non_human_group_member(candidate, &users) {
            return;
        }
        if !keys.iter().any(|k| accounts_match(k, candidate)) {
            keys.push(candidate.to_string());
        }
    };

    for u in &users {
        if !is_non_human_builtin_user(u) && !u.disabled {
            push_key(&u.username);
        }
    }
    // Include Microsoft / online / domain accounts present in Administrators even if omitted by NetUserEnum.
    for m in &members {
        push_key(m);
    }

    let mut result = Vec::new();
    for key in keys {
        let saved_members = existing_saved
            .iter()
            .find(|(_, sa)| accounts_match(&sa.key, &key))
            .map(|(_, sa)| sa.member_names.clone())
            .unwrap_or_else(|| matching_admin_members(&members, &key));
        result.push((key, saved_members));
    }
    Ok(result)
}

/// Ensures every account in `admin_matches` belongs to the local `Users` group
/// (SID `S-1-5-32-545`) before removing it from `Administrators`, so no account
/// is ever left without a local group (which locks the user out of Windows).
/// Returns only the members newly added to `Users` (not previously present).
fn ensure_members_in_users(
    sys: &dyn WinAdminSystem,
    admin_matches: &[String],
) -> Result<Vec<String>, String> {
    if admin_matches.is_empty() {
        return Ok(Vec::new());
    }
    let mut users_members = sys.list_users_members()?;
    let mut added: Vec<String> = Vec::new();
    for member in admin_matches {
        if !users_members.iter().any(|u| accounts_match(u, member)) {
            sys.add_to_users(member)?;
            users_members.push(member.clone());
            if !added.iter().any(|a| accounts_match(a, member)) {
                added.push(member.clone());
            }
        }
    }
    Ok(added)
}

fn enforce_system_wide(
    sys: &dyn WinAdminSystem,
    store_dir: &Path,
    primary_user: Option<&str>,
) -> Result<(Vec<(String, Vec<String>)>, Vec<String>), String> {
    let users = sys.list_local_users()?;
    let members = sys.list_administrators_members()?;
    let active_states = read_all_contract_states(sys, store_dir)?;
    let mut newly_removed_users = Vec::new();
    let mut saved_list = Vec::new();

    // Build candidate human accounts and ensure ALL of them are in `Users` (S-1-5-32-545)
    // BEFORE mutating built-in Administrator, UAC, saved state, or Administrators.
    let mut candidate_keys: Vec<String> = Vec::new();
    let mut push_key = |cand: &str| {
        if primary_user.is_some_and(|p| accounts_match(cand, p)) {
            return;
        }
        if active_states
            .iter()
            .any(|(_, st)| accounts_match(&st.user, cand))
        {
            return;
        }
        if is_non_human_group_member(cand, &users) {
            return;
        }
        if !candidate_keys.iter().any(|k| accounts_match(k, cand)) {
            candidate_keys.push(cand.to_string());
        }
    };
    for u in &users {
        if !is_non_human_builtin_user(u) && !u.disabled {
            push_key(&u.username);
        }
    }
    for m in &members {
        push_key(m);
    }

    let existing_saved = read_saved_system_accounts(sys, store_dir)?;
    let mut prepared_targets = Vec::with_capacity(candidate_keys.len());
    for key in candidate_keys {
        let acc_path = existing_saved
            .iter()
            .find(|(_, sa)| accounts_match(&sa.key, &key))
            .map(|(p, _)| p.clone())
            .unwrap_or_else(|| system_account_path(store_dir, &key));
        let current_matches = matching_admin_members(&members, &key);
        let added_to_users = ensure_members_in_users(sys, &current_matches)?;
        prepared_targets.push((key, acc_path, current_matches, added_to_users));
    }

    // 1. Save & disable built-in Administrator (RID 500) BEFORE changing.
    let builtin_path = builtin_admin_state_path(store_dir);
    if read_trusted(sys, &builtin_path)?.is_none() {
        let was_disabled = sys.is_builtin_admin_disabled()?;
        write_state(sys, &builtin_path, &SavedBuiltinAdminState { was_disabled })?;
    }
    if !sys.is_builtin_admin_disabled()? {
        sys.set_builtin_admin_disabled(true)?;
    }

    // 2. Save & enforce UAC ConsentPromptBehaviorUser = 0 BEFORE changing.
    let uac_path = uac_state_path(store_dir);
    if read_trusted(sys, &uac_path)?.is_none() {
        let prev = sys.reg_get_dword(UAC_POLICY_SUBKEY, UAC_CONSENT_PROMPT_BEHAVIOR_USER)?;
        write_state(
            sys,
            &uac_path,
            &SavedUacState {
                previous_consent_prompt_behavior_user: prev,
            },
        )?;
    }
    if sys.reg_get_dword(UAC_POLICY_SUBKEY, UAC_CONSENT_PROMPT_BEHAVIOR_USER)? != Some(0) {
        sys.reg_set_dword(UAC_POLICY_SUBKEY, UAC_CONSENT_PROMPT_BEHAVIOR_USER, 0)?;
    }

    // 3. Save & remove every other local human account (including Microsoft accounts) from Administrators.
    for (key, acc_path, current_matches, added_to_users) in prepared_targets {
        // Save original membership BEFORE mutating; never overwrite if already saved!
        let saved_acc = if let Some(txt) = read_trusted(sys, &acc_path)? {
            serde_json::from_str::<SavedSystemAccount>(&txt)
                .map_err(|e| format!("estado corrompido em {}: {e}", acc_path.display()))?
        } else {
            let rec = SavedSystemAccount {
                key,
                member_names: current_matches.clone(),
                added_to_users_members: added_to_users,
            };
            write_state(sys, &acc_path, &rec)?;
            rec
        };

        for m in &current_matches {
            sys.remove_from_administrators(m)?;
            newly_removed_users.push(m.clone());
        }
        saved_list.push((saved_acc.key, saved_acc.member_names));
    }

    Ok((saved_list, newly_removed_users))
}

fn restore_system_wide(sys: &dyn WinAdminSystem, store_dir: &Path) -> Result<(), String> {
    let sys_dir = contract_system_dir(store_dir);
    if !sys_dir.is_dir() {
        return Ok(());
    }

    // 1. Restore saved human accounts to Administrators first, then undo Users additions
    // only for accounts the contract itself added; delete each file ONLY AFTER restoring.
    for (path, acc) in read_saved_system_accounts(sys, store_dir)? {
        for member in &acc.member_names {
            sys.add_to_administrators(member)?;
        }
        for member in &acc.added_to_users_members {
            sys.remove_from_users(member)?;
        }
        std::fs::remove_file(&path)
            .map_err(|e| format!("falha ao remover {}: {e}", path.display()))?;
    }

    // 2. Restore built-in Administrator (RID 500) enabled/disabled state; delete file ONLY AFTER.
    let builtin_path = builtin_admin_state_path(store_dir);
    if let Some(text) = read_trusted(sys, &builtin_path)? {
        let saved: SavedBuiltinAdminState = serde_json::from_str(&text)
            .map_err(|e| format!("estado corrompido em {}: {e}", builtin_path.display()))?;
        sys.set_builtin_admin_disabled(saved.was_disabled)?;
        std::fs::remove_file(&builtin_path)
            .map_err(|e| format!("falha ao remover {}: {e}", builtin_path.display()))?;
    }

    // 3. Restore UAC ConsentPromptBehaviorUser; delete file ONLY AFTER.
    let uac_path = uac_state_path(store_dir);
    if let Some(text) = read_trusted(sys, &uac_path)? {
        let saved: SavedUacState = serde_json::from_str(&text)
            .map_err(|e| format!("estado corrompido em {}: {e}", uac_path.display()))?;
        match saved.previous_consent_prompt_behavior_user {
            Some(prev) => sys.reg_set_dword(UAC_POLICY_SUBKEY, UAC_CONSENT_PROMPT_BEHAVIOR_USER, prev)?,
            None => sys.reg_delete_value(UAC_POLICY_SUBKEY, UAC_CONSENT_PROMPT_BEHAVIOR_USER)?,
        }
        std::fs::remove_file(&uac_path)
            .map_err(|e| format!("falha ao remover {}: {e}", uac_path.display()))?;
    }

    let _ = std::fs::remove_dir(&sys_dir);
    Ok(())
}

fn ensure_at_least_one_admin_remains(sys: &dyn WinAdminSystem) -> Result<(), String> {
    let members = sys.list_administrators_members()?;
    let users = sys.list_local_users()?;
    let has_human_admin = members
        .iter()
        .any(|m| !is_builtin_admin_name(m, &users));
    if has_human_admin {
        return Ok(());
    }
    if !sys.is_builtin_admin_disabled()? {
        return Ok(());
    }
    Err("nenhuma conta de administrador ativa restante após tentativa de restauração".into())
}

fn schedule_affected_sessions_logoff(
    sys: &dyn WinAdminSystem,
    store_dir: &Path,
    now_utc: i64,
    affected_accounts: &[String],
) -> Result<(Option<i64>, usize), String> {
    if affected_accounts.is_empty() {
        return Ok((None, 0));
    }
    let sessions = sys.list_sessions()?;
    let mut targets = Vec::new();
    for sess in sessions {
        if sess.session_id == 0 || !sess.is_active || sess.username.trim().is_empty() {
            continue;
        }
        let qualified = if sess.domain.trim().is_empty() {
            sess.username.clone()
        } else {
            format!("{}\\{}", sess.domain.trim(), sess.username.trim())
        };
        let is_affected = affected_accounts.iter().any(|acc| {
            accounts_match(acc, &sess.username) || accounts_match(acc, &qualified)
        });
        if is_affected {
            targets.push(PendingLogoffSession {
                session_id: sess.session_id,
                username: sess.username,
                logon_time: sess.logon_time,
            });
        }
    }

    if targets.is_empty() {
        return Ok((None, 0));
    }

    let logoff_at = now_utc + CONTRACT_LOGOFF_DELAY_SECS;
    let pending = PendingLogoff {
        scheduled_at_utc: now_utc,
        logoff_at_utc: logoff_at,
        // A contract applied less than 60 s ago may still be waiting for its own sessions.
        sessions: read_pending_logoff(sys, store_dir)
            .map(|p| p.sessions)
            .unwrap_or_default()
            .into_iter()
            .filter(|old| !targets.iter().any(|t| t.session_id == old.session_id))
            .chain(targets.iter().cloned())
            .collect(),
    };
    write_state(sys, &pending_logoff_path(store_dir), &pending)?;

    let mut warned = 0usize;
    let body = format!(
        "O contrato de administrador do Chronos foi ativado e passa a valer no próximo login.\n\
         Sua sessão será encerrada automaticamente em {CONTRACT_LOGOFF_DELAY_SECS} segundos.\n\
         Salve seu trabalho imediatamente."
    );
    for t in &targets {
        if sys
            .send_session_warning(
                t.session_id,
                "Chronos Guard — Contrato de Administrador",
                &body,
                (CONTRACT_LOGOFF_DELAY_SECS - 5).max(1) as u32,
            )
            .is_ok()
        {
            warned += 1;
        }
    }

    Ok((Some(CONTRACT_LOGOFF_DELAY_SECS), warned))
}

// ---------------------------------------------------------------------------
// Public contract execution operations (used by chronos-guard & unit tests)

pub fn execute_contract_apply(
    sys: &dyn WinAdminSystem,
    raw_user: &str,
    mode: ContractMode,
    until_utc: Option<i64>,
    guardian_token: Option<&str>,
) -> Result<ContractApplyOutcome, String> {
    let user = validate_windows_username(raw_user)?;
    let store_dir = sys.store_dir();
    let now = sys.trusted_now_secs(&user);
    let clean_until = until_utc.filter(|&u| u > 0);

    if let Some(u) = clean_until {
        if u <= now {
            return Err("prazo do contrato já expirou".into());
        }
    }
    if mode == ContractMode::Parental && !has_other_admin_account(sys, &user)? {
        return Err("nenhuma outra conta de administrador para modo parental".into());
    }

    let members = sys.list_administrators_members()?;
    let current_matches = matching_admin_members(&members, &user);

    // Preserve original state if re-applying while an active state exists.
    let existing = read_user_contract_state(sys, &store_dir, &user)?;
    if let Some((_, ref prev)) = existing {
        if parse_contract_mode(&prev.mode) == Some(ContractMode::Parental)
            && mode != ContractMode::Parental
        {
            return Err("contrato parental ativo só pode ser encerrado pelo responsável".into());
        }
    }

    // Re-applying SELF_CONTROL never brings the end closer: any process can ask for it, and the deadline alone gives
    // admin back. A contract without deadline keeps none (it ends with Anti-Burla itself).
    let clean_until = match &existing {
        Some((_, prev)) if parse_contract_mode(&prev.mode) == Some(ContractMode::SelfControl)
            && mode == ContractMode::SelfControl =>
        {
            clean_until.and_then(|new| prev.until_utc.map(|old| old.max(new)))
        }
        _ => clean_until,
    };

    let was_existing = existing.is_some();
    let (
        state_path,
        mut original_members,
        was_admin,
        prev_added_to_users,
        prev_hash,
        prev_failed,
        prev_locked_until,
    ) = match existing {
        Some((p, st)) => (
            p,
            st.original_member_names,
            st.was_admin_member,
            Some(st.added_to_users_members),
            st.guardian_token_hash,
            st.failed_release_attempts,
            st.release_locked_until_utc,
        ),
        None => (
            user_state_path(&store_dir, &user),
            current_matches.clone(),
            !current_matches.is_empty(),
            None,
            None,
            0,
            None,
        ),
    };

    let (guardian_token_hash, failed_release_attempts, release_locked_until_utc) = match mode {
        ContractMode::Parental => {
            if let Some(existing_hash) = prev_hash {
                // Active parental contract already has a stored hash: never overwrite it via re-apply.
                if let Some(tok) = guardian_token.map(str::trim).filter(|s| !s.is_empty()) {
                    if !verify_guardian_token(tok, &existing_hash) {
                        return Err(
                            "contrato parental ativo: token do responsável não confere".into(),
                        );
                    }
                }
                (Some(existing_hash), prev_failed, prev_locked_until)
            } else {
                let raw_tok = guardian_token
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| {
                        "no modo parental é obrigatório informar o token do responsável"
                            .to_string()
                    })?;
                (Some(hash_guardian_token(raw_tok)?), 0, None)
            }
        }
        ContractMode::SelfControl => (None, 0, None),
    };

    // Ensure the user is in `Users` (S-1-5-32-545) BEFORE writing state or removing from
    // `Administrators`. If adding to `Users` fails, abort immediately leaving `Administrators` intact.
    let newly_added_users = ensure_members_in_users(sys, &current_matches)?;
    let mut added_to_users_members = prev_added_to_users.unwrap_or(newly_added_users);

    // Absorb any saved system-wide record if this account was previously restricted by another user's SELF_CONTROL.
    let mut absorbed_sys_path: Option<PathBuf> = None;
    for (p, sa) in read_saved_system_accounts(sys, &store_dir)? {
        if accounts_match(&sa.key, &user) {
            for m in sa.member_names {
                if !original_members.iter().any(|x| x.eq_ignore_ascii_case(&m)) {
                    original_members.push(m);
                }
            }
            for m in sa.added_to_users_members {
                if !added_to_users_members.iter().any(|x| accounts_match(x, &m)) {
                    added_to_users_members.push(m);
                }
            }
            absorbed_sys_path = Some(p);
            break;
        }
    }
    let was_admin_member = was_admin || !original_members.is_empty();

    let state = WinContractState {
        user: user.clone(),
        mode: mode.as_str().to_string(),
        until_utc: clean_until,
        applied_at_utc: now,
        was_admin_member,
        original_member_names: original_members,
        added_to_users_members,
        guardian_token_hash,
        failed_release_attempts,
        release_locked_until_utc,
    };

    // Save BEFORE mutating Administrators/builtin/UAC!
    write_state(sys, &state_path, &state)?;

    let mut affected_for_logoff = Vec::new();
    let system_accounts = match mode {
        ContractMode::SelfControl => match enforce_system_wide(sys, &store_dir, Some(&user)) {
            Ok((saved_list, newly_removed)) => {
                affected_for_logoff.extend(newly_removed);
                saved_list
            }
            Err(e) => {
                if !was_existing {
                    let _ = std::fs::remove_file(&state_path);
                }
                return Err(e);
            }
        },
        ContractMode::Parental => {
            // If no SELF_CONTROL contract is active, ensure any leftover system-wide state is restored.
            if !any_self_control_active(sys, &store_dir, None)? {
                restore_system_wide(sys, &store_dir)?;
            }
            Vec::new()
        }
    };

    if let Some(sys_p) = absorbed_sys_path {
        let _ = std::fs::remove_file(sys_p);
    }

    for m in &current_matches {
        sys.remove_from_administrators(m)?;
        affected_for_logoff.push(m.clone());
    }

    let (pending_logoff_seconds, notified_sessions) =
        schedule_affected_sessions_logoff(sys, &store_dir, now, &affected_for_logoff)?;

    Ok(ContractApplyOutcome {
        state,
        system_accounts,
        pending_logoff_seconds,
        notified_sessions,
    })
}

pub fn execute_contract_status(
    sys: &dyn WinAdminSystem,
    raw_user: &str,
) -> Result<(ContractStatus, Option<i64>), String> {
    let store_dir = sys.store_dir();
    let user = validate_windows_username(raw_user)?;
    let now = sys.trusted_now_secs(&user);
    let pending_logoff = read_pending_logoff_remaining(sys, &store_dir, now);

    let Some((_, state)) = read_user_contract_state(sys, &store_dir, &user)? else {
        return Ok((
            ContractStatus {
                active: false,
                expired: false,
                mode: None,
                user,
                until_utc: None,
                remaining_seconds: 0,
                original_groups: Vec::new(),
                sudoers_present: false,
            },
            pending_logoff,
        ));
    };

    let mode = parse_contract_mode(&state.mode);
    let mut expired = false;
    let mut active = true;
    let mut remaining_seconds = 0;

    if mode == Some(ContractMode::SelfControl) {
        if let Some(until) = state.until_utc {
            if now >= until {
                expired = true;
                active = false;
            } else {
                remaining_seconds = until - now;
            }
        }
        if active && sys.is_anti_cheat_active(&state.user, now) == Some(false) {
            expired = true;
            active = false;
            remaining_seconds = 0;
        }
    }

    let original_groups = if state.was_admin_member {
        vec!["Administrators".to_string()]
    } else {
        Vec::new()
    };

    let uac_locked = sys
        .reg_get_dword(UAC_POLICY_SUBKEY, UAC_CONSENT_PROMPT_BEHAVIOR_USER)
        .ok()
        .flatten()
        == Some(0);

    Ok((
        ContractStatus {
            active,
            expired,
            mode,
            user: state.user,
            until_utc: state.until_utc,
            remaining_seconds,
            original_groups,
            sudoers_present: uac_locked,
        },
        pending_logoff,
    ))
}

fn perform_user_restore(
    sys: &dyn WinAdminSystem,
    store_dir: &Path,
    state_path: &Path,
    state: &WinContractState,
) -> Result<(), String> {
    for member in &state.original_member_names {
        sys.add_to_administrators(member)?;
    }
    for member in &state.added_to_users_members {
        sys.remove_from_users(member)?;
    }
    std::fs::remove_file(state_path)
        .map_err(|e| format!("falha ao remover {}: {e}", state_path.display()))?;

    if !any_self_control_active(sys, store_dir, None)? {
        restore_system_wide(sys, store_dir)?;
    }
    Ok(())
}

fn check_parental_release_lockout(state: &WinContractState, now: i64) -> Result<(), String> {
    if let Some(locked_until) = state.release_locked_until_utc {
        if now < locked_until {
            let wait = locked_until - now;
            return Err(format!(
                "liberação recusada: muitas tentativas incorretas; aguarde {wait}s"
            ));
        }
    }
    Ok(())
}

fn check_parental_token_stateless(
    state: &WinContractState,
    token: &str,
    now: i64,
) -> Result<(), String> {
    check_parental_release_lockout(state, now)?;
    if token.trim().is_empty() {
        return Err("liberação recusada: token do responsável vazio".into());
    }
    let Some(ref expected_hash) = state.guardian_token_hash else {
        return Err(
            "liberação recusada: hash do token do responsável ausente no estado salvo (fail-closed)"
                .into(),
        );
    };
    if !verify_guardian_token(token, expected_hash) {
        return Err("liberação recusada: token do responsável inválido".into());
    }
    Ok(())
}

pub fn execute_contract_release(
    sys: &dyn WinAdminSystem,
    raw_user: &str,
    authorization: &ContractAuthorization,
) -> Result<ContractReleasePlan, String> {
    let user = validate_windows_username(raw_user)?;
    let store_dir = sys.store_dir();
    let (state_path, mut state) = read_user_contract_state(sys, &store_dir, &user)?
        .ok_or_else(|| format!("nenhum contrato ativo para {user}"))?;
    let mode = parse_contract_mode(&state.mode)
        .ok_or_else(|| format!("modo de contrato inválido no estado salvo: {}", state.mode))?;
    let now = sys.trusted_now_secs(&state.user);

    match (mode, authorization) {
        (_, ContractAuthorization::None) => {
            return Err("liberação recusada: autorização ausente".into());
        }
        (ContractMode::Parental, ContractAuthorization::Guardian(token)) => {
            check_parental_release_lockout(&state, now)?;
            if token.trim().is_empty() {
                return Err("liberação recusada: token do responsável vazio".into());
            }
            let Some(ref expected_hash) = state.guardian_token_hash else {
                return Err(
                    "liberação recusada: hash do token do responsável ausente no estado salvo (fail-closed)"
                        .into(),
                );
            };
            if !verify_guardian_token(token, expected_hash) {
                state.failed_release_attempts = state.failed_release_attempts.saturating_add(1);
                if state.failed_release_attempts >= PARENTAL_MAX_FREE_ATTEMPTS {
                    let backoff = compute_parental_backoff_secs(state.failed_release_attempts);
                    state.release_locked_until_utc = Some(now + backoff);
                    write_state(sys, &state_path, &state)?;
                    crate::vault::log_tamper_to(
                        &contract_tamper_log_path(&store_dir),
                        now,
                        "parental_release_rate_limit",
                        &format!(
                            "user={} attempts={} cooldown_secs={}",
                            state.user, state.failed_release_attempts, backoff
                        ),
                    );
                    return Err(format!(
                        "liberação recusada: token do responsável inválido; aguarde {backoff}s"
                    ));
                }
                write_state(sys, &state_path, &state)?;
                return Err("liberação recusada: token do responsável inválido".into());
            }
        }
        (ContractMode::Parental, _) => {
            return Err(
                "liberação recusada: no modo parental exige autorização do responsável".into(),
            );
        }
        (ContractMode::SelfControl, ContractAuthorization::Expired) => {
            if !state.until_utc.is_some_and(|u| now >= u) {
                return Err("liberação recusada: prazo do contrato ainda não expirou".into());
            }
        }
        (ContractMode::SelfControl, ContractAuthorization::AntiCheatDisabled) => {
            if let Some(until) = state.until_utc {
                if now < until {
                    return Err("liberação recusada: Modo Nuke ainda está ativo".into());
                }
            }
            match sys.is_anti_cheat_active(&state.user, now) {
                Some(false) => {}
                Some(true) => return Err("liberação recusada: Anti-Burla ainda está ativo".into()),
                None => {
                    return Err(
                        "liberação recusada: estado do Anti-Burla ilegível (fail-closed)".into(),
                    )
                }
            }
        }
        (ContractMode::SelfControl, ContractAuthorization::Guardian(_)) => {
            return Err("liberação recusada: autorização inválida para autocontrole".into());
        }
    }

    let ends_system_wide =
        mode == ContractMode::SelfControl && !any_self_control_active(sys, &store_dir, Some(&state.user))?;
    let saved_system = if ends_system_wide {
        read_saved_system_accounts(sys, &store_dir)?
    } else {
        Vec::new()
    };
    let unlock_root = ends_system_wide
        && (read_trusted(sys, &builtin_admin_state_path(&store_dir))?.is_some() || read_trusted(sys, &uac_state_path(&store_dir))?.is_some());

    let mut files_to_remove = vec![state_path.clone()];
    for (p, _) in &saved_system {
        files_to_remove.push(p.clone());
    }
    if ends_system_wide {
        if read_trusted(sys, &builtin_admin_state_path(&store_dir))?.is_some() {
            files_to_remove.push(builtin_admin_state_path(&store_dir));
        }
        if read_trusted(sys, &uac_state_path(&store_dir))?.is_some() {
            files_to_remove.push(uac_state_path(&store_dir));
        }
    }

    perform_user_restore(sys, &store_dir, &state_path, &state)?;
    if !any_self_control_active(sys, &store_dir, None)? {
        let _ = std::fs::remove_file(pending_logoff_path(&store_dir));
    }
    ensure_at_least_one_admin_remains(sys)?;

    let restore_groups = if state.was_admin_member {
        vec!["Administrators".to_string()]
    } else {
        Vec::new()
    };
    let restore_system_groups = saved_system
        .into_iter()
        .map(|(_, sa)| (sa.key, sa.member_names))
        .collect();

    Ok(ContractReleasePlan {
        user: state.user,
        mode,
        restore_groups,
        restore_system_groups,
        unlock_root,
        files_to_remove,
        guard_commands: Vec::new(),
    })
}

/// Immediately releases any `SELF_CONTROL` contracts when Anti-Burla is confirmed OFF.
/// Leaves `PARENTAL` contracts and active/unexpired `NUKE` or unreadable AB states untouched.
pub(crate) fn release_self_control_contracts_on_ab_off(
    sys: &dyn WinAdminSystem,
) -> Result<(), String> {
    let store_dir = sys.store_dir();
    let states = read_all_contract_states(sys, &store_dir)?;
    for (path, state) in states {
        if parse_contract_mode(&state.mode) != Some(ContractMode::SelfControl) {
            continue;
        }
        let now = sys.trusted_now_secs(&state.user);
        if state.until_utc.is_some_and(|u| now < u) {
            continue;
        }
        if sys.is_anti_cheat_active(&state.user, now) == Some(false) {
            perform_user_restore(sys, &store_dir, &path, &state)?;
        }
    }
    Ok(())
}

/// Periodic / boot-recovery reconciliation:
/// - Restores expired `SELF_CONTROL` contracts (or inactive-anticheat Challenge contracts after grace window).
/// - Re-enforces active contracts (removing re-added admins, re-disabling built-in Administrator, resetting UAC=0).
/// - Completes any interrupted system-wide restoration idempotently if no `SELF_CONTROL` contract remains.
pub fn execute_contract_tick(sys: &dyn WinAdminSystem) -> Result<(), String> {
    let store_dir = sys.store_dir();
    // Also closes the folders left open by earlier versions. If it fails, each file is still judged by its owner.
    for dir in [contract_dir(&store_dir), contract_users_dir(&store_dir), contract_system_dir(&store_dir)] {
        let _ = secure_state_dir(sys, &dir, false);
    }
    let states = read_all_contract_states(sys, &store_dir)?;

    for (path, state) in states {
        let now = sys.trusted_now_secs(&state.user);
        let mode = parse_contract_mode(&state.mode);
        if mode == Some(ContractMode::SelfControl) {
            if state.until_utc.is_some_and(|u| now >= u) {
                perform_user_restore(sys, &store_dir, &path, &state)?;
                continue;
            }
            if state.until_utc.is_none()
                && (now - state.applied_at_utc) >= CONTRACT_CHALLENGE_GRACE_SECS
                && sys.is_anti_cheat_active(&state.user, now) == Some(false)
            {
                perform_user_restore(sys, &store_dir, &path, &state)?;
                continue;
            }
        }

        // Re-enforce removal of this user from Administrators while contract is active.
        let members = sys.list_administrators_members()?;
        let matches = matching_admin_members(&members, &state.user);
        ensure_members_in_users(sys, &matches)?;
        for m in matches {
            sys.remove_from_administrators(&m)?;
        }
    }

    if any_self_control_active(sys, &store_dir, None)? {
        let _ = enforce_system_wide(sys, &store_dir, None)?;
    } else {
        restore_system_wide(sys, &store_dir)?;
    }

    Ok(())
}

fn read_pending_logoff(sys: &dyn WinAdminSystem, store_dir: &Path) -> Option<PendingLogoff> {
    serde_json::from_str(&read_trusted(sys, &pending_logoff_path(store_dir)).ok()??).ok()
}

fn read_pending_logoff_remaining(sys: &dyn WinAdminSystem, store_dir: &Path, now_utc: i64) -> Option<i64> {
    Some((read_pending_logoff(sys, store_dir)?.logoff_at_utc - now_utc).max(0))
}

/// Processes any scheduled 60-second contract activation logoffs.
/// Returns `Some(remaining_seconds)` if a logoff was pending (`Some(0)` once executed).
pub fn process_pending_logoffs(sys: &dyn WinAdminSystem) -> Result<Option<i64>, String> {
    let store_dir = sys.store_dir();
    let path = pending_logoff_path(&store_dir);
    let Some(text) = read_trusted(sys, &path)? else {
        return Ok(None);
    };
    let pending: PendingLogoff = serde_json::from_str(&text)
        .map_err(|e| format!("pending_logoff inválido: {e}"))?;

    let now = sys.trusted_now_secs("");
    if now < pending.logoff_at_utc {
        return Ok(Some(pending.logoff_at_utc - now));
    }

    let current_sessions = sys.list_sessions()?;
    for target in &pending.sessions {
        // Disconnected ("switch user") counts too: it still holds the old admin token.
        let still_same_session = current_sessions.iter().any(|cur| {
            cur.session_id == target.session_id
                && accounts_match(&cur.username, &target.username)
                && (target.logon_time == 0 || cur.logon_time == target.logon_time)
        });
        if still_same_session {
            sys.logoff_session(target.session_id)?;
        }
    }

    std::fs::remove_file(&path)
        .map_err(|e| format!("falha ao limpar {}: {e}", path.display()))?;
    Ok(Some(0))
}

// ---------------------------------------------------------------------------
// Store Extensions (`ExtensionInstallForcelist` for Chrome & Edge)

pub fn format_store_forcelist_value(extension_id: &str, update_url: &str) -> String {
    format!("{};{}", extension_id.trim(), update_url.trim())
}

fn apply_forcelist_entry(
    sys: &dyn WinAdminSystem,
    subkey: &str,
    ext_id: &str,
    update_url: &str,
) -> Result<(), String> {
    let target_value = format_store_forcelist_value(ext_id, update_url);
    let entries = sys.reg_list_sz_values(subkey)?;
    let mut max_index: u32 = 0;

    for (name, val) in &entries {
        if let Ok(idx) = name.trim().parse::<u32>() {
            if idx > max_index {
                max_index = idx;
            }
        }
        let val_id = val.split(';').next().unwrap_or("").trim();
        if val_id.eq_ignore_ascii_case(ext_id) {
            if val.trim() == target_value {
                return Ok(());
            }
            return sys.reg_set_sz(subkey, name, &target_value);
        }
    }

    let next_name = (max_index + 1).to_string();
    sys.reg_set_sz(subkey, &next_name, &target_value)
}

fn remove_forcelist_entry(
    sys: &dyn WinAdminSystem,
    subkey: &str,
    ext_id: &str,
) -> Result<(), String> {
    let entries = sys.reg_list_sz_values(subkey)?;
    if entries.is_empty() {
        return Ok(());
    }

    let mut remaining: Vec<String> = Vec::new();
    let mut all_names: Vec<String> = Vec::new();
    let mut found_ours = false;

    let mut sorted = entries;
    sorted.sort_by_key(|(name, _)| name.trim().parse::<u32>().unwrap_or(u32::MAX));

    for (name, val) in sorted {
        all_names.push(name);
        let val_id = val.split(';').next().unwrap_or("").trim();
        if val_id.eq_ignore_ascii_case(ext_id) {
            found_ours = true;
        } else {
            remaining.push(val);
        }
    }

    if !found_ours {
        return Ok(());
    }

    for name in &all_names {
        sys.reg_delete_value(subkey, name)?;
    }
    for (idx, val) in remaining.into_iter().enumerate() {
        sys.reg_set_sz(subkey, &(idx + 1).to_string(), &val)?;
    }
    Ok(())
}

fn has_forcelist_entry(sys: &dyn WinAdminSystem, subkey: &str, ext_id: &str) -> bool {
    let Ok(entries) = sys.reg_list_sz_values(subkey) else {
        return false;
    };
    entries.iter().any(|(_, val)| {
        val.split(';')
            .next()
            .is_some_and(|id| id.trim().eq_ignore_ascii_case(ext_id))
    })
}

pub fn store_extensions_status(sys: &dyn WinAdminSystem) -> (bool, bool) {
    (
        has_forcelist_entry(sys, CHROME_FORCELIST_SUBKEY, CHROME_STORE_EXTENSION_ID),
        has_forcelist_entry(sys, EDGE_FORCELIST_SUBKEY, EDGE_STORE_EXTENSION_ID),
    )
}

/// W-STORE-FORCELIST (decisão do usuário 03/12 e 18/12): a extensão não está nas lojas; a nossa entrada de loja tomava o ID e a
/// cópia sem pacote não carregava. Apaga só a NOSSA entrada (Chrome e Edge); terceiros ficam; chave ausente = nada a fazer.
pub fn cleanup_store_forcelist(sys: &dyn WinAdminSystem) -> Result<(), String> {
    execute_apply_store_extensions(sys, true, true, true).map(|_| ())
}

pub fn execute_apply_store_extensions(
    sys: &dyn WinAdminSystem,
    chrome: bool,
    edge: bool,
    remove: bool,
) -> Result<StoreExtensionsOutcome, String> {
    if remove {
        if chrome {
            remove_forcelist_entry(sys, CHROME_FORCELIST_SUBKEY, CHROME_STORE_EXTENSION_ID)?;
        }
        if edge {
            remove_forcelist_entry(sys, EDGE_FORCELIST_SUBKEY, EDGE_STORE_EXTENSION_ID)?;
        }
        let (c_st, e_st) = store_extensions_status(sys);
        return Ok(StoreExtensionsOutcome {
            chrome_applied: c_st,
            edge_applied: e_st,
            message: "ExtensionInstallForcelist removida das políticas do registro".into(),
        });
    }

    if chrome {
        apply_forcelist_entry(
            sys,
            CHROME_FORCELIST_SUBKEY,
            CHROME_STORE_EXTENSION_ID,
            CHROME_STORE_UPDATE_URL,
        )?;
    }
    if edge {
        apply_forcelist_entry(
            sys,
            EDGE_FORCELIST_SUBKEY,
            EDGE_STORE_EXTENSION_ID,
            EDGE_STORE_UPDATE_URL,
        )?;
    }
    let (c_st, e_st) = store_extensions_status(sys);
    Ok(StoreExtensionsOutcome {
        chrome_applied: c_st,
        edge_applied: e_st,
        message: "ExtensionInstallForcelist aplicada para Chrome/Edge".into(),
    })
}

// ---------------------------------------------------------------------------
// Service-mediated maintenance / signed update execution

pub fn execute_run_update(
    sys: &dyn WinAdminSystem,
    installer_path: &str,
    manifest_json: &str,
    signature_b64: &str,
) -> Result<String, String> {
    execute_run_update_with_verifier(
        sys,
        installer_path,
        manifest_json,
        signature_b64,
        crate::sync::versions::local_app_version(),
        |json_bytes, sig| verify_release_manifest(json_bytes.to_vec(), sig.to_string()),
    )
}

fn execute_run_update_with_verifier<V>(
    sys: &dyn WinAdminSystem,
    installer_path: &str,
    manifest_json: &str,
    signature_b64: &str,
    installed: &str,
    verify: V,
) -> Result<String, String>
where
    V: FnOnce(&[u8], &str) -> Result<crate::api::updater::ReleaseManifestDto, String>,
{
    let manifest = verify(manifest_json.as_bytes(), signature_b64)?;
    // UPD-5: an older signed package must not replace the installed one. Unreadable on either side = refuse.
    let parse = |v: &str| crate::sync::versions::parse_version(v, true);
    if !matches!((parse(&manifest.version), parse(installed)), (Some(new), Some(cur)) if new > cur) {
        return Err(format!(
            "atualização recusada: a versão {} não é mais nova que a instalada ({installed})",
            manifest.version
        ));
    }
    let asset = manifest
        .assets
        .iter()
        .find(|a| a.platform == "windows-x64")
        .ok_or_else(|| "Manifesto de atualização sem asset windows-x64".to_string())?;

    if !asset.name.starts_with("Chronos-Setup-") || !asset.name.ends_with(".exe") {
        return Err(format!("Nome de instalador inválido no manifesto: {}", asset.name));
    }

    let src = Path::new(installer_path.trim());
    if !src.is_file() {
        return Err(format!("Instalador não encontrado: {}", src.display()));
    }
    let src_name = src
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    if src_name != asset.name {
        return Err(format!(
            "Nome do instalador ({src_name}) não confere com o manifesto ({})",
            asset.name
        ));
    }

    let actual_sha = sha256_file(src.to_string_lossy().into_owned())?.to_ascii_lowercase();
    if actual_sha != asset.sha256.to_ascii_lowercase() {
        return Err("Hash SHA-256 do instalador não confere com o manifesto assinado".into());
    }

    // Stage into %ProgramData%\Chronos\update\ before spawning so the user cannot swap the binary (TOCTOU).
    let update_dir = sys.store_dir().join("update");
    // Always a new folder, closed to SYSTEM/admins: the Setup runs as SYSTEM and loads DLLs from its own folder, and
    // users can create files under %ProgramData%.
    match std::fs::remove_dir_all(&update_dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            return Err(format!("falha ao limpar diretório de atualização: {e}"));
        }
        _ => {}
    }
    std::fs::create_dir_all(sys.store_dir())
        .and_then(|()| sys.create_system_dir(&update_dir))
        .map_err(|e| format!("falha ao criar diretório de atualização: {e}"))?;
    sys.secure_system_path(&update_dir)?;
    // Checked only once closed: whatever is here was planted, and Windows loads DLLs lying next to the Setup.
    let mut left = std::fs::read_dir(&update_dir).map_err(|e| format!("falha ao ler diretório de atualização: {e}"))?;
    if left.next().is_some() {
        return Err("atualização recusada: arquivo estranho na pasta de atualização".into());
    }
    let staged = update_dir.join(&asset.name);
    let tmp = update_dir.join(format!(".{}.tmp", asset.name));
    std::fs::copy(src, &tmp).map_err(|e| format!("falha ao copiar instalador: {e}"))?;
    std::fs::rename(&tmp, &staged).map_err(|e| format!("falha ao preparar instalador: {e}"))?;

    let staged_sha = sha256_file(staged.to_string_lossy().into_owned())?.to_ascii_lowercase();
    if staged_sha != asset.sha256.to_ascii_lowercase() {
        let _ = std::fs::remove_file(&staged);
        return Err("Hash SHA-256 do instalador preparado divergiu".into());
    }

    sys.spawn_verified_installer(&staged, SILENT_UPDATE_ARGS)?;
    Ok(format!(
        "Atualização v{} iniciada pelo serviço ({})",
        manifest.version, asset.name
    ))
}

// ---------------------------------------------------------------------------
// Platform `AdminContract` implementation for Windows

pub struct WindowsAdminContract {
    system_override: Option<Arc<dyn WinAdminSystem>>,
}

#[cfg(target_os = "windows")]
pub static WIN_ADMIN_CONTRACT: WindowsAdminContract = WindowsAdminContract::system();

impl WindowsAdminContract {
    pub const fn system() -> Self {
        Self {
            system_override: None,
        }
    }

    pub fn with_system(sys: Arc<dyn WinAdminSystem>) -> Self {
        Self {
            system_override: Some(sys),
        }
    }

    fn sys(&self) -> Result<&dyn WinAdminSystem, String> {
        if let Some(ref s) = self.system_override {
            return Ok(s.as_ref());
        }
        #[cfg(target_os = "windows")]
        {
            Ok(&RealWinAdminSystem)
        }
        #[cfg(not(target_os = "windows"))]
        {
            Err(crate::platform::UNSUPPORTED_MSG.to_string())
        }
    }
}

impl AdminContract for WindowsAdminContract {
    fn is_supported(&self) -> bool {
        self.system_override.is_some() || cfg!(target_os = "windows")
    }

    fn apply(&self, until: Option<i64>, mode: ContractMode) -> Result<ContractArtifacts, String> {
        let sys = self.sys()?;
        let user = resolve_contract_user(sys, None)?;
        let store_dir = sys.store_dir();
        let now = sys.trusted_now_secs(&user);
        let clean_until = until.filter(|&u| u > 0);

        if let Some(u) = clean_until {
            if u <= now {
                return Err("prazo do contrato já expirou".into());
            }
        }
        if mode == ContractMode::Parental && !has_other_admin_account(sys, &user)? {
            return Err("nenhuma outra conta de administrador para modo parental".into());
        }

        let members = sys.list_administrators_members()?;
        let current_matches = matching_admin_members(&members, &user);
        let original_members = match read_user_contract_state(sys, &store_dir, &user)? {
            Some((_, st)) => st.original_member_names,
            None => current_matches,
        };
        let was_admin = !original_members.is_empty();
        let system_groups = match mode {
            ContractMode::SelfControl => collect_other_human_admin_targets(sys, &store_dir, &user)?,
            ContractMode::Parental => Vec::new(),
        };

        let preview_state = WinContractState {
            user: user.clone(),
            mode: mode.as_str().to_string(),
            until_utc: clean_until,
            applied_at_utc: now,
            was_admin_member: was_admin,
            original_member_names: original_members,
            added_to_users_members: Vec::new(),
            guardian_token_hash: None,
            failed_release_attempts: 0,
            release_locked_until_utc: None,
        };
        let saved_state_path = user_state_path(&store_dir, &user);
        let saved_state_content =
            serde_json::to_string_pretty(&preview_state).unwrap_or_default();

        let original_groups = if was_admin {
            vec!["Administrators".to_string()]
        } else {
            Vec::new()
        };
        let until_raw = clean_until.unwrap_or(0);
        let guard_commands = vec![GuardCommand {
            program: super::guard::GUARD_BINARY_FILENAME.to_string(),
            args: vec![
                "contract-apply".to_string(),
                user.clone(),
                mode.as_str().to_string(),
                until_raw.to_string(),
            ],
        }];

        Ok(ContractArtifacts {
            user,
            mode,
            until_utc: clean_until,
            sudoers_path: PathBuf::new(),
            sudoers_content: String::new(),
            polkit_rules_path: PathBuf::new(),
            polkit_rules_content: String::new(),
            saved_state_path,
            saved_state_content,
            original_groups,
            system_groups,
            lock_root: mode == ContractMode::SelfControl,
            guard_commands,
        })
    }

    fn status(&self) -> Result<ContractStatus, String> {
        let sys = self.sys()?;
        let user = resolve_contract_user(sys, None)?;
        let (status, _) = execute_contract_status(sys, &user)?;
        Ok(status)
    }

    fn release(&self, authorization: &ContractAuthorization) -> Result<ContractReleasePlan, String> {
        let sys = self.sys()?;
        let user = resolve_contract_user(sys, None)?;
        let store_dir = sys.store_dir();
        let (state_path, state) = read_user_contract_state(sys, &store_dir, &user)?
            .ok_or_else(|| format!("nenhum contrato ativo para {user}"))?;
        let mode = parse_contract_mode(&state.mode)
            .ok_or_else(|| format!("modo inválido: {}", state.mode))?;
        let now = sys.trusted_now_secs(&state.user);

        let auth_arg = match (mode, authorization) {
            (_, ContractAuthorization::None) => {
                return Err("liberação recusada: autorização ausente".into());
            }
            (ContractMode::Parental, ContractAuthorization::Guardian(tok)) => {
                check_parental_token_stateless(&state, tok, now)?;
                format!("guardian:{}", tok.trim())
            }
            (ContractMode::Parental, _) => {
                return Err(
                    "liberação recusada: no modo parental exige autorização do responsável".into(),
                );
            }
            (ContractMode::SelfControl, ContractAuthorization::Expired) => {
                if !state.until_utc.is_some_and(|u| now >= u) {
                    return Err("liberação recusada: prazo do contrato ainda não expirou".into());
                }
                "expired".to_string()
            }
            (ContractMode::SelfControl, ContractAuthorization::AntiCheatDisabled) => {
                if let Some(until) = state.until_utc {
                    if now < until {
                        return Err("liberação recusada: Modo Nuke ainda está ativo".into());
                    }
                }
                if sys.is_anti_cheat_active(&state.user, now) != Some(false) {
                    return Err("liberação recusada: Anti-Burla ainda está ativo".into());
                }
                "anti-cheat".to_string()
            }
            (ContractMode::SelfControl, ContractAuthorization::Guardian(_)) => {
                return Err("liberação recusada: autorização inválida para autocontrole".into());
            }
        };

        let ends_system_wide =
            mode == ContractMode::SelfControl && !any_self_control_active(sys, &store_dir, Some(&state.user))?;
        let saved_sys = if ends_system_wide {
            read_saved_system_accounts(sys, &store_dir)?
        } else {
            Vec::new()
        };
        let unlock_root = ends_system_wide
            && (read_trusted(sys, &builtin_admin_state_path(&store_dir))?.is_some()
                || read_trusted(sys, &uac_state_path(&store_dir))?.is_some());
        let mut files_to_remove = vec![state_path];
        for (p, _) in &saved_sys {
            files_to_remove.push(p.clone());
        }
        if ends_system_wide {
            if read_trusted(sys, &builtin_admin_state_path(&store_dir))?.is_some() {
                files_to_remove.push(builtin_admin_state_path(&store_dir));
            }
            if read_trusted(sys, &uac_state_path(&store_dir))?.is_some() {
                files_to_remove.push(uac_state_path(&store_dir));
            }
        }

        let restore_groups = if state.was_admin_member {
            vec!["Administrators".to_string()]
        } else {
            Vec::new()
        };
        let restore_system_groups = saved_sys
            .into_iter()
            .map(|(_, sa)| (sa.key, sa.member_names))
            .collect();

        Ok(ContractReleasePlan {
            user: state.user.clone(),
            mode,
            restore_groups,
            restore_system_groups,
            unlock_root,
            files_to_remove,
            guard_commands: vec![GuardCommand {
                program: super::guard::GUARD_BINARY_FILENAME.to_string(),
                args: vec![
                    "contract-release".to_string(),
                    state.user,
                    auth_arg,
                ],
            }],
        })
    }
}

// ---------------------------------------------------------------------------
// Real Windows implementation (`#[cfg(target_os = "windows")]`)

#[cfg(target_os = "windows")]
pub struct RealWinAdminSystem;

#[cfg(target_os = "windows")]
impl RealWinAdminSystem {
    fn to_wide_nul(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn well_known_group_name(
        sid_type: windows::Win32::Security::WELL_KNOWN_SID_TYPE,
        fallback: &str,
    ) -> String {
        use windows::core::PWSTR;
        use windows::Win32::Foundation::PSID;
        use windows::Win32::Security::{CreateWellKnownSid, LookupAccountSidW, SID_NAME_USE};

        let mut sid_buf = vec![0u8; 68];
        let mut sid_size = sid_buf.len() as u32;
        if unsafe {
            CreateWellKnownSid(
                sid_type,
                None,
                PSID(sid_buf.as_mut_ptr() as *mut core::ffi::c_void),
                &mut sid_size,
            )
        }
        .is_ok()
        {
            let mut name_buf = [0u16; 256];
            let mut name_len = name_buf.len() as u32;
            let mut dom_buf = [0u16; 256];
            let mut dom_len = dom_buf.len() as u32;
            let mut use_kind = SID_NAME_USE::default();
            if unsafe {
                LookupAccountSidW(
                    None,
                    PSID(sid_buf.as_ptr() as *mut core::ffi::c_void),
                    PWSTR(name_buf.as_mut_ptr()),
                    &mut name_len,
                    PWSTR(dom_buf.as_mut_ptr()),
                    &mut dom_len,
                    &mut use_kind,
                )
            }
            .is_ok()
                && name_len > 0
            {
                return String::from_utf16_lossy(&name_buf[..name_len as usize]);
            }
        }
        fallback.to_string()
    }

    fn administrators_group_name() -> String {
        use windows::Win32::Security::WinBuiltinAdministratorsSid;
        Self::well_known_group_name(WinBuiltinAdministratorsSid, "Administrators")
    }

    fn users_group_name() -> String {
        use windows::Win32::Security::WinBuiltinUsersSid;
        Self::well_known_group_name(WinBuiltinUsersSid, "Users")
    }

    fn list_local_group_members(group_name: &str) -> Result<Vec<String>, String> {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::ERROR_MORE_DATA;
        use windows::Win32::NetworkManagement::NetManagement::{
            NetApiBufferFree, NetLocalGroupGetMembers, LOCALGROUP_MEMBERS_INFO_2,
            MAX_PREFERRED_LENGTH, NERR_Success,
        };
        use windows::Win32::Security::SidTypeUser;

        let group_w = Self::to_wide_nul(group_name);
        let mut out = Vec::new();
        let mut resume: usize = 0;

        loop {
            let mut buf_ptr: *mut u8 = core::ptr::null_mut();
            let mut entries_read: u32 = 0;
            let mut total_entries: u32 = 0;
            let status = unsafe {
                NetLocalGroupGetMembers(
                    None,
                    PCWSTR(group_w.as_ptr()),
                    2,
                    &mut buf_ptr,
                    MAX_PREFERRED_LENGTH,
                    &mut entries_read,
                    &mut total_entries,
                    Some(&mut resume),
                )
            };
            if !buf_ptr.is_null() {
                let slice = unsafe {
                    core::slice::from_raw_parts(
                        buf_ptr as *const LOCALGROUP_MEMBERS_INFO_2,
                        entries_read as usize,
                    )
                };
                for m in slice {
                    if m.lgrmi2_sidusage == SidTypeUser {
                        if let Ok(name) = unsafe { m.lgrmi2_domainandname.to_string() } {
                            if !name.trim().is_empty() {
                                out.push(name);
                            }
                        }
                    }
                }
                unsafe {
                    let _ = NetApiBufferFree(Some(buf_ptr as *const core::ffi::c_void));
                }
            }
            if status == NERR_Success {
                break;
            }
            if status != ERROR_MORE_DATA.0 {
                return Err(format!(
                    "NetLocalGroupGetMembers({group_name}) failed with status {status}"
                ));
            }
        }
        Ok(out)
    }

    fn remove_from_local_group(group_name: &str, member: &str) -> Result<(), String> {
        use windows::core::{PCWSTR, PWSTR};
        use windows::Win32::Foundation::ERROR_MEMBER_NOT_IN_ALIAS;
        use windows::Win32::NetworkManagement::NetManagement::{
            NetLocalGroupDelMembers, LOCALGROUP_MEMBERS_INFO_3, NERR_Success,
        };

        let group_w = Self::to_wide_nul(group_name);
        let mut member_w = Self::to_wide_nul(member);
        let entry = LOCALGROUP_MEMBERS_INFO_3 {
            lgrmi3_domainandname: PWSTR(member_w.as_mut_ptr()),
        };
        let status = unsafe {
            NetLocalGroupDelMembers(
                None,
                PCWSTR(group_w.as_ptr()),
                3,
                &entry as *const LOCALGROUP_MEMBERS_INFO_3 as *const u8,
                1,
            )
        };
        if status == NERR_Success || status == ERROR_MEMBER_NOT_IN_ALIAS.0 {
            Ok(())
        } else {
            Err(format!(
                "NetLocalGroupDelMembers({group_name}, {member}) failed: {status}"
            ))
        }
    }

    fn add_to_local_group(group_name: &str, member: &str) -> Result<(), String> {
        use windows::core::{PCWSTR, PWSTR};
        use windows::Win32::Foundation::ERROR_MEMBER_IN_ALIAS;
        use windows::Win32::NetworkManagement::NetManagement::{
            NetLocalGroupAddMembers, LOCALGROUP_MEMBERS_INFO_3, NERR_Success,
        };

        let group_w = Self::to_wide_nul(group_name);
        let mut member_w = Self::to_wide_nul(member);
        let entry = LOCALGROUP_MEMBERS_INFO_3 {
            lgrmi3_domainandname: PWSTR(member_w.as_mut_ptr()),
        };
        let status = unsafe {
            NetLocalGroupAddMembers(
                None,
                PCWSTR(group_w.as_ptr()),
                3,
                &entry as *const LOCALGROUP_MEMBERS_INFO_3 as *const u8,
                1,
            )
        };
        if status == NERR_Success || status == ERROR_MEMBER_IN_ALIAS.0 {
            Ok(())
        } else {
            Err(format!(
                "NetLocalGroupAddMembers({group_name}, {member}) failed: {status}"
            ))
        }
    }

    fn builtin_admin_account_name(&self) -> Result<String, String> {
        let users = self.list_local_users()?;
        if let Some(u) = users.into_iter().find(|u| u.rid == BUILTIN_ADMIN_RID) {
            return Ok(u.username);
        }
        Ok("Administrator".to_string())
    }

    /// Makes Administrators the owner of `path`, whoever owns it now and whatever its permissions say.
    fn give_to_administrators(path: &Path) -> Result<(), String> {
        use windows::core::PWSTR;
        use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, LUID, PSID};
        use windows::Win32::Security::Authorization::{SetNamedSecurityInfoW, SE_FILE_OBJECT};
        use windows::Win32::Security::{
            AdjustTokenPrivileges, CreateWellKnownSid, LookupPrivilegeValueW, WinBuiltinAdministratorsSid,
            LUID_AND_ATTRIBUTES, OWNER_SECURITY_INFORMATION, SE_PRIVILEGE_ENABLED,
            SE_TAKE_OWNERSHIP_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

        // LocalSystem has the privilege, but switched off. Without it the call below still works on our own files.
        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token).is_ok() {
                let mut luid = LUID::default();
                if LookupPrivilegeValueW(None, SE_TAKE_OWNERSHIP_NAME, &mut luid).is_ok() {
                    let wanted = TOKEN_PRIVILEGES {
                        PrivilegeCount: 1,
                        Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: SE_PRIVILEGE_ENABLED }],
                    };
                    let _ = AdjustTokenPrivileges(token, false, Some(&wanted), 0, None, None);
                }
                let _ = CloseHandle(token);
            }
        }

        let mut sid = [0u32; 17]; // SECURITY_MAX_SID_SIZE (68 bytes), aligned
        let mut len = core::mem::size_of_val(&sid) as u32;
        let psid = PSID(sid.as_mut_ptr() as _);
        unsafe { CreateWellKnownSid(WinBuiltinAdministratorsSid, None, psid, &mut len) }
            .map_err(|e| format!("CreateWellKnownSid failed: {e}"))?;
        let mut path_w = Self::to_wide_nul(&path.to_string_lossy());
        let rc = unsafe {
            SetNamedSecurityInfoW(
                PWSTR(path_w.as_mut_ptr()),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION,
                psid,
                None,
                None,
                None,
            )
        };
        if rc != ERROR_SUCCESS {
            return Err(format!("SetNamedSecurityInfoW(owner, {}) failed: {rc:?}", path.display()));
        }
        Ok(())
    }

    pub(crate) fn apply_file_acl_sddl(path: &Path, sddl: &str) -> Result<(), String> {
        use windows::core::{PCWSTR, PWSTR};
        use windows::Win32::Foundation::{LocalFree, BOOL, ERROR_SUCCESS, HLOCAL};
        use windows::Win32::Security::Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, SetNamedSecurityInfoW,
            SDDL_REVISION_1, SE_FILE_OBJECT,
        };
        use windows::Win32::Security::{
            GetSecurityDescriptorDacl, ACL, DACL_SECURITY_INFORMATION,
            PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
        };

        let sddl_w = Self::to_wide_nul(sddl);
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

        struct SdGuard(PSECURITY_DESCRIPTOR);
        impl Drop for SdGuard {
            fn drop(&mut self) {
                if !self.0 .0.is_null() {
                    unsafe {
                        let _ = LocalFree(HLOCAL(self.0 .0));
                    }
                }
            }
        }
        let _sd_guard = SdGuard(sd);

        let mut dacl_present = BOOL(0);
        let mut dacl_defaulted = BOOL(0);
        let mut p_dacl: *mut ACL = core::ptr::null_mut();
        unsafe {
            GetSecurityDescriptorDacl(sd, &mut dacl_present, &mut p_dacl, &mut dacl_defaulted)
        }
        .map_err(|e| format!("GetSecurityDescriptorDacl failed: {e}"))?;

        let mut path_w = Self::to_wide_nul(&path.to_string_lossy());
        let rc = unsafe {
            SetNamedSecurityInfoW(
                PWSTR(path_w.as_mut_ptr()),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                None,
                None,
                Some(p_dacl),
                None,
            )
        };
        if rc != ERROR_SUCCESS {
            return Err(format!(
                "SetNamedSecurityInfoW({}) failed: {rc:?}",
                path.display()
            ));
        }
        Ok(())
    }
}

pub(crate) fn resolve_win_contract_trusted_now_at(store_dir: &Path, wall_secs: i64) -> i64 {
    wall_secs + crate::trusted_time::read_windows_clock_offset_from(store_dir, false)
}

pub(crate) fn resolve_win_contract_anti_cheat_active(
    store_dir: &Path,
    now_utc: i64,
) -> Option<bool> {
    use super::guard::{
        candidate_db_paths_from_store, read_persisted_ab_state, read_store_db_anti_cheat_at,
        resolve_uninstall_anti_cheat_state, AntiCheatUninstallState, DbAntiCheatReading,
        AB_STATE_FILE_NAME,
    };

    let candidate_dbs = candidate_db_paths_from_store(store_dir);
    let reading = read_store_db_anti_cheat_at(store_dir, &candidate_dbs, now_utc);
    let ab_path = store_dir.join(AB_STATE_FILE_NAME);
    let cached = read_persisted_ab_state(store_dir);

    // Fail-closed if ab_state.json exists on disk but is corrupt/unreadable.
    if ab_path.exists() && cached.is_none() {
        return match reading {
            DbAntiCheatReading::Active { .. } => Some(true),
            _ => None,
        };
    }

    match resolve_uninstall_anti_cheat_state(&reading, cached.as_ref(), now_utc) {
        AntiCheatUninstallState::Active { .. } => Some(true),
        AntiCheatUninstallState::Unreadable { .. } => None,
        AntiCheatUninstallState::Inactive => {
            if cached.is_none() && matches!(reading, DbAntiCheatReading::NoDatabase) {
                None
            } else {
                Some(false)
            }
        }
    }
}

#[cfg(target_os = "windows")]
impl WinAdminSystem for RealWinAdminSystem {
    fn store_dir(&self) -> PathBuf {
        super::guard::windows_program_data_dir()
    }

    fn current_user(&self) -> String {
        if let Ok(u) = std::env::var("USERNAME") {
            if !u.trim().is_empty() {
                return u.trim().to_string();
            }
        }
        crate::vault::current_user()
    }

    fn active_console_session_user(&self) -> Option<String> {
        use windows::core::PWSTR;
        use windows::Win32::System::RemoteDesktop::{
            WTSFreeMemory, WTSGetActiveConsoleSessionId, WTSQuerySessionInformationW,
            WTSUserName, WTS_CURRENT_SERVER_HANDLE,
        };

        let session_id = unsafe { WTSGetActiveConsoleSessionId() };
        if session_id == 0 || session_id == u32::MAX {
            return None;
        }
        let mut user_ptr = PWSTR::null();
        let mut user_bytes = 0u32;
        let ok = unsafe {
            WTSQuerySessionInformationW(
                WTS_CURRENT_SERVER_HANDLE,
                session_id,
                WTSUserName,
                &mut user_ptr,
                &mut user_bytes,
            )
        }
        .is_ok();
        if !ok || user_ptr.is_null() {
            return None;
        }
        let username = unsafe { user_ptr.to_string() }.unwrap_or_default();
        unsafe { WTSFreeMemory(user_ptr.0 as *mut core::ffi::c_void) };
        let trimmed = username.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    }

    fn trusted_now_secs(&self, _target_user: &str) -> i64 {
        resolve_win_contract_trusted_now_at(
            &self.store_dir(),
            crate::trusted_time::system_now_secs(),
        )
    }

    fn is_anti_cheat_active(&self, _target_user: &str, now_utc: i64) -> Option<bool> {
        resolve_win_contract_anti_cheat_active(&self.store_dir(), now_utc)
    }

    fn list_local_users(&self) -> Result<Vec<WinLocalUser>, String> {
        use windows::Win32::Foundation::ERROR_MORE_DATA;
        use windows::Win32::NetworkManagement::NetManagement::{
            NetApiBufferFree, NetUserEnum, FILTER_NORMAL_ACCOUNT, MAX_PREFERRED_LENGTH,
            NERR_Success, UF_ACCOUNTDISABLE, USER_INFO_20,
        };

        let mut out = Vec::new();
        let mut resume_handle: u32 = 0;

        loop {
            let mut buf_ptr: *mut u8 = core::ptr::null_mut();
            let mut entries_read: u32 = 0;
            let mut total_entries: u32 = 0;
            let status = unsafe {
                NetUserEnum(
                    None,
                    20,
                    FILTER_NORMAL_ACCOUNT,
                    &mut buf_ptr,
                    MAX_PREFERRED_LENGTH,
                    &mut entries_read,
                    &mut total_entries,
                    Some(&mut resume_handle),
                )
            };
            if !buf_ptr.is_null() {
                let slice = unsafe {
                    core::slice::from_raw_parts(buf_ptr as *const USER_INFO_20, entries_read as usize)
                };
                for info in slice {
                    let username = unsafe { info.usri20_name.to_string() }.unwrap_or_default();
                    if !username.is_empty() {
                        out.push(WinLocalUser {
                            username,
                            rid: info.usri20_user_id,
                            disabled: (info.usri20_flags.0 & UF_ACCOUNTDISABLE.0) != 0,
                            sid: None,
                        });
                    }
                }
                unsafe {
                    let _ = NetApiBufferFree(Some(buf_ptr as *const core::ffi::c_void));
                }
            }
            if status == NERR_Success {
                break;
            }
            if status != ERROR_MORE_DATA.0 {
                return Err(format!("NetUserEnum failed with status {status}"));
            }
        }
        Ok(out)
    }

    fn list_administrators_members(&self) -> Result<Vec<String>, String> {
        Self::list_local_group_members(&Self::administrators_group_name())
    }

    fn remove_from_administrators(&self, member: &str) -> Result<(), String> {
        Self::remove_from_local_group(&Self::administrators_group_name(), member)
    }

    fn add_to_administrators(&self, member: &str) -> Result<(), String> {
        Self::add_to_local_group(&Self::administrators_group_name(), member)
    }

    fn list_users_members(&self) -> Result<Vec<String>, String> {
        Self::list_local_group_members(&Self::users_group_name())
    }

    fn add_to_users(&self, member: &str) -> Result<(), String> {
        Self::add_to_local_group(&Self::users_group_name(), member)
    }

    fn remove_from_users(&self, member: &str) -> Result<(), String> {
        Self::remove_from_local_group(&Self::users_group_name(), member)
    }

    fn is_builtin_admin_disabled(&self) -> Result<bool, String> {
        let users = self.list_local_users()?;
        Ok(users
            .into_iter()
            .find(|u| u.rid == BUILTIN_ADMIN_RID)
            .map(|u| u.disabled)
            .unwrap_or(true))
    }

    fn set_builtin_admin_disabled(&self, disabled: bool) -> Result<(), String> {
        use windows::core::PCWSTR;
        use windows::Win32::NetworkManagement::NetManagement::{
            NetApiBufferFree, NetUserGetInfo, NetUserSetInfo, NERR_Success, UF_ACCOUNTDISABLE,
            USER_ACCOUNT_FLAGS, USER_INFO_1, USER_INFO_1008,
        };

        let name = self.builtin_admin_account_name()?;
        let name_w = Self::to_wide_nul(&name);
        let mut buf_ptr: *mut u8 = core::ptr::null_mut();
        let get_status =
            unsafe { NetUserGetInfo(None, PCWSTR(name_w.as_ptr()), 1, &mut buf_ptr) };
        if get_status != NERR_Success || buf_ptr.is_null() {
            return Err(format!("NetUserGetInfo({name}) failed: {get_status}"));
        }
        let current_flags = unsafe { (*(buf_ptr as *const USER_INFO_1)).usri1_flags.0 };
        unsafe {
            let _ = NetApiBufferFree(Some(buf_ptr as *const core::ffi::c_void));
        }

        let next_flags = if disabled {
            current_flags | UF_ACCOUNTDISABLE.0
        } else {
            current_flags & !UF_ACCOUNTDISABLE.0
        };
        let info = USER_INFO_1008 {
            usri1008_flags: USER_ACCOUNT_FLAGS(next_flags),
        };
        let set_status = unsafe {
            NetUserSetInfo(
                None,
                PCWSTR(name_w.as_ptr()),
                1008,
                &info as *const USER_INFO_1008 as *const u8,
                None,
            )
        };
        if set_status == NERR_Success {
            Ok(())
        } else {
            Err(format!("NetUserSetInfo({name}) failed: {set_status}"))
        }
    }

    fn reg_get_dword(&self, subkey: &str, value_name: &str) -> Result<Option<u32>, String> {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
        use windows::Win32::System::Registry::{
            RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
            REG_DWORD, REG_VALUE_TYPE,
        };

        let subkey_w = Self::to_wide_nul(subkey);
        let val_w = Self::to_wide_nul(value_name);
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
        let mut data: u32 = 0;
        let mut data_size: u32 = core::mem::size_of::<u32>() as u32;
        let qrc = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(val_w.as_ptr()),
                None,
                Some(&mut val_type),
                Some(&mut data as *mut u32 as *mut u8),
                Some(&mut data_size),
            )
        };
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        if qrc == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if qrc != ERROR_SUCCESS {
            return Err(format!("RegQueryValueExW({value_name}) failed: {qrc:?}"));
        }
        if val_type != REG_DWORD {
            return Ok(None);
        }
        Ok(Some(data))
    }

    fn reg_set_dword(&self, subkey: &str, value_name: &str, value: u32) -> Result<(), String> {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::ERROR_SUCCESS;
        use windows::Win32::System::Registry::{
            RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_WRITE,
            REG_DWORD, REG_OPTION_NON_VOLATILE,
        };

        let subkey_w = Self::to_wide_nul(subkey);
        let val_w = Self::to_wide_nul(value_name);
        let mut hkey = HKEY::default();
        let rc = unsafe {
            RegCreateKeyExW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(subkey_w.as_ptr()),
                0,
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                None,
                &mut hkey,
                None,
            )
        };
        if rc != ERROR_SUCCESS {
            return Err(format!("RegCreateKeyExW({subkey}) failed: {rc:?}"));
        }
        let bytes = value.to_le_bytes();
        let src = unsafe { RegSetValueExW(hkey, PCWSTR(val_w.as_ptr()), 0, REG_DWORD, Some(&bytes)) };
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        if src != ERROR_SUCCESS {
            return Err(format!("RegSetValueExW({value_name}) failed: {src:?}"));
        }
        Ok(())
    }

    fn reg_delete_value(&self, subkey: &str, value_name: &str) -> Result<(), String> {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
        use windows::Win32::System::Registry::{
            RegCloseKey, RegDeleteValueW, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_WRITE,
        };

        let subkey_w = Self::to_wide_nul(subkey);
        let val_w = Self::to_wide_nul(value_name);
        let mut hkey = HKEY::default();
        let rc = unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(subkey_w.as_ptr()),
                0,
                KEY_WRITE,
                &mut hkey,
            )
        };
        if rc == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        if rc != ERROR_SUCCESS {
            return Err(format!("RegOpenKeyExW({subkey}) failed: {rc:?}"));
        }
        let drc = unsafe { RegDeleteValueW(hkey, PCWSTR(val_w.as_ptr())) };
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        if drc == ERROR_SUCCESS || drc == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            Err(format!("RegDeleteValueW({value_name}) failed: {drc:?}"))
        }
    }

    fn reg_list_sz_values(&self, subkey: &str) -> Result<Vec<(String, String)>, String> {
        use windows::core::{PCWSTR, PWSTR};
        use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
        use windows::Win32::System::Registry::{
            RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ,
        };

        let subkey_w = Self::to_wide_nul(subkey);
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
            return Ok(Vec::new());
        }
        if rc != ERROR_SUCCESS {
            return Err(format!("RegOpenKeyExW({subkey}) failed: {rc:?}"));
        }

        let mut out = Vec::new();
        let mut index = 0u32;
        loop {
            let mut name_buf = vec![0u16; 256];
            let mut name_len = name_buf.len() as u32;
            let mut data_buf = vec![0u8; 4096];
            let mut data_len = data_buf.len() as u32;
            let mut val_type = 0u32;
            let erc = unsafe {
                RegEnumValueW(
                    hkey,
                    index,
                    PWSTR(name_buf.as_mut_ptr()),
                    &mut name_len,
                    None,
                    Some(&mut val_type),
                    Some(data_buf.as_mut_ptr()),
                    Some(&mut data_len),
                )
            };
            if erc == ERROR_NO_MORE_ITEMS {
                break;
            }
            if erc == ERROR_SUCCESS && val_type == REG_SZ.0 {
                let name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
                let u16_count = (data_len as usize) / 2;
                let mut u16_vals = Vec::with_capacity(u16_count);
                for chunk in data_buf[..u16_count * 2].chunks_exact(2) {
                    u16_vals.push(u16::from_le_bytes([chunk[0], chunk[1]]));
                }
                while u16_vals.last() == Some(&0) {
                    u16_vals.pop();
                }
                let val = String::from_utf16_lossy(&u16_vals);
                out.push((name, val));
            }
            index += 1;
        }
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        Ok(out)
    }

    fn reg_set_sz(&self, subkey: &str, value_name: &str, value: &str) -> Result<(), String> {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::ERROR_SUCCESS;
        use windows::Win32::System::Registry::{
            RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_WRITE,
            REG_OPTION_NON_VOLATILE, REG_SZ,
        };

        let subkey_w = Self::to_wide_nul(subkey);
        let val_w = Self::to_wide_nul(value_name);
        let data_w = Self::to_wide_nul(value);
        let data_bytes: Vec<u8> = data_w.iter().flat_map(|u| u.to_le_bytes()).collect();

        let mut hkey = HKEY::default();
        let rc = unsafe {
            RegCreateKeyExW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(subkey_w.as_ptr()),
                0,
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                None,
                &mut hkey,
                None,
            )
        };
        if rc != ERROR_SUCCESS {
            return Err(format!("RegCreateKeyExW({subkey}) failed: {rc:?}"));
        }
        let src = unsafe {
            RegSetValueExW(
                hkey,
                PCWSTR(val_w.as_ptr()),
                0,
                REG_SZ,
                Some(&data_bytes),
            )
        };
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        if src != ERROR_SUCCESS {
            return Err(format!("RegSetValueExW({value_name}) failed: {src:?}"));
        }
        Ok(())
    }

    fn list_sessions(&self) -> Result<Vec<WinSessionInfo>, String> {
        use windows::core::PWSTR;
        use windows::Win32::System::RemoteDesktop::{
            WTSActive, WTSConnected, WTSDisconnected, WTSDomainName, WTSEnumerateSessionsW, WTSFreeMemory,
            WTSQuerySessionInformationW, WTSSessionInfo, WTSUserName, WTSINFOW,
            WTS_CURRENT_SERVER_HANDLE, WTS_SESSION_INFOW,
        };

        let mut sess_ptr: *mut WTS_SESSION_INFOW = core::ptr::null_mut();
        let mut count: u32 = 0;
        unsafe { WTSEnumerateSessionsW(WTS_CURRENT_SERVER_HANDLE, 0, 1, &mut sess_ptr, &mut count) }
            .map_err(|e| format!("WTSEnumerateSessionsW failed: {e}"))?;

        let mut out = Vec::new();
        if !sess_ptr.is_null() {
            let slice = unsafe { core::slice::from_raw_parts(sess_ptr, count as usize) };
            for s in slice {
                let is_active = s.State == WTSActive || s.State == WTSConnected;
                if s.SessionId == 0 || !(is_active || s.State == WTSDisconnected) {
                    continue;
                }
                let mut user_ptr = PWSTR::null();
                let mut user_bytes = 0u32;
                let username = if unsafe {
                    WTSQuerySessionInformationW(
                        WTS_CURRENT_SERVER_HANDLE,
                        s.SessionId,
                        WTSUserName,
                        &mut user_ptr,
                        &mut user_bytes,
                    )
                }
                .is_ok()
                    && !user_ptr.is_null()
                {
                    let u = unsafe { user_ptr.to_string() }.unwrap_or_default();
                    unsafe { WTSFreeMemory(user_ptr.0 as *mut core::ffi::c_void) };
                    u
                } else {
                    String::new()
                };

                let mut dom_ptr = PWSTR::null();
                let mut dom_bytes = 0u32;
                let domain = if unsafe {
                    WTSQuerySessionInformationW(
                        WTS_CURRENT_SERVER_HANDLE,
                        s.SessionId,
                        WTSDomainName,
                        &mut dom_ptr,
                        &mut dom_bytes,
                    )
                }
                .is_ok()
                    && !dom_ptr.is_null()
                {
                    let d = unsafe { dom_ptr.to_string() }.unwrap_or_default();
                    unsafe { WTSFreeMemory(dom_ptr.0 as *mut core::ffi::c_void) };
                    d
                } else {
                    String::new()
                };

                let mut info_ptr = PWSTR::null();
                let mut info_bytes = 0u32;
                let logon_time = if unsafe {
                    WTSQuerySessionInformationW(
                        WTS_CURRENT_SERVER_HANDLE,
                        s.SessionId,
                        WTSSessionInfo,
                        &mut info_ptr,
                        &mut info_bytes,
                    )
                }
                .is_ok()
                    && !info_ptr.is_null()
                    && (info_bytes as usize) >= core::mem::size_of::<WTSINFOW>()
                {
                    let lt = unsafe { (*(info_ptr.0 as *const WTSINFOW)).LogonTime };
                    unsafe { WTSFreeMemory(info_ptr.0 as *mut core::ffi::c_void) };
                    lt
                } else {
                    0
                };

                if !username.trim().is_empty() {
                    out.push(WinSessionInfo {
                        session_id: s.SessionId,
                        username,
                        domain,
                        is_active,
                        logon_time,
                    });
                }
            }
            unsafe { WTSFreeMemory(sess_ptr as *mut core::ffi::c_void) };
        }
        Ok(out)
    }

    fn send_session_warning(
        &self,
        session_id: u32,
        title: &str,
        message: &str,
        timeout_secs: u32,
    ) -> Result<(), String> {
        use windows::core::PWSTR;
        use windows::Win32::System::RemoteDesktop::{WTSSendMessageW, WTS_CURRENT_SERVER_HANDLE};
        use windows::Win32::UI::WindowsAndMessaging::{
            MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MESSAGEBOX_RESULT,
        };

        let mut title_w = Self::to_wide_nul(title);
        let mut msg_w = Self::to_wide_nul(message);
        let title_bytes = ((title_w.len().saturating_sub(1)) * 2) as u32;
        let msg_bytes = ((msg_w.len().saturating_sub(1)) * 2) as u32;
        let mut resp = MESSAGEBOX_RESULT::default();

        // bWait = false so the service pipe handler never blocks waiting for user click.
        unsafe {
            WTSSendMessageW(
                WTS_CURRENT_SERVER_HANDLE,
                session_id,
                PWSTR(title_w.as_mut_ptr()),
                title_bytes,
                PWSTR(msg_w.as_mut_ptr()),
                msg_bytes,
                MB_OK | MB_ICONWARNING | MB_SETFOREGROUND | MB_TOPMOST,
                timeout_secs,
                &mut resp,
                false,
            )
        }
        .map_err(|e| format!("WTSSendMessageW(session={session_id}) failed: {e}"))
    }

    fn logoff_session(&self, session_id: u32) -> Result<(), String> {
        use windows::Win32::System::RemoteDesktop::{WTSLogoffSession, WTS_CURRENT_SERVER_HANDLE};
        unsafe { WTSLogoffSession(WTS_CURRENT_SERVER_HANDLE, session_id, false) }
            .map_err(|e| format!("WTSLogoffSession(session={session_id}) failed: {e}"))
    }

    fn spawn_verified_installer(&self, installer_path: &Path, args: &[&str]) -> Result<(), String> {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new(installer_path)
            .args(args)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("falha ao iniciar instalador {}: {e}", installer_path.display()))?;
        Ok(())
    }

    fn enforce_system_only_file_acl(&self, path: &Path) -> Result<(), String> {
        Self::apply_file_acl_sddl(path, crate::sync::cloud::guard_ipc::SERVICE_ACL_SDDL)
    }

    fn create_system_dir(&self, path: &Path) -> std::io::Result<()> {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::{LocalFree, BOOL, HLOCAL};
        use windows::Win32::Security::Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
        };
        use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
        use windows::Win32::Storage::FileSystem::CreateDirectoryW;

        let sddl_w = Self::to_wide_nul("O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)");
        let path_w = Self::to_wide_nul(&path.to_string_lossy());
        let mut sd = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(sddl_w.as_ptr()), SDDL_REVISION_1, &mut sd, None)
        }
        .map_err(std::io::Error::other)?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: core::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: BOOL(0),
        };
        let created = unsafe { CreateDirectoryW(PCWSTR(path_w.as_ptr()), Some(&sa)) };
        unsafe {
            let _ = LocalFree(HLOCAL(sd.0));
        }
        created.map_err(std::io::Error::other)
    }

    fn secure_system_path(&self, path: &Path) -> Result<(), String> {
        Self::give_to_administrators(path)?;
        // Inheritable on folders: files already inside (saved by earlier versions) must stay readable by the service.
        let flags = if path.is_dir() { "OICI" } else { "" };
        Self::apply_file_acl_sddl(path, &format!("D:P(A;{flags};FA;;;SY)(A;{flags};FA;;;BA)"))
    }

    fn file_owner_sid(&self, path: &Path, file: &std::fs::File) -> Result<String, String> {
        use std::os::windows::io::AsRawHandle;
        use windows::core::PWSTR;
        use windows::Win32::Foundation::{LocalFree, ERROR_SUCCESS, HANDLE, HLOCAL, PSID};
        use windows::Win32::Security::Authorization::{ConvertSidToStringSidW, GetSecurityInfo, SE_FILE_OBJECT};
        use windows::Win32::Security::{OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR};

        let mut owner = PSID::default();
        let mut sd = PSECURITY_DESCRIPTOR::default();
        let rc = unsafe {
            GetSecurityInfo(
                HANDLE(file.as_raw_handle() as _),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION,
                Some(&mut owner),
                None,
                None,
                None,
                Some(&mut sd),
            )
        };
        if rc != ERROR_SUCCESS {
            return Err(format!("GetSecurityInfo({}) failed: {rc:?}", path.display()));
        }
        let mut text = PWSTR::null();
        let sid = unsafe { ConvertSidToStringSidW(owner, &mut text) }
            .map_err(|e| format!("ConvertSidToStringSidW failed: {e}"))
            .and_then(|()| unsafe { text.to_string() }.map_err(|e| e.to_string()));
        unsafe {
            if !text.is_null() {
                let _ = LocalFree(HLOCAL(text.0 as _));
            }
            let _ = LocalFree(HLOCAL(sd.0));
        }
        sid
    }

    fn is_parental_child_mode(&self) -> bool {
        use rusqlite::{Connection, OpenFlags};
        for db_path in super::guard::candidate_db_paths_from_store(&self.store_dir()) {
            if crate::db::check_sqlite_header_and_size(&db_path).is_err() {
                continue;
            }
            let Ok(conn) = Connection::open_with_flags(
                &db_path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            ) else {
                continue;
            };
            let mode: String = conn
                .query_row("SELECT value FROM app_config WHERE key = 'app_mode'", [], |r| {
                    r.get(0)
                })
                .unwrap_or_default();
            let role: String = conn
                .query_row("SELECT value FROM app_config WHERE key = 'device_role'", [], |r| {
                    r.get(0)
                })
                .unwrap_or_default();
            if mode.eq_ignore_ascii_case("PARENTAL") && role.eq_ignore_ascii_case("CHILD") {
                return true;
            }
        }
        false
    }

    fn verify_guardian_password(&self, candidate: &str) -> bool {
        use rusqlite::{Connection, OpenFlags};
        for db_path in super::guard::candidate_db_paths_from_store(&self.store_dir()) {
            if crate::db::check_sqlite_header_and_size(&db_path).is_err() {
                continue;
            }
            let Ok(conn) = Connection::open_with_flags(
                &db_path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            ) else {
                continue;
            };
            if crate::sync::auth::verify_stored_guardian_password(&conn, candidate) {
                return true;
            }
        }
        false
    }
}

/// Keeps `BTreeSet` import used across all targets when referenced by helper queries.
#[allow(dead_code)]
fn _unique_sorted(items: impl IntoIterator<Item = String>) -> Vec<String> {
    items.into_iter().collect::<BTreeSet<_>>().into_iter().collect()
}

// ---------------------------------------------------------------------------
// Unit tests (run on Linux with mock `FakeWinAdminSystem`)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use parking_lot::Mutex;
    use ring::signature::Ed25519KeyPair;
    use std::collections::BTreeMap;

    pub(crate) struct TempDirGuard(PathBuf);
    impl TempDirGuard {
        pub(crate) fn new(prefix: &str) -> Self {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!("{prefix}_{}_{}", std::process::id(), nanos));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        pub(crate) fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub(crate) struct FakeState {
        pub now_utc: i64,
        pub current_user: String,
        pub active_console_user: Option<String>,
        pub anti_cheat_active: Option<bool>,
        pub is_parental_child: bool,
        pub guardian_password_hash: Option<String>,
        pub system_only_acls: Vec<(PathBuf, String)>,
        pub users: Vec<WinLocalUser>,
        pub admin_members: Vec<String>,
        pub users_members: Vec<String>,
        pub builtin_admin_disabled: bool,
        pub dword_reg: BTreeMap<(String, String), u32>,
        pub sz_reg: BTreeMap<(String, String), String>,
        pub sessions: Vec<WinSessionInfo>,
        pub warnings_sent: Vec<(u32, String, String, u32)>,
        pub logged_off_sessions: Vec<u32>,
        pub spawned_installers: Vec<(PathBuf, Vec<String>)>,
        pub fail_next_add_member: Option<String>,
        pub fail_next_add_users_member: Option<String>,
    }

    pub(crate) struct FakeWinAdminSystem {
        store: PathBuf,
        state: Mutex<FakeState>,
        /// Folders/files given to the system by `secure_system_path`.
        secured: Mutex<Vec<PathBuf>>,
        /// Written the moment its folder is secured: someone who won the race.
        plant_on_secure: Mutex<Option<PathBuf>>,
        fail_owner_read: std::sync::atomic::AtomicBool,
    }

    impl FakeWinAdminSystem {
        pub(crate) fn new(store: PathBuf, state: FakeState) -> Self {
            Self {
                store,
                state: Mutex::new(state),
                secured: Mutex::default(),
                plant_on_secure: Mutex::default(),
                fail_owner_read: Default::default(),
            }
        }

        pub(crate) fn set_anti_cheat_active(&self, active: Option<bool>) {
            self.state.lock().anti_cheat_active = active;
        }

        /// PGJ-2: marca o aparelho como filho no controle parental com a senha do responsável dada.
        pub(crate) fn set_parental_child_with_password(&self, password: &str) {
            let mut st = self.state.lock();
            st.is_parental_child = true;
            st.guardian_password_hash = Some(crate::sync::auth::hash_guardian_password(password).unwrap());
        }

        pub(crate) fn recorded_system_only_acls(&self) -> Vec<(PathBuf, String)> {
            self.state.lock().system_only_acls.clone()
        }
    }

    impl WinAdminSystem for FakeWinAdminSystem {
        fn store_dir(&self) -> PathBuf {
            self.store.clone()
        }
        fn current_user(&self) -> String {
            self.state.lock().current_user.clone()
        }
        fn active_console_session_user(&self) -> Option<String> {
            self.state.lock().active_console_user.clone()
        }
        fn trusted_now_secs(&self, _target_user: &str) -> i64 {
            self.state.lock().now_utc
        }
        fn is_anti_cheat_active(&self, _target_user: &str, _now_utc: i64) -> Option<bool> {
            self.state.lock().anti_cheat_active
        }
        fn list_local_users(&self) -> Result<Vec<WinLocalUser>, String> {
            Ok(self.state.lock().users.clone())
        }
        fn list_administrators_members(&self) -> Result<Vec<String>, String> {
            Ok(self.state.lock().admin_members.clone())
        }
        fn remove_from_administrators(&self, member: &str) -> Result<(), String> {
            let mut st = self.state.lock();
            st.admin_members.retain(|m| !m.eq_ignore_ascii_case(member));
            Ok(())
        }
        fn add_to_administrators(&self, member: &str) -> Result<(), String> {
            let mut st = self.state.lock();
            if let Some(ref fail_target) = st.fail_next_add_member {
                if accounts_match(fail_target, member) {
                    st.fail_next_add_member = None;
                    return Err(format!("simulated reboot mid-restore failure on {member}"));
                }
            }
            if !st.admin_members.iter().any(|m| m.eq_ignore_ascii_case(member)) {
                st.admin_members.push(member.to_string());
            }
            Ok(())
        }
        fn list_users_members(&self) -> Result<Vec<String>, String> {
            Ok(self.state.lock().users_members.clone())
        }
        fn add_to_users(&self, member: &str) -> Result<(), String> {
            let mut st = self.state.lock();
            if let Some(ref fail_target) = st.fail_next_add_users_member {
                if accounts_match(fail_target, member) {
                    st.fail_next_add_users_member = None;
                    return Err(format!("simulated add_to_users failure on {member}"));
                }
            }
            if !st.users_members.iter().any(|m| accounts_match(m, member)) {
                st.users_members.push(member.to_string());
            }
            Ok(())
        }
        fn remove_from_users(&self, member: &str) -> Result<(), String> {
            let mut st = self.state.lock();
            st.users_members.retain(|m| !accounts_match(m, member));
            Ok(())
        }
        fn is_builtin_admin_disabled(&self) -> Result<bool, String> {
            Ok(self.state.lock().builtin_admin_disabled)
        }
        fn set_builtin_admin_disabled(&self, disabled: bool) -> Result<(), String> {
            self.state.lock().builtin_admin_disabled = disabled;
            Ok(())
        }
        fn reg_get_dword(&self, subkey: &str, value_name: &str) -> Result<Option<u32>, String> {
            Ok(self
                .state
                .lock()
                .dword_reg
                .get(&(subkey.to_ascii_lowercase(), value_name.to_ascii_lowercase()))
                .copied())
        }
        fn reg_set_dword(&self, subkey: &str, value_name: &str, value: u32) -> Result<(), String> {
            self.state
                .lock()
                .dword_reg
                .insert((subkey.to_ascii_lowercase(), value_name.to_ascii_lowercase()), value);
            Ok(())
        }
        fn reg_delete_value(&self, subkey: &str, value_name: &str) -> Result<(), String> {
            self.state
                .lock()
                .dword_reg
                .remove(&(subkey.to_ascii_lowercase(), value_name.to_ascii_lowercase()));
            self.state
                .lock()
                .sz_reg
                .remove(&(subkey.to_ascii_lowercase(), value_name.to_ascii_lowercase()));
            Ok(())
        }
        fn reg_list_sz_values(&self, subkey: &str) -> Result<Vec<(String, String)>, String> {
            let prefix = subkey.to_ascii_lowercase();
            let st = self.state.lock();
            Ok(st
                .sz_reg
                .iter()
                .filter(|((k, _), _)| *k == prefix)
                .map(|((_, name), val)| (name.clone(), val.clone()))
                .collect())
        }
        fn reg_set_sz(&self, subkey: &str, value_name: &str, value: &str) -> Result<(), String> {
            self.state.lock().sz_reg.insert(
                (subkey.to_ascii_lowercase(), value_name.to_string()),
                value.to_string(),
            );
            Ok(())
        }
        fn list_sessions(&self) -> Result<Vec<WinSessionInfo>, String> {
            Ok(self.state.lock().sessions.clone())
        }
        fn send_session_warning(
            &self,
            session_id: u32,
            title: &str,
            message: &str,
            timeout_secs: u32,
        ) -> Result<(), String> {
            self.state.lock().warnings_sent.push((
                session_id,
                title.to_string(),
                message.to_string(),
                timeout_secs,
            ));
            Ok(())
        }
        fn logoff_session(&self, session_id: u32) -> Result<(), String> {
            let mut st = self.state.lock();
            st.logged_off_sessions.push(session_id);
            st.sessions.retain(|s| s.session_id != session_id);
            Ok(())
        }
        fn spawn_verified_installer(&self, installer_path: &Path, args: &[&str]) -> Result<(), String> {
            self.state.lock().spawned_installers.push((
                installer_path.to_path_buf(),
                args.iter().map(|s| s.to_string()).collect(),
            ));
            Ok(())
        }
        fn enforce_system_only_file_acl(&self, path: &Path) -> Result<(), String> {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(if path.is_dir() { 0o700 } else { 0o600 }));
            }
            self.state.lock().system_only_acls.push((
                path.to_path_buf(),
                crate::sync::cloud::guard_ipc::SERVICE_ACL_SDDL.to_string(),
            ));
            Ok(())
        }
        fn secure_system_path(&self, path: &Path) -> Result<(), String> {
            self.secured.lock().push(path.to_path_buf());
            if self.plant_on_secure.lock().as_ref().is_some_and(|f| f.parent() == Some(path)) {
                std::fs::write(self.plant_on_secure.lock().take().unwrap(), b"evil").unwrap();
            }
            Ok(())
        }
        /// Files with the `planted` mark belong to the user; the service writes as Administrators, like the real one.
        fn file_owner_sid(&self, path: &Path, _file: &std::fs::File) -> Result<String, String> {
            if self.fail_owner_read.load(std::sync::atomic::Ordering::Relaxed) {
                return Err("sharing violation".into());
            }
            let planted = std::fs::read_to_string(path).is_ok_and(|t| t.contains("\"planted\""));
            Ok(if planted { "S-1-5-21-1-2-3-1003" } else { SID_ADMINISTRATORS }.to_string())
        }
        fn is_parental_child_mode(&self) -> bool {
            self.state.lock().is_parental_child
        }
        fn verify_guardian_password(&self, candidate: &str) -> bool {
            self.state
                .lock()
                .guardian_password_hash
                .as_deref()
                .is_some_and(|h| crate::sync::auth::verify_guardian_password_hash(h, candidate))
        }
    }

    pub(crate) fn base_fake_state() -> FakeState {
        let mut dword_reg = BTreeMap::new();
        dword_reg.insert(
            (
                UAC_POLICY_SUBKEY.to_ascii_lowercase(),
                UAC_CONSENT_PROMPT_BEHAVIOR_USER.to_ascii_lowercase(),
            ),
            3, // Prompt for credentials on the secure desktop (non-zero original UAC)
        );
        FakeState {
            now_utc: 1_000,
            current_user: "alice".to_string(),
            active_console_user: Some("alice".to_string()),
            anti_cheat_active: Some(true),
            is_parental_child: false,
            guardian_password_hash: None,
            system_only_acls: Vec::new(),
            users: vec![
                WinLocalUser {
                    username: "Administrador".to_string(), // PT-BR built-in RID 500
                    rid: BUILTIN_ADMIN_RID,
                    disabled: false, // Originally enabled so restoration back to enabled is tested!
                    sid: Some("S-1-5-21-1-2-3-500".to_string()),
                },
                WinLocalUser {
                    username: "Guest".to_string(),
                    rid: BUILTIN_GUEST_RID,
                    disabled: true,
                    sid: Some("S-1-5-21-1-2-3-501".to_string()),
                },
                WinLocalUser {
                    username: "alice".to_string(),
                    rid: 1001,
                    disabled: false,
                    sid: Some("S-1-5-21-1-2-3-1001".to_string()),
                },
                WinLocalUser {
                    username: "bob".to_string(),
                    rid: 1002,
                    disabled: false,
                    sid: Some("S-1-5-21-1-2-3-1002".to_string()),
                },
                WinLocalUser {
                    username: "carol".to_string(),
                    rid: 1003,
                    disabled: false,
                    sid: Some("S-1-5-21-1-2-3-1003".to_string()),
                },
            ],
            admin_members: vec![
                "WINPC\\alice".to_string(),
                "WINPC\\bob".to_string(),
                "MicrosoftAccount\\dave@outlook.com".to_string(),
                "WINPC\\Administrador".to_string(),
            ],
            users_members: vec![
                "WINPC\\alice".to_string(),
                "WINPC\\bob".to_string(),
                "WINPC\\carol".to_string(),
                "MicrosoftAccount\\dave@outlook.com".to_string(),
            ],
            builtin_admin_disabled: false,
            dword_reg,
            sz_reg: BTreeMap::new(),
            sessions: vec![
                WinSessionInfo {
                    session_id: 1,
                    username: "alice".to_string(),
                    domain: "WINPC".to_string(),
                    is_active: true,
                    logon_time: 100,
                },
                WinSessionInfo {
                    session_id: 2,
                    username: "bob".to_string(),
                    domain: "WINPC".to_string(),
                    is_active: true,
                    logon_time: 200,
                },
                WinSessionInfo {
                    session_id: 3,
                    username: "carol".to_string(), // non-admin, should NOT be logged off
                    domain: "WINPC".to_string(),
                    is_active: true,
                    logon_time: 300,
                },
            ],
            warnings_sent: Vec::new(),
            logged_off_sessions: Vec::new(),
            spawned_installers: Vec::new(),
            fail_next_add_member: None,
            fail_next_add_users_member: None,
        }
    }

    #[test]
    fn self_control_two_admins_builtin_admin_uac_60s_logoff_and_reboot_idempotency() {
        let tmp = TempDirGuard::new("chronos_win_contract_sc");
        let sys = FakeWinAdminSystem::new(tmp.path().to_path_buf(), base_fake_state());

        // 1. Activate SELF_CONTROL contract until t=2000.
        let outcome =
            execute_contract_apply(&sys, "alice", ContractMode::SelfControl, Some(2_000), None)
                .expect("apply should succeed");
        assert_eq!(outcome.pending_logoff_seconds, Some(60));
        assert_eq!(outcome.notified_sessions, 2); // alice (1) + bob (2), NOT carol (3)

        // State files saved BEFORE changes exist on disk.
        assert!(user_state_path(tmp.path(), "alice").is_file());
        assert!(builtin_admin_state_path(tmp.path()).is_file());
        assert!(uac_state_path(tmp.path()).is_file());
        assert!(!read_saved_system_accounts(&sys, tmp.path()).unwrap().is_empty());

        // Verify exact enforcement: all human/Microsoft admins removed from Administrators;
        // built-in Administrator disabled (NOT removed from group); UAC = 0.
        {
            let st = sys.state.lock();
            assert!(!st.admin_members.iter().any(|m| m.contains("alice")));
            assert!(!st.admin_members.iter().any(|m| m.contains("bob")));
            assert!(!st.admin_members.iter().any(|m| m.contains("dave")));
            assert!(st.builtin_admin_disabled);
            assert_eq!(
                st.dword_reg.get(&(
                    UAC_POLICY_SUBKEY.to_ascii_lowercase(),
                    UAC_CONSENT_PROMPT_BEHAVIOR_USER.to_ascii_lowercase()
                )),
                Some(&0)
            );
            assert_eq!(st.warnings_sent.len(), 2);
            assert!(st.warnings_sent.iter().all(|(_, _, msg, _)| msg.contains("60")));
            assert!(st.logged_off_sessions.is_empty());
        }

        // 2. At t=1059 (59s elapsed): logoff MUST NOT fire yet.
        sys.state.lock().now_utc = 1_059;
        assert_eq!(process_pending_logoffs(&sys).unwrap(), Some(1));
        assert!(sys.state.lock().logged_off_sessions.is_empty());

        // Simulate bob manually logging off and back on with a fresh restricted session (new logon_time=999).
        {
            let mut st = sys.state.lock();
            if let Some(s2) = st.sessions.iter_mut().find(|s| s.session_id == 2) {
                s2.logon_time = 999;
            }
        }

        // 3. At t=1060 (60s elapsed): alice's original session 1 MUST be logged off via WTSLogoffSession;
        // bob's new session (logon_time=999 != 200) MUST NOT be logged off again; carol untouched.
        sys.state.lock().now_utc = 1_060;
        assert_eq!(process_pending_logoffs(&sys).unwrap(), Some(0));
        assert_eq!(sys.state.lock().logged_off_sessions, vec![1]);
        assert!(!pending_logoff_path(tmp.path()).exists());

        // 4. Tamper + reboot mid-contract: someone re-adds bob to Administrators, re-enables built-in
        // Administrator, and sets UAC back to 3. `execute_contract_tick` re-enforces without overwriting saved state!
        {
            let mut st = sys.state.lock();
            st.admin_members.push("WINPC\\bob".to_string());
            st.builtin_admin_disabled = false;
            st.dword_reg.insert(
                (
                    UAC_POLICY_SUBKEY.to_ascii_lowercase(),
                    UAC_CONSENT_PROMPT_BEHAVIOR_USER.to_ascii_lowercase(),
                ),
                3,
            );
        }
        execute_contract_tick(&sys).unwrap();
        {
            let st = sys.state.lock();
            assert!(!st.admin_members.iter().any(|m| m.contains("bob")));
            assert!(st.builtin_admin_disabled);
            assert_eq!(
                st.dword_reg.get(&(
                    UAC_POLICY_SUBKEY.to_ascii_lowercase(),
                    UAC_CONSENT_PROMPT_BEHAVIOR_USER.to_ascii_lowercase()
                )),
                Some(&0)
            );
        }

        // Cannot release early while active.
        assert!(execute_contract_release(&sys, "alice", &ContractAuthorization::Expired).is_err());
        assert!(execute_contract_release(&sys, "alice", &ContractAuthorization::AntiCheatDisabled).is_err());

        // 5. Expiry + simulated crash/reboot mid-restore (fail restoring bob, after alice was restored).
        sys.state.lock().now_utc = 2_000;
        sys.state.lock().fail_next_add_member = Some("WINPC\\bob".to_string());
        assert!(execute_contract_tick(&sys).is_err());

        // alice was already restored & her state file removed, while bob/builtin_admin/uac remain saved!
        assert!(!user_state_path(tmp.path(), "alice").exists());
        assert!(sys.state.lock().admin_members.iter().any(|m| m == "WINPC\\alice"));
        assert!(builtin_admin_state_path(tmp.path()).is_file());
        assert!(uac_state_path(tmp.path()).is_file());

        // 6. Reboot recovery tick: idempotently finishes restoring bob, dave, built-in Administrator, and UAC!
        execute_contract_tick(&sys).unwrap();
        execute_contract_tick(&sys).unwrap(); // 2nd call is completely idempotent

        {
            let st = sys.state.lock();
            assert!(st.admin_members.iter().any(|m| m == "WINPC\\alice"));
            assert!(st.admin_members.iter().any(|m| m == "WINPC\\bob"));
            assert!(st.admin_members.iter().any(|m| m == "MicrosoftAccount\\dave@outlook.com"));
            assert!(!st.builtin_admin_disabled); // exact original state (was enabled)
            assert_eq!(
                st.dword_reg.get(&(
                    UAC_POLICY_SUBKEY.to_ascii_lowercase(),
                    UAC_CONSENT_PROMPT_BEHAVIOR_USER.to_ascii_lowercase()
                )),
                Some(&3) // exact original UAC value
            );
        }
        assert!(!builtin_admin_state_path(tmp.path()).exists());
        assert!(!uac_state_path(tmp.path()).exists());
        assert!(read_saved_system_accounts(&sys, tmp.path()).unwrap().is_empty());
    }

    #[test]
    fn uac_absent_originally_is_deleted_on_restore_and_builtin_disabled_stays_disabled() {
        let tmp = TempDirGuard::new("chronos_win_contract_uac_none");
        let mut init = base_fake_state();
        init.builtin_admin_disabled = true;
        init.dword_reg.clear(); // UAC ConsentPromptBehaviorUser absent initially

        let sys = FakeWinAdminSystem::new(tmp.path().to_path_buf(), init);
        execute_contract_apply(&sys, "alice", ContractMode::SelfControl, Some(1_500), None)
            .unwrap();

        assert_eq!(
            sys.reg_get_dword(UAC_POLICY_SUBKEY, UAC_CONSENT_PROMPT_BEHAVIOR_USER).unwrap(),
            Some(0)
        );
        assert!(sys.is_builtin_admin_disabled().unwrap());

        sys.state.lock().now_utc = 1_500;
        execute_contract_release(&sys, "alice", &ContractAuthorization::Expired).unwrap();

        assert_eq!(
            sys.reg_get_dword(UAC_POLICY_SUBKEY, UAC_CONSENT_PROMPT_BEHAVIOR_USER).unwrap(),
            None
        );
        assert!(sys.is_builtin_admin_disabled().unwrap());
    }

    #[test]
    fn parental_mode_only_restricts_child_and_leaves_other_admins_builtin_and_uac_untouched() {
        let tmp = TempDirGuard::new("chronos_win_contract_parental");
        let sys = FakeWinAdminSystem::new(tmp.path().to_path_buf(), base_fake_state());

        // Parental mode requires a non-empty guardian token.
        assert!(execute_contract_apply(&sys, "alice", ContractMode::Parental, None, None).is_err());
        assert!(
            execute_contract_apply(&sys, "alice", ContractMode::Parental, None, Some("  ")).is_err()
        );

        let outcome =
            execute_contract_apply(&sys, "alice", ContractMode::Parental, None, Some("parent-ok"))
                .unwrap();
        assert_eq!(outcome.pending_logoff_seconds, Some(60));
        assert_eq!(outcome.notified_sessions, 1); // ONLY alice (session 1), NOT bob (2)

        // Stored state on disk must hold only the salted PBKDF2 hash, never the plaintext token.
        let saved_raw = std::fs::read_to_string(user_state_path(tmp.path(), "alice")).unwrap();
        assert!(!saved_raw.contains("parent-ok"));
        assert!(outcome
            .state
            .guardian_token_hash
            .as_deref()
            .is_some_and(|h| h.starts_with("pbkdf2-sha256$")));

        {
            let st = sys.state.lock();
            assert!(!st.admin_members.iter().any(|m| m.contains("alice")));
            assert!(st.admin_members.iter().any(|m| m.contains("bob")));
            assert!(st.admin_members.iter().any(|m| m.contains("dave")));
            assert!(!st.builtin_admin_disabled); // untouched
            assert_eq!(
                st.dword_reg.get(&(
                    UAC_POLICY_SUBKEY.to_ascii_lowercase(),
                    UAC_CONSENT_PROMPT_BEHAVIOR_USER.to_ascii_lowercase()
                )),
                Some(&3) // untouched
            );
        }

        // Cannot release without matching Guardian token.
        assert!(
            execute_contract_release(&sys, "alice", &ContractAuthorization::AntiCheatDisabled)
                .is_err()
        );
        assert!(
            execute_contract_release(&sys, "alice", &ContractAuthorization::Guardian(" ".into()))
                .is_err()
        );
        assert!(
            execute_contract_release(&sys, "alice", &ContractAuthorization::Guardian("wrong".into()))
                .is_err()
        );

        // Matching Guardian token releases and restores alice.
        execute_contract_release(&sys, "alice", &ContractAuthorization::Guardian("parent-ok".into()))
            .unwrap();
        assert!(sys.state.lock().admin_members.iter().any(|m| m == "WINPC\\alice"));

        // Refuse PARENTAL when no other admin exists.
        {
            let mut st = sys.state.lock();
            st.admin_members = vec!["WINPC\\alice".to_string()];
            st.builtin_admin_disabled = true;
        }
        assert!(
            execute_contract_apply(&sys, "alice", ContractMode::Parental, None, Some("parent-ok"))
                .is_err()
        );
    }

    #[test]
    fn parental_guardian_token_hash_verification_and_rate_limit() {
        let tmp = TempDirGuard::new("chronos_win_parental_ratelimit");
        let sys = FakeWinAdminSystem::new(tmp.path().to_path_buf(), base_fake_state());

        let outcome = execute_contract_apply(
            &sys,
            "alice",
            ContractMode::Parental,
            None,
            Some("secret-parent-42"),
        )
        .unwrap();
        let saved_hash = outcome.state.guardian_token_hash.clone().unwrap();
        assert!(verify_guardian_token("secret-parent-42", &saved_hash));
        assert!(!verify_guardian_token("secret-parent-43", &saved_hash));

        // Re-applying cannot downgrade PARENTAL to SELF_CONTROL or replace the stored token hash.
        assert!(
            execute_contract_apply(&sys, "alice", ContractMode::SelfControl, Some(2_000), None)
                .is_err()
        );
        assert!(execute_contract_apply(
            &sys,
            "alice",
            ContractMode::Parental,
            None,
            Some("attacker-token")
        )
        .is_err());

        // Empty token is refused.
        assert!(
            execute_contract_release(&sys, "alice", &ContractAuthorization::Guardian("".into()))
                .is_err()
        );
        assert!(
            execute_contract_release(&sys, "alice", &ContractAuthorization::Guardian("   ".into()))
                .is_err()
        );

        // Trait release() also rejects wrong / empty tokens without bypassing hash check.
        let contract = WindowsAdminContract::with_system(Arc::new(FakeWinAdminSystem::new(
            tmp.path().to_path_buf(),
            base_fake_state(),
        )));
        assert!(contract
            .release(&ContractAuthorization::Guardian("wrong-token".into()))
            .is_err());
        assert!(contract
            .release(&ContractAuthorization::Guardian(" ".into()))
            .is_err());
        assert!(contract
            .release(&ContractAuthorization::Guardian("secret-parent-42".into()))
            .is_ok());

        // First 4 wrong attempts fail without triggering cooldown yet.
        for _ in 0..4 {
            assert!(execute_contract_release(
                &sys,
                "alice",
                &ContractAuthorization::Guardian("wrong-token".into())
            )
            .is_err());
        }
        assert!(crate::vault::read_tamper_events_from(&contract_tamper_log_path(tmp.path()), 10)
            .is_empty());

        // 5th wrong attempt triggers 30s lockout and logs to tamper.log.
        let err5 = execute_contract_release(
            &sys,
            "alice",
            &ContractAuthorization::Guardian("wrong-token".into()),
        )
        .unwrap_err();
        assert!(err5.contains("30s"));

        let events_after_5 =
            crate::vault::read_tamper_events_from(&contract_tamper_log_path(tmp.path()), 10);
        assert_eq!(events_after_5.len(), 1);
        assert_eq!(events_after_5[0].kind, "parental_release_rate_limit");
        assert!(events_after_5[0].detail.contains("attempts=5"));
        assert!(events_after_5[0].detail.contains("cooldown_secs=30"));

        // During lockout (t=1010 < 1030), even the RIGHT token must be refused!
        sys.state.lock().now_utc = 1_010;
        let locked_err = execute_contract_release(
            &sys,
            "alice",
            &ContractAuthorization::Guardian("secret-parent-42".into()),
        )
        .unwrap_err();
        assert!(locked_err.contains("20s"));

        // After 30s (t=1030), a 6th wrong attempt escalates cooldown to 60s and logs again.
        sys.state.lock().now_utc = 1_030;
        let err6 = execute_contract_release(
            &sys,
            "alice",
            &ContractAuthorization::Guardian("still-wrong".into()),
        )
        .unwrap_err();
        assert!(err6.contains("60s"));

        let events_after_6 =
            crate::vault::read_tamper_events_from(&contract_tamper_log_path(tmp.path()), 10);
        assert_eq!(events_after_6.len(), 2);
        assert!(events_after_6[0].detail.contains("attempts=6"));
        assert!(events_after_6[0].detail.contains("cooldown_secs=60"));

        // After the 60s lockout expires (t=1090), the right token releases and restores alice.
        sys.state.lock().now_utc = 1_090;
        execute_contract_release(
            &sys,
            "alice",
            &ContractAuthorization::Guardian("secret-parent-42".into()),
        )
        .unwrap();
        assert!(sys.state.lock().admin_members.iter().any(|m| m == "WINPC\\alice"));
        assert!(!user_state_path(tmp.path(), "alice").exists());
    }

    #[test]
    fn store_extensions_forcelist_applies_preserves_third_party_and_removes_cleanly() {
        let tmp = TempDirGuard::new("chronos_win_store_ext");
        let mut init = base_fake_state();
        init.sz_reg.insert(
            (CHROME_FORCELIST_SUBKEY.to_ascii_lowercase(), "1".to_string()),
            "otherextabcdefghijklmno;https://clients2.google.com/service/update2/crx".to_string(),
        );
        let sys = FakeWinAdminSystem::new(tmp.path().to_path_buf(), init);

        let res = execute_apply_store_extensions(&sys, true, true, false).unwrap();
        assert!(res.chrome_applied);
        assert!(res.edge_applied);

        // Idempotent re-apply does not duplicate slot.
        let res2 = execute_apply_store_extensions(&sys, true, true, false).unwrap();
        assert!(res2.chrome_applied);
        assert!(res2.edge_applied);

        let chrome_vals = sys.reg_list_sz_values(CHROME_FORCELIST_SUBKEY).unwrap();
        assert_eq!(chrome_vals.len(), 2);
        assert!(chrome_vals.iter().any(|(k, v)| k == "1" && v.starts_with("otherext")));
        assert!(chrome_vals.iter().any(|(k, v)| k == "2"
            && v == &format_store_forcelist_value(CHROME_STORE_EXTENSION_ID, CHROME_STORE_UPDATE_URL)));

        let edge_vals = sys.reg_list_sz_values(EDGE_FORCELIST_SUBKEY).unwrap();
        assert_eq!(
            edge_vals,
            vec![(
                "1".to_string(),
                format_store_forcelist_value(EDGE_STORE_EXTENSION_ID, EDGE_STORE_UPDATE_URL)
            )]
        );

        // Remove cleanly compacts Chrome slots back to "1" for third-party entry and empties Edge.
        let rem = execute_apply_store_extensions(&sys, true, true, true).unwrap();
        assert!(!rem.chrome_applied);
        assert!(!rem.edge_applied);
        let chrome_after = sys.reg_list_sz_values(CHROME_FORCELIST_SUBKEY).unwrap();
        assert_eq!(chrome_after.len(), 1);
        assert_eq!(chrome_after[0].0, "1");
        assert!(chrome_after[0].1.starts_with("otherext"));
        assert!(sys.reg_list_sz_values(EDGE_FORCELIST_SUBKEY).unwrap().is_empty());
    }

    #[test]
    fn service_update_verifies_ed25519_and_sha256_before_staging_and_spawning() {
        let tmp = TempDirGuard::new("chronos_win_update");
        let sys = FakeWinAdminSystem::new(tmp.path().to_path_buf(), base_fake_state());

        let installer = tmp.path().join("Chronos-Setup-1.4.0.exe");
        std::fs::write(&installer, b"MZ-fake-inno-setup-binary").unwrap();
        let sha = sha256_file(installer.to_string_lossy().into_owned()).unwrap();

        let rng = ring::rand::SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();

        let manifest_json = format!(
            r#"{{"version":"1.4.0","assets":{{"windows-x64":{{"name":"Chronos-Setup-1.4.0.exe","sha256":"{sha}","size":25}}}}}}"#
        );
        let sig_bytes = pair.sign(manifest_json.as_bytes());
        const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut sig_b64 = String::new();
        for chunk in sig_bytes.as_ref().chunks(3) {
            let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
            let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
            for i in 0..4 {
                if i <= chunk.len() {
                    sig_b64.push(B64[((n >> (18 - 6 * i)) & 63) as usize] as char);
                } else {
                    sig_b64.push('=');
                }
            }
        }

        // Embedded production key MUST reject test-key-signed manifest!
        assert!(execute_run_update(
            &sys,
            &installer.to_string_lossy(),
            &manifest_json,
            &sig_b64,
        )
        .is_err());

        // With matching key verifier: succeeds, stages file in store_dir/update/, and spawns silent args.
        let verify_with_test_key = |bytes: &[u8], _sig: &str| -> Result<crate::api::updater::ReleaseManifestDto, String> {
            let v: serde_json::Value = serde_json::from_slice(bytes).unwrap();
            let asset = &v["assets"]["windows-x64"];
            Ok(crate::api::updater::ReleaseManifestDto {
                version: v["version"].as_str().unwrap().to_string(),
                published_at: String::new(),
                notes: String::new(),
                guard_sha256: String::new(),
                assets: vec![crate::api::updater::ReleaseAssetDto {
                    platform: "windows-x64".to_string(),
                    name: asset["name"].as_str().unwrap().to_string(),
                    sha256: asset["sha256"].as_str().unwrap().to_string(),
                    size: asset["size"].as_i64().unwrap(),
                }],
            })
        };

        // Wrong installer filename is rejected.
        let evil = tmp.path().join("evil.exe");
        std::fs::write(&evil, b"MZ-fake-inno-setup-binary").unwrap();
        assert!(execute_run_update_with_verifier(
            &sys,
            &evil.to_string_lossy(),
            &manifest_json,
            &sig_b64,
            "1.3.1",
            verify_with_test_key,
        )
        .is_err());

        let msg = execute_run_update_with_verifier(
            &sys,
            &installer.to_string_lossy(),
            &manifest_json,
            &sig_b64,
            "1.3.1",
            verify_with_test_key,
        )
        .unwrap();
        assert!(msg.contains("1.4.0"));
        let spawned = sys.state.lock().spawned_installers.clone();
        assert_eq!(spawned.len(), 1);
        assert_eq!(
            spawned[0].0,
            tmp.path().join("update").join("Chronos-Setup-1.4.0.exe")
        );
        assert_eq!(
            spawned[0].1,
            SILENT_UPDATE_ARGS.iter().map(|s| s.to_string()).collect::<Vec<_>>()
        );
    }

    /// Runs the update with an already verified manifest of `version`, over `installed`.
    fn run_update(sys: &FakeWinAdminSystem, dir: &Path, version: &str, installed: &str) -> Result<String, String> {
        let name = "Chronos-Setup-x.exe";
        let src = dir.join(name);
        std::fs::write(&src, b"MZ-setup").unwrap();
        let sha256 = sha256_file(src.to_string_lossy().into_owned()).unwrap();
        execute_run_update_with_verifier(sys, &src.to_string_lossy(), "{}", "", installed, |_, _| {
            Ok(crate::api::updater::ReleaseManifestDto {
                version: version.to_string(),
                published_at: String::new(),
                notes: String::new(),
                guard_sha256: String::new(),
                assets: vec![crate::api::updater::ReleaseAssetDto {
                    platform: "windows-x64".to_string(),
                    name: name.to_string(),
                    sha256,
                    size: 8,
                }],
            })
        })
    }

    #[test]
    fn upd5_service_update_only_moves_forward() {
        let tmp = TempDirGuard::new("chronos_win_upd5");
        let sys = FakeWinAdminSystem::new(tmp.path().to_path_buf(), base_fake_state());
        for (new, installed) in [
            ("1.3.0", "1.3.1"),
            ("1.3.1", "1.3.1"),
            ("v1.3.1", "1.3.1+7"),
            ("1.3.1-rc.1", "1.3.1-rc.1"),
            ("1.3.1-rc.1", "1.3.1-rc.2"),
            ("1.3.1-rc.2", "1.3.1-rc.10"),
            ("1.3.1-rc.2", "1.3.1"),
            ("1.9.9", "1.10.0"),
            // Unreadable on either side: refuse.
            ("1.4.0-beta", "1.3.1"),
            ("abc", "1.3.1"),
            ("", "1.3.1"),
            ("1.4.0", ""),
            ("1.4.0", "abc"),
        ] {
            assert!(run_update(&sys, tmp.path(), new, installed).is_err(), "{new:?} over {installed:?}");
        }
        assert!(sys.state.lock().spawned_installers.is_empty());
        assert!(!tmp.path().join("update").exists(), "nothing staged for a refused version");
        for (n, (new, installed)) in [
            ("1.3.1-rc.2", "1.3.1-rc.1"),
            ("1.3.1", "1.3.1-rc.2"),
            ("1.3.1-rc.10", "1.3.1-rc.9"),
            ("1.10.0", "1.9.9"),
        ]
        .into_iter()
        .enumerate()
        {
            run_update(&sys, tmp.path(), new, installed).unwrap_or_else(|e| panic!("{new} over {installed}: {e}"));
            assert_eq!(sys.state.lock().spawned_installers.len(), n + 1);
        }
    }

    #[test]
    fn update_staging_dir_never_keeps_files_planted_by_the_user() {
        let tmp = TempDirGuard::new("chronos_win_update_plant");
        let sys = FakeWinAdminSystem::new(tmp.path().to_path_buf(), base_fake_state());
        let dir = tmp.path().join("update");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("version.dll"), b"evil").unwrap(); // loaded by the Setup, which runs as SYSTEM
        run_update(&sys, tmp.path(), "1.4.0", "1.3.1").unwrap();
        let left: Vec<_> = std::fs::read_dir(&dir).map(|d| d.flatten().map(|e| e.file_name()).collect()).unwrap_or_default();
        assert_eq!(left, vec![std::ffi::OsString::from("Chronos-Setup-x.exe")]);
        assert!(sys.secured.lock().contains(&dir), "folder closed to SYSTEM/admins");
    }

    #[test]
    fn reapplying_self_control_never_shortens_the_contract() {
        let is_admin = |sys: &FakeWinAdminSystem| sys.state.lock().admin_members.iter().any(|m| accounts_match(m, "alice"));
        // (first deadline, second deadline) with Anti-Burla on the whole time.
        for (first, second) in [(Some(10_000), Some(1_001)), (None, Some(1_001))] {
            let tmp = TempDirGuard::new("chronos_win_shorten");
            let sys = FakeWinAdminSystem::new(tmp.path().to_path_buf(), base_fake_state());
            execute_contract_apply(&sys, "alice", ContractMode::SelfControl, first, None).unwrap();
            let again = execute_contract_apply(&sys, "alice", ContractMode::SelfControl, second, None).unwrap();
            assert_eq!(again.state.until_utc, first);
            sys.state.lock().now_utc = 1_500;
            execute_contract_tick(&sys).unwrap();
            assert!(!is_admin(&sys), "{first:?} -> {second:?} gave admin back with Anti-Burla on");
        }
        // Extending still works, and a contract already past its deadline does not hold the new one.
        let tmp = TempDirGuard::new("chronos_win_extend");
        let sys = FakeWinAdminSystem::new(tmp.path().to_path_buf(), base_fake_state());
        execute_contract_apply(&sys, "alice", ContractMode::SelfControl, Some(2_000), None).unwrap();
        let ext = execute_contract_apply(&sys, "alice", ContractMode::SelfControl, Some(3_000), None).unwrap();
        assert_eq!(ext.state.until_utc, Some(3_000));
        sys.state.lock().now_utc = 3_500;
        let new = execute_contract_apply(&sys, "alice", ContractMode::SelfControl, Some(4_000), None).unwrap();
        assert_eq!(new.state.until_utc, Some(4_000));
    }

    #[test]
    fn pending_logoff_reaches_disconnected_sessions_and_survives_a_second_contract() {
        // "Switch user" just before the 60 s: the session is disconnected but keeps its admin token.
        let tmp = TempDirGuard::new("chronos_win_logoff_disc");
        let sys = FakeWinAdminSystem::new(tmp.path().to_path_buf(), base_fake_state());
        execute_contract_apply(&sys, "alice", ContractMode::SelfControl, Some(9_000), None).unwrap();
        {
            let mut st = sys.state.lock();
            st.sessions[0].is_active = false;
            st.now_utc = 1_060;
        }
        process_pending_logoffs(&sys).unwrap();
        assert_eq!(sys.state.lock().logged_off_sessions, vec![1, 2]);

        // A second contract inside the 60 s must not forget the sessions of the first one.
        let tmp = TempDirGuard::new("chronos_win_logoff_merge");
        let sys = FakeWinAdminSystem::new(tmp.path().to_path_buf(), base_fake_state());
        execute_contract_apply(&sys, "alice", ContractMode::Parental, None, Some("tok")).unwrap();
        sys.state.lock().now_utc = 1_030;
        execute_contract_apply(&sys, "bob", ContractMode::Parental, None, Some("tok")).unwrap();
        sys.state.lock().now_utc = 1_090;
        process_pending_logoffs(&sys).unwrap();
        assert_eq!(sys.state.lock().logged_off_sessions, vec![1, 2]);
    }

    #[test]
    fn human_admin_named_like_a_builtin_account_does_not_escape_the_contract() {
        let tmp = TempDirGuard::new("chronos_win_fake_builtin");
        let mut init = base_fake_state(); // the real RID 500 here is "Administrador"
        for (i, name) in ["Administrator", "Convidado", "Domain Admins"].into_iter().enumerate() {
            init.users.push(WinLocalUser { username: name.into(), rid: 1010 + i as u32, disabled: false, sid: None });
            init.admin_members.push(format!("WINPC\\{name}"));
        }
        let sys = FakeWinAdminSystem::new(tmp.path().to_path_buf(), init);
        execute_contract_apply(&sys, "alice", ContractMode::SelfControl, Some(2_000), None).unwrap();
        assert_eq!(sys.state.lock().admin_members, vec!["WINPC\\Administrador".to_string()]);
        sys.state.lock().now_utc = 2_000;
        execute_contract_tick(&sys).unwrap();
        assert!(sys.state.lock().admin_members.iter().any(|m| m == "WINPC\\Convidado"), "restored at the end");
    }

    #[test]
    fn update_is_refused_when_something_is_planted_before_the_folder_is_closed() {
        let tmp = TempDirGuard::new("chronos_win_update_race");
        let sys = FakeWinAdminSystem::new(tmp.path().to_path_buf(), base_fake_state());
        let dir = tmp.path().join("update");
        *sys.plant_on_secure.lock() = Some(dir.join("version.dll"));
        assert!(run_update(&sys, tmp.path(), "1.4.0", "1.3.1").is_err());
        assert!(sys.secured.lock().contains(&dir));
        assert!(!dir.join("Chronos-Setup-x.exe").exists(), "Setup not even copied");
        assert!(sys.state.lock().spawned_installers.is_empty());
        run_update(&sys, tmp.path(), "1.4.0", "1.3.1").expect("next try starts from an empty folder");
    }

    const PLANTED_STATE: &str = r#"{"user":"carol","mode":"SELF_CONTROL","until_utc":1,"applied_at_utc":0,
        "was_admin_member":true,"original_member_names":["WINPC\\carol"],"planted":true}"#;

    fn write_at(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    fn untrusted(path: &Path) -> PathBuf {
        path.with_file_name(format!("{}.untrusted", path.file_name().unwrap().to_str().unwrap()))
    }
    fn tamper_count(dir: &Path) -> usize {
        crate::vault::read_tamper_events_from(&contract_tamper_log_path(dir), 50)
            .iter()
            .filter(|e| e.kind == "contract_state_untrusted")
            .count()
    }

    #[test]
    fn planted_contract_files_never_give_admin() {
        let tmp = TempDirGuard::new("chronos_win_planted");
        let dir = tmp.path();
        let mut init = base_fake_state();
        init.builtin_admin_disabled = true;
        let admins = init.admin_members.clone();
        let sys = FakeWinAdminSystem::new(dir.to_path_buf(), init);
        let files = [
            (user_state_path(dir, "carol"), PLANTED_STATE.to_string()),
            (contract_users_dir(dir).join("zzz.state.json"), PLANTED_STATE.to_string()),
            (
                system_account_path(dir, "carol"),
                r#"{"key":"carol","member_names":["WINPC\\carol"],"planted":true}"#.to_string(),
            ),
            (builtin_admin_state_path(dir), r#"{"was_disabled":false,"planted":true}"#.to_string()),
            (uac_state_path(dir), r#"{"previous_consent_prompt_behavior_user":5,"planted":true}"#.to_string()),
        ];
        for (path, text) in &files {
            write_at(path, text);
        }
        for _ in 0..3 {
            execute_contract_tick(&sys).unwrap();
            release_self_control_contracts_on_ab_off(&sys).unwrap();
            assert!(execute_contract_release(&sys, "carol", &ContractAuthorization::Expired).is_err());
            assert!(!execute_contract_status(&sys, "carol").unwrap().0.active);
        }
        {
            let st = sys.state.lock();
            assert_eq!(st.admin_members, admins);
            assert!(st.builtin_admin_disabled, "built-in Administrator stays off");
        }
        assert_eq!(sys.reg_get_dword(UAC_POLICY_SUBKEY, UAC_CONSENT_PROMPT_BEHAVIOR_USER).unwrap(), Some(3));
        for (path, text) in &files {
            assert_eq!(&std::fs::read_to_string(untrusted(path)).unwrap(), text, "kept as evidence");
        }
        assert_eq!(tamper_count(dir), files.len(), "one line per file, not one per tick");
        for d in [contract_dir(dir), contract_users_dir(dir), contract_system_dir(dir)] {
            assert!(sys.secured.lock().contains(&d), "{} taken over", d.display());
        }
    }

    #[test]
    fn planted_files_in_the_real_slots_do_not_change_what_the_contract_restores() {
        let tmp = TempDirGuard::new("chronos_win_planted_slot");
        let dir = tmp.path();
        let sys = FakeWinAdminSystem::new(dir.to_path_buf(), base_fake_state());
        let mut before = sys.state.lock().admin_members.clone();
        write_at(&user_state_path(dir, "alice"), &PLANTED_STATE.replace("\"user\":\"carol\"", "\"user\":\"alice\""));
        write_at(&system_account_path(dir, "carol"), r#"{"key":"carol","member_names":["WINPC\\carol"],"planted":true}"#);
        write_at(&builtin_admin_state_path(dir), r#"{"was_disabled":true,"planted":true}"#);
        write_at(&uac_state_path(dir), r#"{"previous_consent_prompt_behavior_user":5,"planted":true}"#);
        write_at(&pending_logoff_path(dir), r#"{"scheduled_at_utc":0,"logoff_at_utc":1,"planted":true,
            "sessions":[{"session_id":3,"username":"carol","logon_time":300}]}"#);

        assert_eq!(process_pending_logoffs(&sys).unwrap(), None);
        execute_contract_apply(&sys, "alice", ContractMode::SelfControl, Some(2_000), None).unwrap();
        assert!(sys.secured.lock().contains(&contract_users_dir(dir)));
        sys.state.lock().now_utc = 1_060;
        process_pending_logoffs(&sys).unwrap();
        sys.state.lock().now_utc = 2_000;
        execute_contract_tick(&sys).unwrap();

        let st = sys.state.lock();
        let mut after = st.admin_members.clone();
        before.sort();
        after.sort();
        assert_eq!(after, before);
        assert!(!st.builtin_admin_disabled);
        assert!(!st.logged_off_sessions.contains(&3));
        let uac = (UAC_POLICY_SUBKEY.to_ascii_lowercase(), UAC_CONSENT_PROMPT_BEHAVIOR_USER.to_ascii_lowercase());
        assert_eq!(st.dword_reg.get(&uac), Some(&3));
    }

    /// Exact files written by v1.3.1-rc.1, whose service runs as LocalSystem: owner SYSTEM or Administrators.
    #[test]
    fn contract_saved_by_rc1_keeps_holding_and_gives_admin_back_at_the_end() {
        let tmp = TempDirGuard::new("chronos_win_rc1_contract");
        let dir = tmp.path();
        let mut init = base_fake_state();
        init.admin_members = vec!["WINPC\\Administrador".into(), "WINPC\\bob".into()]; // bob put back by hand
        init.builtin_admin_disabled = true;
        let sys = FakeWinAdminSystem::new(dir.to_path_buf(), init);
        sys.reg_set_dword(UAC_POLICY_SUBKEY, UAC_CONSENT_PROMPT_BEHAVIOR_USER, 0).unwrap();
        write_at(
            &user_state_path(dir, "alice"),
            r#"{"user":"alice","mode":"SELF_CONTROL","until_utc":2000,"applied_at_utc":900,"was_admin_member":true,
                "original_member_names":["WINPC\\alice"],"added_to_users_members":[],"failed_release_attempts":0}"#,
        );
        write_at(
            &system_account_path(dir, "bob"),
            r#"{"key":"bob","member_names":["WINPC\\bob"],"added_to_users_members":[]}"#,
        );
        write_at(&builtin_admin_state_path(dir), r#"{"was_disabled":false}"#);
        write_at(&uac_state_path(dir), r#"{"previous_consent_prompt_behavior_user":3}"#);

        execute_contract_tick(&sys).unwrap();
        assert_eq!(sys.state.lock().admin_members, vec!["WINPC\\Administrador".to_string()], "still enforced");
        assert!(execute_contract_status(&sys, "alice").unwrap().0.active);

        sys.state.lock().now_utc = 2_000;
        execute_contract_tick(&sys).unwrap();
        let st = sys.state.lock();
        for who in ["WINPC\\alice", "WINPC\\bob"] {
            assert!(st.admin_members.iter().any(|m| m == who), "{who} admin again");
        }
        assert!(!st.builtin_admin_disabled);
        assert_eq!(tamper_count(dir), 0);
    }

    #[test]
    fn a_contract_that_cannot_be_read_right_now_gives_nobody_admin() {
        let tmp = TempDirGuard::new("chronos_win_unreadable");
        let sys = FakeWinAdminSystem::new(tmp.path().to_path_buf(), base_fake_state());
        execute_contract_apply(&sys, "alice", ContractMode::SelfControl, Some(9_000), None).unwrap();
        let held = sys.state.lock().admin_members.clone();
        sys.fail_owner_read.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(execute_contract_tick(&sys).is_err());
        assert_eq!(sys.state.lock().admin_members, held);
        assert!(sys.is_builtin_admin_disabled().unwrap());
        assert_eq!(tamper_count(tmp.path()), 0, "a passing error is not tampering");
        sys.fail_owner_read.store(false, std::sync::atomic::Ordering::Relaxed);
        sys.state.lock().now_utc = 9_000;
        execute_contract_tick(&sys).unwrap();
        assert!(sys.state.lock().admin_members.iter().any(|m| m == "WINPC\\alice"));
    }

    #[test]
    fn only_system_and_administrators_are_trusted_owners() {
        assert!(is_trusted_owner("S-1-5-18"));
        assert!(is_trusted_owner("S-1-5-32-544"));
        for sid in ["", "S-1-5-32-545", "S-1-5-21-1-2-3-500", "S-1-5-21-1-2-3-1001", "S-1-5-19", "S-1-5-180"] {
            assert!(!is_trusted_owner(sid), "{sid}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn contract_folder_replaced_by_a_link_is_not_followed() {
        let tmp = TempDirGuard::new("chronos_win_link");
        let target = tmp.path().join("elsewhere");
        std::fs::create_dir_all(&target).unwrap();
        std::os::unix::fs::symlink(&target, contract_dir(tmp.path())).unwrap();
        let sys = FakeWinAdminSystem::new(tmp.path().to_path_buf(), base_fake_state());
        execute_contract_apply(&sys, "alice", ContractMode::SelfControl, Some(2_000), None).unwrap();
        assert_eq!(std::fs::read_dir(&target).unwrap().count(), 0);
        assert!(!contract_dir(tmp.path()).symlink_metadata().unwrap().file_type().is_symlink());
        assert!(user_state_path(tmp.path(), "alice").is_file());
    }

    #[test]
    fn windows_admin_contract_trait_works_with_mock_system() {
        let tmp = TempDirGuard::new("chronos_win_trait");
        let sys = Arc::new(FakeWinAdminSystem::new(tmp.path().to_path_buf(), base_fake_state()));
        let contract = WindowsAdminContract::with_system(sys.clone());
        assert!(contract.is_supported());

        let artifacts = contract.apply(Some(2_000), ContractMode::SelfControl).unwrap();
        assert_eq!(artifacts.user, "alice");
        assert_eq!(artifacts.original_groups, vec!["Administrators"]);
        assert!(artifacts.lock_root);
        assert!(artifacts
            .system_groups
            .iter()
            .any(|(acc, _)| acc == "bob"));

        // Execute apply, check status(), then release() plan.
        execute_contract_apply(
            sys.as_ref(),
            "alice",
            ContractMode::SelfControl,
            Some(2_000),
            None,
        )
        .unwrap();
        let st = contract.status().unwrap();
        assert!(st.active);
        assert!(!st.expired);
        assert_eq!(st.mode, Some(ContractMode::SelfControl));
        assert_eq!(st.remaining_seconds, 1_000);

        sys.state.lock().now_utc = 2_000;
        let plan = contract.release(&ContractAuthorization::Expired).unwrap();
        assert_eq!(plan.restore_groups, vec!["Administrators"]);
        assert!(plan.unlock_root);
        assert!(!plan.restore_system_groups.is_empty());
    }

    #[test]
    fn lockout_t1_user_only_in_administrators_gets_added_to_users_before_admin_removal() {
        let tmp = TempDirGuard::new("chronos_win_lockout_t1");
        let mut init = base_fake_state();
        init.users.push(WinLocalUser {
            username: "daniel".to_string(),
            rid: 1004,
            disabled: false,
            sid: Some("S-1-5-21-1-2-3-1004".to_string()),
        });
        init.admin_members = vec!["WINPC\\daniel".to_string(), "WINPC\\Administrador".to_string()];
        init.users_members = vec![]; // daniel is ONLY in Administrators, NOT in Users
        let sys = FakeWinAdminSystem::new(tmp.path().to_path_buf(), init);

        execute_contract_apply(&sys, "daniel", ContractMode::SelfControl, Some(2_000), None)
            .expect("apply should succeed after adding daniel to Users");

        let st = sys.state.lock();
        assert!(
            st.users_members.iter().any(|m| accounts_match(m, "daniel")),
            "daniel must be in Users (S-1-5-32-545) after contract apply"
        );
        assert!(
            !st.admin_members.iter().any(|m| accounts_match(m, "daniel")),
            "daniel must be removed from Administrators"
        );
    }

    #[test]
    fn lockout_t2_failure_adding_to_users_aborts_contract_with_administrators_intact() {
        let tmp = TempDirGuard::new("chronos_win_lockout_t2");
        let mut init = base_fake_state();
        init.users.push(WinLocalUser {
            username: "daniel".to_string(),
            rid: 1004,
            disabled: false,
            sid: Some("S-1-5-21-1-2-3-1004".to_string()),
        });
        init.admin_members = vec!["WINPC\\daniel".to_string(), "WINPC\\Administrador".to_string()];
        init.users_members = vec![];
        init.fail_next_add_users_member = Some("WINPC\\daniel".to_string());
        let sys = FakeWinAdminSystem::new(tmp.path().to_path_buf(), init);

        let err = execute_contract_apply(&sys, "daniel", ContractMode::SelfControl, Some(2_000), None)
            .unwrap_err();
        assert!(!err.is_empty());

        let st = sys.state.lock();
        assert!(
            st.admin_members.iter().any(|m| accounts_match(m, "daniel")),
            "Administrators must remain intact when adding to Users fails"
        );
        assert!(!user_state_path(tmp.path(), "daniel").exists());
    }

    #[test]
    fn lockout_t3_user_already_in_users_and_administrators_stays_in_users_after_release() {
        let tmp = TempDirGuard::new("chronos_win_lockout_t3");
        let init = base_fake_state();
        let sys = FakeWinAdminSystem::new(tmp.path().to_path_buf(), init);

        execute_contract_apply(&sys, "alice", ContractMode::SelfControl, Some(2_000), None)
            .unwrap();
        {
            let st = sys.state.lock();
            assert!(!st.admin_members.iter().any(|m| accounts_match(m, "alice")));
            assert!(st.users_members.iter().any(|m| accounts_match(m, "alice")));
        }

        sys.state.lock().now_utc = 2_000;
        execute_contract_release(&sys, "alice", &ContractAuthorization::Expired).unwrap();

        let st = sys.state.lock();
        assert!(st.admin_members.iter().any(|m| accounts_match(m, "alice")));
        assert!(
            st.users_members.iter().any(|m| accounts_match(m, "alice")),
            "alice was already in Users and must remain in Users after release"
        );
    }

    #[test]
    fn lockout_t7_release_after_guard_restart_restores_exact_groups_from_saved_state() {
        let tmp = TempDirGuard::new("chronos_win_lockout_t7");
        let mut init = base_fake_state();
        init.users.push(WinLocalUser {
            username: "daniel".to_string(),
            rid: 1004,
            disabled: false,
            sid: Some("S-1-5-21-1-2-3-1004".to_string()),
        });
        // daniel ONLY in Administrators; alice in BOTH Users and Administrators.
        init.admin_members = vec![
            "WINPC\\daniel".to_string(),
            "WINPC\\alice".to_string(),
            "WINPC\\Administrador".to_string(),
        ];
        init.users_members = vec!["WINPC\\alice".to_string()];

        let post_apply_admins;
        let post_apply_users;
        {
            let sys = FakeWinAdminSystem::new(tmp.path().to_path_buf(), init);
            execute_contract_apply(&sys, "daniel", ContractMode::SelfControl, Some(2_000), None)
                .unwrap();

            let st = sys.state.lock();
            assert!(!st.admin_members.iter().any(|m| accounts_match(m, "daniel")));
            assert!(!st.admin_members.iter().any(|m| accounts_match(m, "alice")));
            assert!(st.users_members.iter().any(|m| accounts_match(m, "daniel")));
            assert!(st.users_members.iter().any(|m| accounts_match(m, "alice")));
            post_apply_admins = st.admin_members.clone();
            post_apply_users = st.users_members.clone();
        }

        // Simulate full guard process restart: brand new FakeWinAdminSystem reading only saved disk state.
        let mut restarted_state = base_fake_state();
        restarted_state.now_utc = 2_000;
        restarted_state.admin_members = post_apply_admins;
        restarted_state.users_members = post_apply_users;
        restarted_state.builtin_admin_disabled = true;
        let restarted_sys = FakeWinAdminSystem::new(tmp.path().to_path_buf(), restarted_state);

        execute_contract_release(&restarted_sys, "daniel", &ContractAuthorization::Expired)
            .unwrap();

        let st = restarted_sys.state.lock();
        assert!(st.admin_members.iter().any(|m| accounts_match(m, "daniel")));
        assert!(st.admin_members.iter().any(|m| accounts_match(m, "alice")));
        assert!(
            !st.users_members.iter().any(|m| accounts_match(m, "daniel")),
            "daniel was not originally in Users; release must restore only original groups"
        );
        assert!(
            st.users_members.iter().any(|m| accounts_match(m, "alice")),
            "alice was already in Users; release must keep alice in Users"
        );
    }

    #[test]
    fn contract_user_t5_rejects_machine_service_and_blank_usernames() {
        let tmp = TempDirGuard::new("chronos_win_user_t5");
        let init = base_fake_state();
        let initial_admins = init.admin_members.clone();
        let initial_users = init.users_members.clone();
        let sys = FakeWinAdminSystem::new(tmp.path().to_path_buf(), init);

        for bad in [
            "DWU$",
            "WORKGROUP\\DWU$",
            "pc$",
            "",
            "   ",
            "SYSTEM",
            "NT AUTHORITY\\SYSTEM",
            "LOCAL SERVICE",
            "LOCALSERVICE",
            "NETWORK SERVICE",
            "NETWORKSERVICE",
            "NT SERVICE\\chronos-guard",
        ] {
            assert!(
                validate_windows_username(bad).is_err(),
                "validate_windows_username({bad:?}) should fail"
            );
            assert!(
                execute_contract_apply(&sys, bad, ContractMode::SelfControl, Some(2_000), None)
                    .is_err(),
                "execute_contract_apply({bad:?}) should fail"
            );
            assert!(
                execute_contract_status(&sys, bad).is_err(),
                "execute_contract_status({bad:?}) should fail"
            );
            assert!(
                execute_contract_release(&sys, bad, &ContractAuthorization::AntiCheatDisabled)
                    .is_err(),
                "execute_contract_release({bad:?}) should fail"
            );
        }

        let st = sys.state.lock();
        assert_eq!(st.admin_members, initial_admins);
        assert_eq!(st.users_members, initial_users);
    }

    #[test]
    fn windows_contract_parity_fail_closed_and_trusted_clock() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = TempDirGuard::new("chronos_win_parity_cll");
        let store = tmp.path();
        let empty_users = store.join("empty_users");
        std::fs::create_dir_all(&empty_users).unwrap();
        let _roots = super::super::guard::DbRootsGuard::isolated_empty(&empty_users);

        // 1. Missing ab_state.json + NoDatabase -> None (fail-closed, never Some(false)).
        assert_eq!(resolve_win_contract_anti_cheat_active(store, 2_000), None);

        // 2. Corrupt ab_state.json -> None (fail-closed).
        std::fs::write(
            store.join(super::super::guard::AB_STATE_FILE_NAME),
            b"{corrupt-ab-state",
        )
        .unwrap();
        assert_eq!(resolve_win_contract_anti_cheat_active(store, 2_000), None);

        // 3. Valid OFF ab_state.json -> Some(false); NUKE unexpired vs expired uses passed now_utc.
        std::fs::write(
            store.join(super::super::guard::AB_STATE_FILE_NAME),
            r#"{"mode":"NUKE","nuke_until_utc":2000,"updated_at_utc":1000}"#,
        )
        .unwrap();
        assert_eq!(
            resolve_win_contract_anti_cheat_active(store, 1_999),
            Some(true)
        );
        assert_eq!(
            resolve_win_contract_anti_cheat_active(store, 2_000),
            Some(false)
        );

        // 4. clock_state.json negative offset compensates jumped wall clock for Nuke expiry.
        std::fs::write(
            store.join(crate::trusted_time::WINDOWS_CLOCK_STATE_FILE),
            r#"{"offset":-86400,"last_wall":87500,"last_trusted":1100,"last_uptime":10.0,"boot_id":"b1","last_network_check":0}"#,
        )
        .unwrap();
        let trusted = resolve_win_contract_trusted_now_at(store, 87_500);
        assert_eq!(trusted, 1_100);
        assert_eq!(
            resolve_win_contract_anti_cheat_active(store, trusted),
            Some(true)
        );

        // 5. execute_contract_tick with is_anti_cheat_active == None keeps the contract!
        let mut init = base_fake_state();
        init.anti_cheat_active = None;
        let sys = FakeWinAdminSystem::new(store.to_path_buf(), init);
        execute_contract_apply(&sys, "alice", ContractMode::SelfControl, None, None).unwrap();
        {
            let mut st = sys.state.lock();
            st.now_utc = 2_000;
        }
        execute_contract_tick(&sys).unwrap();
        assert!(
            execute_contract_status(&sys, "alice").unwrap().0.active,
            "Windows contract must stay active when is_anti_cheat_active is None"
        );
        assert!(
            execute_contract_release(&sys, "alice", &ContractAuthorization::AntiCheatDisabled)
                .is_err(),
            "Windows release must refuse when is_anti_cheat_active is None"
        );
    }
}
