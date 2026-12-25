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
        for _ in 0..4 {
            if let Some(stored) = read_stored_with_cipher(path, cipher)? {
                return Self::from_stored(&stored);
            }
            let keys = Self::generate()?;
            let stored = keys.to_stored();
            let payload = seal_stored_with_cipher(&stored, cipher)?;
            #[cfg(test)]
            run_before_publish_hook();
            match publish_key_file_exclusive(path, &payload)? {
                PublishOutcome::Created => return Ok(keys),
                PublishOutcome::AlreadyExists => {
                    if let Some(winner) = read_stored_with_cipher(path, cipher)? {
                        return Self::from_stored(&winner);
                    }
                }
            }
        }
        Err(SyncError::Io(
            "falha ao carregar chaves recém-criadas do aparelho".into(),
        ))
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
            for _ in 0..4 {
                if let Some(stored) = read_stored_at(path)? {
                    return Self::from_stored(&stored);
                }
                let keys = Self::generate()?;
                let stored = keys.to_stored();
                let mut payload = serde_json::to_vec_pretty(&stored)
                    .map_err(|e| SyncError::Serialization(e.to_string()))?;
                #[cfg(test)]
                run_before_publish_hook();
                let publish_res = publish_key_file_exclusive(path, &payload);
                payload.zeroize();
                match publish_res? {
                    PublishOutcome::Created => return Ok(keys),
                    PublishOutcome::AlreadyExists => {
                        if let Some(winner) = read_stored_at(path)? {
                            return Self::from_stored(&winner);
                        }
                    }
                }
            }
            Err(SyncError::Io(
                "falha ao carregar chaves recém-criadas do aparelho".into(),
            ))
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
        let primary = crate::vault::device_keys_path(user);
        let fallback = if crate::vault::env_override("CHRONOS_VAULT_DIR").is_none() {
            let local = crate::vault::local_device_keys_path();
            if local != primary {
                Some(local)
            } else {
                None
            }
        } else {
            None
        };
        Self::load_or_create_for_paths(&primary, fallback.as_deref())
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn load_or_create_for_paths(
        primary: &Path,
        fallback: Option<&Path>,
    ) -> Result<Self, SyncError> {
        for _ in 0..4 {
            match read_stored_at(primary) {
                Ok(Some(stored)) => return Self::from_stored(&stored),
                Ok(None) => {
                    if let Some(fb) = fallback {
                        if let Some(stored) = read_stored_at(fb)? {
                            return Self::from_stored(&stored);
                        }
                    }
                }
                Err(SyncError::Io(primary_read_err)) => {
                    if let Some(fb) = fallback {
                        if let Some(stored) = read_stored_at(fb)? {
                            return Self::from_stored(&stored);
                        }
                    } else {
                        return Err(SyncError::Io(primary_read_err));
                    }
                }
                Err(e) => return Err(e),
            }

            let keys = Self::generate()?;
            let stored = keys.to_stored();
            let mut payload = serde_json::to_vec_pretty(&stored)
                .map_err(|e| SyncError::Serialization(e.to_string()))?;
            #[cfg(test)]
            run_before_publish_hook();
            let primary_res = publish_key_file_exclusive(primary, &payload);
            match primary_res {
                Ok(PublishOutcome::Created) => {
                    payload.zeroize();
                    return Ok(keys);
                }
                Ok(PublishOutcome::AlreadyExists) => {
                    payload.zeroize();
                    if let Some(winner) = read_stored_at(primary)? {
                        return Self::from_stored(&winner);
                    }
                }
                Err(SyncError::Io(primary_err)) => {
                    if let Some(fb) = fallback {
                        let fb_res = publish_key_file_exclusive(fb, &payload);
                        payload.zeroize();
                        match fb_res? {
                            PublishOutcome::Created => return Ok(keys),
                            PublishOutcome::AlreadyExists => {
                                if let Some(winner) = read_stored_at(fb)? {
                                    return Self::from_stored(&winner);
                                }
                            }
                        }
                    } else {
                        payload.zeroize();
                        return Err(SyncError::Io(primary_err));
                    }
                }
                Err(e) => {
                    payload.zeroize();
                    return Err(e);
                }
            }
        }
        Err(SyncError::Io(
            "falha ao carregar chaves recém-criadas do aparelho".into(),
        ))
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
    let text = match read_file_when_free(path) {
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

fn seal_stored_with_cipher(
    stored: &StoredDeviceKeys,
    cipher: &dyn KeyEnvelopeCipher,
) -> Result<Vec<u8>, SyncError> {
    let mut plaintext =
        serde_json::to_vec(stored).map_err(|e| SyncError::Serialization(e.to_string()))?;
    let sealed_res = cipher.seal(&plaintext);
    plaintext.zeroize();
    let ciphertext = sealed_res?;
    let env = ProtectedKeyEnvelope {
        format: cipher.format_id().to_string(),
        ciphertext_hex: super::journal::encode_hex(&ciphertext),
    };
    serde_json::to_vec_pretty(&env).map_err(|e| SyncError::Serialization(e.to_string()))
}

#[cfg(target_os = "windows")]
fn write_stored_with_cipher(
    path: &Path,
    stored: &StoredDeviceKeys,
    cipher: &dyn KeyEnvelopeCipher,
) -> Result<(), SyncError> {
    let payload = seal_stored_with_cipher(stored, cipher)?;
    atomic_write_key_file(path, &payload)
}

fn unique_tmp_path(path: &Path) -> std::path::PathBuf {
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
        _ => std::path::PathBuf::from(tmp_name),
    }
}

struct TempFileGuard(Option<std::path::PathBuf>);

impl TempFileGuard {
    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = std::fs::remove_file(p);
        }
    }
}

#[cfg(test)]
thread_local! {
    static DURABLE_SYNCS: std::cell::Cell<(u32, u32)> = const { std::cell::Cell::new((0, 0)) };
}

#[cfg(test)]
pub(crate) fn reset_durable_syncs() {
    DURABLE_SYNCS.with(|c| c.set((0, 0)));
}

/// `(arquivos, pastas)` levados ao disco nesta thread.
#[cfg(test)]
pub(crate) fn durable_syncs() -> (u32, u32) {
    DURABLE_SYNCS.with(|c| c.get())
}

/// Leva o conteúdo ao disco antes do rename: sem isso uma queda de energia deixa o arquivo novo vazio.
pub(crate) fn sync_file(file: &std::fs::File) -> std::io::Result<()> {
    #[cfg(test)]
    DURABLE_SYNCS.with(|c| c.set((c.get().0 + 1, c.get().1)));
    file.sync_all()
}

/// Leva o rename ao disco. Melhor esforço: há sistemas de arquivos que recusam fsync de pasta, e no Windows não existe.
pub(crate) fn sync_parent_dir(path: &Path) {
    #[cfg(test)]
    DURABLE_SYNCS.with(|c| c.set((c.get().0, c.get().1 + 1)));
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        let dir = if dir.as_os_str().is_empty() { Path::new(".") } else { dir };
        let _ = std::fs::File::open(dir).and_then(|d| d.sync_all());
    }
    #[cfg(not(unix))]
    let _ = path;
}

fn create_unique_temp_file(
    path: &Path,
    payload: &[u8],
) -> Result<(std::path::PathBuf, TempFileGuard), SyncError> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir).map_err(|e| SyncError::Io(e.to_string()))?;
        }
    }
    let mut opened = None;
    for _ in 0..16 {
        let candidate = unique_tmp_path(path);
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
            Err(e) => return Err(SyncError::Io(e.to_string())),
        }
    }
    let Some((tmp, mut file)) = opened else {
        return Err(SyncError::Io(
            "falha ao criar arquivo temporário único para chaves".into(),
        ));
    };
    let guard = TempFileGuard(Some(tmp.clone()));
    file.write_all(payload)
        .and_then(|()| sync_file(&file))
        .map_err(|e| SyncError::Io(e.to_string()))?;
    drop(file);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| SyncError::Io(e.to_string()))?;
    }
    Ok((tmp, guard))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PublishOutcome {
    Created,
    AlreadyExists,
}

const KEY_LOCK_WAIT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

fn key_lock_path(path: &Path) -> std::path::PathBuf {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .unwrap_or("device_keys.json");
    path.with_file_name(format!("{name}.lock"))
}

struct KeyFileOsLock {
    // Nunca apagar o arquivo .lock no Drop: evita a corrida unlink/recreate em inodes distintos.
    // O kernel libera o flock/LockFileEx automaticamente ao fechar o descritor ou morrer o processo.
    _file: std::fs::File,
}

/// `None` = outro já publicou o arquivo de chaves enquanto esperávamos (a publicação é atômica: se existe, está inteiro).
fn acquire_key_file_lock(path: &Path) -> Result<Option<KeyFileOsLock>, SyncError> {
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir).map_err(|e| SyncError::Io(e.to_string()))?;
        }
    }
    let lock_path = key_lock_path(path);
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let file = opts.open(&lock_path).map_err(|e| {
        SyncError::Io(format!(
            "não foi possível abrir trava de chaves ({}): {e}",
            lock_path.display()
        ))
    })?;

    let deadline = std::time::Instant::now() + KEY_LOCK_WAIT_TIMEOUT;
    let mut backoff = std::time::Duration::from_millis(1);
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(KeyFileOsLock { _file: file })),
            Err(std::fs::TryLockError::WouldBlock) => {
                if std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
                    return Ok(None);
                }
                let now = std::time::Instant::now();
                if now >= deadline {
                    return Err(SyncError::Io(format!(
                        "tempo esgotado aguardando trava de chaves ({}): arquivo ocupado por outro processo",
                        lock_path.display()
                    )));
                }
                let sleep_for = backoff.min(deadline - now);
                std::thread::sleep(sleep_for);
                backoff = (backoff * 2).min(std::time::Duration::from_millis(25));
            }
            Err(std::fs::TryLockError::Error(e)) => {
                return Err(SyncError::Io(format!(
                    "falha ao adquirir trava de chaves ({}): {e}",
                    lock_path.display()
                )));
            }
        }
    }
}

fn is_hard_link_denied_or_unsupported(err: &std::io::Error) -> bool {
    if matches!(
        err.kind(),
        std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::Unsupported
    ) {
        return true;
    }
    #[cfg(unix)]
    if let Some(code) = err.raw_os_error() {
        if code == libc::EACCES
            || code == libc::EPERM
            || code == libc::ENOTSUP
            || code == libc::EOPNOTSUPP
            || code == libc::ENOSYS
        {
            return true;
        }
    }
    #[cfg(windows)]
    if let Some(code) = err.raw_os_error() {
        if matches!(code, 1 | 5 | 50) {
            return true;
        }
    }
    false
}

fn try_hard_link(src: &Path, dst: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    if let Some(err) = FORCED_HARD_LINK_ERROR.with(|cell| cell.get()) {
        return Err(err.to_io_error());
    }
    std::fs::hard_link(src, dst)
}

fn publish_key_file_exclusive(path: &Path, payload: &[u8]) -> Result<PublishOutcome, SyncError> {
    let Some(_lock) = acquire_key_file_lock(path)? else {
        return Ok(PublishOutcome::AlreadyExists);
    };

    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.is_dir() {
                return Err(SyncError::Io(format!(
                    "destino de chaves é um diretório: {}",
                    path.display()
                )));
            }
            return Ok(PublishOutcome::AlreadyExists);
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(SyncError::Io(e.to_string())),
    }

    let (tmp, mut guard) = create_unique_temp_file(path, payload)?;
    match try_hard_link(&tmp, path) {
        Ok(()) => {
            sync_parent_dir(path);
            Ok(PublishOutcome::Created)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            Ok(PublishOutcome::AlreadyExists)
        }
        Err(e) if is_hard_link_denied_or_unsupported(&e) => {
            std::fs::rename(&tmp, path).map_err(|re| SyncError::Io(re.to_string()))?;
            guard.disarm();
            sync_parent_dir(path);
            Ok(PublishOutcome::Created)
        }
        Err(e) => Err(SyncError::Io(e.to_string())),
    }
}

/// No Windows, abrir ou substituir um arquivo no instante em que outro processo mexe nele falha com
/// "acesso negado" (5) ou "em uso" (32/33) e logo passa. Insiste por até 2 s; o erro que não passa é devolvido.
fn when_free<T>(mut op: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        match op() {
            Err(e)
                if cfg!(target_os = "windows")
                    && matches!(e.raw_os_error(), Some(5 | 32 | 33))
                    && std::time::Instant::now() < deadline =>
            {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            other => return other,
        }
    }
}

pub(super) fn read_file_when_free(path: &Path) -> std::io::Result<String> {
    when_free(|| std::fs::read_to_string(path))
}

pub(super) fn atomic_write_key_file(path: &Path, payload: &[u8]) -> Result<(), SyncError> {
    let (tmp, mut guard) = create_unique_temp_file(path, payload)?;
    when_free(|| std::fs::rename(&tmp, path)).map_err(|e| SyncError::Io(e.to_string()))?;
    guard.disarm();
    sync_parent_dir(path);
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn read_stored_at(path: &Path) -> Result<Option<StoredDeviceKeys>, SyncError> {
    let text = match read_file_when_free(path) {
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
#[cfg(any(not(target_os = "linux"), test))]
pub(crate) fn resolve_non_linux_device_keys_path(
    db_path: Option<&Path>,
    local_appdata: Option<&str>,
    is_windows: bool,
    fallback_data_dir: &Path,
) -> std::path::PathBuf {
    if let Some(path) = db_path {
        let raw = path.as_os_str();
        if !raw.is_empty() && path != Path::new(":memory:") {
            if let Some(dir) = path.parent() {
                return dir.join("device_keys.json");
            }
        }
    }
    if is_windows {
        if let Some(local) = local_appdata {
            if !local.trim().is_empty() {
                return Path::new(local)
                    .join(crate::profile::data_dir_name_for(crate::profile::is_dev()))
                    .join("device_keys.json");
            }
        }
    }
    fallback_data_dir.join("device_keys.json")
}

#[cfg(any(not(target_os = "linux"), test))]
pub(crate) fn non_linux_device_keys_path() -> std::path::PathBuf {
    let db_path = if crate::db::try_get_conn().is_some() {
        crate::db::db_file_path()
    } else {
        None
    };
    #[cfg(windows)]
    let local_appdata = std::env::var("LOCALAPPDATA").ok();
    #[cfg(not(windows))]
    let local_appdata: Option<String> = None;

    resolve_non_linux_device_keys_path(
        db_path.as_deref(),
        local_appdata.as_deref(),
        cfg!(windows),
        &crate::profile::data_dir(),
    )
}

#[cfg(any(not(target_os = "linux"), test))]
pub(crate) fn non_linux_group_key_vault_path() -> std::path::PathBuf {
    non_linux_device_keys_path().with_file_name("sync_group.json")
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
        let text = match read_file_when_free(path) {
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
            let text = match read_file_when_free(path) {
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
        non_linux_group_key_vault_path()
    }
}

#[cfg(test)]
#[derive(Clone, Copy)]
enum TestLinkError {
    Eacces,
    Eperm,
    Enotsup,
}

#[cfg(test)]
impl TestLinkError {
    fn from_name(name: &str) -> Option<Self> {
        match name {
            "EACCES" => Some(Self::Eacces),
            "EPERM" => Some(Self::Eperm),
            "ENOTSUP" => Some(Self::Enotsup),
            _ => None,
        }
    }

    fn as_name(self) -> &'static str {
        match self {
            Self::Eacces => "EACCES",
            Self::Eperm => "EPERM",
            Self::Enotsup => "ENOTSUP",
        }
    }

    #[cfg(unix)]
    fn to_io_error(self) -> std::io::Error {
        let code = match self {
            Self::Eacces => libc::EACCES,
            Self::Eperm => libc::EPERM,
            Self::Enotsup => libc::ENOTSUP,
        };
        std::io::Error::from_raw_os_error(code)
    }

    #[cfg(not(unix))]
    fn to_io_error(self) -> std::io::Error {
        match self {
            Self::Eacces => std::io::Error::from(std::io::ErrorKind::PermissionDenied),
            Self::Eperm => std::io::Error::from_raw_os_error(5),
            Self::Enotsup => std::io::Error::from(std::io::ErrorKind::Unsupported),
        }
    }
}

#[cfg(test)]
thread_local! {
    static BEFORE_PUBLISH_HOOK: std::cell::RefCell<Option<Box<dyn FnMut()>>> =
        const { std::cell::RefCell::new(None) };
    static FORCED_HARD_LINK_ERROR: std::cell::Cell<Option<TestLinkError>> =
        const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn run_before_publish_hook() {
    let hook = BEFORE_PUBLISH_HOOK.with(|cell| cell.borrow_mut().take());
    if let Some(mut f) = hook {
        f();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{mpsc, Arc, Barrier};
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    struct HookGuard;
    impl HookGuard {
        fn set(hook: impl FnMut() + 'static) -> Self {
            BEFORE_PUBLISH_HOOK.with(|cell| {
                *cell.borrow_mut() = Some(Box::new(hook));
            });
            Self
        }
    }
    impl Drop for HookGuard {
        fn drop(&mut self) {
            BEFORE_PUBLISH_HOOK.with(|cell| {
                *cell.borrow_mut() = None;
            });
        }
    }

    struct LinkErrorGuard(Option<TestLinkError>);
    impl LinkErrorGuard {
        fn set(err: TestLinkError) -> Self {
            let prev = FORCED_HARD_LINK_ERROR.with(|cell| cell.replace(Some(err)));
            Self(prev)
        }
    }
    impl Drop for LinkErrorGuard {
        fn drop(&mut self) {
            let prev = self.0.take();
            FORCED_HARD_LINK_ERROR.with(|cell| cell.set(prev));
        }
    }

    struct FakeDpapiCipher {
        key: u8,
    }

    impl KeyEnvelopeCipher for FakeDpapiCipher {
        fn format_id(&self) -> &'static str {
            "fake-dpapi-race-v1"
        }

        fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>, SyncError> {
            Ok(plaintext.iter().map(|b| b ^ self.key).collect())
        }

        fn open(&self, ciphertext: &[u8]) -> Result<Vec<u8>, SyncError> {
            Ok(ciphertext.iter().map(|b| b ^ self.key).collect())
        }
    }

    fn list_tmp_entries(dir: &Path) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|name| name.contains(".tmp"))
            .collect()
    }

    fn unique_temp_dir(tag: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("chronos_keys_{tag}_{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn gsync2_key_files_are_durable() {
        let dir = std::env::temp_dir().join(format!("chronos_gsync2_keys_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        reset_durable_syncs();
        atomic_write_key_file(&dir.join("a.json"), b"x").unwrap();
        assert_eq!(durable_syncs(), (1, 1), "gravação atômica");
        reset_durable_syncs();
        publish_key_file_exclusive(&dir.join("b.json"), b"x").unwrap();
        assert_eq!(durable_syncs(), (1, 1), "criação exclusiva");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn non_linux_device_keys_path_does_not_deadlock_when_db_conn_is_locked() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = unique_temp_dir("locked_conn");
        let db_file = dir.join("chronos.db");
        crate::db::init_db(db_file.to_str().unwrap()).unwrap();

        let conn_mutex = crate::db::try_get_conn().expect("db conn initialized");
        let guard = conn_mutex.lock();

        let (tx, rx) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            let path = non_linux_device_keys_path();
            let _ = tx.send(path);
        });

        let res = rx.recv_timeout(Duration::from_secs(5));
        drop(guard);
        let _ = handle.join();
        let _ = std::fs::remove_dir_all(&dir);

        let path = res.expect("resolver caminho nao pode travar com DB_CONN presa");
        assert_eq!(path, dir.join("device_keys.json"));
    }

    #[test]
    fn non_linux_device_keys_path_memory_and_empty_db_use_fallback() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let expected_fallback = crate::profile::data_dir().join("device_keys.json");

        crate::db::init_db(":memory:").unwrap();
        assert_eq!(non_linux_device_keys_path(), expected_fallback);

        crate::db::init_db("").unwrap();
        assert_eq!(non_linux_device_keys_path(), expected_fallback);

        let fallback_dir = Path::new("/tmp/chronos_fallback");
        assert_eq!(
            resolve_non_linux_device_keys_path(None, None, false, fallback_dir),
            fallback_dir.join("device_keys.json")
        );
        assert_eq!(
            resolve_non_linux_device_keys_path(Some(Path::new(":memory:")), None, false, fallback_dir),
            fallback_dir.join("device_keys.json")
        );
        assert_eq!(
            resolve_non_linux_device_keys_path(Some(Path::new("")), None, false, fallback_dir),
            fallback_dir.join("device_keys.json")
        );
        assert_eq!(
            resolve_non_linux_device_keys_path(
                Some(Path::new("/tmp/db_dir/chronos.db")),
                Some("/tmp/local_app"),
                true,
                fallback_dir,
            ),
            Path::new("/tmp/db_dir/device_keys.json")
        );
        assert_eq!(
            resolve_non_linux_device_keys_path(
                Some(Path::new(":memory:")),
                Some("/tmp/local_app"),
                true,
                fallback_dir,
            ),
            Path::new("/tmp/local_app")
                .join(crate::profile::data_dir_name_for(crate::profile::is_dev()))
                .join("device_keys.json")
        );
        assert_eq!(
            resolve_non_linux_device_keys_path(
                Some(Path::new("")),
                Some("   "),
                true,
                fallback_dir,
            ),
            fallback_dir.join("device_keys.json")
        );
    }

    #[test]
    fn race_16_threads_barrier_50x_all_ok_same_public_key_matches_disk() {
        let start = Instant::now();
        let root = unique_temp_dir("race_16t_50x");

        for iter in 0..50 {
            let iter_dir = root.join(format!("iter_{iter}"));
            std::fs::create_dir_all(&iter_dir).unwrap();
            let key_file = iter_dir.join("device_keys.json");

            let barrier = Arc::new(Barrier::new(16));
            let mut handles = Vec::with_capacity(16);
            for _ in 0..16 {
                let b = Arc::clone(&barrier);
                let p = key_file.clone();
                handles.push(std::thread::spawn(move || {
                    b.wait();
                    DeviceKeys::load_or_create_at(&p)
                }));
            }

            let mut results = Vec::with_capacity(16);
            for h in handles {
                results.push(h.join().expect("thread nao pode entrar em panico"));
            }

            let first = results
                .first()
                .and_then(|r| r.as_ref().ok())
                .unwrap_or_else(|| panic!("iter {iter}: primeira thread falhou: {:?}", results[0]));
            let expected_ed = first.ed25519_public_bytes();
            let expected_x = first.x25519_public_bytes();
            for (idx, res) in results.iter().enumerate() {
                let k = res.as_ref().unwrap_or_else(|e| {
                    panic!("iter {iter} thread {idx} falhou: {e}")
                });
                assert_eq!(
                    k.ed25519_public_bytes(),
                    expected_ed,
                    "iter {iter} thread {idx} devolveu ed25519 diferente"
                );
                assert_eq!(
                    k.x25519_public_bytes(),
                    expected_x,
                    "iter {iter} thread {idx} devolveu x25519 diferente"
                );
            }

            let on_disk = DeviceKeys::load_or_create_at(&key_file).unwrap();
            assert_eq!(on_disk.ed25519_public_bytes(), expected_ed);
            assert_eq!(on_disk.x25519_public_bytes(), expected_x);
            assert!(
                list_tmp_entries(&iter_dir).is_empty(),
                "iter {iter}: sobrou arquivo .tmp: {:?}",
                list_tmp_entries(&iter_dir)
            );
        }

        let _ = std::fs::remove_dir_all(&root);
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "50 rodadas com 16 threads demoraram {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn interleaved_hook_loser_reloads_winners_keys() {
        let dir = unique_temp_dir("interleaved_hook");
        let key_file = dir.join("device_keys.json");

        let (entered_tx, entered_rx) = mpsc::channel();
        let (proceed_tx, proceed_rx) = mpsc::channel();
        let path_t1 = key_file.clone();
        let t1 = std::thread::spawn(move || {
            let _guard = HookGuard::set(move || {
                let _ = entered_tx.send(());
                let _ = proceed_rx.recv_timeout(Duration::from_secs(5));
            });
            DeviceKeys::load_or_create_at(&path_t1)
        });

        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("thread 1 devia atingir o gancho antes de publicar");

        let winner = DeviceKeys::load_or_create_at(&key_file).unwrap();
        proceed_tx.send(()).unwrap();

        let loser = t1.join().unwrap().unwrap();
        let disk = DeviceKeys::load_or_create_at(&key_file).unwrap();

        assert_eq!(loser.ed25519_public_bytes(), winner.ed25519_public_bytes());
        assert_eq!(loser.x25519_public_bytes(), winner.x25519_public_bytes());
        assert_eq!(disk.ed25519_public_bytes(), winner.ed25519_public_bytes());
        assert!(list_tmp_entries(&dir).is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn existing_keys_never_replaced() {
        let dir = unique_temp_dir("existing_never_replaced");
        let key_file = dir.join("device_keys.json");

        let original = DeviceKeys::load_or_create_at(&key_file).unwrap();
        let original_bytes = std::fs::read(&key_file).unwrap();

        let barrier = Arc::new(Barrier::new(8));
        let mut handles = Vec::new();
        for _ in 0..8 {
            let b = Arc::clone(&barrier);
            let p = key_file.clone();
            handles.push(std::thread::spawn(move || {
                b.wait();
                DeviceKeys::load_or_create_at(&p).unwrap()
            }));
        }
        for h in handles {
            let loaded = h.join().unwrap();
            assert_eq!(loaded.ed25519_public_bytes(), original.ed25519_public_bytes());
            assert_eq!(loaded.x25519_public_bytes(), original.x25519_public_bytes());
        }
        assert_eq!(std::fs::read(&key_file).unwrap(), original_bytes);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupted_keys_file_returns_error_and_stays_intact() {
        let dir = unique_temp_dir("corrupted");
        let key_file = dir.join("device_keys.json");
        let corrupted = br#"{"ed25519_secret": [1, 2, 3], "corrupted": true"#;
        std::fs::write(&key_file, corrupted).unwrap();

        let res = DeviceKeys::load_or_create_at(&key_file);
        assert!(
            matches!(res, Err(SyncError::Crypto(_))),
            "arquivo corrompido deve falhar fechado: {res:?}"
        );
        assert_eq!(std::fs::read(&key_file).unwrap(), corrupted);

        #[cfg(target_os = "linux")]
        {
            let res_user = DeviceKeys::load_or_create_for_paths(&key_file, None);
            assert!(
                matches!(res_user, Err(SyncError::Crypto(_))),
                "cofre Linux com arquivo corrompido não pode regenerar: {res_user:?}"
            );
            assert_eq!(std::fs::read(&key_file).unwrap(), corrupted);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unwritable_dir_or_publish_error_leaves_no_tmp() {
        let dir = unique_temp_dir("no_perm");

        #[cfg(unix)]
        if unsafe { libc::geteuid() } != 0 {
            use std::os::unix::fs::PermissionsExt;
            let ro_dir = dir.join("ro");
            std::fs::create_dir_all(&ro_dir).unwrap();
            std::fs::set_permissions(&ro_dir, std::fs::Permissions::from_mode(0o555)).unwrap();

            let key_file = ro_dir.join("device_keys.json");
            let res = DeviceKeys::load_or_create_at(&key_file);
            assert!(matches!(res, Err(SyncError::Io(_))), "pasta 0555 deve falhar: {res:?}");
            assert!(list_tmp_entries(&ro_dir).is_empty());

            let cipher = FakeDpapiCipher { key: 0x5A };
            let res_c = DeviceKeys::load_or_create_at_with_cipher(&key_file, &cipher);
            assert!(matches!(res_c, Err(SyncError::Io(_))));
            assert!(list_tmp_entries(&ro_dir).is_empty());

            std::fs::set_permissions(&ro_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        // Caso em que o .tmp É criado na pasta e a publicação falha (funciona mesmo como root):
        let target_is_dir = dir.join("as_dir");
        std::fs::create_dir_all(&target_is_dir).unwrap();
        let res_dir = DeviceKeys::load_or_create_at(&target_is_dir);
        assert!(res_dir.is_err(), "destino sendo pasta deve falhar");
        assert!(
            list_tmp_entries(&dir).is_empty(),
            "erro na publicação não pode deixar .tmp: {:?}",
            list_tmp_entries(&dir)
        );

        let cipher = FakeDpapiCipher { key: 0x5A };
        let res_dir_c = DeviceKeys::load_or_create_at_with_cipher(&target_is_dir, &cipher);
        assert!(res_dir_c.is_err());
        assert!(list_tmp_entries(&dir).is_empty());

        // save_at e write_device_keys_to criam .tmp e falham no rename contra pasta -> sem .tmp sobrando
        let keys = DeviceKeys::generate().unwrap();
        assert!(keys.save_at(&target_is_dir).is_err());
        assert!(list_tmp_entries(&dir).is_empty());
        #[cfg(target_os = "linux")]
        {
            let stored = keys.to_stored();
            assert!(crate::vault::write_device_keys_to(&target_is_dir, &stored).is_err());
            assert!(list_tmp_entries(&dir).is_empty());
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stale_tmp_from_crash_does_not_interfere() {
        let dir = unique_temp_dir("stale_tmp");
        let pid = std::process::id();
        std::fs::write(dir.join("device_keys.json.tmp"), b"stale legacy").unwrap();
        std::fs::write(dir.join(format!(".device_keys.json.tmp.{pid}.1.1")), b"stale pid").unwrap();
        std::fs::write(dir.join(".device_keys.json.tmp.999999.1.1"), b"stale other").unwrap();

        let key_file = dir.join("device_keys.json");
        let k1 = DeviceKeys::load_or_create_at(&key_file).unwrap();
        let k2 = DeviceKeys::load_or_create_at(&key_file).unwrap();
        assert_eq!(k1.ed25519_public_bytes(), k2.ed25519_public_bytes());
        assert_eq!(k1.x25519_public_bytes(), k2.x25519_public_bytes());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn permissions_0600_preserved_after_create_and_save() {
        use std::os::unix::fs::PermissionsExt;

        let dir = unique_temp_dir("perm_0600");
        let key_file = dir.join("device_keys.json");
        let k = DeviceKeys::load_or_create_at(&key_file).unwrap();
        let mode1 = std::fs::metadata(&key_file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode1, 0o600);

        k.save_at(&key_file).unwrap();
        let mode2 = std::fs::metadata(&key_file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode2, 0o600);

        let enc_file = dir.join("device_keys_dpapi.json");
        let cipher = FakeDpapiCipher { key: 0x33 };
        DeviceKeys::load_or_create_at_with_cipher(&enc_file, &cipher).unwrap();
        let mode3 = std::fs::metadata(&enc_file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode3, 0o600);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dpapi_cipher_path_race_and_hook_and_corrupted() {
        let dir = unique_temp_dir("dpapi_race");
        let cipher = Arc::new(FakeDpapiCipher { key: 0x77 });

        for iter in 0..20 {
            let iter_dir = dir.join(format!("iter_{iter}"));
            std::fs::create_dir_all(&iter_dir).unwrap();
            let key_file = iter_dir.join("device_keys.json");

            let barrier = Arc::new(Barrier::new(16));
            let mut handles = Vec::with_capacity(16);
            for _ in 0..16 {
                let b = Arc::clone(&barrier);
                let p = key_file.clone();
                let c = Arc::clone(&cipher);
                handles.push(std::thread::spawn(move || {
                    b.wait();
                    DeviceKeys::load_or_create_at_with_cipher(&p, c.as_ref())
                }));
            }

            let mut results = Vec::with_capacity(16);
            for h in handles {
                results.push(h.join().unwrap());
            }
            let first = results[0].as_ref().unwrap();
            for (idx, res) in results.iter().enumerate() {
                let k = res.as_ref().unwrap_or_else(|e| {
                    panic!("dpapi iter {iter} thread {idx} falhou: {e}")
                });
                assert_eq!(k.ed25519_public_bytes(), first.ed25519_public_bytes());
                assert_eq!(k.x25519_public_bytes(), first.x25519_public_bytes());
            }
            let on_disk = DeviceKeys::load_or_create_at_with_cipher(&key_file, cipher.as_ref()).unwrap();
            assert_eq!(on_disk.ed25519_public_bytes(), first.ed25519_public_bytes());
            assert!(list_tmp_entries(&iter_dir).is_empty());
        }

        // Gancho intercalado no caminho DPAPI
        let hook_file = dir.join("hook_dpapi.json");
        let (entered_tx, entered_rx) = mpsc::channel();
        let (proceed_tx, proceed_rx) = mpsc::channel();
        let hook_file_t1 = hook_file.clone();
        let c_t1 = Arc::clone(&cipher);
        let t1 = std::thread::spawn(move || {
            let _guard = HookGuard::set(move || {
                let _ = entered_tx.send(());
                let _ = proceed_rx.recv_timeout(Duration::from_secs(5));
            });
            DeviceKeys::load_or_create_at_with_cipher(&hook_file_t1, c_t1.as_ref())
        });
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let winner = DeviceKeys::load_or_create_at_with_cipher(&hook_file, cipher.as_ref()).unwrap();
        proceed_tx.send(()).unwrap();
        let loser = t1.join().unwrap().unwrap();
        assert_eq!(loser.ed25519_public_bytes(), winner.ed25519_public_bytes());
        assert_eq!(loser.x25519_public_bytes(), winner.x25519_public_bytes());

        // Corrompido no caminho DPAPI
        let corrupt_file = dir.join("corrupt_dpapi.json");
        let corrupt_bytes = b"{not-valid-envelope";
        std::fs::write(&corrupt_file, corrupt_bytes).unwrap();
        assert!(matches!(
            DeviceKeys::load_or_create_at_with_cipher(&corrupt_file, cipher.as_ref()),
            Err(SyncError::Crypto(_))
        ));
        assert_eq!(std::fs::read(&corrupt_file).unwrap(), corrupt_bytes);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_fallback_local_device_keys_path_race_and_guarantees() {
        use std::os::unix::fs::PermissionsExt;
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        let dir = unique_temp_dir("linux_fallback");
        let blocking_file = dir.join("not_a_dir");
        std::fs::write(&blocking_file, b"x").unwrap();
        let primary = blocking_file.join("user").join("device_keys.json");

        let fb_dir = dir.join("local_data");
        std::fs::create_dir_all(&fb_dir).unwrap();
        crate::profile::set_app_data_dir(fb_dir.to_str().unwrap());
        let fb_path = crate::vault::local_device_keys_path();
        assert_eq!(fb_path, fb_dir.join("device_keys.json"));

        // 16 threads com barreira usando a reserva quando o cofre principal recusa
        let barrier = Arc::new(Barrier::new(16));
        let mut handles = Vec::with_capacity(16);
        for _ in 0..16 {
            let b = Arc::clone(&barrier);
            let p = primary.clone();
            let fb = fb_path.clone();
            handles.push(std::thread::spawn(move || {
                b.wait();
                DeviceKeys::load_or_create_for_paths(&p, Some(&fb))
            }));
        }
        let mut results = Vec::with_capacity(16);
        for h in handles {
            results.push(h.join().unwrap());
        }
        let first = results[0].as_ref().unwrap();
        for (idx, res) in results.iter().enumerate() {
            let k = res.as_ref().unwrap_or_else(|e| panic!("fallback thread {idx} falhou: {e}"));
            assert_eq!(k.ed25519_public_bytes(), first.ed25519_public_bytes());
            assert_eq!(k.x25519_public_bytes(), first.x25519_public_bytes());
        }
        let on_disk = DeviceKeys::load_or_create_for_paths(&primary, Some(&fb_path)).unwrap();
        assert_eq!(on_disk.ed25519_public_bytes(), first.ed25519_public_bytes());
        assert_eq!(
            std::fs::metadata(&fb_path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(list_tmp_entries(&fb_dir).is_empty());

        // Gancho intercalado na reserva
        let fb_hook = dir.join("local_hook").join("device_keys.json");
        let (entered_tx, entered_rx) = mpsc::channel();
        let (proceed_tx, proceed_rx) = mpsc::channel();
        let p_t1 = primary.clone();
        let fb_t1 = fb_hook.clone();
        let t1 = std::thread::spawn(move || {
            let _guard = HookGuard::set(move || {
                let _ = entered_tx.send(());
                let _ = proceed_rx.recv_timeout(Duration::from_secs(5));
            });
            DeviceKeys::load_or_create_for_paths(&p_t1, Some(&fb_t1))
        });
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let winner = DeviceKeys::load_or_create_for_paths(&primary, Some(&fb_hook)).unwrap();
        proceed_tx.send(()).unwrap();
        let loser = t1.join().unwrap().unwrap();
        assert_eq!(loser.ed25519_public_bytes(), winner.ed25519_public_bytes());

        // Reserva corrompida -> erro e intacta
        let fb_corrupt = dir.join("local_corrupt").join("device_keys.json");
        std::fs::create_dir_all(fb_corrupt.parent().unwrap()).unwrap();
        std::fs::write(&fb_corrupt, b"{corrupt").unwrap();
        let res_corrupt = DeviceKeys::load_or_create_for_paths(&primary, Some(&fb_corrupt));
        assert!(
            matches!(res_corrupt, Err(SyncError::Crypto(_))),
            "reserva corrompida deve falhar fechado: {res_corrupt:?}"
        );
        assert_eq!(std::fs::read(&fb_corrupt).unwrap(), b"{corrupt");

        crate::profile::clear_app_data_dir_for_test();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn intentional_save_at_replaces_existing_and_concurrent_overwrites_do_not_collide() {
        let dir = unique_temp_dir("overwrite_ok");
        let key_file = dir.join("device_keys.json");

        let k1 = DeviceKeys::load_or_create_at(&key_file).unwrap();
        let k2 = DeviceKeys::generate().unwrap();
        assert_ne!(k1.ed25519_public_bytes(), k2.ed25519_public_bytes());
        k2.save_at(&key_file).unwrap();

        let reloaded = DeviceKeys::load_or_create_at(&key_file).unwrap();
        assert_eq!(reloaded.ed25519_public_bytes(), k2.ed25519_public_bytes());
        assert_eq!(reloaded.x25519_public_bytes(), k2.x25519_public_bytes());

        // Gravações simultâneas propositais (save_at / write_device_keys_to) não colidem em .tmp
        let barrier = Arc::new(Barrier::new(16));
        let mut handles = Vec::with_capacity(16);
        for _ in 0..16 {
            let b = Arc::clone(&barrier);
            let p = key_file.clone();
            handles.push(std::thread::spawn(move || {
                let k = DeviceKeys::generate().unwrap();
                b.wait();
                k.save_at(&p)
            }));
        }
        for h in handles {
            h.join().unwrap().unwrap();
        }
        assert!(DeviceKeys::load_or_create_at(&key_file).is_ok());
        assert!(list_tmp_entries(&dir).is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    struct ChildGuard(Option<std::process::Child>);
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            if let Some(mut c) = self.0.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }

    fn spawn_r2_worker(
        mode: &str,
        envs: &[(&str, &str)],
        piped_stdin: bool,
    ) -> std::process::Child {
        let exe = std::env::current_exe().expect("current_exe");
        let mut cmd = std::process::Command::new(exe);
        cmd.arg("--exact")
            .arg("sync::keys::tests::r2_process_worker")
            .arg("--nocapture")
            .env("CHRONOS_R2_WORKER_MODE", mode);
        for (k, v) in envs {
            cmd.env(k, v);
        }
        if piped_stdin {
            cmd.stdin(std::process::Stdio::piped());
        } else {
            cmd.stdin(std::process::Stdio::null());
        }
        cmd.stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn r2_process_worker")
    }

    #[test]
    fn r2_process_worker() {
        let Some(mode) = std::env::var_os("CHRONOS_R2_WORKER_MODE") else {
            return;
        };
        let mode = mode.to_string_lossy();
        match mode.as_ref() {
            "create" => {
                let key_path = std::path::PathBuf::from(
                    std::env::var_os("CHRONOS_R2_KEY_PATH").expect("CHRONOS_R2_KEY_PATH"),
                );
                let ready_file = std::path::PathBuf::from(
                    std::env::var_os("CHRONOS_R2_READY_FILE").expect("CHRONOS_R2_READY_FILE"),
                );
                let go_file = std::path::PathBuf::from(
                    std::env::var_os("CHRONOS_R2_GO_FILE").expect("CHRONOS_R2_GO_FILE"),
                );
                let out_file = std::path::PathBuf::from(
                    std::env::var_os("CHRONOS_R2_OUT_FILE").expect("CHRONOS_R2_OUT_FILE"),
                );
                let _link_guard = std::env::var("CHRONOS_R2_LINK_ERR")
                    .ok()
                    .and_then(|s| TestLinkError::from_name(&s))
                    .map(LinkErrorGuard::set);
                std::fs::write(&ready_file, b"ready").unwrap();
                let deadline = Instant::now() + Duration::from_secs(5);
                while !go_file.exists() {
                    assert!(Instant::now() < deadline, "timeout aguardando go_file");
                    std::thread::sleep(Duration::from_millis(1));
                }
                let keys = DeviceKeys::load_or_create_at(&key_path)
                    .unwrap_or_else(|e| panic!("worker create falhou: {e}"));
                let payload = format!(
                    "{}:{}",
                    super::super::journal::encode_hex(&keys.ed25519_public_bytes()),
                    super::super::journal::encode_hex(&keys.x25519_public_bytes())
                );
                std::fs::write(&out_file, payload).unwrap();
            }
            "lock_and_die" => {
                let lock_path = std::path::PathBuf::from(
                    std::env::var_os("CHRONOS_R2_LOCK_PATH").expect("CHRONOS_R2_LOCK_PATH"),
                );
                if let Some(dir) = lock_path.parent() {
                    std::fs::create_dir_all(dir).unwrap();
                }
                let file = std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .open(&lock_path)
                    .unwrap();
                file.try_lock().expect("worker lock_and_die devia obter trava");
                std::mem::forget(file);
                std::process::exit(0);
            }
            "hold_lock" => {
                use std::io::Read;
                let lock_path = std::path::PathBuf::from(
                    std::env::var_os("CHRONOS_R2_LOCK_PATH").expect("CHRONOS_R2_LOCK_PATH"),
                );
                let ready_file = std::path::PathBuf::from(
                    std::env::var_os("CHRONOS_R2_READY_FILE").expect("CHRONOS_R2_READY_FILE"),
                );
                if let Some(dir) = lock_path.parent() {
                    std::fs::create_dir_all(dir).unwrap();
                }
                let file = std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .open(&lock_path)
                    .unwrap();
                file.try_lock().expect("worker hold_lock devia obter trava");
                std::fs::write(&ready_file, b"locked").unwrap();
                let mut buf = [0u8; 16];
                let _ = std::io::stdin().read(&mut buf);
                drop(file);
            }
            other => panic!("CHRONOS_R2_WORKER_MODE inválido: {other}"),
        }
    }

    #[test]
    fn r2_link_refused_eacces_eperm_enotsup_creates_0600_and_reloads() {
        let dir = unique_temp_dir("r2_link_refused");
        let errors = [
            TestLinkError::Eacces,
            TestLinkError::Eperm,
            TestLinkError::Enotsup,
        ];

        for err in errors {
            let sub = dir.join(err.as_name());
            std::fs::create_dir_all(&sub).unwrap();
            let key_file = sub.join("device_keys.json");

            let created = {
                let _g = LinkErrorGuard::set(err);
                DeviceKeys::load_or_create_at(&key_file).unwrap_or_else(|e| {
                    panic!("criação com link recusado ({}) falhou: {e}", err.as_name())
                })
            };

            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::metadata(&key_file).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o600, "{}: permissão deve ser 0600", err.as_name());
            }

            let reloaded = DeviceKeys::load_or_create_at(&key_file).unwrap();
            assert_eq!(reloaded.ed25519_public_bytes(), created.ed25519_public_bytes());
            assert_eq!(reloaded.x25519_public_bytes(), created.x25519_public_bytes());
            assert!(list_tmp_entries(&sub).is_empty());

            // Caminho DPAPI com link recusado
            let enc_file = sub.join("device_keys_dpapi.json");
            let cipher = FakeDpapiCipher { key: 0x42 };
            let created_enc = {
                let _g = LinkErrorGuard::set(err);
                DeviceKeys::load_or_create_at_with_cipher(&enc_file, &cipher).unwrap_or_else(|e| {
                    panic!("DPAPI com link recusado ({}) falhou: {e}", err.as_name())
                })
            };
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::metadata(&enc_file).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o600);
            }
            let reloaded_enc = DeviceKeys::load_or_create_at_with_cipher(&enc_file, &cipher).unwrap();
            assert_eq!(reloaded_enc.ed25519_public_bytes(), created_enc.ed25519_public_bytes());
            assert_eq!(reloaded_enc.x25519_public_bytes(), created_enc.x25519_public_bytes());
            assert!(list_tmp_entries(&sub).is_empty());
        }

        // Reserva do Linux quando principal recusa + fallback com link recusado
        #[cfg(target_os = "linux")]
        {
            let blocking_file = dir.join("not_a_dir");
            std::fs::write(&blocking_file, b"x").unwrap();
            let primary = blocking_file.join("user").join("device_keys.json");
            let fb_path = dir.join("fallback").join("device_keys.json");
            let _g = LinkErrorGuard::set(TestLinkError::Eacces);
            let created_fb = DeviceKeys::load_or_create_for_paths(&primary, Some(&fb_path))
                .expect("reserva Linux deve funcionar mesmo com link recusado");
            let reloaded_fb = DeviceKeys::load_or_create_for_paths(&primary, Some(&fb_path)).unwrap();
            assert_eq!(reloaded_fb.ed25519_public_bytes(), created_fb.ed25519_public_bytes());
            assert!(list_tmp_entries(fb_path.parent().unwrap()).is_empty());
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn r2_link_refused_16_threads_barrier_50x_single_identity() {
        let start = Instant::now();
        let root = unique_temp_dir("r2_16t_50x");

        for iter in 0..50 {
            let iter_dir = root.join(format!("iter_{iter}"));
            std::fs::create_dir_all(&iter_dir).unwrap();
            let key_file = iter_dir.join("device_keys.json");

            let barrier = Arc::new(Barrier::new(16));
            let mut handles = Vec::with_capacity(16);
            for tid in 0..16 {
                let b = Arc::clone(&barrier);
                let p = key_file.clone();
                handles.push(std::thread::spawn(move || {
                    // Mistura EACCES/EPERM/ENOTSUP e, em metade das iterações, 1 thread sem recusa
                    // para garantir exclusão mútua entre link e trava quando coexistem.
                    let forced = if iter % 2 == 1 && tid == 0 {
                        None
                    } else {
                        Some(match tid % 3 {
                            0 => TestLinkError::Eacces,
                            1 => TestLinkError::Eperm,
                            _ => TestLinkError::Enotsup,
                        })
                    };
                    let _g = forced.map(LinkErrorGuard::set);
                    b.wait();
                    DeviceKeys::load_or_create_at(&p)
                }));
            }

            let mut results = Vec::with_capacity(16);
            for h in handles {
                results.push(h.join().expect("thread não pode entrar em pânico"));
            }

            let first = results[0]
                .as_ref()
                .unwrap_or_else(|e| panic!("iter {iter} thread 0 falhou: {e}"));
            for (idx, res) in results.iter().enumerate() {
                let k = res
                    .as_ref()
                    .unwrap_or_else(|e| panic!("iter {iter} thread {idx} falhou: {e}"));
                assert_eq!(k.ed25519_public_bytes(), first.ed25519_public_bytes());
                assert_eq!(k.x25519_public_bytes(), first.x25519_public_bytes());
            }

            let on_disk = DeviceKeys::load_or_create_at(&key_file).unwrap();
            assert_eq!(on_disk.ed25519_public_bytes(), first.ed25519_public_bytes());
            assert_eq!(on_disk.x25519_public_bytes(), first.x25519_public_bytes());
            assert!(list_tmp_entries(&iter_dir).is_empty());
        }

        let _ = std::fs::remove_dir_all(&root);
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "50 rodadas com 16 threads (link recusado) demoraram {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn r2_link_refused_two_processes_single_identity() {
        let root = unique_temp_dir("r2_two_procs");

        // Rodada 0: ambos processos com link recusado (EACCES e EPERM).
        // Rodada 1: processo 1 com link recusado (ENOTSUP) e processo 2 com link permitido (coexistência).
        let cases = [
            ("EACCES", Some("EPERM")),
            ("ENOTSUP", None),
        ];

        for (idx, (err1, err2)) in cases.iter().enumerate() {
            let round = root.join(format!("round_{idx}"));
            std::fs::create_dir_all(&round).unwrap();
            let key_file = round.join("device_keys.json");
            let ready1 = round.join("ready1");
            let ready2 = round.join("ready2");
            let go_file = round.join("go");
            let out1 = round.join("out1");
            let out2 = round.join("out2");

            let key_s = key_file.to_string_lossy().to_string();
            let r1_s = ready1.to_string_lossy().to_string();
            let r2_s = ready2.to_string_lossy().to_string();
            let go_s = go_file.to_string_lossy().to_string();
            let o1_s = out1.to_string_lossy().to_string();
            let o2_s = out2.to_string_lossy().to_string();

            let envs1 = vec![
                ("CHRONOS_R2_KEY_PATH", key_s.as_str()),
                ("CHRONOS_R2_READY_FILE", r1_s.as_str()),
                ("CHRONOS_R2_GO_FILE", go_s.as_str()),
                ("CHRONOS_R2_OUT_FILE", o1_s.as_str()),
                ("CHRONOS_R2_LINK_ERR", *err1),
            ];
            let mut envs2 = vec![
                ("CHRONOS_R2_KEY_PATH", key_s.as_str()),
                ("CHRONOS_R2_READY_FILE", r2_s.as_str()),
                ("CHRONOS_R2_GO_FILE", go_s.as_str()),
                ("CHRONOS_R2_OUT_FILE", o2_s.as_str()),
            ];
            if let Some(e2) = err2 {
                envs2.push(("CHRONOS_R2_LINK_ERR", *e2));
            }

            let mut c1 = ChildGuard(Some(spawn_r2_worker("create", &envs1, false)));
            let mut c2 = ChildGuard(Some(spawn_r2_worker("create", &envs2, false)));

            let deadline = Instant::now() + Duration::from_secs(5);
            while !(ready1.exists() && ready2.exists()) {
                assert!(Instant::now() < deadline, "processos filhos não ficaram prontos");
                std::thread::sleep(Duration::from_millis(5));
            }
            std::fs::write(&go_file, b"go").unwrap();

            let st1 = c1.0.take().unwrap().wait_with_output().unwrap();
            let st2 = c2.0.take().unwrap().wait_with_output().unwrap();
            assert!(
                st1.status.success(),
                "processo 1 falhou: {}",
                String::from_utf8_lossy(&st1.stderr)
            );
            assert!(
                st2.status.success(),
                "processo 2 falhou: {}",
                String::from_utf8_lossy(&st2.stderr)
            );

            let res1 = std::fs::read_to_string(&out1).unwrap();
            let res2 = std::fs::read_to_string(&out2).unwrap();
            assert_eq!(res1, res2, "dois processos geraram identidades diferentes");

            let disk = DeviceKeys::load_or_create_at(&key_file).unwrap();
            let disk_str = format!(
                "{}:{}",
                super::super::journal::encode_hex(&disk.ed25519_public_bytes()),
                super::super::journal::encode_hex(&disk.x25519_public_bytes())
            );
            assert_eq!(res1, disk_str);
            assert!(list_tmp_entries(&round).is_empty());
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn r2_link_refused_existing_destination_stays_intact() {
        let dir = unique_temp_dir("r2_existing_intact");
        let key_file = dir.join("device_keys.json");

        let original = DeviceKeys::load_or_create_at(&key_file).unwrap();
        let original_bytes = std::fs::read(&key_file).unwrap();

        for err in [
            TestLinkError::Eacces,
            TestLinkError::Eperm,
            TestLinkError::Enotsup,
        ] {
            let _g = LinkErrorGuard::set(err);
            let loaded = DeviceKeys::load_or_create_at(&key_file).unwrap();
            assert_eq!(loaded.ed25519_public_bytes(), original.ed25519_public_bytes());
            assert_eq!(loaded.x25519_public_bytes(), original.x25519_public_bytes());
            assert_eq!(std::fs::read(&key_file).unwrap(), original_bytes);

            let pub_res = publish_key_file_exclusive(&key_file, b"sobrescrita-indevida").unwrap();
            assert_eq!(pub_res, PublishOutcome::AlreadyExists);
            assert_eq!(std::fs::read(&key_file).unwrap(), original_bytes);
        }

        assert!(list_tmp_entries(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn r2_stale_lock_from_dead_process_does_not_block() {
        let dir = unique_temp_dir("r2_dead_lock");
        let key_file = dir.join("device_keys.json");
        let lock_file = dir.join("device_keys.json.lock");
        let lock_s = lock_file.to_string_lossy().to_string();

        let child = spawn_r2_worker("lock_and_die", &[("CHRONOS_R2_LOCK_PATH", &lock_s)], false);
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "lock_and_die falhou: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(lock_file.exists(), "arquivo .lock deve existir após saída abrupta");

        let start = Instant::now();
        let _g = LinkErrorGuard::set(TestLinkError::Eacces);
        let keys = DeviceKeys::load_or_create_at(&key_file)
            .expect("trava de processo morto não pode prender criação");
        assert!(start.elapsed() < Duration::from_secs(2));

        let reloaded = DeviceKeys::load_or_create_at(&key_file).unwrap();
        assert_eq!(reloaded.ed25519_public_bytes(), keys.ed25519_public_bytes());
        assert!(list_tmp_entries(&dir).is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Trava presa mas chaves já publicadas: quem espera usa o arquivo pronto em vez de estourar o limite.
    #[test]
    fn published_key_file_ends_the_wait_for_a_busy_lock() {
        let dir = unique_temp_dir("published_wait");
        let key_file = dir.join("device_keys.json");
        let holder = std::fs::OpenOptions::new()
            .read(true).write(true).create(true).truncate(false)
            .open(key_lock_path(&key_file))
            .unwrap();
        holder.lock().unwrap();
        let p = key_file.clone();
        let waiter = std::thread::spawn(move || publish_key_file_exclusive(&p, b"perdedor").map(|o| matches!(o, PublishOutcome::AlreadyExists)));
        std::thread::sleep(Duration::from_millis(200));
        atomic_write_key_file(&key_file, b"vencedor").unwrap();
        assert!(waiter.join().unwrap().unwrap());
        assert_eq!(std::fs::read(&key_file).unwrap(), b"vencedor");
        drop(holder);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn r2_busy_lock_waits_bounded_and_returns_clear_error_no_second_identity() {
        let dir = unique_temp_dir("r2_busy_lock");
        let key_file = dir.join("device_keys.json");
        let lock_file = dir.join("device_keys.json.lock");
        let ready_file = dir.join("locked_ready");

        let lock_s = lock_file.to_string_lossy().to_string();
        let ready_s = ready_file.to_string_lossy().to_string();

        let holder = ChildGuard(Some(spawn_r2_worker(
            "hold_lock",
            &[
                ("CHRONOS_R2_LOCK_PATH", &lock_s),
                ("CHRONOS_R2_READY_FILE", &ready_s),
            ],
            true,
        )));

        let deadline = Instant::now() + Duration::from_secs(5);
        while !ready_file.exists() {
            assert!(Instant::now() < deadline, "holder não adquiriu a trava a tempo");
            std::thread::sleep(Duration::from_millis(5));
        }

        let start = Instant::now();
        let res = DeviceKeys::load_or_create_at(&key_file);
        let elapsed = start.elapsed();

        assert!(
            matches!(&res, Err(SyncError::Io(msg)) if msg.contains("trava") || msg.contains("ocupad") || msg.contains("tempo")),
            "trava ocupada deve retornar erro claro: {res:?}"
        );
        assert!(
            elapsed >= Duration::from_millis(500),
            "deve esperar com limite antes de falhar, mas falhou em {elapsed:?}"
        );
        assert!(
            elapsed <= Duration::from_secs(5),
            "espera da trava excedeu 5 s: {elapsed:?}"
        );
        assert!(!key_file.exists(), "erro na trava não pode criar identidade");
        assert!(list_tmp_entries(&dir).is_empty());

        drop(holder);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn r2_corrupted_file_with_link_refused_errors_and_stays_intact() {
        let dir = unique_temp_dir("r2_corrupted");
        let key_file = dir.join("device_keys.json");
        let corrupted = br#"{"ed25519_secret": [1, 2, 3], "corrupted": true"#;
        std::fs::write(&key_file, corrupted).unwrap();

        let _g = LinkErrorGuard::set(TestLinkError::Eacces);
        let res = DeviceKeys::load_or_create_at(&key_file);
        assert!(
            matches!(res, Err(SyncError::Crypto(_))),
            "corrompido com link recusado deve falhar fechado: {res:?}"
        );
        assert_eq!(std::fs::read(&key_file).unwrap(), corrupted);

        let cipher = FakeDpapiCipher { key: 0x55 };
        let enc_corrupt = dir.join("dpapi_corrupt.json");
        std::fs::write(&enc_corrupt, b"{bad-envelope").unwrap();
        let res_enc = DeviceKeys::load_or_create_at_with_cipher(&enc_corrupt, &cipher);
        assert!(matches!(res_enc, Err(SyncError::Crypto(_))));
        assert_eq!(std::fs::read(&enc_corrupt).unwrap(), b"{bad-envelope");

        #[cfg(target_os = "linux")]
        {
            let res_user = DeviceKeys::load_or_create_for_paths(&key_file, None);
            assert!(matches!(res_user, Err(SyncError::Crypto(_))));
            assert_eq!(std::fs::read(&key_file).unwrap(), corrupted);
        }

        // Mesmo numa chamada direta ao publicador com link recusado, corrompido não é sobrescrito.
        let pub_res = publish_key_file_exclusive(&key_file, b"nao-sobrescrever").unwrap();
        assert_eq!(pub_res, PublishOutcome::AlreadyExists);
        assert_eq!(std::fs::read(&key_file).unwrap(), corrupted);
        assert!(list_tmp_entries(&dir).is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
