//! MULTI M3-4: convite da Família por link + código, sem servidor (spec 2026-12-16-multi-m3-familia.md).
use std::path::Path;

use ed25519_dalek::{Signature, Verifier};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use super::cloud::account::CloudAccount;
use super::journal::{decode_hex_vec, encode_hex};
use super::keys::{DeviceKeys, GroupKey, GroupKeyState, PeerPublicKeys};
use super::merge::{
    clear_left_parental_peer_hash, local_app_mode, local_device_id_from_conn, prepare_parental_rules_resend,
    register_paired_device_full,
};
use super::packet::{open_blob, seal_blob};
use super::people::{ROLE_DEPENDENT, ROLE_GUARDIAN};
use super::pgj::SiblingInfo;
use super::registry::derive_password_key;
use super::SyncError;

pub const INVITE_TTL_SECS: i64 = 15 * 60;
pub const LINK_PREFIX: &str = "chronos-invite:v1:";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InviteError {
    Malformed,
    WrongCode,
    Expired,
    Locked,
    AlreadyParental,
    AntiCheatActive,
    PersonNotFound,
    NotPending,
    NeedsGuardianPassword,
    /// M3-5b: quem entra como responsável digita a própria senha.
    NeedsOwnPassword,
    /// M3-4b: Anti-Burla no pai de desktop — a senha do responsável libera a nuvem do Guard só para este convite.
    NeedsPasswordForGuardCloud,
    /// M3-5b: aparelho com irmãos ativos no "Meus aparelhos" não entra como responsável.
    GuardianHasSiblings,
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedInvite {
    pub invite_id: String,
    pub link: String,
    pub code: String,
    pub expires_at_utc: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvitePayload {
    pub invite_id: String,
    pub invite_key_hex: String,
    pub parent_device_id: String,
    pub parent_display_name: String,
    pub parent_platform: String,
    pub parent_ed25519_public_hex: String,
    pub parent_x25519_public_hex: String,
    pub role: String,
    pub person_name: String,
    pub cloud_account: CloudAccount,
    pub expires_at_utc: i64,
}

#[derive(Debug, Clone)]
pub struct JoinSubmission {
    pub file: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IngestOutcome {
    New,
    Ignored,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinRequestView {
    pub invite_id: String,
    pub device_id: String,
    pub display_name: String,
    pub platform: String,
    pub kind: String,
    pub person_id: Option<String>,
    pub person_name: String,
    pub role: String,
    pub requested_at_utc: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinedInfo {
    pub parental_invite: super::pgj::ParentalInvite,
    pub cloud_account: CloudAccount,
    pub has_siblings: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChildOutcome {
    Joined(Box<JoinedInfo>),
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildPending {
    pub invite_id: String,
    pub parent_display_name: String,
    pub person_name: String,
    pub role: String,
    pub expires_at_utc: i64,
}

pub fn join_file(invite_id: &str) -> String {
    format!("join-{invite_id}.chronos")
}

pub fn answer_file(invite_id: &str) -> String {
    format!("joined-{invite_id}.chronos")
}

impl InviteError {
    pub fn message(&self) -> String {
        match self {
            InviteError::Malformed => "Link de convite inválido. Copie o link inteiro de novo.".into(),
            InviteError::WrongCode => "Código ou link incorretos.".into(),
            InviteError::Expired => "Este convite venceu. Peça um convite novo.".into(),
            InviteError::Locked => "Muitas tentativas com este link. Peça um convite novo.".into(),
            InviteError::AlreadyParental => "Este aparelho já está no controle parental.".into(),
            InviteError::AntiCheatActive => super::pairing::PAIR_AS_CHILD_REFUSED.into(),
            InviteError::PersonNotFound => "Escolha a pessoa da família antes de convidar.".into(),
            InviteError::NotPending => "Este convite não está mais aguardando.".into(),
            InviteError::NeedsGuardianPassword => "Defina a senha do responsável antes de convidar.".into(),
            InviteError::NeedsPasswordForGuardCloud => {
                "Com o Anti-Burla ligado, digite a senha do responsável para liberar a nuvem só para este convite.".into()
            }
            InviteError::NeedsOwnPassword => "Crie a sua senha de responsável (pelo menos 4 caracteres).".into(),
            InviteError::GuardianHasSiblings => {
                "Saia do grupo \"Meus aparelhos\" antes de entrar na família como responsável.".into()
            }
            InviteError::Other(m) => m.clone(),
        }
    }
}

impl From<SyncError> for InviteError {
    fn from(e: SyncError) -> Self {
        InviteError::Other(e.to_string())
    }
}

impl From<InviteError> for SyncError {
    fn from(e: InviteError) -> Self {
        SyncError::Serialization(e.message())
    }
}

impl From<rusqlite::Error> for InviteError {
    fn from(e: rusqlite::Error) -> Self {
        InviteError::Other(e.to_string())
    }
}

const ENVELOPE_VERSION: u8 = 1;
const HEADER_LEN: usize = 1 + 16 + 16 + 4 + 8;
const MAX_CODE_ATTEMPTS: i64 = 5;
/// Pedido recebido continua aprovável por até 1 dia depois do vencimento do convite.
const ANSWER_GRACE_SECS: i64 = 24 * 3600;
const CFG_CHILD_PENDING: &str = "family_invite_pending";
const CFG_ATTEMPTS_PREFIX: &str = "family_invite_attempts:";
const JOIN_DOMAIN: &[u8] = b"chronos-m34-join-v1\0";
const ANSWER_DOMAIN: &[u8] = b"chronos-m34-answer-v1\0";

fn link_kdf_iterations() -> u32 {
    if cfg!(test) {
        1_000
    } else {
        600_000
    }
}

pub fn ensure_schema(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS family_invites (
            invite_id TEXT PRIMARY KEY,
            invite_key_hex TEXT NOT NULL,
            person_id TEXT,
            role TEXT NOT NULL,
            created_at_utc INTEGER NOT NULL,
            expires_at_utc INTEGER NOT NULL,
            state TEXT NOT NULL DEFAULT 'PENDING',
            req_json TEXT,
            requested_at_utc INTEGER,
            answer_hex TEXT,
            answer_published INTEGER NOT NULL DEFAULT 0
        );",
    )
}

fn random<const N: usize>() -> Result<[u8; N], InviteError> {
    let mut b = [0u8; N];
    getrandom::getrandom(&mut b).map_err(|e| InviteError::Other(format!("falha no gerador aleatório: {e}")))?;
    Ok(b)
}

fn random_code() -> Result<String, InviteError> {
    loop {
        let n = u32::from_be_bytes(random::<4>()?);
        // Sem viés: descarta o resto que não fecha um múltiplo de 10^8.
        if n < 4_200_000_000 {
            return Ok(format!("{:08}", n % 100_000_000));
        }
    }
}

fn normalize_code(code: &str) -> Option<String> {
    let digits: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
    let others = code.chars().any(|c| !c.is_ascii_digit() && !c.is_whitespace() && c != '-' && c != '.');
    (digits.len() == 8 && !others).then_some(digits)
}

fn key32(hex: &str) -> Result<[u8; 32], InviteError> {
    decode_hex_vec(hex).ok().and_then(|v| v.try_into().ok()).ok_or(InviteError::Malformed)
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn b64url_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        let chars = chunk.len() + 1;
        for i in 0..chars {
            out.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

fn b64url_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut bits = 0;
    for c in s.bytes() {
        let v = B64.iter().position(|&b| b == c)? as u32;
        acc = acc << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits & 0xff) as u8);
        }
    }
    // Sobra de bits só pode ser enchimento zerado (4 ou 2 bits).
    (bits < 6 && acc & ((1 << bits) - 1) == 0).then_some(out)
}

struct Envelope {
    invite_id: String,
    salt: [u8; 16],
    iterations: u32,
    expires_at_utc: i64,
    sealed: Vec<u8>,
}

fn parse_link(link: &str) -> Result<Envelope, InviteError> {
    let body = link.trim().strip_prefix(LINK_PREFIX).ok_or(InviteError::Malformed)?;
    let raw = b64url_decode(body.trim()).ok_or(InviteError::Malformed)?;
    if raw.len() <= HEADER_LEN || raw[0] != ENVELOPE_VERSION {
        return Err(InviteError::Malformed);
    }
    let iterations = u32::from_be_bytes(raw[33..37].try_into().unwrap());
    if !(1..=5_000_000).contains(&iterations) {
        return Err(InviteError::Malformed);
    }
    Ok(Envelope {
        invite_id: encode_hex(&raw[1..17]),
        salt: raw[17..33].try_into().unwrap(),
        iterations,
        expires_at_utc: i64::from_be_bytes(raw[37..45].try_into().unwrap()),
        sealed: raw[HEADER_LEN..].to_vec(),
    })
}

fn local_cfg(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM app_config WHERE key = ?1", [key], |r| r.get::<_, String>(0)).ok()
}

fn set_local_cfg(conn: &Connection, key: &str, value: &str, now_utc: i64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
        rusqlite::params![key, value, now_utc],
    )
    .map(|_| ())
}

fn del_local_cfg(conn: &Connection, key: &str) {
    let _ = conn.execute("DELETE FROM app_config WHERE key = ?1", [key]);
}

pub fn create_invite(
    conn: &Connection,
    parent_keys: &DeviceKeys,
    account: &CloudAccount,
    person_id: Option<&str>,
    role: &str,
    now_utc: i64,
) -> Result<CreatedInvite, InviteError> {
    let seal = |payload: &InvitePayload, code: &str| {
        let mut p = payload.clone();
        p.cloud_account = account.clone();
        seal_invite_link(&p, code)
    };
    create_invite_sealed_by(conn, parent_keys, person_id, role, now_utc, &seal)
}

/// M3-4b: cria o convite, mas quem cifra o link (e põe a conta da nuvem) é `seal`.
pub fn create_invite_sealed_by(
    conn: &Connection,
    parent_keys: &DeviceKeys,
    person_id: Option<&str>,
    role: &str,
    now_utc: i64,
    seal: &dyn Fn(&InvitePayload, &str) -> Result<String, InviteError>,
) -> Result<CreatedInvite, InviteError> {
    ensure_schema(conn)?;
    let (person_id, person_name) = match role {
        ROLE_DEPENDENT => {
            let pid = person_id.filter(|p| !p.trim().is_empty()).ok_or(InviteError::PersonNotFound)?;
            let name: String = conn
                .query_row(
                    "SELECT name FROM family_people WHERE person_id = ?1 AND role = ?2",
                    rusqlite::params![pid, ROLE_DEPENDENT],
                    |r| r.get(0),
                )
                .map_err(|_| InviteError::PersonNotFound)?;
            (Some(pid.to_string()), name)
        }
        // M3-5b: corresponsável pode vir ligado a uma pessoa RESPONSAVEL (criada antes) ou sem pessoa.
        ROLE_GUARDIAN => match person_id.filter(|p| !p.trim().is_empty()) {
            None => (None, String::new()),
            Some(pid) => {
                let name: String = conn
                    .query_row(
                        "SELECT name FROM family_people WHERE person_id = ?1 AND role = ?2",
                        rusqlite::params![pid, ROLE_GUARDIAN],
                        |r| r.get(0),
                    )
                    .map_err(|_| InviteError::PersonNotFound)?;
                (Some(pid.to_string()), name)
            }
        },
        _ => return Err(InviteError::Other("papel inválido".into())),
    };
    let id = random::<16>()?;
    let invite_key = random::<32>()?;
    let code = random_code()?;
    let expires_at_utc = now_utc + INVITE_TTL_SECS;
    let invite_id = encode_hex(&id);
    let payload = InvitePayload {
        invite_id: invite_id.clone(),
        invite_key_hex: encode_hex(&invite_key),
        parent_device_id: local_device_id_from_conn(conn),
        parent_display_name: super::registry::local_name(conn),
        parent_platform: std::env::consts::OS.to_string(),
        parent_ed25519_public_hex: encode_hex(&parent_keys.ed25519_public_bytes()),
        parent_x25519_public_hex: encode_hex(&parent_keys.x25519_public_bytes()),
        role: role.to_string(),
        person_name,
        cloud_account: CloudAccount::default(),
        expires_at_utc,
    };
    let link = seal(&payload, &code)?;
    // Convites velhos que ninguém usou somem depois de 1 semana.
    conn.execute(
        "DELETE FROM family_invites WHERE state IN ('PENDING', 'REJECTED') AND expires_at_utc < ?1",
        [now_utc - 7 * 24 * 3600],
    )?;
    conn.execute(
        "INSERT INTO family_invites (invite_id, invite_key_hex, person_id, role, created_at_utc, expires_at_utc, state)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'PENDING')",
        rusqlite::params![invite_id, payload.invite_key_hex, person_id, role, now_utc, expires_at_utc],
    )?;
    Ok(CreatedInvite { invite_id, link, code, expires_at_utc })
}


/// M3-4b: cifra o link do convite com o código (sal novo). Usado no app e no Guard.
pub fn seal_invite_link(payload: &InvitePayload, code: &str) -> Result<String, InviteError> {
    let id: [u8; 16] = decode_hex_vec(&payload.invite_id)
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or(InviteError::Malformed)?;
    key32(&payload.invite_key_hex)?;
    let code = normalize_code(code).ok_or(InviteError::WrongCode)?;
    let expires_at_utc = payload.expires_at_utc;
    let salt = random::<16>()?;
    let iterations = link_kdf_iterations();
    let plain = serde_json::to_vec(payload).map_err(|e| InviteError::Other(e.to_string()))?;
    let link_key = derive_password_key(&code, &salt, iterations);
    let sealed = seal_blob(&GroupKey::from_bytes(link_key), 1, &plain)?;
    let mut raw = Vec::with_capacity(HEADER_LEN + sealed.len());
    raw.push(ENVELOPE_VERSION);
    raw.extend_from_slice(&id);
    raw.extend_from_slice(&salt);
    raw.extend_from_slice(&iterations.to_be_bytes());
    raw.extend_from_slice(&expires_at_utc.to_be_bytes());
    raw.extend_from_slice(&sealed);
    Ok(format!("{LINK_PREFIX}{}", b64url_encode(&raw)))
}

pub fn open_link(link: &str, code: &str, now_utc: i64) -> Result<InvitePayload, InviteError> {
    let env = parse_link(link)?;
    if now_utc > env.expires_at_utc {
        return Err(InviteError::Expired);
    }
    let code = normalize_code(code).ok_or(InviteError::WrongCode)?;
    let key = derive_password_key(&code, &env.salt, env.iterations);
    let (_, plain) = open_blob(&GroupKey::from_bytes(key), &env.sealed).map_err(|_| InviteError::WrongCode)?;
    let payload: InvitePayload = serde_json::from_slice(&plain).map_err(|_| InviteError::Malformed)?;
    if payload.invite_id != env.invite_id || payload.expires_at_utc != env.expires_at_utc {
        return Err(InviteError::Malformed);
    }
    key32(&payload.invite_key_hex)?;
    if now_utc > payload.expires_at_utc {
        return Err(InviteError::Expired);
    }
    Ok(payload)
}

#[derive(Serialize, Deserialize)]
struct SignedBody {
    body: String,
    sig: String,
}

fn seal_signed(domain: &[u8], keys: &DeviceKeys, invite_key: [u8; 32], body: String) -> Result<Vec<u8>, InviteError> {
    let mut msg = domain.to_vec();
    msg.extend_from_slice(body.as_bytes());
    let signed = SignedBody { sig: encode_hex(&keys.sign(&msg)), body };
    let json = serde_json::to_vec(&signed).map_err(|e| InviteError::Other(e.to_string()))?;
    Ok(seal_blob(&GroupKey::from_bytes(invite_key), 1, &json)?)
}

/// Abre e devolve o corpo; `ed25519_public` confere a assinatura (`None` = o corpo traz a própria chave).
fn open_signed(domain: &[u8], invite_key: [u8; 32], bytes: &[u8]) -> Result<(String, [u8; 64]), InviteError> {
    let (_, plain) = open_blob(&GroupKey::from_bytes(invite_key), bytes).map_err(|_| InviteError::Malformed)?;
    let signed: SignedBody = serde_json::from_slice(&plain).map_err(|_| InviteError::Malformed)?;
    let sig: [u8; 64] = decode_hex_vec(&signed.sig).ok().and_then(|v| v.try_into().ok()).ok_or(InviteError::Malformed)?;
    let _ = domain;
    Ok((signed.body, sig))
}

fn verify_sig(domain: &[u8], body: &str, sig: &[u8; 64], ed25519_public: [u8; 32]) -> Result<(), InviteError> {
    let keys = PeerPublicKeys { ed25519_public, x25519_public: [0u8; 32] };
    let mut msg = domain.to_vec();
    msg.extend_from_slice(body.as_bytes());
    keys.verifying_key()
        .map_err(|_| InviteError::Malformed)?
        .verify(&msg, &Signature::from_bytes(sig))
        .map_err(|_| InviteError::Malformed)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct JoinRequest {
    invite_id: String,
    device_id: String,
    display_name: String,
    platform: String,
    kind: String,
    ed25519_public_hex: String,
    x25519_public_hex: String,
    #[serde(default)]
    siblings: Vec<SiblingInfo>,
    /// M3-5b: senha própria de quem entra como responsável (hash PBKDF2); vazio no dependente.
    #[serde(default)]
    guardian_password_hash: String,
    created_at_utc: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct JoinAnswer {
    invite_id: String,
    child_device_id: String,
    approved: bool,
    #[serde(default)]
    group_key_hex: String,
    #[serde(default)]
    key_epoch: u64,
    #[serde(default)]
    guardian_password_hash: String,
    /// M3-5b: retrato da família para o corresponsável que entra.
    #[serde(default)]
    family: Option<super::family_sync::FamilySnapshot>,
    created_at_utc: i64,
}

#[derive(Serialize, Deserialize)]
struct StoredPending {
    payload: InvitePayload,
    child_device_id: String,
    submitted_at_utc: i64,
    #[serde(default)]
    own_guardian_password_hash: String,
}

fn load_pending(conn: &Connection) -> Option<StoredPending> {
    local_cfg(conn, CFG_CHILD_PENDING).filter(|s| !s.is_empty()).and_then(|s| serde_json::from_str(&s).ok())
}

pub fn child_accept_with_password(
    conn: &Connection,
    child_keys: &DeviceKeys,
    link: &str,
    code: &str,
    own_guardian_password: Option<&str>,
    now_utc: i64,
) -> Result<JoinSubmission, InviteError> {
    if local_app_mode(conn).eq_ignore_ascii_case("PARENTAL") {
        return Err(InviteError::AlreadyParental);
    }
    if super::pairing::child_mode_refused(conn, now_utc) {
        return Err(InviteError::AntiCheatActive);
    }
    let env = parse_link(link)?;
    let attempts_key = format!("{CFG_ATTEMPTS_PREFIX}{}", env.invite_id);
    let attempts: i64 = local_cfg(conn, &attempts_key).and_then(|v| v.parse().ok()).unwrap_or(0);
    if attempts >= MAX_CODE_ATTEMPTS {
        return Err(InviteError::Locked);
    }
    let payload = match open_link(link, code, now_utc) {
        Ok(p) => p,
        Err(InviteError::WrongCode) => {
            set_local_cfg(conn, &attempts_key, &(attempts + 1).to_string(), now_utc)?;
            return Err(InviteError::WrongCode);
        }
        Err(e) => return Err(e),
    };
    del_local_cfg(conn, &attempts_key);
    let as_guardian = payload.role == ROLE_GUARDIAN;
    let own_hash = if as_guardian {
        let pass = own_guardian_password.map(str::trim).filter(|p| !p.is_empty()).ok_or(InviteError::NeedsOwnPassword)?;
        if !super::pgj::collect_group_siblings(conn).is_empty() {
            return Err(InviteError::GuardianHasSiblings);
        }
        super::auth::hash_guardian_password(pass).map_err(|_| InviteError::NeedsOwnPassword)?
    } else {
        String::new()
    };
    let device_id = local_device_id_from_conn(conn);
    let req = JoinRequest {
        invite_id: payload.invite_id.clone(),
        device_id: device_id.clone(),
        display_name: super::registry::local_name(conn),
        platform: std::env::consts::OS.to_string(),
        kind: super::registry::local_kind(conn),
        ed25519_public_hex: encode_hex(&child_keys.ed25519_public_bytes()),
        x25519_public_hex: encode_hex(&child_keys.x25519_public_bytes()),
        siblings: if as_guardian { Vec::new() } else { super::pgj::collect_group_siblings(conn) },
        guardian_password_hash: own_hash.clone(),
        created_at_utc: now_utc,
    };
    let body = serde_json::to_string(&req).map_err(|e| InviteError::Other(e.to_string()))?;
    let bytes = seal_signed(JOIN_DOMAIN, child_keys, key32(&payload.invite_key_hex)?, body)?;
    let file = join_file(&payload.invite_id);
    let stored = StoredPending {
        payload,
        child_device_id: device_id,
        submitted_at_utc: now_utc,
        own_guardian_password_hash: own_hash,
    };
    let json = serde_json::to_string(&stored).map_err(|e| InviteError::Other(e.to_string()))?;
    set_local_cfg(conn, CFG_CHILD_PENDING, &json, now_utc)?;
    Ok(JoinSubmission { file, bytes })
}

pub fn child_accept(
    conn: &Connection,
    child_keys: &DeviceKeys,
    link: &str,
    code: &str,
    now_utc: i64,
) -> Result<JoinSubmission, InviteError> {
    child_accept_with_password(conn, child_keys, link, code, None, now_utc)
}

pub fn child_pending(conn: &Connection) -> Option<ChildPending> {
    load_pending(conn).map(|p| ChildPending {
        invite_id: p.payload.invite_id,
        parent_display_name: p.payload.parent_display_name,
        person_name: p.payload.person_name,
        role: p.payload.role,
        expires_at_utc: p.payload.expires_at_utc,
    })
}

/// Conta de nuvem do pai que o filho usa para mandar o pedido e esperar a resposta.
pub fn child_pending_account(conn: &Connection) -> Option<CloudAccount> {
    load_pending(conn).map(|p| p.payload.cloud_account)
}

pub fn child_cancel(conn: &Connection) {
    del_local_cfg(conn, CFG_CHILD_PENDING);
}

pub fn parent_ingest_request(
    conn: &Connection,
    invite_id: &str,
    bytes: &[u8],
    now_utc: i64,
) -> Result<IngestOutcome, InviteError> {
    ensure_schema(conn)?;
    let row: Option<(String, String, i64)> = conn
        .query_row(
            "SELECT invite_key_hex, state, expires_at_utc FROM family_invites WHERE invite_id = ?1",
            [invite_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok();
    let Some((key_hex, state, expires_at)) = row else {
        return Err(InviteError::NotPending);
    };
    if state != "PENDING" || now_utc > expires_at {
        return Ok(IngestOutcome::Ignored);
    }
    let (body, sig) = open_signed(JOIN_DOMAIN, key32(&key_hex)?, bytes)?;
    let req: JoinRequest = serde_json::from_str(&body).map_err(|_| InviteError::Malformed)?;
    verify_sig(JOIN_DOMAIN, &body, &sig, key32(&req.ed25519_public_hex)?)?;
    key32(&req.x25519_public_hex)?;
    if req.invite_id != invite_id || req.device_id.trim().is_empty() {
        return Err(InviteError::Malformed);
    }
    let changed = conn.execute(
        "UPDATE family_invites SET state = 'REQUESTED', req_json = ?2, requested_at_utc = ?3
         WHERE invite_id = ?1 AND state = 'PENDING'",
        rusqlite::params![invite_id, body, now_utc],
    )?;
    Ok(if changed == 1 { IngestOutcome::New } else { IngestOutcome::Ignored })
}

/// Convites ainda à espera de um pedido (o pai procura `join-<id>` na nuvem só para estes).
pub fn open_invite_ids(conn: &Connection, now_utc: i64) -> Vec<String> {
    if ensure_schema(conn).is_err() {
        return Vec::new();
    }
    let Ok(mut st) =
        conn.prepare("SELECT invite_id FROM family_invites WHERE state = 'PENDING' AND expires_at_utc >= ?1")
    else {
        return Vec::new();
    };
    st.query_map([now_utc], |r| r.get::<_, String>(0)).map(|rows| rows.flatten().collect()).unwrap_or_default()
}

pub fn pending_requests(conn: &Connection, now_utc: i64) -> Vec<JoinRequestView> {
    if ensure_schema(conn).is_err() {
        return Vec::new();
    }
    let Ok(mut st) = conn.prepare(
        "SELECT i.invite_id, i.req_json, i.person_id, COALESCE(p.name, ''), i.role, COALESCE(i.requested_at_utc, 0)
         FROM family_invites i LEFT JOIN family_people p ON p.person_id = i.person_id
         WHERE i.state = 'REQUESTED' AND i.expires_at_utc + ?1 >= ?2
         ORDER BY i.requested_at_utc",
    ) else {
        return Vec::new();
    };
    let rows = st.query_map(rusqlite::params![ANSWER_GRACE_SECS, now_utc], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, i64>(5)?,
        ))
    });
    let Ok(rows) = rows else { return Vec::new() };
    rows.flatten()
        .filter_map(|(invite_id, req_json, person_id, person_name, role, at)| {
            let req: JoinRequest = serde_json::from_str(&req_json).ok()?;
            Some(JoinRequestView {
                invite_id,
                device_id: req.device_id,
                display_name: req.display_name,
                platform: req.platform,
                kind: req.kind,
                person_id,
                person_name,
                role,
                requested_at_utc: at,
            })
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub fn parent_answer(
    conn: &Connection,
    parent_keys: &DeviceKeys,
    group: &GroupKeyState,
    guardian_password_hash: &str,
    invite_id: &str,
    approve: bool,
    name: &str,
    now_utc: i64,
) -> Result<(String, Vec<u8>), InviteError> {
    ensure_schema(conn)?;
    let row: Option<(String, String, i64, Option<String>, String, Option<String>)> = conn
        .query_row(
            "SELECT invite_key_hex, state, expires_at_utc, person_id, role, req_json FROM family_invites WHERE invite_id = ?1",
            [invite_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
        )
        .ok();
    let Some((key_hex, state, expires_at, person_id, role, Some(req_json))) = row else {
        return Err(InviteError::NotPending);
    };
    if state != "REQUESTED" {
        return Err(InviteError::NotPending);
    }
    if now_utc > expires_at + ANSWER_GRACE_SECS {
        return Err(InviteError::Expired);
    }
    let as_guardian = role == ROLE_GUARDIAN;
    let req: JoinRequest = serde_json::from_str(&req_json).map_err(|_| InviteError::Malformed)?;
    if approve && as_guardian && !req.guardian_password_hash.starts_with("pbkdf2-sha256:") {
        return Err(InviteError::Malformed);
    }
    if approve && !guardian_password_hash.starts_with("pbkdf2-sha256:") {
        return Err(InviteError::Other("Defina a senha do responsável antes de aprovar.".into()));
    }
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    if approve {
        let keys = PeerPublicKeys {
            ed25519_public: key32(&req.ed25519_public_hex)?,
            x25519_public: key32(&req.x25519_public_hex)?,
        };
        let trimmed: String = name.trim().chars().take(60).collect();
        let display = if trimmed.is_empty() { req.display_name.clone() } else { trimmed };
        let dev_role = if as_guardian { "PARENT" } else { "CHILD" };
        register_paired_device_full(&tx, &req.device_id, &display, dev_role, &req.platform, None, &keys, now_utc)?;
        if as_guardian {
            super::auth::store_parent_guardian_password_hash(&tx, &req.device_id, &req.guardian_password_hash)?;
        }
        let kind = if super::registry::is_valid_kind(&req.kind) { req.kind.as_str() } else { "" };
        tx.execute(
            "UPDATE paired_devices SET device_kind = ?2, hidden = 0, person_id = ?3 WHERE device_id = ?1",
            rusqlite::params![req.device_id, kind, person_id],
        )?;
        let _ = clear_left_parental_peer_hash(&tx, &keys.x25519_public);
        if !as_guardian {
            let _ = super::pgj::store_pending_children(&tx, &req.device_id, &req.siblings, now_utc);
        }
        // M3-5a: avisa os outros responsáveis (corresponsáveis) do aparelho novo.
        let _ = super::family_sync::emit_member_joined(&tx, parent_keys, &req.device_id, now_utc);
        prepare_parental_rules_resend(&tx, now_utc)?;
        set_local_cfg(&tx, "is_paired", "true", now_utc)?;
        set_local_cfg(&tx, "app_mode", "PARENTAL", now_utc)?;
        set_local_cfg(&tx, "device_role", "PARENT", now_utc)?;
    }
    let answer = JoinAnswer {
        invite_id: invite_id.to_string(),
        child_device_id: req.device_id.clone(),
        approved: approve,
        group_key_hex: if approve { encode_hex(group.group_key.as_bytes()) } else { String::new() },
        key_epoch: if approve { group.key_epoch } else { 0 },
        guardian_password_hash: if approve { guardian_password_hash.to_string() } else { String::new() },
        family: if approve && as_guardian { Some(super::family_sync::snapshot(&tx)) } else { None },
        created_at_utc: now_utc,
    };
    let body = serde_json::to_string(&answer).map_err(|e| InviteError::Other(e.to_string()))?;
    let bytes = seal_signed(ANSWER_DOMAIN, parent_keys, key32(&key_hex)?, body)?;

    tx.execute(
        "UPDATE family_invites SET state = ?2, answer_hex = ?3, answer_published = 0 WHERE invite_id = ?1",
        rusqlite::params![invite_id, if approve { "APPROVED" } else { "REJECTED" }, encode_hex(&bytes)],
    )?;
    tx.commit()?;
    Ok((answer_file(invite_id), bytes))
}

pub fn child_apply_response(
    conn: &Connection,
    group_key_path: &Path,
    bytes: &[u8],
    defer_cloud_switch: bool,
    now_utc: i64,
) -> Result<ChildOutcome, InviteError> {
    let pending = load_pending(conn).ok_or(InviteError::NotPending)?;
    let p = &pending.payload;
    let (body, sig) = open_signed(ANSWER_DOMAIN, key32(&p.invite_key_hex)?, bytes)?;
    let parent_ed = key32(&p.parent_ed25519_public_hex)?;
    let parent_x = key32(&p.parent_x25519_public_hex)?;
    verify_sig(ANSWER_DOMAIN, &body, &sig, parent_ed)?;
    let answer: JoinAnswer = serde_json::from_str(&body).map_err(|_| InviteError::Malformed)?;
    if answer.invite_id != p.invite_id || answer.child_device_id != local_device_id_from_conn(conn) {
        return Err(InviteError::Malformed);
    }
    if !answer.approved {
        child_cancel(conn);
        return Ok(ChildOutcome::Rejected);
    }
    if local_app_mode(conn).eq_ignore_ascii_case("PARENTAL") {
        return Err(InviteError::AlreadyParental);
    }
    if super::pairing::child_mode_refused(conn, now_utc) {
        return Err(InviteError::AntiCheatActive);
    }
    if !answer.guardian_password_hash.starts_with("pbkdf2-sha256:") || answer.key_epoch == 0 {
        return Err(InviteError::Malformed);
    }
    let new_group = GroupKeyState { group_key: GroupKey::from_bytes(key32(&answer.group_key_hex)?), key_epoch: answer.key_epoch };
    let parent_keys = PeerPublicKeys { ed25519_public: parent_ed, x25519_public: parent_x };
    let old_group = GroupKeyState::load_at(group_key_path).ok().flatten();
    let has_siblings = !super::pgj::collect_group_siblings(conn).is_empty();

    let as_guardian = p.role == ROLE_GUARDIAN;
    if as_guardian && (!pending.own_guardian_password_hash.starts_with("pbkdf2-sha256:") || has_siblings) {
        return Err(InviteError::Malformed);
    }

    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    register_paired_device_full(
        &tx,
        &p.parent_device_id,
        &p.parent_display_name,
        "PARENT",
        &p.parent_platform,
        None,
        &parent_keys,
        now_utc,
    )?;
    super::auth::store_parent_guardian_password_hash(&tx, &p.parent_device_id, &answer.guardian_password_hash)?;
    if as_guardian {
        // M3-5b: corresponsável — conhece a família pelo retrato e destrava com a PRÓPRIA senha.
        if let Some(family) = &answer.family {
            super::family_sync::apply_snapshot(&tx, family, now_utc)?;
        }
        super::auth::store_guardian_password_hash(&tx, &pending.own_guardian_password_hash, now_utc)?;
    } else {
        // Os outros aparelhos do grupo "Meus aparelhos" passam a ser filhos do mesmo pai (PGJ).
        tx.execute("UPDATE paired_devices SET role = 'CHILD' WHERE revoked = 0 AND UPPER(role) = 'PEER'", [])?;
    }
    set_local_cfg(&tx, "is_paired", "true", now_utc)?;
    set_local_cfg(&tx, "app_mode", "PARENTAL", now_utc)?;
    set_local_cfg(&tx, "device_role", if as_guardian { "PARENT" } else { "CHILD" }, now_utc)?;
    super::cloud::record_pairing_account_revision(&tx, Some(answer.created_at_utc), now_utc)?;
    tx.execute("DELETE FROM app_config WHERE key = ?1", [CFG_CHILD_PENDING])?;
    let _ = clear_left_parental_peer_hash(&tx, &parent_x);
    // A chave nova é gravada ANTES do commit: se gravar falhar, nada do banco muda.
    new_group.save_at(group_key_path)?;
    if let Err(e) = tx.commit() {
        if let Some(old) = old_group {
            let _ = old.save_at(group_key_path);
        }
        return Err(e.into());
    }
    if !defer_cloud_switch {
        let _ = super::cloud::save_cloud_account_for_mode(conn, group_key_path, &p.cloud_account, now_utc);
    }
    let parental_invite = super::pgj::ParentalInvite {
        inviter_device_id: pending.child_device_id.clone(),
        parent_device_id: p.parent_device_id.clone(),
        parent_display_name: p.parent_display_name.clone(),
        parent_platform: p.parent_platform.clone(),
        parent_ed25519_public_hex: p.parent_ed25519_public_hex.clone(),
        parent_x25519_public_hex: p.parent_x25519_public_hex.clone(),
        group_key_hex: answer.group_key_hex.clone(),
        key_epoch: answer.key_epoch,
        guardian_password_hash: answer.guardian_password_hash.clone(),
        cloud_account: Some(p.cloud_account.clone()),
        created_at_utc: now_utc,
        parent_now_utc: Some(answer.created_at_utc),
    };
    Ok(ChildOutcome::Joined(Box::new(JoinedInfo {
        parental_invite,
        cloud_account: p.cloud_account.clone(),
        has_siblings,
    })))
}

/// Respostas já decididas que ainda não chegaram à nuvem (tenta de novo a cada rodada).
pub fn unpublished_answers(conn: &Connection) -> Vec<(String, Vec<u8>)> {
    if ensure_schema(conn).is_err() {
        return Vec::new();
    }
    let Ok(mut st) = conn.prepare(
        "SELECT invite_id, answer_hex FROM family_invites WHERE answer_published = 0 AND answer_hex IS NOT NULL",
    ) else {
        return Vec::new();
    };
    st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .map(|rows| rows.flatten().filter_map(|(id, hex)| Some((id, decode_hex_vec(&hex).ok()?))).collect())
        .unwrap_or_default()
}

pub fn mark_answer_published(conn: &Connection, invite_id: &str) {
    let _ = conn.execute("UPDATE family_invites SET answer_published = 1 WHERE invite_id = ?1", [invite_id]);
}

// ───────────────────────────── nuvem (assíncrono) ─────────────────────────────

use super::cloud::backend::CloudBackend;
use super::net::SyncContext;
use super::registry::GROUP_FOLDER;

const CLOUD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

async fn with_timeout<T>(fut: impl std::future::Future<Output = Result<T, SyncError>>) -> Result<T, SyncError> {
    tokio::time::timeout(CLOUD_TIMEOUT, fut)
        .await
        .unwrap_or_else(|_| Err(SyncError::Network("tempo esgotado falando com a nuvem".into())))
}

/// Pai: publica respostas pendentes e lê os pedidos (`join-<id>`) dos convites abertos. Devolve os pedidos novos.
pub async fn parent_round(ctx: &SyncContext, backend: &CloudBackend, now_utc: i64) -> usize {
    for (id, bytes) in ctx.db.with_conn(|c| Ok(unpublished_answers(c))).unwrap_or_default() {
        if with_timeout(backend.put(GROUP_FOLDER, &answer_file(&id), bytes)).await.is_ok() {
            let _ = ctx.db.with_conn(|c| {
                mark_answer_published(c, &id);
                Ok(())
            });
        }
    }
    let ids = ctx.db.with_conn(|c| Ok(open_invite_ids(c, now_utc))).unwrap_or_default();
    if ids.is_empty() {
        return 0;
    }
    let Ok(list) = with_timeout(backend.list(GROUP_FOLDER)).await else { return 0 };
    let mut new = 0;
    for id in ids {
        let file = join_file(&id);
        if !list.names.iter().any(|n| n == &file) {
            continue;
        }
        let Ok(bytes) = with_timeout(backend.get(GROUP_FOLDER, &file)).await else { continue };
        let out = ctx.db.with_conn(|c| Ok(parent_ingest_request(c, &id, &bytes, now_utc)));
        if matches!(out, Ok(Ok(IngestOutcome::New))) {
            new += 1;
        }
    }
    new
}

/// Filho: abre o link, grava o pedido na nuvem do responsável e fica aguardando.
pub async fn child_submit(
    ctx: &SyncContext,
    link: &str,
    code: &str,
    own_guardian_password: Option<&str>,
    now_utc: i64,
) -> Result<ChildPending, InviteError> {
    let keys = ctx.device_keys();
    let sub = ctx.db.with_conn(|c| Ok(child_accept_with_password(c, &keys, link, code, own_guardian_password, now_utc)))??;
    let account = ctx.db.with_conn(|c| Ok(child_pending_account(c)))?.ok_or(InviteError::NotPending)?;
    let backend = CloudBackend::new(account, None);
    if let Err(e) = with_timeout(backend.put(GROUP_FOLDER, &sub.file, sub.bytes)).await {
        let _ = ctx.db.with_conn(|c| {
            child_cancel(c);
            Ok(())
        });
        return Err(InviteError::Other(format!("Não foi possível falar com a nuvem do responsável: {e}")));
    }
    ctx.db.with_conn(|c| Ok(child_pending(c)))?.ok_or(InviteError::NotPending)
}

/// Filho: procura a resposta do responsável. `None` = ainda sem resposta (ou nada pendente).
pub async fn child_round(ctx: &SyncContext, now_utc: i64) -> Option<ChildOutcome> {
    let pending = ctx.db.with_conn(|c| Ok(child_pending(c))).ok().flatten()?;
    let account = ctx.db.with_conn(|c| Ok(child_pending_account(c))).ok().flatten()?;
    let backend = CloudBackend::new(account, None);
    let bytes = with_timeout(backend.get(GROUP_FOLDER, &answer_file(&pending.invite_id))).await.ok()?;
    // Grupo e nuvem ANTIGOS, para deixar o convite dos irmãos (PGJ) antes de trocar para os do pai.
    let old_group = GroupKeyState::load_at(&ctx.group_key_path).ok().flatten();
    let old_backend = super::cloud::resolve_cloud_backend(&ctx.db, &ctx.group_key_path, now_utc)
        .ok()
        .flatten();
    let out = ctx
        .db
        .with_conn(|c| Ok(child_apply_response(c, &ctx.group_key_path, &bytes, true, now_utc)))
        .ok()?
        .ok()?;
    if let ChildOutcome::Joined(ref info) = out {
        if info.has_siblings {
            if let (Some(g), Some(b)) = (old_group.as_ref(), old_backend.as_ref()) {
                if let Ok(blob) = super::pgj::seal_invite(g, &ctx.device_keys(), &info.parental_invite) {
                    let file = super::pgj::invite_file(&info.parental_invite.inviter_device_id);
                    let _ = with_timeout(b.put(GROUP_FOLDER, &file, blob)).await;
                }
            }
        }
        let _ = super::cloud::save_cloud_account(&ctx.db, &ctx.group_key_path, &info.cloud_account, now_utc);
        ctx.notify_remote_applied();
    }
    Some(out)
}

#[cfg(test)]
fn seal_answer_for_test(keys: &DeviceKeys, invite_key_hex: &str, invite_id: &str, child_device_id: &str) -> Vec<u8> {
    let answer = JoinAnswer {
        invite_id: invite_id.into(),
        child_device_id: child_device_id.into(),
        approved: true,
        group_key_hex: encode_hex(&[7u8; 32]),
        key_epoch: 1,
        guardian_password_hash: "pbkdf2-sha256:1:00:00".into(),
        family: None,
        created_at_utc: 0,
    };
    seal_signed(ANSWER_DOMAIN, keys, key32(invite_key_hex).unwrap(), serde_json::to_string(&answer).unwrap()).unwrap()
}

#[cfg(test)]
#[path = "tests_invite.rs"]
mod tests;
