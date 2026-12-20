//! Chaves do aparelho (Ed25519 + X25519) e chave simétrica do grupo.

use std::path::Path;

use ed25519_dalek::{Signer, SigningKey, VerifyingKey};
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret as X25519StaticSecret};
use zeroize::{Zeroize, ZeroizeOnDrop};

use super::SyncError;

#[cfg(target_os = "linux")]
use crate::vault::StoredDeviceKeys;

#[cfg(not(target_os = "linux"))]
#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, Zeroize, ZeroizeOnDrop)]
struct StoredDeviceKeys {
    ed25519_secret: [u8; 32],
    ed25519_public: [u8; 32],
    x25519_secret: [u8; 32],
    x25519_public: [u8; 32],
}

#[cfg(target_os = "windows")]
const WINDOWS_DPAPI_FORMAT: &str = "windows-dpapi-v1";
#[cfg(target_os = "windows")]
const WINDOWS_DPAPI_ENTROPY: &[u8] = b"chronos-sync-device-keys-v1";

/// Abstração para cifrar e decifrar as chaves do aparelho armazenadas em repouso.
///
/// Estratégia por plataforma:
/// - **Linux:** protegido pelo cofre root (`vault.rs` em `/var/lib/chronos/vault/<user>/`,
///   permissão `0o600`), com fallback local apenas em desenvolvimento/sem privilégios de root.
/// - **Windows:** protegido via DPAPI (`CryptProtectData` / `CryptUnprotectData`, escopo do
///   usuário atual, em `crate::platform::windows`); apenas o envelope cifrado vai para o disco.
/// - **Android:** armazenado no diretório privado interno do app (`data_dir()` / diretório do
///   banco), já isolado por UID pelo sandbox do Android (`0o700` no diretório + `0o600` no arquivo).
pub trait KeyEnvelopeCipher {
    fn format_id(&self) -> &'static str;
    fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>, SyncError>;
    fn open(&self, ciphertext: &[u8]) -> Result<Vec<u8>, SyncError>;
}

#[derive(serde::Serialize, serde::Deserialize)]
struct ProtectedKeyEnvelope {
    format: String,
    ciphertext_hex: String,
}

#[cfg(target_os = "windows")]
struct WindowsDpapiCipher;

#[cfg(target_os = "windows")]
impl KeyEnvelopeCipher for WindowsDpapiCipher {
    fn format_id(&self) -> &'static str {
        WINDOWS_DPAPI_FORMAT
    }

    fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>, SyncError> {
        crate::platform::windows::dpapi_protect(plaintext, WINDOWS_DPAPI_ENTROPY)
            .map_err(SyncError::Crypto)
    }

    fn open(&self, ciphertext: &[u8]) -> Result<Vec<u8>, SyncError> {
        crate::platform::windows::dpapi_unprotect(ciphertext, WINDOWS_DPAPI_ENTROPY)
            .map_err(SyncError::Crypto)
    }
}

/// Par de chaves públicas de um aparelho pareado.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PeerPublicKeys {
    pub ed25519_public: [u8; 32],
    pub x25519_public: [u8; 32],
}

impl PeerPublicKeys {
    pub fn verifying_key(&self) -> Result<VerifyingKey, SyncError> {
        VerifyingKey::from_bytes(&self.ed25519_public)
            .map_err(|e| SyncError::Crypto(format!("chave pública Ed25519 inválida: {e}")))
    }

    pub fn x25519_public_key(&self) -> X25519PublicKey {
        X25519PublicKey::from(self.x25519_public)
    }
}

/// Chaves criptográficas próprias do aparelho (Ed25519 para assinatura + X25519 para cifra).
#[derive(Clone)]
pub struct DeviceKeys {
    ed25519_signing: SigningKey,
    x25519_secret: X25519StaticSecret,
}

impl std::fmt::Debug for DeviceKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceKeys")
            .field("ed25519_public", &self.ed25519_public_bytes())
            .field("x25519_public", &self.x25519_public_bytes())
            .finish()
    }
}

impl DeviceKeys {
    pub fn generate() -> Result<Self, SyncError> {
        let mut ed_seed = [0u8; 32];
        let mut x_bytes = [0u8; 32];
        let res_ed = getrandom::getrandom(&mut ed_seed);
        let res_x = getrandom::getrandom(&mut x_bytes);
        if let Err(e) = res_ed {
            ed_seed.zeroize();
            x_bytes.zeroize();
            return Err(SyncError::Crypto(format!("falha no CSPRNG (Ed25519): {e}")));
        }
        if let Err(e) = res_x {
            ed_seed.zeroize();
            x_bytes.zeroize();
            return Err(SyncError::Crypto(format!("falha no CSPRNG (X25519): {e}")));
        }
        let keys = Self::from_secret_bytes(ed_seed, x_bytes);
        ed_seed.zeroize();
        x_bytes.zeroize();
        Ok(keys)
    }

    pub fn from_secret_bytes(ed25519_secret: [u8; 32], x25519_secret: [u8; 32]) -> Self {
        let ed25519_signing = SigningKey::from_bytes(&ed25519_secret);
        let x25519_secret = X25519StaticSecret::from(x25519_secret);
        Self {
            ed25519_signing,
            x25519_secret,
        }
    }

    pub fn ed25519_public_bytes(&self) -> [u8; 32] {
        self.ed25519_signing.verifying_key().to_bytes()
    }

    pub fn x25519_public_bytes(&self) -> [u8; 32] {
        X25519PublicKey::from(&self.x25519_secret).to_bytes()
    }

    pub(crate) fn x25519_secret_bytes(&self) -> [u8; 32] {
        self.x25519_secret.to_bytes()
    }

    pub fn public_keys(&self) -> PeerPublicKeys {
        PeerPublicKeys {
            ed25519_public: self.ed25519_public_bytes(),
            x25519_public: self.x25519_public_bytes(),
        }
    }

    pub fn verifying_key(&self) -> VerifyingKey {
        self.ed25519_signing.verifying_key()
    }

    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.ed25519_signing.sign(message).to_bytes()
    }

    pub fn diffie_hellman(&self, peer_x25519_public: [u8; 32]) -> [u8; 32] {
        let peer_pub = X25519PublicKey::from(peer_x25519_public);
        self.x25519_secret.diffie_hellman(&peer_pub).to_bytes()
    }

    fn to_stored(&self) -> StoredDeviceKeys {
        StoredDeviceKeys {
            ed25519_secret: self.ed25519_signing.to_bytes(),
            ed25519_public: self.ed25519_public_bytes(),
            x25519_secret: self.x25519_secret.to_bytes(),
            x25519_public: self.x25519_public_bytes(),
        }
    }

    fn from_stored(stored: &StoredDeviceKeys) -> Result<Self, SyncError> {
        let keys = Self::from_secret_bytes(stored.ed25519_secret, stored.x25519_secret);
        if keys.ed25519_public_bytes() != stored.ed25519_public {
            return Err(SyncError::Crypto(
                "chave pública Ed25519 no cofre não corresponde à chave privada".into(),
            ));
        }
        if keys.x25519_public_bytes() != stored.x25519_public {
            return Err(SyncError::Crypto(
                "chave pública X25519 no cofre não corresponde à chave privada".into(),
            ));
        }
        Ok(keys)
    }

    /// Carrega as chaves de um arquivo cifrado usando o `KeyEnvelopeCipher` informado,
    /// ou gera e grava o envelope cifrado na primeira vez.
    ///
    /// Falha fechado se o arquivo existir mas estiver corrompido, em texto claro ou com
    /// formato/cifra incompatível.
    pub fn load_or_create_at_with_cipher(
        path: &Path,
        cipher: &dyn KeyEnvelopeCipher,
    ) -> Result<Self, SyncError> {
        if let Some(stored) = read_stored_with_cipher(path, cipher)? {
            return Self::from_stored(&stored);
        }
        let keys = Self::generate()?;
        let stored = keys.to_stored();
        write_stored_with_cipher(path, &stored, cipher)?;
        Ok(keys)
    }

    /// Carrega as chaves de um arquivo específico do cofre ou gera e salva na primeira vez.
    ///
    /// - No **Windows**, cifra/decifra o arquivo via DPAPI (`WindowsDpapiCipher`, escopo do usuário).
    /// - No **Linux**, grava no formato do cofre com permissão `0o600`.
    /// - No **Android**, grava no diretório privado do app (isolado por UID pelo sistema) com `0o600`.
    pub fn load_or_create_at(path: &Path) -> Result<Self, SyncError> {
        #[cfg(target_os = "windows")]
        {
            Self::load_or_create_at_with_cipher(path, &WindowsDpapiCipher)
        }
        #[cfg(not(target_os = "windows"))]
        {
            if let Some(stored) = read_stored_at(path)? {
                return Self::from_stored(&stored);
            }
            let keys = Self::generate()?;
            let stored = keys.to_stored();
            write_stored_at(path, &stored)?;
            Ok(keys)
        }
    }

    /// Carrega as chaves do cofre para o usuário atual ou gera e salva na primeira vez.
    ///
    /// - **Linux:** cofre root em `/var/lib/chronos/vault/<user>/device_keys.json` (fallback dev).
    /// - **Windows:** `%LOCALAPPDATA%\chronos[-dev]\device_keys.json` protegido por DPAPI
    ///   (`CryptProtectData`, escopo do usuário).
    /// - **Android:** armazenamento privado interno do app (diretório do banco/app, já isolado
    ///   por UID pelo sandbox do Android).
    pub fn load_or_create_in_vault() -> Result<Self, SyncError> {
        #[cfg(target_os = "linux")]
        {
            let user = crate::vault::current_user();
            Self::load_or_create_for_user(&user)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let path = non_linux_device_keys_path();
            Self::load_or_create_at(&path)
        }
    }

    #[cfg(target_os = "linux")]
    pub fn load_or_create_for_user(user: &str) -> Result<Self, SyncError> {
        if let Some(stored) = crate::vault::load_device_keys(user) {
            return Self::from_stored(&stored);
        }
        let keys = Self::generate()?;
        let stored = keys.to_stored();
        crate::vault::save_device_keys(user, &stored).map_err(SyncError::Io)?;
        Ok(keys)
    }

    pub fn save_at(&self, path: &Path) -> Result<(), SyncError> {
        let stored = self.to_stored();
        #[cfg(target_os = "windows")]
        {
            write_stored_with_cipher(path, &stored, &WindowsDpapiCipher)
        }
        #[cfg(not(target_os = "windows"))]
        {
            write_stored_at(path, &stored)
        }
    }

    /// Salva este par de chaves no cofre do usuário atual (substituindo o existente).
    pub fn save_in_vault(&self) -> Result<(), SyncError> {
        #[cfg(target_os = "linux")]
        {
            let user = crate::vault::current_user();
            let stored = self.to_stored();
            crate::vault::save_device_keys(&user, &stored).map_err(SyncError::Io)?;
            if crate::vault::env_override("CHRONOS_VAULT_DIR").is_none() {
                let fallback = crate::vault::local_device_keys_path();
                if fallback != crate::vault::device_keys_path(&user) && fallback.exists() {
                    let _ = crate::vault::write_device_keys_to(&fallback, &stored);
                }
            }
            Ok(())
        }
        #[cfg(not(target_os = "linux"))]
        {
            let path = non_linux_device_keys_path();
            self.save_at(&path)
        }
    }

    /// Gera um par de chaves novo e substitui o guardado no cofre (usado no reset de identidade).
    pub fn rotate_in_vault() -> Result<Self, SyncError> {
        let keys = Self::generate()?;
        keys.save_in_vault()?;
        Ok(keys)
    }
}

fn read_stored_with_cipher(
    path: &Path,
    cipher: &dyn KeyEnvelopeCipher,
) -> Result<Option<StoredDeviceKeys>, SyncError> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(SyncError::Io(e.to_string())),
    };
    let env: ProtectedKeyEnvelope = serde_json::from_str(&text)
        .map_err(|e| SyncError::Crypto(format!("envelope de chaves inválido: {e}")))?;
    if env.format != cipher.format_id() {
        return Err(SyncError::Crypto(format!(
            "formato de cofre incompatível: esperado '{}', recebido '{}'",
            cipher.format_id(),
            env.format
        )));
    }
    let ciphertext = super::journal::decode_hex_vec(&env.ciphertext_hex)
        .map_err(|e| SyncError::Crypto(format!("hexadecimal inválido no envelope de chaves: {e}")))?;
    let mut plaintext = cipher.open(&ciphertext)?;
    let parsed = serde_json::from_slice::<StoredDeviceKeys>(&plaintext)
        .map_err(|e| SyncError::Crypto(format!("payload de chaves decifrado inválido: {e}")));
    plaintext.zeroize();
    parsed.map(Some)
}

fn write_stored_with_cipher(
    path: &Path,
    stored: &StoredDeviceKeys,
    cipher: &dyn KeyEnvelopeCipher,
) -> Result<(), SyncError> {
    let mut plaintext =
        serde_json::to_vec(stored).map_err(|e| SyncError::Serialization(e.to_string()))?;
    let sealed_res = cipher.seal(&plaintext);
    plaintext.zeroize();
    let ciphertext = sealed_res?;
    let env = ProtectedKeyEnvelope {
        format: cipher.format_id().to_string(),
        ciphertext_hex: super::journal::encode_hex(&ciphertext),
    };
    let payload =
        serde_json::to_vec_pretty(&env).map_err(|e| SyncError::Serialization(e.to_string()))?;
    atomic_write_key_file(path, &payload)
}

fn atomic_write_key_file(path: &Path, payload: &[u8]) -> Result<(), SyncError> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| SyncError::Io(e.to_string()))?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, payload).map_err(|e| SyncError::Io(e.to_string()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path).map_err(|e| SyncError::Io(e.to_string()))
}

#[cfg(not(target_os = "windows"))]
fn read_stored_at(path: &Path) -> Result<Option<StoredDeviceKeys>, SyncError> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(SyncError::Io(e.to_string())),
    };
    let stored: StoredDeviceKeys = serde_json::from_str(&text)
        .map_err(|e| SyncError::Crypto(format!("arquivo de chaves inválido ou adulterado: {e}")))?;
    Ok(Some(stored))
}

#[cfg(not(target_os = "windows"))]
fn write_stored_at(path: &Path, stored: &StoredDeviceKeys) -> Result<(), SyncError> {
    #[cfg(target_os = "linux")]
    {
        crate::vault::write_device_keys_to(path, stored).map_err(SyncError::Io)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let mut payload =
            serde_json::to_vec_pretty(stored).map_err(|e| SyncError::Serialization(e.to_string()))?;
        let res = atomic_write_key_file(path, &payload);
        payload.zeroize();
        res
    }
}

/// Resolve o caminho das chaves em sistemas não-Linux:
/// - **Windows:** pasta do banco ou `%LOCALAPPDATA%\chronos[-dev]\device_keys.json` (cifrado via DPAPI).
/// - **Android:** diretório privado interno do app (mesma pasta do banco SQLite / `data_dir()`),
///   já isolado pelo sandbox por UID do Android (`0o700`).
#[cfg(not(target_os = "linux"))]
fn non_linux_device_keys_path() -> std::path::PathBuf {
    if let Some(conn) = crate::db::try_get_conn() {
        let guard = conn.lock();
        if let Some(db_path) = guard.path() {
            if !db_path.is_empty() && db_path != ":memory:" {
                if let Some(dir) = Path::new(db_path).parent() {
                    return dir.join("device_keys.json");
                }
            }
        }
    }
    #[cfg(windows)]
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        if !local.trim().is_empty() {
            return Path::new(&local)
                .join(crate::profile::data_dir_name_for(crate::profile::is_dev()))
                .join("device_keys.json");
        }
    }
    crate::profile::data_dir().join("device_keys.json")
}

/// Chave simétrica compartilhada pelo grupo de aparelhos pareados (XChaCha20-Poly1305).
#[derive(Clone, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub struct GroupKey {
    bytes: [u8; 32],
}

impl std::fmt::Debug for GroupKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GroupKey")
            .field("bytes", &"<redacted>")
            .finish()
    }
}

impl GroupKey {
    pub fn generate() -> Result<Self, SyncError> {
        let mut bytes = [0u8; 32];
        if let Err(e) = getrandom::getrandom(&mut bytes) {
            bytes.zeroize();
            return Err(SyncError::Crypto(format!("falha no CSPRNG (GroupKey): {e}")));
        }
        Ok(Self { bytes })
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self { bytes }
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.bytes
    }
}

#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, Zeroize, ZeroizeOnDrop)]
struct StoredGroupKey {
    group_key_bytes: [u8; 32],
    key_epoch: u64,
}

/// Estado persistido da chave simétrica do grupo e sua época (`key_epoch`).
#[derive(Clone, PartialEq, Eq)]
pub struct GroupKeyState {
    pub group_key: GroupKey,
    pub key_epoch: u64,
}

impl std::fmt::Debug for GroupKeyState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GroupKeyState")
            .field("group_key", &self.group_key)
            .field("key_epoch", &self.key_epoch)
            .finish()
    }
}

impl GroupKeyState {
    pub fn generate_initial() -> Result<Self, SyncError> {
        Ok(Self {
            group_key: GroupKey::generate()?,
            key_epoch: 1,
        })
    }

    pub fn rotated(&self) -> Result<Self, SyncError> {
        Ok(Self {
            group_key: GroupKey::generate()?,
            key_epoch: self.key_epoch.saturating_add(1).max(1),
        })
    }

    fn to_stored(&self) -> StoredGroupKey {
        StoredGroupKey {
            group_key_bytes: *self.group_key.as_bytes(),
            key_epoch: self.key_epoch,
        }
    }

    fn from_stored(stored: &StoredGroupKey) -> Result<Self, SyncError> {
        if stored.key_epoch == 0 {
            return Err(SyncError::Crypto("key_epoch inválida (0) no cofre".into()));
        }
        Ok(Self {
            group_key: GroupKey::from_bytes(stored.group_key_bytes),
            key_epoch: stored.key_epoch,
        })
    }

    pub fn load_at_with_cipher(
        path: &Path,
        cipher: &dyn KeyEnvelopeCipher,
    ) -> Result<Option<Self>, SyncError> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(SyncError::Io(e.to_string())),
        };
        let env: ProtectedKeyEnvelope = serde_json::from_str(&text)
            .map_err(|e| SyncError::Crypto(format!("envelope de chave de grupo inválido: {e}")))?;
        if env.format != cipher.format_id() {
            return Err(SyncError::Crypto(format!(
                "formato de cofre incompatível: esperado '{}', recebido '{}'",
                cipher.format_id(),
                env.format
            )));
        }
        let ciphertext = super::journal::decode_hex_vec(&env.ciphertext_hex).map_err(|e| {
            SyncError::Crypto(format!("hexadecimal inválido na chave de grupo: {e}"))
        })?;
        let mut plaintext = cipher.open(&ciphertext)?;
        let parsed = serde_json::from_slice::<StoredGroupKey>(&plaintext)
            .map_err(|e| SyncError::Crypto(format!("chave de grupo decifrada inválida: {e}")));
        plaintext.zeroize();
        parsed.and_then(|s| Self::from_stored(&s).map(Some))
    }

    pub fn save_at_with_cipher(
        &self,
        path: &Path,
        cipher: &dyn KeyEnvelopeCipher,
    ) -> Result<(), SyncError> {
        let stored = self.to_stored();
        let mut plaintext =
            serde_json::to_vec(&stored).map_err(|e| SyncError::Serialization(e.to_string()))?;
        let sealed_res = cipher.seal(&plaintext);
        plaintext.zeroize();
        let ciphertext = sealed_res?;
        let env = ProtectedKeyEnvelope {
            format: cipher.format_id().to_string(),
            ciphertext_hex: super::journal::encode_hex(&ciphertext),
        };
        let payload =
            serde_json::to_vec_pretty(&env).map_err(|e| SyncError::Serialization(e.to_string()))?;
        atomic_write_key_file(path, &payload)
    }

    pub fn load_at(path: &Path) -> Result<Option<Self>, SyncError> {
        #[cfg(target_os = "windows")]
        {
            Self::load_at_with_cipher(path, &WindowsDpapiCipher)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let text = match std::fs::read_to_string(path) {
                Ok(t) => t,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(SyncError::Io(e.to_string())),
            };
            let stored: StoredGroupKey = serde_json::from_str(&text)
                .map_err(|e| SyncError::Crypto(format!("chave de grupo inválida: {e}")))?;
            Self::from_stored(&stored).map(Some)
        }
    }

    pub fn save_at(&self, path: &Path) -> Result<(), SyncError> {
        #[cfg(target_os = "windows")]
        {
            self.save_at_with_cipher(path, &WindowsDpapiCipher)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let stored = self.to_stored();
            let mut payload = serde_json::to_vec_pretty(&stored)
                .map_err(|e| SyncError::Serialization(e.to_string()))?;
            let res = atomic_write_key_file(path, &payload);
            payload.zeroize();
            res
        }
    }

    pub fn load_in_vault() -> Result<Option<Self>, SyncError> {
        let path = group_key_vault_path();
        Self::load_at(&path)
    }

    pub fn save_in_vault(&self) -> Result<(), SyncError> {
        let path = group_key_vault_path();
        self.save_at(&path)
    }

    pub fn rotate_in_vault() -> Result<Self, SyncError> {
        let next = match Self::load_in_vault()? {
            Some(curr) => curr.rotated()?,
            None => Self::generate_initial()?,
        };
        next.save_in_vault()?;
        Ok(next)
    }

    pub fn clear_in_vault() -> Result<(), SyncError> {
        let path = group_key_vault_path();
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(SyncError::Io(e.to_string())),
        }
    }
}

pub fn group_key_vault_path() -> std::path::PathBuf {
    #[cfg(target_os = "linux")]
    {
        if crate::vault::env_override("CHRONOS_VAULT_DIR").is_some() {
            let user = crate::vault::current_user();
            return crate::vault::user_dir(&user).join("sync_group.json");
        }
        return crate::profile::data_dir().join("sync_group.json");
    }
    #[cfg(not(target_os = "linux"))]
    {
        non_linux_device_keys_path().with_file_name("sync_group.json")
    }
}
