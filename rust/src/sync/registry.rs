//! MULTI (M1): registro de aparelhos na nuvem + entrada no grupo pela senha da sincronização.
//!
//! Pasta `_group/` na nuvem do usuário:
//! - `key.chronos`: a chave do grupo embrulhada pela senha da sincronização (PBKDF2-SHA256 →
//!   XChaCha20-Poly1305). Quem sabe a senha entra no grupo; o provedor não lê nada.
//! - `dev-<device_id>.chronos`: registro de cada aparelho (nome, tipo, plataforma, papel, chaves
//!   públicas), cifrado com a chave do grupo e assinado pela chave Ed25519 do próprio aparelho.
//!
//! No auto-controle, os aparelhos do registro viram pares (`PEER`) e passam a trocar lotes pela
//! nuvem. No modo parental o registro só informa (entrar na família é por pareamento/convite).

use std::num::NonZeroU32;

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::cloud::backend::CloudBackend;
use super::journal::{decode_hex_vec, encode_hex};
use super::keys::{DeviceKeys, GroupKey, GroupKeyState, PeerPublicKeys};
use super::merge::{
    get_paired_device, list_paired_devices, local_app_mode, local_device_id_from_conn,
    local_device_role, register_paired_device_full,
};
use super::net::SyncContext;
use super::packet::{open_blob, seal_blob};
use super::SyncError;

pub const GROUP_FOLDER: &str = "_group";
pub const KEY_FILE: &str = "key.chronos";
/// Marca do grupo: texto fixo cifrado com a chave do grupo. Quem abre a marca com a chave local está
/// neste grupo; uma chave que sobrou de outro pareamento (ou de uma nuvem antiga) não abre.
pub const CHECK_FILE: &str = "check.chronos";
const CHECK_PLAIN: &[u8] = b"chronos-group-check-v1";
const KEY_AAD: &[u8] = b"chronos-group-key-v1";
const KDF_ITERATIONS: u32 = 310_000;
/// Teto aceito num arquivo vindo da nuvem (mesmo do convite): acima disso a derivação travaria o app.
const MAX_KDF_ITERATIONS: u32 = 5_000_000;

pub const KIND_DESKTOP: &str = "desktop";
pub const KIND_LAPTOP: &str = "laptop";
pub const KIND_PHONE: &str = "phone";
pub const KIND_TABLET: &str = "tablet";

/// Tipo do aparelho escolhido pelo usuário (vence a detecção).
pub const CFG_DEVICE_KIND: &str = "device_kind";
/// Nome dado pelo usuário a este aparelho (vence o nome do sistema).
pub const CFG_DEVICE_NAME_USER: &str = "device_display_name_user";
/// Lista (JSON) de ids antigos deste aparelho após resets (MULTI-11).
pub const CFG_PREVIOUS_DEVICE_IDS: &str = "previous_device_ids";
/// Sucessão assinada pela chave antiga na troca de identidade (MULTI-12).
pub const CFG_DEVICE_SUCCESSION: &str = "device_succession";
/// Última lista de aparelhos ativos vista na pasta `_group/` da nuvem (SYNC-4).
pub const CFG_CLOUD_GROUP_DEVICES: &str = "sync_cloud_devices";

pub fn record_file(device_id: &str) -> String {
    format!("dev-{device_id}.chronos")
}

/// Tipo provável de um aparelho sem tipo gravado, pela plataforma.
pub fn kind_for_platform(platform: &str) -> &'static str {
    match platform.to_ascii_lowercase().as_str() {
        "android" | "ios" => KIND_PHONE,
        _ => KIND_DESKTOP,
    }
}

pub fn is_valid_kind(kind: &str) -> bool {
    matches!(kind, KIND_DESKTOP | KIND_LAPTOP | KIND_PHONE | KIND_TABLET)
}

// ---------------------------------------------------------------------------
// Chave do grupo embrulhada pela senha

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WrappedGroupKey {
    pub v: u32,
    pub kdf: String,
    pub iterations: u32,
    pub salt_hex: String,
    pub nonce_hex: String,
    pub ciphertext_hex: String,
}

pub(crate) fn derive_password_key(password: &str, salt: &[u8], iterations: u32) -> [u8; 32] {
    let mut out = [0u8; 32];
    let iters = NonZeroU32::new(iterations.max(1)).expect("non-zero");
    ring::pbkdf2::derive(ring::pbkdf2::PBKDF2_HMAC_SHA256, iters, salt, password.as_bytes(), &mut out);
    out
}

pub fn check_sync_password(password: &str) -> Result<(), SyncError> {
    if password.chars().count() < 6 {
        return Err(SyncError::Unauthorized(
            "A senha da sincronização precisa ter pelo menos 6 caracteres.".into(),
        ));
    }
    Ok(())
}

pub fn wrap_group_key(state: &GroupKeyState, password: &str) -> Result<Vec<u8>, SyncError> {
    wrap_group_key_with_iterations(state, password, KDF_ITERATIONS)
}

pub(crate) fn wrap_group_key_with_iterations(
    state: &GroupKeyState,
    password: &str,
    iterations: u32,
) -> Result<Vec<u8>, SyncError> {
    check_sync_password(password)?;
    let mut salt = [0u8; 16];
    let mut nonce = [0u8; 24];
    getrandom::getrandom(&mut salt).map_err(|e| SyncError::Crypto(e.to_string()))?;
    getrandom::getrandom(&mut nonce).map_err(|e| SyncError::Crypto(e.to_string()))?;
    let key = derive_password_key(password, &salt, iterations);
    let mut plain = Vec::with_capacity(40);
    plain.extend_from_slice(state.group_key.as_bytes());
    plain.extend_from_slice(&state.key_epoch.to_be_bytes());
    let cipher = XChaCha20Poly1305::new_from_slice(&key).map_err(|e| SyncError::Crypto(e.to_string()))?;
    let ct = cipher
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: &plain, aad: KEY_AAD })
        .map_err(|e| SyncError::Crypto(e.to_string()))?;
    let wrapped = WrappedGroupKey {
        v: 1,
        kdf: "pbkdf2-sha256".into(),
        iterations,
        salt_hex: encode_hex(&salt),
        nonce_hex: encode_hex(&nonce),
        ciphertext_hex: encode_hex(&ct),
    };
    serde_json::to_vec(&wrapped).map_err(|e| SyncError::Serialization(e.to_string()))
}

pub fn unwrap_group_key(bytes: &[u8], password: &str) -> Result<GroupKeyState, SyncError> {
    let w: WrappedGroupKey = serde_json::from_slice(bytes)
        .map_err(|e| SyncError::InvalidPacket(format!("chave do grupo na nuvem inválida: {e}")))?;
    if w.v != 1 || w.kdf != "pbkdf2-sha256" {
        return Err(SyncError::InvalidPacket("formato da chave do grupo não suportado".into()));
    }
    if !(1..=MAX_KDF_ITERATIONS).contains(&w.iterations) {
        return Err(SyncError::InvalidPacket("chave do grupo na nuvem com parâmetros inválidos".into()));
    }
    let salt = decode_hex_vec(&w.salt_hex).map_err(SyncError::InvalidPacket)?;
    let nonce = decode_hex_vec(&w.nonce_hex).map_err(SyncError::InvalidPacket)?;
    let ct = decode_hex_vec(&w.ciphertext_hex).map_err(SyncError::InvalidPacket)?;
    if nonce.len() != 24 {
        return Err(SyncError::InvalidPacket("nonce inválido".into()));
    }
    let key = derive_password_key(password, &salt, w.iterations);
    let cipher = XChaCha20Poly1305::new_from_slice(&key).map_err(|e| SyncError::Crypto(e.to_string()))?;
    let plain = cipher
        .decrypt(XNonce::from_slice(&nonce), Payload { msg: &ct, aad: KEY_AAD })
        .map_err(|_| SyncError::Unauthorized("Senha da sincronização incorreta.".into()))?;
    if plain.len() != 40 {
        return Err(SyncError::InvalidPacket("chave do grupo com tamanho inválido".into()));
    }
    let mut k = [0u8; 32];
    k.copy_from_slice(&plain[..32]);
    let mut e = [0u8; 8];
    e.copy_from_slice(&plain[32..]);
    Ok(GroupKeyState { group_key: GroupKey::from_bytes(k), key_epoch: u64::from_be_bytes(e) })
}

// ---------------------------------------------------------------------------
// Registro de um aparelho

fn is_zero(v: &i64) -> bool {
    *v == 0
}

/// Prova assinada pela chave antiga autorizando a sucessão para um novo `device_id` após reset.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeviceSuccession {
    pub old_device_id: String,
    pub new_device_id: String,
    pub new_ed25519_public_hex: String,
    pub at_utc: i64,
    pub sig_hex: String,
}

impl DeviceSuccession {
    fn signing_bytes(&self) -> Result<Vec<u8>, SyncError> {
        let mut unsigned = self.clone();
        unsigned.sig_hex.clear();
        let mut out = b"chronos-device-succession-v1".to_vec();
        out.extend(
            serde_json::to_vec(&unsigned).map_err(|e| SyncError::Serialization(e.to_string()))?,
        );
        Ok(out)
    }

    pub fn create(
        old_device_id: &str,
        old_keys: &DeviceKeys,
        new_device_id: &str,
        new_ed25519_public: [u8; 32],
        at_utc: i64,
    ) -> Result<Self, SyncError> {
        let mut succ = Self {
            old_device_id: old_device_id.to_string(),
            new_device_id: new_device_id.to_string(),
            new_ed25519_public_hex: encode_hex(&new_ed25519_public),
            at_utc,
            sig_hex: String::new(),
        };
        let sig = old_keys.sign(&succ.signing_bytes()?);
        succ.sig_hex = encode_hex(&sig);
        Ok(succ)
    }

    /// Confere a assinatura com a chave pública já conhecida de `old_device_id` e garante que a
    /// sucessão aponta exatamente para `expected_new_device_id` e `expected_new_ed25519_public`.
    pub fn verify_against(
        &self,
        old_peer_keys: &PeerPublicKeys,
        expected_new_device_id: &str,
        expected_new_ed25519_public: &[u8; 32],
    ) -> bool {
        use ed25519_dalek::{Signature, Verifier};
        if self.old_device_id.trim().is_empty()
            || self.old_device_id == expected_new_device_id
            || self.new_device_id != expected_new_device_id
        {
            return false;
        }
        let Ok(pk_bytes) = decode_hex_vec(&self.new_ed25519_public_hex) else {
            return false;
        };
        if pk_bytes.as_slice() != expected_new_ed25519_public {
            return false;
        }
        let Ok(vk) = old_peer_keys.verifying_key() else {
            return false;
        };
        let Ok(sig_bytes) = decode_hex_vec(&self.sig_hex) else {
            return false;
        };
        let Ok(sig_arr): Result<[u8; 64], _> = sig_bytes.try_into() else {
            return false;
        };
        let Ok(msg) = self.signing_bytes() else {
            return false;
        };
        vk.verify(&msg, &Signature::from_bytes(&sig_arr)).is_ok()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeviceRecord {
    pub device_id: String,
    pub name: String,
    pub kind: String,
    pub platform: String,
    /// `PEER` (auto-controle), `PARENT` ou `CHILD`.
    pub role: String,
    #[serde(default)]
    pub person_id: Option<String>,
    pub ed25519_public_hex: String,
    pub x25519_public_hex: String,
    pub updated_at_utc: i64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub label_at_utc: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub succession: Option<DeviceSuccession>,
    #[serde(default)]
    pub sig_hex: String,
}

impl DeviceRecord {
    fn signing_bytes(&self) -> Result<Vec<u8>, SyncError> {
        let mut unsigned = self.clone();
        unsigned.sig_hex.clear();
        let mut out = b"chronos-device-record-v1".to_vec();
        out.extend(serde_json::to_vec(&unsigned).map_err(|e| SyncError::Serialization(e.to_string()))?);
        Ok(out)
    }

    pub fn sign(mut self, keys: &DeviceKeys) -> Result<Self, SyncError> {
        self.ed25519_public_hex = encode_hex(&keys.ed25519_public_bytes());
        self.x25519_public_hex = encode_hex(&keys.x25519_public_bytes());
        self.sig_hex.clear();
        let sig = keys.sign(&self.signing_bytes()?);
        self.sig_hex = encode_hex(&sig);
        Ok(self)
    }

    pub fn public_keys(&self) -> Result<PeerPublicKeys, SyncError> {
        let ed = decode_hex_vec(&self.ed25519_public_hex).map_err(SyncError::InvalidPacket)?;
        let x = decode_hex_vec(&self.x25519_public_hex).map_err(SyncError::InvalidPacket)?;
        if ed.len() != 32 || x.len() != 32 {
            return Err(SyncError::InvalidPacket("chave pública com tamanho inválido".into()));
        }
        let mut e32 = [0u8; 32];
        e32.copy_from_slice(&ed);
        let mut x32 = [0u8; 32];
        x32.copy_from_slice(&x);
        Ok(PeerPublicKeys { ed25519_public: e32, x25519_public: x32 })
    }

    /// Confere a assinatura com a chave pública que o próprio registro traz.
    pub fn verify(&self) -> Result<(), SyncError> {
        use ed25519_dalek::{Signature, Verifier};
        let vk = self.public_keys()?.verifying_key()?;
        let sig = decode_hex_vec(&self.sig_hex).map_err(SyncError::InvalidPacket)?;
        let sig: [u8; 64] = sig
            .try_into()
            .map_err(|_| SyncError::InvalidPacket("assinatura com tamanho inválido".into()))?;
        vk.verify(&self.signing_bytes()?, &Signature::from_bytes(&sig))
            .map_err(|_| SyncError::InvalidSignature { seq: 0, device_id: self.device_id.clone() })
    }
}

pub fn seal_record(group: &GroupKeyState, rec: &DeviceRecord) -> Result<Vec<u8>, SyncError> {
    let json = serde_json::to_vec(rec).map_err(|e| SyncError::Serialization(e.to_string()))?;
    seal_blob(&group.group_key, group.key_epoch, &json)
}

pub fn open_record(group: &GroupKeyState, bytes: &[u8]) -> Result<DeviceRecord, SyncError> {
    let (_epoch, plain) = open_blob(&group.group_key, bytes)?;
    let rec: DeviceRecord =
        serde_json::from_slice(&plain).map_err(|e| SyncError::InvalidPacket(e.to_string()))?;
    rec.verify()?;
    Ok(rec)
}

fn get_cfg(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM app_config WHERE key = ?1", [key], |r| r.get::<_, String>(0))
        .optional()
        .ok()
        .flatten()
        .filter(|v| !v.trim().is_empty())
}

fn upsert_cfg(conn: &Connection, key: &str, value: &str, now_utc: i64) -> Result<(), SyncError> {
    conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
        rusqlite::params![key, value, now_utc],
    )?;
    Ok(())
}

/// Ids antigos deste aparelho (após resets) para nunca registrá-los como pares (MULTI-11).
pub fn previous_device_ids(conn: &Connection) -> Vec<String> {
    get_cfg(conn, CFG_PREVIOUS_DEVICE_IDS)
        .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
        .unwrap_or_default()
}

pub fn add_previous_device_id(conn: &Connection, old_id: &str, now_utc: i64) -> Result<(), SyncError> {
    let old_id = old_id.trim();
    if old_id.is_empty() {
        return Ok(());
    }
    let mut ids = previous_device_ids(conn);
    if !ids.iter().any(|id| id == old_id) {
        ids.push(old_id.to_string());
    }
    let json = serde_json::to_string(&ids).map_err(|e| SyncError::Serialization(e.to_string()))?;
    upsert_cfg(conn, CFG_PREVIOUS_DEVICE_IDS, &json, now_utc)
}

pub fn local_succession(conn: &Connection) -> Option<DeviceSuccession> {
    let local_id = local_device_id_from_conn(conn);
    get_cfg(conn, CFG_DEVICE_SUCCESSION)
        .and_then(|raw| serde_json::from_str::<DeviceSuccession>(&raw).ok())
        .filter(|s| s.new_device_id == local_id)
}

pub fn save_local_succession(conn: &Connection, succ: &DeviceSuccession) -> Result<(), SyncError> {
    let json = serde_json::to_string(succ).map_err(|e| SyncError::Serialization(e.to_string()))?;
    upsert_cfg(conn, CFG_DEVICE_SUCCESSION, &json, succ.at_utc)
}

/// Lista de `device_id` presentes na última leitura da pasta `_group/` da nuvem (`None` se ainda não foi sincronizada).
pub fn cloud_group_devices(conn: &Connection) -> Option<Vec<String>> {
    get_cfg(conn, CFG_CLOUD_GROUP_DEVICES)
        .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
}

pub fn save_cloud_group_devices(
    conn: &Connection,
    device_ids: &[String],
    now_utc: i64,
) -> Result<(), SyncError> {
    let cleaned = super::merge::sanitize_device_scope(device_ids);
    let json = serde_json::to_string(&cleaned).map_err(|e| SyncError::Serialization(e.to_string()))?;
    upsert_cfg(conn, CFG_CLOUD_GROUP_DEVICES, &json, now_utc)
}

pub fn clear_cloud_group_devices(conn: &Connection) {
    let _ = conn.execute(
        "DELETE FROM app_config WHERE key = ?1",
        [CFG_CLOUD_GROUP_DEVICES],
    );
}

/// Tipo detectado pelo sistema (o usuário pode trocar).
pub fn detect_local_kind() -> &'static str {
    #[cfg(target_os = "android")]
    {
        KIND_PHONE
    }
    #[cfg(target_os = "linux")]
    {
        let chassis = std::fs::read_to_string("/sys/class/dmi/id/chassis_type")
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .unwrap_or(0);
        match chassis {
            8 | 9 | 10 | 11 | 14 | 31 | 32 => KIND_LAPTOP,
            30 => KIND_TABLET,
            _ => KIND_DESKTOP,
        }
    }
    #[cfg(target_os = "windows")]
    {
        // Bateria presente ≈ notebook (BatteryFlag 128 = sem bateria; 255 = desconhecido).
        let mut st = windows::Win32::System::Power::SYSTEM_POWER_STATUS::default();
        let ok = unsafe { windows::Win32::System::Power::GetSystemPowerStatus(&mut st) }.is_ok();
        if ok && st.BatteryFlag != 128 && st.BatteryFlag != 255 {
            KIND_LAPTOP
        } else {
            KIND_DESKTOP
        }
    }
    #[cfg(not(any(target_os = "android", target_os = "linux", target_os = "windows")))]
    {
        KIND_DESKTOP
    }
}

pub fn local_kind(conn: &Connection) -> String {
    get_cfg(conn, CFG_DEVICE_KIND)
        .filter(|k| is_valid_kind(k))
        .unwrap_or_else(|| detect_local_kind().to_string())
}

pub fn local_name(conn: &Connection) -> String {
    get_cfg(conn, CFG_DEVICE_NAME_USER).unwrap_or_else(super::pairing::local_display_name)
}

pub fn local_record(conn: &Connection, keys: &DeviceKeys, now_utc: i64) -> Result<DeviceRecord, SyncError> {
    let role = local_device_role(conn);
    let pk_hex = encode_hex(&keys.ed25519_public_bytes());
    DeviceRecord {
        device_id: local_device_id_from_conn(conn),
        name: local_name(conn),
        kind: local_kind(conn),
        platform: std::env::consts::OS.to_string(),
        role: if role.eq_ignore_ascii_case("NONE") || role.trim().is_empty() { "PEER".into() } else { role },
        person_id: get_cfg(conn, "person_id"),
        ed25519_public_hex: String::new(),
        x25519_public_hex: String::new(),
        updated_at_utc: now_utc,
        label_at_utc: local_label_at(conn),
        succession: local_succession(conn).filter(|s| s.new_ed25519_public_hex == pk_hex),
        sig_hex: String::new(),
    }
    .sign(keys)
}

fn peer_label_fields(conn: &Connection, device_id: &str) -> Result<(String, String, i64), SyncError> {
    Ok(conn
        .query_row(
            "SELECT display_name, COALESCE(device_kind, ''), COALESCE(label_at_utc, 0)
             FROM paired_devices WHERE device_id = ?1",
            [device_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .unwrap_or_default())
}

fn inherit_label_from_old_peer(
    conn: &Connection,
    old_device_id: &str,
    old_display_name: &str,
    new_device_id: &str,
) -> Result<(), SyncError> {
    let (_, old_kind, old_label_at) = peer_label_fields(conn, old_device_id)?;
    let (new_name, new_kind, new_label_at) = peer_label_fields(conn, new_device_id)?;

    let inherit_name = !old_display_name.trim().is_empty()
        && old_display_name != old_device_id
        && (old_label_at > new_label_at
            || new_name.trim().is_empty()
            || new_name == new_device_id
            || (old_label_at == 0 && new_label_at == 0));
    let final_name = if inherit_name { old_display_name } else { &new_name };

    let inherit_kind =
        is_valid_kind(&old_kind) && (old_label_at > new_label_at || !is_valid_kind(&new_kind));
    let final_kind = if inherit_kind { &old_kind } else { &new_kind };

    let final_label_at = new_label_at.max(old_label_at);
    conn.execute(
        "UPDATE paired_devices SET display_name = ?1, device_kind = ?2, label_at_utc = ?3 WHERE device_id = ?4",
        rusqlite::params![final_name, final_kind, final_label_at, new_device_id],
    )?;
    Ok(())
}

/// Junta os registros lidos da nuvem à lista local de aparelhos. No auto-controle, aparelhos
/// novos viram pares (`PEER`); no parental só atualiza nome/tipo/plataforma de quem já é par.
/// Devolve quantos aparelhos novos entraram.
pub fn apply_records(conn: &Connection, records: &[DeviceRecord], now_utc: i64) -> Result<usize, SyncError> {
    let local_id = local_device_id_from_conn(conn);
    let prev_ids: std::collections::HashSet<String> = previous_device_ids(conn).into_iter().collect();
    let parental = local_app_mode(conn).eq_ignore_ascii_case("PARENTAL");
    let mut newly_added: std::collections::HashSet<String> = std::collections::HashSet::new();

    for rec in records
        .iter()
        .filter(|r| r.device_id != local_id && !prev_ids.contains(&r.device_id))
    {
        let keys = rec.public_keys()?;
        match get_paired_device(conn, &rec.device_id)? {
            Some(existing) => {
                // Aparelho removido/revogado ou chaves diferentes para o mesmo id: ignora.
                if existing.revoked || existing.ed25519_public != keys.ed25519_public {
                    continue;
                }
                conn.execute(
                    "UPDATE paired_devices SET platform = ?1,
                        device_kind = CASE
                            WHEN ?2 != '' AND ?6 >= COALESCE(label_at_utc, 0) THEN ?2
                            ELSE device_kind
                        END,
                        display_name = CASE
                            WHEN ?5 != '' AND ?6 >= COALESCE(label_at_utc, 0) THEN ?5
                            ELSE display_name
                        END,
                        label_at_utc = CASE
                            WHEN (?2 != '' OR ?5 != '') AND ?6 >= COALESCE(label_at_utc, 0) THEN ?6
                            ELSE COALESCE(label_at_utc, 0)
                        END,
                        last_seen_utc = MAX(last_seen_utc, ?3)
                     WHERE device_id = ?4",
                    rusqlite::params![
                        rec.platform,
                        rec.kind,
                        rec.updated_at_utc,
                        rec.device_id,
                        rec.name,
                        rec.label_at_utc,
                    ],
                )?;
            }
            None if !parental && rec.role.eq_ignore_ascii_case("PEER") => {
                register_paired_device_full(
                    conn,
                    &rec.device_id,
                    &rec.name,
                    "PEER",
                    &rec.platform,
                    None,
                    &keys,
                    now_utc,
                )?;
                conn.execute(
                    "UPDATE paired_devices SET device_kind = ?1, last_seen_utc = ?2, label_at_utc = ?3 WHERE device_id = ?4",
                    rusqlite::params![rec.kind, rec.updated_at_utc, rec.label_at_utc, rec.device_id],
                )?;
                newly_added.insert(rec.device_id.clone());
            }
            // PARENTAL-GROUP-JOIN: o pai registra só o irmão anunciado no pareamento, com as mesmas chaves.
            None if parental => {
                if super::pgj::accept_pending_child_record(
                    conn,
                    &rec.device_id,
                    &rec.role,
                    &rec.name,
                    &rec.platform,
                    &keys,
                    now_utc,
                )? {
                    newly_added.insert(rec.device_id.clone());
                }
            }
            None => {}
        }
    }

    // MULTI-12: processa sucessões válidas (em ordem cronológica) e revoga o id antigo sozinho.
    let mut with_succ: Vec<(&DeviceRecord, &DeviceSuccession)> = records
        .iter()
        .filter(|r| r.device_id != local_id && !prev_ids.contains(&r.device_id))
        .filter_map(|r| r.succession.as_ref().map(|s| (r, s)))
        .collect();
    with_succ.sort_by_key(|(_, s)| s.at_utc);

    for (rec, succ) in with_succ {
        if succ.old_device_id == local_id || prev_ids.contains(&succ.old_device_id) {
            continue;
        }
        let Ok(new_rec_keys) = rec.public_keys() else {
            continue;
        };
        let new_peer = get_paired_device(conn, &rec.device_id)?;
        if let Some(np) = &new_peer {
            if np.revoked || np.ed25519_public != new_rec_keys.ed25519_public {
                continue;
            }
        }
        let Some(old_peer) = get_paired_device(conn, &succ.old_device_id)? else {
            continue;
        };
        if old_peer.revoked {
            continue;
        }
        let old_keys = PeerPublicKeys {
            ed25519_public: old_peer.ed25519_public,
            x25519_public: old_peer.x25519_public,
        };
        if !succ.verify_against(&old_keys, &rec.device_id, &new_rec_keys.ed25519_public) {
            continue;
        }
        // M35-KEYS-REGEN: no parental o id novo não entra pela nuvem; a sucessão assinada por uma chave que este aparelho já
        // confia para o id velho basta para cadastrá-lo com o MESMO papel.
        if new_peer.is_none() {
            register_paired_device_full(
                conn,
                &rec.device_id,
                &old_peer.display_name,
                &old_peer.role,
                &rec.platform,
                None,
                &new_rec_keys,
                now_utc,
            )?;
            // É a mesma pessoa: seguem a senha de responsável e a data do pareamento (uma prova de saída anterior a hoje vale).
            conn.execute(
                "UPDATE paired_devices SET
                    paired_at_utc = (SELECT paired_at_utc FROM paired_devices WHERE device_id = ?2),
                    guardian_password_hash = (SELECT guardian_password_hash FROM paired_devices WHERE device_id = ?2)
                 WHERE device_id = ?1",
                rusqlite::params![rec.device_id, old_peer.device_id],
            )?;
            newly_added.insert(rec.device_id.clone());
        }
        inherit_label_from_old_peer(conn, &old_peer.device_id, &old_peer.display_name, &rec.device_id)?;
        let _ = super::merge::replace_device_id_in_rule_scopes(
            conn,
            &old_peer.device_id,
            &rec.device_id,
        )?;
        if super::merge::revoke_paired_device(conn, &old_peer.device_id)? {
            newly_added.remove(&old_peer.device_id);
        }
    }

    Ok(newly_added.len())
}

// ---------------------------------------------------------------------------
// Nome e tipo (renomear em qualquer aparelho)

const CFG_LABEL_AT: &str = "device_label_at";

pub fn local_label_at(conn: &Connection) -> i64 {
    get_cfg(conn, CFG_LABEL_AT).and_then(|v| v.parse().ok()).unwrap_or(0)
}

/// Aplica nome/tipo a um aparelho (este ou um par). Mudança mais antiga que a última aplicada a
/// este aparelho é ignorada.
pub fn apply_device_label(
    conn: &Connection,
    device_id: &str,
    name: Option<&str>,
    kind: Option<&str>,
    at_utc: i64,
) -> Result<(), SyncError> {
    let name = name.map(str::trim).filter(|n| !n.is_empty()).map(|n| n.chars().take(60).collect::<String>());
    let kind = kind.filter(|k| is_valid_kind(k));
    if device_id == local_device_id_from_conn(conn) {
        let last = local_label_at(conn);
        if at_utc < last {
            return Ok(());
        }
        let set = |k: &str, v: &str| {
            conn.execute(
                "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
                rusqlite::params![k, v, at_utc],
            )
        };
        if let Some(ref n) = name {
            set(CFG_DEVICE_NAME_USER, n)?;
            super::pairing::set_local_display_name_override(n);
        }
        if let Some(k) = kind {
            set(CFG_DEVICE_KIND, k)?;
        }
        set(CFG_LABEL_AT, &at_utc.to_string())?;
    } else {
        let last: i64 = conn
            .query_row(
                "SELECT COALESCE(label_at_utc, 0) FROM paired_devices WHERE device_id = ?1",
                [device_id],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0);
        if at_utc < last {
            return Ok(());
        }
        if name.is_some() || kind.is_some() {
            if let Some(ref n) = name {
                conn.execute("UPDATE paired_devices SET display_name = ?1 WHERE device_id = ?2", rusqlite::params![n, device_id])?;
            }
            if let Some(k) = kind {
                conn.execute("UPDATE paired_devices SET device_kind = ?1 WHERE device_id = ?2", rusqlite::params![k, device_id])?;
            }
            conn.execute(
                "UPDATE paired_devices SET label_at_utc = ?1 WHERE device_id = ?2",
                rusqlite::params![at_utc, device_id],
            )?;
        }
    }
    Ok(())
}

/// Renomeia/troca o tipo de um aparelho aqui e avisa os outros pelo diário.
pub fn label_device(
    conn: &Connection,
    keys: &DeviceKeys,
    device_id: &str,
    name: Option<&str>,
    kind: Option<&str>,
    now_utc: i64,
) -> Result<(), SyncError> {
    if let Some(k) = kind {
        if !is_valid_kind(k) {
            return Err(SyncError::Serialization(format!("tipo de aparelho inválido: {k}")));
        }
    }
    if name.is_some_and(|n| n.trim().is_empty()) {
        return Err(SyncError::Serialization("O nome não pode ficar vazio.".into()));
    }
    apply_device_label(conn, device_id, name, kind, now_utc)?;
    let has_peers = list_paired_devices(conn)?.iter().any(|p| !p.revoked);
    if has_peers {
        let local_id = local_device_id_from_conn(conn);
        super::merge::append_local_entry(
            conn,
            keys,
            &local_id,
            now_utc,
            super::merge::local_anti_cheat_active(conn, now_utc),
            super::journal::JournalPayload::DeviceLabel {
                device_id: device_id.to_string(),
                name: name.map(|n| n.trim().to_string()),
                device_kind: kind.map(str::to_string),
                at_utc: now_utc,
            },
        )?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Nuvem

pub async fn cloud_has_group(backend: &CloudBackend) -> Result<bool, SyncError> {
    Ok(backend.list(GROUP_FOLDER).await?.names.iter().any(|n| n == KEY_FILE))
}

async fn put_group_check(backend: &CloudBackend, state: &GroupKeyState) -> Result<(), SyncError> {
    backend.put(GROUP_FOLDER, CHECK_FILE, seal_blob(&state.group_key, state.key_epoch, CHECK_PLAIN)?).await
}

/// `(a nuvem tem um grupo, este aparelho é desse grupo)`. Ser do grupo = a chave local abre a marca
/// do grupo; ter uma chave qualquer (de um pareamento antigo) não basta.
pub async fn cloud_group_membership(
    ctx: &SyncContext,
    backend: &CloudBackend,
) -> Result<(bool, bool), SyncError> {
    let names = backend.list(GROUP_FOLDER).await?.names;
    if !names.iter().any(|n| n == KEY_FILE) {
        return Ok((false, false));
    }
    let Some(local) = GroupKeyState::load_at(&ctx.group_key_path)? else {
        return Ok((true, false));
    };
    if !names.iter().any(|n| n == CHECK_FILE) {
        return Ok((true, false));
    }
    let member = match backend.get(GROUP_FOLDER, CHECK_FILE).await {
        Ok(bytes) => open_blob(&local.group_key, &bytes).map(|(_, p)| p == CHECK_PLAIN).unwrap_or(false),
        Err(_) => false,
    };
    Ok((true, member))
}

/// Cria o grupo de sincronização nesta nuvem (primeiro aparelho).
pub async fn create_group(
    ctx: &SyncContext,
    backend: &CloudBackend,
    password: &str,
    now_utc: i64,
) -> Result<(), SyncError> {
    check_sync_password(password)?;
    if cloud_has_group(backend).await? {
        return Err(SyncError::Unauthorized(
            "Esta nuvem já tem um grupo de aparelhos: use \"Entrar no grupo\" com a senha.".into(),
        ));
    }
    let state = match GroupKeyState::load_at(&ctx.group_key_path)? {
        Some(s) => s,
        None => {
            let s = GroupKeyState::generate_initial()?;
            s.save_at(&ctx.group_key_path)?;
            s
        }
    };
    backend.put(GROUP_FOLDER, KEY_FILE, wrap_group_key(&state, password)?).await?;
    put_group_check(backend, &state).await?;
    publish_own_record(ctx, backend, &state, now_utc).await
}

/// Entra no grupo que já existe nesta nuvem, com a senha da sincronização.
pub async fn join_group(
    ctx: &SyncContext,
    backend: &CloudBackend,
    password: &str,
    now_utc: i64,
) -> Result<usize, SyncError> {
    let bytes = backend.get(GROUP_FOLDER, KEY_FILE).await.map_err(|e| match e {
        SyncError::Network(m) if m.contains("404") => {
            SyncError::Unauthorized("Esta nuvem ainda não tem um grupo de aparelhos.".into())
        }
        other => other,
    })?;
    let state = unwrap_group_key(&bytes, password)?;
    let prev_group = GroupKeyState::load_at(&ctx.group_key_path).ok().flatten();
    if prev_group
        .as_ref()
        .is_some_and(|prev| prev.group_key.as_bytes() != state.group_key.as_bytes())
    {
        ctx.db.with_conn(|conn| {
            super::cloud::clear_state(conn);
            Ok(())
        })?;
    }
    state.save_at(&ctx.group_key_path)?;
    // Grupo criado antes da marca existir: quem entra com a senha certa grava a marca.
    put_group_check(backend, &state).await?;
    publish_own_record(ctx, backend, &state, now_utc).await?;
    refresh_registry(ctx, backend, now_utc).await
}

pub async fn publish_own_record(
    ctx: &SyncContext,
    backend: &CloudBackend,
    group: &GroupKeyState,
    now_utc: i64,
) -> Result<(), SyncError> {
    let keys = ctx.device_keys();
    let rec = ctx.db.with_conn(|conn| local_record(conn, &keys, now_utc))?;
    backend.put(GROUP_FOLDER, &record_file(&rec.device_id), seal_record(group, &rec)?).await
}

/// VERSION-COMPAT: publica `ver-<id>.chronos` (falha não derruba a rodada).
async fn publish_own_version(ctx: &SyncContext, backend: &CloudBackend, group: &GroupKeyState, now_utc: i64) {
    let keys = ctx.device_keys();
    let Ok(info) = ctx.db.with_conn(|conn| {
        Ok(super::versions::local_version_info(conn, &local_device_id_from_conn(conn), now_utc))
    }) else {
        return;
    };
    if let Ok(blob) = super::versions::seal_version(group, &keys, &info) {
        let _ = backend.put(GROUP_FOLDER, &super::versions::version_file(&info.device_id), blob).await;
    }
}

/// VERSION-COMPAT: lê os anúncios de versão dos pares conhecidos (chave do par já registrada; desconhecido é ignorado).
async fn read_peer_versions(
    ctx: &SyncContext,
    backend: &CloudBackend,
    group: &GroupKeyState,
    names: &[String],
    now_utc: i64,
) {
    for name in names.iter().filter(|n| n.starts_with("ver-") && n.ends_with(".chronos")) {
        let device_id = name.trim_start_matches("ver-").trim_end_matches(".chronos").to_string();
        let Ok(Some(peer)) = ctx.db.with_conn(|conn| get_paired_device(conn, &device_id)) else { continue };
        if peer.revoked {
            continue;
        }
        let keys = PeerPublicKeys { ed25519_public: peer.ed25519_public, x25519_public: peer.x25519_public };
        let Ok(vk) = keys.verifying_key() else { continue };
        let Ok(bytes) = backend.get(GROUP_FOLDER, name).await else { continue };
        if let Ok(info) = super::versions::open_version(group, &bytes, &device_id, &vk) {
            let _ = ctx.db.with_conn(|conn| super::versions::store_peer_version(conn, &info, now_utc));
        }
    }
}

/// PARENTAL-GROUP-JOIN: lê `invite-*` da pasta do grupo (ainda com a chave antiga). `true` se entrou no parental
/// (a rodada para aqui; a próxima já usa a chave e a nuvem do pai).
async fn join_from_invites(
    ctx: &SyncContext,
    backend: &CloudBackend,
    group: &GroupKeyState,
    names: &[String],
    now_utc: i64,
) -> bool {
    let already_parental = ctx
        .db
        .with_conn(|conn| Ok(local_app_mode(conn).eq_ignore_ascii_case("PARENTAL")))
        .unwrap_or(true);
    if already_parental {
        return false;
    }
    for name in names.iter().filter(|n| n.starts_with("invite-") && n.ends_with(".chronos")) {
        let inviter = name.trim_start_matches("invite-").trim_end_matches(".chronos").to_string();
        let Ok(bytes) = backend.get(GROUP_FOLDER, name).await else { continue };
        let outcome = ctx.db.with_conn(|conn| {
            super::pgj::try_join_from_invite(conn, &ctx.group_key_path, group, &inviter, &bytes, now_utc)
        });
        if matches!(outcome, Ok(super::pgj::JoinOutcome::Joined)) {
            ctx.notify_remote_applied();
            return true;
        }
    }
    false
}

/// Publica o próprio registro e lê os dos outros aparelhos (cada rodada da nuvem).
pub async fn refresh_registry(ctx: &SyncContext, backend: &CloudBackend, now_utc: i64) -> Result<usize, SyncError> {
    let (added, _wrong_group) = refresh_registry_checked(ctx, backend, now_utc).await?;
    Ok(added)
}

/// Igual a [`refresh_registry`], mas também informa `(added, wrong_group)` quando a nuvem já tem
/// um grupo que não é o deste aparelho.
pub(crate) async fn refresh_registry_checked(
    ctx: &SyncContext,
    backend: &CloudBackend,
    now_utc: i64,
) -> Result<(usize, bool), SyncError> {
    let Some(group) = GroupKeyState::load_at(&ctx.group_key_path)? else {
        return Ok((0, false));
    };
    // A nuvem tem um grupo que não é o deste aparelho (chave de outro pareamento): não publica um
    // registro que ninguém do grupo consegue ler; a tela "Meus aparelhos" pede a senha para entrar.
    let (has, member) = cloud_group_membership(ctx, backend).await?;
    if has && !member {
        return Ok((0, true));
    }
    publish_own_record(ctx, backend, &group, now_utc).await?;
    publish_own_version(ctx, backend, &group, now_utc).await;
    let listing = backend.list(GROUP_FOLDER).await?;
    let mut records = Vec::new();
    for name in listing.names.iter().filter(|n| n.starts_with("dev-")) {
        let Ok(bytes) = backend.get(GROUP_FOLDER, name).await else { continue };
        // Registro de outra época de chave ou adulterado: ignora (não derruba a rodada).
        if let Ok(rec) = open_record(&group, &bytes) {
            if record_file(&rec.device_id) == *name {
                records.push(rec);
            }
        }
    }
    read_peer_versions(ctx, backend, &group, &listing.names, now_utc).await;
    // PARENTAL-GROUP-JOIN: convite de um irmão que foi pareado com um pai → este aparelho também entra.
    if join_from_invites(ctx, backend, &group, &listing.names, now_utc).await {
        return Ok((0, false));
    }
    let keys = ctx.device_keys();
    let added = ctx.db.with_conn(|conn| {
        let pending_before: Vec<String> =
            super::pgj::pending_children(conn).into_iter().map(|p| p.info.device_id).collect();
        let added = apply_records(conn, &records, now_utc)?;
        // M3-5a: irmão do PGJ que acabou de entrar → avisa os corresponsáveis.
        if !pending_before.is_empty() {
            let still: Vec<String> = super::pgj::pending_children(conn).into_iter().map(|p| p.info.device_id).collect();
            for id in pending_before.iter().filter(|id| !still.contains(id)) {
                let _ = super::family_sync::emit_member_joined(conn, &keys, id, now_utc);
            }
        }
        if has && member && !records.is_empty() {
            let mut ids: Vec<String> = records.iter().map(|r| r.device_id.clone()).collect();
            let local_id = local_device_id_from_conn(conn);
            if !local_id.trim().is_empty() && !ids.iter().any(|id| id == &local_id) {
                ids.push(local_id);
            }
            save_cloud_group_devices(conn, &ids, now_utc)?;
        }
        Ok(added)
    })?;
    Ok((added, false))
}

/// Aparelhos conhecidos (este + pares ativos) para a tela "Meus aparelhos".
pub fn known_devices(conn: &Connection) -> Result<Vec<(String, String, String, String, bool, i64)>, SyncError> {
    let local_id = local_device_id_from_conn(conn);
    let prev_ids: std::collections::HashSet<String> = previous_device_ids(conn).into_iter().collect();
    let mut out = vec![(
        local_id.clone(),
        local_name(conn),
        local_kind(conn),
        std::env::consts::OS.to_string(),
        true,
        crate::trusted_time::now_secs(),
    )];
    for p in list_paired_devices(conn)?
        .into_iter()
        .filter(|p| !p.revoked && p.device_id != local_id && !prev_ids.contains(&p.device_id))
    {
        let kind: String = conn
            .query_row("SELECT device_kind FROM paired_devices WHERE device_id = ?1", [&p.device_id], |r| r.get(0))
            .unwrap_or_default();
        // Par de antes da MULTI (pareado pela rede) não tem tipo: deduz pela plataforma.
        let kind = if is_valid_kind(&kind) { kind } else { kind_for_platform(&p.platform).to_string() };
        out.push((p.device_id, p.display_name, kind, p.platform, false, p.last_seen_utc));
    }
    Ok(out)
}

#[cfg(test)]
mod kind_tests {
    use super::*;

    #[test]
    fn peer_without_kind_gets_kind_from_platform() {
        assert_eq!(kind_for_platform("android"), KIND_PHONE);
        assert_eq!(kind_for_platform("Android"), KIND_PHONE);
        assert_eq!(kind_for_platform("windows"), KIND_DESKTOP);
        assert_eq!(kind_for_platform("linux"), KIND_DESKTOP);
    }

    #[test]
    fn device_record_zero_label_at_omitted_for_legacy_sig() {
        let keys = DeviceKeys::generate().unwrap();
        let rec = DeviceRecord {
            device_id: "DEV-OLD".into(),
            name: "PC Antigo".into(),
            kind: KIND_DESKTOP.into(),
            platform: "linux".into(),
            role: "PEER".into(),
            person_id: None,
            ed25519_public_hex: String::new(),
            x25519_public_hex: String::new(),
            updated_at_utc: 1_700_000_000,
            label_at_utc: 0,
            succession: None,
            sig_hex: String::new(),
        }
        .sign(&keys)
        .unwrap();
        let json = serde_json::to_string(&rec).unwrap();
        assert!(!json.contains("label_at_utc"), "label_at_utc=0 não deve aparecer no JSON: {json}");
        assert!(!json.contains("succession"), "succession=None não deve aparecer no JSON: {json}");
        let parsed: DeviceRecord = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.label_at_utc, 0);
        assert_eq!(parsed.succession, None);
        parsed.verify().unwrap();
    }
}
