//! PARENTAL-GROUP-JOIN (spec `docs/superpowers/specs/2026-12-14-parental-group-join.md`):
//! parear UM aparelho do filho leva os outros aparelhos do grupo dele ("Meus aparelhos") para o controle parental.
//!
//! - O aparelho pareado (C1) anuncia os irmãos ao pai (`SiblingInfo` no `PairResponse::Accepted`) e deixa um convite
//!   assinado, cifrado com a chave do grupo ANTIGO, em `_group/invite-<C1>.chronos` da nuvem antiga.
//! - Cada irmão lê o convite na rodada da nuvem, confere a assinatura de C1 (par já conhecido) e entra como filho.
//! - O pai só aceita, pelo registro da nuvem, os irmãos anunciados por C1 e com as mesmas chaves públicas.
use std::path::Path;

use ed25519_dalek::{Signature, Verifier};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use super::journal::{decode_hex_vec, encode_hex};
use super::keys::{DeviceKeys, GroupKey, GroupKeyState, PeerPublicKeys};
use super::merge::{
    clear_left_parental_peer_hash, get_paired_device, list_paired_devices, local_app_mode, local_device_role,
    register_paired_device_full,
};
use super::packet::{open_blob, seal_blob};
use super::SyncError;

const SIGN_DOMAIN: &[u8] = b"chronos-parental-invite-v1\0";
pub const CFG_PENDING_CHILDREN: &str = "pgj_pending_children";
/// Pai: `{aparelho: aparelho pelo qual entrou}` (agrupa os aparelhos do mesmo filho na tela).
pub const CFG_CHILD_GROUPS: &str = "pgj_child_groups";

/// Irmão anunciado ao pai no pareamento (vai no `PairResponse::Accepted`, campo opcional).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct SiblingInfo {
    pub device_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub kind: String,
    pub ed25519_public_hex: String,
    pub x25519_public_hex: String,
}

/// Aparelho do filho que o pai espera ver entrar (anunciado por `via_device_id`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PendingChild {
    #[serde(flatten)]
    pub info: SiblingInfo,
    pub via_device_id: String,
    pub invited_at_utc: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParentalInvite {
    pub inviter_device_id: String,
    pub parent_device_id: String,
    #[serde(default)]
    pub parent_display_name: String,
    #[serde(default)]
    pub parent_platform: String,
    pub parent_ed25519_public_hex: String,
    pub parent_x25519_public_hex: String,
    pub group_key_hex: String,
    pub key_epoch: u64,
    pub guardian_password_hash: String,
    #[serde(default)]
    pub cloud_account: Option<super::cloud::account::CloudAccount>,
    pub created_at_utc: i64,
    #[serde(default)]
    pub parent_now_utc: Option<i64>,
}

#[derive(Serialize, Deserialize)]
struct SignedBody {
    body: String,
    sig: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinOutcome {
    Joined,
    /// Já é filho deste mesmo pai (convite repetido): nada muda.
    AlreadyJoined,
    /// Já está no controle parental de OUTRO pai: só um pareamento próprio troca.
    OtherParent,
    /// Anti-Cheat on here: see `pairing::child_mode_refused`. The invite is tried again on the next rounds.
    AntiCheatActive,
    /// Quem assina o convite não é um aparelho conhecido e ativo do grupo deste.
    UnknownInviter,
}

pub fn invite_file(inviter_device_id: &str) -> String {
    format!("invite-{inviter_device_id}.chronos")
}

fn hex32(s: &str) -> Result<[u8; 32], SyncError> {
    decode_hex_vec(s)
        .map_err(SyncError::InvalidPacket)?
        .try_into()
        .map_err(|_| SyncError::InvalidPacket("chave com tamanho inválido".into()))
}

impl SiblingInfo {
    pub fn public_keys(&self) -> Result<PeerPublicKeys, SyncError> {
        Ok(PeerPublicKeys { ed25519_public: hex32(&self.ed25519_public_hex)?, x25519_public: hex32(&self.x25519_public_hex)? })
    }
}

impl ParentalInvite {
    pub fn parent_keys(&self) -> Result<PeerPublicKeys, SyncError> {
        Ok(PeerPublicKeys {
            ed25519_public: hex32(&self.parent_ed25519_public_hex)?,
            x25519_public: hex32(&self.parent_x25519_public_hex)?,
        })
    }

    pub fn group_state(&self) -> Result<GroupKeyState, SyncError> {
        if self.key_epoch == 0 {
            return Err(SyncError::InvalidPacket("época de chave inválida".into()));
        }
        Ok(GroupKeyState { group_key: GroupKey::from_bytes(hex32(&self.group_key_hex)?), key_epoch: self.key_epoch })
    }
}

/// Irmãos deste aparelho no grupo "Meus aparelhos" (pares PEER ativos). Vazio se já é parental.
pub fn collect_group_siblings(conn: &Connection) -> Vec<SiblingInfo> {
    if local_app_mode(conn).eq_ignore_ascii_case("PARENTAL") {
        return Vec::new();
    }
    list_paired_devices(conn)
        .unwrap_or_default()
        .into_iter()
        .filter(|d| !d.revoked && d.role.eq_ignore_ascii_case("PEER"))
        .map(|d| {
            let kind: String = conn
                .query_row("SELECT COALESCE(device_kind, '') FROM paired_devices WHERE device_id = ?1", [&d.device_id], |r| {
                    r.get(0)
                })
                .unwrap_or_default();
            SiblingInfo {
                name: d.display_name.clone(),
                platform: d.platform.clone(),
                kind,
                ed25519_public_hex: encode_hex(&d.ed25519_public),
                x25519_public_hex: encode_hex(&d.x25519_public),
                device_id: d.device_id,
            }
        })
        .collect()
}

pub fn seal_invite(old_group: &GroupKeyState, inviter_keys: &DeviceKeys, invite: &ParentalInvite) -> Result<Vec<u8>, SyncError> {
    let body = serde_json::to_string(invite).map_err(|e| SyncError::Serialization(e.to_string()))?;
    let mut msg = SIGN_DOMAIN.to_vec();
    msg.extend_from_slice(body.as_bytes());
    let signed = SignedBody { body, sig: encode_hex(&inviter_keys.sign(&msg)) };
    let json = serde_json::to_vec(&signed).map_err(|e| SyncError::Serialization(e.to_string()))?;
    seal_blob(&old_group.group_key, old_group.key_epoch, &json)
}

/// Abre o convite e confere: assinatura da chave CONHECIDA do autor e autor = nome do arquivo.
pub fn open_invite(
    old_group: &GroupKeyState,
    bytes: &[u8],
    expected_inviter: &str,
    inviter_keys: &PeerPublicKeys,
) -> Result<ParentalInvite, SyncError> {
    let (_epoch, plain) = open_blob(&old_group.group_key, bytes)?;
    let signed: SignedBody = serde_json::from_slice(&plain).map_err(|e| SyncError::InvalidPacket(e.to_string()))?;
    let sig: [u8; 64] = decode_hex_vec(&signed.sig)
        .map_err(SyncError::InvalidPacket)?
        .try_into()
        .map_err(|_| SyncError::InvalidPacket("assinatura com tamanho inválido".into()))?;
    let mut msg = SIGN_DOMAIN.to_vec();
    msg.extend_from_slice(signed.body.as_bytes());
    inviter_keys
        .verifying_key()?
        .verify(&msg, &Signature::from_bytes(&sig))
        .map_err(|_| SyncError::InvalidSignature { seq: 0, device_id: expected_inviter.to_string() })?;
    let invite: ParentalInvite =
        serde_json::from_str(&signed.body).map_err(|e| SyncError::InvalidPacket(e.to_string()))?;
    if invite.inviter_device_id != expected_inviter {
        return Err(SyncError::DeviceIdMismatch { expected: expected_inviter.to_string(), got: invite.inviter_device_id });
    }
    Ok(invite)
}

fn set_cfg(conn: &Connection, key: &str, value: &str, now_utc: i64) -> Result<(), SyncError> {
    conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
        rusqlite::params![key, value, now_utc],
    )?;
    Ok(())
}

/// Convite de um irmão chegou pela nuvem antiga: confere o autor e entra no controle parental como se tivesse
/// sido pareado (mesmo final de `handle_pair_init_request`). Nada muda se o autor não é um par ativo deste
/// aparelho, se já é filho deste pai ou se está no controle de outro pai.
pub fn try_join_from_invite(
    conn: &Connection,
    group_key_path: &Path,
    old_group: &GroupKeyState,
    inviter_device_id: &str,
    bytes: &[u8],
    now_utc: i64,
) -> Result<JoinOutcome, SyncError> {
    let Some(inviter) = get_paired_device(conn, inviter_device_id)? else {
        return Ok(JoinOutcome::UnknownInviter);
    };
    if inviter.revoked || !inviter.role.eq_ignore_ascii_case("PEER") && !inviter.role.eq_ignore_ascii_case("CHILD") {
        return Ok(JoinOutcome::UnknownInviter);
    }
    let inviter_keys = PeerPublicKeys { ed25519_public: inviter.ed25519_public, x25519_public: inviter.x25519_public };
    let invite = open_invite(old_group, bytes, inviter_device_id, &inviter_keys)?;
    let parental = local_app_mode(conn).eq_ignore_ascii_case("PARENTAL");
    if parental {
        let same_parent = local_device_role(conn).eq_ignore_ascii_case("CHILD")
            && get_paired_device(conn, &invite.parent_device_id)?
                .is_some_and(|p| !p.revoked && p.role.eq_ignore_ascii_case("PARENT"));
        return Ok(if same_parent { JoinOutcome::AlreadyJoined } else { JoinOutcome::OtherParent });
    }
    if super::pairing::child_mode_refused(conn, now_utc) {
        return Ok(JoinOutcome::AntiCheatActive);
    }
    if !invite.guardian_password_hash.starts_with("pbkdf2-sha256:") {
        return Err(SyncError::InvalidPacket("senha do responsável inválida no convite".into()));
    }
    let parent_keys = invite.parent_keys()?;
    let new_group = invite.group_state()?;

    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    register_paired_device_full(
        &tx,
        &invite.parent_device_id,
        &invite.parent_display_name,
        "PARENT",
        &invite.parent_platform,
        None,
        &parent_keys,
        now_utc,
    )?;
    super::auth::store_parent_guardian_password_hash(&tx, &invite.parent_device_id, &invite.guardian_password_hash)?;
    // Os irmãos (PEER do grupo antigo) passam a ser filhos do mesmo pai.
    tx.execute(
        "UPDATE paired_devices SET role = 'CHILD' WHERE revoked = 0 AND UPPER(role) = 'PEER'",
        [],
    )?;
    set_cfg(&tx, "is_paired", "true", now_utc)?;
    set_cfg(&tx, "app_mode", "PARENTAL", now_utc)?;
    set_cfg(&tx, "device_role", "CHILD", now_utc)?;
    super::cloud::record_pairing_account_revision(&tx, invite.parent_now_utc, now_utc)?;
    let _ = clear_left_parental_peer_hash(&tx, &parent_keys.x25519_public);
    // A chave nova é gravada ANTES do commit: se gravar falhar, nada do banco muda (aparelho nunca fica "meio").
    new_group.save_at(group_key_path)?;
    if let Err(e) = tx.commit() {
        let _ = old_group.save_at(group_key_path);
        return Err(e.into());
    }
    if let Some(ref account) = invite.cloud_account {
        let _ = super::cloud::save_cloud_account_for_mode(conn, group_key_path, account, now_utc);
    }
    Ok(JoinOutcome::Joined)
}

/// Pendentes ainda não pareados: um irmão que entrou por outro caminho (ex.: corresponsável pelo convite, M35-PGJ-STALE)
/// e está ativo em `paired_devices` deixa de contar, para não aparecer como pendente nem virar filho pelo registro.
pub fn pending_children(conn: &Connection) -> Vec<PendingChild> {
    let all: Vec<PendingChild> = conn
        .query_row("SELECT value FROM app_config WHERE key = ?1", [CFG_PENDING_CHILDREN], |r| r.get::<_, String>(0))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    all.into_iter()
        .filter(|p| !get_paired_device(conn, &p.info.device_id).ok().flatten().is_some_and(|d| !d.revoked))
        .collect()
}

fn save_pending(conn: &Connection, list: &[PendingChild], now_utc: i64) -> Result<(), SyncError> {
    let json = serde_json::to_string(list).map_err(|e| SyncError::Serialization(e.to_string()))?;
    set_cfg(conn, CFG_PENDING_CHILDREN, &json, now_utc)
}

/// Pai: guarda os irmãos anunciados por `via_device_id` (os que já são filhos conhecidos ficam de fora).
pub fn store_pending_children(
    conn: &Connection,
    via_device_id: &str,
    siblings: &[SiblingInfo],
    now_utc: i64,
) -> Result<usize, SyncError> {
    let mut list = pending_children(conn);
    let mut added = 0;
    for s in siblings {
        if s.device_id.trim().is_empty() || s.public_keys().is_err() {
            continue;
        }
        if get_paired_device(conn, &s.device_id)?.is_some_and(|d| !d.revoked) {
            continue;
        }
        list.retain(|p| p.info.device_id != s.device_id);
        list.push(PendingChild { info: s.clone(), via_device_id: via_device_id.to_string(), invited_at_utc: now_utc });
        added += 1;
    }
    save_pending(conn, &list, now_utc)?;
    Ok(added)
}

/// Pai: registro `dev-<id>` da nuvem do pai com papel CHILD. Registra como filho só se foi anunciado e as chaves
/// conferem com as anunciadas. Devolve `true` se registrou.
pub fn accept_pending_child_record(
    conn: &Connection,
    device_id: &str,
    role: &str,
    name: &str,
    platform: &str,
    keys: &PeerPublicKeys,
    now_utc: i64,
) -> Result<bool, SyncError> {
    if !role.eq_ignore_ascii_case("CHILD") || !local_device_role(conn).eq_ignore_ascii_case("PARENT") {
        return Ok(false);
    }
    let mut list = pending_children(conn);
    let Some(pos) = list.iter().position(|p| p.info.device_id == device_id) else {
        return Ok(false);
    };
    let announced = list[pos].info.public_keys()?;
    if announced.ed25519_public != keys.ed25519_public || announced.x25519_public != keys.x25519_public {
        return Ok(false);
    }
    let display = if name.trim().is_empty() { list[pos].info.name.clone() } else { name.to_string() };
    register_paired_device_full(conn, device_id, &display, "CHILD", platform, None, keys, now_utc)?;
    let via = list[pos].via_device_id.clone();
    list.remove(pos);
    save_pending(conn, &list, now_utc)?;
    let mut groups = child_groups(conn);
    groups.insert(device_id.to_string(), via);
    let json = serde_json::to_string(&groups).map_err(|e| SyncError::Serialization(e.to_string()))?;
    set_cfg(conn, CFG_CHILD_GROUPS, &json, now_utc)?;
    Ok(true)
}

pub fn child_groups(conn: &Connection) -> std::collections::BTreeMap<String, String> {
    conn.query_row("SELECT value FROM app_config WHERE key = ?1", [CFG_CHILD_GROUPS], |r| r.get::<_, String>(0))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Aparelho do filho para a tela do pai (já entrou ou pendente).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FamilyDeviceRow {
    pub device_id: String,
    pub name: String,
    pub platform: String,
    pub kind: String,
    /// `joined` | `pending` | `left` (saiu do controle parental).
    pub state: String,
    pub last_seen_utc: i64,
    pub invited_at_utc: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FamilyDeviceGroup {
    /// Aparelho pareado direto (raiz do grupo).
    pub group_id: String,
    pub devices: Vec<FamilyDeviceRow>,
}

/// Agrupa por filho: cada aparelho pareado direto é a raiz; os que entraram por ele (ou estão pendentes por ele)
/// ficam no mesmo grupo. Raiz primeiro, depois os que entraram por nome, depois os pendentes.
pub fn group_family_devices(
    children: Vec<FamilyDeviceRow>,
    pending: &[PendingChild],
    groups: &std::collections::BTreeMap<String, String>,
) -> Vec<FamilyDeviceGroup> {
    let ids: std::collections::HashSet<String> = children.iter().map(|c| c.device_id.clone()).collect();
    let root_of = |id: &str| -> String {
        match groups.get(id) {
            Some(via) if via != id && ids.contains(via) => via.clone(),
            _ => id.to_string(),
        }
    };
    let mut out: Vec<FamilyDeviceGroup> = Vec::new();
    let mut push = |root: String, row: FamilyDeviceRow, out: &mut Vec<FamilyDeviceGroup>| {
        match out.iter_mut().find(|g| g.group_id == root) {
            Some(g) => g.devices.push(row),
            None => out.push(FamilyDeviceGroup { group_id: root, devices: vec![row] }),
        }
    };
    for c in children {
        let root = root_of(&c.device_id);
        push(root, c, &mut out);
    }
    for p in pending {
        if ids.contains(&p.info.device_id) {
            continue;
        }
        let root = if ids.contains(&p.via_device_id) { root_of(&p.via_device_id) } else { p.via_device_id.clone() };
        push(
            root,
            FamilyDeviceRow {
                device_id: p.info.device_id.clone(),
                name: p.info.name.clone(),
                platform: p.info.platform.clone(),
                kind: p.info.kind.clone(),
                state: "pending".into(),
                last_seen_utc: 0,
                invited_at_utc: p.invited_at_utc,
            },
            &mut out,
        );
    }
    for g in &mut out {
        let root = g.group_id.clone();
        g.devices.sort_by(|a, b| {
            let rank = |r: &FamilyDeviceRow| (r.device_id != root, r.state == "pending", r.name.to_lowercase());
            rank(a).cmp(&rank(b))
        });
    }
    out.sort_by(|a, b| {
        let n = |g: &FamilyDeviceGroup| g.devices.first().map(|d| d.name.to_lowercase()).unwrap_or_default();
        n(a).cmp(&n(b))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::merge::register_paired_device;
    use std::sync::atomic::{AtomicU64, Ordering};

    static N: AtomicU64 = AtomicU64::new(1);
    const T: i64 = 1_797_000_000;

    struct Dev {
        conn: Connection,
        dir: std::path::PathBuf,
        keys: DeviceKeys,
        id: String,
    }

    impl Dev {
        fn new(id: &str, mode: &str, role: &str) -> Self {
            let n = N.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("chronos_pgj_{}_{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let conn = Connection::open(dir.join("db.sqlite")).unwrap();
            crate::db::init_schema_on_conn(&conn).unwrap();
            for (k, v) in [("device_id", id), ("app_mode", mode), ("device_role", role)] {
                set_cfg(&conn, k, v, 0).unwrap();
            }
            Dev { conn, dir, keys: DeviceKeys::generate().unwrap(), id: id.into() }
        }
        fn gk(&self) -> std::path::PathBuf {
            self.dir.join("group_key.json")
        }
        fn cfg(&self, k: &str) -> String {
            self.conn.query_row("SELECT value FROM app_config WHERE key=?1", [k], |r| r.get(0)).unwrap_or_default()
        }
        fn role_of(&self, id: &str) -> String {
            get_paired_device(&self.conn, id).unwrap().map(|d| d.role).unwrap_or_default()
        }
    }

    fn old_group() -> GroupKeyState {
        GroupKeyState { group_key: GroupKey::from_bytes([3u8; 32]), key_epoch: 4 }
    }

    fn invite_from(c1: &Dev, parent: &Dev) -> ParentalInvite {
        ParentalInvite {
            inviter_device_id: c1.id.clone(),
            parent_device_id: parent.id.clone(),
            parent_display_name: "PC do pai".into(),
            parent_platform: "linux".into(),
            parent_ed25519_public_hex: encode_hex(&parent.keys.ed25519_public_bytes()),
            parent_x25519_public_hex: encode_hex(&parent.keys.x25519_public_bytes()),
            group_key_hex: encode_hex(&[8u8; 32]),
            key_epoch: 2,
            guardian_password_hash: "pbkdf2-sha256:1000:abcd:ef01".into(),
            cloud_account: None,
            created_at_utc: T,
            parent_now_utc: Some(T),
        }
    }

    /// Grupo do filho: C1, C2 (e C3) se conhecem como PEER; o pai P.
    fn family() -> (Dev, Dev, Dev, Dev) {
        let p = Dev::new("P", "PARENTAL", "PARENT");
        let c1 = Dev::new("C1", "SELF_CONTROL", "NONE");
        let c2 = Dev::new("C2", "SELF_CONTROL", "NONE");
        let c3 = Dev::new("C3", "SELF_CONTROL", "NONE");
        for (a, b) in [(&c1, &c2), (&c1, &c3), (&c2, &c1), (&c2, &c3), (&c3, &c1), (&c3, &c2)] {
            register_paired_device(&a.conn, &b.id, &b.id, "PEER", &b.keys.public_keys(), T).unwrap();
        }
        old_group().save_at(&c2.gk()).unwrap();
        (p, c1, c2, c3)
    }

    #[test]
    fn ab_pair_sibling_invite_waits_while_anti_cheat_is_on() {
        let (p, c1, c2, _c3) = family();
        let blob = seal_invite(&old_group(), &c1.keys, &invite_from(&c1, &p)).unwrap();
        let join = |t| try_join_from_invite(&c2.conn, &c2.gk(), &old_group(), "C1", &blob, t).unwrap();
        set_cfg(&c2.conn, "anti_cheat_mode", "CHALLENGE", T).unwrap();
        assert_eq!(join(T + 10), JoinOutcome::AntiCheatActive);
        assert_eq!(c2.cfg("app_mode"), "SELF_CONTROL");
        set_cfg(&c2.conn, "anti_cheat_mode", "OFF", T).unwrap();
        assert_eq!(join(T + 20), JoinOutcome::Joined);
    }

    #[test]
    fn pgj1_sibling_joins_from_valid_invite() {
        let (p, c1, c2, _c3) = family();
        let blob = seal_invite(&old_group(), &c1.keys, &invite_from(&c1, &p)).unwrap();
        let out = try_join_from_invite(&c2.conn, &c2.gk(), &old_group(), "C1", &blob, T + 10).unwrap();
        assert_eq!(out, JoinOutcome::Joined);
        assert_eq!(c2.cfg("app_mode"), "PARENTAL");
        assert_eq!(c2.cfg("device_role"), "CHILD");
        assert_eq!(c2.role_of("P"), "PARENT");
        assert_eq!(c2.role_of("C1"), "CHILD", "irmãos viram filhos do mesmo pai");
        assert_eq!(c2.role_of("C3"), "CHILD");
        let g = GroupKeyState::load_at(&c2.gk()).unwrap().unwrap();
        assert_eq!((g.group_key.as_bytes(), g.key_epoch), (&[8u8; 32], 2), "chave do grupo do pai");
        let h: String = c2
            .conn
            .query_row("SELECT guardian_password_hash FROM paired_devices WHERE device_id='P'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(h, "pbkdf2-sha256:1000:abcd:ef01", "senha do responsável guardada");
        // repetido: idempotente
        assert_eq!(
            try_join_from_invite(&c2.conn, &c2.gk(), &old_group(), "C1", &blob, T + 20).unwrap(),
            JoinOutcome::AlreadyJoined
        );
    }

    #[test]
    fn pgj1_forged_or_unknown_invites_are_refused() {
        let (p, c1, c2, _c3) = family();
        let intruder = DeviceKeys::generate().unwrap();
        // assinado por quem não é C1
        let forged = seal_invite(&old_group(), &intruder, &invite_from(&c1, &p)).unwrap();
        assert!(try_join_from_invite(&c2.conn, &c2.gk(), &old_group(), "C1", &forged, T).is_err());
        // cifrado com outra chave de grupo
        let other_g = GroupKeyState { group_key: GroupKey::from_bytes([5u8; 32]), key_epoch: 4 };
        let wrong_g = seal_invite(&other_g, &c1.keys, &invite_from(&c1, &p)).unwrap();
        assert!(try_join_from_invite(&c2.conn, &c2.gk(), &old_group(), "C1", &wrong_g, T).is_err());
        // autor desconhecido
        let x = Dev::new("X", "SELF_CONTROL", "NONE");
        let mut inv = invite_from(&x, &p);
        inv.inviter_device_id = "X".into();
        let blob = seal_invite(&old_group(), &x.keys, &inv).unwrap();
        assert_eq!(try_join_from_invite(&c2.conn, &c2.gk(), &old_group(), "X", &blob, T).unwrap(), JoinOutcome::UnknownInviter);
        // autor revogado
        crate::sync::merge::revoke_paired_device(&c2.conn, "C1").unwrap();
        let blob = seal_invite(&old_group(), &c1.keys, &invite_from(&c1, &p)).unwrap();
        assert_eq!(try_join_from_invite(&c2.conn, &c2.gk(), &old_group(), "C1", &blob, T).unwrap(), JoinOutcome::UnknownInviter);
        // nada mudou
        assert_eq!(c2.cfg("app_mode"), "SELF_CONTROL");
        let g = GroupKeyState::load_at(&c2.gk()).unwrap().unwrap();
        assert_eq!(g.key_epoch, 4);
        // convite de C1 dizendo ser de outro (nome do arquivo ≠ autor)
        let (p2, c1b, c2b, _) = family();
        let mut inv = invite_from(&c1b, &p2);
        inv.inviter_device_id = "C3".into();
        let blob = seal_invite(&old_group(), &c1b.keys, &inv).unwrap();
        assert!(try_join_from_invite(&c2b.conn, &c2b.gk(), &old_group(), "C1", &blob, T).is_err());
    }

    #[test]
    fn pgj1_device_of_another_parent_is_not_taken() {
        let (p, c1, c2, _c3) = family();
        set_cfg(&c2.conn, "app_mode", "PARENTAL", 0).unwrap();
        set_cfg(&c2.conn, "device_role", "CHILD", 0).unwrap();
        let other_parent = DeviceKeys::generate().unwrap();
        register_paired_device(&c2.conn, "P-OUTRO", "outro", "PARENT", &other_parent.public_keys(), T).unwrap();
        let blob = seal_invite(&old_group(), &c1.keys, &invite_from(&c1, &p)).unwrap();
        assert_eq!(
            try_join_from_invite(&c2.conn, &c2.gk(), &old_group(), "C1", &blob, T).unwrap(),
            JoinOutcome::OtherParent
        );
        assert!(get_paired_device(&c2.conn, "P").unwrap().is_none());
    }

    #[test]
    fn pgj1_invite_with_bad_payload_changes_nothing() {
        let (p, c1, c2, _c3) = family();
        let mut inv = invite_from(&c1, &p);
        inv.guardian_password_hash = "texto-puro".into();
        let blob = seal_invite(&old_group(), &c1.keys, &inv).unwrap();
        assert!(try_join_from_invite(&c2.conn, &c2.gk(), &old_group(), "C1", &blob, T).is_err());
        let mut inv = invite_from(&c1, &p);
        inv.key_epoch = 0;
        let blob = seal_invite(&old_group(), &c1.keys, &inv).unwrap();
        assert!(try_join_from_invite(&c2.conn, &c2.gk(), &old_group(), "C1", &blob, T).is_err());
        assert_eq!(c2.cfg("app_mode"), "SELF_CONTROL");
        assert_eq!(GroupKeyState::load_at(&c2.gk()).unwrap().unwrap().key_epoch, 4);
    }

    /// M35-PGJ-STALE (tela 17/12): irmão anunciado que depois entrou por outro caminho (corresponsável pelo convite) não
    /// fica "pendente" para sempre nem pode virar filho pelo registro da nuvem.
    #[test]
    fn m35_pending_sibling_that_became_guardian_is_not_pending() {
        let (p, c1, c2, _c3) = family();
        let sibs = collect_group_siblings(&c1.conn);
        assert_eq!(store_pending_children(&p.conn, "C1", &sibs, T).unwrap(), 2);
        register_paired_device(&p.conn, "C2", "PC co", "PARENT", &c2.keys.public_keys(), T).unwrap();
        let left: Vec<_> = pending_children(&p.conn).into_iter().map(|x| x.info.device_id).collect();
        assert_eq!(left, ["C3"]);
        assert!(!accept_pending_child_record(&p.conn, "C2", "CHILD", "x", "linux", &c2.keys.public_keys(), T).unwrap());
        assert_eq!(p.role_of("C2"), "PARENT");
    }

    #[test]
    fn pgj1_siblings_collected_and_parent_accepts_only_announced_keys() {
        let (p, c1, c2, c3) = family();
        let sibs = collect_group_siblings(&c1.conn);
        let mut ids: Vec<_> = sibs.iter().map(|s| s.device_id.as_str()).collect();
        ids.sort();
        assert_eq!(ids, ["C2", "C3"]);
        assert_eq!(store_pending_children(&p.conn, "C1", &sibs, T).unwrap(), 2);
        assert_eq!(pending_children(&p.conn).len(), 2);
        // chaves diferentes das anunciadas: recusado, continua pendente
        let impostor = DeviceKeys::generate().unwrap();
        assert!(!accept_pending_child_record(&p.conn, "C2", "CHILD", "x", "linux", &impostor.public_keys(), T).unwrap());
        // papel errado: recusado
        assert!(!accept_pending_child_record(&p.conn, "C2", "PEER", "x", "linux", &c2.keys.public_keys(), T).unwrap());
        // não anunciado: recusado
        let y = DeviceKeys::generate().unwrap();
        assert!(!accept_pending_child_record(&p.conn, "Y", "CHILD", "y", "linux", &y.public_keys(), T).unwrap());
        // anunciado com as mesmas chaves: vira filho e sai dos pendentes
        assert!(accept_pending_child_record(&p.conn, "C2", "CHILD", "Celular", "android", &c2.keys.public_keys(), T).unwrap());
        assert_eq!(p.role_of("C2"), "CHILD");
        let left: Vec<_> = pending_children(&p.conn).into_iter().map(|x| x.info.device_id).collect();
        assert_eq!(left, ["C3"]);
        let _ = c3;
        // anunciar de novo um filho já registrado não o volta para pendente
        assert_eq!(store_pending_children(&p.conn, "C1", &sibs, T + 1).unwrap(), 1);
        // aparelho que já é parental não anuncia irmãos
        set_cfg(&c1.conn, "app_mode", "PARENTAL", 0).unwrap();
        assert!(collect_group_siblings(&c1.conn).is_empty());
    }

    fn row(id: &str, name: &str, state: &str) -> FamilyDeviceRow {
        FamilyDeviceRow {
            device_id: id.into(),
            name: name.into(),
            platform: "linux".into(),
            kind: String::new(),
            state: state.into(),
            last_seen_utc: 0,
            invited_at_utc: 0,
        }
    }

    fn pend(id: &str, name: &str, via: &str) -> PendingChild {
        PendingChild {
            info: SiblingInfo { device_id: id.into(), name: name.into(), ..Default::default() },
            via_device_id: via.into(),
            invited_at_utc: 5,
        }
    }

    #[test]
    fn pgj4_groups_joined_and_pending_devices_per_child() {
        let mut groups = std::collections::BTreeMap::new();
        groups.insert("C2".to_string(), "C1".to_string());
        let children = vec![
            row("C2", "Notebook do Ana", "joined"),
            row("C1", "Celular da Ana", "joined"),
            row("B1", "PC do Bruno", "joined"),
        ];
        let pending = vec![pend("C3", "Tablet da Ana", "C1"), pend("C2", "duplicado já entrou", "C1")];
        let g = group_family_devices(children, &pending, &groups);
        assert_eq!(g.len(), 2);
        assert_eq!(g[1].group_id, "B1", "ordem pelo nome do aparelho raiz (Celular… < PC…)");
        let ana = &g[0];
        assert_eq!(ana.group_id, "C1");
        let ids: Vec<_> = ana.devices.iter().map(|d| (d.device_id.as_str(), d.state.as_str())).collect();
        assert_eq!(ids, [("C1", "joined"), ("C2", "joined"), ("C3", "pending")]);
    }

    #[test]
    fn pgj4_edge_cases_empty_orphan_and_self_loop() {
        assert!(group_family_devices(Vec::new(), &[], &Default::default()).is_empty());
        // pendente cujo aparelho de origem saiu/não existe: grupo próprio do via, sem pânico
        let g = group_family_devices(Vec::new(), &[pend("C3", "Tablet", "SUMIU")], &Default::default());
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].devices[0].state, "pending");
        // mapa com laço (aparelho aponta para si) ou para quem não é filho: vira raiz
        let mut groups = std::collections::BTreeMap::new();
        groups.insert("C1".to_string(), "C1".to_string());
        groups.insert("C2".to_string(), "NAO-FILHO".to_string());
        let g = group_family_devices(vec![row("C1", "a", "joined"), row("C2", "b", "joined")], &[], &groups);
        assert_eq!(g.len(), 2);
    }

    #[test]
    fn pgj1_pending_list_corrupt_reads_empty() {
        let p = Dev::new("P", "PARENTAL", "PARENT");
        set_cfg(&p.conn, CFG_PENDING_CHILDREN, "{lixo", 0).unwrap();
        assert!(pending_children(&p.conn).is_empty());
    }
}
