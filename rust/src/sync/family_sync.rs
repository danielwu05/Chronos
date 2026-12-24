//! MULTI M3-5a: diário da família entre responsáveis (spec 2026-12-16-multi-m3-familia.md).
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::journal::JournalPayload;
use super::keys::{DeviceKeys, PeerPublicKeys};
use super::merge::{
    append_local_entry, get_paired_device, local_anti_cheat_active, local_device_id_from_conn, local_device_role,
    register_paired_device_full, PairedDevice,
};
use super::people::{PeopleError, ROLE_DEPENDENT, ROLE_GUARDIAN};
use super::SyncError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FamilyMemberInfo {
    pub device_id: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub device_kind: String,
    pub role: String,
    pub ed25519_public_hex: String,
    pub x25519_public_hex: String,
    #[serde(default)]
    pub person_id: Option<String>,
    #[serde(default)]
    pub guardian_password_hash: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FamilyPersonInfo {
    pub person_id: String,
    pub name: String,
    pub role: String,
    #[serde(default)]
    pub color_idx: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FamilySnapshot {
    pub members: Vec<FamilyMemberInfo>,
    pub people: Vec<FamilyPersonInfo>,
}

const ROLE_PARENT: &str = "PARENT";
const ROLE_CHILD: &str = "CHILD";

fn refuse(msg: &str) -> Result<(bool, Option<String>), SyncError> {
    Ok((false, Some(msg.to_string())))
}

fn clock_of(conn: &Connection, key: &str) -> Result<Option<i64>, SyncError> {
    Ok(conn
        .query_row("SELECT at_utc FROM family_sync_clock WHERE key = ?1", [key], |r| r.get(0))
        .optional()?)
}

/// LWW: `true` se `at_utc` é mais novo que o último visto para `key` (e grava).
fn advance_clock(conn: &Connection, key: &str, at_utc: i64) -> Result<bool, SyncError> {
    if clock_of(conn, key)?.is_some_and(|seen| seen >= at_utc) {
        return Ok(false);
    }
    conn.execute(
        "INSERT INTO family_sync_clock (key, at_utc) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET at_utc = excluded.at_utc",
        params![key, at_utc],
    )?;
    Ok(true)
}

/// Data de uma mudança feita aqui: sempre depois da última vista para `key`. Um registro com data no futuro (aparelho
/// com relógio adiantado) faria os outros responsáveis ignorarem as mudanças seguintes até lá.
fn local_change_at(conn: &Connection, key: &str, now_utc: i64) -> i64 {
    let at = match clock_of(conn, key) {
        Ok(Some(seen)) if seen >= now_utc => seen.saturating_add(1),
        _ => now_utc,
    };
    let _ = advance_clock(conn, key, at);
    at
}

fn hex32(s: &str) -> Option<[u8; 32]> {
    super::journal::decode_hex_vec(s).ok()?.try_into().ok()
}

fn member_keys(m: &FamilyMemberInfo) -> Option<PeerPublicKeys> {
    let k = PeerPublicKeys { ed25519_public: hex32(&m.ed25519_public_hex)?, x25519_public: hex32(&m.x25519_public_hex)? };
    k.verifying_key().ok()?;
    Some(k)
}

/// Registra (ou atualiza) um membro. Aparelho já ativo com as mesmas chaves não é re-registrado
/// (`register_paired_device_full` zera o progresso do diário dele).
fn upsert_member(conn: &Connection, m: &FamilyMemberInfo, keys: &PeerPublicKeys, with_person: bool, now_utc: i64) -> Result<(), SyncError> {
    let same_active = get_paired_device(conn, &m.device_id)?.is_some_and(|d| {
        !d.revoked && d.role == m.role && d.ed25519_public == keys.ed25519_public && d.x25519_public == keys.x25519_public
    });
    if !same_active {
        let name = if m.display_name.trim().is_empty() { m.device_id.as_str() } else { m.display_name.as_str() };
        register_paired_device_full(conn, &m.device_id, name, &m.role, &m.platform, None, keys, now_utc)?;
    }
    if !m.device_kind.is_empty() {
        conn.execute("UPDATE paired_devices SET device_kind = ?2 WHERE device_id = ?1", params![m.device_id, m.device_kind])?;
    }
    if with_person {
        conn.execute("UPDATE paired_devices SET person_id = ?2 WHERE device_id = ?1", params![m.device_id, m.person_id])?;
    }
    if m.role == ROLE_PARENT {
        if let Some(h) = &m.guardian_password_hash {
            let _ = super::auth::store_parent_guardian_password_hash(conn, &m.device_id, h);
        }
    }
    Ok(())
}

fn upsert_person(conn: &Connection, p: &FamilyPersonInfo, now_utc: i64) -> Result<(), SyncError> {
    conn.execute(
        "INSERT INTO family_people (person_id, name, role, color_idx, created_at_utc, updated_at_utc)
         VALUES (?1, ?2, ?3, ?4, ?5, ?5)
         ON CONFLICT(person_id) DO UPDATE SET name = excluded.name, role = excluded.role,
            color_idx = excluded.color_idx, updated_at_utc = excluded.updated_at_utc",
        params![p.person_id, p.name.trim(), p.role, p.color_idx, now_utc],
    )?;
    Ok(())
}

fn valid_person(p: &FamilyPersonInfo) -> bool {
    (p.role == ROLE_DEPENDENT || p.role == ROLE_GUARDIAN) && !p.person_id.trim().is_empty() && !p.name.trim().is_empty()
}

/// Aplica um registro da família vindo de `sender`. Retorno = (aplicado, motivo da recusa).
/// "Ignorado" (repetição antiga, assunto que este aparelho não guarda) conta como aplicado sem mudança.
pub fn apply(conn: &Connection, sender: &PairedDevice, payload: &JournalPayload) -> Result<(bool, Option<String>), SyncError> {
    let local_id = local_device_id_from_conn(conn);
    let local_is_guardian = local_device_role(conn) == ROLE_PARENT;
    let sender_is_parent = sender.role == ROLE_PARENT;
    match payload {
        JournalPayload::FamilyMember { member, at_utc } => {
            if !sender_is_parent {
                return refuse("só um responsável apresenta aparelho da família");
            }
            if member.role != ROLE_PARENT && member.role != ROLE_CHILD {
                return refuse("papel de aparelho inválido");
            }
            let Some(keys) = member_keys(member) else {
                return refuse("chaves públicas inválidas");
            };
            if member.device_id == local_id || member.device_id.trim().is_empty() {
                return Ok((true, None));
            }
            // Filho só guarda os responsáveis.
            if !local_is_guardian && member.role != ROLE_PARENT {
                return Ok((true, None));
            }
            if !advance_clock(conn, &format!("member:{}", member.device_id), *at_utc)? {
                return Ok((true, None));
            }
            upsert_member(conn, member, &keys, local_is_guardian, *at_utc)?;
            Ok((true, None))
        }
        JournalPayload::FamilyMemberRemoved { device_id, at_utc } => {
            if !sender_is_parent {
                return refuse("só um responsável tira aparelho da família");
            }
            if *device_id == local_id {
                return Ok((true, None));
            }
            let target = get_paired_device(conn, device_id)?;
            if target.as_ref().is_some_and(|t| t.role == ROLE_PARENT) && sender.device_id != *device_id {
                return refuse("responsável só sai por conta própria");
            }
            // Cada responsável só desfaz o próprio vínculo: o filho fica livre quando TODOS saírem (usuário, 24/12).
            // Versões até a 1.3.1-rc.1 mandam este registro ao desparear um filho.
            if target.as_ref().is_some_and(|t| t.role == ROLE_CHILD) {
                return Ok((true, None));
            }
            // O último só sai com a prova assinada (`guardian_release`); por aqui o filho ficaria preso sem senha.
            let others = super::merge::list_paired_devices(conn)?
                .iter()
                .any(|d| !d.revoked && d.role == ROLE_PARENT && d.device_id != *device_id);
            if !local_is_guardian && !others {
                return Ok((true, None));
            }
            if !advance_clock(conn, &format!("member:{device_id}"), *at_utc)? {
                return Ok((true, None));
            }
            if target.is_some() {
                conn.execute("UPDATE paired_devices SET revoked = 1 WHERE device_id = ?1", [device_id])?;
            }
            Ok((true, None))
        }
        JournalPayload::FamilyPerson { person, deleted, at_utc } => {
            if !sender_is_parent {
                return refuse("só um responsável mexe nas pessoas");
            }
            if !local_is_guardian {
                return Ok((true, None));
            }
            if !valid_person(person) {
                return refuse("pessoa inválida");
            }
            if !advance_clock(conn, &format!("person:{}", person.person_id), *at_utc)? {
                return Ok((true, None));
            }
            if *deleted {
                conn.execute("UPDATE paired_devices SET person_id = NULL WHERE person_id = ?1", [&person.person_id])?;
                conn.execute("DELETE FROM family_people WHERE person_id = ?1", [&person.person_id])?;
            } else {
                upsert_person(conn, person, *at_utc)?;
            }
            Ok((true, None))
        }
        JournalPayload::FamilyAssign { device_id, person_id, at_utc } => {
            if !sender_is_parent {
                return refuse("só um responsável move aparelhos");
            }
            if !local_is_guardian {
                return Ok((true, None));
            }
            if !advance_clock(conn, &format!("assign:{device_id}"), *at_utc)? {
                return Ok((true, None));
            }
            conn.execute("UPDATE paired_devices SET person_id = ?2 WHERE device_id = ?1", params![device_id, person_id])?;
            Ok((true, None))
        }
        _ => Ok((false, Some("não é registro da família".into()))),
    }
}

/// Grava um registro da família no diário local. Só responsáveis emitem (`Ok(false)` no filho).
pub fn emit(conn: &Connection, keys: &DeviceKeys, payload: JournalPayload, now_utc: i64) -> Result<bool, SyncError> {
    if local_device_role(conn) != ROLE_PARENT {
        return Ok(false);
    }
    let local_id = local_device_id_from_conn(conn);
    append_local_entry(conn, keys, &local_id, now_utc, local_anti_cheat_active(conn, now_utc), payload)?;
    Ok(true)
}

/// Retrato da família para um responsável novo: aparelhos ativos (CHILD/PARENT) + pessoas.
fn snapshot_members(conn: &Connection, only: Option<&str>) -> Vec<FamilyMemberInfo> {
    let Ok(mut stmt) = conn.prepare(
        "SELECT device_id, display_name, platform, COALESCE(device_kind, ''), role, ed25519_public, x25519_public,
                person_id, guardian_password_hash
         FROM paired_devices
         WHERE revoked = 0 AND role IN ('CHILD', 'PARENT') AND (?1 IS NULL OR device_id = ?1)
         ORDER BY device_id",
    ) else {
        return Vec::new();
    };
    let rows = stmt.query_map([only], |r| {
        let role: String = r.get(4)?;
        let hash: Option<String> = r.get(8)?;
        Ok(FamilyMemberInfo {
            device_id: r.get(0)?,
            display_name: r.get(1)?,
            platform: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
            device_kind: r.get(3)?,
            guardian_password_hash: if role == ROLE_PARENT { hash } else { None },
            role,
            ed25519_public_hex: super::journal::encode_hex(&r.get::<_, Vec<u8>>(5)?),
            x25519_public_hex: super::journal::encode_hex(&r.get::<_, Vec<u8>>(6)?),
            person_id: r.get(7)?,
        })
    });
    match rows {
        Ok(rows) => rows.flatten().collect(),
        Err(_) => Vec::new(),
    }
}

pub fn snapshot(conn: &Connection) -> FamilySnapshot {
    let mut snap = FamilySnapshot { members: snapshot_members(conn, None), people: Vec::new() };
    if let Ok(mut stmt) = conn.prepare("SELECT person_id, name, role, color_idx FROM family_people ORDER BY created_at_utc, person_id") {
        if let Ok(rows) = stmt.query_map([], |r| {
            Ok(FamilyPersonInfo { person_id: r.get(0)?, name: r.get(1)?, role: r.get(2)?, color_idx: r.get(3)? })
        }) {
            snap.people = rows.flatten().collect();
        }
    }
    snap
}

/// Aplica o retrato no responsável novo. As datas viram `now_utc`: registros mais antigos do diário que
/// chegarem depois (o diário do outro é relido do começo) não desfazem o retrato.
pub fn apply_snapshot(conn: &Connection, snap: &FamilySnapshot, now_utc: i64) -> Result<(), SyncError> {
    let local_id = local_device_id_from_conn(conn);
    for p in snap.people.iter().filter(|p| valid_person(p)) {
        upsert_person(conn, p, now_utc)?;
        advance_clock(conn, &format!("person:{}", p.person_id), now_utc)?;
    }
    for m in &snap.members {
        if m.device_id == local_id || (m.role != ROLE_PARENT && m.role != ROLE_CHILD) {
            continue;
        }
        let Some(keys) = member_keys(m) else { continue };
        let person_ok = m.person_id.as_deref().is_none_or(|pid| snap.people.iter().any(|p| p.person_id == pid));
        let mut m = m.clone();
        if !person_ok {
            m.person_id = None;
        }
        upsert_member(conn, &m, &keys, true, now_utc)?;
        advance_clock(conn, &format!("member:{}", m.device_id), now_utc)?;
        advance_clock(conn, &format!("assign:{}", m.device_id), now_utc)?;
    }
    Ok(())
}


// ---------------------------------------------------------------------------
// M3-5a mini 2: pontos que emitem + D4.

fn person_info(conn: &Connection, person_id: &str) -> Option<FamilyPersonInfo> {
    conn.query_row(
        "SELECT person_id, name, role, color_idx FROM family_people WHERE person_id = ?1",
        [person_id],
        |r| Ok(FamilyPersonInfo { person_id: r.get(0)?, name: r.get(1)?, role: r.get(2)?, color_idx: r.get(3)? }),
    )
    .optional()
    .ok()
    .flatten()
}

fn emit_person(conn: &Connection, keys: &DeviceKeys, person: FamilyPersonInfo, deleted: bool, now_utc: i64) -> Result<(), PeopleError> {
    // A mudança local já valeu; o registro só avisa os outros responsáveis. A data local também avança o
    // relógio LWW, para um registro antigo de outro responsável não desfazer esta mudança.
    let at_utc = local_change_at(conn, &format!("person:{}", person.person_id), now_utc);
    emit(conn, keys, JournalPayload::FamilyPerson { person, deleted, at_utc }, now_utc)
        .map_err(|e| PeopleError::Db(e.to_string()))?;
    Ok(())
}

pub fn create_person_synced(conn: &Connection, keys: &DeviceKeys, name: &str, role: &str, now_utc: i64) -> Result<String, PeopleError> {
    let id = super::people::create_person(conn, name, role, now_utc)?;
    if let Some(p) = person_info(conn, &id) {
        emit_person(conn, keys, p, false, now_utc)?;
    }
    Ok(id)
}

pub fn rename_person_synced(conn: &Connection, keys: &DeviceKeys, person_id: &str, name: &str, now_utc: i64) -> Result<(), PeopleError> {
    super::people::rename_person(conn, person_id, name, now_utc)?;
    if let Some(p) = person_info(conn, person_id) {
        emit_person(conn, keys, p, false, now_utc)?;
    }
    Ok(())
}

/// D4 fica em `people::delete_person` (responsável com aparelho ativo é recusado).
pub fn delete_person_synced(conn: &Connection, keys: &DeviceKeys, person_id: &str, now_utc: i64) -> Result<(), PeopleError> {
    let before = person_info(conn, person_id);
    super::people::delete_person(conn, person_id)?;
    if let Some(p) = before {
        emit_person(conn, keys, p, true, now_utc)?;
    }
    Ok(())
}

pub fn assign_device_synced(conn: &Connection, keys: &DeviceKeys, device_id: &str, person_id: Option<&str>, now_utc: i64) -> Result<(), PeopleError> {
    super::people::assign_device(conn, device_id, person_id)?;
    let at_utc = local_change_at(conn, &format!("assign:{device_id}"), now_utc);
    let payload = JournalPayload::FamilyAssign {
        device_id: device_id.to_string(),
        person_id: person_id.map(String::from),
        at_utc,
    };
    emit(conn, keys, payload, now_utc).map_err(|e| PeopleError::Db(e.to_string()))?;
    Ok(())
}

/// D4: neste aparelho de responsável, desparear OUTRO responsável é recusado (cada um só sai por conta própria).
/// Aparelho desconhecido segue o caminho de erro de sempre; filho desparear o pai (com a senha) continua valendo.
pub fn check_can_unpair(conn: &Connection, target_device_id: &str) -> Result<(), String> {
    if local_device_role(conn) != ROLE_PARENT {
        return Ok(());
    }
    match get_paired_device(conn, target_device_id) {
        Ok(Some(d)) if d.role == ROLE_PARENT && !d.revoked => {
            Err("Um responsável só sai da família por conta própria.".into())
        }
        _ => Ok(()),
    }
}

fn member_info(conn: &Connection, device_id: &str) -> Option<FamilyMemberInfo> {
    snapshot_members(conn, Some(device_id)).into_iter().next()
}

/// Aparelho que entrou (convite, rede local, PGJ): avisa os outros responsáveis. `Ok(false)` = nada emitido.
pub fn emit_member_joined(conn: &Connection, keys: &DeviceKeys, device_id: &str, now_utc: i64) -> Result<bool, SyncError> {
    let Some(member) = member_info(conn, device_id) else {
        return Ok(false);
    };
    let at_utc = local_change_at(conn, &format!("member:{device_id}"), now_utc);
    emit(conn, keys, JournalPayload::FamilyMember { member, at_utc }, now_utc)
}

/// M3-5c: corresponsável sai da família por conta própria. Confere que há OUTRO responsável ativo e grava a
/// própria saída no diário (os outros a aplicam). Depois o chamador manda pela nuvem e troca a identidade.
pub fn can_leave_family(conn: &Connection) -> bool {
    local_device_role(conn) == ROLE_PARENT
        && conn
            .query_row(
                "SELECT COUNT(*) FROM paired_devices WHERE UPPER(role) = 'PARENT' AND revoked = 0",
                [],
                |r| r.get::<_, i64>(0),
            )
            .is_ok_and(|n| n > 0)
}

/// Devolve o seq local da entrada de saída (para conferir se ela já subiu: `leave_uploaded_to_cloud`).
pub fn prepare_leave_family(conn: &Connection, keys: &DeviceKeys, now_utc: i64) -> Result<u64, String> {
    if local_device_role(conn) != ROLE_PARENT {
        return Err("Só um responsável sai da família por aqui.".into());
    }
    if !can_leave_family(conn) {
        return Err("Você é o único responsável. Para sair, desconecte antes os aparelhos da família.".into());
    }
    let local_id = local_device_id_from_conn(conn);
    emit(conn, keys, JournalPayload::FamilyMemberRemoved { device_id: local_id, at_utc: now_utc }, now_utc)
        .map_err(|e| e.to_string())?;
    conn.query_row(
        "SELECT COALESCE(MAX(seq), 0) FROM sync_journal_local WHERE payload_type = 'family_member_removed'",
        [],
        |r| r.get::<_, i64>(0),
    )
    .map(|v| v.max(0) as u64)
    .map_err(|e| e.to_string())
}

/// M35-LEAVE-DELIVERED: a saída já está na nuvem (subida por este processo ou pelo daemon) quando algum lote enviado
/// cobre o seq dela.
pub fn leave_uploaded_to_cloud(conn: &Connection, seq: u64) -> bool {
    super::cloud::load_state(conn).own_uploaded.iter().any(|(a, b)| *a <= seq && seq <= *b)
}

#[cfg(test)]
#[path = "tests_family_sync.rs"]
mod tests;
