//! Aplicação de registros remotos: união de intervalos, política de regras sob Anti-Burla
//! e persistência nos diários local/remoto do SQLite.

use std::collections::BTreeMap;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension};

use super::journal::{
    encode_hex, verify_chain_from, JournalEntry, JournalPayload, RuleSnapshot, SyncInstalledApp,
    GENESIS_PREV_HASH,
};
use super::keys::{DeviceKeys, PeerPublicKeys};
use super::packet::SyncBatch;
use super::SyncError;

/// Intervalo de uso associado a um grupo/regra e a um aparelho.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageSpan {
    pub entity_id: String,
    pub device_id: String,
    pub started_at_utc: i64,
    pub ended_at_utc: i64,
}

/// Junta intervalos sobrepostos ou adjacentes e retorna a lista ordenada e disjunta.
pub fn merge_intervals(intervals: &[(i64, i64)]) -> Vec<(i64, i64)> {
    let mut valid: Vec<(i64, i64)> = intervals.iter().copied().filter(|(s, e)| s < e).collect();
    if valid.is_empty() {
        return Vec::new();
    }
    valid.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let mut merged: Vec<(i64, i64)> = Vec::with_capacity(valid.len());
    for (s, e) in valid {
        if let Some(last) = merged.last_mut() {
            if s <= last.1 {
                if e > last.1 {
                    last.1 = e;
                }
                continue;
            }
        }
        merged.push((s, e));
    }
    merged
}

/// Duração total (em segundos) da união dos intervalos.
pub fn union_duration_secs(intervals: &[(i64, i64)]) -> i64 {
    merge_intervals(intervals)
        .into_iter()
        .map(|(s, e)| e - s)
        .fold(0i64, |acc, d| acc.saturating_add(d))
}

/// Duração total da união dos intervalos recortada para `[window_start, window_end)`.
pub fn union_duration_in_window(intervals: &[(i64, i64)], window_start: i64, window_end: i64) -> i64 {
    if window_end <= window_start {
        return 0;
    }
    let clipped: Vec<(i64, i64)> = intervals
        .iter()
        .filter_map(|&(s, e)| {
            let cs = s.max(window_start);
            let ce = e.min(window_end);
            if cs < ce {
                Some((cs, ce))
            } else {
                None
            }
        })
        .collect();
    union_duration_secs(&clipped)
}

/// Calcula o consumo por grupo (`entity_id`) na janela `[window_start, window_end)`.
/// Uso simultâneo no mesmo grupo conta 1×; grupos diferentes são calculados separadamente.
pub fn union_duration_by_entity(
    spans: &[UsageSpan],
    window_start: i64,
    window_end: i64,
) -> BTreeMap<String, i64> {
    let mut by_entity: BTreeMap<String, Vec<(i64, i64)>> = BTreeMap::new();
    for sp in spans {
        if sp.started_at_utc < sp.ended_at_utc {
            by_entity
                .entry(sp.entity_id.clone())
                .or_default()
                .push((sp.started_at_utc, sp.ended_at_utc));
        }
    }
    by_entity
        .into_iter()
        .map(|(entity_id, intervals)| {
            (
                entity_id,
                union_duration_in_window(&intervals, window_start, window_end),
            )
        })
        .collect()
}

fn effective_weekend_quota(rule: &RuleSnapshot) -> i64 {
    rule.weekend_quota_seconds.unwrap_or(rule.daily_quota_seconds)
}

/// Retorna `true` se substituir `prev` por `next` (`None` = exclusão) afrouxa a regra.
pub fn is_rule_loosening(prev: &RuleSnapshot, next: Option<&RuleSnapshot>) -> bool {
    let Some(n) = next else {
        return true;
    };
    let scope_loosened = match (prev.device_scope.as_deref(), n.device_scope.as_deref()) {
        (Some(p_s), Some(n_s)) => p_s.iter().any(|id| !n_s.iter().any(|x| x == id)),
        _ => false,
    };
    scope_loosened
        || n.daily_quota_seconds > prev.daily_quota_seconds
        || effective_weekend_quota(n) > effective_weekend_quota(prev)
        || (prev.is_blocked_completely && !n.is_blocked_completely)
        || n.ratchet_locked_until_utc.unwrap_or(0) < prev.ratchet_locked_until_utc.unwrap_or(0)
        || n.mode != prev.mode
        || n.target_type != prev.target_type
        || !crate::engine::same_json_text(
            prev.pattern.as_deref().unwrap_or(""),
            n.pattern.as_deref().unwrap_or(""),
        )
        || !crate::engine::same_json_text(
            prev.schedule_json.as_deref().unwrap_or(""),
            n.schedule_json.as_deref().unwrap_or(""),
        )
}

fn is_rule_strictly_tightening(prev: &RuleSnapshot, next: &RuleSnapshot) -> bool {
    let scope_tightened = match (prev.device_scope.as_deref(), next.device_scope.as_deref()) {
        (Some(p_s), Some(n_s)) => n_s.iter().any(|id| !p_s.iter().any(|x| x == id)),
        _ => false,
    };
    !is_rule_loosening(prev, Some(next))
        && (scope_tightened
            || next.daily_quota_seconds < prev.daily_quota_seconds
            || effective_weekend_quota(next) < effective_weekend_quota(prev)
            || (!prev.is_blocked_completely && next.is_blocked_completely)
            || next.ratchet_locked_until_utc.unwrap_or(0)
                > prev.ratchet_locked_until_utc.unwrap_or(0))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleDecision {
    Apply,
    IgnoreStale,
}

/// Decide se uma alteração remota de regra deve ser aplicada, ignorada (obsoleta) ou recusada.
///
/// Regra da spec: alterar para afrouxar só é aceito se assinado fora do Anti-Burla (e sem
/// Anti-Burla/catraca ativa localmente); apertar é sempre aceito.
pub fn validate_rule_change(
    prev: Option<&RuleSnapshot>,
    next: Option<&RuleSnapshot>,
    incoming_ts_utc: i64,
    origin_anti_cheat_active: bool,
    local_anti_cheat_active: bool,
    now_utc: i64,
) -> Result<RuleDecision, SyncError> {
    match (prev, next) {
        (None, Some(_)) => Ok(RuleDecision::Apply),
        (None, None) => Ok(RuleDecision::IgnoreStale),
        (Some(p), next_opt) => {
            if is_rule_loosening(p, next_opt) {
                if origin_anti_cheat_active {
                    return Err(SyncError::LooseningRejected {
                        entity_id: p.entity_id.clone(),
                        reason: "registro de origem assinado com Anti-Burla ativo".into(),
                    });
                }
                if local_anti_cheat_active {
                    return Err(SyncError::LooseningRejected {
                        entity_id: p.entity_id.clone(),
                        reason: "Anti-Burla ativo no aparelho receptor".into(),
                    });
                }
                if p.ratchet_locked_until_utc.unwrap_or(0) > now_utc {
                    return Err(SyncError::LooseningRejected {
                        entity_id: p.entity_id.clone(),
                        reason: "regra protegida por catraca ativa".into(),
                    });
                }
                if incoming_ts_utc < p.updated_at_utc {
                    return Ok(RuleDecision::IgnoreStale);
                }
                return Ok(RuleDecision::Apply);
            }

            if let Some(n) = next_opt {
                if is_rule_strictly_tightening(p, n) {
                    return Ok(RuleDecision::Apply);
                }
                if incoming_ts_utc >= p.updated_at_utc {
                    Ok(RuleDecision::Apply)
                } else {
                    Ok(RuleDecision::IgnoreStale)
                }
            } else {
                Ok(RuleDecision::IgnoreStale)
            }
        }
    }
}

/// Registro de aparelho pareado persistido em `paired_devices`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedDevice {
    pub device_id: String,
    pub display_name: String,
    pub role: String,
    pub ed25519_public: [u8; 32],
    pub x25519_public: [u8; 32],
    pub paired_at_utc: i64,
    pub last_seen_utc: i64,
    pub last_seq_applied: u64,
    pub last_hash_applied: [u8; 32],
    pub revoked: bool,
    pub peer_addr: Option<String>,
    pub platform: String,
    pub last_sync_status: String,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApplyReport {
    pub applied_entries: usize,
    pub skipped_duplicates: usize,
    pub intervals_applied: usize,
    pub intervals_pending: usize,
    pub rules_updated: usize,
    pub rules_deleted: usize,
    pub rules_ignored_stale: usize,
    pub rules_rejected: usize,
    pub warnings: Vec<String>,
}

pub fn local_anti_cheat_active(conn: &Connection, now_utc: i64) -> bool {
    let mode: String = conn
        .query_row(
            "SELECT value FROM app_config WHERE key = 'anti_cheat_mode'",
            [],
            |r| r.get(0),
        )
        .unwrap_or_default();
    match mode.as_str() {
        "CHALLENGE" => true,
        "NUKE" => {
            let until: i64 = conn
                .query_row(
                    "SELECT value FROM app_config WHERE key = 'anti_cheat_nuke_until_utc'",
                    [],
                    |r| r.get::<_, String>(0),
                )
                .ok()
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(0);
            until > now_utc
        }
        _ => false,
    }
}

pub fn register_paired_device(
    conn: &Connection,
    device_id: &str,
    display_name: &str,
    role: &str,
    public_keys: &PeerPublicKeys,
    now_utc: i64,
) -> Result<(), SyncError> {
    register_paired_device_full(conn, device_id, display_name, role, "", None, public_keys, now_utc)
}

pub fn register_paired_device_full(
    conn: &Connection,
    device_id: &str,
    display_name: &str,
    role: &str,
    platform: &str,
    peer_addr: Option<&str>,
    public_keys: &PeerPublicKeys,
    now_utc: i64,
) -> Result<(), SyncError> {
    if device_id.trim().is_empty() {
        return Err(SyncError::Serialization("device_id vazio".into()));
    }
    let _ = public_keys.verifying_key()?;
    let clean_addr = peer_addr.map(str::trim).filter(|s| !s.is_empty());
    conn.execute(
        "INSERT INTO paired_devices (
            device_id, display_name, role, ed25519_public, x25519_public,
            paired_at_utc, last_seen_utc, last_seq_applied, last_hash_applied, revoked,
            peer_addr, platform, last_sync_status, last_error
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, 0, NULL, 0, ?7, ?8, 'paired', NULL)
         ON CONFLICT(device_id) DO UPDATE SET
            display_name = excluded.display_name,
            role = excluded.role,
            ed25519_public = excluded.ed25519_public,
            x25519_public = excluded.x25519_public,
            last_seen_utc = excluded.last_seen_utc,
            last_seq_applied = 0,
            last_hash_applied = NULL,
            peer_addr = COALESCE(excluded.peer_addr, paired_devices.peer_addr),
            platform = CASE WHEN excluded.platform != '' THEN excluded.platform ELSE paired_devices.platform END,
            last_sync_status = 'paired',
            last_error = NULL,
            revoked = 0",
        rusqlite::params![
            device_id,
            display_name,
            role,
            public_keys.ed25519_public.as_slice(),
            public_keys.x25519_public.as_slice(),
            now_utc,
            clean_addr,
            platform,
        ],
    )?;
    conn.execute(
        "DELETE FROM sync_journal_remote WHERE device_id = ?1",
        [device_id],
    )?;
    Ok(())
}

pub fn update_paired_device_addr(
    conn: &Connection,
    device_id: &str,
    addr: &str,
) -> Result<(), SyncError> {
    let clean = addr.trim();
    conn.execute(
        "UPDATE paired_devices SET peer_addr = ?1 WHERE device_id = ?2",
        rusqlite::params![if clean.is_empty() { None } else { Some(clean) }, device_id],
    )?;
    Ok(())
}

pub fn update_paired_device_sync_status(
    conn: &Connection,
    device_id: &str,
    status: &str,
    error: Option<&str>,
    now_utc: Option<i64>,
) -> Result<(), SyncError> {
    if let Some(ts) = now_utc {
        conn.execute(
            "UPDATE paired_devices
             SET last_sync_status = ?1, last_error = ?2, last_seen_utc = MAX(last_seen_utc, ?3)
             WHERE device_id = ?4",
            rusqlite::params![status, error, ts, device_id],
        )?;
    } else {
        conn.execute(
            "UPDATE paired_devices
             SET last_sync_status = ?1, last_error = ?2
             WHERE device_id = ?3",
            rusqlite::params![status, error, device_id],
        )?;
    }
    Ok(())
}

pub fn remove_paired_device(conn: &Connection, device_id: &str) -> Result<bool, SyncError> {
    let tx = conn.unchecked_transaction()?;
    let deleted = tx.execute("DELETE FROM paired_devices WHERE device_id = ?1", [device_id])?;
    tx.execute("DELETE FROM sync_journal_remote WHERE device_id = ?1", [device_id])?;
    let remaining: i64 = tx
        .query_row(
            "SELECT COUNT(*) FROM paired_devices WHERE revoked = 0",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if remaining == 0 {
        let _ = tx.execute(
            "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('is_paired', 'false', 0)
             ON CONFLICT(key) DO UPDATE SET value = 'false'",
            [],
        );
    }
    tx.commit()?;
    Ok(deleted > 0)
}

/// Marca um aparelho pareado como revogado localmente (não apaga a linha para que o registro da
/// nuvem não o reative) e atualiza `is_paired` se não restar nenhum ativo.
pub fn revoke_paired_device(conn: &Connection, device_id: &str) -> Result<bool, SyncError> {
    let tx = conn.unchecked_transaction()?;
    let updated = tx.execute(
        "UPDATE paired_devices
         SET revoked = 1, last_sync_status = 'revoked', last_error = NULL
         WHERE device_id = ?1 AND revoked = 0",
        [device_id],
    )?;
    let remaining: i64 = tx
        .query_row(
            "SELECT COUNT(*) FROM paired_devices WHERE revoked = 0",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if remaining == 0 {
        let _ = tx.execute(
            "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('is_paired', 'false', 0)
             ON CONFLICT(key) DO UPDATE SET value = 'false'",
            [],
        );
    }
    tx.commit()?;
    Ok(updated > 0)
}

fn slice_to_32(bytes: &[u8]) -> Result<[u8; 32], SyncError> {
    if bytes.len() != 32 {
        return Err(SyncError::Db(format!(
            "esperado blob de 32 bytes, encontrado {}",
            bytes.len()
        )));
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(bytes);
    Ok(out)
}

fn slice_to_64(bytes: &[u8]) -> Result<[u8; 64], SyncError> {
    if bytes.len() != 64 {
        return Err(SyncError::Db(format!(
            "esperado blob de 64 bytes, encontrado {}",
            bytes.len()
        )));
    }
    let mut out = [0u8; 64];
    out.copy_from_slice(bytes);
    Ok(out)
}

pub fn get_paired_device(
    conn: &Connection,
    device_id: &str,
) -> Result<Option<PairedDevice>, SyncError> {
    let row = conn
        .query_row(
            "SELECT device_id, display_name, role, ed25519_public, x25519_public,
                    paired_at_utc, last_seen_utc, last_seq_applied, last_hash_applied, revoked,
                    peer_addr, COALESCE(platform, ''), COALESCE(last_sync_status, ''), last_error
             FROM paired_devices WHERE device_id = ?1",
            [device_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Vec<u8>>(3)?,
                    r.get::<_, Vec<u8>>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, i64>(7)?,
                    r.get::<_, Option<Vec<u8>>>(8)?,
                    r.get::<_, i64>(9)?,
                    r.get::<_, Option<String>>(10)?,
                    r.get::<_, String>(11)?,
                    r.get::<_, String>(12)?,
                    r.get::<_, Option<String>>(13)?,
                ))
            },
        )
        .optional()?;

    let Some((
        device_id,
        display_name,
        role,
        ed_pub,
        x_pub,
        paired_at_utc,
        last_seen_utc,
        last_seq_applied,
        last_hash_opt,
        revoked,
        peer_addr,
        platform,
        last_sync_status,
        last_error,
    )) = row
    else {
        return Ok(None);
    };

    let last_hash_applied = match last_hash_opt {
        Some(h) => slice_to_32(&h)?,
        None => GENESIS_PREV_HASH,
    };

    Ok(Some(PairedDevice {
        device_id,
        display_name,
        role,
        ed25519_public: slice_to_32(&ed_pub)?,
        x25519_public: slice_to_32(&x_pub)?,
        paired_at_utc,
        last_seen_utc,
        last_seq_applied: last_seq_applied.max(0) as u64,
        last_hash_applied,
        revoked: revoked != 0,
        peer_addr,
        platform,
        last_sync_status,
        last_error,
    }))
}

pub fn list_paired_devices(conn: &Connection) -> Result<Vec<PairedDevice>, SyncError> {
    let mut stmt = conn.prepare(
        "SELECT device_id FROM paired_devices ORDER BY paired_at_utc ASC, device_id ASC",
    )?;
    let ids: Vec<String> = stmt
        .query_map([], |r| r.get(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        if let Some(dev) = get_paired_device(conn, &id)? {
            out.push(dev);
        }
    }
    Ok(out)
}

pub fn local_journal_head(conn: &Connection) -> Result<(u64, [u8; 32]), SyncError> {
    let row: Option<(i64, Vec<u8>)> = conn
        .query_row(
            "SELECT seq, entry_hash FROM sync_journal_local ORDER BY seq DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    match row {
        Some((seq, hash)) => Ok((seq.max(0) as u64, slice_to_32(&hash)?)),
        None => Ok((0, GENESIS_PREV_HASH)),
    }
}

pub fn remote_journal_head(
    conn: &Connection,
    device_id: &str,
) -> Result<(u64, [u8; 32]), SyncError> {
    let row: Option<(i64, Vec<u8>)> = conn
        .query_row(
            "SELECT seq, entry_hash FROM sync_journal_remote
             WHERE device_id = ?1 ORDER BY seq DESC LIMIT 1",
            [device_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    match row {
        Some((seq, hash)) => Ok((seq.max(0) as u64, slice_to_32(&hash)?)),
        None => Ok((0, GENESIS_PREV_HASH)),
    }
}

/// Anexa um novo registro ao diário local, encadeado e assinado com as chaves do aparelho.
pub fn append_local_entry(
    conn: &Connection,
    keys: &DeviceKeys,
    local_device_id: &str,
    created_at_utc: i64,
    anti_cheat_active: bool,
    payload: JournalPayload,
) -> Result<JournalEntry, SyncError> {
    // Dentro de uma transação maior (ex.: `capture_local_outbox`): savepoint, para a captura inteira ser atômica.
    if !conn.is_autocommit() {
        conn.execute_batch("SAVEPOINT chronos_append_local")?;
        let r = append_local_entry_in(conn, keys, local_device_id, created_at_utc, anti_cheat_active, payload);
        if r.is_ok() {
            conn.execute_batch("RELEASE chronos_append_local")?;
        } else {
            let _ = conn.execute_batch("ROLLBACK TO chronos_append_local; RELEASE chronos_append_local");
        }
        return r;
    }
    let tx = conn.unchecked_transaction()?;
    let entry = append_local_entry_in(&tx, keys, local_device_id, created_at_utc, anti_cheat_active, payload)?;
    tx.commit()?;
    Ok(entry)
}

fn append_local_entry_in(
    tx: &Connection,
    keys: &DeviceKeys,
    local_device_id: &str,
    created_at_utc: i64,
    anti_cheat_active: bool,
    mut payload: JournalPayload,
) -> Result<JournalEntry, SyncError> {
    if let JournalPayload::RuleUpsert { ref mut rule } = payload {
        if rule.scope_seen.is_empty() {
            if let Ok(mut stmt) = tx.prepare(
                "SELECT device_id, last_seq_applied FROM paired_devices WHERE last_seq_applied > 0",
            ) {
                if let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))) {
                    for (did, seq) in rows.flatten() {
                        rule.scope_seen.insert(did, seq.max(0) as u64);
                    }
                }
            }
        }
    }
    let (last_seq, last_hash) = local_journal_head(tx)?;
    let entry = JournalEntry::sign(
        keys,
        local_device_id,
        last_seq + 1,
        last_hash,
        created_at_utc,
        anti_cheat_active,
        payload,
    )?;
    let entry_hash = entry.entry_hash()?;
    let payload_json = serde_json::to_string(&entry.payload)
        .map_err(|e| SyncError::Serialization(e.to_string()))?;

    tx.execute(
        "INSERT INTO sync_journal_local (
            seq, prev_hash, entry_hash, payload_type, payload_json,
            created_at_utc, anti_cheat_active, sig, batch_uploaded
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0)",
        rusqlite::params![
            entry.seq as i64,
            entry.prev_hash.as_slice(),
            entry_hash.as_slice(),
            entry.payload.payload_type(),
            payload_json,
            entry.created_at_utc,
            if entry.anti_cheat_active { 1i64 } else { 0i64 },
            entry.sig.as_slice(),
        ],
    )?;
    if let JournalPayload::RuleUpsert { ref rule } = entry.payload {
        if let Some(ref scope) = rule.device_scope {
            let _ = sync_scope_writers_after_apply_tx(
                tx,
                &rule.entity_id,
                local_device_id,
                entry.seq,
                scope,
                &[],
            );
        }
        let _ = record_scope_seen_tx(
            tx,
            &rule.entity_id,
            local_device_id,
            entry.seq,
            &rule.scope_seen,
        );
    }
    Ok(entry)
}

/// Exporta os registros locais a partir de `from_seq` como um `SyncBatch` pronto para cifrar.
pub fn export_local_batch(
    conn: &Connection,
    local_device_id: &str,
    from_seq: u64,
    key_epoch: u64,
) -> Result<Option<SyncBatch>, SyncError> {
    let mut stmt = conn.prepare(
        "SELECT seq, prev_hash, payload_json, created_at_utc, anti_cheat_active, sig
         FROM sync_journal_local
         WHERE seq >= ?1
         ORDER BY seq ASC",
    )?;
    let rows = stmt.query_map([from_seq.max(1) as i64], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, Vec<u8>>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, i64>(4)?,
            r.get::<_, Vec<u8>>(5)?,
        ))
    })?;

    let mut entries = Vec::new();
    for row in rows {
        let (seq, prev_hash, payload_json, created_at_utc, anti_cheat_active, sig) = row?;
        let (payload, raw_payload) = JournalEntry::payload_from_json(&payload_json)?;
        entries.push(JournalEntry {
            device_id: local_device_id.to_string(),
            seq: seq.max(0) as u64,
            prev_hash: slice_to_32(&prev_hash)?,
            created_at_utc,
            anti_cheat_active: anti_cheat_active != 0,
            payload,
            sig: slice_to_64(&sig)?,
            raw_payload,
        });
    }

    if entries.is_empty() {
        return Ok(None);
    }
    Ok(Some(SyncBatch::new(local_device_id, key_epoch, entries)?))
}

/// Como [`export_local_batch`], limitado ao intervalo `[from_seq, to_seq]` (reenvio de lote sumido).
pub fn export_local_batch_range(
    conn: &Connection,
    local_device_id: &str,
    from_seq: u64,
    to_seq: u64,
    key_epoch: u64,
) -> Result<Option<SyncBatch>, SyncError> {
    let Some(batch) = export_local_batch(conn, local_device_id, from_seq, key_epoch)? else {
        return Ok(None);
    };
    let entries: Vec<JournalEntry> = batch
        .entries
        .into_iter()
        .filter(|e| e.seq <= to_seq)
        .collect();
    if entries.is_empty() {
        return Ok(None);
    }
    Ok(Some(SyncBatch::new(local_device_id, key_epoch, entries)?))
}

/// Reconstrói de `sync_journal_remote` o lote `[from_seq, to_seq]` de OUTRO aparelho (as entradas
/// continuam assinadas pela origem). Usado para reenviar à nuvem um lote que alguém apagou.
/// Devolve `None` se este aparelho não tem a faixa inteira.
pub fn export_remote_batch_range(
    conn: &Connection,
    device_id: &str,
    from_seq: u64,
    to_seq: u64,
    key_epoch: u64,
) -> Result<Option<SyncBatch>, SyncError> {
    let mut stmt = conn.prepare(
        "SELECT seq, prev_hash, payload_json, created_at_utc, anti_cheat_active, sig
         FROM sync_journal_remote
         WHERE device_id = ?1 AND seq >= ?2 AND seq <= ?3
         ORDER BY seq ASC",
    )?;
    let rows = stmt.query_map(
        rusqlite::params![device_id, from_seq.max(1) as i64, to_seq as i64],
        |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, Vec<u8>>(5)?,
            ))
        },
    )?;
    let mut entries = Vec::new();
    for row in rows {
        let (seq, prev_hash, payload_json, created_at_utc, anti_cheat_active, sig) = row?;
        let (payload, raw_payload) = JournalEntry::payload_from_json(&payload_json)?;
        entries.push(JournalEntry {
            device_id: device_id.to_string(),
            seq: seq.max(0) as u64,
            prev_hash: slice_to_32(&prev_hash)?,
            created_at_utc,
            anti_cheat_active: anti_cheat_active != 0,
            payload,
            sig: slice_to_64(&sig)?,
            raw_payload,
        });
    }
    let expected = to_seq.saturating_sub(from_seq.max(1)) + 1;
    if entries.len() as u64 != expected {
        return Ok(None);
    }
    Ok(Some(SyncBatch::new(device_id, key_epoch, entries)?))
}

/// VERSION-COMPAT: depois de atualizar o app, aplica os registros guardados como `unknown` cujo tipo esta versão
/// agora conhece (assinatura e cadeia já foram verificadas quando chegaram). Devolve quantos foram aplicados.
pub fn reprocess_unknown_payloads(conn: &Connection, now_utc: i64) -> Result<usize, SyncError> {
    reprocess_unknown_payloads_with_tamper_log(conn, now_utc, None)
}

pub fn reprocess_unknown_payloads_with_tamper_log(
    conn: &Connection,
    now_utc: i64,
    tamper_log_path: Option<&Path>,
) -> Result<usize, SyncError> {
    let rows: Vec<(String, i64, Vec<u8>, String, i64, i64, Vec<u8>)> = {
        let mut stmt = conn.prepare(
            "SELECT device_id, seq, prev_hash, payload_json, created_at_utc, anti_cheat_active, sig
             FROM sync_journal_remote WHERE payload_type = ?1 ORDER BY device_id, seq",
        )?;
        let it = stmt.query_map([crate::sync::journal::PAYLOAD_UNKNOWN], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
        })?;
        it.collect::<Result<_, _>>()?
    };
    if rows.is_empty() {
        return Ok(0);
    }
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    let local_ac = local_anti_cheat_active(&tx, now_utc);
    let local_role = local_device_role(&tx);
    let local_is_child = local_role.eq_ignore_ascii_case("CHILD");
    let mut report = ApplyReport::default();
    let mut pending_tamper_details: Vec<String> = Vec::new();
    let mut applied_count = 0usize;
    for (device_id, seq, prev_hash, payload_json, created_at_utc, anti_cheat_active, sig) in rows {
        let (payload, raw_payload) = match JournalEntry::payload_from_json(&payload_json) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if matches!(payload, JournalPayload::Unknown(_)) {
            continue;
        }
        let Some(device) = get_paired_device(&tx, &device_id)? else { continue };
        if device.revoked {
            continue;
        }
        let entry = JournalEntry {
            device_id: device_id.clone(),
            seq: seq.max(0) as u64,
            prev_hash: slice_to_32(&prev_hash)?,
            created_at_utc,
            anti_cheat_active: anti_cheat_active != 0,
            payload,
            sig: slice_to_64(&sig)?,
            raw_payload,
        };
        let (applied, reason) = apply_entry_payload(
            &tx,
            &entry,
            &ApplyCtx {
                device: &device,
                local_ac,
                local_role: &local_role,
                sender_is_parent: device.role.eq_ignore_ascii_case("PARENT"),
                sender_is_child: device.role.eq_ignore_ascii_case("CHILD"),
                local_is_child,
                now_utc,
            },
            &mut report,
            &mut pending_tamper_details,
        )?;
        tx.execute(
            "UPDATE sync_journal_remote SET payload_type = ?3, applied = ?4, rejected_reason = ?5
             WHERE device_id = ?1 AND seq = ?2",
            rusqlite::params![
                device_id,
                seq,
                entry.payload.payload_type(),
                if applied { 1i64 } else { 0i64 },
                reason
            ],
        )?;
        if applied {
            applied_count += 1;
        }
    }
    tx.commit()?;
    for detail in pending_tamper_details {
        record_sync_tamper(conn, tamper_log_path, now_utc, &detail);
    }
    Ok(applied_count)
}

pub fn sanitize_device_scope(raw: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for item in raw {
        let trimmed = item.trim();
        if !trimmed.is_empty() && !out.iter().any(|x| x == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    out
}

pub fn parse_device_scope_json(raw: Option<&str>) -> Option<Vec<String>> {
    let text = raw?.trim();
    if text.is_empty() {
        return None;
    }
    let parsed: Vec<String> = serde_json::from_str(text).ok()?;
    Some(sanitize_device_scope(&parsed))
}

pub fn serialize_device_scope(scope: Option<&[String]>) -> Option<String> {
    let s = scope?;
    let cleaned = sanitize_device_scope(s);
    serde_json::to_string(&cleaned).ok()
}

pub fn rule_applies_to_device(scope: Option<&[String]>, device_id: &str) -> bool {
    match scope {
        None => true,
        Some(list) => list.iter().any(|d| d == device_id),
    }
}

pub(crate) fn load_rule_device_scope(
    conn: &Connection,
    entity_id: &str,
) -> Result<Option<Vec<String>>, SyncError> {
    if !crate::db::rules_has_column(conn, "device_scope_json") {
        return Ok(None);
    }
    let raw: Option<String> = conn
        .query_row(
            "SELECT device_scope_json FROM rules WHERE entity_id = ?1",
            [entity_id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    Ok(parse_device_scope_json(raw.as_deref()))
}

pub fn is_rule_active_on_local_device(conn: &Connection, entity_id: &str) -> bool {
    let local_id = local_device_id_from_conn(conn);
    load_rule_device_scope(conn, entity_id)
        .ok()
        .is_none_or(|scope| rule_applies_to_device(scope.as_deref(), &local_id))
}

pub fn load_rule_snapshot(conn: &Connection, entity_id: &str) -> Result<Option<RuleSnapshot>, SyncError> {
    let has_scope = crate::db::rules_has_column(conn, "device_scope_json");
    let scope_expr = if has_scope { "device_scope_json" } else { "NULL" };
    let sql = format!(
        "SELECT entity_id, display_name, daily_quota_seconds, is_blocked_completely,
                mode, ratchet_locked_until_utc, updated_at_utc,
                COALESCE(target_type, 'APP'), pattern, weekend_quota_seconds, schedule_json,
                reason, icon, {scope_expr}
         FROM rules WHERE entity_id = ?1"
    );
    let row = conn
        .query_row(&sql, [entity_id], |r| {
            let scope_raw: Option<String> = r.get(13)?;
            Ok(RuleSnapshot {
                entity_id: r.get(0)?,
                display_name: r.get(1)?,
                daily_quota_seconds: r.get(2)?,
                is_blocked_completely: r.get::<_, i64>(3)? != 0,
                mode: r.get(4)?,
                ratchet_locked_until_utc: r.get(5)?,
                updated_at_utc: r.get(6)?,
                target_type: r.get(7)?,
                pattern: r.get(8)?,
                weekend_quota_seconds: r.get(9)?,
                schedule_json: r.get(10)?,
                reason: r.get(11)?,
                icon: r.get(12)?,
                device_scope: parse_device_scope_json(scope_raw.as_deref()),
                scope_seen: BTreeMap::new(),
            })
        })
        .optional()?;
    Ok(row)
}

pub fn rule_snapshot_hash(rule: &RuleSnapshot) -> Result<[u8; 32], SyncError> {
    let mut normalized = rule.clone();
    normalized.scope_seen.clear();
    let bytes = serde_json::to_vec(&normalized).map_err(|e| SyncError::Serialization(e.to_string()))?;
    let mut h = blake3::Hasher::new();
    h.update(b"chronos-rule-snap-v1\0");
    h.update(&bytes);
    Ok(*h.finalize().as_bytes())
}

fn upsert_rule_snapshot_with_origin(
    conn: &Connection,
    rule: &RuleSnapshot,
    guardian_managed: bool,
    origin_device_id: Option<&str>,
) -> Result<(), SyncError> {
    let scope_json = serialize_device_scope(rule.device_scope.as_deref());
    conn.execute(
        "INSERT INTO rules (
            entity_id, display_name, daily_quota_seconds, is_blocked_completely,
            mode, ratchet_locked_until_utc, updated_at_utc, target_type, pattern,
            weekend_quota_seconds, schedule_json, reason, icon, guardian_managed, origin_device_id,
            device_scope_json
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
         ON CONFLICT(entity_id) DO UPDATE SET
            display_name = excluded.display_name,
            daily_quota_seconds = excluded.daily_quota_seconds,
            is_blocked_completely = excluded.is_blocked_completely,
            mode = excluded.mode,
            ratchet_locked_until_utc = excluded.ratchet_locked_until_utc,
            updated_at_utc = excluded.updated_at_utc,
            target_type = excluded.target_type,
            pattern = excluded.pattern,
            weekend_quota_seconds = excluded.weekend_quota_seconds,
            schedule_json = excluded.schedule_json,
            reason = excluded.reason,
            icon = excluded.icon,
            guardian_managed = CASE WHEN excluded.guardian_managed = 1 THEN 1 ELSE rules.guardian_managed END,
            origin_device_id = COALESCE(excluded.origin_device_id, rules.origin_device_id),
            device_scope_json = COALESCE(excluded.device_scope_json, rules.device_scope_json)",
        rusqlite::params![
            rule.entity_id,
            rule.display_name,
            rule.daily_quota_seconds,
            if rule.is_blocked_completely { 1i64 } else { 0i64 },
            rule.mode,
            rule.ratchet_locked_until_utc,
            rule.updated_at_utc,
            rule.target_type,
            rule.pattern,
            rule.weekend_quota_seconds,
            rule.schedule_json,
            rule.reason,
            rule.icon,
            if guardian_managed { 1i64 } else { 0i64 },
            origin_device_id,
            scope_json,
        ],
    )?;
    Ok(())
}

pub fn is_rule_guardian_managed(conn: &Connection, entity_id: &str) -> bool {
    conn.query_row(
        "SELECT COALESCE(guardian_managed, 0) FROM rules WHERE entity_id = ?1",
        [entity_id],
        |r| r.get::<_, i64>(0),
    )
    .unwrap_or(0)
        != 0
}

pub fn list_guardian_managed_rule_ids(conn: &Connection) -> Vec<String> {
    let Ok(mut stmt) = conn.prepare("SELECT entity_id FROM rules WHERE COALESCE(guardian_managed, 0) = 1") else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) else {
        return Vec::new();
    };
    rows.filter_map(Result::ok).collect()
}

pub fn local_device_role(conn: &Connection) -> String {
    conn.query_row(
        "SELECT value FROM app_config WHERE key = 'device_role'",
        [],
        |r| r.get::<_, String>(0),
    )
    .unwrap_or_else(|_| "NONE".to_string())
}

pub fn local_app_mode(conn: &Connection) -> String {
    conn.query_row(
        "SELECT value FROM app_config WHERE key = 'app_mode'",
        [],
        |r| r.get::<_, String>(0),
    )
    .unwrap_or_else(|_| "SELF_CONTROL".to_string())
}

/// Garante no aparelho FILHO que regras definidas pelo responsável não podem ser
/// removidas nem afrouxadas localmente (só apertadas).
pub fn validate_local_child_rule_mutation(
    conn: &Connection,
    entity_id: &str,
    next: Option<&RuleSnapshot>,
) -> Result<(), String> {
    let is_child = local_app_mode(conn).eq_ignore_ascii_case("PARENTAL")
        && local_device_role(conn).eq_ignore_ascii_case("CHILD");
    if !is_child || !is_rule_guardian_managed(conn, entity_id) {
        return Ok(());
    }
    let Some(prev) = load_rule_snapshot(conn, entity_id).map_err(|e| e.to_string())? else {
        return Ok(());
    };
    if next.is_none() {
        return Err("Regra definida pelo responsável não pode ser removida neste aparelho.".to_string());
    }
    if is_rule_loosening(&prev, next) {
        return Err("Regra definida pelo responsável não pode ser afrouxada neste aparelho.".to_string());
    }
    Ok(())
}

fn mark_outbox_rule_tx(
    tx: &Connection,
    entity_id: &str,
    snap_hash: &[u8; 32],
    deleted: bool,
) -> Result<(), SyncError> {
    tx.execute(
        "INSERT INTO sync_outbox_rules (entity_id, snapshot_hash, deleted)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(entity_id) DO UPDATE SET
            snapshot_hash = excluded.snapshot_hash,
            deleted = excluded.deleted",
        rusqlite::params![
            entity_id,
            snap_hash.as_slice(),
            if deleted { 1i64 } else { 0i64 },
        ],
    )?;
    Ok(())
}

pub fn find_paired_device_by_x25519(
    conn: &Connection,
    x25519_public: &[u8; 32],
) -> Result<Option<PairedDevice>, SyncError> {
    let id_opt: Option<String> = conn
        .query_row(
            "SELECT device_id FROM paired_devices WHERE x25519_public = ?1 AND revoked = 0 LIMIT 1",
            [x25519_public.as_slice()],
            |r| r.get(0),
        )
        .optional()?;
    match id_opt {
        Some(id) => get_paired_device(conn, &id),
        None => Ok(None),
    }
}

enum IntervalUpsertOutcome {
    Applied,
    PendingRuleMissing,
    InvalidEmptySpan,
}

fn upsert_usage_interval_direct(
    conn: &Connection,
    interval_id: &str,
    entity_id: &str,
    device_id: &str,
    started_at_utc: i64,
    ended_at_utc: i64,
) -> Result<(), SyncError> {
    conn.execute(
        "INSERT INTO usage_intervals (
            interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced
         ) VALUES (?1, ?2, ?3, ?4, ?5, 1)
         ON CONFLICT(interval_id) DO UPDATE SET
            started_at_utc = MIN(usage_intervals.started_at_utc, excluded.started_at_utc),
            ended_at_utc = MAX(usage_intervals.ended_at_utc, excluded.ended_at_utc),
            synced = 1",
        rusqlite::params![
            interval_id,
            entity_id,
            device_id,
            started_at_utc,
            ended_at_utc
        ],
    )?;
    Ok(())
}

fn upsert_usage_interval_if_rule_exists(
    conn: &Connection,
    interval_id: &str,
    entity_id: &str,
    device_id: &str,
    started_at_utc: i64,
    ended_at_utc: i64,
) -> Result<IntervalUpsertOutcome, SyncError> {
    if ended_at_utc <= started_at_utc {
        return Ok(IntervalUpsertOutcome::InvalidEmptySpan);
    }
    let rule_exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM rules WHERE entity_id = ?1)",
        [entity_id],
        |r| r.get(0),
    )?;
    if !rule_exists {
        return Ok(IntervalUpsertOutcome::PendingRuleMissing);
    }
    upsert_usage_interval_direct(
        conn,
        interval_id,
        entity_id,
        device_id,
        started_at_utc,
        ended_at_utc,
    )?;
    Ok(IntervalUpsertOutcome::Applied)
}

fn apply_pending_intervals_for_entity_tx(
    tx: &Connection,
    entity_id: &str,
) -> Result<usize, SyncError> {
    let pending: Vec<(String, i64, String)> = {
        let mut stmt = tx.prepare(
            "SELECT device_id, seq, payload_json
             FROM sync_journal_remote
             WHERE payload_type = 'usage_interval'
               AND applied = 0
               AND rejected_reason IS NULL
             ORDER BY received_at_utc ASC, device_id ASC, seq ASC",
        )?;
        let mapped = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        mapped.collect::<Result<Vec<_>, _>>()?
    };

    let mut applied_count = 0usize;
    for (device_id, seq, payload_json) in pending {
        if let Ok(JournalPayload::UsageInterval {
            interval_id,
            entity_id: iv_entity_id,
            started_at_utc,
            ended_at_utc,
        }) = serde_json::from_str::<JournalPayload>(&payload_json)
        {
            if iv_entity_id != entity_id {
                continue;
            }
            if ended_at_utc > started_at_utc {
                upsert_usage_interval_direct(
                    tx,
                    &interval_id,
                    &iv_entity_id,
                    &device_id,
                    started_at_utc,
                    ended_at_utc,
                )?;
                applied_count += 1;
            }
            tx.execute(
                "UPDATE sync_journal_remote SET applied = 1 WHERE device_id = ?1 AND seq = ?2",
                rusqlite::params![device_id, seq],
            )?;
        }
    }
    Ok(applied_count)
}

/// Aplica intervalos remotos pendentes em `sync_journal_remote` para `entity_id` depois que a
/// regra correspondente passa a existir no banco local.
pub fn apply_pending_intervals_for_entity(
    conn: &Connection,
    entity_id: &str,
) -> Result<usize, SyncError> {
    let tx = conn.unchecked_transaction()?;
    let rule_exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM rules WHERE entity_id = ?1)",
        [entity_id],
        |r| r.get(0),
    )?;
    if !rule_exists {
        return Ok(0);
    }
    let count = apply_pending_intervals_for_entity_tx(&tx, entity_id)?;
    tx.commit()?;
    Ok(count)
}

fn record_sync_tamper(
    conn: &Connection,
    tamper_log_override: Option<&Path>,
    now_utc: i64,
    detail: &str,
) {
    record_tamper_kind(conn, tamper_log_override, now_utc, "sync_loosening_rejected", detail);
}

/// Registra um evento no log de tamper local (cofre do usuário; em testes, ao lado do banco).
pub(crate) fn record_tamper_kind(
    conn: &Connection,
    tamper_log_override: Option<&Path>,
    now_utc: i64,
    kind: &str,
    detail: &str,
) {
    if let Some(path) = tamper_log_override {
        let _ = crate::vault::log_tamper_to(path, now_utc, kind, detail);
        return;
    }
    if !cfg!(test) || crate::vault::env_override("CHRONOS_VAULT_DIR").is_some() {
        let user = crate::vault::current_user();
        crate::vault::log_tamper(&user, now_utc, kind, detail);
        return;
    }
    if let Some(db_path) = conn.path().filter(|p| !p.is_empty() && *p != ":memory:") {
        if let Some(dir) = Path::new(db_path).parent() {
            let _ = crate::vault::log_tamper_to(&dir.join("tamper.log"), now_utc, kind, detail);
        }
    }
}

/// Aplica um lote remoto verificado e atômico no banco local.
///
/// Verifica: dispositivo pareado e ativo, continuidade de `seq`, `prev_hash`,
/// assinatura Ed25519 e equivocação em reenvios. Alterações de regra que afrouxam sob
/// Anti-Burla/catraca são recusadas (regra preservada, `rejected_reason` gravado em
/// `sync_journal_remote` e evento de tamper local registrado) sem travar a corrente.
pub fn apply_remote_batch(
    conn: &Connection,
    batch: &SyncBatch,
    now_utc: i64,
) -> Result<ApplyReport, SyncError> {
    apply_remote_batch_with_tamper_log(conn, batch, now_utc, None)
}

/// Variante de [`apply_remote_batch`] que permite direcionar o registro de tamper local para
/// um caminho específico (útil em testes isolados).
pub fn apply_remote_batch_with_tamper_log(
    conn: &Connection,
    batch: &SyncBatch,
    now_utc: i64,
    tamper_log_path: Option<&Path>,
) -> Result<ApplyReport, SyncError> {
    apply_remote_batch_impl(conn, batch, now_utc, tamper_log_path, None)
}

/// Variante usada pela nuvem quando lotes anteriores do par foram pulados por `StaleKeyEpoch`:
/// re-ancora a corrente no próximo lote da época atual sem exigir os registros ilegíveis antigos.
pub(crate) fn apply_remote_batch_after_stale_epoch(
    conn: &Connection,
    batch: &SyncBatch,
    stale_skip_until: Option<u64>,
    now_utc: i64,
) -> Result<ApplyReport, SyncError> {
    apply_remote_batch_impl(conn, batch, now_utc, None, stale_skip_until)
}

/// Contexto do aparelho remetente/local para aplicar um registro (lote novo ou reprocessamento).
#[derive(Clone, Copy)]
struct ApplyCtx<'a> {
    device: &'a PairedDevice,
    local_ac: bool,
    local_role: &'a str,
    sender_is_parent: bool,
    sender_is_child: bool,
    local_is_child: bool,
    now_utc: i64,
}

/// Aplica o conteúdo de UM registro já verificado (assinatura e cadeia). Devolve `(aplicado, motivo_recusa)`.
fn apply_entry_payload(
    tx: &Connection,
    entry: &JournalEntry,
    ctx: &ApplyCtx<'_>,
    report: &mut ApplyReport,
    pending_tamper_details: &mut Vec<String>,
) -> Result<(bool, Option<String>), SyncError> {
    let ApplyCtx { device, local_ac, local_role, sender_is_parent, sender_is_child, local_is_child, now_utc } = *ctx;
    let tx = tx;
    Ok(match &entry.payload {
        JournalPayload::UsageInterval {
            interval_id,
            entity_id,
            started_at_utc,
            ended_at_utc,
        } => match upsert_usage_interval_if_rule_exists(
            &tx,
            interval_id,
            entity_id,
            &entry.device_id,
            *started_at_utc,
            *ended_at_utc,
        )? {
            IntervalUpsertOutcome::Applied => {
                report.intervals_applied += 1;
                (true, None)
            }
            IntervalUpsertOutcome::PendingRuleMissing => {
                report.intervals_pending += 1;
                (false, None)
            }
            IntervalUpsertOutcome::InvalidEmptySpan => (true, None),
        },
        JournalPayload::RuleUpsert { rule } => {
            let local_id = local_device_id_from_conn(&tx);
            let mut effective_rule = rule.clone();
            let prev = load_rule_snapshot(&tx, &effective_rule.entity_id)?;
            let prev_remote_sender =
                load_remote_rule_snapshot(&tx, &entry.device_id, &effective_rule.entity_id)?;

            // Test 8: lista vazia ou corrompida -> nunca tira a regra de onde já valia
            // (fica a última lista válida; sem nenhuma, só a origem) + aviso no log.
            if let Some(ref raw_scope) = rule.device_scope {
                let resolved = canonicalize_scope_with_successions(&tx, raw_scope);
                if resolved.is_empty() {
                    let fallback = prev
                        .as_ref()
                        .and_then(|p| p.device_scope.clone())
                        .filter(|s| !s.is_empty())
                        .or_else(|| {
                            prev_remote_sender
                                .as_ref()
                                .and_then(|r| r.device_scope.clone())
                                .filter(|s| !s.is_empty())
                        })
                        .or_else(|| find_any_valid_remote_scope(&tx, &effective_rule.entity_id))
                        .unwrap_or_else(|| vec![entry.device_id.clone()]);
                    effective_rule.device_scope = Some(fallback.clone());
                    let warn_msg = format!(
                        "Aviso: regra '{}' de {} chegou com lista de aparelhos vazia ou corrompida; mantida {:?}.",
                        effective_rule.entity_id, entry.device_id, fallback
                    );
                    eprintln!("chronos sync: {warn_msg}");
                    report.warnings.push(warn_msg);
                } else {
                    effective_rule.device_scope = Some(resolved);
                }
            }

            // Atualiza sempre o catálogo de regras remotas vistas dos pares.
            upsert_remote_rule_snapshot(&tx, &entry.device_id, &effective_rule)?;

            let skip_local_apply = if let Some(ref incoming_scope) = effective_rule.device_scope {
                let local_in_incoming = incoming_scope.iter().any(|d| d == &local_id);
                let has_separate_local = prev.as_ref().is_some_and(|p| {
                    let local_in_prev =
                        rule_applies_to_device(p.device_scope.as_deref(), &local_id);
                    let sender_in_prev = p
                        .device_scope
                        .as_deref()
                        .is_none_or(|s| s.iter().any(|d| d == &entry.device_id));
                    local_in_prev && !sender_in_prev
                });
                !local_in_incoming && has_separate_local
            } else {
                false
            };

            if skip_local_apply {
                // Regra pertence a outro(s) aparelho(s) (Test 3) ou é uma regra própria separada (Test 5):
                // registra os escritores de escopo para convergência simultânea (Test 7), sem aplicar localmente.
                if let Some(ref incoming_scope) = effective_rule.device_scope {
                    record_incoming_scope_writers_tx(
                        &tx,
                        &effective_rule.entity_id,
                        &entry.device_id,
                        entry.seq,
                        incoming_scope,
                        &effective_rule.scope_seen,
                    )?;
                }
                (true, None)
            } else {
                let causally_stale = scope_seen_max_seq_tx(
                    &tx,
                    &effective_rule.entity_id,
                    &entry.device_id,
                )? >= entry.seq;

                // Test 13: lote legado sem device_scope não apaga a lista conhecida.
                if effective_rule.device_scope.is_none() {
                    if let Some(ref p) = prev {
                        if p.device_scope.is_some() {
                            effective_rule.device_scope = p.device_scope.clone();
                        }
                    }
                }

                // Test 7: mescla adições simultâneas (quem o remetente ainda não tinha visto).
                let mut concurrent_kept: Vec<String> = Vec::new();
                if !causally_stale {
                    if let Some(ref mut incoming_scope) = effective_rule.device_scope {
                        let writers = load_scope_writers_tx(&tx, &effective_rule.entity_id)?;
                        for (scoped_dev, (writer_id, writer_seq)) in &writers {
                            if incoming_scope.iter().any(|d| d == scoped_dev) {
                                continue;
                            }
                            let sender_saw = if writer_id == &entry.device_id {
                                *writer_seq < entry.seq
                            } else {
                                effective_rule
                                    .scope_seen
                                    .get(writer_id)
                                    .copied()
                                    .unwrap_or(0)
                                    >= *writer_seq
                            };
                            if !sender_saw {
                                incoming_scope.push(scoped_dev.clone());
                                concurrent_kept.push(scoped_dev.clone());
                            }
                        }
                        if let Some(ref p) = prev {
                            if let Some(ref prev_scope) = p.device_scope {
                                for d in prev_scope {
                                    if !incoming_scope.iter().any(|x| x == d) && !writers.contains_key(d) {
                                        // Sem registro de escritor prévio conhecido: se remetente não tinha no
                                        // snapshot anterior dele, foi adição concorrente de outra fonte.
                                        let sender_had = prev_remote_sender
                                            .as_ref()
                                            .and_then(|r| r.device_scope.as_ref())
                                            .is_some_and(|s| s.iter().any(|x| x == d));
                                        if !sender_had && d != &entry.device_id {
                                            incoming_scope.push(d.clone());
                                            concurrent_kept.push(d.clone());
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                let is_concurrent = if causally_stale || sender_is_child {
                    false
                } else if prev.is_some() {
                    is_concurrent_rule_edit_tx(
                        &tx,
                        &effective_rule.entity_id,
                        &entry.device_id,
                        &effective_rule.scope_seen,
                    )?
                } else {
                    false
                };

                // Quem já tinha visto a versão daqui editou depois dela, diga o que disser o relógio: sem isso uma regra
                // gravada com data no futuro ignoraria toda edição até lá. Anti-Burla e catraca são conferidos antes da data.
                let mut incoming_ts = effective_rule.updated_at_utc;
                if let Some(p) = prev.as_ref() {
                    if !causally_stale
                        && !is_concurrent
                        && sender_saw_rule_edits_tx(
                            &tx,
                            &effective_rule.entity_id,
                            &entry.device_id,
                            &effective_rule.scope_seen,
                        )?
                    {
                        incoming_ts = incoming_ts.max(p.updated_at_utc);
                    }
                }

                let decision = if causally_stale {
                    Ok(RuleDecision::IgnoreStale)
                } else if sender_is_parent && local_is_child {
                    match prev.as_ref() {
                        Some(p) if is_concurrent => {
                            effective_rule = merge_concurrent_rules(p, &effective_rule);
                            Ok(RuleDecision::Apply)
                        }
                        Some(p) if incoming_ts < p.updated_at_utc => {
                            Ok(RuleDecision::IgnoreStale)
                        }
                        _ => Ok(RuleDecision::Apply),
                    }
                } else if sender_is_child {
                    let legacy_child_removed = prev.as_ref().is_some_and(|p| {
                        p.device_scope.is_none()
                            && effective_rule
                                .device_scope
                                .as_ref()
                                .is_some_and(|s| !s.contains(&entry.device_id))
                    });
                    match prev.as_ref() {
                        Some(p) if is_rule_loosening(p, Some(&effective_rule)) || legacy_child_removed => {
                            Err(SyncError::LooseningRejected {
                                entity_id: p.entity_id.clone(),
                                reason: "dispositivo filho não pode afrouxar regra do responsável"
                                    .into(),
                            })
                        }
                        _ if local_role.eq_ignore_ascii_case("PARENT") => {
                            Ok(RuleDecision::IgnoreStale)
                        }
                        _ => validate_rule_change(
                            prev.as_ref(),
                            Some(&effective_rule),
                            incoming_ts,
                            entry.anti_cheat_active,
                            local_ac,
                            now_utc,
                        ),
                    }
                } else {
                    // Regra sem lista vale em todos; uma lista sem este aparelho a tira daqui = afrouxar.
                    let scoped_out_here = prev.as_ref().filter(|p| {
                        p.device_scope.is_none()
                            && !rule_applies_to_device(effective_rule.device_scope.as_deref(), &local_id)
                            && (entry.anti_cheat_active
                                || local_ac
                                || p.ratchet_locked_until_utc.unwrap_or(0) > now_utc)
                    });
                    let base = match scoped_out_here {
                        Some(p) => Err(SyncError::LooseningRejected {
                            entity_id: p.entity_id.clone(),
                            reason: "outro aparelho tentou tirar deste uma regra protegida".into(),
                        }),
                        None => validate_rule_change(
                            prev.as_ref(),
                            Some(&effective_rule),
                            incoming_ts,
                            entry.anti_cheat_active,
                            local_ac,
                            now_utc,
                        ),
                    };
                    match (base, prev.as_ref()) {
                        (Err(e), _) => Err(e),
                        (Ok(_), Some(p)) if is_concurrent => {
                            effective_rule = merge_concurrent_rules(p, &effective_rule);
                            Ok(RuleDecision::Apply)
                        }
                        (other, _) => other,
                    }
                };

                match decision {
                    Ok(RuleDecision::Apply) => {
                        upsert_rule_snapshot_with_origin(
                            &tx,
                            &effective_rule,
                            sender_is_parent && local_is_child,
                            if sender_is_parent {
                                Some(entry.device_id.as_str())
                            } else {
                                None
                            },
                        )?;
                        if let Some(ref effective_scope) = effective_rule.device_scope {
                            sync_scope_writers_after_apply_tx(
                                &tx,
                                &effective_rule.entity_id,
                                &entry.device_id,
                                entry.seq,
                                effective_scope,
                                &concurrent_kept,
                            )?;
                        }
                        record_scope_seen_tx(
                            &tx,
                            &effective_rule.entity_id,
                            &entry.device_id,
                            entry.seq,
                            &effective_rule.scope_seen,
                        )?;
                        let snap_hash = rule_snapshot_hash(&effective_rule)?;
                        mark_outbox_rule_tx(&tx, &effective_rule.entity_id, &snap_hash, false)?;
                        report.rules_updated += 1;
                        let flushed =
                            apply_pending_intervals_for_entity_tx(&tx, &effective_rule.entity_id)?;
                        report.intervals_applied += flushed;
                        (true, None)
                    }
                    Ok(RuleDecision::IgnoreStale) => {
                        report.rules_ignored_stale += 1;
                        (false, None)
                    }
                    Err(SyncError::LooseningRejected { entity_id, reason }) => {
                        let msg = format!("afrouxamento de '{entity_id}' recusado: {reason}");
                        report.rules_rejected += 1;
                        pending_tamper_details.push(format!(
                            "device={} seq={}: {msg}",
                            entry.device_id, entry.seq
                        ));
                        (false, Some(msg))
                    }
                    Err(err) => return Err(err),
                }
            }
        }
        JournalPayload::RuleDelete {
            entity_id,
            deleted_at_utc,
        } => {
            mark_remote_rule_deleted_tx(&tx, &entry.device_id, entity_id, *deleted_at_utc)?;
            let prev = load_rule_snapshot(&tx, entity_id)?;
            let is_separate_local = prev.as_ref().is_some_and(|p| {
                p.device_scope
                    .as_deref()
                    .is_some_and(|s| !s.iter().any(|d| d == &entry.device_id))
            });
            if is_separate_local {
                (true, None)
            } else {
                let decision = if sender_is_parent && local_is_child {
                    match prev.as_ref() {
                        None => Ok(RuleDecision::IgnoreStale),
                        Some(p) if *deleted_at_utc < p.updated_at_utc => {
                            Ok(RuleDecision::IgnoreStale)
                        }
                        Some(_) => Ok(RuleDecision::Apply),
                    }
                } else if sender_is_child {
                    match prev.as_ref() {
                        Some(p) => Err(SyncError::LooseningRejected {
                            entity_id: p.entity_id.clone(),
                            reason: "dispositivo filho não pode remover regras do responsável".into(),
                        }),
                        None => Ok(RuleDecision::IgnoreStale),
                    }
                } else {
                    validate_rule_change(
                        prev.as_ref(),
                        None,
                        *deleted_at_utc,
                        entry.anti_cheat_active,
                        local_ac,
                        now_utc,
                    )
                };

                match decision {
                    Ok(RuleDecision::Apply) => {
                        if crate::db::move_rule_to_trash_tx(&tx, entity_id, now_utc)
                            .map_err(SyncError::Db)?
                        {
                            report.rules_deleted += 1;
                        }
                        mark_outbox_rule_tx(&tx, entity_id, &[0u8; 32], true)?;
                        (true, None)
                    }
                    Ok(RuleDecision::IgnoreStale) => {
                        report.rules_ignored_stale += 1;
                        (false, None)
                    }
                    Err(SyncError::LooseningRejected { entity_id, reason }) => {
                        let msg = format!("exclusão de '{entity_id}' recusada: {reason}");
                        report.rules_rejected += 1;
                        pending_tamper_details.push(format!(
                            "device={} seq={}: {msg}",
                            entry.device_id, entry.seq
                        ));
                        (false, Some(msg))
                    }
                    Err(err) => return Err(err),
                }
            }
        }
        JournalPayload::InstalledAppsSnapshot { platform, apps } => {
            if sender_is_child {
                let apps_json = serde_json::to_string(apps)
                    .map_err(|e| SyncError::Serialization(e.to_string()))?;
                tx.execute(
                    "UPDATE paired_devices
                     SET installed_apps_json = ?1,
                         platform = CASE WHEN ?2 != '' THEN ?2 ELSE platform END
                     WHERE device_id = ?3",
                    rusqlite::params![apps_json, platform, entry.device_id],
                )?;
            }
            (true, None)
        }
        JournalPayload::Attempt { .. }
        | JournalPayload::FocusDiary { .. }
        | JournalPayload::TamperEvent { .. }
        | JournalPayload::ParentalReport { .. } => (true, None),
        // A conta em si é gravada depois (fora da transação) por
        // `cloud::apply_guardian_account_update`, que só olha entradas aplicadas.
        JournalPayload::DeviceLabel { device_id: target, name, device_kind: kind, at_utc } => {
            // Filho não renomeia aparelho dos outros; o próprio aparelho e pais/pares podem.
            if sender_is_child && *target != device.device_id {
                (false, Some("filho não renomeia outros aparelhos".to_string()))
            } else {
                super::registry::apply_device_label(&tx, target, name.as_deref(), kind.as_deref(), *at_utc)?;
                (true, None)
            }
        }
        JournalPayload::CloudAccountUpdate { .. } => {
            if sender_is_parent && local_is_child {
                (true, None)
            } else {
                (false, Some("conta de nuvem só é aceita do responsável".to_string()))
            }
        }
        JournalPayload::FamilyMember { .. }
        | JournalPayload::FamilyMemberRemoved { .. }
        | JournalPayload::FamilyPerson { .. }
        | JournalPayload::FamilyAssign { .. } => super::family_sync::apply(&tx, &device, &entry.payload)?,
        JournalPayload::Unknown(_) => (
            false,
            Some(UNKNOWN_PAYLOAD_REASON.to_string()),
        ),
    })
}

/// VERSION-COMPAT: registro de tipo que esta versão não conhece (veio de um app mais novo).
pub(crate) const UNKNOWN_PAYLOAD_REASON: &str = "tipo de registro desconhecido (guardado até atualizar o app)";

fn apply_remote_batch_impl(
    conn: &Connection,
    batch: &SyncBatch,
    now_utc: i64,
    tamper_log_path: Option<&Path>,
    stale_skip_until: Option<u64>,
) -> Result<ApplyReport, SyncError> {
    batch.validate()?;
    // CA-15: IMMEDIATE takes the write lock up front. A DEFERRED transaction that reads first and
    // upgrades to a write later gets SQLITE_BUSY at once under WAL (busy_timeout does not apply),
    // so a concurrent local usage write would make the whole remote batch fail.
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;

    let device = get_paired_device(&tx, &batch.sender_device_id)?
        .ok_or_else(|| SyncError::UnknownDevice(batch.sender_device_id.clone()))?;
    if device.revoked {
        return Err(SyncError::RevokedDevice(device.device_id));
    }

    let verifying_key = PeerPublicKeys {
        ed25519_public: device.ed25519_public,
        x25519_public: device.x25519_public,
    }
    .verifying_key()?;

    let mut report = ApplyReport::default();
    let mut new_entries_start_idx = 0usize;

    for (idx, entry) in batch.entries.iter().enumerate() {
        if entry.seq <= device.last_seq_applied {
            entry.verify_signature(&verifying_key)?;
            let stored_hash_opt: Option<Vec<u8>> = tx
                .query_row(
                    "SELECT entry_hash FROM sync_journal_remote WHERE device_id = ?1 AND seq = ?2",
                    rusqlite::params![&device.device_id, entry.seq as i64],
                    |r| r.get(0),
                )
                .optional()?;
            let incoming_hash = entry.entry_hash()?;
            match stored_hash_opt {
                Some(stored_bytes) if slice_to_32(&stored_bytes)? == incoming_hash => {
                    report.skipped_duplicates += 1;
                    new_entries_start_idx = idx + 1;
                }
                _ => {
                    return Err(SyncError::Equivocation {
                        seq: entry.seq,
                        device_id: device.device_id,
                    });
                }
            }
        } else {
            break;
        }
    }

    let suffix = &batch.entries[new_entries_start_idx..];
    if suffix.is_empty() {
        tx.commit()?;
        return Ok(report);
    }

    let (chain_base_seq, chain_base_hash) = match stale_skip_until {
        Some(skipped_seq)
            if device.last_seq_applied < skipped_seq
                && suffix[0].seq > device.last_seq_applied
                && suffix[0].seq <= skipped_seq + 1 =>
        {
            (suffix[0].seq - 1, suffix[0].prev_hash)
        }
        _ => (device.last_seq_applied, device.last_hash_applied),
    };
    let (new_head_seq, new_head_hash) = verify_chain_from(
        suffix,
        &device.device_id,
        &verifying_key,
        chain_base_seq,
        chain_base_hash,
    )?;

    let local_ac = local_anti_cheat_active(&tx, now_utc);
    let local_role = local_device_role(&tx);
    let sender_is_parent = device.role.eq_ignore_ascii_case("PARENT");
    let sender_is_child = device.role.eq_ignore_ascii_case("CHILD");
    let local_is_child = local_role.eq_ignore_ascii_case("CHILD");
    let mut pending_tamper_details: Vec<String> = Vec::new();

    for entry in suffix {
        let entry_hash = entry.entry_hash()?;
        let payload_json = entry.payload_json()?;

        let (applied_flag, rejected_reason) = apply_entry_payload(
            &tx,
            entry,
            &ApplyCtx {
                device: &device,
                local_ac,
                local_role: &local_role,
                sender_is_parent,
                sender_is_child,
                local_is_child,
                now_utc,
            },
            &mut report,
            &mut pending_tamper_details,
        )?;

        tx.execute(
            "INSERT INTO sync_journal_remote (
                device_id, seq, prev_hash, entry_hash, payload_type, payload_json,
                created_at_utc, anti_cheat_active, sig, received_at_utc, applied, rejected_reason
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            rusqlite::params![
                entry.device_id,
                entry.seq as i64,
                entry.prev_hash.as_slice(),
                entry_hash.as_slice(),
                entry.payload.payload_type(),
                payload_json,
                entry.created_at_utc,
                if entry.anti_cheat_active { 1i64 } else { 0i64 },
                entry.sig.as_slice(),
                now_utc,
                if applied_flag { 1i64 } else { 0i64 },
                rejected_reason,
            ],
        )?;
        report.applied_entries += 1;
    }

    let batch_last_seen = batch
        .entries
        .iter()
        .map(|e| e.created_at_utc)
        .max()
        .unwrap_or(0)
        .min(now_utc);

    tx.execute(
        "UPDATE paired_devices
         SET last_seq_applied = ?1, last_hash_applied = ?2, last_seen_utc = MAX(last_seen_utc, ?3)
         WHERE device_id = ?4",
        rusqlite::params![
            new_head_seq as i64,
            new_head_hash.as_slice(),
            batch_last_seen,
            device.device_id,
        ],
    )?;

    tx.commit()?;

    for detail in pending_tamper_details {
        record_sync_tamper(conn, tamper_log_path, now_utc, &detail);
    }

    Ok(report)
}

/// Ordena lotes recebidos fora de ordem por `(sender_device_id, seq_start)` e aplica em sequência.
/// Se houver lacuna na corrente, retorna `SyncError::MissingSequence`.
pub fn apply_remote_batches(
    conn: &Connection,
    batches: &[SyncBatch],
    now_utc: i64,
) -> Result<ApplyReport, SyncError> {
    let mut ordered = batches.to_vec();
    ordered.sort_by(|a, b| {
        a.sender_device_id
            .cmp(&b.sender_device_id)
            .then_with(|| a.seq_start.cmp(&b.seq_start))
    });
    let mut total = ApplyReport::default();
    for batch in &ordered {
        let r = apply_remote_batch(conn, batch, now_utc)?;
        total.applied_entries += r.applied_entries;
        total.skipped_duplicates += r.skipped_duplicates;
        total.intervals_applied += r.intervals_applied;
        total.intervals_pending += r.intervals_pending;
        total.rules_updated += r.rules_updated;
        total.rules_deleted += r.rules_deleted;
        total.rules_ignored_stale += r.rules_ignored_stale;
        total.rules_rejected += r.rules_rejected;
        total.warnings.extend(r.warnings);
    }
    Ok(total)
}

/// Coleta todos os intervalos (`usage_intervals` + `sync_journal_remote`) que intersectam
/// `[window_start, window_end)` para uma entidade ou para todas.
pub(crate) fn collect_usage_spans_in_window(
    conn: &Connection,
    entity_filter: Option<&str>,
    window_start: i64,
    window_end: i64,
) -> Result<Vec<UsageSpan>, SyncError> {
    Ok(collect_usage_spans_with_sync_flag(conn, entity_filter, window_start, window_end)?
        .into_iter()
        .map(|(s, _)| s)
        .collect())
}

pub(crate) fn collect_usage_spans_with_sync_flag(
    conn: &Connection,
    entity_filter: Option<&str>,
    window_start: i64,
    window_end: i64,
) -> Result<Vec<(UsageSpan, bool)>, SyncError> {
    let mut spans = Vec::new();
    if window_end <= window_start {
        return Ok(spans);
    }

    if let Some(entity_id) = entity_filter {
        let mut stmt = conn.prepare(
            "SELECT entity_id, device_id, started_at_utc, ended_at_utc, COALESCE(synced, 0)
             FROM usage_intervals
             WHERE entity_id = ?1 AND ended_at_utc > ?2 AND started_at_utc < ?3",
        )?;
        let rows = stmt.query_map(rusqlite::params![entity_id, window_start, window_end], |r| {
            Ok((
                UsageSpan {
                    entity_id: r.get(0)?,
                    device_id: r.get(1)?,
                    started_at_utc: r.get(2)?,
                    ended_at_utc: r.get(3)?,
                },
                r.get::<_, i64>(4)? != 0,
            ))
        })?;
        for row in rows {
            spans.push(row?);
        }
    } else {
        let mut stmt = conn.prepare(
            "SELECT entity_id, device_id, started_at_utc, ended_at_utc, COALESCE(synced, 0)
             FROM usage_intervals
             WHERE ended_at_utc > ?1 AND started_at_utc < ?2",
        )?;
        let rows = stmt.query_map(rusqlite::params![window_start, window_end], |r| {
            Ok((
                UsageSpan {
                    entity_id: r.get(0)?,
                    device_id: r.get(1)?,
                    started_at_utc: r.get(2)?,
                    ended_at_utc: r.get(3)?,
                },
                r.get::<_, i64>(4)? != 0,
            ))
        })?;
        for row in rows {
            spans.push(row?);
        }
    }

    let mut remote_stmt = conn.prepare(
        "SELECT device_id, payload_json
         FROM sync_journal_remote
         WHERE payload_type = 'usage_interval' AND applied = 1",
    )?;
    let remote_rows = remote_stmt.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    for row in remote_rows {
        let (device_id, payload_json) = row?;
        if let Ok(JournalPayload::UsageInterval {
            entity_id,
            started_at_utc,
            ended_at_utc,
            ..
        }) = serde_json::from_str::<JournalPayload>(&payload_json)
        {
            if let Some(filter) = entity_filter {
                if entity_id != filter {
                    continue;
                }
            }
            if ended_at_utc > window_start && started_at_utc < window_end {
                spans.push((
                    UsageSpan {
                        entity_id,
                        device_id,
                        started_at_utc,
                        ended_at_utc,
                    },
                    true,
                ));
            }
        }
    }

    Ok(spans)
}

/// Aparelhos ativos permitidos no escopo da regra (`None` = regra legada sem escopo restrito;
/// nesse caso retorna `None`, os aparelhos revogados, os outros ids conhecidos e o `local_id`).
fn active_scope_filter_details(
    conn: &Connection,
    entity_id: &str,
) -> Result<
    (
        Option<std::collections::HashSet<String>>,
        std::collections::HashSet<String>,
        std::collections::HashSet<String>,
        String,
    ),
    SyncError,
> {
    let local_id = local_device_id_from_conn(conn);
    let prev_ids: std::collections::HashSet<String> = super::registry::previous_device_ids(conn)
        .into_iter()
        .collect();
    let peers = list_paired_devices(conn)?;
    let mut active_peers = std::collections::HashSet::new();
    let mut revoked_ids = std::collections::HashSet::new();
    let mut known_other_ids = prev_ids.clone();
    for p in peers {
        if p.device_id != local_id {
            known_other_ids.insert(p.device_id.clone());
        }
        if p.revoked {
            revoked_ids.insert(p.device_id);
        } else if p.device_id != local_id && !prev_ids.contains(&p.device_id) {
            active_peers.insert(p.device_id);
        }
    }

    let scope_opt = load_rule_device_scope(conn, entity_id)?;
    let allowed = scope_opt.map(|scope| {
        let mut set = std::collections::HashSet::new();
        for id in scope {
            if id == local_id {
                set.insert(id);
                set.insert("local_device".to_string());
            } else if active_peers.contains(&id) {
                set.insert(id);
            }
        }
        set
    });
    Ok((allowed, revoked_ids, known_other_ids, local_id))
}

/// Consumo total de uma entidade em `[window_start, window_end)` pela união dos intervalos
/// dos aparelhos ativos no escopo (sobreposições simultâneas contam 1×; aparelhos fora da lista
/// ou revogados/desconhecidos são ignorados).
pub fn consumed_seconds_for_entity(
    conn: &Connection,
    entity_id: &str,
    window_start: i64,
    window_end: i64,
) -> Result<i64, SyncError> {
    let spans = collect_usage_spans_with_sync_flag(conn, Some(entity_id), window_start, window_end)?;
    let (allowed_opt, revoked_ids, known_other_ids, local_id) =
        active_scope_filter_details(conn, entity_id)?;
    let intervals: Vec<(i64, i64)> = spans
        .into_iter()
        .filter(|(s, synced)| {
            let effective_id = if !synced && !known_other_ids.contains(&s.device_id) {
                local_id.as_str()
            } else {
                s.device_id.as_str()
            };
            match &allowed_opt {
                Some(allowed) => allowed.contains(effective_id),
                None => !revoked_ids.contains(effective_id),
            }
        })
        .map(|(s, _)| (s.started_at_utc, s.ended_at_utc))
        .collect();
    Ok(union_duration_in_window(&intervals, window_start, window_end))
}

/// Returns the configured non-empty `device_id` (excluding `'local_device'`), or `None` before onboarding.
pub fn configured_device_id_from_conn(conn: &Connection) -> Option<String> {
    conn.query_row(
        "SELECT value FROM app_config WHERE key = 'device_id'",
        [],
        |r| r.get::<_, String>(0),
    )
    .ok()
    .map(|s| s.trim().to_string())
    .filter(|s| !s.is_empty() && s != "local_device")
}

pub fn local_device_id_from_conn(conn: &Connection) -> String {
    configured_device_id_from_conn(conn).unwrap_or_else(|| "DEV-0001".to_string())
}

/// Migrates today's legacy `'local_device'` usage intervals to `local_device_id` once
/// without duplicating rows or double-counting. Idempotent and safe before onboarding.
pub fn migrate_today_local_device_intervals(
    conn: &Connection,
    local_device_id: &str,
    now_utc: i64,
) -> Result<usize, SyncError> {
    let target_id = local_device_id.trim();
    if target_id.is_empty() || target_id == "local_device" || !table_exists(conn, "usage_intervals") {
        return Ok(0);
    }
    if configured_device_id_from_conn(conn).is_none() {
        return Ok(0);
    }
    let (day_start, day_end, _) = crate::db::local_day_bounds_and_date(conn, now_utc);
    let has_legacy: bool = conn.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM usage_intervals
            WHERE device_id = 'local_device' AND ended_at_utc > ?1 AND started_at_utc < ?2
         )",
        rusqlite::params![day_start, day_end],
        |r| r.get(0),
    )?;
    if !has_legacy {
        return Ok(0);
    }

    // Drop legacy spans already completely covered by a real-device interval for the same entity.
    conn.execute(
        "DELETE FROM usage_intervals
         WHERE device_id = 'local_device'
           AND ended_at_utc > ?1 AND started_at_utc < ?2
           AND EXISTS (
               SELECT 1 FROM usage_intervals cur
               WHERE cur.entity_id = usage_intervals.entity_id
                 AND cur.device_id = ?3
                 AND cur.started_at_utc <= usage_intervals.started_at_utc
                 AND cur.ended_at_utc >= usage_intervals.ended_at_utc
           )",
        rusqlite::params![day_start, day_end, target_id],
    )?;

    let migrated = conn.execute(
        "UPDATE usage_intervals
         SET device_id = ?1, synced = 0
         WHERE device_id = 'local_device'
           AND ended_at_utc > ?2 AND started_at_utc < ?3",
        rusqlite::params![target_id, day_start, day_end],
    )?;
    Ok(migrated)
}

/// Captura alterações locais pendentes (`rules`, `usage_intervals` e `open_attempts`) para
/// `sync_journal_local`, sem re-emitir regras recebidas remotamente.
pub fn capture_local_outbox(
    conn: &Connection,
    keys: &DeviceKeys,
    local_device_id: &str,
    now_utc: i64,
) -> Result<usize, SyncError> {
    // S3-i: app e daemon capturam ao mesmo tempo. Uma transação IMMEDIATE (espera a vez com o busy_timeout em vez de
    // falhar ao subir de leitura para escrita) e atômica: quem lê o diário vê a captura inteira ou nada, e não envia
    // um lote parcial que se sobrepõe ao do outro processo.
    if !conn.is_autocommit() {
        return capture_local_outbox_in(conn, keys, local_device_id, now_utc);
    }
    conn.execute_batch("BEGIN IMMEDIATE")?;
    match capture_local_outbox_in(conn, keys, local_device_id, now_utc) {
        Ok(n) => {
            conn.execute_batch("COMMIT")?;
            Ok(n)
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

fn capture_local_outbox_in(
    conn: &Connection,
    keys: &DeviceKeys,
    local_device_id: &str,
    now_utc: i64,
) -> Result<usize, SyncError> {
    let anti_cheat = local_anti_cheat_active(conn, now_utc);
    let is_parental_parent = local_app_mode(conn).eq_ignore_ascii_case("PARENTAL")
        && local_device_role(conn).eq_ignore_ascii_case("PARENT");
    let is_parental_child = local_app_mode(conn).eq_ignore_ascii_case("PARENTAL")
        && local_device_role(conn).eq_ignore_ascii_case("CHILD");
    let mut emitted = 0usize;

    // 1. Regras locais criadas/editadas/apagadas (no Pai parental, apenas regras criadas como PARENTAL)
    let current_rule_ids: Vec<String> = {
        let sql = if is_parental_parent {
            "SELECT entity_id FROM rules WHERE UPPER(mode) = 'PARENTAL' ORDER BY entity_id ASC"
        } else {
            "SELECT entity_id FROM rules ORDER BY entity_id ASC"
        };
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    let mut tracked_rules: BTreeMap<String, ([u8; 32], bool)> = {
        let mut stmt = conn.prepare(
            "SELECT entity_id, snapshot_hash, deleted FROM sync_outbox_rules",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, i64>(2)? != 0,
            ))
        })?;
        let mut map = BTreeMap::new();
        for row in rows {
            let (eid, hash_vec, deleted) = row?;
            if hash_vec.len() == 32 {
                map.insert(eid, (slice_to_32(&hash_vec)?, deleted));
            }
        }
        map
    };

    let seen_peers: BTreeMap<String, u64> = list_paired_devices(conn)?
        .into_iter()
        .filter(|p| p.last_seq_applied > 0)
        .map(|p| (p.device_id, p.last_seq_applied))
        .collect();

    for eid in &current_rule_ids {
        if let Some(mut snap) = load_rule_snapshot(conn, eid)? {
            let snap_hash = rule_snapshot_hash(&snap)?;
            let needs_emit = match tracked_rules.get(eid) {
                Some((prev_hash, false)) => *prev_hash != snap_hash,
                _ => true,
            };
            if needs_emit {
                snap.scope_seen = seen_peers.clone();
                append_local_entry(
                    conn,
                    keys,
                    local_device_id,
                    now_utc,
                    anti_cheat,
                    JournalPayload::RuleUpsert { rule: snap },
                )?;
                conn.execute(
                    "INSERT INTO sync_outbox_rules (entity_id, snapshot_hash, deleted)
                     VALUES (?1, ?2, 0)
                     ON CONFLICT(entity_id) DO UPDATE SET
                        snapshot_hash = excluded.snapshot_hash,
                        deleted = 0",
                    rusqlite::params![eid, snap_hash.as_slice()],
                )?;
                emitted += 1;
            }
            tracked_rules.remove(eid);
        }
    }

    for (deleted_eid, (_prev_hash, already_deleted)) in tracked_rules {
        if !already_deleted {
            append_local_entry(
                conn,
                keys,
                local_device_id,
                now_utc,
                anti_cheat,
                JournalPayload::RuleDelete {
                    entity_id: deleted_eid.clone(),
                    deleted_at_utc: rule_delete_ts(conn, &deleted_eid, now_utc),
                },
            )?;
            conn.execute(
                "UPDATE sync_outbox_rules SET deleted = 1 WHERE entity_id = ?1",
                [&deleted_eid],
            )?;
            emitted += 1;
        }
    }

    // 2. Intervalos de uso locais (novos ou estendidos desde a última exportação)
    let _ = migrate_today_local_device_intervals(conn, local_device_id, now_utc);
    let pending_intervals: Vec<(String, String, i64, i64)> = {
        let mut stmt = conn.prepare(
            "SELECT u.interval_id, u.entity_id, u.started_at_utc, u.ended_at_utc
             FROM usage_intervals u
             LEFT JOIN sync_outbox_intervals o ON o.interval_id = u.interval_id
             WHERE u.device_id = ?1
               AND u.ended_at_utc > u.started_at_utc
               AND (o.interval_id IS NULL OR u.ended_at_utc > o.last_exported_ended_at_utc)
             ORDER BY u.started_at_utc ASC, u.interval_id ASC",
        )?;
        let rows = stmt.query_map([local_device_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })?;
        rows.collect::<Result<Vec<_>, _>>()?
    };

    for (interval_id, entity_id, started_at_utc, ended_at_utc) in pending_intervals {
        append_local_entry(
            conn,
            keys,
            local_device_id,
            now_utc,
            anti_cheat,
            JournalPayload::UsageInterval {
                interval_id: interval_id.clone(),
                entity_id,
                started_at_utc,
                ended_at_utc,
            },
        )?;
        conn.execute(
            "INSERT INTO sync_outbox_intervals (interval_id, last_exported_ended_at_utc)
             VALUES (?1, ?2)
             ON CONFLICT(interval_id) DO UPDATE SET
                last_exported_ended_at_utc = MAX(sync_outbox_intervals.last_exported_ended_at_utc, excluded.last_exported_ended_at_utc)",
            rusqlite::params![&interval_id, ended_at_utc],
        )?;
        let _ = conn.execute(
            "UPDATE usage_intervals SET synced = 1 WHERE interval_id = ?1",
            [&interval_id],
        );
        emitted += 1;
    }

    // 3. Tentativas de abertura locais
    let has_attempts_table: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'open_attempts')",
            [],
            |r| r.get(0),
        )
        .unwrap_or(false);
    if has_attempts_table {
        let pending_attempts: Vec<(String, String, String, String, i64)> = {
            let mut stmt = conn.prepare(
                "SELECT a.id, a.entity, a.rule_id, a.kind, a.ts_utc
                 FROM open_attempts a
                 LEFT JOIN sync_outbox_attempts o ON o.attempt_id = a.id
                 WHERE a.device_id = ?1 AND o.attempt_id IS NULL
                 ORDER BY a.ts_utc ASC, a.id ASC",
            )?;
            let rows = stmt.query_map([local_device_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };

        for (attempt_id, target, entity_id, attempt_kind, at_utc) in pending_attempts {
            append_local_entry(
                conn,
                keys,
                local_device_id,
                now_utc,
                anti_cheat,
                JournalPayload::Attempt {
                    entity_id,
                    target,
                    attempt_kind,
                    at_utc,
                    detail: None,
                },
            )?;
            conn.execute(
                "INSERT OR IGNORE INTO sync_outbox_attempts (attempt_id) VALUES (?1)",
                [&attempt_id],
            )?;
            emitted += 1;
        }
    }

    // 4. Lista de aplicativos instalados (apenas no Filho parental)
    if is_parental_child {
        let apps_json_opt: Option<String> = conn
            .query_row(
                "SELECT value FROM app_config WHERE key = 'local_installed_apps_json'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(apps_json) = apps_json_opt.filter(|s| !s.trim().is_empty()) {
            let current_hash = encode_hex(blake3::hash(apps_json.as_bytes()).as_bytes());
            let exported_hash: String = conn
                .query_row(
                    "SELECT value FROM app_config WHERE key = 'local_installed_apps_exported_hash'",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or_default();
            if current_hash != exported_hash {
                if let Ok(apps) = serde_json::from_str::<Vec<SyncInstalledApp>>(&apps_json) {
                    append_local_entry(
                        conn,
                        keys,
                        local_device_id,
                        now_utc,
                        anti_cheat,
                        JournalPayload::InstalledAppsSnapshot {
                            platform: std::env::consts::OS.to_string(),
                            apps,
                        },
                    )?;
                    conn.execute(
                        "INSERT INTO app_config (key, value, updated_at_utc)
                         VALUES ('local_installed_apps_exported_hash', ?1, ?2)
                         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
                        rusqlite::params![current_hash, now_utc],
                    )?;
                    emitted += 1;
                }
            }
        }
    }

    Ok(emitted)
}

pub fn prepare_parental_rules_resend(conn: &Connection, now_utc: i64) -> Result<(), SyncError> {
    conn.execute(
        "UPDATE rules SET updated_at_utc = MAX(updated_at_utc, ?1) WHERE UPPER(mode) = 'PARENTAL'",
        [now_utc],
    )?;
    conn.execute(
        "DELETE FROM sync_outbox_rules WHERE entity_id IN (SELECT entity_id FROM rules WHERE UPPER(mode) = 'PARENTAL')",
        [],
    )?;
    Ok(())
}

pub fn set_local_installed_apps_in_db(
    conn: &Connection,
    apps: &[SyncInstalledApp],
    now_utc: i64,
) -> Result<(), SyncError> {
    let json = serde_json::to_string(apps).map_err(|e| SyncError::Serialization(e.to_string()))?;
    conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc)
         VALUES ('local_installed_apps_json', ?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
        rusqlite::params![json, now_utc],
    )?;
    Ok(())
}

pub fn get_child_installed_apps_from_db(
    conn: &Connection,
    device_id: &str,
) -> Vec<SyncInstalledApp> {
    let raw_opt: Option<String> = conn
        .query_row(
            "SELECT installed_apps_json FROM paired_devices WHERE device_id = ?1",
            [device_id],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    let Some(raw) = raw_opt.filter(|s| !s.trim().is_empty()) else {
        return Vec::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

fn x25519_hash_hex(x25519_public: &[u8; 32]) -> String {
    encode_hex(blake3::hash(x25519_public).as_bytes())
}

pub fn record_left_parental_peer_hashes(conn: &Connection) -> Result<(), SyncError> {
    let is_child = local_app_mode(conn).eq_ignore_ascii_case("PARENTAL")
        && local_device_role(conn).eq_ignore_ascii_case("CHILD");
    if !is_child {
        return Ok(());
    }
    let mut hashes: Vec<String> = conn
        .query_row(
            "SELECT value FROM app_config WHERE key = 'left_parental_peer_hashes'",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    for dev in list_paired_devices(conn)? {
        if !dev.revoked && dev.role.eq_ignore_ascii_case("PARENT") {
            let h = x25519_hash_hex(&dev.x25519_public);
            if !hashes.contains(&h) {
                hashes.push(h);
            }
        }
    }
    if let Ok(json) = serde_json::to_string(&hashes) {
        conn.execute(
            "INSERT INTO app_config (key, value, updated_at_utc)
             VALUES ('left_parental_peer_hashes', ?1, 0)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [json],
        )?;
    }
    Ok(())
}

pub fn clear_left_parental_peer_hash(
    conn: &Connection,
    x25519_public: &[u8; 32],
) -> Result<(), SyncError> {
    let target = x25519_hash_hex(x25519_public);
    let mut hashes: Vec<String> = conn
        .query_row(
            "SELECT value FROM app_config WHERE key = 'left_parental_peer_hashes'",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let prev_len = hashes.len();
    hashes.retain(|h| h != &target);
    if hashes.len() != prev_len {
        let json = serde_json::to_string(&hashes)
            .map_err(|e| SyncError::Serialization(e.to_string()))?;
        conn.execute(
            "INSERT INTO app_config (key, value, updated_at_utc)
             VALUES ('left_parental_peer_hashes', ?1, 0)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [json],
        )?;
    }
    Ok(())
}

pub fn is_left_parental_peer_hash(conn: &Connection, x25519_public: &[u8; 32]) -> bool {
    let target = x25519_hash_hex(x25519_public);
    let hashes: Vec<String> = conn
        .query_row(
            "SELECT value FROM app_config WHERE key = 'left_parental_peer_hashes'",
            [],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    hashes.iter().any(|h| h == &target)
}

pub fn mark_peer_left_parental(
    conn: &Connection,
    device_id: &str,
    group_key_path: &Path,
) -> Result<bool, SyncError> {
    let updated = conn.execute(
        "UPDATE paired_devices
         SET revoked = 1,
             last_sync_status = 'left_parental',
             last_error = 'Este dispositivo saiu do modo parental.'
         WHERE device_id = ?1",
        [device_id],
    )?;
    if updated == 0 {
        return Ok(false);
    }
    if group_key_path.exists() {
        let rotated = match super::keys::GroupKeyState::load_at(group_key_path)? {
            Some(curr) => curr.rotated()?,
            None => super::keys::GroupKeyState::generate_initial()?,
        };
        rotated.save_at(group_key_path)?;
    }
    Ok(true)
}

/// Remove um aparelho pareado e rotaciona a chave simétrica do grupo (`GroupKeyState`).
pub fn unpair_device_and_rotate(
    conn: &Connection,
    device_id: &str,
    group_key_path: &Path,
) -> Result<Option<super::keys::GroupKeyState>, SyncError> {
    let removed = remove_paired_device(conn, device_id)?;
    if !removed {
        return Err(SyncError::UnknownDevice(device_id.to_string()));
    }
    let remaining = list_paired_devices(conn)?
        .into_iter()
        .filter(|d| !d.revoked)
        .count();
    if remaining == 0 {
        // Se for o último par (ex: filho despareando do único pai), limpa chave e flags locais
        if group_key_path.exists() {
            let rotated = match super::keys::GroupKeyState::load_at(group_key_path)? {
                Some(curr) => curr.rotated()?,
                None => super::keys::GroupKeyState::generate_initial()?,
            };
            rotated.save_at(group_key_path)?;
            return Ok(Some(rotated));
        }
        return Ok(None);
    }
    let rotated = match super::keys::GroupKeyState::load_at(group_key_path)? {
        Some(curr) => curr.rotated()?,
        None => super::keys::GroupKeyState::generate_initial()?,
    };
    rotated.save_at(group_key_path)?;
    Ok(Some(rotated))
}

// ---------------------------------------------------------------------------
// MULTI M2: device_scope, migração, cópia, remoção e convergência

const CFG_SUCCESSION_MAP: &str = "device_succession_map";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherDeviceRule {
    pub source_device_id: String,
    pub entity_id: String,
    pub display_name: String,
    pub daily_quota_seconds: i64,
    pub is_blocked_completely: bool,
    pub target_type: String,
    pub already_on_this_device: bool,
    pub device_scope: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyRuleOutcome {
    pub applied: bool,
    pub already_present: bool,
    pub conflict_merged: bool,
    pub warning: Option<String>,
    pub scope: Vec<String>,
}

pub(crate) fn table_exists(conn: &Connection, name: &str) -> bool {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [name],
        |r| r.get::<_, bool>(0),
    )
    .unwrap_or(false)
}

pub fn load_succession_map(conn: &Connection) -> BTreeMap<String, String> {
    conn.query_row(
        "SELECT value FROM app_config WHERE key = ?1",
        [CFG_SUCCESSION_MAP],
        |r| r.get::<_, String>(0),
    )
    .ok()
    .and_then(|s| serde_json::from_str::<BTreeMap<String, String>>(&s).ok())
    .unwrap_or_default()
}

pub fn record_device_succession_alias(
    conn: &Connection,
    old_id: &str,
    new_id: &str,
) -> Result<(), SyncError> {
    let old_id = old_id.trim();
    let new_id = new_id.trim();
    if old_id.is_empty() || new_id.is_empty() || old_id == new_id {
        return Ok(());
    }
    let mut map = load_succession_map(conn);
    map.insert(old_id.to_string(), new_id.to_string());
    let json = serde_json::to_string(&map).map_err(|e| SyncError::Serialization(e.to_string()))?;
    conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, 0)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        rusqlite::params![CFG_SUCCESSION_MAP, json],
    )?;
    Ok(())
}

pub fn resolve_device_alias(map: &BTreeMap<String, String>, id: &str) -> String {
    let mut cur = id.trim().to_string();
    for _ in 0..16 {
        let Some(next) = map.get(&cur) else {
            break;
        };
        if next == &cur {
            break;
        }
        cur = next.clone();
    }
    cur
}

pub fn canonicalize_scope_with_successions(conn: &Connection, raw: &[String]) -> Vec<String> {
    let map = load_succession_map(conn);
    let resolved: Vec<String> = raw
        .iter()
        .map(|s| resolve_device_alias(&map, s))
        .collect();
    sanitize_device_scope(&resolved)
}

pub(crate) fn rewrite_rules_device_scope_id(
    conn: &Connection,
    old_id: &str,
    new_id: &str,
) -> Result<usize, SyncError> {
    let old_id = old_id.trim();
    let new_id = new_id.trim();
    if old_id.is_empty() || new_id.is_empty() || old_id == new_id {
        return Ok(0);
    }
    let mut changed = 0usize;
    if crate::db::rules_has_column(conn, "device_scope_json") {
        let rows: Vec<(String, Option<String>)> = {
            let mut stmt = conn.prepare("SELECT entity_id, device_scope_json FROM rules")?;
            let mapped = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))?;
            mapped.collect::<Result<Vec<_>, _>>()?
        };
        for (eid, raw_opt) in rows {
            let Some(mut scope) = parse_device_scope_json(raw_opt.as_deref()) else {
                continue;
            };
            if !scope.iter().any(|d| d == old_id) {
                continue;
            }
            for d in &mut scope {
                if d == old_id {
                    *d = new_id.to_string();
                }
            }
            let cleaned = sanitize_device_scope(&scope);
            let json = serde_json::to_string(&cleaned)
                .map_err(|e| SyncError::Serialization(e.to_string()))?;
            conn.execute(
                "UPDATE rules SET device_scope_json = ?1 WHERE entity_id = ?2",
                rusqlite::params![json, eid],
            )?;
            changed += 1;
        }
    }
    Ok(changed)
}

pub fn replace_device_id_in_rule_scopes(
    conn: &Connection,
    old_id: &str,
    new_id: &str,
) -> Result<usize, SyncError> {
    let old_id = old_id.trim();
    let new_id = new_id.trim();
    if old_id.is_empty() || new_id.is_empty() || old_id == new_id {
        return Ok(0);
    }
    record_device_succession_alias(conn, old_id, new_id)?;
    let changed = rewrite_rules_device_scope_id(conn, old_id, new_id)?;

    if table_exists(conn, "sync_remote_rules") {
        let remote_rows: Vec<(String, String, String)> = {
            let mut stmt = conn.prepare("SELECT source_device_id, entity_id, rule_json FROM sync_remote_rules")?;
            let mapped = stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
            })?;
            mapped.collect::<Result<Vec<_>, _>>()?
        };
        for (src, eid, rule_json) in remote_rows {
            if let Ok(mut snap) = serde_json::from_str::<RuleSnapshot>(&rule_json) {
                if let Some(ref mut scope) = snap.device_scope {
                    if scope.iter().any(|d| d == old_id) {
                        for d in scope.iter_mut() {
                            if d == old_id {
                                *d = new_id.to_string();
                            }
                        }
                        *scope = sanitize_device_scope(scope);
                        if let Ok(new_json) = serde_json::to_string(&snap) {
                            let _ = conn.execute(
                                "UPDATE sync_remote_rules SET rule_json = ?1 WHERE source_device_id = ?2 AND entity_id = ?3",
                                rusqlite::params![new_json, src, eid],
                            );
                        }
                    }
                }
            }
        }
    }

    if table_exists(conn, "sync_rule_scope_writers") {
        let _ = conn.execute(
            "UPDATE OR IGNORE sync_rule_scope_writers SET scoped_device_id = ?1 WHERE scoped_device_id = ?2",
            rusqlite::params![new_id, old_id],
        );
        let _ = conn.execute(
            "DELETE FROM sync_rule_scope_writers WHERE scoped_device_id = ?1",
            [old_id],
        );
    }

    Ok(changed)
}

/// Migra regras antigas (`device_scope_json IS NULL`) sem afrouxar nada:
/// - aparelho com pares ativos -> todos os aparelhos do grupo (`local_id + pares ativos`)
/// - aparelho sem pares -> só ele (`[local_id]`)
/// Idempotente: regras que já possuem `device_scope_json` não são alteradas.
pub fn migrate_rule_device_scopes(conn: &Connection) -> Result<usize, SyncError> {
    if !crate::db::rules_has_column(conn, "device_scope_json") {
        return Ok(0);
    }
    let pending: i64 = conn.query_row(
        "SELECT COUNT(*) FROM rules WHERE device_scope_json IS NULL",
        [],
        |r| r.get(0),
    )?;
    if pending == 0 {
        return Ok(0);
    }
    let local_id = local_device_id_from_conn(conn);
    let prev_ids: std::collections::HashSet<String> = super::registry::previous_device_ids(conn)
        .into_iter()
        .collect();
    let mut scope = vec![local_id.clone()];
    for p in list_paired_devices(conn)? {
        if !p.revoked && p.device_id != local_id && !prev_ids.contains(&p.device_id) {
            scope.push(p.device_id);
        }
    }
    let scope = sanitize_device_scope(&scope);
    let json = serde_json::to_string(&scope).map_err(|e| SyncError::Serialization(e.to_string()))?;
    let updated = conn.execute(
        "UPDATE rules SET device_scope_json = ?1 WHERE device_scope_json IS NULL",
        [json],
    )?;
    Ok(updated)
}

fn upsert_remote_rule_snapshot(
    conn: &Connection,
    source_device_id: &str,
    rule: &RuleSnapshot,
) -> Result<(), SyncError> {
    if !table_exists(conn, "sync_remote_rules") {
        return Ok(());
    }
    let mut clean = rule.clone();
    clean.scope_seen.clear();
    let json = serde_json::to_string(&clean).map_err(|e| SyncError::Serialization(e.to_string()))?;
    conn.execute(
        "INSERT INTO sync_remote_rules (source_device_id, entity_id, rule_json, updated_at_utc, deleted)
         VALUES (?1, ?2, ?3, ?4, 0)
         ON CONFLICT(source_device_id, entity_id) DO UPDATE SET
            rule_json = excluded.rule_json,
            updated_at_utc = excluded.updated_at_utc,
            deleted = 0",
        rusqlite::params![source_device_id, rule.entity_id, json, rule.updated_at_utc],
    )?;
    Ok(())
}

fn load_remote_rule_snapshot(
    conn: &Connection,
    source_device_id: &str,
    entity_id: &str,
) -> Result<Option<RuleSnapshot>, SyncError> {
    if !table_exists(conn, "sync_remote_rules") {
        return Ok(None);
    }
    let raw_opt: Option<String> = conn
        .query_row(
            "SELECT rule_json FROM sync_remote_rules
             WHERE source_device_id = ?1 AND entity_id = ?2 AND deleted = 0",
            rusqlite::params![source_device_id, entity_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw_opt.and_then(|s| serde_json::from_str::<RuleSnapshot>(&s).ok()))
}

fn find_any_valid_remote_scope(conn: &Connection, entity_id: &str) -> Option<Vec<String>> {
    if !table_exists(conn, "sync_remote_rules") {
        return None;
    }
    let mut stmt = conn
        .prepare(
            "SELECT rule_json FROM sync_remote_rules
             WHERE entity_id = ?1 AND deleted = 0
             ORDER BY updated_at_utc DESC",
        )
        .ok()?;
    let rows = stmt.query_map([entity_id], |r| r.get::<_, String>(0)).ok()?;
    for raw in rows.flatten() {
        if let Ok(snap) = serde_json::from_str::<RuleSnapshot>(&raw) {
            if let Some(scope) = snap.device_scope {
                let cleaned = sanitize_device_scope(&scope);
                if !cleaned.is_empty() {
                    return Some(cleaned);
                }
            }
        }
    }
    None
}

fn mark_remote_rule_deleted_tx(
    conn: &Connection,
    source_device_id: &str,
    entity_id: &str,
    deleted_at_utc: i64,
) -> Result<(), SyncError> {
    if !table_exists(conn, "sync_remote_rules") {
        return Ok(());
    }
    conn.execute(
        "UPDATE sync_remote_rules
         SET deleted = 1, updated_at_utc = MAX(updated_at_utc, ?1)
         WHERE source_device_id = ?2 AND entity_id = ?3 AND updated_at_utc <= ?1",
        rusqlite::params![deleted_at_utc, source_device_id, entity_id],
    )?;
    Ok(())
}

fn load_scope_writers_tx(
    conn: &Connection,
    entity_id: &str,
) -> Result<BTreeMap<String, (String, u64)>, SyncError> {
    if !table_exists(conn, "sync_rule_scope_writers") {
        return Ok(BTreeMap::new());
    }
    let mut stmt = conn.prepare(
        "SELECT scoped_device_id, writer_device_id, writer_seq
         FROM sync_rule_scope_writers
         WHERE entity_id = ?1",
    )?;
    let rows = stmt.query_map([entity_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
        ))
    })?;
    let mut out = BTreeMap::new();
    for row in rows {
        let (scoped, writer, seq) = row?;
        out.insert(scoped, (writer, seq.max(0) as u64));
    }
    Ok(out)
}

fn record_incoming_scope_writers_tx(
    conn: &Connection,
    entity_id: &str,
    sender_id: &str,
    sender_seq: u64,
    incoming_scope: &[String],
    scope_seen: &BTreeMap<String, u64>,
) -> Result<(), SyncError> {
    if !table_exists(conn, "sync_rule_scope_writers") {
        return Ok(());
    }
    let existing = load_scope_writers_tx(conn, entity_id)?;
    for (scoped_dev, (writer_id, writer_seq)) in &existing {
        if !incoming_scope.iter().any(|d| d == scoped_dev) {
            let sender_saw = if writer_id == sender_id {
                *writer_seq < sender_seq
            } else {
                scope_seen.get(writer_id).copied().unwrap_or(0) >= *writer_seq
            };
            if sender_saw {
                conn.execute(
                    "DELETE FROM sync_rule_scope_writers WHERE entity_id = ?1 AND scoped_device_id = ?2",
                    rusqlite::params![entity_id, scoped_dev],
                )?;
            }
        }
    }
    for d in incoming_scope {
        conn.execute(
            "INSERT INTO sync_rule_scope_writers (entity_id, scoped_device_id, writer_device_id, writer_seq)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(entity_id, scoped_device_id) DO UPDATE SET
                writer_device_id = excluded.writer_device_id,
                writer_seq = excluded.writer_seq",
            rusqlite::params![entity_id, d, sender_id, sender_seq as i64],
        )?;
    }
    Ok(())
}

fn sync_scope_writers_after_apply_tx(
    conn: &Connection,
    entity_id: &str,
    sender_id: &str,
    sender_seq: u64,
    effective_scope: &[String],
    concurrent_kept: &[String],
) -> Result<(), SyncError> {
    if !table_exists(conn, "sync_rule_scope_writers") {
        return Ok(());
    }
    let existing = load_scope_writers_tx(conn, entity_id)?;
    for scoped_dev in existing.keys() {
        if !effective_scope.iter().any(|d| d == scoped_dev) {
            conn.execute(
                "DELETE FROM sync_rule_scope_writers WHERE entity_id = ?1 AND scoped_device_id = ?2",
                rusqlite::params![entity_id, scoped_dev],
            )?;
        }
    }
    for d in effective_scope {
        if concurrent_kept.iter().any(|k| k == d) {
            continue;
        }
        conn.execute(
            "INSERT INTO sync_rule_scope_writers (entity_id, scoped_device_id, writer_device_id, writer_seq)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(entity_id, scoped_device_id) DO UPDATE SET
                writer_device_id = excluded.writer_device_id,
                writer_seq = excluded.writer_seq",
            rusqlite::params![entity_id, d, sender_id, sender_seq as i64],
        )?;
    }
    Ok(())
}

fn scope_seen_max_seq_tx(
    conn: &Connection,
    entity_id: &str,
    device_id: &str,
) -> Result<u64, SyncError> {
    if !table_exists(conn, "sync_rule_scope_seen") {
        return Ok(0);
    }
    let seq: Option<i64> = conn
        .query_row(
            "SELECT max_seq FROM sync_rule_scope_seen WHERE entity_id = ?1 AND seen_device_id = ?2",
            rusqlite::params![entity_id, device_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(seq.unwrap_or(0).max(0) as u64)
}

fn record_scope_seen_tx(
    conn: &Connection,
    entity_id: &str,
    sender_id: &str,
    sender_seq: u64,
    scope_seen: &BTreeMap<String, u64>,
) -> Result<(), SyncError> {
    if !table_exists(conn, "sync_rule_scope_seen") {
        return Ok(());
    }
    let upsert = |dev: &str, seq: u64| -> Result<(), SyncError> {
        if seq == 0 {
            return Ok(());
        }
        conn.execute(
            "INSERT INTO sync_rule_scope_seen (entity_id, seen_device_id, max_seq)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(entity_id, seen_device_id) DO UPDATE SET
                max_seq = MAX(sync_rule_scope_seen.max_seq, excluded.max_seq)",
            rusqlite::params![entity_id, dev, seq as i64],
        )?;
        Ok(())
    };
    upsert(sender_id, sender_seq)?;
    for (dev, &seq) in scope_seen {
        upsert(dev, seq)?;
    }
    Ok(())
}

/// Retorna `true` se o remetente (`sender_id`) não viu todas as edições anteriores desta regra
/// registradas em `sync_rule_scope_seen`.
fn is_concurrent_rule_edit_tx(
    conn: &Connection,
    entity_id: &str,
    sender_id: &str,
    scope_seen: &BTreeMap<String, u64>,
) -> Result<bool, SyncError> {
    if !table_exists(conn, "sync_rule_scope_seen") {
        return Ok(false);
    }
    let mut stmt = conn.prepare(
        "SELECT seen_device_id, max_seq FROM sync_rule_scope_seen WHERE entity_id = ?1",
    )?;
    let rows = stmt.query_map([entity_id], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
    })?;
    for row in rows {
        let (seen_dev, max_seq_raw) = row?;
        let max_seq = max_seq_raw.max(0) as u64;
        if max_seq > 0 && seen_dev != sender_id {
            if scope_seen.get(&seen_dev).copied().unwrap_or(0) < max_seq {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// `true` só com prova: há edições registradas desta regra e o remetente viu todas. Sem registro (par antigo) = `false`.
fn sender_saw_rule_edits_tx(
    conn: &Connection,
    entity_id: &str,
    sender_id: &str,
    scope_seen: &BTreeMap<String, u64>,
) -> Result<bool, SyncError> {
    if !table_exists(conn, "sync_rule_scope_seen") {
        return Ok(false);
    }
    let known: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sync_rule_scope_seen WHERE entity_id = ?1 AND max_seq > 0",
        [entity_id],
        |r| r.get(0),
    )?;
    Ok(known > 0 && !is_concurrent_rule_edit_tx(conn, entity_id, sender_id, scope_seen)?)
}

/// Data da exclusão a anunciar: nunca antes da última versão conhecida da regra (que pode ter data no futuro).
fn rule_delete_ts(conn: &Connection, entity_id: &str, now_utc: i64) -> i64 {
    let max = |sql: &str| {
        conn.query_row(sql, [entity_id], |r| r.get::<_, Option<i64>>(0)).ok().flatten().unwrap_or(0)
    };
    now_utc
        .max(max("SELECT MAX(updated_at_utc) FROM sync_remote_rules WHERE entity_id = ?1 AND deleted = 0"))
        .max(max(
            "SELECT MAX(json_extract(payload_json, '$.rule.updated_at_utc')) FROM sync_journal_local
             WHERE payload_type = 'rule_upsert' AND json_extract(payload_json, '$.rule.entity_id') = ?1",
        ))
}

/// Mescla duas edições concorrentes de uma mesma regra de forma comutativa (mesmo resultado em
/// qualquer ordem de chegada), preservando sempre o valor mais restritivo.
fn merge_concurrent_rules(a: &RuleSnapshot, b: &RuleSnapshot) -> RuleSnapshot {
    use std::cmp::Reverse;
    let key = |r: &RuleSnapshot| {
        (
            r.updated_at_utc,
            Reverse(r.daily_quota_seconds),
            r.is_blocked_completely,
            r.display_name.clone(),
        )
    };
    let (primary, secondary) = if key(b) >= key(a) { (b, a) } else { (a, b) };

    let daily_quota_seconds = a.daily_quota_seconds.min(b.daily_quota_seconds);
    let min_w = effective_weekend_quota(a).min(effective_weekend_quota(b));
    let weekend_quota_seconds = if a.weekend_quota_seconds.is_none() && b.weekend_quota_seconds.is_none() {
        None
    } else if min_w == daily_quota_seconds {
        a.weekend_quota_seconds.or(b.weekend_quota_seconds).map(|_| min_w)
    } else {
        Some(min_w)
    };
    let is_blocked_completely = a.is_blocked_completely || b.is_blocked_completely;
    let ratchet_locked_until_utc = match (a.ratchet_locked_until_utc, b.ratchet_locked_until_utc) {
        (Some(x), Some(y)) => Some(x.max(y)),
        (x, y) => x.or(y),
    };
    let mode = if a.mode.eq_ignore_ascii_case("PARENTAL") || b.mode.eq_ignore_ascii_case("PARENTAL") {
        "PARENTAL".to_string()
    } else {
        primary.mode.clone()
    };
    let device_scope = match (&a.device_scope, &b.device_scope) {
        (Some(sa), Some(sb)) => {
            let mut combined = Vec::with_capacity(sa.len() + sb.len());
            combined.extend(sa.iter().cloned());
            combined.extend(sb.iter().cloned());
            Some(sanitize_device_scope(&combined))
        }
        _ => None,
    };

    RuleSnapshot {
        entity_id: primary.entity_id.clone(),
        display_name: primary.display_name.clone(),
        daily_quota_seconds,
        is_blocked_completely,
        mode,
        ratchet_locked_until_utc,
        updated_at_utc: a.updated_at_utc.max(b.updated_at_utc),
        target_type: primary.target_type.clone(),
        pattern: primary.pattern.clone().or_else(|| secondary.pattern.clone()),
        weekend_quota_seconds,
        schedule_json: primary.schedule_json.clone().or_else(|| secondary.schedule_json.clone()),
        reason: primary.reason.clone().or_else(|| secondary.reason.clone()),
        icon: primary.icon.clone().or_else(|| secondary.icon.clone()),
        device_scope,
        scope_seen: BTreeMap::new(),
    }
}

/// Lista os grupos/regras dos outros aparelhos ativos do grupo para a tela "Meus aparelhos".
pub fn list_other_device_rules(conn: &Connection) -> Result<Vec<OtherDeviceRule>, SyncError> {
    if !table_exists(conn, "sync_remote_rules") {
        return Ok(Vec::new());
    }
    let local_id = local_device_id_from_conn(conn);
    let prev_ids: std::collections::HashSet<String> = super::registry::previous_device_ids(conn)
        .into_iter()
        .collect();
    let active_peers: std::collections::HashSet<String> = list_paired_devices(conn)?
        .into_iter()
        .filter(|p| !p.revoked && p.device_id != local_id && !prev_ids.contains(&p.device_id))
        .map(|p| p.device_id)
        .collect();

    let rows: Vec<(String, String, String)> = {
        let mut stmt = conn.prepare(
            "SELECT source_device_id, entity_id, rule_json
             FROM sync_remote_rules
             WHERE deleted = 0
             ORDER BY source_device_id ASC, entity_id ASC",
        )?;
        let mapped = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
        })?;
        mapped.collect::<Result<Vec<_>, _>>()?
    };

    let mut out = Vec::new();
    for (source_device_id, entity_id, rule_json) in rows {
        if !active_peers.contains(&source_device_id) {
            continue;
        }
        let Ok(snap) = serde_json::from_str::<RuleSnapshot>(&rule_json) else {
            continue;
        };
        let remote_scope = snap.device_scope.clone().unwrap_or_else(|| vec![source_device_id.clone()]);
        if !remote_scope.iter().any(|d| d == &source_device_id) && snap.device_scope.is_some() {
            continue;
        }
        let local_snap = load_rule_snapshot(conn, &entity_id)?;
        let already_on_this_device = match local_snap {
            Some(ref local) => match local.device_scope.as_deref() {
                None => true,
                Some(ls) => ls.iter().any(|d| d == &local_id) && ls.iter().any(|d| d == &source_device_id),
            },
            None => false,
        };
        let effective_scope = match local_snap.as_ref().and_then(|l| l.device_scope.as_ref()) {
            Some(ls) if already_on_this_device => ls.clone(),
            _ => remote_scope,
        };
        out.push(OtherDeviceRule {
            source_device_id,
            entity_id,
            display_name: snap.display_name,
            daily_quota_seconds: snap.daily_quota_seconds,
            is_blocked_completely: snap.is_blocked_completely,
            target_type: snap.target_type,
            already_on_this_device,
            device_scope: effective_scope,
        });
    }
    Ok(out)
}

fn merge_stricter_rule(
    local: &RuleSnapshot,
    remote: &RuleSnapshot,
    target_device_id: &str,
    source_device_id: &str,
    now_utc: i64,
) -> RuleSnapshot {
    let daily_quota_seconds = local.daily_quota_seconds.min(remote.daily_quota_seconds);
    let eff_local_w = effective_weekend_quota(local);
    let eff_remote_w = effective_weekend_quota(remote);
    let min_w = eff_local_w.min(eff_remote_w);
    let weekend_quota_seconds = if local.weekend_quota_seconds.is_none()
        && remote.weekend_quota_seconds.is_none()
    {
        None
    } else if min_w == daily_quota_seconds {
        local
            .weekend_quota_seconds
            .or(remote.weekend_quota_seconds)
            .map(|_| min_w)
    } else {
        Some(min_w)
    };
    let is_blocked_completely = local.is_blocked_completely || remote.is_blocked_completely;
    let ratchet_locked_until_utc = match (local.ratchet_locked_until_utc, remote.ratchet_locked_until_utc) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
    let mut merged_scope = Vec::new();
    if let Some(ref rs) = remote.device_scope {
        merged_scope.extend(rs.iter().cloned());
    } else {
        merged_scope.push(source_device_id.to_string());
    }
    if let Some(ref ls) = local.device_scope {
        merged_scope.extend(ls.iter().cloned());
    }
    merged_scope.push(source_device_id.to_string());
    merged_scope.push(target_device_id.to_string());
    let merged_scope = sanitize_device_scope(&merged_scope);

    RuleSnapshot {
        entity_id: local.entity_id.clone(),
        display_name: local.display_name.clone(),
        daily_quota_seconds,
        is_blocked_completely,
        mode: local.mode.clone(),
        ratchet_locked_until_utc,
        updated_at_utc: now_utc.max(local.updated_at_utc).max(remote.updated_at_utc),
        target_type: local.target_type.clone(),
        pattern: local.pattern.clone(),
        weekend_quota_seconds,
        schedule_json: local.schedule_json.clone(),
        reason: local.reason.clone().or_else(|| remote.reason.clone()),
        icon: local.icon.clone().or_else(|| remote.icon.clone()),
        device_scope: Some(merged_scope),
        scope_seen: BTreeMap::new(),
    }
}

/// Copia uma regra/grupo de `source_device_id` para `target_device_id` (acrescenta à lista `device_scope`).
/// - Apertar (acrescentar aparelho) é sempre aceito.
/// - Se já está presente no escopo local e da origem, é idempotente (não duplica).
/// - Se o aparelho destino já tem uma regra própria com o mesmo `entity_id`, mantém a mais rígida
///   (menor cota / bloqueio vence) e retorna aviso ao usuário.
pub fn copy_rule_to_device(
    conn: &Connection,
    _keys: &DeviceKeys,
    source_device_id: &str,
    entity_id: &str,
    target_device_id: &str,
    now_utc: i64,
) -> Result<CopyRuleOutcome, SyncError> {
    let local_id = local_device_id_from_conn(conn);
    let target_id = target_device_id.trim();
    if target_id.is_empty() {
        return Err(SyncError::Serialization("target_device_id vazio".into()));
    }
    let local_opt = load_rule_snapshot(conn, entity_id)?;
    let remote_opt = load_remote_rule_snapshot(conn, source_device_id, entity_id)?
        .or_else(|| {
            if source_device_id == local_id {
                local_opt.clone()
            } else {
                None
            }
        });

    let Some(source_rule) = remote_opt else {
        return Err(SyncError::Db(format!(
            "Regra '{entity_id}' não encontrada em '{source_device_id}'."
        )));
    };
    let target_is_local_child = target_id == local_id
        && local_app_mode(conn).eq_ignore_ascii_case("PARENTAL")
        && local_device_role(conn).eq_ignore_ascii_case("CHILD");
    let source_is_parent = get_paired_device(conn, source_device_id)?
        .is_some_and(|d| !d.revoked && d.role.eq_ignore_ascii_case("PARENT"));
    let guardian_managed = target_is_local_child && source_is_parent;
    let origin_for_copy = if guardian_managed {
        Some(source_device_id)
    } else {
        None
    };

    match local_opt {
        None => {
            let mut scope = source_rule
                .device_scope
                .clone()
                .unwrap_or_else(|| vec![source_device_id.to_string()]);
            if !scope.iter().any(|d| d == source_device_id) {
                scope.push(source_device_id.to_string());
            }
            if !scope.iter().any(|d| d == target_id) {
                scope.push(target_id.to_string());
            }
            let scope = sanitize_device_scope(&scope);
            let mut new_rule = source_rule;
            new_rule.device_scope = Some(scope.clone());
            new_rule.updated_at_utc = now_utc.max(new_rule.updated_at_utc);
            upsert_rule_snapshot_with_origin(conn, &new_rule, guardian_managed, Some(source_device_id))?;
            let _ = apply_pending_intervals_for_entity(conn, entity_id)?;
            let _ = super::reserve::recalculate_reserve_caps_on_conn(conn, Some(entity_id), now_utc);
            Ok(CopyRuleOutcome {
                applied: true,
                already_present: false,
                conflict_merged: false,
                warning: None,
                scope,
            })
        }
        Some(local_rule) => {
            // Caso 1: mesma regra (ou cópia no pai para o filho, onde source == local_id)
            let local_scope = local_rule
                .device_scope
                .clone()
                .unwrap_or_else(|| vec![local_id.clone()]);
            let target_already = local_scope.iter().any(|d| d == target_id);
            let source_already =
                source_device_id == target_id || local_scope.iter().any(|d| d == source_device_id);

            if target_already && source_already {
                return Ok(CopyRuleOutcome {
                    applied: false,
                    already_present: true,
                    conflict_merged: false,
                    warning: None,
                    scope: local_scope,
                });
            }

            if source_device_id == local_id || source_already {
                let mut scope = local_scope;
                if !scope.iter().any(|d| d == target_id) {
                    scope.push(target_id.to_string());
                }
                let scope = sanitize_device_scope(&scope);
                let mut updated = local_rule;
                updated.device_scope = Some(scope.clone());
                updated.updated_at_utc = now_utc.max(updated.updated_at_utc);
                upsert_rule_snapshot_with_origin(conn, &updated, guardian_managed, origin_for_copy)?;
                let _ = apply_pending_intervals_for_entity(conn, entity_id)?;
                let _ = super::reserve::recalculate_reserve_caps_on_conn(conn, Some(entity_id), now_utc);
                return Ok(CopyRuleOutcome {
                    applied: true,
                    already_present: false,
                    conflict_merged: false,
                    warning: None,
                    scope,
                });
            }

            // Caso 2 (Test 5): já existia uma regra própria com o mesmo entity_id -> fica a mais rígida e avisa!
            let merged = merge_stricter_rule(
                &local_rule,
                &source_rule,
                target_id,
                source_device_id,
                now_utc,
            );
            let scope = merged.device_scope.clone().unwrap_or_default();
            upsert_rule_snapshot_with_origin(conn, &merged, guardian_managed, origin_for_copy)?;
            let _ = apply_pending_intervals_for_entity(conn, entity_id)?;
            let _ = super::reserve::recalculate_reserve_caps_on_conn(conn, Some(entity_id), now_utc);
            Ok(CopyRuleOutcome {
                applied: true,
                already_present: false,
                conflict_merged: true,
                warning: Some(
                    "Já havia uma regra local com o mesmo identificador; foi mantida a mais rígida."
                        .to_string(),
                ),
                scope,
            })
        }
    }
}

/// Remove `target_device_id` do `device_scope` da regra (afrouxar).
/// Recusado sob Anti-Burla, catraca ou quando regra é do responsável no filho (vira alerta S4).
pub fn remove_device_from_rule_scope(
    conn: &Connection,
    keys: &DeviceKeys,
    entity_id: &str,
    target_device_id: &str,
    now_utc: i64,
) -> Result<bool, SyncError> {
    let Some(mut rule) = load_rule_snapshot(conn, entity_id)? else {
        return Ok(false);
    };
    let local_id = local_device_id_from_conn(conn);
    let is_child = local_app_mode(conn).eq_ignore_ascii_case("PARENTAL")
        && local_device_role(conn).eq_ignore_ascii_case("CHILD");
    if is_child && is_rule_guardian_managed(conn, entity_id) {
        let detail = format!(
            "Tentativa de remover '{target_device_id}' da regra do responsável '{entity_id}'."
        );
        let _ = append_local_entry(
            conn,
            keys,
            &local_id,
            now_utc,
            local_anti_cheat_active(conn, now_utc),
            JournalPayload::TamperEvent {
                at_utc: now_utc,
                tamper_kind: "sync_loosening_rejected".to_string(),
                detail: detail.clone(),
            },
        );
        record_sync_tamper(conn, None, now_utc, &detail);
        return Err(SyncError::LooseningRejected {
            entity_id: entity_id.to_string(),
            reason: "Regra definida pelo responsável não pode remover aparelhos neste dispositivo."
                .into(),
        });
    }
    if local_anti_cheat_active(conn, now_utc) {
        return Err(SyncError::LooseningRejected {
            entity_id: entity_id.to_string(),
            reason: "Anti-Burla ativo: não é possível remover aparelhos da regra.".into(),
        });
    }
    if rule.ratchet_locked_until_utc.unwrap_or(0) > now_utc {
        return Err(SyncError::LooseningRejected {
            entity_id: entity_id.to_string(),
            reason: "Catraca ativa: não é possível remover aparelhos da regra.".into(),
        });
    }

    let mut scope = match rule.device_scope.clone() {
        Some(s) => s,
        None => {
            let mut all = vec![local_id.clone()];
            for p in list_paired_devices(conn)? {
                if !p.revoked {
                    all.push(p.device_id);
                }
            }
            sanitize_device_scope(&all)
        }
    };
    let prev_len = scope.len();
    scope.retain(|d| d != target_device_id);
    if scope.len() == prev_len {
        return Ok(false);
    }
    if scope.is_empty() {
        return Err(SyncError::LooseningRejected {
            entity_id: entity_id.to_string(),
            reason: "A regra precisa permanecer em pelo menos um aparelho (use excluir para removê-la)."
                .into(),
        });
    }
    rule.device_scope = Some(scope);
    rule.updated_at_utc = now_utc.max(rule.updated_at_utc);
    upsert_rule_snapshot_with_origin(conn, &rule, false, None)?;
    if table_exists(conn, "sync_rule_scope_writers") {
        let _ = conn.execute(
            "DELETE FROM sync_rule_scope_writers WHERE entity_id = ?1 AND scoped_device_id = ?2",
            rusqlite::params![entity_id, target_device_id],
        );
    }
    if table_exists(conn, "sync_rule_scope_seen") {
        let seen_peers: BTreeMap<String, u64> = list_paired_devices(conn)?
            .into_iter()
            .filter(|p| p.last_seq_applied > 0)
            .map(|p| (p.device_id, p.last_seq_applied))
            .collect();
        record_scope_seen_tx(conn, entity_id, &local_id, 0, &seen_peers)?;
    }
    let _ = super::reserve::recalculate_reserve_caps_on_conn(conn, Some(entity_id), now_utc);
    Ok(true)
}

/// M35-KEYS-REGEN: confere se a 1ª e a última entrada do diário próprio foram assinadas por `keys`.
/// Diário vazio confere (instalação nova). Assinatura ilegível (blob corrompido) conta como não conferir.
fn local_journal_signed_by(conn: &Connection, keys: &DeviceKeys, local_device_id: &str) -> Result<bool, SyncError> {
    let rows: Vec<(i64, Vec<u8>, String, i64, i64, Vec<u8>)> = {
        let mut stmt = conn.prepare(
            "SELECT seq, prev_hash, payload_json, created_at_utc, anti_cheat_active, sig FROM sync_journal_local
             WHERE seq = (SELECT MIN(seq) FROM sync_journal_local) OR seq = (SELECT MAX(seq) FROM sync_journal_local)
             ORDER BY seq ASC",
        )?;
        let it = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?;
        it.collect::<Result<Vec<_>, _>>()?
    };
    let vk = keys.verifying_key();
    for (seq, prev_hash, payload_json, created_at_utc, anti_cheat_active, sig) in rows {
        let (Ok(prev_hash), Ok(sig)) = (slice_to_32(&prev_hash), slice_to_64(&sig)) else {
            return Ok(false);
        };
        let Ok((payload, raw_payload)) = JournalEntry::payload_from_json(&payload_json) else {
            return Ok(false);
        };
        let entry = JournalEntry {
            device_id: local_device_id.to_string(),
            seq: seq.max(0) as u64,
            prev_hash,
            created_at_utc,
            anti_cheat_active: anti_cheat_active != 0,
            payload,
            sig,
            raw_payload,
        };
        if entry.verify_signature(&vk).is_err() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// M35-KEYS-REGEN (decisão do usuário 18/12): se as chaves do aparelho não assinam o diário próprio (chaves geradas de novo
/// com o banco antigo: backup restaurado, arquivo de chaves apagado, DPAPI perdida), o aparelho vira aparelho NOVO:
/// `device_id` novo (o antigo vai para `previous_device_ids`) e diário próprio do zero. Fica tudo o mais: regras (voltam ao
/// diário novo na próxima captura), modo/papel (filho parental continua parental: apagar a chave não é saída), senha do
/// responsável, pareados, diário dos outros e o que a nuvem já viu dos outros. Devolve o `device_id` novo quando trocou.
pub fn ensure_local_identity_matches_keys(
    conn: &Connection,
    keys: &DeviceKeys,
    now_utc: i64,
) -> Result<Option<String>, SyncError> {
    let old_id = local_device_id_from_conn(conn);
    if local_journal_signed_by(conn, keys, &old_id)? {
        return Ok(None);
    }
    let own_tx = conn.is_autocommit();
    if own_tx {
        conn.execute_batch("BEGIN IMMEDIATE")?;
    }
    let res = (|| -> Result<String, SyncError> {
        // Outro processo (app/daemon) pode ter trocado enquanto esperávamos a trava.
        let cur_id = local_device_id_from_conn(conn);
        if cur_id != old_id || local_journal_signed_by(conn, keys, &cur_id)? {
            return Ok(String::new());
        }
        let new_id = crate::db::generate_device_id();
        super::registry::add_previous_device_id(conn, &old_id, now_utc)?;
        // Assinada pela chave ATUAL: quem recebeu esta chave sob o id velho segue o aparelho (MULTI-12).
        let succ = super::registry::DeviceSuccession::create(
            &old_id,
            keys,
            &new_id,
            keys.ed25519_public_bytes(),
            now_utc,
        )?;
        super::registry::save_local_succession(conn, &succ)?;
        conn.execute(
            "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('device_id', ?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
            rusqlite::params![new_id, now_utc],
        )?;
        let _ = replace_device_id_in_rule_scopes(conn, &old_id, &new_id);
        for t in ["sync_journal_local", "sync_outbox_rules", "sync_outbox_intervals", "sync_outbox_attempts"] {
            conn.execute(&format!("DELETE FROM {t}"), [])?;
        }
        let mut st = super::cloud::load_state(conn);
        st.own_uploaded.clear();
        st.own_digests.clear();
        super::cloud::save_state(conn, &st, now_utc)?;
        Ok(new_id)
    })();
    match res {
        Ok(id) => {
            if own_tx {
                conn.execute_batch("COMMIT")?;
            }
            if id.is_empty() {
                Ok(None)
            } else {
                eprintln!("M35-KEYS-REGEN: chaves não assinam o diário de {old_id}; aparelho agora é {id}");
                Ok(Some(id))
            }
        }
        Err(e) => {
            if own_tx {
                let _ = conn.execute_batch("ROLLBACK");
            }
            Err(e)
        }
    }
}
/// Como [`ensure_local_identity_matches_keys`], mas não faz nada com chaves TEMPORÁRIAS (o cofre não abriu nesta execução):
/// uma falha passageira do cofre não pode virar o aparelho em aparelho novo.
pub fn ensure_local_identity_if_keys_persisted(
    conn: &Connection,
    keys: &DeviceKeys,
    now_utc: i64,
    keys_persisted: bool,
) -> Result<Option<String>, SyncError> {
    if !keys_persisted {
        return Ok(None);
    }
    ensure_local_identity_matches_keys(conn, keys, now_utc)
}

#[cfg(test)]
pub fn local_journal_signed_by_for_probe(conn: &Connection, keys: &DeviceKeys, id: &str) -> Result<bool, SyncError> {
    local_journal_signed_by(conn, keys, id)
}
