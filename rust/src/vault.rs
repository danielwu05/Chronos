//! Root-owned vault (layered anti-cheat).
//!
//! `chronos_vault sync` runs as root (from the guard, every 5 s). It mirrors the
//! protected part of the user's database into `/var/lib/chronos/vault/<user>/state.json`
//! and, while anti-cheat is active, reverts any change the app itself would refuse
//! (turning anti-cheat off without the challenge, deleting/loosening rules, lowering
//! usage, turning filters off, ...). It also keeps the daemon/autostart alive, tracks the
//! trusted clock, and appends every tampering attempt to `tamper.log`.

use crate::trusted_time::{self, ClockState};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub use crate::rules_vault::*;


#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VaultState {
    #[serde(default)]
    pub snapshot: Snapshot,
    #[serde(default)]
    pub clock: ClockState,
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    #[serde(default)]
    pub updated_at: i64,
}

// ---------------------------------------------------------------------------
// Paths

pub fn env_override_for(
    is_dev: bool,
    is_test: bool,
    val: Option<std::ffi::OsString>,
) -> Option<std::ffi::OsString> {
    let v = val.filter(|s| !s.is_empty())?;
    if is_dev || is_test {
        Some(v)
    } else {
        None
    }
}

/// Returns a vault/guard environment override only in dev or test builds
/// (and never in locked release contexts such as root or `/usr/local/lib/chronos/`).
/// In release builds, returns `None` and logs once to stderr if set.
pub fn env_override(name: &str) -> Option<std::ffi::OsString> {
    let val = std::env::var_os(name);
    let locked = crate::profile::is_locked_release();
    let out = env_override_for(
        !locked && crate::profile::is_dev(),
        !locked && cfg!(test),
        val.clone(),
    );
    if out.is_none() && val.as_ref().is_some_and(|s| !s.is_empty()) {
        static LOGGED: std::sync::Once = std::sync::Once::new();
        LOGGED.call_once(|| {
            eprintln!("[vault] ignoring {name} in release profile");
        });
    }
    out
}

pub fn vault_root_for(
    is_dev: bool,
    is_test: bool,
    vault_env: Option<std::ffi::OsString>,
) -> PathBuf {
    env_override_for(is_dev, is_test, vault_env)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/var/lib/chronos/vault"))
}

pub fn vault_root() -> PathBuf {
    vault_root_for(
        crate::profile::is_dev(),
        cfg!(test),
        env_override("CHRONOS_VAULT_DIR"),
    )
}

pub fn user_dir(user: &str) -> PathBuf {
    vault_root().join(user)
}

pub fn state_path(user: &str) -> PathBuf {
    user_dir(user).join("state.json")
}

pub fn tamper_log_path(user: &str) -> PathBuf {
    user_dir(user).join("tamper.log")
}

pub fn cloud_dir_for(
    is_dev: bool,
    is_test: bool,
    cloud_env: Option<std::ffi::OsString>,
    vault_env: Option<std::ffi::OsString>,
) -> PathBuf {
    if let Some(d) = env_override_for(is_dev, is_test, cloud_env) {
        return PathBuf::from(d);
    }
    if let Some(v) = env_override_for(is_dev, is_test, vault_env) {
        return PathBuf::from(v)
            .parent()
            .unwrap_or_else(|| Path::new("/var/lib/chronos"))
            .join("cloud");
    }
    PathBuf::from("/var/lib/chronos/cloud")
}

/// Root-owned directory for privileged cloud credentials (`/var/lib/chronos/cloud` by default).
pub fn cloud_dir() -> PathBuf {
    cloud_dir_for(
        crate::profile::is_dev(),
        cfg!(test),
        env_override("CHRONOS_CLOUD_DIR"),
        env_override("CHRONOS_VAULT_DIR"),
    )
}

pub fn cloud_account_path(user: &str) -> PathBuf {
    let clean = user.trim();
    let dir_name = if clean.is_empty() { "default" } else { clean };
    cloud_dir().join(dir_name).join("cloud_account.json")
}

pub fn guard_socket_path_for(
    is_dev: bool,
    is_test: bool,
    socket_env: Option<std::ffi::OsString>,
    vault_env: Option<std::ffi::OsString>,
) -> PathBuf {
    if let Some(p) = env_override_for(is_dev, is_test, socket_env) {
        return PathBuf::from(p);
    }
    if let Some(v) = env_override_for(is_dev, is_test, vault_env) {
        return PathBuf::from(v)
            .parent()
            .unwrap_or_else(|| Path::new("/run/chronos"))
            .join("guard.sock");
    }
    PathBuf::from("/run/chronos/guard.sock")
}

pub fn guard_socket_path() -> PathBuf {
    guard_socket_path_for(
        crate::profile::is_dev(),
        cfg!(test),
        env_override("CHRONOS_GUARD_SOCKET"),
        env_override("CHRONOS_VAULT_DIR"),
    )
}

/// Login name of the current (non-root) process.
pub fn current_user() -> String {
    for var in ["USER", "LOGNAME"] {
        if let Ok(v) = std::env::var(var) {
            if !v.trim().is_empty() {
                return v;
            }
        }
    }
    std::env::var("HOME")
        .ok()
        .and_then(|h| Path::new(&h).file_name().map(|n| n.to_string_lossy().to_string()))
        .unwrap_or_default()
}

pub fn read_state(user: &str) -> Option<VaultState> {
    let path = state_path(user);
    if let Some(state) = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()) {
        return Some(state);
    }
    // Danificado (não ausente): vale a cópia até o guard consertar.
    std::fs::symlink_metadata(&path).ok()?;
    read_vault_file(&path.with_file_name(STATE_BACKUP)).ok().flatten()
}

/// Vault state for the current user (read by the engine for the clock offset).
pub fn read_published_state() -> Option<VaultState> {
    if env_override("CHRONOS_VAULT_DIR").is_none() && (crate::profile::is_dev() || cfg!(test)) {
        return None;
    }
    let user = current_user();
    if user.is_empty() {
        return None;
    }
    read_state(&user)
}

/// Evaluates protection state (`"ab:<fim_utc>" | "parental" | "none" | "unknown"`) from a
/// vault `state.json` file without opening the SQLite database.
pub fn protection_state_from_vault_file(path: &Path, now_override: Option<i64>) -> String {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return "none".to_string(),
        Err(_) => return "unknown".to_string(),
    };
    let Ok(state) = serde_json::from_str::<VaultState>(&text) else {
        return "unknown".to_string();
    };
    let now = now_override
        .unwrap_or_else(|| crate::trusted_time::system_now_secs() + state.clock.offset);
    if anti_cheat_active(&state.snapshot, now) {
        if cfg(&state.snapshot, "anti_cheat_mode") == "NUKE" {
            let until = cfg(&state.snapshot, "anti_cheat_nuke_until_utc")
                .parse::<i64>()
                .unwrap_or(0);
            return format!("ab:{until}");
        }
        return "ab:0".to_string();
    }
    if parental(&state.snapshot) && !cfg(&state.snapshot, "device_role").eq_ignore_ascii_case("PARENT") {
        return "parental".to_string();
    }
    "none".to_string()
}

/// Reads Linux protection state outside the SQLite database (`state.json` in the root vault).
pub fn protection_state_outside_db() -> String {
    if env_override("CHRONOS_VAULT_DIR").is_none() && (crate::profile::is_dev() || cfg!(test)) {
        return "none".to_string();
    }
    let user = current_user();
    if user.is_empty() {
        return "unknown".to_string();
    }
    protection_state_from_vault_file(&state_path(&user), None)
}

fn write_state(user: &str, state: &VaultState) -> Result<(), String> {
    write_state_in(&user_dir(user), state)
}

/// Cópia do `state.json`, gravada antes dele: se um dos dois se perder, o outro mantém a proteção.
const STATE_BACKUP: &str = "state.json.bak";

fn write_state_in(dir: &Path, state: &VaultState) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let bytes = serde_json::to_vec_pretty(state).map_err(|e| e.to_string())?;
    let backup = dir.join(STATE_BACKUP);
    if write_state_file(&backup, &bytes).is_err() {
        // Cópia velha é pior que nenhuma: poderia trazer de volta um contrato já encerrado.
        let _ = std::fs::remove_file(&backup);
    }
    let path = dir.join("state.json");
    if std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()) {
        let _ = std::fs::remove_dir_all(&path);
    }
    write_state_file(&path, &bytes)
}

fn write_state_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let tmp = PathBuf::from(format!("{}.tmp", path.display()));
    let written = std::fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(bytes)?;
        crate::sync::keys::sync_file(&f)
    });
    if let Err(e) = written.and_then(|()| std::fs::rename(&tmp, path)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    crate::sync::keys::sync_parent_dir(path);
    Ok(())
}

/// Estado do cofre para decidir (rodada do guard, desligar o Anti-Burla).
#[derive(Debug)]
struct LoadedVault {
    state: VaultState,
    /// Instalação nova: ainda não havia cofre.
    first_run: bool,
    /// Motivo, quando o `state.json` existia (ou deveria existir) e não pôde ser usado.
    damage: Option<String>,
}

/// Lê um arquivo do cofre: `Ok(None)` só quando ele não existe; ilegível, vazio, truncado, de tipo errado ou
/// trocado por link é `Err`.
fn read_vault_file(path: &Path) -> Result<Option<VaultState>, String> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("cofre");
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{name} ilegível: {e}")),
        Ok(m) if !m.is_file() => return Err(format!("{name} não é um arquivo comum")),
        Ok(_) => {}
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("{name} ilegível: {e}"))?;
    let state: VaultState = serde_json::from_str(&text).map_err(|e| format!("{name} corrompido: {e}"))?;
    if state.updated_at == 0 {
        // Todo cofre gravado tem data: sem ela o conteúdo se perdeu.
        return Err(format!("{name} corrompido: sem data de gravação"));
    }
    Ok(Some(state))
}

/// Carrega o cofre de `dir`. Só é primeira execução quando não há nem `state.json` nem a cópia. Danificado: vale a
/// cópia, depois o banco (`read_db`); sem nenhuma fonte, recusa e deixa o arquivo como está (falha fechada).
fn load_vault_in(dir: &Path, read_db: impl FnOnce() -> Result<Snapshot, String>) -> Result<LoadedVault, String> {
    let main = read_vault_file(&dir.join("state.json"));
    if let Ok(Some(state)) = main {
        return Ok(LoadedVault { state, first_run: false, damage: None });
    }
    let backup = read_vault_file(&dir.join(STATE_BACKUP));
    let why = match (&main, &backup) {
        (Ok(_), Ok(None)) => {
            return Ok(LoadedVault { state: VaultState::default(), first_run: true, damage: None });
        }
        (Err(e), _) => e.clone(),
        (Ok(_), _) => "state.json apagado".to_string(),
    };
    if let Ok(Some(state)) = backup {
        return Ok(LoadedVault { state, first_run: false, damage: Some(format!("{why}; restaurado da cópia do cofre")) });
    }
    match read_db() {
        Ok(snapshot) => Ok(LoadedVault {
            state: VaultState { snapshot, ..Default::default() },
            first_run: false,
            damage: Some(format!("{why}; refeito a partir do banco")),
        }),
        Err(e) => Err(format!("{why}; sem cópia e sem banco legível ({e})")),
    }
}

/// Carrega o cofre de `user` e registra o dano, se houver.
fn load_vault(user: &str, info: &UserInfo, db_path: &Path) -> Result<LoadedVault, String> {
    let dir = user_dir(user);
    let now = trusted_time::system_now_secs();
    let loaded = load_vault_in(&dir, || {
        if !verify_user_db_not_symlink(&info.home, db_path)? {
            return Err("banco ausente".into());
        }
        let conn = open_user_db(db_path, false)?;
        let _ = conn.busy_timeout(std::time::Duration::from_millis(2000));
        read_snapshot(&conn, now).map_err(|e| e.to_string())
    });
    match &loaded {
        Ok(LoadedVault { damage: Some(why), .. }) | Err(why) => note_vault_damage_in(&dir, now, why),
        Ok(_) => {}
    }
    loaded
}

/// Guarda o arquivo ruim em `state.json.corrupt` e registra no `tamper.log`, uma vez por dano (o guard volta aqui a
/// cada 5 s). O original fica no lugar até ser regravado: tirá-lo faria parecer instalação nova.
fn note_vault_damage_in(dir: &Path, at: i64, why: &str) {
    let mut bad = dir.join("state.json");
    if std::fs::symlink_metadata(&bad).is_err() {
        bad = dir.join(STATE_BACKUP);
    }
    let aside = dir.join("state.json.corrupt");
    let meta = |p: &Path| std::fs::symlink_metadata(p).ok();
    let content = |p: &Path| match meta(p) {
        Some(m) if m.is_file() => std::fs::read(p).ok(),
        _ => None,
    };
    if let (Some(b), Some(a)) = (meta(&bad), meta(&aside)) {
        let newer = matches!((a.modified(), b.modified()), (Ok(a), Ok(b)) if a >= b);
        if newer && a.file_type() == b.file_type() && content(&bad) == content(&aside) {
            return;
        }
        let _ = if a.is_dir() { std::fs::remove_dir(&aside) } else { std::fs::remove_file(&aside) };
    }
    if let Some(b) = meta(&bad) {
        let _ = if b.is_dir() {
            std::fs::create_dir(&aside)
        } else if b.file_type().is_symlink() {
            std::fs::read_link(&bad).and_then(|t| std::os::unix::fs::symlink(t, &aside))
        } else if let Some(bytes) = content(&bad) {
            std::fs::write(&aside, bytes)
        } else {
            std::fs::hard_link(&bad, &aside)
        };
    }
    let _ = log_tamper_to(&dir.join("tamper.log"), at, "vault_state_corrupt", why);
}

// ---------------------------------------------------------------------------
// Tamper log

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TamperEvent {
    pub at: i64,
    pub kind: String,
    pub detail: String,
}

pub fn local_tamper_log_path() -> PathBuf {
    crate::profile::data_dir().join("tamper.log")
}

pub fn log_tamper_to(path: &Path, at: i64, kind: &str, detail: &str) -> bool {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let line = serde_json::to_string(&TamperEvent { at, kind: kind.to_string(), detail: detail.to_string() })
        .unwrap_or_default();
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        return writeln!(f, "{line}").is_ok();
    }
    false
}

pub fn log_tamper(user: &str, at: i64, kind: &str, detail: &str) {
    let primary = tamper_log_path(user);
    if !log_tamper_to(&primary, at, kind, detail) {
        let fallback = local_tamper_log_path();
        if fallback != primary {
            let _ = log_tamper_to(&fallback, at, kind, detail);
        }
    }
}

pub fn read_tamper_events_from(path: &Path, limit: usize) -> Vec<TamperEvent> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut out: Vec<TamperEvent> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    out.reverse();
    out.truncate(limit);
    out
}

/// Latest tamper events (newest first).
pub fn read_tamper_events(user: &str, limit: usize) -> Vec<TamperEvent> {
    let primary = tamper_log_path(user);
    let mut out: Vec<TamperEvent> = std::fs::read_to_string(&primary)
        .ok()
        .map(|t| t.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
        .unwrap_or_default();
    if env_override("CHRONOS_VAULT_DIR").is_none() {
        let fallback = local_tamper_log_path();
        if fallback != primary {
            if let Ok(text) = std::fs::read_to_string(&fallback) {
                for ev in text.lines().filter_map(|l| serde_json::from_str::<TamperEvent>(l).ok()) {
                    if !out.contains(&ev) {
                        out.push(ev);
                    }
                }
            }
        }
    }
    out.reverse();
    out.truncate(limit);
    out
}

// ---------------------------------------------------------------------------
// Device sync keys (Ed25519 + X25519)

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, zeroize::Zeroize, zeroize::ZeroizeOnDrop)]
pub struct StoredDeviceKeys {
    pub ed25519_secret: [u8; 32],
    pub ed25519_public: [u8; 32],
    pub x25519_secret: [u8; 32],
    pub x25519_public: [u8; 32],
}

impl std::fmt::Debug for StoredDeviceKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredDeviceKeys")
            .field("ed25519_secret", &"<redacted>")
            .field("ed25519_public", &self.ed25519_public)
            .field("x25519_secret", &"<redacted>")
            .field("x25519_public", &self.x25519_public)
            .finish()
    }
}

pub fn device_keys_path(user: &str) -> PathBuf {
    user_dir(user).join("device_keys.json")
}

pub fn local_device_keys_path() -> PathBuf {
    crate::profile::data_dir().join("device_keys.json")
}

pub fn read_device_keys_from(path: &Path) -> Option<StoredDeviceKeys> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn unique_device_keys_tmp_path(path: &Path) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT_TID: AtomicU64 = AtomicU64::new(1);
    static SEQ: AtomicU64 = AtomicU64::new(1);
    thread_local! {
        static TID: u64 = NEXT_TID.fetch_add(1, Ordering::Relaxed);
    }
    let tid = TID.with(|id| *id);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("device_keys.json");
    let tmp_name = format!(".{name}.tmp.{pid}.{tid}.{seq}");
    match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.join(tmp_name),
        _ => PathBuf::from(tmp_name),
    }
}

pub fn write_device_keys_to(path: &Path, keys: &StoredDeviceKeys) -> Result<(), String> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
    }
    let mut payload = serde_json::to_vec_pretty(keys).map_err(|e| e.to_string())?;
    let mut opened = None;
    for _ in 0..16 {
        let candidate = unique_device_keys_tmp_path(path);
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&candidate) {
            Ok(file) => {
                opened = Some((candidate, file));
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                zeroize::Zeroize::zeroize(&mut payload);
                return Err(e.to_string());
            }
        }
    }
    let Some((tmp, mut file)) = opened else {
        zeroize::Zeroize::zeroize(&mut payload);
        return Err("falha ao criar arquivo temporário único para chaves".into());
    };

    let write_res = file.write_all(&payload).and_then(|()| crate::sync::keys::sync_file(&file));
    zeroize::Zeroize::zeroize(&mut payload);
    drop(file);
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(e) = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.to_string());
        }
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    crate::sync::keys::sync_parent_dir(path);
    Ok(())
}

pub fn load_device_keys(user: &str) -> Option<StoredDeviceKeys> {
    let primary = device_keys_path(user);
    if let Some(keys) = read_device_keys_from(&primary) {
        return Some(keys);
    }
    if env_override("CHRONOS_VAULT_DIR").is_none() {
        let fallback = local_device_keys_path();
        if fallback != primary {
            return read_device_keys_from(&fallback);
        }
    }
    None
}

pub fn save_device_keys(user: &str, keys: &StoredDeviceKeys) -> Result<(), String> {
    let primary = device_keys_path(user);
    match write_device_keys_to(&primary, keys) {
        Ok(()) => Ok(()),
        Err(err) => {
            if env_override("CHRONOS_VAULT_DIR").is_none() {
                let fallback = local_device_keys_path();
                if fallback != primary {
                    return write_device_keys_to(&fallback, keys);
                }
            }
            Err(err)
        }
    }
}


// ---------------------------------------------------------------------------
// System helpers (root side)

pub struct UserInfo {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
    pub home: PathBuf,
}

pub fn lookup_user(name: &str) -> Option<UserInfo> {
    let passwd = std::fs::read_to_string("/etc/passwd").ok()?;
    for line in passwd.lines() {
        let f: Vec<&str> = line.split(':').collect();
        if f.len() >= 6 && f[0] == name {
            return Some(UserInfo {
                name: name.to_string(),
                uid: f[2].parse().ok()?,
                gid: f[3].parse().ok()?,
                home: PathBuf::from(f[5]),
            });
        }
    }
    None
}

struct RawFdGuard(libc::c_int);

impl Drop for RawFdGuard {
    fn drop(&mut self) {
        if self.0 >= 0 {
            unsafe {
                libc::close(self.0);
            }
        }
    }
}

fn path_to_cstring(p: &std::ffi::OsStr) -> Result<std::ffi::CString, String> {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(p.as_bytes()).map_err(|_| "caminho contém NUL".to_string())
}

fn open_home_dir_no_follow(
    home: Option<&Path>,
    target_parent: &Path,
    create_missing: bool,
) -> Result<RawFdGuard, String> {
    if let Some(home_dir) = home {
        if let Ok(rel) = target_parent.strip_prefix(home_dir) {
            let c_home = path_to_cstring(home_dir.as_os_str())?;
            let home_fd = unsafe {
                libc::open(
                    c_home.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
                    0,
                )
            };
            if home_fd < 0 {
                return Err(format!(
                    "falha ao abrir HOME {}: {}",
                    home_dir.display(),
                    std::io::Error::last_os_error()
                ));
            }
            let mut cur = RawFdGuard(home_fd);
            for comp in rel.components() {
                match comp {
                    std::path::Component::CurDir => continue,
                    std::path::Component::Normal(name) => {
                        let c_name = path_to_cstring(name)?;
                        let flags = libc::O_RDONLY
                            | libc::O_DIRECTORY
                            | libc::O_NOFOLLOW
                            | libc::O_CLOEXEC;
                        let mut next = unsafe { libc::openat(cur.0, c_name.as_ptr(), flags, 0) };
                        if next < 0 {
                            let err = std::io::Error::last_os_error();
                            if create_missing && err.raw_os_error() == Some(libc::ENOENT) {
                                let dir_mode: libc::mode_t =
                                    if name == std::ffi::OsStr::new("ca") { 0o700 } else { 0o755 };
                                let mk = unsafe { libc::mkdirat(cur.0, c_name.as_ptr(), dir_mode) };
                                if mk < 0 {
                                    let mk_err = std::io::Error::last_os_error();
                                    if mk_err.raw_os_error() != Some(libc::EEXIST) {
                                        return Err(format!(
                                            "falha ao criar diretório {:?}: {mk_err}",
                                            name
                                        ));
                                    }
                                }
                                next = unsafe { libc::openat(cur.0, c_name.as_ptr(), flags, 0) };
                            }
                            if next < 0 {
                                return Err(format!(
                                    "falha ao abrir diretório {:?}: {}",
                                    name,
                                    std::io::Error::last_os_error()
                                ));
                            }
                        }
                        let next_guard = RawFdGuard(next);
                        if create_missing && name == std::ffi::OsStr::new("ca") {
                            let _ = unsafe { libc::fchmod(next_guard.0, 0o700) };
                        }
                        cur = next_guard;
                    }
                    _ => return Err("componente de caminho inválido".to_string()),
                }
            }
            return Ok(cur);
        }
        if create_missing {
            return Err(format!(
                "caminho {} fora do HOME {}",
                target_parent.display(),
                home_dir.display()
            ));
        }
    }
    let c_parent = path_to_cstring(target_parent.as_os_str())?;
    let fd = unsafe {
        libc::open(
            c_parent.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0,
        )
    };
    if fd < 0 {
        return Err(format!(
            "falha ao abrir diretório {}: {}",
            target_parent.display(),
            std::io::Error::last_os_error()
        ));
    }
    Ok(RawFdGuard(fd))
}

fn check_regular_or_missing(dir_fd: libc::c_int, c_name: &std::ffi::CStr) -> Result<(), String> {
    let probe = unsafe {
        libc::openat(
            dir_fd,
            c_name.as_ptr(),
            libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0,
        )
    };
    if probe < 0 {
        let err = std::io::Error::last_os_error();
        return match err.raw_os_error() {
            Some(libc::ENOENT) => Ok(()),
            Some(libc::ELOOP) => Err("link simbólico recusado no destino".to_string()),
            _ => Err(format!("falha ao inspecionar destino: {err}")),
        };
    }
    let _probe_guard = RawFdGuard(probe);
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(probe, &mut st) } != 0 {
        return Err(format!("fstat falhou: {}", std::io::Error::last_os_error()));
    }
    if (st.st_mode & libc::S_IFMT) != libc::S_IFREG {
        return Err("destino não é um arquivo regular".to_string());
    }
    Ok(())
}

/// Writes `bytes` to `path` as the unprivileged user, creating missing parent directories
/// inside `home` without ever following symlinks (`O_NOFOLLOW` on every dir and target).
pub fn user_write_no_follow(
    home: Option<&Path>,
    path: &Path,
    mode: u32,
    bytes: &[u8],
) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "caminho sem diretório pai".to_string())?;
    let file_name = path
        .file_name()
        .ok_or_else(|| "caminho sem nome de arquivo".to_string())?;
    let c_name = path_to_cstring(file_name)?;
    let dir_fd = open_home_dir_no_follow(home, parent, true)?;
    check_regular_or_missing(dir_fd.0, &c_name)?;

    let tmp_name = format!(".chronos.tmp.{}", std::process::id());
    let c_tmp = std::ffi::CString::new(tmp_name).map_err(|_| "tmp inválido".to_string())?;
    let mut tmp_fd = unsafe {
        libc::openat(
            dir_fd.0,
            c_tmp.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            mode as libc::mode_t,
        )
    };
    if tmp_fd < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EEXIST) {
        unsafe { libc::unlinkat(dir_fd.0, c_tmp.as_ptr(), 0) };
        tmp_fd = unsafe {
            libc::openat(
                dir_fd.0,
                c_tmp.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                mode as libc::mode_t,
            )
        };
    }
    if tmp_fd < 0 {
        return Err(format!(
            "falha ao criar arquivo temporário: {}",
            std::io::Error::last_os_error()
        ));
    }

    let write_result = (|| -> Result<(), String> {
        let tmp_guard = RawFdGuard(tmp_fd);
        let mut written = 0usize;
        while written < bytes.len() {
            let n = unsafe {
                libc::write(
                    tmp_guard.0,
                    bytes[written..].as_ptr().cast::<libc::c_void>(),
                    bytes.len() - written,
                )
            };
            if n < 0 {
                let err = std::io::Error::last_os_error();
                if err.raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                return Err(format!("falha ao escrever arquivo temporário: {err}"));
            }
            written += n as usize;
        }
        if unsafe { libc::fchmod(tmp_guard.0, mode as libc::mode_t) } != 0 {
            return Err(format!(
                "falha ao aplicar permissões: {}",
                std::io::Error::last_os_error()
            ));
        }
        let _ = unsafe { libc::fsync(tmp_guard.0) };
        Ok(())
    })();

    if let Err(e) = write_result {
        unsafe { libc::unlinkat(dir_fd.0, c_tmp.as_ptr(), 0) };
        return Err(e);
    }

    if let Err(e) = check_regular_or_missing(dir_fd.0, &c_name) {
        unsafe { libc::unlinkat(dir_fd.0, c_tmp.as_ptr(), 0) };
        return Err(e);
    }

    if unsafe { libc::renameat(dir_fd.0, c_tmp.as_ptr(), dir_fd.0, c_name.as_ptr()) } != 0 {
        let err = std::io::Error::last_os_error();
        unsafe { libc::unlinkat(dir_fd.0, c_tmp.as_ptr(), 0) };
        return Err(format!("falha ao renomear para {}: {err}", path.display()));
    }
    Ok(())
}

fn read_user_bytes_no_follow(home: &Path, path: &Path) -> Option<Vec<u8>> {
    const MAX_READ_BYTES: usize = 16 * 1024 * 1024;
    let parent = path.parent()?;
    let file_name = path.file_name()?;
    let c_name = path_to_cstring(file_name).ok()?;
    let dir_fd = open_home_dir_no_follow(Some(home), parent, false).ok()?;
    let fd = unsafe {
        libc::openat(
            dir_fd.0,
            c_name.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
            0,
        )
    };
    if fd < 0 {
        return None;
    }
    let fd_guard = RawFdGuard(fd);
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd_guard.0, &mut st) } != 0 {
        return None;
    }
    if (st.st_mode & libc::S_IFMT) != libc::S_IFREG {
        return None;
    }
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = unsafe { libc::read(fd_guard.0, buf.as_mut_ptr().cast::<libc::c_void>(), buf.len()) };
        if n < 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return None;
        }
        if n == 0 {
            break;
        }
        if out.len() + (n as usize) > MAX_READ_BYTES {
            return None;
        }
        out.extend_from_slice(&buf[..n as usize]);
    }
    Some(out)
}

fn read_user_string_no_follow(home: &Path, path: &Path) -> Option<String> {
    String::from_utf8(read_user_bytes_no_follow(home, path)?).ok()
}

fn open_user_db(path: &Path, rw: bool) -> Result<Connection, String> {
    let flags = if rw {
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW
    };
    Connection::open_with_flags(path, flags).map_err(|e| e.to_string())
}

fn verify_user_db_not_symlink(home: &Path, db: &Path) -> Result<bool, String> {
    let Some(parent) = db.parent() else {
        return Ok(false);
    };
    let Some(db_name) = db.file_name() else {
        return Ok(false);
    };
    let dir_fd = match open_home_dir_no_follow(Some(home), parent, false) {
        Ok(fd) => fd,
        Err(_) => return Ok(false),
    };
    let mut main_exists = false;
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut os = db_name.to_os_string();
        os.push(suffix);
        let c_name = path_to_cstring(&os)?;
        let probe = unsafe {
            libc::openat(
                dir_fd.0,
                c_name.as_ptr(),
                libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0,
            )
        };
        if probe < 0 {
            let err = std::io::Error::last_os_error();
            match err.raw_os_error() {
                Some(libc::ENOENT) => continue,
                Some(libc::ELOOP) => {
                    return Err(format!("link simbólico recusado em {}{suffix}", db.display()));
                }
                _ => return Err(format!("falha ao inspecionar {}{suffix}: {err}", db.display())),
            }
        }
        let _probe_guard = RawFdGuard(probe);
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstat(probe, &mut st) } != 0 {
            return Err(format!("fstat falhou: {}", std::io::Error::last_os_error()));
        }
        if (st.st_mode & libc::S_IFMT) != libc::S_IFREG {
            return Err(format!("caminho do banco não é arquivo regular: {}{suffix}", db.display()));
        }
        if suffix.is_empty() {
            main_exists = true;
        }
    }
    Ok(main_exists)
}

fn real_fchown(fd: libc::c_int, uid: u32, gid: u32) -> std::io::Result<()> {
    if unsafe { libc::fchown(fd, uid as libc::uid_t, gid as libc::gid_t) } != 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn chown_db_files_with(
    db: &Path,
    user: &UserInfo,
    fchown_fn: fn(libc::c_int, u32, u32) -> std::io::Result<()>,
) -> usize {
    let Some(parent) = db.parent() else {
        return 0;
    };
    let Some(db_name) = db.file_name() else {
        return 0;
    };
    let Ok(dir_fd) = open_home_dir_no_follow(Some(&user.home), parent, false) else {
        return 0;
    };
    let mut changed = 0usize;
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut os = db_name.to_os_string();
        os.push(suffix);
        let Ok(c_name) = path_to_cstring(&os) else {
            continue;
        };
        let fd = unsafe {
            libc::openat(
                dir_fd.0,
                c_name.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
                0,
            )
        };
        if fd < 0 {
            continue;
        }
        let fd_guard = RawFdGuard(fd);
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstat(fd_guard.0, &mut st) } != 0 {
            continue;
        }
        if (st.st_mode & libc::S_IFMT) != libc::S_IFREG {
            continue;
        }
        if fchown_fn(fd_guard.0, user.uid, user.gid).is_ok() {
            changed += 1;
        }
    }
    changed
}

fn chown_db_files(db: &Path, user: &UserInfo) {
    let _ = chown_db_files_with(db, user, real_fchown);
}

pub fn apply_user_identity(cmd: &mut std::process::Command, uid: u32, gid: u32) {
    use std::os::unix::process::CommandExt;
    cmd.uid(uid);
    cmd.gid(gid);
    unsafe {
        cmd.pre_exec(|| {
            if libc::geteuid() == 0 && libc::setgroups(0, std::ptr::null()) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

pub fn run_user_write_subprocess(
    exe: &Path,
    user: &UserInfo,
    path: &Path,
    bytes: &[u8],
    mode: u32,
    set_ids: fn(&mut std::process::Command, u32, u32),
) -> Result<(), String> {
    use std::io::Write;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("_user-write")
        .arg("--home")
        .arg(&user.home)
        .arg("--path")
        .arg(path)
        .arg("--mode")
        .arg(format!("{mode:o}"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    set_ids(&mut cmd, user.uid, user.gid);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("falha ao iniciar ajudante: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(bytes)
            .map_err(|e| format!("falha ao enviar bytes ao ajudante: {e}"))?;
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("falha ao aguardar ajudante: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() {
            format!("ajudante saiu com {}", out.status)
        } else {
            err
        });
    }
    Ok(())
}

#[cfg(test)]
type TestUserWriteObserver = Box<dyn FnMut(u32, u32, &Path, u32)>;

#[cfg(test)]
std::thread_local! {
    static TEST_USER_WRITE_OBSERVER: std::cell::RefCell<Option<TestUserWriteObserver>> =
        std::cell::RefCell::new(None);
}

#[cfg(not(test))]
fn write_user_bytes(user: &UserInfo, path: &Path, bytes: &[u8], mode: u32) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    run_user_write_subprocess(&exe, user, path, bytes, mode, apply_user_identity)
}

#[cfg(test)]
fn write_user_bytes(user: &UserInfo, path: &Path, bytes: &[u8], mode: u32) -> Result<(), String> {
    TEST_USER_WRITE_OBSERVER.with(|slot| {
        if let Some(cb) = slot.borrow_mut().as_mut() {
            cb(user.uid, user.gid, path, mode);
        }
    });
    user_write_no_follow(Some(&user.home), path, mode, bytes)
}

fn write_user_file(path: &Path, content: &str, user: &UserInfo) {
    let _ = write_user_bytes(user, path, content.as_bytes(), 0o644);
}

/// Atomically writes `bytes` inside the root-owned vault directory (`/var/lib/chronos/vault`).
fn write_vault_atomic_bytes(path: &Path, bytes: &[u8], mode: u32) -> bool {
    use std::os::unix::fs::PermissionsExt;
    if let Some(parent) = path.parent() {
        if std::fs::create_dir_all(parent).is_err() {
            return false;
        }
        if parent.file_name().and_then(|n| n.to_str()) == Some("ca") {
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
    }
    let tmp = PathBuf::from(format!("{}.tmp.{}", path.display(), std::process::id()));
    let written = std::fs::File::create(&tmp).and_then(|mut f| {
        std::io::Write::write_all(&mut f, bytes)?;
        crate::sync::keys::sync_file(&f)
    });
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode));
    if std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    crate::sync::keys::sync_parent_dir(path);
    true
}

fn user_systemctl(user: &str, args: &[&str]) -> Option<String> {
    let target = format!("{user}@");
    let out = std::process::Command::new("systemctl")
        .args(["--user", "-M", &target])
        .args(args)
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Watched user files: (vault key, path, required marker in the content).
fn watched_files(home: &Path) -> Vec<(&'static str, PathBuf, &'static str)> {
    vec![
        ("daemon_unit", home.join(".config/systemd/user").join(DAEMON_UNIT), "chronos_proxy"),
        ("autostart", home.join(".config/autostart/chronos.desktop"), "chronos_app"),
    ]
}

fn remove_vault_file(path: &Path) {
    let _ = std::fs::remove_file(path);
}

/// Mirrors `device_keys.json`, `sync_group.json`, and `ca/chronos-proxy-ca.{key,crt}`
/// into `vault_user_dir` (`0600`) and restores them to `user.home/.local/share/chronos`
/// when missing or (with `protected_runtime == true`) tampered.
pub fn sync_protected_keys(
    user: &UserInfo,
    vault_user_dir: &Path,
    protected_runtime: bool,
) -> Vec<(String, String)> {
    use std::os::unix::fs::PermissionsExt;
    const ENTRIES: &[(&str, &str, &str, u32)] = &[
        ("device_keys", ".local/share/chronos/device_keys.json", "device_keys.json", 0o600),
        ("sync_group", ".local/share/chronos/sync_group.json", "sync_group.json", 0o600),
        ("ca_key", ".local/share/chronos/ca/chronos-proxy-ca.key", "ca/chronos-proxy-ca.key", 0o600),
        ("ca_crt", ".local/share/chronos/ca/chronos-proxy-ca.crt", "ca/chronos-proxy-ca.crt", 0o644),
    ];

    let mut events = Vec::new();
    let mut device_keys_changed_without_ab = false;

    for &(kind, home_rel, vault_rel, home_mode) in ENTRIES {
        let home_path = user.home.join(home_rel);
        let vault_path = vault_user_dir.join(vault_rel);
        let home_bytes = read_user_bytes_no_follow(&user.home, &home_path).filter(|b| !b.is_empty());
        let vault_bytes = std::fs::read(&vault_path).ok().filter(|b| !b.is_empty());

        match (home_bytes, vault_bytes) {
            (Some(h), Some(v)) if h == v => {
                let _ = std::fs::set_permissions(&vault_path, std::fs::Permissions::from_mode(0o600));
            }
            (Some(h), Some(v)) => {
                if protected_runtime {
                    if write_user_bytes(user, &home_path, &v, home_mode).is_ok() {
                        events.push((
                            format!("{kind}_tampered"),
                            format!("{} alterado com proteção ativa; restaurado do cofre", home_path.display()),
                        ));
                    }
                } else if write_vault_atomic_bytes(&vault_path, &h, 0o600) && kind == "device_keys" {
                    device_keys_changed_without_ab = true;
                }
            }
            (Some(h), None) => {
                let _ = write_vault_atomic_bytes(&vault_path, &h, 0o600);
            }
            (None, Some(v)) => {
                if !protected_runtime && kind == "sync_group" && device_keys_changed_without_ab {
                    remove_vault_file(&vault_path);
                } else if write_user_bytes(user, &home_path, &v, home_mode).is_ok() && protected_runtime {
                    events.push((
                        format!("{kind}_removed"),
                        format!("{} apagado; restaurado do cofre", home_path.display()),
                    ));
                }
            }
            (None, None) => {}
        }
    }

    events
}

// ---------------------------------------------------------------------------
// Commands

pub struct SyncReport {
    pub violations: Vec<String>,
    pub events: Vec<(String, String)>,
}

/// One vault round for `user` (root). See module docs.
pub fn sync(user: &str, db_path: &Path) -> Result<SyncReport, String> {
    let info = lookup_user(user).ok_or_else(|| format!("usuário desconhecido: {user}"))?;
    let LoadedVault { mut state, first_run, damage } = load_vault(user, &info, db_path)?;
    let mut events: Vec<(String, String)> = Vec::new();
    let mut dirty = first_run || damage.is_some();

    // 1. Trusted clock.
    let wall = trusted_time::system_now_secs();
    let (clock, clock_events) = trusted_time::sync_clock(
        &state.clock,
        wall,
        &trusted_time::read_boot_id(),
        trusted_time::read_uptime(),
        || crate::steam_api::run_async_blocking(crate::steam_api::fetch_server_date("www.google.com")),
    );
    for e in clock_events {
        events.push(("clock_changed".into(), e));
    }
    if clock.offset != state.clock.offset || clock.boot_id != state.clock.boot_id || wall - state.updated_at > 60 {
        dirty = true;
    }
    state.clock = clock;
    let now = wall + state.clock.offset;

    let protected_db = anti_cheat_active(&state.snapshot, now);
    let protected_runtime = protected_db || parental(&state.snapshot);

    // 2. Database.
    let mut violations = Vec::new();
    match verify_user_db_not_symlink(&info.home, db_path) {
        Ok(false) => {
            if protected_runtime && !first_run {
                events.push(("db_deleted".into(), "Banco de dados do Chronos apagado".into()));
            }
        }
        Err(e) => {
            if protected_runtime {
                events.push(("db_deleted".into(), format!("Banco de dados inválido: {e}")));
            }
        }
        Ok(true) => {
            let conn = open_user_db(db_path, false)?;
            let _ = conn.busy_timeout(std::time::Duration::from_millis(2000));
            match read_snapshot(&conn, now) {
                Ok(next) => {
                    violations = if first_run { Vec::new() } else { diff_violations(&state.snapshot, &next, now) };
                    if violations.is_empty() {
                        if next != state.snapshot {
                            state.snapshot = next;
                            dirty = true;
                        }
                        drop(conn);
                    } else {
                        drop(conn);
                        let mut rw_conn = open_user_db(db_path, true)?;
                        let _ = rw_conn.busy_timeout(std::time::Duration::from_millis(2000));
                        let prev = state.snapshot.clone();
                        restore_at(&mut rw_conn, &prev, &next, now).map_err(|e| e.to_string())?;
                        events.push(("db_edit".into(), violations.join("; ")));
                        if cfg(&prev, "tamper_reaction") == "restore_penalty" {
                            let until = next_local_midnight(&rw_conn, now);
                            let _ = set_config_conn(&rw_conn, "penalty_until", &until.to_string());
                        }
                        state.snapshot = read_snapshot(&rw_conn, now).unwrap_or(prev);
                        dirty = true;
                        drop(rw_conn);
                    }
                }
                Err(e) => {
                    drop(conn);
                    if protected_runtime {
                        events.push(("db_deleted".into(), format!("Banco de dados ilegível: {e}")));
                    }
                }
            }
            chown_db_files(db_path, &info);
        }
    }

    // 3. Daemon + autostart (runtime protection).
    for (key, path, marker) in watched_files(&info.home) {
        let current = read_user_string_no_follow(&info.home, &path);
        match (&current, state.files.get(key)) {
            (Some(c), _) if c.contains(marker) => {
                if state.files.get(key) != Some(c) {
                    state.files.insert(key.to_string(), c.clone());
                    dirty = true;
                }
            }
            (_, Some(saved)) if protected_runtime => {
                let saved = saved.clone();
                write_user_file(&path, &saved, &info);
                events.push((format!("{key}_removed"), format!("{} apagado ou alterado; restaurado", path.display())));
            }
            _ => {}
        }
    }
    if protected_runtime && state.files.contains_key("daemon_unit") {
        let enabled = user_systemctl(user, &["is-enabled", DAEMON_UNIT]).unwrap_or_default();
        let active = user_systemctl(user, &["is-active", DAEMON_UNIT]).unwrap_or_default();
        // Only act when the user manager answered (session running).
        if !enabled.is_empty() && (enabled != "enabled" || active != "active") {
            let _ = user_systemctl(user, &["unmask", DAEMON_UNIT]);
            let _ = user_systemctl(user, &["daemon-reload"]);
            let _ = user_systemctl(user, &["enable", "--now", DAEMON_UNIT]);
            events.push((
                "daemon_stopped".into(),
                format!("Serviço do Chronos estava {enabled}/{active}; religado"),
            ));
        }
    }

    // 4. Device/sync keys and Proxy CA keypair.
    events.extend(sync_protected_keys(&info, &user_dir(user), protected_runtime));

    if let Some(local_log) = db_path.parent().map(|d| d.join("tamper.log")) {
        if let Some(text) = read_user_string_no_follow(&info.home, &local_log) {
            if !text.trim().is_empty() {
                let existing: Vec<TamperEvent> = std::fs::read_to_string(tamper_log_path(user))
                    .ok()
                    .map(|t| t.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
                    .unwrap_or_default();
                for ev in text.lines().filter_map(|l| serde_json::from_str::<TamperEvent>(l).ok()) {
                    if !existing.contains(&ev) {
                        log_tamper(user, ev.at, &ev.kind, &ev.detail);
                    }
                }
                let _ = write_user_bytes(&info, &local_log, b"", 0o644);
            }
        }
    }
    for (kind, detail) in &events {
        log_tamper(user, now, kind, detail);
    }
    if dirty || !events.is_empty() {
        state.updated_at = wall;
        write_state(user, &state)?;
    }
    Ok(SyncReport { violations, events })
}

/// PGJ-2: filho em controle parental (app_mode PARENTAL + device_role CHILD).
pub fn parental_child(s: &Snapshot) -> bool {
    parental(s) && cfg(s, "device_role") == "CHILD"
}

/// PGJ-2: decide se o Anti-Burla pode ser desligado. `typed` = texto do desafio (caminho do próprio usuário);
/// `guardian_ok` = senha do responsável já conferida (caminho parental). Filho em controle parental só sai com a senha
/// do responsável; os demais só com o desafio; Nuke ativo não sai por nenhum dos dois.
pub fn unlock_decision(s: &Snapshot, now: i64, typed: Option<&str>, guardian_ok: Option<bool>) -> Result<(), String> {
    if !anti_cheat_active(s, now) {
        return Ok(());
    }
    if cfg(s, "anti_cheat_mode") == "NUKE" {
        let until = cfg(s, "anti_cheat_nuke_until_utc").parse::<i64>().unwrap_or(0);
        return Err(format!("Modo Nuke ativo por mais {} min.", (until - now).max(0) / 60 + 1));
    }
    if parental_child(s) {
        return match guardian_ok {
            Some(true) => Ok(()),
            Some(false) => Err("Senha do responsável incorreta.".to_string()),
            None => Err("Modo parental: só a senha do responsável desliga o Anti-Burla.".to_string()),
        };
    }
    if guardian_ok.is_some() {
        return Err("A senha do responsável só vale em aparelho de filho no controle parental.".to_string());
    }
    let expected = s
        .config
        .get("anti_cheat_current_text")
        .filter(|t| !t.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| crate::engine::STAYFOCUSD_CHALLENGE_TEXT.to_string());
    let typed = typed.unwrap_or("");
    if !crate::i18n::variants(&expected).iter().any(|v| v.trim() == typed.trim()) {
        return Err("Texto do desafio incorreto.".to_string());
    }
    Ok(())
}

/// Turns anti-cheat off after the challenge (or when a NUKE has expired by trusted time).
pub fn unlock(user: &str, db_path: &Path, typed: &str) -> Result<(), String> {
    let info = lookup_user(user).ok_or_else(|| format!("usuário desconhecido: {user}"))?;
    let mut state = load_vault(user, &info, db_path)?.state;
    let now = trusted_time::system_now_secs() + state.clock.offset;
    let snap = &state.snapshot;
    if let Err(e) = unlock_decision(snap, now, Some(typed), None) {
        let detail = if cfg(snap, "anti_cheat_mode") == "NUKE" {
            "Tentativa de encerrar o Modo Nuke antes da hora"
        } else if parental_child(snap) {
            "Filho no controle parental tentou desligar o Anti-Burla pelo desafio"
        } else {
            "Texto do desafio incorreto"
        };
        log_tamper(user, now, "unlock_failed", detail);
        return Err(e);
    }
    turn_off_in_user_db(user, &info, db_path, &mut state, now)
}

/// PGJ-2: desliga o Anti-Burla de um filho no controle parental com a senha do responsável (conferida no banco do
/// usuário com o mesmo limite de tentativas do resto do app).
pub fn unlock_guardian(user: &str, db_path: &Path, password: &str) -> Result<(), String> {
    let info = lookup_user(user).ok_or_else(|| format!("usuário desconhecido: {user}"))?;
    let mut state = load_vault(user, &info, db_path)?.state;
    let now = trusted_time::system_now_secs() + state.clock.offset;
    verify_user_db_not_symlink(&info.home, db_path)?;
    let ok = {
        let conn = open_user_db(db_path, true)?;
        let _ = conn.busy_timeout(std::time::Duration::from_millis(2000));
        matches!(
            crate::sync::auth::check_guardian_password_rate_limited(&conn, password, now),
            crate::sync::auth::GuardianPasswordCheck::Valid
        )
    };
    chown_db_files(db_path, &info);
    if let Err(e) = unlock_decision(&state.snapshot, now, None, Some(ok)) {
        log_tamper(user, now, "unlock_failed", "Senha do responsável recusada ao desligar o Anti-Burla");
        return Err(e);
    }
    turn_off_in_user_db(user, &info, db_path, &mut state, now)
}

fn turn_off_in_user_db(
    user: &str,
    info: &UserInfo,
    db_path: &Path,
    state: &mut VaultState,
    now: i64,
) -> Result<(), String> {
    verify_user_db_not_symlink(&info.home, db_path)?;
    let conn = open_user_db(db_path, true)?;
    let _ = conn.busy_timeout(std::time::Duration::from_millis(2000));
    set_config_conn(&conn, "anti_cheat_mode", "OFF").map_err(|e| e.to_string())?;
    set_config_conn(&conn, "anti_cheat_nuke_until_utc", "0").map_err(|e| e.to_string())?;
    state.snapshot = read_snapshot(&conn, now).map_err(|e| e.to_string())?;
    drop(conn);
    chown_db_files(db_path, info);
    state.updated_at = trusted_time::system_now_secs();
    write_state(user, state)
}

/// Reads the vault state with explicit error distinction between missing (`Ok(None)`)
/// and unreadable/corrupt (`Err`).
pub fn status_checked_at(path: &Path, now_override: Option<i64>) -> Result<Option<(bool, bool)>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("falha ao ler cofre: {e}")),
    };
    let state: VaultState =
        serde_json::from_str(&text).map_err(|e| format!("cofre corrompido: {e}"))?;
    let now = now_override.unwrap_or_else(|| trusted_time::system_now_secs() + state.clock.offset);
    Ok(Some((
        anti_cheat_active(&state.snapshot, now),
        parental(&state.snapshot),
    )))
}

/// Checked vault status for `user`: `Ok(None)` if missing, `Err` if corrupt/unreadable.
pub fn status_checked(user: &str) -> Result<Option<(bool, bool)>, String> {
    status_checked_at(&state_path(user), None)
}

/// Whether the vault currently protects the user (anti-cheat on, by trusted time).
pub fn status(user: &str) -> (bool, bool) {
    let Some(state) = read_state(user) else { return (false, false) };
    let now = trusted_time::system_now_secs() + state.clock.offset;
    (anti_cheat_active(&state.snapshot, now), parental(&state.snapshot))
}

/// Removes the vault (refused while anti-cheat is active or vault state is unreadable/corrupt).
pub fn uninstall(user: &str) -> Result<(), String> {
    match status_checked(user)? {
        Some((true, _)) => {
            return Err("Anti-Burla ativo: o Chronos não pode ser desinstalado agora.".to_string());
        }
        Some((false, _)) | None => {}
    }
    let dir = user_dir(user);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    }
    let cloud_file = cloud_account_path(user);
    if let Some(cloud_user_dir) = cloud_file.parent() {
        if cloud_user_dir.exists() {
            std::fs::remove_dir_all(cloud_user_dir).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Snapshot {
        let mut s = Snapshot::default();
        s.config.insert("anti_cheat_mode".into(), "CHALLENGE".into());
        s.config.insert("anti_cheat_current_text".into(), "texto".into());
        s.rules.insert(
            "g1".into(),
            RuleRow {
                display_name: "Grupo".into(),
                daily_quota_seconds: 600,
                mode: "QUOTA".into(),
                target_type: "GROUP".into(),
                pattern: Some(r#"{"apps":[],"sites":["x.com"]}"#.into()),
                ..Default::default()
            },
        );
        s.usage.insert(
            "u1".into(),
            UsageRow { entity_id: "g1".into(), device_id: "d".into(), started_at_utc: 100, ended_at_utc: 200 },
        );
        s.tokens = Some((2, 0));
        s
    }

    #[test]
    fn violations_by_kind() {
        let now = 1000;
        let p = base();
        assert!(diff_violations(&p, &p, now).is_empty());

        let mut n = p.clone();
        n.config.insert("anti_cheat_mode".into(), "OFF".into());
        assert!(diff_violations(&p, &n, now)[0].contains("Anti-Burla"));

        let mut n = p.clone();
        n.rules.clear();
        assert!(diff_violations(&p, &n, now).iter().any(|v| v.contains("apagada")));

        let mut n = p.clone();
        n.rules.get_mut("g1").unwrap().daily_quota_seconds = 900;
        assert!(diff_violations(&p, &n, now).iter().any(|v| v.contains("afrouxada")));

        let mut n = p.clone();
        n.rules.get_mut("g1").unwrap().display_name = "Novo".into();
        n.rules.get_mut("g1").unwrap().daily_quota_seconds = 300;
        n.rules.insert("g2".into(), RuleRow { display_name: "Nova".into(), ..Default::default() });
        n.usage.get_mut("u1").unwrap().ended_at_utc = 260;
        assert!(diff_violations(&p, &n, now).is_empty(), "rename, tighten, new rule, usage growing are fine");

        let mut n = p.clone();
        n.config.insert("anti_cheat_current_text".into(), crate::engine::BUILTIN_CHALLENGE_TEXTS[1].into());
        assert!(diff_violations(&p, &n, now).is_empty(), "redraw from the pool is fine");
        n.config.insert("anti_cheat_current_text".into(), "a".into());
        assert!(diff_violations(&p, &n, now).iter().any(|v| v.contains("fora da lista")));

        let mut n = p.clone();
        n.usage.clear();
        assert!(diff_violations(&p, &n, now).iter().any(|v| v.contains("uso")));

        let mut n = p.clone();
        n.tokens = Some((5, 0));
        assert!(!diff_violations(&p, &n, now).is_empty());

        let mut pp = p.clone();
        pp.config.insert("tamper_reaction".into(), "restore_penalty".into());
        let mut n = pp.clone();
        n.config.insert("tamper_reaction".into(), "restore".into());
        assert!(diff_violations(&pp, &n, now).iter().any(|v| v.contains("Penalidade")));

        let mut pa = p.clone();
        pa.config.insert("adult_filter".into(), r#"{"enabled":true,"use_domain_list":true}"#.into());
        let mut n = pa.clone();
        n.config.insert("adult_filter".into(), r#"{"enabled":false}"#.into());
        assert!(diff_violations(&pa, &n, now).iter().any(|v| v.contains("adulto")));

        let mut pg = p.clone();
        pg.config.insert("block_guest_mode".into(), "0".into());
        assert!(diff_violations(&p, &pg, now).iter().any(|v| v.contains("convidado")));

        // Anti-cheat off: nothing is a violation.
        let mut off = p.clone();
        off.config.insert("anti_cheat_mode".into(), "OFF".into());
        let mut n = off.clone();
        n.rules.clear();
        assert!(diff_violations(&off, &n, now).is_empty());

        // Nuke expired by trusted time: not protected.
        let mut nuke = p.clone();
        nuke.config.insert("anti_cheat_mode".into(), "NUKE".into());
        nuke.config.insert("anti_cheat_nuke_until_utc".into(), "900".into());
        assert!(!anti_cheat_active(&nuke, now));
        assert!(anti_cheat_active(&nuke, 800));
    }

    #[test]
    fn restore_puts_back_rules_and_usage() {
        let file = std::env::temp_dir().join(format!("chronos_vault_restore_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let mut conn = Connection::open(&file).unwrap();
        conn.execute_batch(
            "CREATE TABLE app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_utc INTEGER NOT NULL);
             CREATE TABLE rules (entity_id TEXT PRIMARY KEY, display_name TEXT NOT NULL, daily_quota_seconds INTEGER NOT NULL,
                is_blocked_completely INTEGER NOT NULL DEFAULT 0, mode TEXT NOT NULL, ratchet_locked_until_utc INTEGER,
                updated_at_utc INTEGER NOT NULL, target_type TEXT NOT NULL DEFAULT 'APP', pattern TEXT,
                weekend_quota_seconds INTEGER, schedule_json TEXT);
             CREATE TABLE usage_intervals (interval_id TEXT PRIMARY KEY, entity_id TEXT NOT NULL, device_id TEXT NOT NULL,
                started_at_utc INTEGER NOT NULL, ended_at_utc INTEGER NOT NULL, synced INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE whitelist_groups (group_id TEXT PRIMARY KEY, display_name TEXT NOT NULL, items TEXT NOT NULL, created_at_utc INTEGER NOT NULL);
             CREATE TABLE emergency_tokens (id INTEGER PRIMARY KEY, remaining_tokens INTEGER NOT NULL, leisure_locked_until_utc INTEGER NOT NULL, last_reset_month INTEGER NOT NULL);
             INSERT INTO emergency_tokens VALUES (1, 2, 0, 0);",
        )
        .unwrap();
        let now = 1000;
        let prev = base();
        restore(&mut conn, &prev, &Snapshot::default()).unwrap();
        let snap = read_snapshot(&conn, now).unwrap();
        assert_eq!(snap.rules.len(), 1);
        assert_eq!(snap.config.get("anti_cheat_mode").map(String::as_str), Some("CHALLENGE"));
        // Tamper: anti-cheat off, rule deleted, usage deleted -> restored
        conn.execute("UPDATE app_config SET value='OFF' WHERE key='anti_cheat_mode'", []).unwrap();
        conn.execute("DELETE FROM rules", []).unwrap();
        conn.execute("DELETE FROM usage_intervals", []).unwrap();
        let tampered = read_snapshot(&conn, now).unwrap();
        assert!(!diff_violations(&prev, &tampered, now).is_empty());
        restore(&mut conn, &prev, &tampered).unwrap();
        let fixed = read_snapshot(&conn, now).unwrap();
        assert!(diff_violations(&prev, &fixed, now).is_empty(), "after restore: {:?}", diff_violations(&prev, &fixed, now));
        drop(conn);
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn read_snapshot_ignores_future_intervals_and_respects_midnight() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_utc INTEGER NOT NULL);
             CREATE TABLE rules (entity_id TEXT PRIMARY KEY, display_name TEXT NOT NULL, daily_quota_seconds INTEGER NOT NULL,
                is_blocked_completely INTEGER NOT NULL DEFAULT 0, mode TEXT NOT NULL, ratchet_locked_until_utc INTEGER,
                updated_at_utc INTEGER NOT NULL, target_type TEXT NOT NULL DEFAULT 'APP', pattern TEXT,
                weekend_quota_seconds INTEGER, schedule_json TEXT);
             CREATE TABLE usage_intervals (interval_id TEXT PRIMARY KEY, entity_id TEXT NOT NULL, device_id TEXT NOT NULL,
                started_at_utc INTEGER NOT NULL, ended_at_utc INTEGER NOT NULL, synced INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE whitelist_groups (group_id TEXT PRIMARY KEY, display_name TEXT NOT NULL, items TEXT NOT NULL, created_at_utc INTEGER NOT NULL);
             CREATE TABLE emergency_tokens (id INTEGER PRIMARY KEY, remaining_tokens INTEGER NOT NULL, leisure_locked_until_utc INTEGER NOT NULL, last_reset_month INTEGER NOT NULL);
             INSERT INTO emergency_tokens VALUES (1, 2, 0, 0);",
        )
        .unwrap();

        let now = 1_800_000_000i64;
        let (today_start, today_end, _) = crate::db::local_day_bounds_and_date(&conn, now);
        conn.execute(
            "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc)
             VALUES ('u_today', 'g1', 'd', ?1, ?2),
                    ('u_2359', 'g1', 'd', ?3, ?4),
                    ('u_0000', 'g1', 'd', ?5, ?6),
                    ('u_d2', 'g1', 'd', ?7, ?8)",
            rusqlite::params![
                today_start + 100,
                today_start + 200,
                today_end - 11,
                today_end - 1,
                today_end,
                today_end + 60,
                today_end + 86_400 + 100,
                today_end + 86_400 + 200
            ],
        )
        .unwrap();

        let snap = read_snapshot(&conn, now).unwrap();
        assert!(snap.usage.contains_key("u_today"));
        assert!(snap.usage.contains_key("u_2359"));
        assert!(!snap.usage.contains_key("u_0000"), "00:00:00 do dia seguinte deve ficar fora");
        assert!(!snap.usage.contains_key("u_d2"), "D+2 deve ficar fora");
    }

    #[test]
    fn e3a_7_vault_expired_ab_returns_none_and_unreadable_returns_unknown() {
        let dir = std::env::temp_dir().join(format!("chronos_e3a_vault_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let state_file = dir.join("state.json");

        // Missing file -> "none"
        assert_eq!(protection_state_from_vault_file(&state_file, Some(1000)), "none");

        // Expired NUKE -> "none"
        let expired_json = r#"{
            "snapshot": {
                "config": {
                    "anti_cheat_mode": "NUKE",
                    "anti_cheat_nuke_until_utc": "900"
                }
            }
        }"#;
        std::fs::write(&state_file, expired_json).unwrap();
        assert_eq!(protection_state_from_vault_file(&state_file, Some(1000)), "none");

        // Active NUKE -> "ab:<until>"
        assert_eq!(protection_state_from_vault_file(&state_file, Some(800)), "ab:900");

        // Parental (child / default role) -> "parental"
        let parental_json = r#"{
            "snapshot": {
                "config": {
                    "app_mode": "PARENTAL",
                    "device_role": "CHILD"
                }
            }
        }"#;
        std::fs::write(&state_file, parental_json).unwrap();
        assert_eq!(protection_state_from_vault_file(&state_file, Some(1000)), "parental");

        // Corrupt / unreadable JSON -> "unknown"
        std::fs::write(&state_file, b"{corrupt-json").unwrap();
        assert_eq!(protection_state_from_vault_file(&state_file, Some(1000)), "unknown");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn vault_env_override_ignores_release_and_empty_allows_dev_and_test() {
        use std::ffi::OsString;
        let val = Some(OsString::from("/tmp/x"));

        // 1. Release (is_dev=false, is_test=false) ignores env var
        assert_eq!(env_override_for(false, false, val.clone()), None);

        // 2. Dev (is_dev=true, is_test=false) and test (is_dev=false, is_test=true) return value
        assert_eq!(env_override_for(true, false, val.clone()), val);
        assert_eq!(env_override_for(false, true, val.clone()), val);

        // 3. Empty or missing env var returns None in both release and dev
        assert_eq!(env_override_for(false, false, Some(OsString::new())), None);
        assert_eq!(env_override_for(true, false, Some(OsString::new())), None);
        assert_eq!(env_override_for(true, false, None), None);
    }

    #[test]
    fn vault_env_paths_for_release_ignore_overrides_and_use_defaults() {
        use std::ffi::OsString;
        let fake_vault = Some(OsString::from("/tmp/x/vault"));
        let fake_cloud = Some(OsString::from("/tmp/x/cloud"));
        let fake_sock = Some(OsString::from("/tmp/x/guard.sock"));

        // 4. Release ignores env overrides and returns system defaults
        assert_eq!(
            vault_root_for(false, false, fake_vault.clone()),
            PathBuf::from("/var/lib/chronos/vault")
        );
        assert_eq!(
            cloud_dir_for(false, false, fake_cloud.clone(), fake_vault.clone()),
            PathBuf::from("/var/lib/chronos/cloud")
        );
        assert_eq!(
            guard_socket_path_for(false, false, fake_sock.clone(), fake_vault.clone()),
            PathBuf::from("/run/chronos/guard.sock")
        );

        // Dev uses overrides
        assert_eq!(
            vault_root_for(true, false, fake_vault.clone()),
            PathBuf::from("/tmp/x/vault")
        );
        assert_eq!(
            cloud_dir_for(true, false, fake_cloud, fake_vault.clone()),
            PathBuf::from("/tmp/x/cloud")
        );
        assert_eq!(
            guard_socket_path_for(true, false, fake_sock, fake_vault),
            PathBuf::from("/tmp/x/guard.sock")
        );

        // Locked release context (root or /usr/local/lib/chronos) forces default paths
        // even when CHRONOS_PROFILE=dev is set in the environment.
        assert!(!crate::profile::resolve_is_dev_for(
            0,
            crate::profile::should_lock_release_for(
                false,
                Some(1000),
                Some(Path::new("/usr/local/lib/chronos/chronos_vault")),
            ),
            Some("dev"),
        ));
    }

    #[cfg(unix)]
    #[test]
    fn tz_lock_e3b1_7_vault_next_local_midnight_follows_locked_tz() {
        struct TzGuard(Option<std::ffi::OsString>);
        impl TzGuard {
            fn set(tz: &str) -> Self {
                extern "C" {
                    fn tzset();
                }
                let prev = std::env::var_os("TZ");
                std::env::set_var("TZ", tz);
                unsafe {
                    tzset();
                }
                Self(prev)
            }
        }
        impl Drop for TzGuard {
            fn drop(&mut self) {
                extern "C" {
                    fn tzset();
                }
                crate::locked_tz::invalidate_cache();
                match &self.0 {
                    Some(v) => std::env::set_var("TZ", v),
                    None => std::env::remove_var("TZ"),
                }
                unsafe {
                    tzset();
                }
            }
        }

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _tz = TzGuard::set("Europe/Lisbon");

        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_utc INTEGER NOT NULL);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, 'America/Sao_Paulo', 0)",
            [crate::locked_tz::CONFIG_KEY],
        )
        .unwrap();
        crate::locked_tz::set_cache_for_test(
            jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap(),
        );

        let utc = |y: i16, m: i8, d: i8, h: i8, min: i8| {
            jiff::civil::date(y, m, d)
                .at(h, min, 0, 0)
                .to_zoned_datetime(jiff::tz::TimeZone::UTC)
                .unwrap()
                .timestamp()
                .as_second()
        };

        // 2026-12-07 22:00 SP = 2026-12-08 01:00 UTC -> next SP midnight is 2026-12-08 03:00 UTC
        // (Lisbon would give 2026-12-09 00:00 UTC).
        let now_2200_sp = utc(2026, 12, 8, 1, 0);
        assert_eq!(next_local_midnight(&conn, now_2200_sp), utc(2026, 12, 8, 3, 0));
    }

    #[cfg(unix)]
    #[test]
    fn uninstall_home_l_2a_vault_mirrors_and_restores_keys_and_ca() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        let root = std::env::temp_dir().join(format!("chronos_vault_keys_2a_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        let vault_dir = root.join("vault_user");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&vault_dir).unwrap();

        let meta = std::fs::metadata(&home).unwrap();
        let user = UserInfo {
            name: "tester".into(),
            uid: meta.uid(),
            gid: meta.gid(),
            home: home.clone(),
        };

        let data_dir = home.join(".local/share/chronos");
        let ca_dir = data_dir.join("ca");
        std::fs::create_dir_all(&ca_dir).unwrap();

        let home_dev_keys = data_dir.join("device_keys.json");
        let home_sync_grp = data_dir.join("sync_group.json");
        let home_ca_key = ca_dir.join("chronos-proxy-ca.key");
        let home_ca_crt = ca_dir.join("chronos-proxy-ca.crt");

        std::fs::write(&home_dev_keys, b"dev-keys-v1").unwrap();
        std::fs::write(&home_sync_grp, b"sync-grp-v1").unwrap();
        std::fs::write(&home_ca_key, b"ca-key-v1").unwrap();
        std::fs::write(&home_ca_crt, b"ca-crt-v1").unwrap();

        // 1. First sync mirrors everything to vault with 0600 permissions.
        let evs = sync_protected_keys(&user, &vault_dir, true);
        assert!(evs.is_empty());
        for (rel, expected) in [
            ("device_keys.json", b"dev-keys-v1".as_slice()),
            ("sync_group.json", b"sync-grp-v1".as_slice()),
            ("ca/chronos-proxy-ca.key", b"ca-key-v1".as_slice()),
            ("ca/chronos-proxy-ca.crt", b"ca-crt-v1".as_slice()),
        ] {
            let vp = vault_dir.join(rel);
            assert_eq!(std::fs::read(&vp).unwrap(), expected, "mirrored {rel}");
            let mode = std::fs::metadata(&vp).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "vault {rel} must be 0600");
        }

        // 2. Delete all home keys/CA -> restored byte-for-byte identical.
        std::fs::remove_dir_all(&data_dir).unwrap();
        let evs = sync_protected_keys(&user, &vault_dir, true);
        assert!(!evs.is_empty(), "deleting protected keys with AB must emit tamper events");
        assert_eq!(std::fs::read(&home_dev_keys).unwrap(), b"dev-keys-v1");
        assert_eq!(std::fs::read(&home_sync_grp).unwrap(), b"sync-grp-v1");
        assert_eq!(std::fs::read(&home_ca_key).unwrap(), b"ca-key-v1");
        assert_eq!(std::fs::read(&home_ca_crt).unwrap(), b"ca-crt-v1");

        // 3. Home differs from vault WITH AB -> vault wins (overwrites home).
        std::fs::write(&home_dev_keys, b"tampered-dev-keys").unwrap();
        std::fs::write(&home_ca_key, b"regenerated-ca-key").unwrap();
        std::fs::write(&home_ca_crt, b"regenerated-ca-crt").unwrap();
        let evs = sync_protected_keys(&user, &vault_dir, true);
        assert!(!evs.is_empty(), "tampering keys with AB must emit tamper events");
        assert_eq!(std::fs::read(&home_dev_keys).unwrap(), b"dev-keys-v1");
        assert_eq!(std::fs::read(&home_ca_key).unwrap(), b"ca-key-v1");
        assert_eq!(std::fs::read(&home_ca_crt).unwrap(), b"ca-crt-v1");

        // 4. Home differs from vault WITHOUT AB -> home wins (legitimate identity reset / CA regen).
        std::fs::write(&home_dev_keys, b"dev-keys-v2").unwrap();
        std::fs::remove_file(&home_sync_grp).unwrap();
        std::fs::write(&home_ca_key, b"ca-key-v2").unwrap();
        let evs = sync_protected_keys(&user, &vault_dir, false);
        assert!(evs.is_empty());
        assert_eq!(std::fs::read(vault_dir.join("device_keys.json")).unwrap(), b"dev-keys-v2");
        assert!(!vault_dir.join("sync_group.json").exists(), "identity reset must not resurrect old group");
        assert_eq!(std::fs::read(vault_dir.join("ca/chronos-proxy-ca.key")).unwrap(), b"ca-key-v2");
        assert_eq!(std::fs::read(&home_dev_keys).unwrap(), b"dev-keys-v2");

        // 5. Missing CA key without AB -> restored from vault.
        std::fs::remove_file(&home_ca_key).unwrap();
        let evs = sync_protected_keys(&user, &vault_dir, false);
        assert!(evs.is_empty());
        assert_eq!(std::fs::read(&home_ca_key).unwrap(), b"ca-key-v2");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn status_checked_distinguishes_missing_corrupt_and_valid() {
        let root = std::env::temp_dir().join(format!("chronos_vault_checked_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("state.json");

        assert_eq!(status_checked_at(&path, Some(1_000)).unwrap(), None);

        std::fs::write(&path, b"{corrupt-vault-json").unwrap();
        assert!(
            status_checked_at(&path, Some(1_000)).is_err(),
            "corrupt vault state must return Err, never Ok(Some((false, false)))"
        );

        let vs = VaultState {
            snapshot: base(),
            ..Default::default()
        };
        std::fs::write(&path, serde_json::to_vec(&vs).unwrap()).unwrap();
        assert_eq!(
            status_checked_at(&path, Some(1_000)).unwrap(),
            Some((true, false))
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    fn open_vault_test_db(with_last_reset_month: bool) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        let tokens_ddl = if with_last_reset_month {
            "CREATE TABLE emergency_tokens (id INTEGER PRIMARY KEY, remaining_tokens INTEGER NOT NULL, leisure_locked_until_utc INTEGER NOT NULL, last_reset_month INTEGER NOT NULL);"
        } else {
            "CREATE TABLE emergency_tokens (id INTEGER PRIMARY KEY, remaining_tokens INTEGER NOT NULL, leisure_locked_until_utc INTEGER NOT NULL);"
        };
        conn.execute_batch(&format!(
            "CREATE TABLE app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_utc INTEGER NOT NULL);
             CREATE TABLE rules (entity_id TEXT PRIMARY KEY, display_name TEXT NOT NULL, daily_quota_seconds INTEGER NOT NULL,
                is_blocked_completely INTEGER NOT NULL DEFAULT 0, mode TEXT NOT NULL, ratchet_locked_until_utc INTEGER,
                updated_at_utc INTEGER NOT NULL, target_type TEXT NOT NULL DEFAULT 'APP', pattern TEXT,
                weekend_quota_seconds INTEGER, schedule_json TEXT);
             CREATE TABLE usage_intervals (interval_id TEXT PRIMARY KEY, entity_id TEXT NOT NULL, device_id TEXT NOT NULL,
                started_at_utc INTEGER NOT NULL, ended_at_utc INTEGER NOT NULL, synced INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE whitelist_groups (group_id TEXT PRIMARY KEY, display_name TEXT NOT NULL, items TEXT NOT NULL, created_at_utc INTEGER NOT NULL);
             {tokens_ddl}
             INSERT INTO app_config VALUES ('anti_cheat_mode', 'CHALLENGE', 0), ('tz_locked', 'America/Sao_Paulo', 0);"
        ))
        .unwrap();
        conn
    }

    fn db_tokens(conn: &Connection) -> (i64, i64, i64) {
        conn.query_row(
            "SELECT remaining_tokens, leisure_locked_until_utc, last_reset_month FROM emergency_tokens WHERE id = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap()
    }

    #[test]
    fn tokens_monthly_vault_a_dec_to_jan_accepts_two_and_keeps_leisure_lock() {
        let dec_15 = 1_797_346_800i64; // 2026-12-15 12:00 UTC-3
        let jan_05 = 1_799_161_200i64; // 2027-01-05 12:00 UTC-3
        let lock_until = jan_05 + 10_000;

        let mut conn = open_vault_test_db(true);
        conn.execute(
            "INSERT INTO emergency_tokens VALUES (1, 0, ?1, 202612)",
            [lock_until],
        )
        .unwrap();

        let prev = read_snapshot(&conn, dec_15).unwrap();
        let (_, renewed) = crate::db::ensure_monthly_token_reset_on_conn(&conn, jan_05);
        assert!(renewed);
        let next = read_snapshot(&conn, jan_05).unwrap();
        let violations = diff_violations(&prev, &next, jan_05);
        assert!(violations.is_empty(), "dec->jan renewal must be accepted: {violations:?}");
        assert_eq!(db_tokens(&conn), (2, lock_until, 202701));

        // Even if another protected item is tampered on the same tick, restore keeps the valid renewal
        // and never lowers leisure_locked_until_utc.
        conn.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, updated_at_utc)
             VALUES ('r1', 'R1', 600, 0, 'SELF_CONTROL', 0)",
            [],
        )
        .unwrap();
        let prev_with_rule = {
            let mut s = prev.clone();
            s.rules.insert(
                "r1".into(),
                RuleRow {
                    display_name: "R1".into(),
                    daily_quota_seconds: 600,
                    mode: "SELF_CONTROL".into(),
                    target_type: "APP".into(),
                    ..Default::default()
                },
            );
            s
        };
        conn.execute("DELETE FROM rules", []).unwrap();
        let next_tampered = read_snapshot(&conn, jan_05).unwrap();
        assert_eq!(diff_violations(&prev_with_rule, &next_tampered, jan_05).len(), 1);
        restore_at(&mut conn, &prev_with_rule, &next_tampered, jan_05).unwrap();
        assert_eq!(db_tokens(&conn), (2, lock_until, 202701));

        // Decreasing leisure_locked_until_utc is always rejected, even on month rollover.
        let mut lowered_lock = next.clone();
        lowered_lock.tokens = Some((2, lock_until - 1));
        assert!(diff_violations(&prev, &lowered_lock, jan_05)
            .iter()
            .any(|v| v.contains("Tokens")));
    }

    #[test]
    fn tokens_monthly_vault_b_same_month_increase_reverts() {
        let dec_15 = 1_797_346_800i64;
        let dec_20 = dec_15 + 5 * 86_400;
        let mut conn = open_vault_test_db(true);
        conn.execute("INSERT INTO emergency_tokens VALUES (1, 0, 0, 202612)", [])
            .unwrap();

        let prev = read_snapshot(&conn, dec_15).unwrap();
        conn.execute("UPDATE emergency_tokens SET remaining_tokens = 2 WHERE id = 1", [])
            .unwrap();
        let next = read_snapshot(&conn, dec_20).unwrap();
        assert!(diff_violations(&prev, &next, dec_20)
            .iter()
            .any(|v| v.contains("Tokens")));
        restore_at(&mut conn, &prev, &next, dec_20).unwrap();
        assert_eq!(db_tokens(&conn), (0, 0, 202612));
    }

    #[test]
    fn tokens_monthly_vault_c_rollover_above_cap_reverts() {
        let dec_15 = 1_797_346_800i64;
        let jan_05 = 1_799_161_200i64;
        let mut conn = open_vault_test_db(true);
        conn.execute("INSERT INTO emergency_tokens VALUES (1, 0, 0, 202612)", [])
            .unwrap();

        let prev = read_snapshot(&conn, dec_15).unwrap();
        conn.execute(
            "UPDATE emergency_tokens SET remaining_tokens = 5, last_reset_month = 202701 WHERE id = 1",
            [],
        )
        .unwrap();
        let next = read_snapshot(&conn, jan_05).unwrap();
        assert!(diff_violations(&prev, &next, jan_05)
            .iter()
            .any(|v| v.contains("Tokens")));
        restore_at(&mut conn, &prev, &next, jan_05).unwrap();
        assert_eq!(db_tokens(&conn), (0, 0, 202612));
    }

    #[test]
    fn tokens_monthly_vault_d_future_or_rolled_back_last_reset_month_reverts() {
        let dec_15 = 1_797_346_800i64;
        let dec_20 = dec_15 + 5 * 86_400;
        let mut conn = open_vault_test_db(true);
        conn.execute("INSERT INTO emergency_tokens VALUES (1, 0, 0, 202612)", [])
            .unwrap();

        let prev = read_snapshot(&conn, dec_15).unwrap();

        // Advance last_reset_month to next month alongside raising tokens -> tamper + revert.
        conn.execute(
            "UPDATE emergency_tokens SET remaining_tokens = 2, last_reset_month = 202701 WHERE id = 1",
            [],
        )
        .unwrap();
        let next = read_snapshot(&conn, dec_20).unwrap();
        assert!(diff_violations(&prev, &next, dec_20)
            .iter()
            .any(|v| v.contains("Tokens")));
        restore_at(&mut conn, &prev, &next, dec_20).unwrap();
        assert_eq!(db_tokens(&conn), (0, 0, 202612));

        // Advancing last_reset_month alone (without changing tokens) -> tamper + revert.
        conn.execute("UPDATE emergency_tokens SET last_reset_month = 202701 WHERE id = 1", [])
            .unwrap();
        let next_only_lrm = read_snapshot(&conn, dec_20).unwrap();
        assert!(diff_violations(&prev, &next_only_lrm, dec_20)
            .iter()
            .any(|v| v.contains("Tokens")));
        restore_at(&mut conn, &prev, &next_only_lrm, dec_20).unwrap();
        assert_eq!(db_tokens(&conn), (0, 0, 202612));

        // Rolling last_reset_month backwards -> tamper + revert.
        conn.execute("UPDATE emergency_tokens SET last_reset_month = 202601 WHERE id = 1", [])
            .unwrap();
        let next_back = read_snapshot(&conn, dec_20).unwrap();
        assert!(diff_violations(&prev, &next_back, dec_20)
            .iter()
            .any(|v| v.contains("Tokens")));
        restore_at(&mut conn, &prev, &next_back, dec_20).unwrap();
        assert_eq!(db_tokens(&conn), (0, 0, 202612));
    }

    #[test]
    fn tokens_monthly_vault_e_jumped_system_clock_uses_vault_trusted_clock_and_reverts() {
        let dec_15 = 1_797_346_800i64;
        let jan_05 = 1_799_161_200i64;
        let mut conn = open_vault_test_db(true);
        conn.execute("INSERT INTO emergency_tokens VALUES (1, 0, 0, 202612)", [])
            .unwrap();

        let (clock0, _) = trusted_time::sync_clock(
            &ClockState::default(),
            dec_15,
            "boot-1",
            100.0,
            || Err::<i64, &str>("offline"),
        );
        let prev = read_snapshot(&conn, dec_15 + clock0.offset).unwrap();

        // User advances OS wall clock to Jan 5 within the same boot (uptime 105).
        // Vault's sync_clock absorbs the jump into a negative offset, keeping trusted `now` in Dec 2026.
        let (clock1, clock_events) = trusted_time::sync_clock(
            &clock0,
            jan_05,
            "boot-1",
            105.0,
            || Err::<i64, &str>("offline"),
        );
        assert!(!clock_events.is_empty());
        let trusted_now = jan_05 + clock1.offset;
        assert!(trusted_now < jan_05 - 86_400);

        // Even if the DB got renewed using the jumped system time, vault sees Dec 2026 and reverts.
        let (_, renewed) = crate::db::ensure_monthly_token_reset_on_conn(&conn, jan_05);
        assert!(renewed);
        let next = read_snapshot(&conn, trusted_now).unwrap();
        assert!(diff_violations(&prev, &next, trusted_now)
            .iter()
            .any(|v| v.contains("Tokens")));
        restore_at(&mut conn, &prev, &next, trusted_now).unwrap();
        assert_eq!(db_tokens(&conn), (0, 0, 202612));
    }

    #[cfg(unix)]
    #[test]
    fn tokens_monthly_vault_f_locked_tz_midnight_boundary() {
        struct TzGuard(Option<std::ffi::OsString>);
        impl TzGuard {
            fn set(tz: &str) -> Self {
                extern "C" {
                    fn tzset();
                }
                let prev = std::env::var_os("TZ");
                std::env::set_var("TZ", tz);
                unsafe {
                    tzset();
                }
                Self(prev)
            }
        }
        impl Drop for TzGuard {
            fn drop(&mut self) {
                extern "C" {
                    fn tzset();
                }
                crate::locked_tz::invalidate_cache();
                match &self.0 {
                    Some(v) => std::env::set_var("TZ", v),
                    None => std::env::remove_var("TZ"),
                }
                unsafe {
                    tzset();
                }
            }
        }

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // OS TZ is UTC, while Chronos is locked to America/Sao_Paulo (-03:00).
        let _tz = TzGuard::set("UTC");
        crate::locked_tz::invalidate_cache();

        let utc = |y: i16, m: i8, d: i8, h: i8, min: i8| {
            jiff::civil::date(y, m, d)
                .at(h, min, 0, 0)
                .to_zoned_datetime(jiff::tz::TimeZone::UTC)
                .unwrap()
                .timestamp()
                .as_second()
        };

        let dec_15 = utc(2026, 12, 15, 15, 0);
        // 2026-12-31 23:59 -03 == 2027-01-01 02:59 UTC (already Jan in UTC, still Dec in -03)
        let dec_31_2359_sp = utc(2027, 1, 1, 2, 59);
        // 2027-01-01 00:01 -03 == 2027-01-01 03:01 UTC (Jan in -03)
        let jan_01_0001_sp = utc(2027, 1, 1, 3, 1);

        let mut conn = open_vault_test_db(true);
        conn.execute("INSERT INTO emergency_tokens VALUES (1, 0, 0, 202612)", [])
            .unwrap();
        let prev = read_snapshot(&conn, dec_15).unwrap();

        // At 23:59 -03, app does NOT renew (and vault rejects manual renewal).
        let (_, renewed_early) = crate::db::ensure_monthly_token_reset_on_conn(&conn, dec_31_2359_sp);
        assert!(!renewed_early);
        conn.execute(
            "UPDATE emergency_tokens SET remaining_tokens = 2, last_reset_month = 202701 WHERE id = 1",
            [],
        )
        .unwrap();
        let next_early = read_snapshot(&conn, dec_31_2359_sp).unwrap();
        assert!(diff_violations(&prev, &next_early, dec_31_2359_sp)
            .iter()
            .any(|v| v.contains("Tokens")));
        restore_at(&mut conn, &prev, &next_early, dec_31_2359_sp).unwrap();
        assert_eq!(db_tokens(&conn), (0, 0, 202612));

        // Tampering tz_locked in DB to UTC cannot unlock early either.
        conn.execute(
            "UPDATE app_config SET value = 'UTC' WHERE key = 'tz_locked'",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE emergency_tokens SET remaining_tokens = 2, last_reset_month = 202701 WHERE id = 1",
            [],
        )
        .unwrap();
        let next_tz_tamper = read_snapshot(&conn, dec_31_2359_sp).unwrap();
        let v_tz = diff_violations(&prev, &next_tz_tamper, dec_31_2359_sp);
        assert!(v_tz.iter().any(|v| v.contains("Fuso")));
        assert!(v_tz.iter().any(|v| v.contains("Tokens")));
        restore_at(&mut conn, &prev, &next_tz_tamper, dec_31_2359_sp).unwrap();
        assert_eq!(db_tokens(&conn), (0, 0, 202612));

        // At 00:01 -03, both app and vault agree it is 202701 -> accepted!
        let (_, renewed_on_time) = crate::db::ensure_monthly_token_reset_on_conn(&conn, jan_01_0001_sp);
        assert!(renewed_on_time);
        let next_on_time = read_snapshot(&conn, jan_01_0001_sp).unwrap();
        assert!(diff_violations(&prev, &next_on_time, jan_01_0001_sp).is_empty());
        assert_eq!(db_tokens(&conn), (2, 0, 202701));
    }

    #[test]
    fn tokens_monthly_vault_g_legacy_db_and_legacy_vault_json() {
        let dec_15 = 1_797_346_800i64;

        // 1. Legacy DB schema without `last_reset_month` column: read/diff/restore work without error,
        //    and manual 0 -> 2 edit is reverted.
        let mut legacy_schema_conn = open_vault_test_db(false);
        legacy_schema_conn
            .execute("INSERT INTO emergency_tokens VALUES (1, 0, 0)", [])
            .unwrap();
        let prev_no_col = read_snapshot(&legacy_schema_conn, dec_15).unwrap();
        assert_eq!(prev_no_col.tokens, Some((0, 0)));
        assert_eq!(prev_no_col.tokens_last_reset_month, None);
        legacy_schema_conn
            .execute("UPDATE emergency_tokens SET remaining_tokens = 2 WHERE id = 1", [])
            .unwrap();
        let next_no_col = read_snapshot(&legacy_schema_conn, dec_15).unwrap();
        assert!(diff_violations(&prev_no_col, &next_no_col, dec_15)
            .iter()
            .any(|v| v.contains("Tokens")));
        restore_at(&mut legacy_schema_conn, &prev_no_col, &next_no_col, dec_15).unwrap();
        let rem: i64 = legacy_schema_conn
            .query_row("SELECT remaining_tokens FROM emergency_tokens WHERE id = 1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rem, 0);

        // 2. Legacy VaultState JSON (missing `tokens_last_reset_month`) + DB with `last_reset_month = 0`:
        //    deserializes cleanly and accepts the first legitimate renewal (`0 -> 202612`).
        let legacy_json = r#"{
            "snapshot": {
                "config": {
                    "anti_cheat_mode": "CHALLENGE",
                    "tz_locked": "America/Sao_Paulo"
                },
                "tokens": [0, 0]
            }
        }"#;
        let vs: VaultState = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(vs.snapshot.tokens, Some((0, 0)));
        assert_eq!(vs.snapshot.tokens_last_reset_month, None);

        let migrated_conn = open_vault_test_db(true);
        migrated_conn
            .execute("INSERT INTO emergency_tokens VALUES (1, 0, 0, 0)", [])
            .unwrap();
        let (_, renewed) = crate::db::ensure_monthly_token_reset_on_conn(&migrated_conn, dec_15);
        assert!(renewed);
        let next_migrated = read_snapshot(&migrated_conn, dec_15).unwrap();
        assert!(diff_violations(&vs.snapshot, &next_migrated, dec_15).is_empty());
        assert_eq!(db_tokens(&migrated_conn), (2, 0, 202612));
    }

    #[test]
    fn tokens_monthly_vault_h_rollover_spent_one_before_tick_accepts_one() {
        let dec_15 = 1_797_346_800i64; // 2026-12-15 12:00 UTC-3
        let jan_05 = 1_799_161_200i64; // 2027-01-05 12:00 UTC-3
        let lock_until = jan_05 + 600;

        let mut conn = open_vault_test_db(true);
        conn.execute("INSERT INTO emergency_tokens VALUES (1, 0, 0, 202612)", [])
            .unwrap();
        let prev = read_snapshot(&conn, dec_15).unwrap();

        // Month rolls over (0 -> 2) and user spends 1 token (2 -> 1, setting leisure lock) before the 5s vault tick.
        let (_, renewed) = crate::db::ensure_monthly_token_reset_on_conn(&conn, jan_05);
        assert!(renewed);
        conn.execute(
            "UPDATE emergency_tokens SET remaining_tokens = 1, leisure_locked_until_utc = ?1 WHERE id = 1",
            [lock_until],
        )
        .unwrap();
        let next = read_snapshot(&conn, jan_05).unwrap();
        let violations = diff_violations(&prev, &next, jan_05);
        assert!(violations.is_empty(), "0->2->1 before tick must be accepted: {violations:?}");
        assert_eq!(db_tokens(&conn), (1, lock_until, 202701));

        // Even if another protected item is tampered on the same tick, restore preserves (1, lock_until, 202701).
        conn.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, updated_at_utc)
             VALUES ('r1', 'R1', 600, 0, 'SELF_CONTROL', 0)",
            [],
        )
        .unwrap();
        let mut prev_with_rule = prev.clone();
        prev_with_rule.rules.insert(
            "r1".into(),
            RuleRow {
                display_name: "R1".into(),
                daily_quota_seconds: 600,
                mode: "SELF_CONTROL".into(),
                target_type: "APP".into(),
                ..Default::default()
            },
        );
        conn.execute("DELETE FROM rules", []).unwrap();
        let next_tampered = read_snapshot(&conn, jan_05).unwrap();
        assert_eq!(diff_violations(&prev_with_rule, &next_tampered, jan_05).len(), 1);
        restore_at(&mut conn, &prev_with_rule, &next_tampered, jan_05).unwrap();
        assert_eq!(db_tokens(&conn), (1, lock_until, 202701));
    }

    #[test]
    fn tokens_monthly_vault_i_rollover_zero_to_three_reverts() {
        let dec_15 = 1_797_346_800i64;
        let jan_05 = 1_799_161_200i64;
        let mut conn = open_vault_test_db(true);
        conn.execute("INSERT INTO emergency_tokens VALUES (1, 0, 0, 202612)", [])
            .unwrap();

        let prev = read_snapshot(&conn, dec_15).unwrap();
        conn.execute(
            "UPDATE emergency_tokens SET remaining_tokens = 3, last_reset_month = 202701 WHERE id = 1",
            [],
        )
        .unwrap();
        let next = read_snapshot(&conn, jan_05).unwrap();
        assert!(diff_violations(&prev, &next, jan_05)
            .iter()
            .any(|v| v.contains("Tokens")));
        restore_at(&mut conn, &prev, &next, jan_05).unwrap();
        assert_eq!(db_tokens(&conn), (0, 0, 202612));
    }

    #[test]
    fn tokens_monthly_vault_j_same_month_one_to_two_reverts() {
        let dec_15 = 1_797_346_800i64;
        let dec_20 = dec_15 + 5 * 86_400;
        let mut conn = open_vault_test_db(true);
        conn.execute("INSERT INTO emergency_tokens VALUES (1, 1, 0, 202612)", [])
            .unwrap();

        let prev = read_snapshot(&conn, dec_15).unwrap();
        conn.execute("UPDATE emergency_tokens SET remaining_tokens = 2 WHERE id = 1", [])
            .unwrap();
        let next = read_snapshot(&conn, dec_20).unwrap();
        assert!(diff_violations(&prev, &next, dec_20)
            .iter()
            .any(|v| v.contains("Tokens")));
        restore_at(&mut conn, &prev, &next, dec_20).unwrap();
        assert_eq!(db_tokens(&conn), (1, 0, 202612));
    }

    #[cfg(unix)]
    #[test]
    fn vault_symlink_l_a_parent_symlink_never_writes_outside_home() {
        use std::os::unix::fs::{symlink, MetadataExt};

        let root = std::env::temp_dir().join(format!("chronos_vault_syml_a_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        let vault_dir = root.join("vault_user");
        let fake_sys = root.join("fake_sys");
        std::fs::create_dir_all(home.join(".local/share")).unwrap();
        std::fs::create_dir_all(home.join(".config")).unwrap();
        std::fs::create_dir_all(&vault_dir).unwrap();
        std::fs::create_dir_all(&fake_sys).unwrap();

        let meta = std::fs::metadata(&home).unwrap();
        let user = UserInfo {
            name: "tester".into(),
            uid: meta.uid(),
            gid: meta.gid(),
            home: home.clone(),
        };

        std::fs::write(vault_dir.join("device_keys.json"), b"secret-keys").unwrap();
        symlink(&fake_sys, home.join(".local/share/chronos")).unwrap();
        symlink(&fake_sys, home.join(".config/autostart")).unwrap();

        let _ = sync_protected_keys(&user, &vault_dir, true);
        write_user_file(&home.join(".config/autostart/chronos.desktop"), "Exec=chronos_app", &user);

        assert!(
            !fake_sys.join("device_keys.json").exists(),
            "parent symlink must not create device_keys.json in outside dir"
        );
        assert!(
            !fake_sys.join("chronos.desktop").exists(),
            "parent symlink must not create chronos.desktop in outside dir"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn vault_symlink_l_b_file_symlink_leaves_outside_target_intact() {
        use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};

        let root = std::env::temp_dir().join(format!("chronos_vault_syml_b_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        let vault_dir = root.join("vault_user");
        let fake_sys = root.join("fake_sys");
        let data_dir = home.join(".local/share/chronos");
        let autostart_dir = home.join(".config/autostart");
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::create_dir_all(&autostart_dir).unwrap();
        std::fs::create_dir_all(&vault_dir).unwrap();
        std::fs::create_dir_all(&fake_sys).unwrap();

        let meta = std::fs::metadata(&home).unwrap();
        let user = UserInfo {
            name: "tester".into(),
            uid: meta.uid(),
            gid: meta.gid(),
            home: home.clone(),
        };

        let outside_target = fake_sys.join("shadow_mock");
        std::fs::write(&outside_target, b"root:secret:1").unwrap();
        std::fs::set_permissions(&outside_target, std::fs::Permissions::from_mode(0o600)).unwrap();

        std::fs::write(vault_dir.join("device_keys.json"), b"vault-keys").unwrap();
        symlink(&outside_target, data_dir.join("chronos.db-wal")).unwrap();
        symlink(&outside_target, data_dir.join("device_keys.json")).unwrap();
        symlink(&outside_target, autostart_dir.join("chronos.desktop")).unwrap();

        chown_db_files(&data_dir.join("chronos.db"), &user);
        write_user_file(&autostart_dir.join("chronos.desktop"), "overwritten", &user);
        let _ = sync_protected_keys(&user, &vault_dir, true);

        assert_eq!(
            std::fs::read_to_string(&outside_target).unwrap(),
            "root:secret:1",
            "outside symlink target content must remain intact"
        );
        let mode = std::fs::metadata(&outside_target).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "outside symlink target permissions must remain intact");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn vault_symlink_l_c_normal_files_restored_from_vault() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        let root = std::env::temp_dir().join(format!("chronos_vault_syml_c_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        let vault_dir = root.join("vault_user");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(vault_dir.join("ca")).unwrap();

        let meta = std::fs::metadata(&home).unwrap();
        let user = UserInfo {
            name: "tester".into(),
            uid: meta.uid(),
            gid: meta.gid(),
            home: home.clone(),
        };

        std::fs::write(vault_dir.join("device_keys.json"), b"dev-v1").unwrap();
        std::fs::write(vault_dir.join("ca/chronos-proxy-ca.key"), b"key-v1").unwrap();

        let evs = sync_protected_keys(&user, &vault_dir, true);
        assert!(!evs.is_empty());
        write_user_file(&home.join(".config/autostart/chronos.desktop"), "Exec=chronos_app", &user);

        assert_eq!(std::fs::read(home.join(".local/share/chronos/device_keys.json")).unwrap(), b"dev-v1");
        assert_eq!(std::fs::read(home.join(".local/share/chronos/ca/chronos-proxy-ca.key")).unwrap(), b"key-v1");
        assert_eq!(
            std::fs::read_to_string(home.join(".config/autostart/chronos.desktop")).unwrap(),
            "Exec=chronos_app"
        );
        assert_eq!(
            std::fs::metadata(home.join(".local/share/chronos/ca")).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(home.join(".local/share/chronos/ca/chronos-proxy-ca.key")).unwrap().permissions().mode() & 0o777,
            0o600
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn vault_symlink_l_d_structural_no_home_fs_writes_outside_helper() {
        let src = include_str!("vault.rs");
        let prod = src
            .split("#[cfg(test)]\nmod tests")
            .next()
            .expect("vault.rs must have #[cfg(test)] mod tests");

        assert!(
            !prod.contains("std::os::unix::fs::chown"),
            "std::os::unix::fs::chown (follows symlinks) must not appear in vault.rs production code"
        );
        assert!(
            !prod.contains("ensure_home_dirs_owned"),
            "ensure_home_dirs_owned must be removed from vault.rs"
        );

        let allowed_fns = [
            "write_state",
            "write_state_in",
            "write_state_file",
            "note_vault_damage_in",
            "log_tamper_to",
            "write_device_keys_to",
            "write_vault_atomic_bytes",
            "remove_vault_file",
            "uninstall",
        ];
        let forbidden_calls = [
            "std::fs::write",
            "std::fs::create_dir_all",
            "std::fs::rename",
            "std::fs::remove_file",
            "std::fs::remove_dir_all",
        ];

        let mut current_fn = String::new();
        for (idx, line) in prod.lines().enumerate() {
            let trimmed = line.trim_start();
            if let Some(rest) = trimmed
                .strip_prefix("pub fn ")
                .or_else(|| trimmed.strip_prefix("fn "))
            {
                if let Some(name) = rest.split('(').next() {
                    current_fn = name.trim().to_string();
                }
            }
            for call in forbidden_calls {
                if line.contains(call) && !allowed_fns.contains(&current_fn.as_str()) {
                    panic!(
                        "line {} in fn `{}` uses `{}` outside root-vault allowlist {:?}",
                        idx + 1,
                        current_fn,
                        call,
                        allowed_fns
                    );
                }
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn vault_symlink_l_b2_chown_db_files_and_verify_db_skip_symlinks() {
        use std::os::unix::fs::{symlink, MetadataExt};
        use std::sync::atomic::{AtomicUsize, Ordering};

        static FCHOWN_CALLS: AtomicUsize = AtomicUsize::new(0);
        fn count_fchown(_fd: libc::c_int, _uid: u32, _gid: u32) -> std::io::Result<()> {
            FCHOWN_CALLS.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("chronos_vault_syml_b2_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        let fake_sys = root.join("fake_sys");
        let data_dir = home.join(".local/share/chronos");
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::create_dir_all(&fake_sys).unwrap();

        let meta = std::fs::metadata(&home).unwrap();
        let user = UserInfo {
            name: "tester".into(),
            uid: meta.uid(),
            gid: meta.gid(),
            home: home.clone(),
        };

        let outside_target = fake_sys.join("outside_wal");
        std::fs::write(&outside_target, b"untouched").unwrap();

        // 1. Regular DB + symlinked -wal -> only the regular DB gets fchown; symlinked -wal is skipped,
        //    and verify_user_db_not_symlink rejects the DB set.
        let db = data_dir.join("chronos.db");
        std::fs::write(&db, b"sqlite-placeholder").unwrap();
        symlink(&outside_target, data_dir.join("chronos.db-wal")).unwrap();

        FCHOWN_CALLS.store(0, Ordering::SeqCst);
        let changed = chown_db_files_with(&db, &user, count_fchown);
        assert_eq!(changed, 1, "only regular chronos.db should be chowned, never symlinked -wal");
        assert_eq!(FCHOWN_CALLS.load(Ordering::SeqCst), 1);
        assert!(
            verify_user_db_not_symlink(&home, &db).is_err(),
            "verify_user_db_not_symlink must reject symlinked -wal"
        );

        // 2. Parent directory is a symlink -> 0 fchown calls and verify_user_db_not_symlink returns Ok(false).
        std::fs::remove_dir_all(&data_dir).unwrap();
        symlink(&fake_sys, &data_dir).unwrap();
        std::fs::write(fake_sys.join("chronos.db"), b"outside").unwrap();
        FCHOWN_CALLS.store(0, Ordering::SeqCst);
        let changed_parent = chown_db_files_with(&db, &user, count_fchown);
        assert_eq!(changed_parent, 0, "symlinked parent must yield 0 fchown calls");
        assert_eq!(FCHOWN_CALLS.load(Ordering::SeqCst), 0);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn vault_symlink_l_e_user_write_injects_uid_gid_and_runs_helper() {
        use std::os::unix::fs::symlink;
        use std::sync::atomic::{AtomicU32, Ordering};

        static SEEN_UID: AtomicU32 = AtomicU32::new(0);
        static SEEN_GID: AtomicU32 = AtomicU32::new(0);
        fn record_ids(_cmd: &mut std::process::Command, uid: u32, gid: u32) {
            SEEN_UID.store(uid, Ordering::SeqCst);
            SEEN_GID.store(gid, Ordering::SeqCst);
        }

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("chronos_vault_syml_e_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        let vault_dir = root.join("vault_user");
        let fake_sys = root.join("fake_sys");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&vault_dir).unwrap();
        std::fs::create_dir_all(&fake_sys).unwrap();

        let target_uid = 4242;
        let target_gid = 4343;
        let user = UserInfo {
            name: "tester".into(),
            uid: target_uid,
            gid: target_gid,
            home: home.clone(),
        };

        // 1. Subprocess helper invokes injectable set_ids with target user's uid/gid
        //    and passes `_user-write --home ... --path ... --mode ...` + stdin bytes.
        use std::os::unix::fs::PermissionsExt;
        let fake_bin = root.join("fake_vault.sh");
        let captured_stdin = root.join("captured_stdin.txt");
        std::fs::write(
            &fake_bin,
            format!(
                "#!/bin/sh\n[ \"$1\" = \"_user-write\" ] || exit 9\ncat > \"{}\"\n",
                captured_stdin.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&fake_bin, std::fs::Permissions::from_mode(0o755)).unwrap();

        SEEN_UID.store(0, Ordering::SeqCst);
        SEEN_GID.store(0, Ordering::SeqCst);
        run_user_write_subprocess(
            &fake_bin,
            &user,
            &home.join("test.txt"),
            b"payload",
            0o600,
            record_ids,
        )
        .unwrap();
        assert_eq!(SEEN_UID.load(Ordering::SeqCst), target_uid);
        assert_eq!(SEEN_GID.load(Ordering::SeqCst), target_gid);
        assert_eq!(std::fs::read(&captured_stdin).unwrap(), b"payload");

        // 2. write_user_file and sync_protected_keys route through the user-write helper with uid/gid.
        let recorded = std::rc::Rc::new(std::cell::RefCell::new(Vec::<(u32, u32, PathBuf, u32)>::new()));
        let rec_clone = recorded.clone();
        TEST_USER_WRITE_OBSERVER.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(move |uid, gid, path, mode| {
                rec_clone.borrow_mut().push((uid, gid, path.to_path_buf(), mode));
            }));
        });
        std::fs::write(vault_dir.join("device_keys.json"), b"k1").unwrap();
        let _ = sync_protected_keys(&user, &vault_dir, true);
        write_user_file(&home.join(".config/autostart/chronos.desktop"), "Exec=chronos_app", &user);
        TEST_USER_WRITE_OBSERVER.with(|slot| {
            *slot.borrow_mut() = None;
        });
        let calls = recorded.borrow();
        assert_eq!(calls.len(), 2);
        assert!(calls.iter().all(|(u, g, _, _)| *u == target_uid && *g == target_gid));

        // 3. Helper directly rejects symlinked target even when home=None (O_NOFOLLOW on last component).
        let outside_file = fake_sys.join("secret");
        std::fs::write(&outside_file, b"keep-me").unwrap();
        let direct_dir = home.join("direct");
        std::fs::create_dir_all(&direct_dir).unwrap();
        let link_file = direct_dir.join("link");
        symlink(&outside_file, &link_file).unwrap();
        assert!(user_write_no_follow(None, &link_file, 0o600, b"bad").is_err());
        assert_eq!(std::fs::read_to_string(&outside_file).unwrap(), "keep-me");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn vault_symlink_l_f_open_user_db_rejects_symlink_and_missing_and_opens_normal() {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!(
            "chronos_vault_open_db_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        // (a) chronos.db is a symlink to another valid SQLite DB -> open_user_db fails, target intact.
        let target_db = root.join("target.db");
        {
            let conn = Connection::open(&target_db).unwrap();
            conn.execute_batch("CREATE TABLE t(v TEXT); INSERT INTO t VALUES ('intact');")
                .unwrap();
        }
        let link_db = root.join("chronos.db");
        symlink(&target_db, &link_db).unwrap();
        assert!(open_user_db(&link_db, true).is_err());
        assert!(open_user_db(&link_db, false).is_err());
        {
            let conn = Connection::open(&target_db).unwrap();
            let val: String = conn
                .query_row("SELECT v FROM t", [], |r| r.get(0))
                .unwrap();
            assert_eq!(val, "intact");
        }

        // (b) missing DB -> error, nothing created.
        let missing_db = root.join("missing.db");
        assert!(open_user_db(&missing_db, true).is_err());
        assert!(open_user_db(&missing_db, false).is_err());
        assert!(!missing_db.exists());

        // (c) normal DB -> opens in both rw and ro modes.
        let normal_db = root.join("normal.db");
        {
            let conn = Connection::open(&normal_db).unwrap();
            conn.execute_batch("CREATE TABLE t(v TEXT); INSERT INTO t VALUES ('ok');")
                .unwrap();
        }
        assert!(open_user_db(&normal_db, false).is_ok());
        assert!(open_user_db(&normal_db, true).is_ok());

        let _ = std::fs::remove_dir_all(&root);
    }

    // ── G-sync rodada 2: `state.json` ilegível não é instalação nova ──

    struct VaultDir(PathBuf);
    impl VaultDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("chronos_gsync2_{tag}_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn state(&self) -> PathBuf {
            self.0.join("state.json")
        }
        fn events(&self) -> Vec<TamperEvent> {
            read_tamper_events_from(&self.0.join("tamper.log"), 100)
        }
    }
    impl Drop for VaultDir {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(self.state(), std::fs::Permissions::from_mode(0o600));
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn nuke_state(until: i64) -> VaultState {
        let mut snapshot = base();
        snapshot.config.insert("anti_cheat_mode".into(), "NUKE".into());
        snapshot.config.insert("anti_cheat_nuke_until_utc".into(), until.to_string());
        VaultState { snapshot, updated_at: 500, ..Default::default() }
    }

    fn off_db() -> Result<Snapshot, String> {
        let mut s = base();
        s.config.insert("anti_cheat_mode".into(), "OFF".into());
        Ok(s)
    }

    type Damage = fn(&Path);
    const DAMAGES: [(&str, Damage); 7] = [
        ("vazio", |p| std::fs::write(p, b"").unwrap()),
        ("truncado", |p| {
            let t = std::fs::read(p).unwrap();
            std::fs::write(p, &t[..t.len() / 2]).unwrap()
        }),
        ("tipo_errado", |p| std::fs::write(p, br#"{"snapshot":[],"updated_at":"x"}"#).unwrap()),
        ("objeto_vazio", |p| std::fs::write(p, b"{}").unwrap()),
        ("sem_permissao", |p| {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o000)).unwrap()
        }),
        ("link", |p| {
            let alvo = p.with_file_name("falso.json");
            std::fs::write(&alvo, serde_json::to_vec(&VaultState { updated_at: 900, ..Default::default() }).unwrap()).unwrap();
            std::fs::remove_file(p).unwrap();
            std::os::unix::fs::symlink(&alvo, p).unwrap()
        }),
        ("apagado", |p| std::fs::remove_file(p).unwrap()),
    ];

    fn is_root() -> bool {
        unsafe { libc::geteuid() == 0 }
    }

    /// Com cópia: o contrato continua valendo (e acaba na hora certa) mesmo com o banco dizendo "desligado".
    #[test]
    fn gsync2_damaged_state_keeps_protection_from_backup() {
        for (name, damage) in DAMAGES {
            if name == "sem_permissao" && is_root() {
                continue;
            }
            let d = VaultDir::new(name);
            write_state_in(&d.0, &nuke_state(2000)).unwrap();
            damage(&d.state());
            let got = load_vault_in(&d.0, off_db).unwrap();
            assert!(!got.first_run, "{name}: virou primeira execução");
            assert!(got.damage.is_some(), "{name}: dano não informado");
            assert!(anti_cheat_active(&got.state.snapshot, 1000), "{name}: Anti-Burla solto");
            assert!(!diff_violations(&got.state.snapshot, &off_db().unwrap(), 1000).is_empty(), "{name}");
            assert!(unlock_decision(&got.state.snapshot, 1000, Some("texto"), None).is_err(), "{name}");
            // Fim do contrato: libera.
            assert!(!anti_cheat_active(&got.state.snapshot, 2001), "{name}: preso depois do fim");
            assert!(unlock_decision(&got.state.snapshot, 2001, None, None).is_ok(), "{name}");
        }
    }

    /// Sem cópia (cofre da rc.1): vale o que o banco diz; sem banco legível, recusa em vez de soltar.
    #[test]
    fn gsync2_damaged_state_without_backup_uses_db_or_refuses() {
        for (name, damage) in DAMAGES.into_iter().filter(|(n, _)| *n != "apagado") {
            if name == "sem_permissao" && is_root() {
                continue;
            }
            let d = VaultDir::new(&format!("sembak_{name}"));
            std::fs::write(d.state(), serde_json::to_vec_pretty(&nuke_state(2000)).unwrap()).unwrap();
            damage(&d.state());
            let err = load_vault_in(&d.0, || Err("banco ilegível".into()));
            assert!(err.is_err(), "{name}: sem nenhuma fonte tem de recusar");
            assert!(std::fs::symlink_metadata(d.state()).is_ok(), "{name}: o arquivo ruim tem de ficar, senão parece instalação nova");
            let got = load_vault_in(&d.0, || Ok(nuke_state(2000).snapshot)).unwrap();
            assert!(anti_cheat_active(&got.state.snapshot, 1000) && !got.first_run && got.damage.is_some(), "{name}");
            assert!(!anti_cheat_active(&got.state.snapshot, 2001), "{name}");
            let got = load_vault_in(&d.0, off_db).unwrap();
            assert!(!anti_cheat_active(&got.state.snapshot, 1000), "{name}: banco sem contrato libera");
        }
    }

    /// Registra e guarda o arquivo ruim uma vez; depois de gravar de novo, o cofre volta ao normal.
    #[test]
    fn gsync2_damage_is_logged_and_kept_aside_once() {
        for (name, damage) in DAMAGES {
            if name == "sem_permissao" && is_root() {
                continue;
            }
            let d = VaultDir::new(&format!("log_{name}"));
            write_state_in(&d.0, &nuke_state(2000)).unwrap();
            damage(&d.state());
            let mut state = VaultState::default();
            for _ in 0..3 {
                let got = load_vault_in(&d.0, off_db).unwrap();
                note_vault_damage_in(&d.0, 1000, got.damage.as_deref().unwrap_or(""));
                state = got.state;
            }
            let events = d.events();
            if name != "apagado" {
                assert_eq!(events.len(), 1, "{name}: {events:?}");
                assert!(std::fs::symlink_metadata(d.0.join("state.json.corrupt")).is_ok(), "{name}");
            }
            assert!(!events.is_empty() && events[0].kind == "vault_state_corrupt", "{name}: {events:?}");
            state.updated_at = 1000;
            write_state_in(&d.0, &state).unwrap();
            let got = load_vault_in(&d.0, off_db).unwrap();
            assert!(got.damage.is_none() && !got.first_run, "{name}: não se recuperou");
            assert!(std::fs::symlink_metadata(d.state()).unwrap().is_file(), "{name}");
        }
    }

    /// Instalação nova não acusa burla; cofre da rc.1 (sem cópia) carrega normal.
    #[test]
    fn gsync2_new_install_and_rc1_vault_load_without_damage() {
        let d = VaultDir::new("nova");
        for dir in [d.0.clone(), d.0.join("ainda_nao_existe")] {
            let got = load_vault_in(&dir, || Err("sem banco".into())).unwrap();
            assert!(got.first_run && got.damage.is_none());
        }
        let rc1 = r#"{"snapshot":{"config":{"anti_cheat_mode":"CHALLENGE"}},"clock":{},"files":{},"updated_at":77}"#;
        std::fs::write(d.state(), rc1).unwrap();
        let got = load_vault_in(&d.0, || Err("sem banco".into())).unwrap();
        assert!(!got.first_run && got.damage.is_none());
        assert_eq!(got.state.updated_at, 77);
        assert!(anti_cheat_active(&got.state.snapshot, 1000));
        assert!(d.events().is_empty());
    }

    #[test]
    fn gsync2_vault_writes_are_durable() {
        use crate::sync::keys::{durable_syncs, reset_durable_syncs};
        let d = VaultDir::new("fsync");
        reset_durable_syncs();
        write_state_in(&d.0, &nuke_state(2000)).unwrap();
        let (f, p) = durable_syncs();
        assert!(f >= 2 && p >= 1, "state.json e cópia sem fsync: arquivo={f} pasta={p}");
        reset_durable_syncs();
        assert!(write_vault_atomic_bytes(&d.0.join("sync_group.json"), b"x", 0o600));
        assert_eq!(durable_syncs(), (1, 1), "write_vault_atomic_bytes");
        reset_durable_syncs();
        let keys = StoredDeviceKeys { ed25519_secret: [1; 32], ed25519_public: [2; 32], x25519_secret: [3; 32], x25519_public: [4; 32] };
        write_device_keys_to(&d.0.join("device_keys.json"), &keys).unwrap();
        assert_eq!(durable_syncs(), (1, 1), "write_device_keys_to");
    }
}
