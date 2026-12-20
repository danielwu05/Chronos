//! Comunicação IPC com o serviço com privilégio (Windows `chronos_guard_win` / Linux `chronos_vault`)
//! para guardar e operar as credenciais da nuvem sem expô-las ao app em modo filho ou com Anti-Burla.

use std::sync::{Arc, OnceLock};

use serde::{Deserialize, Serialize};

use super::account::{CloudAccount, CloudAccountSummary};
use super::backend::{AccountSaveHook, CloudBackend, ListOutcome};
use super::http::{base64_decode, base64_encode};
use crate::sync::SyncError;

pub const GUARD_REQUIRED_CLOUD_MSG: &str =
    "Instale a proteção do Chronos para usar a nuvem neste aparelho";
pub const SERVICE_ACL_SDDL: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardClientError {
    ServiceAbsent(String),
    Corrupt(String),
    Unauthorized(String),
    LooseningRejected(String),
    Network(String),
    Other(String),
}

impl std::fmt::Display for GuardClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ServiceAbsent(m)
            | Self::Corrupt(m)
            | Self::Unauthorized(m)
            | Self::LooseningRejected(m)
            | Self::Network(m)
            | Self::Other(m) => f.write_str(m),
        }
    }
}

impl From<GuardClientError> for SyncError {
    fn from(err: GuardClientError) -> Self {
        match err {
            GuardClientError::ServiceAbsent(_) => {
                SyncError::Network(GUARD_REQUIRED_CLOUD_MSG.to_string())
            }
            GuardClientError::Corrupt(m) => SyncError::Crypto(m),
            GuardClientError::Unauthorized(m) => SyncError::Unauthorized(m),
            GuardClientError::LooseningRejected(reason) => SyncError::LooseningRejected {
                entity_id: "cloud_account".into(),
                reason,
            },
            GuardClientError::Network(m) | GuardClientError::Other(m) => SyncError::Network(m),
        }
    }
}

pub trait CloudGuardClient: Send + Sync {
    fn status(&self) -> Result<CloudAccountSummary, GuardClientError>;
    fn set_account(&self, account: &CloudAccount) -> Result<(), GuardClientError>;
    fn disconnect(
        &self,
        guardian_password: Option<&str>,
        from_guardian_journal: bool,
    ) -> Result<(), GuardClientError>;
    fn probe(&self) -> Result<(), GuardClientError>;
    fn list(&self, device_id: &str) -> Result<ListOutcome, GuardClientError>;
    fn put(&self, device_id: &str, name: &str, data: &[u8]) -> Result<(), GuardClientError>;
    fn get(&self, device_id: &str, name: &str) -> Result<Vec<u8>, GuardClientError>;
    /// M3-4b: o Guard monta o link do convite com a conta dele (ver `CloudInviteLink`).
    fn invite_link(&self, guardian_password: &str, payload_json: &str, code: &str) -> Result<String, GuardClientError> {
        let _ = (guardian_password, payload_json, code);
        Err(GuardClientError::ServiceAbsent(GUARD_REQUIRED_CLOUD_MSG.to_string()))
    }
}

pub struct AbsentGuardClient;

impl CloudGuardClient for AbsentGuardClient {
    fn status(&self) -> Result<CloudAccountSummary, GuardClientError> {
        Err(GuardClientError::ServiceAbsent(
            GUARD_REQUIRED_CLOUD_MSG.to_string(),
        ))
    }

    fn set_account(&self, _account: &CloudAccount) -> Result<(), GuardClientError> {
        Err(GuardClientError::ServiceAbsent(
            GUARD_REQUIRED_CLOUD_MSG.to_string(),
        ))
    }

    fn disconnect(
        &self,
        _guardian_password: Option<&str>,
        _from_guardian_journal: bool,
    ) -> Result<(), GuardClientError> {
        Err(GuardClientError::ServiceAbsent(
            GUARD_REQUIRED_CLOUD_MSG.to_string(),
        ))
    }

    fn probe(&self) -> Result<(), GuardClientError> {
        Err(GuardClientError::ServiceAbsent(
            GUARD_REQUIRED_CLOUD_MSG.to_string(),
        ))
    }

    fn list(&self, _device_id: &str) -> Result<ListOutcome, GuardClientError> {
        Err(GuardClientError::ServiceAbsent(
            GUARD_REQUIRED_CLOUD_MSG.to_string(),
        ))
    }

    fn put(&self, _device_id: &str, _name: &str, _data: &[u8]) -> Result<(), GuardClientError> {
        Err(GuardClientError::ServiceAbsent(
            GUARD_REQUIRED_CLOUD_MSG.to_string(),
        ))
    }

    fn get(&self, _device_id: &str, _name: &str) -> Result<Vec<u8>, GuardClientError> {
        Err(GuardClientError::ServiceAbsent(
            GUARD_REQUIRED_CLOUD_MSG.to_string(),
        ))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum CloudIpcRequest {
    CloudSetAccount {
        account: CloudAccount,
    },
    CloudStatus,
    CloudDisconnect {
        #[serde(default)]
        guardian_password: Option<String>,
        #[serde(default)]
        from_guardian_journal: bool,
    },
    CloudProbe,
    CloudList {
        device_id: String,
    },
    CloudPut {
        device_id: String,
        name: String,
        data_b64: String,
    },
    CloudGet {
        device_id: String,
        name: String,
    },
    /// M3-4b (D5): com a senha do responsável, o Guard põe a conta da nuvem no convite e devolve o link cifrado.
    CloudInviteLink {
        guardian_password: String,
        payload_json: String,
        code: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudIpcResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_status: Option<CloudAccountSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_list: Option<ListOutcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_data_b64: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_error_kind: Option<String>,
}

impl CloudIpcResponse {
    pub fn ok_msg(msg: impl Into<String>) -> Self {
        Self {
            ok: true,
            message: Some(msg.into()),
            cloud_status: None,
            cloud_list: None,
            cloud_data_b64: None,
            cloud_error_kind: None,
        }
    }

    pub fn err_kind(kind: &str, msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: Some(msg.into()),
            cloud_status: None,
            cloud_list: None,
            cloud_data_b64: None,
            cloud_error_kind: Some(kind.to_string()),
        }
    }
}

pub fn response_to_client_error(
    ok: bool,
    message: Option<String>,
    cloud_error_kind: Option<String>,
) -> GuardClientError {
    let _ = ok;
    let msg = message.unwrap_or_else(|| "falha no serviço do Chronos".to_string());
    match cloud_error_kind.as_deref() {
        Some("corrupt") => GuardClientError::Corrupt(msg),
        Some("unauthorized") => GuardClientError::Unauthorized(msg),
        Some("loosening_rejected") => GuardClientError::LooseningRejected(msg),
        Some("not_connected") => GuardClientError::Unauthorized(msg),
        Some("network") => GuardClientError::Network(msg),
        _ => GuardClientError::Other(msg),
    }
}

pub trait PrivilegedCloudStore {
    fn load_account(&self) -> Result<Option<CloudAccount>, SyncError>;
    fn save_account(&self, account: &CloudAccount) -> Result<(), SyncError>;
    fn clear_account(&self) -> Result<(), SyncError>;
    fn save_hook(&self) -> AccountSaveHook;
    fn is_anti_cheat_active(&self) -> bool;
    fn is_parental_child(&self) -> bool;
    fn verify_guardian_password(&self, candidate: &str) -> bool;
    fn has_guardian_disconnect_entry(&self) -> bool;
}

fn validate_segment(s: &str, what: &str) -> Result<(), String> {
    let t = s.trim();
    if t.is_empty()
        || t.len() > 256
        || t == "."
        || t == ".."
        || t.contains("..")
        || t.contains('/')
        || t.contains('\\')
        || t.contains('\0')
        || t.chars().any(|c| c.is_control())
    {
        return Err(format!("{what} inválido"));
    }
    Ok(())
}

fn service_runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("chronos-guard-cloud")
            .enable_all()
            .build()
            .expect("chronos guard cloud runtime")
    })
}

fn run_service_async<F, T>(fut: F) -> T
where
    F: std::future::Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    if tokio::runtime::Handle::try_current().is_ok() {
        std::thread::spawn(move || service_runtime().block_on(fut))
            .join()
            .expect("cloud guard async worker panicked")
    } else {
        service_runtime().block_on(fut)
    }
}

fn map_sync_err(e: SyncError) -> CloudIpcResponse {
    match e {
        SyncError::Unauthorized(m) => CloudIpcResponse::err_kind("unauthorized", m),
        SyncError::Crypto(m) => CloudIpcResponse::err_kind("corrupt", m),
        SyncError::LooseningRejected { reason, .. } => {
            CloudIpcResponse::err_kind("loosening_rejected", reason)
        }
        SyncError::Network(m) => CloudIpcResponse::err_kind("network", m),
        other => CloudIpcResponse::err_kind("other", other.to_string()),
    }
}

fn load_for_op(store: &dyn PrivilegedCloudStore) -> Result<CloudBackend, CloudIpcResponse> {
    match store.load_account() {
        Ok(Some(acc)) => Ok(CloudBackend::with_save_hook(acc, store.save_hook())),
        Ok(None) => Err(CloudIpcResponse::err_kind(
            "not_connected",
            "Nenhuma nuvem conectada no serviço.",
        )),
        Err(SyncError::Crypto(m)) => Err(CloudIpcResponse::err_kind("corrupt", m)),
        Err(e) => Err(map_sync_err(e)),
    }
}

pub fn handle_cloud_ipc_with(
    req: CloudIpcRequest,
    store: &dyn PrivilegedCloudStore,
) -> CloudIpcResponse {
    match req {
        CloudIpcRequest::CloudInviteLink { guardian_password, payload_json, code } => {
            if store.is_parental_child() {
                return CloudIpcResponse::err_kind("loosening_rejected", "Aparelho de filho não gera convite da família.");
            }
            if guardian_password.trim().is_empty() || !store.verify_guardian_password(&guardian_password) {
                return CloudIpcResponse::err_kind("unauthorized", "Senha do responsável incorreta.");
            }
            let Ok(mut payload) = serde_json::from_str::<crate::sync::invite::InvitePayload>(&payload_json) else {
                return CloudIpcResponse::err_kind("other", "convite inválido");
            };
            // O link só vale por pouco tempo: o app não consegue pedir um link de longa duração com a conta.
            let now = crate::trusted_time::system_now_secs();
            if !cfg!(test) && payload.expires_at_utc > now + crate::sync::invite::INVITE_TTL_SECS + 300 {
                return CloudIpcResponse::err_kind("other", "validade do convite inválida");
            }
            let account = match store.load_account() {
                Ok(Some(a)) => a,
                Ok(None) => return CloudIpcResponse::err_kind("other", "Nenhuma nuvem conectada no serviço."),
                Err(e) => return map_sync_err(e),
            };
            payload.cloud_account = account;
            match crate::sync::invite::seal_invite_link(&payload, &code) {
                Ok(link) => CloudIpcResponse::ok_msg(link),
                Err(e) => CloudIpcResponse::err_kind("other", e.message()),
            }
        }
        CloudIpcRequest::CloudSetAccount { account } => {
            if account.provider.trim().is_empty() {
                return CloudIpcResponse::err_kind("other", "provedor de nuvem vazio");
            }
            if store.is_anti_cheat_active() && !store.is_parental_child() {
                if let Ok(Some(existing)) = store.load_account() {
                    if existing != account {
                        return CloudIpcResponse::err_kind(
                            "loosening_rejected",
                            "Anti-Burla ativo: não é possível trocar a conta da nuvem agora.",
                        );
                    }
                    return CloudIpcResponse::ok_msg("credencial da nuvem mantida");
                }
            }
            match store.save_account(&account) {
                Ok(()) => CloudIpcResponse::ok_msg("credencial da nuvem salva no serviço"),
                Err(e) => map_sync_err(e),
            }
        }
        CloudIpcRequest::CloudStatus => match store.load_account() {
            Ok(Some(acc)) => CloudIpcResponse {
                ok: true,
                message: None,
                cloud_status: Some(acc.summary()),
                cloud_list: None,
                cloud_data_b64: None,
                cloud_error_kind: None,
            },
            Ok(None) => CloudIpcResponse {
                ok: true,
                message: None,
                cloud_status: Some(CloudAccountSummary::default()),
                cloud_list: None,
                cloud_data_b64: None,
                cloud_error_kind: None,
            },
            Err(SyncError::Crypto(m)) => CloudIpcResponse::err_kind("corrupt", m),
            Err(e) => map_sync_err(e),
        },
        CloudIpcRequest::CloudDisconnect {
            guardian_password,
            from_guardian_journal,
        } => {
            if store.is_parental_child() {
                if from_guardian_journal {
                    if !store.has_guardian_disconnect_entry() {
                        return CloudIpcResponse::err_kind(
                            "loosening_rejected",
                            "Modo parental: só o responsável pode desconectar a nuvem.",
                        );
                    }
                } else {
                    let Some(pw) = guardian_password.as_deref().filter(|s| !s.trim().is_empty())
                    else {
                        return CloudIpcResponse::err_kind(
                            "loosening_rejected",
                            "Modo parental: só o responsável pode desconectar a nuvem.",
                        );
                    };
                    if !store.verify_guardian_password(pw) {
                        return CloudIpcResponse::err_kind(
                            "unauthorized",
                            "Senha do responsável incorreta para desconectar a nuvem.",
                        );
                    }
                }
            } else if store.is_anti_cheat_active() {
                return CloudIpcResponse::err_kind(
                    "loosening_rejected",
                    "Anti-Burla ativo: não é possível desconectar a nuvem agora.",
                );
            }
            match store.clear_account() {
                Ok(()) => CloudIpcResponse::ok_msg("credencial da nuvem removida do serviço"),
                Err(e) => map_sync_err(e),
            }
        }
        CloudIpcRequest::CloudProbe => {
            let be = match load_for_op(store) {
                Ok(b) => b,
                Err(resp) => return resp,
            };
            match run_service_async(async move { be.probe().await }) {
                Ok(()) => CloudIpcResponse::ok_msg("ok"),
                Err(e) => map_sync_err(e),
            }
        }
        CloudIpcRequest::CloudList { device_id } => {
            if let Err(e) = validate_segment(&device_id, "device_id") {
                return CloudIpcResponse::err_kind("other", e);
            }
            let be = match load_for_op(store) {
                Ok(b) => b,
                Err(resp) => return resp,
            };
            match run_service_async(async move { be.list(&device_id).await }) {
                Ok(list) => CloudIpcResponse {
                    ok: true,
                    message: None,
                    cloud_status: None,
                    cloud_list: Some(list),
                    cloud_data_b64: None,
                    cloud_error_kind: None,
                },
                Err(e) => map_sync_err(e),
            }
        }
        CloudIpcRequest::CloudPut {
            device_id,
            name,
            data_b64,
        } => {
            if let Err(e) = validate_segment(&device_id, "device_id") {
                return CloudIpcResponse::err_kind("other", e);
            }
            if let Err(e) = validate_segment(&name, "name") {
                return CloudIpcResponse::err_kind("other", e);
            }
            if !name.ends_with(super::backend::BATCH_EXT) {
                return CloudIpcResponse::err_kind("other", "extensão de arquivo inválida");
            }
            let data = match base64_decode(&data_b64) {
                Ok(d) => d,
                Err(e) => return CloudIpcResponse::err_kind("other", e),
            };
            let be = match load_for_op(store) {
                Ok(b) => b,
                Err(resp) => return resp,
            };
            match run_service_async(async move { be.put(&device_id, &name, data).await }) {
                Ok(()) => CloudIpcResponse::ok_msg("ok"),
                Err(e) => map_sync_err(e),
            }
        }
        CloudIpcRequest::CloudGet { device_id, name } => {
            if let Err(e) = validate_segment(&device_id, "device_id") {
                return CloudIpcResponse::err_kind("other", e);
            }
            if let Err(e) = validate_segment(&name, "name") {
                return CloudIpcResponse::err_kind("other", e);
            }
            if !name.ends_with(super::backend::BATCH_EXT) {
                return CloudIpcResponse::err_kind("other", "extensão de arquivo inválida");
            }
            let be = match load_for_op(store) {
                Ok(b) => b,
                Err(resp) => return resp,
            };
            match run_service_async(async move { be.get(&device_id, &name).await }) {
                Ok(bytes) => CloudIpcResponse {
                    ok: true,
                    message: None,
                    cloud_status: None,
                    cloud_list: None,
                    cloud_data_b64: Some(base64_encode(&bytes)),
                    cloud_error_kind: None,
                },
                Err(e) => map_sync_err(e),
            }
        }
    }
}

pub fn decode_cloud_ipc_response(
    resp: CloudIpcResponse,
) -> Result<CloudIpcResponse, GuardClientError> {
    if resp.ok {
        Ok(resp)
    } else {
        Err(response_to_client_error(
            resp.ok,
            resp.message,
            resp.cloud_error_kind,
        ))
    }
}

// ───────────────────────── Linux root socket IPC ─────────────────────────

#[cfg(target_os = "linux")]
pub mod linux_ipc {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::io::AsRawFd;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    use rusqlite::{Connection, OpenFlags};

    use super::{
        decode_cloud_ipc_response, handle_cloud_ipc_with, CloudGuardClient, CloudIpcRequest,
        CloudIpcResponse, GuardClientError, PrivilegedCloudStore, GUARD_REQUIRED_CLOUD_MSG,
    };
    use crate::sync::cloud::account::{
        clear_account, load_privileged_account, save_privileged_account, CloudAccount,
        CloudAccountSummary,
    };
    use crate::sync::cloud::backend::{AccountSaveHook, ListOutcome};
    use crate::sync::cloud::http::{base64_decode, base64_encode};
    use crate::sync::SyncError;

    const MAX_IPC_LINE_BYTES: usize = 16 * 1024 * 1024;

    pub struct LinuxVaultCloudStore {
        pub user: String,
        pub db_path: PathBuf,
        pub account_file_override: Option<PathBuf>,
    }

    impl LinuxVaultCloudStore {
        pub fn new(user: impl Into<String>, db_path: PathBuf) -> Self {
            Self {
                user: user.into(),
                db_path,
                account_file_override: None,
            }
        }

        pub fn account_path(&self) -> PathBuf {
            self.account_file_override
                .clone()
                .unwrap_or_else(|| crate::vault::cloud_account_path(&self.user))
        }

        fn open_db_ro(&self) -> Option<Connection> {
            if !self.db_path.is_file() {
                return None;
            }
            Connection::open_with_flags(
                &self.db_path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .ok()
        }

        fn db_config(&self, key: &str) -> Option<String> {
            let conn = self.open_db_ro()?;
            conn.query_row(
                "SELECT value FROM app_config WHERE key = ?1",
                [key],
                |r| r.get::<_, String>(0),
            )
            .ok()
        }
    }

    impl PrivilegedCloudStore for LinuxVaultCloudStore {
        fn load_account(&self) -> Result<Option<CloudAccount>, SyncError> {
            load_privileged_account(&self.account_path())
        }

        fn save_account(&self, account: &CloudAccount) -> Result<(), SyncError> {
            let path = self.account_path();
            if let Some(cloud_root) = path.parent().and_then(|p| p.parent()) {
                let _ = std::fs::create_dir_all(cloud_root);
                let _ = std::fs::set_permissions(cloud_root, std::fs::Permissions::from_mode(0o700));
            }
            save_privileged_account(&path, account)
        }

        fn clear_account(&self) -> Result<(), SyncError> {
            clear_account(&self.account_path())
        }

        fn save_hook(&self) -> AccountSaveHook {
            let path = self.account_path();
            Arc::new(move |acc| save_privileged_account(&path, acc))
        }

        fn is_anti_cheat_active(&self) -> bool {
            if let Some(state) = crate::vault::read_state(&self.user) {
                let now = crate::trusted_time::system_now_secs() + state.clock.offset;
                if crate::vault::anti_cheat_active(&state.snapshot, now) {
                    return true;
                }
            }
            if let Some(conn) = self.open_db_ro() {
                return crate::sync::merge::local_anti_cheat_active(
                    &conn,
                    crate::trusted_time::system_now_secs(),
                );
            }
            false
        }

        fn is_parental_child(&self) -> bool {
            if let Some(state) = crate::vault::read_state(&self.user) {
                let mode = state
                    .snapshot
                    .config
                    .get("app_mode")
                    .map(String::as_str)
                    .unwrap_or("");
                let role = state
                    .snapshot
                    .config
                    .get("device_role")
                    .map(String::as_str)
                    .unwrap_or("");
                if mode.eq_ignore_ascii_case("PARENTAL") && role.eq_ignore_ascii_case("CHILD") {
                    return true;
                }
            }
            let mode = self.db_config("app_mode").unwrap_or_default();
            let role = self.db_config("device_role").unwrap_or_default();
            mode.eq_ignore_ascii_case("PARENTAL") && role.eq_ignore_ascii_case("CHILD")
        }

        fn verify_guardian_password(&self, candidate: &str) -> bool {
            let Some(conn) = self.open_db_ro() else {
                return false;
            };
            let now = crate::trusted_time::now_secs();
            if crate::sync::auth::guardian_password_lockout_remaining_secs(&conn, now) > 0 {
                return false;
            }
            crate::sync::auth::verify_stored_guardian_password(&conn, candidate)
        }

        fn has_guardian_disconnect_entry(&self) -> bool {
            let Some(conn) = self.open_db_ro() else {
                return false;
            };
            let Ok(mut stmt) = conn.prepare(
                "SELECT r.payload_json FROM sync_journal_remote r
                 JOIN paired_devices d ON d.device_id = r.device_id
                 WHERE r.payload_type = ?1 AND r.applied = 1 AND d.revoked = 0
                   AND UPPER(d.role) = 'PARENT'",
            ) else {
                return false;
            };
            let Ok(rows) = stmt.query_map([crate::sync::journal::PAYLOAD_CLOUD_ACCOUNT_UPDATE], |r| {
                r.get::<_, String>(0)
            }) else {
                return false;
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
            best.is_some_and(|(_, is_none)| is_none)
        }
    }

    pub struct LinuxSocketGuardClient {
        socket_path: PathBuf,
    }

    impl Default for LinuxSocketGuardClient {
        fn default() -> Self {
            Self {
                socket_path: crate::vault::guard_socket_path(),
            }
        }
    }

    impl LinuxSocketGuardClient {
        pub fn for_socket(socket_path: PathBuf) -> Self {
            Self { socket_path }
        }

        fn send(&self, req: &CloudIpcRequest) -> Result<CloudIpcResponse, GuardClientError> {
            let mut stream = UnixStream::connect(&self.socket_path).map_err(|e| {
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound
                        | std::io::ErrorKind::ConnectionRefused
                        | std::io::ErrorKind::PermissionDenied
                ) {
                    GuardClientError::ServiceAbsent(GUARD_REQUIRED_CLOUD_MSG.to_string())
                } else {
                    GuardClientError::Network(format!("falha ao falar com o guarda: {e}"))
                }
            })?;
            let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
            let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));
            let mut line = serde_json::to_string(req)
                .map_err(|e| GuardClientError::Other(e.to_string()))?;
            line.push('\n');
            stream
                .write_all(line.as_bytes())
                .map_err(|e| GuardClientError::Network(e.to_string()))?;
            let _ = stream.flush();
            let mut reader = BufReader::new(stream);
            let mut resp_line = String::new();
            reader
                .read_line(&mut resp_line)
                .map_err(|e| GuardClientError::Network(e.to_string()))?;
            if resp_line.trim().is_empty() {
                return Err(GuardClientError::ServiceAbsent(
                    GUARD_REQUIRED_CLOUD_MSG.to_string(),
                ));
            }
            let resp: CloudIpcResponse = serde_json::from_str(resp_line.trim())
                .map_err(|e| GuardClientError::Other(format!("resposta inválida do guarda: {e}")))?;
            decode_cloud_ipc_response(resp)
        }
    }

    impl CloudGuardClient for LinuxSocketGuardClient {
        fn status(&self) -> Result<CloudAccountSummary, GuardClientError> {
            let resp = self.send(&CloudIpcRequest::CloudStatus)?;
            Ok(resp.cloud_status.unwrap_or_default())
        }

        fn set_account(&self, account: &CloudAccount) -> Result<(), GuardClientError> {
            self.send(&CloudIpcRequest::CloudSetAccount {
                account: account.clone(),
            })?;
            Ok(())
        }

        fn disconnect(
            &self,
            guardian_password: Option<&str>,
            from_guardian_journal: bool,
        ) -> Result<(), GuardClientError> {
            self.send(&CloudIpcRequest::CloudDisconnect {
                guardian_password: guardian_password.map(str::to_string),
                from_guardian_journal,
            })?;
            Ok(())
        }

        fn probe(&self) -> Result<(), GuardClientError> {
            self.send(&CloudIpcRequest::CloudProbe)?;
            Ok(())
        }

        fn list(&self, device_id: &str) -> Result<ListOutcome, GuardClientError> {
            let resp = self.send(&CloudIpcRequest::CloudList {
                device_id: device_id.to_string(),
            })?;
            Ok(resp.cloud_list.unwrap_or_default())
        }

        fn put(&self, device_id: &str, name: &str, data: &[u8]) -> Result<(), GuardClientError> {
            self.send(&CloudIpcRequest::CloudPut {
                device_id: device_id.to_string(),
                name: name.to_string(),
                data_b64: base64_encode(data),
            })?;
            Ok(())
        }

        fn get(&self, device_id: &str, name: &str) -> Result<Vec<u8>, GuardClientError> {
            let resp = self.send(&CloudIpcRequest::CloudGet {
                device_id: device_id.to_string(),
                name: name.to_string(),
            })?;
            let b64 = resp.cloud_data_b64.unwrap_or_default();
            base64_decode(&b64).map_err(GuardClientError::Other)
        }

        fn invite_link(&self, guardian_password: &str, payload_json: &str, code: &str) -> Result<String, GuardClientError> {
            let resp = self.send(&CloudIpcRequest::CloudInviteLink {
                guardian_password: guardian_password.to_string(),
                payload_json: payload_json.to_string(),
                code: code.to_string(),
            })?;
            Ok(resp.message.unwrap_or_default())
        }
    }

    fn peer_uid_for_stream(stream: &UnixStream) -> Option<u32> {
        let mut cred = libc::ucred {
            pid: 0,
            uid: u32::MAX,
            gid: u32::MAX,
        };
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        let rc = unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                &mut cred as *mut libc::ucred as *mut libc::c_void,
                &mut len,
            )
        };
        (rc == 0).then_some(cred.uid)
    }

    fn read_limited_line(stream: &UnixStream) -> Result<String, String> {
        let mut reader = BufReader::new(stream);
        let mut buf = Vec::with_capacity(512);
        let mut byte = [0u8; 1];
        loop {
            use std::io::Read;
            match reader.read(&mut byte) {
                Ok(0) => break,
                Ok(_) => {
                    buf.push(byte[0]);
                    if byte[0] == b'\n' || buf.len() >= MAX_IPC_LINE_BYTES {
                        break;
                    }
                }
                Err(e) => return Err(e.to_string()),
            }
        }
        String::from_utf8(buf).map_err(|e| e.to_string())
    }

    pub fn bind_linux_guard_socket(
        socket_path: &Path,
        target_user: &str,
    ) -> Result<UnixListener, String> {
        if let Some(parent) = socket_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o755));
        }
        let _ = std::fs::remove_file(socket_path);
        let listener = UnixListener::bind(socket_path).map_err(|e| e.to_string())?;
        let _ = std::fs::set_permissions(socket_path, std::fs::Permissions::from_mode(0o600));
        if unsafe { libc::geteuid() } == 0 {
            if let Some(info) = crate::vault::lookup_user(target_user) {
                let _ = std::os::unix::fs::chown(socket_path, Some(info.uid), Some(info.gid));
            }
        }
        Ok(listener)
    }

    pub fn serve_linux_guard_socket<S: PrivilegedCloudStore + Send + Sync + 'static>(
        socket_path: &Path,
        target_user: &str,
        store: Arc<S>,
        stop: Arc<AtomicBool>,
    ) -> Result<(), String> {
        let listener = bind_linux_guard_socket(socket_path, target_user)?;
        let expected_uid = crate::vault::lookup_user(target_user).map(|u| u.uid);
        serve_linux_guard_listener(listener, expected_uid, store, stop)
    }

    pub fn serve_linux_guard_listener<S: PrivilegedCloudStore + Send + Sync + 'static>(
        listener: UnixListener,
        expected_uid: Option<u32>,
        store: Arc<S>,
        stop: Arc<AtomicBool>,
    ) -> Result<(), String> {
        let _ = listener.set_nonblocking(true);
        let current_euid = unsafe { libc::geteuid() };
        while !stop.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let uid_ok = match peer_uid_for_stream(&stream) {
                        Some(uid) => {
                            uid == 0
                                || uid == current_euid
                                || expected_uid.is_some_and(|exp| uid == exp)
                        }
                        None => false,
                    };
                    if !uid_ok {
                        let resp = CloudIpcResponse::err_kind("unauthorized", "acesso negado");
                        if let Ok(mut json) = serde_json::to_string(&resp) {
                            json.push('\n');
                            let _ = stream.write_all(json.as_bytes());
                        }
                        continue;
                    }
                    let st = Arc::clone(&store);
                    std::thread::spawn(move || {
                        if let Ok(line) = read_limited_line(&stream) {
                            if !line.trim().is_empty() {
                                let resp = match serde_json::from_str::<CloudIpcRequest>(line.trim())
                                {
                                    Ok(req) => handle_cloud_ipc_with(req, st.as_ref()),
                                    Err(e) => CloudIpcResponse::err_kind(
                                        "other",
                                        format!("requisição IPC inválida: {e}"),
                                    ),
                                };
                                if let Ok(mut json) = serde_json::to_string(&resp) {
                                    json.push('\n');
                                    let _ = stream.write_all(json.as_bytes());
                                    let _ = stream.flush();
                                }
                            }
                        }
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(_) => break,
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
pub use linux_ipc::{
    serve_linux_guard_listener, serve_linux_guard_socket, LinuxSocketGuardClient,
    LinuxVaultCloudStore,
};

// ───────────────────────── Windows named-pipe IPC client ─────────────────────────

#[cfg(target_os = "windows")]
pub mod windows_ipc {
    use super::{
        decode_cloud_ipc_response, CloudGuardClient, CloudIpcRequest, CloudIpcResponse,
        GuardClientError, GUARD_REQUIRED_CLOUD_MSG,
    };
    use crate::platform::windows::guard::{send_raw_pipe_request, GUARD_PIPE_NAME};
    use crate::sync::cloud::account::{CloudAccount, CloudAccountSummary};
    use crate::sync::cloud::backend::ListOutcome;
    use crate::sync::cloud::http::{base64_decode, base64_encode};

    pub struct WindowsPipeGuardClient;

    impl WindowsPipeGuardClient {
        fn send(&self, req: &CloudIpcRequest) -> Result<CloudIpcResponse, GuardClientError> {
            let line = serde_json::to_string(req)
                .map_err(|e| GuardClientError::Other(e.to_string()))?;
            let resp_line = send_raw_pipe_request(GUARD_PIPE_NAME, &line)
                .map_err(|_| GuardClientError::ServiceAbsent(GUARD_REQUIRED_CLOUD_MSG.to_string()))?;
            let resp: CloudIpcResponse = serde_json::from_str(resp_line.trim())
                .map_err(|e| GuardClientError::Other(format!("resposta inválida do guarda: {e}")))?;
            decode_cloud_ipc_response(resp)
        }
    }

    impl CloudGuardClient for WindowsPipeGuardClient {
        fn status(&self) -> Result<CloudAccountSummary, GuardClientError> {
            let resp = self.send(&CloudIpcRequest::CloudStatus)?;
            Ok(resp.cloud_status.unwrap_or_default())
        }

        fn set_account(&self, account: &CloudAccount) -> Result<(), GuardClientError> {
            self.send(&CloudIpcRequest::CloudSetAccount {
                account: account.clone(),
            })?;
            Ok(())
        }

        fn disconnect(
            &self,
            guardian_password: Option<&str>,
            from_guardian_journal: bool,
        ) -> Result<(), GuardClientError> {
            self.send(&CloudIpcRequest::CloudDisconnect {
                guardian_password: guardian_password.map(str::to_string),
                from_guardian_journal,
            })?;
            Ok(())
        }

        fn probe(&self) -> Result<(), GuardClientError> {
            self.send(&CloudIpcRequest::CloudProbe)?;
            Ok(())
        }

        fn list(&self, device_id: &str) -> Result<ListOutcome, GuardClientError> {
            let resp = self.send(&CloudIpcRequest::CloudList {
                device_id: device_id.to_string(),
            })?;
            Ok(resp.cloud_list.unwrap_or_default())
        }

        fn put(&self, device_id: &str, name: &str, data: &[u8]) -> Result<(), GuardClientError> {
            self.send(&CloudIpcRequest::CloudPut {
                device_id: device_id.to_string(),
                name: name.to_string(),
                data_b64: base64_encode(data),
            })?;
            Ok(())
        }

        fn get(&self, device_id: &str, name: &str) -> Result<Vec<u8>, GuardClientError> {
            let resp = self.send(&CloudIpcRequest::CloudGet {
                device_id: device_id.to_string(),
                name: name.to_string(),
            })?;
            let b64 = resp.cloud_data_b64.unwrap_or_default();
            base64_decode(&b64).map_err(GuardClientError::Other)
        }

        fn invite_link(&self, guardian_password: &str, payload_json: &str, code: &str) -> Result<String, GuardClientError> {
            let resp = self.send(&CloudIpcRequest::CloudInviteLink {
                guardian_password: guardian_password.to_string(),
                payload_json: payload_json.to_string(),
                code: code.to_string(),
            })?;
            Ok(resp.message.unwrap_or_default())
        }
    }
}

// ───────────────────────── Default client & test scope ─────────────────────────

#[cfg(test)]
std::thread_local! {
    static TEST_GUARD_CLIENT: std::cell::RefCell<Option<Arc<dyn CloudGuardClient>>> =
        const { std::cell::RefCell::new(None) };
}

pub fn default_guard_client() -> Arc<dyn CloudGuardClient> {
    #[cfg(test)]
    {
        if let Some(c) = TEST_GUARD_CLIENT.with(|cell| cell.borrow().clone()) {
            return c;
        }
        Arc::new(AbsentGuardClient)
    }
    #[cfg(not(test))]
    {
        #[cfg(target_os = "windows")]
        {
            Arc::new(windows_ipc::WindowsPipeGuardClient)
        }
        #[cfg(target_os = "linux")]
        {
            Arc::new(LinuxSocketGuardClient::default())
        }
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        {
            Arc::new(AbsentGuardClient)
        }
    }
}

#[cfg(test)]
pub struct TestGuardScope {
    prev: Option<Arc<dyn CloudGuardClient>>,
}

#[cfg(test)]
impl TestGuardScope {
    pub fn install(client: Arc<dyn CloudGuardClient>) -> Self {
        let prev = TEST_GUARD_CLIENT.with(|cell| cell.borrow_mut().replace(client));
        Self { prev }
    }
}

#[cfg(test)]
impl Drop for TestGuardScope {
    fn drop(&mut self) {
        let prev = self.prev.take();
        TEST_GUARD_CLIENT.with(|cell| {
            *cell.borrow_mut() = prev;
        });
    }
}

#[cfg(all(test, target_os = "linux"))]
pub struct TestLinuxGuardHandle {
    socket_path: std::path::PathBuf,
    cloud_file: std::path::PathBuf,
    stop: Arc<std::sync::atomic::AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

#[cfg(all(test, target_os = "linux"))]
impl TestLinuxGuardHandle {
    pub fn client(&self) -> Arc<dyn CloudGuardClient> {
        Arc::new(LinuxSocketGuardClient::for_socket(self.socket_path.clone()))
    }

    pub fn cloud_account_file(&self) -> &std::path::Path {
        &self.cloud_file
    }
}

#[cfg(all(test, target_os = "linux"))]
impl Drop for TestLinuxGuardHandle {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
pub fn start_linux_test_guard_server(
    srv_dir: std::path::PathBuf,
    user: &str,
    db_path: std::path::PathBuf,
) -> TestLinuxGuardHandle {
    use std::sync::atomic::AtomicBool;
    let socket_path = srv_dir.join("guard.sock");
    let cloud_file = srv_dir.join("var_lib_chronos").join(user).join("cloud_account.json");
    let store = Arc::new(LinuxVaultCloudStore {
        user: user.to_string(),
        db_path,
        account_file_override: Some(cloud_file.clone()),
    });
    let listener = linux_ipc::bind_linux_guard_socket(&socket_path, user).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_srv = Arc::clone(&stop);
    let join = std::thread::spawn(move || {
        let _ = serve_linux_guard_listener(listener, None, store, stop_srv);
    });
    TestLinuxGuardHandle {
        socket_path,
        cloud_file,
        stop,
        join: Some(join),
    }
}

#[cfg(test)]
pub struct TestGuardHandle {
    #[cfg(target_os = "linux")]
    inner: TestLinuxGuardHandle,
    #[cfg(not(target_os = "linux"))]
    cloud_file: std::path::PathBuf,
    #[cfg(not(target_os = "linux"))]
    client: Arc<dyn CloudGuardClient>,
}

#[cfg(test)]
impl TestGuardHandle {
    pub fn client(&self) -> Arc<dyn CloudGuardClient> {
        #[cfg(target_os = "linux")]
        {
            self.inner.client()
        }
        #[cfg(not(target_os = "linux"))]
        {
            Arc::clone(&self.client)
        }
    }

    pub fn cloud_account_file(&self) -> &std::path::Path {
        #[cfg(target_os = "linux")]
        {
            self.inner.cloud_account_file()
        }
        #[cfg(not(target_os = "linux"))]
        {
            &self.cloud_file
        }
    }
}

#[cfg(all(test, not(target_os = "linux")))]
mod portable_test_guard {
    use std::path::PathBuf;
    use std::sync::Arc;

    use rusqlite::{Connection, OpenFlags};

    use super::{
        decode_cloud_ipc_response, handle_cloud_ipc_with, CloudGuardClient, CloudIpcRequest,
        CloudIpcResponse, GuardClientError, PrivilegedCloudStore,
    };
    use crate::sync::cloud::account::{
        clear_account, load_privileged_account, save_privileged_account, CloudAccount,
        CloudAccountSummary,
    };
    use crate::sync::cloud::backend::{AccountSaveHook, ListOutcome};
    use crate::sync::cloud::http::{base64_decode, base64_encode};
    use crate::sync::SyncError;

    pub(super) struct PortableTestCloudStore {
        pub(super) db_path: PathBuf,
        pub(super) account_file: PathBuf,
    }

    impl PortableTestCloudStore {
        fn open_db_ro(&self) -> Option<Connection> {
            if !self.db_path.is_file() {
                return None;
            }
            Connection::open_with_flags(
                &self.db_path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .ok()
        }

        fn db_config(&self, key: &str) -> Option<String> {
            let conn = self.open_db_ro()?;
            conn.query_row(
                "SELECT value FROM app_config WHERE key = ?1",
                [key],
                |r| r.get::<_, String>(0),
            )
            .ok()
        }
    }

    impl PrivilegedCloudStore for PortableTestCloudStore {
        fn load_account(&self) -> Result<Option<CloudAccount>, SyncError> {
            load_privileged_account(&self.account_file)
        }

        fn save_account(&self, account: &CloudAccount) -> Result<(), SyncError> {
            save_privileged_account(&self.account_file, account)
        }

        fn clear_account(&self) -> Result<(), SyncError> {
            clear_account(&self.account_file)
        }

        fn save_hook(&self) -> AccountSaveHook {
            let path = self.account_file.clone();
            Arc::new(move |acc| save_privileged_account(&path, acc))
        }

        fn is_anti_cheat_active(&self) -> bool {
            if let Some(conn) = self.open_db_ro() {
                return crate::sync::merge::local_anti_cheat_active(
                    &conn,
                    crate::trusted_time::system_now_secs(),
                );
            }
            false
        }

        fn is_parental_child(&self) -> bool {
            let mode = self.db_config("app_mode").unwrap_or_default();
            let role = self.db_config("device_role").unwrap_or_default();
            mode.eq_ignore_ascii_case("PARENTAL") && role.eq_ignore_ascii_case("CHILD")
        }

        fn verify_guardian_password(&self, candidate: &str) -> bool {
            let Some(conn) = self.open_db_ro() else {
                return false;
            };
            let now = crate::trusted_time::now_secs();
            if crate::sync::auth::guardian_password_lockout_remaining_secs(&conn, now) > 0 {
                return false;
            }
            crate::sync::auth::verify_stored_guardian_password(&conn, candidate)
        }

        fn has_guardian_disconnect_entry(&self) -> bool {
            let Some(conn) = self.open_db_ro() else {
                return false;
            };
            let Ok(mut stmt) = conn.prepare(
                "SELECT r.payload_json FROM sync_journal_remote r
                 JOIN paired_devices d ON d.device_id = r.device_id
                 WHERE r.payload_type = ?1 AND r.applied = 1 AND d.revoked = 0
                   AND UPPER(d.role) = 'PARENT'",
            ) else {
                return false;
            };
            let Ok(rows) = stmt.query_map([crate::sync::journal::PAYLOAD_CLOUD_ACCOUNT_UPDATE], |r| {
                r.get::<_, String>(0)
            }) else {
                return false;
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
            best.is_some_and(|(_, is_none)| is_none)
        }
    }

    pub(super) struct LocalTestGuardClient {
        pub(super) store: Arc<PortableTestCloudStore>,
    }

    impl LocalTestGuardClient {
        fn send(&self, req: CloudIpcRequest) -> Result<CloudIpcResponse, GuardClientError> {
            decode_cloud_ipc_response(handle_cloud_ipc_with(req, self.store.as_ref()))
        }
    }

    impl CloudGuardClient for LocalTestGuardClient {
        fn status(&self) -> Result<CloudAccountSummary, GuardClientError> {
            let resp = self.send(CloudIpcRequest::CloudStatus)?;
            Ok(resp.cloud_status.unwrap_or_default())
        }

        fn set_account(&self, account: &CloudAccount) -> Result<(), GuardClientError> {
            self.send(CloudIpcRequest::CloudSetAccount {
                account: account.clone(),
            })?;
            Ok(())
        }

        fn disconnect(
            &self,
            guardian_password: Option<&str>,
            from_guardian_journal: bool,
        ) -> Result<(), GuardClientError> {
            self.send(CloudIpcRequest::CloudDisconnect {
                guardian_password: guardian_password.map(str::to_string),
                from_guardian_journal,
            })?;
            Ok(())
        }

        fn probe(&self) -> Result<(), GuardClientError> {
            self.send(CloudIpcRequest::CloudProbe)?;
            Ok(())
        }

        fn list(&self, device_id: &str) -> Result<ListOutcome, GuardClientError> {
            let resp = self.send(CloudIpcRequest::CloudList {
                device_id: device_id.to_string(),
            })?;
            Ok(resp.cloud_list.unwrap_or_default())
        }

        fn put(&self, device_id: &str, name: &str, data: &[u8]) -> Result<(), GuardClientError> {
            self.send(CloudIpcRequest::CloudPut {
                device_id: device_id.to_string(),
                name: name.to_string(),
                data_b64: base64_encode(data),
            })?;
            Ok(())
        }

        fn get(&self, device_id: &str, name: &str) -> Result<Vec<u8>, GuardClientError> {
            let resp = self.send(CloudIpcRequest::CloudGet {
                device_id: device_id.to_string(),
                name: name.to_string(),
            })?;
            let b64 = resp.cloud_data_b64.unwrap_or_default();
            base64_decode(&b64).map_err(GuardClientError::Other)
        }

        fn invite_link(
            &self,
            guardian_password: &str,
            payload_json: &str,
            code: &str,
        ) -> Result<String, GuardClientError> {
            let resp = self.send(CloudIpcRequest::CloudInviteLink {
                guardian_password: guardian_password.to_string(),
                payload_json: payload_json.to_string(),
                code: code.to_string(),
            })?;
            Ok(resp.message.unwrap_or_default())
        }
    }
}

#[cfg(test)]
pub fn start_test_guard_server(
    srv_dir: std::path::PathBuf,
    user: &str,
    db_path: std::path::PathBuf,
) -> TestGuardHandle {
    #[cfg(target_os = "linux")]
    {
        TestGuardHandle {
            inner: start_linux_test_guard_server(srv_dir, user, db_path),
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let cloud_file = srv_dir
            .join("var_lib_chronos")
            .join(user)
            .join("cloud_account.json");
        let store = Arc::new(portable_test_guard::PortableTestCloudStore {
            db_path,
            account_file: cloud_file.clone(),
        });
        let client: Arc<dyn CloudGuardClient> =
            Arc::new(portable_test_guard::LocalTestGuardClient { store });
        TestGuardHandle { cloud_file, client }
    }
}
