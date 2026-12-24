//! Pareamento autenticado entre dispositivo Pai e dispositivo Filho (S2).

use std::path::Path;

use ed25519_dalek::{Signature, VerifyingKey};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::auth::{
    build_pairing_uri, derive_pairing_auth_key, format_pairing_pin, generate_pairing_pin_8,
    normalize_pairing_code, pin_to_words, store_parent_guardian_password_hash,
};
use super::journal::{decode_hex_vec, encode_hex, JournalPayload};
use super::keys::{DeviceKeys, GroupKeyState, PeerPublicKeys};
use super::merge::{
    append_local_entry, local_anti_cheat_active, local_device_id_from_conn,
    register_paired_device_full,
};
use super::SyncError;

pub const PAIRING_SESSION_TTL_SECS: i64 = 600;
pub const MAX_FAILED_PAIRING_ATTEMPTS: i64 = 5;
pub const PAIRING_LOCKOUT_SECS: i64 = 300;

const CONFIG_ACTIVE_SESSION: &str = "active_pairing_session_json";
const CONFIG_ACTIVE_QR: &str = "active_pairing_qr";
const CONFIG_FAILED_COUNT: &str = "pairing_failed_count";
const CONFIG_LOCKED_UNTIL: &str = "pairing_locked_until_utc";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ActivePairingSession {
    pub session_id: String,
    pub pin_code: String,
    pub word_code: String,
    pub qr_payload: String,
    pub addresses: Vec<String>,
    pub created_at_utc: i64,
    pub expires_at_utc: i64,
    pub used: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PairInitRequest {
    pub parent_device_id: String,
    pub parent_display_name: String,
    pub parent_platform: String,
    pub parent_listen_port: u16,
    pub parent_ed25519_public: [u8; 32],
    pub parent_x25519_public: [u8; 32],
    pub client_nonce: [u8; 16],
    pub proof_parent: [u8; 32],
    #[serde(with = "super::journal::hex64")]
    pub sig_parent: [u8; 64],
    pub group_key_bytes: [u8; 32],
    pub key_epoch: u64,
    pub guardian_password_hash: String,
    /// Conta de nuvem do responsável (S3), entregue ao filho pelo canal Noise já cifrado para que
    /// pai e filho em redes diferentes continuem sincronizando pela nuvem do pai.
    #[serde(default)]
    pub cloud_account: Option<super::cloud::account::CloudAccount>,
    /// Hora do responsável no momento do pareamento (S31-9), para não comparar futuras trocas
    /// de conta com o relógio do filho.
    #[serde(default)]
    pub parent_now_utc: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PairResponse {
    Accepted {
        child_device_id: String,
        child_display_name: String,
        child_platform: String,
        child_ed25519_public: [u8; 32],
        child_x25519_public: [u8; 32],
        proof_child: [u8; 32],
        #[serde(with = "super::journal::hex64")]
        sig_child: [u8; 64],
        /// PARENTAL-GROUP-JOIN: outros aparelhos do grupo do filho (opcional: 1.3.0 não manda nem lê).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        group_siblings: Vec<super::pgj::SiblingInfo>,
    },
    Rejected {
        code: String,
        message: String,
        retry_after_secs: Option<i64>,
    },
}

fn set_app_config(conn: &Connection, key: &str, value: &str, now_utc: i64) -> Result<(), SyncError> {
    conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
        rusqlite::params![key, value, now_utc],
    )?;
    Ok(())
}

fn get_app_config(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row(
        "SELECT value FROM app_config WHERE key = ?1",
        [key],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
}

static LOCAL_DISPLAY_NAME_OVERRIDE: parking_lot::RwLock<Option<String>> =
    parking_lot::RwLock::new(None);

fn is_generic_hostname(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower.is_empty()
        || lower == "localhost"
        || lower == "localhost.localdomain"
        || lower == "127.0.0.1"
        || lower == "::1"
}

pub fn set_local_display_name_override(name: &str) {
    let clean = name.trim();
    if is_generic_hostname(clean) {
        *LOCAL_DISPLAY_NAME_OVERRIDE.write() = None;
    } else {
        *LOCAL_DISPLAY_NAME_OVERRIDE.write() = Some(clean.to_string());
    }
}

pub fn local_display_name() -> String {
    if let Some(ref ov) = *LOCAL_DISPLAY_NAME_OVERRIDE.read() {
        if !is_generic_hostname(ov) {
            return ov.clone();
        }
    }
    if let Ok(host) = std::env::var("HOSTNAME") {
        if !is_generic_hostname(&host) {
            return host.trim().to_string();
        }
    }
    sysinfo::System::host_name()
        .filter(|s| !is_generic_hostname(s))
        .unwrap_or_else(|| format!("Chronos-{}", std::env::consts::OS))
}

pub const PAIR_AS_CHILD_REFUSED: &str =
    "Anti-Burla ativo: desative-o antes de colocar este aparelho sob um responsável.";

/// Becoming a child hands Anti-Cheat over to the guardian password, so a second device of the same person would be a
/// way out of the challenge. Every path into child mode has to check this.
pub fn child_mode_refused(conn: &Connection, now_utc: i64) -> bool {
    super::merge::local_anti_cheat_active(conn, now_utc)
}

pub fn start_pairing_session(
    conn: &Connection,
    keys: &DeviceKeys,
    addresses: &[String],
    now_utc: i64,
) -> Result<ActivePairingSession, SyncError> {
    if child_mode_refused(conn, now_utc) {
        return Err(SyncError::Refused(PAIR_AS_CHILD_REFUSED.into()));
    }
    let device_id = local_device_id_from_conn(conn);
    let display_name = local_display_name();
    let platform = std::env::consts::OS.to_string();
    let pin_code = generate_pairing_pin_8()?;
    let word_code = pin_to_words(&pin_code)?;
    let mut sid_bytes = [0u8; 8];
    getrandom::getrandom(&mut sid_bytes)
        .map_err(|e| SyncError::Crypto(format!("falha no CSPRNG da sessão: {e}")))?;
    let session_id = encode_hex(&sid_bytes);
    let expires_at_utc = now_utc.saturating_add(PAIRING_SESSION_TTL_SECS);
    let qr_payload = build_pairing_uri(
        &device_id,
        &display_name,
        &platform,
        &keys.public_keys(),
        addresses,
        &pin_code,
        expires_at_utc,
    );

    let session = ActivePairingSession {
        session_id,
        pin_code,
        word_code,
        qr_payload: qr_payload.clone(),
        addresses: addresses.to_vec(),
        created_at_utc: now_utc,
        expires_at_utc,
        used: false,
    };

    let json =
        serde_json::to_string(&session).map_err(|e| SyncError::Serialization(e.to_string()))?;
    set_app_config(conn, CONFIG_ACTIVE_SESSION, &json, now_utc)?;
    set_app_config(conn, CONFIG_ACTIVE_QR, &qr_payload, now_utc)?;
    set_app_config(conn, "pairing_code", &format_pairing_pin(&session.pin_code), now_utc)?;
    Ok(session)
}

pub fn get_active_pairing_session(
    conn: &Connection,
    now_utc: i64,
) -> Option<ActivePairingSession> {
    let raw = get_app_config(conn, CONFIG_ACTIVE_SESSION)?;
    if raw.trim().is_empty() {
        return None;
    }
    let session: ActivePairingSession = serde_json::from_str(&raw).ok()?;
    if session.used || now_utc > session.expires_at_utc {
        return None;
    }
    Some(session)
}

pub fn stop_pairing_session(conn: &Connection, now_utc: i64) -> Result<(), SyncError> {
    set_app_config(conn, CONFIG_ACTIVE_SESSION, "", now_utc)?;
    set_app_config(conn, CONFIG_ACTIVE_QR, "", now_utc)?;
    Ok(())
}

pub fn pairing_lockout_remaining_secs(conn: &Connection, now_utc: i64) -> i64 {
    let until = get_app_config(conn, CONFIG_LOCKED_UNTIL)
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0);
    let remaining = until.saturating_sub(now_utc).max(0);
    let max = crate::profile::scale_secs(PAIRING_LOCKOUT_SECS);
    if remaining > max {
        // Gravado com o relógio adiantado: a espera máxima passa a contar de agora (nunca zera).
        let _ = set_app_config(conn, CONFIG_LOCKED_UNTIL, &now_utc.saturating_add(max).to_string(), now_utc);
        return max;
    }
    remaining
}

fn record_failed_pairing_attempt(
    conn: &Connection,
    keys: &DeviceKeys,
    local_device_id: &str,
    sender_id: &str,
    reason: &str,
    now_utc: i64,
) -> Option<i64> {
    let prev_count = get_app_config(conn, CONFIG_FAILED_COUNT)
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0);
    let next_count = prev_count + 1;
    let _ = set_app_config(conn, CONFIG_FAILED_COUNT, &next_count.to_string(), now_utc);

    let ac = local_anti_cheat_active(conn, now_utc);
    let _ = append_local_entry(
        conn,
        keys,
        local_device_id,
        now_utc,
        ac,
        JournalPayload::Attempt {
            entity_id: "pairing".to_string(),
            target: sender_id.to_string(),
            attempt_kind: "blocked".to_string(),
            at_utc: now_utc,
            detail: Some(format!("{reason} (tentativa {next_count}/{MAX_FAILED_PAIRING_ATTEMPTS})")),
        },
    );

    if next_count >= MAX_FAILED_PAIRING_ATTEMPTS {
        let lockout_secs = crate::profile::scale_secs(PAIRING_LOCKOUT_SECS);
        let locked_until = now_utc.saturating_add(lockout_secs);
        let _ = set_app_config(conn, CONFIG_LOCKED_UNTIL, &locked_until.to_string(), now_utc);
        let _ = set_app_config(conn, CONFIG_FAILED_COUNT, "0", now_utc);
        let _ = append_local_entry(
            conn,
            keys,
            local_device_id,
            now_utc,
            ac,
            JournalPayload::TamperEvent {
                at_utc: now_utc,
                tamper_kind: "pairing_lockout".to_string(),
                detail: format!("5 códigos de pareamento errados seguidos por {sender_id}"),
            },
        );
        let user = crate::vault::current_user();
        crate::vault::log_tamper(
            &user,
            now_utc,
            "pairing_lockout",
            &format!("5 tentativas inválidas de pareamento ({sender_id})"),
        );
        return Some(lockout_secs);
    }
    None
}

pub fn compute_pair_proof(
    auth_key: &[u8; 32],
    tag: &[u8],
    handshake_hash: &[u8],
    ed25519_public: &[u8; 32],
    client_nonce: &[u8; 16],
) -> [u8; 32] {
    let mut h = blake3::Hasher::new_keyed(auth_key);
    h.update(tag);
    h.update(b"\0");
    h.update(handshake_hash);
    h.update(ed25519_public);
    h.update(client_nonce);
    *h.finalize().as_bytes()
}

pub fn build_pair_sig_message(
    role_tag: &[u8],
    handshake_hash: &[u8],
    device_id: &str,
    proof: &[u8; 32],
) -> Vec<u8> {
    let mut msg = Vec::with_capacity(64 + device_id.len());
    msg.extend_from_slice(b"chronos-pair-v2\0");
    msg.extend_from_slice(role_tag);
    msg.extend_from_slice(b"\0");
    msg.extend_from_slice(handshake_hash);
    msg.extend_from_slice(device_id.as_bytes());
    msg.extend_from_slice(proof);
    msg
}

fn constant_time_eq_32(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut diff = 0u8;
    for i in 0..32 {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}

pub fn build_pair_init_request(
    parent_keys: &DeviceKeys,
    parent_device_id: &str,
    parent_display_name: &str,
    parent_listen_port: u16,
    handshake_hash: &[u8],
    pairing_code_raw: &str,
    group_key_state: &GroupKeyState,
    guardian_password_hash: &str,
) -> Result<PairInitRequest, SyncError> {
    let canonical_code = normalize_pairing_code(pairing_code_raw).ok_or_else(|| {
        SyncError::PairingInvalidCode(
            "Código de pareamento inválido (use o PIN de 8 dígitos ou as 6 palavras).".into(),
        )
    })?;
    let auth_key = derive_pairing_auth_key(&canonical_code);
    let mut client_nonce = [0u8; 16];
    getrandom::getrandom(&mut client_nonce)
        .map_err(|e| SyncError::Crypto(format!("falha no CSPRNG do nonce: {e}")))?;

    let parent_ed = parent_keys.ed25519_public_bytes();
    let parent_x = parent_keys.x25519_public_bytes();
    let proof_parent =
        compute_pair_proof(&auth_key, b"parent", handshake_hash, &parent_ed, &client_nonce);
    let sig_msg = build_pair_sig_message(b"parent", handshake_hash, parent_device_id, &proof_parent);
    let sig_parent = parent_keys.sign(&sig_msg);

    Ok(PairInitRequest {
        parent_device_id: parent_device_id.to_string(),
        parent_display_name: parent_display_name.to_string(),
        parent_platform: std::env::consts::OS.to_string(),
        parent_listen_port,
        parent_ed25519_public: parent_ed,
        parent_x25519_public: parent_x,
        client_nonce,
        proof_parent,
        sig_parent,
        group_key_bytes: *group_key_state.group_key.as_bytes(),
        key_epoch: group_key_state.key_epoch,
        guardian_password_hash: guardian_password_hash.to_string(),
        cloud_account: None,
        parent_now_utc: None,
    })
}

pub fn handle_pair_init_request(
    conn: &Connection,
    child_keys: &DeviceKeys,
    handshake_hash: &[u8],
    remote_x25519: Option<[u8; 32]>,
    remote_ip: Option<&str>,
    req: &PairInitRequest,
    group_key_path: &Path,
    now_utc: i64,
) -> Result<PairResponse, SyncError> {
    handle_pair_init_request_ex(conn, child_keys, handshake_hash, remote_x25519, remote_ip, req, group_key_path, now_utc, false)
}

/// Como [`handle_pair_init_request`]; com `defer_cloud_switch` a conta de nuvem do pai NÃO é gravada aqui: quem chama
/// grava depois de deixar o convite dos irmãos na nuvem antiga (PARENTAL-GROUP-JOIN).
#[allow(clippy::too_many_arguments)]
pub fn handle_pair_init_request_ex(
    conn: &Connection,
    child_keys: &DeviceKeys,
    handshake_hash: &[u8],
    remote_x25519: Option<[u8; 32]>,
    remote_ip: Option<&str>,
    req: &PairInitRequest,
    group_key_path: &Path,
    now_utc: i64,
    defer_cloud_switch: bool,
) -> Result<PairResponse, SyncError> {
    let local_device_id = local_device_id_from_conn(conn);

    let lock_rem = pairing_lockout_remaining_secs(conn, now_utc);
    if lock_rem > 0 {
        return Ok(PairResponse::Rejected {
            code: "LOCKED_OUT".to_string(),
            message: format!(
                "Muitas tentativas inválidas. Aguarde {} min e {} s para tentar novamente.",
                lock_rem / 60,
                lock_rem % 60
            ),
            retry_after_secs: Some(lock_rem),
        });
    }

    if child_mode_refused(conn, now_utc) {
        return Ok(PairResponse::Rejected {
            code: "ANTI_CHEAT_ACTIVE".to_string(),
            message: PAIR_AS_CHILD_REFUSED.into(),
            retry_after_secs: None,
        });
    }

    if let Some(rx) = remote_x25519 {
        if rx != req.parent_x25519_public {
            return Ok(PairResponse::Rejected {
                code: "KEY_MISMATCH".to_string(),
                message: "Chave X25519 do responsável não confere com a sessão Noise.".into(),
                retry_after_secs: None,
            });
        }
    }

    let raw_session = get_app_config(conn, CONFIG_ACTIVE_SESSION).unwrap_or_default();
    if raw_session.trim().is_empty() {
        let locked = record_failed_pairing_attempt(
            conn,
            child_keys,
            &local_device_id,
            &req.parent_device_id,
            "nenhuma sessão de pareamento ativa",
            now_utc,
        );
        return Ok(PairResponse::Rejected {
            code: "NO_ACTIVE_SESSION".to_string(),
            message: "Pareamento não está aberto neste dispositivo filho.".into(),
            retry_after_secs: locked,
        });
    }

    let mut session: ActivePairingSession = match serde_json::from_str(&raw_session) {
        Ok(s) => s,
        Err(_) => {
            return Ok(PairResponse::Rejected {
                code: "INVALID_SESSION".to_string(),
                message: "Sessão de pareamento inválida.".into(),
                retry_after_secs: None,
            });
        }
    };

    if session.used {
        let locked = record_failed_pairing_attempt(
            conn,
            child_keys,
            &local_device_id,
            &req.parent_device_id,
            "código de pareamento já utilizado",
            now_utc,
        );
        return Ok(PairResponse::Rejected {
            code: "ALREADY_USED".to_string(),
            message: "Este código de pareamento já foi usado. Gere um novo código.".into(),
            retry_after_secs: locked,
        });
    }

    if now_utc > session.expires_at_utc {
        let locked = record_failed_pairing_attempt(
            conn,
            child_keys,
            &local_device_id,
            &req.parent_device_id,
            "código de pareamento expirado",
            now_utc,
        );
        return Ok(PairResponse::Rejected {
            code: "EXPIRED".to_string(),
            message: "Código de pareamento expirado (validade de 10 minutos). Gere um novo.".into(),
            retry_after_secs: locked,
        });
    }

    let auth_key = derive_pairing_auth_key(&session.pin_code);
    let expected_proof = compute_pair_proof(
        &auth_key,
        b"parent",
        handshake_hash,
        &req.parent_ed25519_public,
        &req.client_nonce,
    );

    if !constant_time_eq_32(&expected_proof, &req.proof_parent) {
        let locked = record_failed_pairing_attempt(
            conn,
            child_keys,
            &local_device_id,
            &req.parent_device_id,
            "código de pareamento incorreto",
            now_utc,
        );
        let msg = if let Some(secs) = locked {
            format!(
                "Código incorreto. 5 erros seguidos — bloqueado por {} min.",
                secs / 60
            )
        } else {
            "Código de pareamento incorreto.".to_string()
        };
        return Ok(PairResponse::Rejected {
            code: "INVALID_CODE".to_string(),
            message: msg,
            retry_after_secs: locked,
        });
    }

    // Verifica assinatura Ed25519 e dados da chave de grupo/senha
    let parent_keys = PeerPublicKeys {
        ed25519_public: req.parent_ed25519_public,
        x25519_public: req.parent_x25519_public,
    };
    let vk: VerifyingKey = parent_keys.verifying_key()?;
    let sig_msg = build_pair_sig_message(
        b"parent",
        handshake_hash,
        &req.parent_device_id,
        &req.proof_parent,
    );
    let sig = Signature::from_bytes(&req.sig_parent);
    if vk.verify_strict(&sig_msg, &sig).is_err() {
        return Ok(PairResponse::Rejected {
            code: "INVALID_SIGNATURE".to_string(),
            message: "Assinatura do dispositivo responsável inválida.".into(),
            retry_after_secs: None,
        });
    }
    if req.key_epoch == 0 || !req.guardian_password_hash.starts_with("pbkdf2-sha256:") {
        return Ok(PairResponse::Rejected {
            code: "INVALID_PAYLOAD".to_string(),
            message: "Chave de grupo ou senha do responsável inválida.".into(),
            retry_after_secs: None,
        });
    }

    // Consome a sessão de uso único imediatamente e zera falhas
    session.used = true;
    set_app_config(conn, CONFIG_ACTIVE_SESSION, "", now_utc)?;
    set_app_config(conn, CONFIG_ACTIVE_QR, "", now_utc)?;
    set_app_config(conn, CONFIG_FAILED_COUNT, "0", now_utc)?;
    set_app_config(conn, CONFIG_LOCKED_UNTIL, "0", now_utc)?;

    let parent_addr = remote_ip
        .filter(|ip| !ip.trim().is_empty() && req.parent_listen_port > 0)
        .map(|ip| format!("{ip}:{}", req.parent_listen_port));

    register_paired_device_full(
        conn,
        &req.parent_device_id,
        &req.parent_display_name,
        "PARENT",
        &req.parent_platform,
        parent_addr.as_deref(),
        &parent_keys,
        now_utc,
    )?;

    // PARENTAL-GROUP-JOIN: irmãos do grupo "Meus aparelhos" lidos ANTES de virar parental.
    let group_siblings = super::pgj::collect_group_siblings(conn);
    let group_state = GroupKeyState {
        group_key: super::keys::GroupKey::from_bytes(req.group_key_bytes),
        key_epoch: req.key_epoch,
    };
    group_state.save_at(group_key_path)?;
    store_parent_guardian_password_hash(conn, &req.parent_device_id, &req.guardian_password_hash)?;
    set_app_config(conn, "is_paired", "true", now_utc)?;
    set_app_config(conn, "app_mode", "PARENTAL", now_utc)?;
    set_app_config(conn, "device_role", "CHILD", now_utc)?;
    if let Some(ref account) = req.cloud_account.as_ref().filter(|_| !defer_cloud_switch) {
        // O filho passa a usar a nuvem do responsável (guardada só no serviço com privilégio;
        // qualquer cópia antiga no usuário é apagada).
        let _ = super::cloud::save_cloud_account_for_mode(conn, group_key_path, account, now_utc);
    }
    // S3-1 / S31-9: usa a hora do responsável (nunca o relógio do filho) como marco inicial
    // para superar contas publicadas no diário do pai antes deste pareamento.
    super::cloud::record_pairing_account_revision(conn, req.parent_now_utc, now_utc)?;
    let _ = super::merge::clear_left_parental_peer_hash(conn, &req.parent_x25519_public);

    let child_ed = child_keys.ed25519_public_bytes();
    let child_x = child_keys.x25519_public_bytes();
    let proof_child =
        compute_pair_proof(&auth_key, b"child", handshake_hash, &child_ed, &req.client_nonce);
    let child_sig_msg =
        build_pair_sig_message(b"child", handshake_hash, &local_device_id, &proof_child);
    let sig_child = child_keys.sign(&child_sig_msg);

    Ok(PairResponse::Accepted {
        child_device_id: local_device_id,
        child_display_name: local_display_name(),
        child_platform: std::env::consts::OS.to_string(),
        child_ed25519_public: child_ed,
        child_x25519_public: child_x,
        proof_child,
        sig_child,
        group_siblings,
    })
}

pub fn verify_pair_accepted_response(
    handshake_hash: &[u8],
    remote_x25519: Option<[u8; 32]>,
    expected_child_id: Option<&str>,
    expected_child_keys: Option<&PeerPublicKeys>,
    pairing_code_raw: &str,
    client_nonce: &[u8; 16],
    resp: &PairResponse,
) -> Result<(String, String, String, PeerPublicKeys), SyncError> {
    match resp {
        PairResponse::Rejected {
            code,
            message,
            retry_after_secs,
        } => match code.as_str() {
            "LOCKED_OUT" => Err(SyncError::PairingLockedOut {
                retry_after_secs: retry_after_secs.unwrap_or(PAIRING_LOCKOUT_SECS),
            }),
            "EXPIRED" => Err(SyncError::PairingExpired(message.clone())),
            _ => Err(SyncError::PairingInvalidCode(message.clone())),
        },
        PairResponse::Accepted {
            child_device_id,
            child_display_name,
            child_platform,
            child_ed25519_public,
            child_x25519_public,
            proof_child,
            sig_child,
            ..
        } => {
            if let Some(exp_id) = expected_child_id {
                if exp_id != child_device_id {
                    return Err(SyncError::DeviceIdMismatch {
                        expected: exp_id.to_string(),
                        got: child_device_id.clone(),
                    });
                }
            }
            if let Some(rx) = remote_x25519 {
                if rx != *child_x25519_public {
                    return Err(SyncError::Crypto(
                        "chave X25519 do filho não confere com a sessão Noise".into(),
                    ));
                }
            }
            if let Some(exp_keys) = expected_child_keys {
                if exp_keys.ed25519_public != *child_ed25519_public
                    || exp_keys.x25519_public != *child_x25519_public
                {
                    return Err(SyncError::Crypto(
                        "chaves públicas do filho não conferem com o QR lido".into(),
                    ));
                }
            }

            let canonical_code = normalize_pairing_code(pairing_code_raw).ok_or_else(|| {
                SyncError::PairingInvalidCode("código de pareamento inválido".into())
            })?;
            let auth_key = derive_pairing_auth_key(&canonical_code);
            let expected_proof = compute_pair_proof(
                &auth_key,
                b"child",
                handshake_hash,
                child_ed25519_public,
                client_nonce,
            );
            if !constant_time_eq_32(&expected_proof, proof_child) {
                return Err(SyncError::Crypto(
                    "prova de pareamento do filho inválida".into(),
                ));
            }

            let child_keys = PeerPublicKeys {
                ed25519_public: *child_ed25519_public,
                x25519_public: *child_x25519_public,
            };
            let vk = child_keys.verifying_key()?;
            let sig_msg = build_pair_sig_message(
                b"child",
                handshake_hash,
                child_device_id,
                proof_child,
            );
            let sig = Signature::from_bytes(sig_child);
            vk.verify_strict(&sig_msg, &sig).map_err(|_| {
                SyncError::Crypto("assinatura do dispositivo filho inválida".into())
            })?;

            Ok((
                child_device_id.clone(),
                child_display_name.clone(),
                child_platform.clone(),
                child_keys,
            ))
        }
    }
}

pub fn hex_encode_slice(bytes: &[u8]) -> String {
    encode_hex(bytes)
}

pub fn hex_decode_slice(s: &str) -> Result<Vec<u8>, SyncError> {
    decode_hex_vec(s).map_err(SyncError::Serialization)
}
