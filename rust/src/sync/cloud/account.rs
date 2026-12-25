//! Conta de nuvem do aparelho (credenciais WebDAV ou tokens OAuth) e config de client IDs.
//!
//! A conta fica num arquivo ao lado da chave do grupo (`cloud_account.json`): no Windows protegido
//! por DPAPI (escopo do usuário); no Linux/Android em texto no diretório privado com `0o600`,
//! como as chaves da S1.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::sync::SyncError;

pub const PROVIDER_WEBDAV: &str = "webdav";
pub const PROVIDER_GDRIVE: &str = "gdrive";
pub const PROVIDER_ONEDRIVE: &str = "onedrive";
pub const PROVIDER_DROPBOX: &str = "dropbox";

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudAccount {
    pub provider: String,
    /// Texto mostrado na tela (host do WebDAV ou nome do provedor).
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub webdav_url: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: String,
    #[serde(default)]
    pub expires_at_utc: i64,
}

impl std::fmt::Debug for CloudAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CloudAccount")
            .field("provider", &self.provider)
            .field("label", &self.label)
            .field("secrets", &"<redacted>")
            .finish()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudAccountSummary {
    pub connected: bool,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corrupt_error: Option<String>,
}

impl CloudAccount {
    pub fn summary(&self) -> CloudAccountSummary {
        CloudAccountSummary {
            connected: !self.provider.trim().is_empty(),
            provider: self.provider.clone(),
            label: self.label.clone(),
            corrupt_error: None,
        }
    }

    pub fn webdav(url: &str, username: &str, password: &str) -> Self {
        let url = url.trim().trim_end_matches('/').to_string();
        let host = url
            .split("://")
            .nth(1)
            .unwrap_or(&url)
            .split('/')
            .next()
            .unwrap_or("")
            .to_string();
        Self {
            provider: PROVIDER_WEBDAV.into(),
            label: host,
            webdav_url: url,
            username: username.trim().to_string(),
            password: password.to_string(),
            ..Default::default()
        }
    }
}

pub fn provider_display_name(provider: &str) -> &'static str {
    match provider {
        PROVIDER_WEBDAV => "WebDAV / Nextcloud",
        PROVIDER_GDRIVE => "Google Drive",
        PROVIDER_ONEDRIVE => "OneDrive",
        PROVIDER_DROPBOX => "Dropbox",
        _ => "Nuvem",
    }
}

pub fn provider_unavailable_message(provider: &str) -> String {
    format!(
        "{} não está disponível nesta versão do Chronos. Atualize o app ou conecte outra nuvem.",
        provider_display_name(provider)
    )
}

pub fn account_path(group_key_path: &Path) -> PathBuf {
    group_key_path.with_file_name("cloud_account.json")
}

#[cfg(target_os = "windows")]
const DPAPI_ENTROPY: &[u8] = b"chronos-sync-cloud-account-v1";
#[cfg(target_os = "windows")]
const SERVICE_DPAPI_ENTROPY: &[u8] = b"chronos-sync-cloud-service-v1";

#[derive(Serialize, Deserialize)]
struct Envelope {
    format: String,
    ciphertext_hex: String,
}

fn load_account_with_entropy(path: &Path, _entropy: &[u8]) -> Result<Option<CloudAccount>, SyncError> {
    let text = match crate::sync::keys::read_file_when_free(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(SyncError::Io(e.to_string())),
    };
    #[cfg(target_os = "windows")]
    {
        let env: Envelope = serde_json::from_str(&text)
            .map_err(|e| SyncError::Crypto(format!("conta de nuvem inválida: {e}")))?;
        let cipher = crate::sync::journal::decode_hex_vec(&env.ciphertext_hex)
            .map_err(SyncError::Crypto)?;
        let plain = crate::platform::windows::dpapi_unprotect(&cipher, _entropy)
            .map_err(SyncError::Crypto)?;
        let _ = &env.format;
        serde_json::from_slice(&plain)
            .map(Some)
            .map_err(|e| SyncError::Crypto(format!("conta de nuvem inválida: {e}")))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = std::marker::PhantomData::<Envelope>;
        serde_json::from_str(&text)
            .map(Some)
            .map_err(|e| SyncError::Crypto(format!("conta de nuvem inválida: {e}")))
    }
}

pub fn load_account(path: &Path) -> Result<Option<CloudAccount>, SyncError> {
    #[cfg(target_os = "windows")]
    let ent = DPAPI_ENTROPY;
    #[cfg(not(target_os = "windows"))]
    let ent = b"";
    load_account_with_entropy(path, ent)
}

pub fn load_privileged_account(path: &Path) -> Result<Option<CloudAccount>, SyncError> {
    #[cfg(target_os = "windows")]
    let ent = SERVICE_DPAPI_ENTROPY;
    #[cfg(not(target_os = "windows"))]
    let ent = b"";
    load_account_with_entropy(path, ent)
}

fn save_account_with_entropy(
    path: &Path,
    account: &CloudAccount,
    _entropy: &[u8],
    _format: &str,
    dir_mode_restricted: bool,
) -> Result<(), SyncError> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| SyncError::Io(e.to_string()))?;
        #[cfg(unix)]
        if dir_mode_restricted {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
    }
    let _ = dir_mode_restricted;
    let plain =
        serde_json::to_vec(account).map_err(|e| SyncError::Serialization(e.to_string()))?;
    #[cfg(target_os = "windows")]
    let payload = {
        let sealed = crate::platform::windows::dpapi_protect(&plain, _entropy)
            .map_err(SyncError::Crypto)?;
        serde_json::to_vec_pretty(&Envelope {
            format: _format.into(),
            ciphertext_hex: crate::sync::journal::encode_hex(&sealed),
        })
        .map_err(|e| SyncError::Serialization(e.to_string()))?
    };
    #[cfg(not(target_os = "windows"))]
    let payload = plain;

    // Temporário único e já criado 0600: app e daemon podem gravar ao mesmo tempo.
    crate::sync::keys::atomic_write_key_file(path, &payload)
}

pub fn save_account(path: &Path, account: &CloudAccount) -> Result<(), SyncError> {
    #[cfg(target_os = "windows")]
    let (ent, fmt) = (DPAPI_ENTROPY, "windows-dpapi-v1");
    #[cfg(not(target_os = "windows"))]
    let (ent, fmt) = (b"" as &[u8], "");
    save_account_with_entropy(path, account, ent, fmt, false)
}

pub fn save_privileged_account(path: &Path, account: &CloudAccount) -> Result<(), SyncError> {
    #[cfg(target_os = "windows")]
    let (ent, fmt) = (SERVICE_DPAPI_ENTROPY, "windows-dpapi-service-v1");
    #[cfg(not(target_os = "windows"))]
    let (ent, fmt) = (b"" as &[u8], "");
    save_account_with_entropy(path, account, ent, fmt, true)
}

pub fn clear_account(path: &Path) -> Result<(), SyncError> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(SyncError::Io(e.to_string())),
    }
}

// ───────────────────────── Client IDs OAuth (config de build) ─────────────────────────

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct OAuthClient {
    #[serde(default)]
    pub client_id: String,
    #[serde(default)]
    pub client_secret: String,
}

const EMBEDDED_CLIENTS_JSON: &str = include_str!(concat!(env!("OUT_DIR"), "/cloud_clients.json"));

pub fn parse_clients(json: &str) -> BTreeMap<String, OAuthClient> {
    let parsed: BTreeMap<String, OAuthClient> = serde_json::from_str(json).unwrap_or_default();
    parsed
        .into_iter()
        .filter(|(_, c)| {
            let id = c.client_id.trim();
            !id.is_empty() && !id.contains("SEU") && !id.starts_with("00000000-")
        })
        .collect()
}

/// Client IDs conhecidos (embutidos no build). Provedor ausente = desativado na UI.
pub fn oauth_clients() -> BTreeMap<String, OAuthClient> {
    parse_clients(EMBEDDED_CLIENTS_JSON)
}

pub fn oauth_client_for(provider: &str) -> Option<OAuthClient> {
    oauth_clients().remove(provider)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// App e daemon gravam a conta ao renovar o token: nunca falhar nem deixar JSON pela metade.
    #[test]
    fn gsync_concurrent_saves_never_fail_or_leave_partial_account() {
        let dir = std::env::temp_dir().join(format!("chronos_acc_conc_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cloud_account.json");
        let mk = |n: usize| CloudAccount {
            provider: "gdrive".into(),
            access_token: "x".repeat(1 + n * 4000),
            ..Default::default()
        };
        save_account(&path, &mk(0)).unwrap();
        let errors: Vec<String> = std::thread::scope(|s| {
            let hs: Vec<_> = (0..6usize)
                .map(|t| {
                    let (path, mk) = (&path, &mk);
                    s.spawn(move || {
                        let mut errs = Vec::new();
                        for i in 0..60 {
                            if let Err(e) = save_account(path, &mk((t + i) % 7)) {
                                errs.push(format!("gravar: {e}"));
                            }
                            match load_account(path) {
                                Ok(Some(_)) => {}
                                other => errs.push(format!("ler: {:?}", other.map(|o| o.is_some()))),
                            }
                        }
                        errs
                    })
                })
                .collect();
            hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
        });
        let leftovers = std::fs::read_dir(&dir).unwrap().count();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(errors.is_empty(), "{} erros, ex.: {}", errors.len(), errors[0]);
        assert_eq!(leftovers, 1, "sobrou arquivo temporário");
    }

    /// Outro processo (serviço, antivírus) segura o arquivo por um instante: ler e gravar esperam em vez de falhar.
    #[cfg(target_os = "windows")]
    #[test]
    fn account_busy_for_a_moment_is_still_read_and_saved() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("chronos_acc_busy_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cloud_account.json");
        let acc = |t: &str| CloudAccount { provider: "gdrive".into(), access_token: t.into(), ..Default::default() };
        save_account(&path, &acc("a")).unwrap();
        let hold = || {
            let f = std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(200));
                drop(f);
            })
        };
        let h = hold();
        let read = load_account(&path).map(|a| a.map(|a| a.access_token));
        h.join().unwrap();
        let h = hold();
        let saved = save_account(&path, &acc("b"));
        h.join().unwrap();
        let after = load_account(&path).map(|a| a.map(|a| a.access_token));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(matches!(&read, Ok(Some(t)) if t == "a"), "ler: {read:?}");
        assert!(saved.is_ok(), "gravar: {saved:?}");
        assert!(matches!(&after, Ok(Some(t)) if t == "b"), "depois: {after:?}");
    }

    #[test]
    fn example_ids_are_ignored_and_real_ones_kept() {
        let c = parse_clients(
            r#"{"gdrive":{"client_id":"SEU-ID.apps.googleusercontent.com"},
                "dropbox":{"client_id":"abc123"},
                "onedrive":{"client_id":"00000000-0000-0000-0000-000000000000"}}"#,
        );
        assert_eq!(c.keys().collect::<Vec<_>>(), vec!["dropbox"]);
        assert!(parse_clients("not json").is_empty());
    }

    #[test]
    fn account_roundtrip_and_debug_is_redacted() {
        let dir = std::env::temp_dir().join(format!("chronos_cloud_acc_{}", std::process::id()));
        let path = account_path(&dir.join("sync_group.json"));
        let _ = clear_account(&path);
        assert!(load_account(&path).unwrap().is_none());
        let acc = CloudAccount::webdav("https://dav.example.com/remote.php/dav/", "ana", "s3cret");
        assert_eq!(acc.label, "dav.example.com");
        assert!(!format!("{acc:?}").contains("s3cret"));
        save_account(&path, &acc).unwrap();
        assert_eq!(load_account(&path).unwrap().unwrap(), acc);
        clear_account(&path).unwrap();
        assert!(load_account(&path).unwrap().is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
