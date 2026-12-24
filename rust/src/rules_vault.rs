//! Núcleo comum do cofre (Linux `vault.rs` + Guard do Windows, CA-12 W 15/12): foto da parte protegida do banco,
//! comparação (o que o app recusaria com o Anti-Burla) e restauração. Só SQLite; nada de sistema operacional aqui.

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// app_config keys guarded by the vault.
pub const PROTECTED_KEYS: &[&str] = &[
    "anti_cheat_mode",
    "anti_cheat_nuke_until_utc",
    "anti_cheat_current_text",
    "anti_cheat_custom_texts",
    "app_mode",
    "device_role",
    "focus_filters",
    "grayscale_config",
    "adult_filter",
    "block_private_browsing",
    "block_guest_mode",
    "yt_custom_rules",
    "custom_holidays",
    "holiday_quotas",
    "tamper_reaction",
    "penalty_until",
];

pub const DAEMON_UNIT: &str = "chronos-proxy.service";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RuleRow {
    pub display_name: String,
    pub daily_quota_seconds: i64,
    pub is_blocked_completely: i64,
    pub mode: String,
    pub ratchet_locked_until_utc: Option<i64>,
    pub updated_at_utc: i64,
    pub target_type: String,
    pub pattern: Option<String>,
    pub weekend_quota_seconds: Option<i64>,
    pub schedule_json: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WlRow {
    pub display_name: String,
    pub items: String,
    pub created_at_utc: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageRow {
    pub entity_id: String,
    pub device_id: String,
    pub started_at_utc: i64,
    pub ended_at_utc: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    #[serde(default)]
    pub config: BTreeMap<String, String>,
    #[serde(default)]
    pub rules: BTreeMap<String, RuleRow>,
    #[serde(default)]
    pub whitelist: BTreeMap<String, WlRow>,
    /// Today's usage intervals (trusted UTC day).
    #[serde(default)]
    pub usage: BTreeMap<String, UsageRow>,
    /// (remaining_tokens, leisure_locked_until_utc)
    #[serde(default)]
    pub tokens: Option<(i64, i64)>,
    /// Month (`YYYYMM` in locked_tz) of the last emergency-token monthly reset.
    #[serde(default)]
    pub tokens_last_reset_month: Option<i64>,
    /// PB-5: responsáveis ativos (id → chave Ed25519 em hex, data do pareamento), para conferir a prova de saída deles.
    #[serde(default)]
    pub guardians: BTreeMap<String, (String, i64)>,
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub release_proof: String,
}

// ---------------------------------------------------------------------------
// Snapshot

pub fn day_start(now: i64) -> i64 {
    now - now.rem_euclid(86400)
}

const MONTHLY_TOKEN_CAP: i64 = 2;

pub(crate) fn table_has_column(conn: &Connection, table: &str, column: &str) -> bool {
    let Ok(mut st) = conn.prepare(&format!("PRAGMA table_info({table})")) else {
        return false;
    };
    let Ok(rows) = st.query_map([], |r| r.get::<_, String>(1)) else {
        return false;
    };
    let found = rows.flatten().any(|name| name == column);
    found
}

pub(crate) fn read_tokens_row(conn: &Connection) -> rusqlite::Result<(Option<(i64, i64)>, Option<i64>)> {
    if table_has_column(conn, "emergency_tokens", "last_reset_month") {
        let row = conn
            .query_row(
                "SELECT remaining_tokens, leisure_locked_until_utc, last_reset_month FROM emergency_tokens WHERE id = 1",
                [],
                |r| Ok(((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?), r.get::<_, i64>(2)?)),
            )
            .optional()?;
        Ok(match row {
            Some((tokens, lrm)) => (Some(tokens), Some(lrm)),
            None => (None, None),
        })
    } else {
        let tokens = conn
            .query_row(
                "SELECT remaining_tokens, leisure_locked_until_utc FROM emergency_tokens WHERE id = 1",
                [],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
            )
            .optional()?;
        Ok((tokens, None))
    }
}

pub(crate) fn snapshot_locked_tz(snap: &Snapshot) -> jiff::tz::TimeZone {
    if let Some(raw) = snap.config.get(crate::locked_tz::CONFIG_KEY) {
        if let Some(tz) = jiff::tz::TimeZone::get(raw)
            .ok()
            .filter(|tz| tz.iana_name().is_some())
        {
            return tz;
        }
    }
    crate::locked_tz::system_tz_name()
        .and_then(|name| jiff::tz::TimeZone::get(&name).ok())
        .filter(|tz| tz.iana_name().is_some())
        .unwrap_or(jiff::tz::TimeZone::UTC)
}

pub(crate) fn locked_month_at(tz: &jiff::tz::TimeZone, now_utc: i64) -> i64 {
    let lt = crate::locked_tz::local_time_info_in(tz, now_utc);
    i64::from(lt.ymd.0) * 100 + i64::from(lt.ymd.1)
}

pub fn read_snapshot(conn: &Connection, now: i64) -> rusqlite::Result<Snapshot> {
    let mut snap = Snapshot::default();
    {
        let mut st = conn.prepare("SELECT key, value FROM app_config")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        for (k, v) in rows.flatten() {
            if PROTECTED_KEYS.contains(&k.as_str()) || k == crate::locked_tz::CONFIG_KEY {
                snap.config.insert(k, v);
            } else if k == "device_id" {
                snap.device_id = v;
            } else if k == crate::guardian_release::CFG_PROOF {
                snap.release_proof = v;
            }
        }
    }
    {
        let mut st = conn.prepare(
            "SELECT entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, ratchet_locked_until_utc,
                    updated_at_utc, COALESCE(target_type, 'APP'), pattern, weekend_quota_seconds, schedule_json FROM rules",
        )?;
        let rows = st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                RuleRow {
                    display_name: r.get(1)?,
                    daily_quota_seconds: r.get(2)?,
                    is_blocked_completely: r.get(3)?,
                    mode: r.get(4)?,
                    ratchet_locked_until_utc: r.get(5)?,
                    updated_at_utc: r.get(6)?,
                    target_type: r.get(7)?,
                    pattern: r.get(8)?,
                    weekend_quota_seconds: r.get(9)?,
                    schedule_json: r.get(10)?,
                },
            ))
        })?;
        for (k, v) in rows.flatten() {
            snap.rules.insert(k, v);
        }
    }
    {
        let mut st = conn.prepare("SELECT group_id, display_name, items, created_at_utc FROM whitelist_groups")?;
        let rows = st.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, WlRow { display_name: r.get(1)?, items: r.get(2)?, created_at_utc: r.get(3)? }))
        })?;
        for (k, v) in rows.flatten() {
            snap.whitelist.insert(k, v);
        }
    }
    {
        let (today_start, today_end, _) = crate::db::local_day_bounds_and_date(conn, now);
        let mut st = conn.prepare(
            "SELECT interval_id, entity_id, device_id, started_at_utc, ended_at_utc FROM usage_intervals WHERE started_at_utc >= ?1 AND started_at_utc < ?2",
        )?;
        let rows = st.query_map([today_start, today_end], |r| {
            Ok((
                r.get::<_, String>(0)?,
                UsageRow { entity_id: r.get(1)?, device_id: r.get(2)?, started_at_utc: r.get(3)?, ended_at_utc: r.get(4)? },
            ))
        })?;
        for (k, v) in rows.flatten() {
            snap.usage.insert(k, v);
        }
    }
    if table_has_column(conn, "paired_devices", "ed25519_public") {
        let mut st = conn.prepare(
            "SELECT device_id, ed25519_public, paired_at_utc FROM paired_devices WHERE UPPER(role) = 'PARENT' AND revoked = 0",
        )?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?, r.get::<_, i64>(2)?)))?;
        for (id, key, at) in rows.flatten() {
            snap.guardians.insert(id, (crate::sync::journal::encode_hex(&key), at));
        }
    }
    let (tokens, last_reset_month) = read_tokens_row(conn)?;
    snap.tokens = tokens;
    snap.tokens_last_reset_month = last_reset_month;
    Ok(snap)
}

// ---------------------------------------------------------------------------
// Rules

pub(crate) fn cfg<'a>(s: &'a Snapshot, k: &str) -> &'a str {
    s.config.get(k).map(String::as_str).unwrap_or("")
}

/// Anti-cheat active according to a snapshot and the trusted time.
pub fn anti_cheat_active(s: &Snapshot, now: i64) -> bool {
    match cfg(s, "anti_cheat_mode") {
        "CHALLENGE" => true,
        "NUKE" => cfg(s, "anti_cheat_nuke_until_utc").parse::<i64>().unwrap_or(0) > now,
        _ => false,
    }
}

pub fn parental(s: &Snapshot) -> bool {
    cfg(s, "app_mode") == "PARENTAL"
}

pub(crate) fn json_list(v: &str) -> Vec<serde_json::Value> {
    serde_json::from_str::<Vec<serde_json::Value>>(v).unwrap_or_default()
}

pub(crate) fn added_items(prev: &str, next: &str) -> bool {
    let p = json_list(prev);
    json_list(next).iter().any(|x| !p.contains(x))
}

pub(crate) fn tokens_violation(prev: &Snapshot, next: &Snapshot, now: i64) -> bool {
    let (Some((pt, pl)), Some((nt, nl))) = (prev.tokens, next.tokens) else {
        return false;
    };
    if nl < pl {
        return true;
    }
    let tz = snapshot_locked_tz(prev);
    let current_month = locked_month_at(&tz, now);
    let prev_lrm = prev.tokens_last_reset_month;
    let next_lrm = next.tokens_last_reset_month;
    if prev_lrm.is_some() && next_lrm.is_none() {
        return true;
    }
    if let Some(nlrm) = next_lrm {
        if nlrm > current_month {
            return true;
        }
        if let Some(plrm) = prev_lrm {
            if nlrm < plrm {
                return true;
            }
        }
    }
    if nt > pt {
        let prev_month = prev_lrm.unwrap_or(0);
        let legitimate_monthly_reset = (0..=MONTHLY_TOKEN_CAP).contains(&nt)
            && current_month > prev_month
            && next_lrm == Some(current_month);
        if !legitimate_monthly_reset {
            return true;
        }
    }
    false
}

/// PB-5: `next` é o filho liberado pela saída do último responsável? A chave, o id do filho e a data do pareamento
/// vêm da foto protegida (`prev`), nunca do banco que o usuário edita.
pub fn guardian_released(prev: &Snapshot, next: &Snapshot) -> bool {
    if !parental(prev)
        || cfg(prev, "device_role") != "CHILD"
        || cfg(next, "app_mode") != "SELF_CONTROL"
        || cfg(next, "device_role") != "NONE"
        || !next.guardians.is_empty()
    {
        return false;
    }
    let Ok(proof) = serde_json::from_str::<crate::guardian_release::ReleaseProof>(&next.release_proof) else {
        return false;
    };
    let Some((key_hex, paired_at)) = prev.guardians.get(&proof.guardian_id) else { return false };
    let key: Option<[u8; 32]> = crate::sync::journal::decode_hex_vec(key_hex).ok().and_then(|k| k.try_into().ok());
    proof.at_utc >= *paired_at && key.is_some_and(|k| proof.verify(&k, &prev.device_id))
}

/// Changes that are not allowed while anti-cheat is active (empty = everything allowed).
pub fn diff_violations(prev: &Snapshot, next: &Snapshot, now: i64) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    if !anti_cheat_active(prev, now) {
        return v;
    }
    // PB-5: o último responsável saiu e assinou. O Nuke segue até o fim: aí só a troca de modo é aceita.
    let released = guardian_released(prev, next);
    if released && cfg(prev, "anti_cheat_mode") != "NUKE" {
        return v;
    }

    // Anti-cheat itself: only the vault `unlock` may turn it off; NUKE may only be extended.
    let (pm, nm) = (cfg(prev, "anti_cheat_mode"), cfg(next, "anti_cheat_mode"));
    let pn = cfg(prev, "anti_cheat_nuke_until_utc").parse::<i64>().unwrap_or(0);
    let nn = cfg(next, "anti_cheat_nuke_until_utc").parse::<i64>().unwrap_or(0);
    let mode_ok = pm == nm || (pm == "CHALLENGE" && nm == "NUKE" && nn > now);
    if !mode_ok || (nm == "NUKE" && nn < pn) {
        v.push("Anti-Burla desligado sem o desafio".to_string());
    }
    for k in ["anti_cheat_custom_texts", "app_mode", "device_role"] {
        if cfg(prev, k) != cfg(next, k) && !(released && k != "anti_cheat_custom_texts") {
            v.push(format!("Configuração protegida alterada ({k})"));
        }
    }
    let prev_tz = cfg(prev, crate::locked_tz::CONFIG_KEY);
    if !prev_tz.is_empty() && cfg(next, crate::locked_tz::CONFIG_KEY) != prev_tz {
        v.push("Fuso horário travado alterado".to_string());
    }
    // A new challenge text is drawn each time the challenge closes: it must come from the
    // pool (built-in + the user's texts saved before anti-cheat).
    let next_text = cfg(next, "anti_cheat_current_text");
    if next_text != cfg(prev, "anti_cheat_current_text")
        && !crate::engine::challenge_pool(cfg(prev, "anti_cheat_custom_texts")).iter().any(|t| t.trim() == next_text.trim())
    {
        v.push("Texto do desafio trocado por um texto fora da lista".to_string());
    }

    // Rules: existing rules can only be renamed or tightened.
    for (id, p) in &prev.rules {
        match next.rules.get(id) {
            None => v.push(format!("Regra '{}' apagada", p.display_name)),
            Some(n) => {
                let eff_pw = if p.is_blocked_completely == 1 {
                    0
                } else {
                    p.weekend_quota_seconds.filter(|&w| w > 0).unwrap_or(p.daily_quota_seconds)
                };
                let eff_nw = n.weekend_quota_seconds.filter(|&w| w > 0).unwrap_or(n.daily_quota_seconds);
                let weekend_loosened = if p.is_blocked_completely == 1 {
                    n.weekend_quota_seconds.unwrap_or(0) > 0 && n.weekend_quota_seconds != p.weekend_quota_seconds
                } else {
                    eff_nw > eff_pw
                };
                let loosened = n.daily_quota_seconds > p.daily_quota_seconds
                    || (n.mode != p.mode && !(released && n.mode == "SELF_CONTROL"))
                    || n.target_type != p.target_type
                    || !crate::engine::same_json_text(p.pattern.as_deref().unwrap_or(""), n.pattern.as_deref().unwrap_or(""))
                    || weekend_loosened
                    || !crate::engine::same_json_text(
                        p.schedule_json.as_deref().unwrap_or(""),
                        n.schedule_json.as_deref().unwrap_or(""),
                    )
                    || (p.is_blocked_completely == 1 && n.is_blocked_completely == 0)
                    || n.ratchet_locked_until_utc.unwrap_or(0) < p.ratchet_locked_until_utc.unwrap_or(0);
                if loosened {
                    v.push(format!("Regra '{}' afrouxada", p.display_name));
                }
            }
        }
    }

    // Whitelist: removing groups tightens; adding/changing loosens.
    for (id, n) in &next.whitelist {
        match prev.whitelist.get(id) {
            None => v.push(format!("Lista branca '{}' criada", n.display_name)),
            Some(p) if p.items != n.items => v.push(format!("Lista branca '{}' alterada", n.display_name)),
            _ => {}
        }
    }

    // Usage: today's time can only grow.
    let mut usage_lowered = false;
    for (id, p) in &prev.usage {
        match next.usage.get(id) {
            None => usage_lowered = true,
            Some(n) if n.ended_at_utc < p.ended_at_utc || n.started_at_utc > p.started_at_utc => usage_lowered = true,
            _ => {}
        }
    }
    if usage_lowered {
        v.push("Tempo de uso de hoje apagado".to_string());
    }

    if tokens_violation(prev, next, now) {
        v.push("Tokens de emergência alterados".to_string());
    }

    // Filters (same rules the app enforces).
    let pf: crate::db::FocusFilters = serde_json::from_str(cfg(prev, "focus_filters")).unwrap_or_default();
    let nf: crate::db::FocusFilters = serde_json::from_str(cfg(next, "focus_filters")).unwrap_or_default();
    if !cfg(prev, "focus_filters").is_empty() && crate::db::validate_focus_filters_anti_cheat(&pf, &nf, true).is_err() {
        v.push("Filtros de conteúdo afrouxados".to_string());
    }
    if !cfg(prev, "grayscale_config").is_empty() {
        let pg: crate::grayscale::GrayscaleConfig =
            serde_json::from_str(cfg(prev, "grayscale_config")).unwrap_or_default();
        let ng: crate::grayscale::GrayscaleConfig =
            serde_json::from_str(cfg(next, "grayscale_config")).unwrap_or_default();
        if crate::grayscale::validate_anti_cheat(&pg, &ng, true).is_err() {
            v.push("Tons de cinza afrouxados".to_string());
        }
    }
    if let (Ok(pa), Ok(na)) = (
        serde_json::from_str::<crate::adult::AdultFilterSettings>(cfg(prev, "adult_filter")),
        serde_json::from_str::<crate::adult::AdultFilterSettings>(cfg(next, "adult_filter")),
    ) {
        if crate::adult::is_loosening(&pa, &na) {
            v.push("Filtro de conteúdo adulto afrouxado".to_string());
        }
    } else if !cfg(prev, "adult_filter").is_empty() && cfg(next, "adult_filter").is_empty() {
        v.push("Filtro de conteúdo adulto apagado".to_string());
    }
    if cfg(prev, "block_private_browsing") != "0" && cfg(next, "block_private_browsing") == "0" {
        v.push("Bloqueio da guia anônima desligado".to_string());
    }
    if cfg(prev, "block_guest_mode") != "0" && cfg(next, "block_guest_mode") == "0" {
        v.push("Bloqueio do modo convidado desligado".to_string());
    }
    if added_items(cfg(prev, "yt_custom_rules"), cfg(next, "yt_custom_rules")) {
        v.push("Tipos personalizados do YouTube adicionados".to_string());
    }
    if added_items(cfg(prev, "custom_holidays"), cfg(next, "custom_holidays")) {
        v.push("Feriado adicionado".to_string());
    }
    if cfg(prev, "holiday_quotas") != cfg(next, "holiday_quotas") {
        let pq: serde_json::Value = serde_json::from_str(cfg(prev, "holiday_quotas")).unwrap_or_default();
        let nq: serde_json::Value = serde_json::from_str(cfg(next, "holiday_quotas")).unwrap_or_default();
        let raised = nq.as_object().is_some_and(|nm| {
            nm.iter().any(|(k, nv)| {
                let p = pq.get(k).and_then(|x| x.as_i64());
                nv.as_i64().is_some_and(|n| p.is_none_or(|p| n > p))
            })
        });
        if raised {
            v.push("Cota de feriado aumentada".to_string());
        }
    }
    if cfg(prev, "tamper_reaction") == "restore_penalty" && cfg(next, "tamper_reaction") != "restore_penalty" {
        v.push("Penalidade por burla desligada".to_string());
    }
    if cfg(next, "penalty_until").parse::<i64>().unwrap_or(0) < cfg(prev, "penalty_until").parse::<i64>().unwrap_or(0) {
        v.push("Penalidade encerrada antes da hora".to_string());
    }
    v
}

pub(crate) fn now_ts() -> i64 {
    crate::trusted_time::system_now_secs()
}

/// Puts the protected state of `prev` back into the database (new rules are kept).
pub fn restore(conn: &mut Connection, prev: &Snapshot, next: &Snapshot) -> rusqlite::Result<()> {
    restore_at(conn, prev, next, now_ts())
}

pub(crate) fn restore_at(conn: &mut Connection, prev: &Snapshot, next: &Snapshot, now: i64) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    let ts = now;
    for k in PROTECTED_KEYS {
        match prev.config.get(*k) {
            Some(val) => {
                tx.execute(
                    "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, ?3)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
                    (k, val, ts),
                )?;
            }
            None => {
                tx.execute("DELETE FROM app_config WHERE key = ?1", [k])?;
            }
        }
    }
    if let Some(tz_val) = prev.config.get(crate::locked_tz::CONFIG_KEY) {
        tx.execute(
            "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
            (crate::locked_tz::CONFIG_KEY, tz_val, ts),
        )?;
    }
    for (id, r) in &prev.rules {
        // Keep a legitimate rename made in the meantime.
        let name = next.rules.get(id).map(|n| n.display_name.clone()).unwrap_or_else(|| r.display_name.clone());
        tx.execute(
            "INSERT OR REPLACE INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode,
                ratchet_locked_until_utc, updated_at_utc, target_type, pattern, weekend_quota_seconds, schedule_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            rusqlite::params![
                id,
                name,
                r.daily_quota_seconds.min(next.rules.get(id).map_or(i64::MAX, |n| n.daily_quota_seconds)),
                r.is_blocked_completely.max(next.rules.get(id).map_or(0, |n| n.is_blocked_completely)),
                r.mode,
                r.ratchet_locked_until_utc,
                ts,
                r.target_type,
                r.pattern,
                r.weekend_quota_seconds,
                r.schedule_json
            ],
        )?;
    }
    for (id, n) in &next.whitelist {
        if prev.whitelist.get(id) != Some(n) {
            tx.execute("DELETE FROM whitelist_groups WHERE group_id = ?1", [id])?;
        }
    }
    for (id, w) in &prev.whitelist {
        if next.whitelist.contains_key(id) && next.whitelist.get(id) != Some(w) {
            tx.execute(
                "INSERT OR REPLACE INTO whitelist_groups (group_id, display_name, items, created_at_utc) VALUES (?1, ?2, ?3, ?4)",
                (id, &w.display_name, &w.items, w.created_at_utc),
            )?;
        }
    }
    for (id, u) in &prev.usage {
        let ended = u.ended_at_utc.max(next.usage.get(id).map_or(0, |n| n.ended_at_utc));
        tx.execute(
            "INSERT OR REPLACE INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            (id, &u.entity_id, &u.device_id, u.started_at_utc, ended),
        )?;
    }
    if let Some((pt, pl)) = prev.tokens {
        let preserve_next = !tokens_violation(prev, next, now) && next.tokens.is_some();
        let target_tokens = if preserve_next {
            next.tokens.map_or(pt, |(nt, _)| nt)
        } else {
            pt
        };
        let target_lrm = if preserve_next {
            next.tokens_last_reset_month.or(prev.tokens_last_reset_month)
        } else {
            prev.tokens_last_reset_month
        };
        let has_lrm = table_has_column(&tx, "emergency_tokens", "last_reset_month");
        if preserve_next {
            if let (true, Some(lrm)) = (has_lrm, target_lrm) {
                tx.execute(
                    "UPDATE emergency_tokens SET remaining_tokens = ?1, leisure_locked_until_utc = MAX(leisure_locked_until_utc, ?2), last_reset_month = ?3 WHERE id = 1",
                    (target_tokens, pl, lrm),
                )?;
            } else {
                tx.execute(
                    "UPDATE emergency_tokens SET remaining_tokens = ?1, leisure_locked_until_utc = MAX(leisure_locked_until_utc, ?2) WHERE id = 1",
                    (target_tokens, pl),
                )?;
            }
        } else if let (true, Some(lrm)) = (has_lrm, target_lrm) {
            tx.execute(
                "UPDATE emergency_tokens SET remaining_tokens = MIN(remaining_tokens, ?1), leisure_locked_until_utc = MAX(leisure_locked_until_utc, ?2), last_reset_month = ?3 WHERE id = 1",
                (target_tokens, pl, lrm),
            )?;
        } else {
            tx.execute(
                "UPDATE emergency_tokens SET remaining_tokens = MIN(remaining_tokens, ?1), leisure_locked_until_utc = MAX(leisure_locked_until_utc, ?2) WHERE id = 1",
                (target_tokens, pl),
            )?;
        }
    }
    tx.commit()
}

pub(crate) fn set_config_conn(conn: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
        (key, value, now_ts()),
    )?;
    Ok(())
}

/// Next local midnight after `now` (unix seconds).
pub(crate) fn next_local_midnight(conn: &Connection, now: i64) -> i64 {
    crate::locked_tz::day_bounds_and_date_for_conn(conn, now).1
}

/// Resultado de um ciclo do guarda do banco (Guard do Windows; o Linux usa `vault::sync`).
#[derive(Debug, Default, PartialEq)]
pub struct DbGuardOutcome {
    pub violations: Vec<String>,
    pub restored: bool,
    /// PB-5: o último responsável saiu com prova válida; o Anti-Burla do filho pode ser desligado no serviço.
    pub guardian_released: bool,
}

/// Arquivo da foto do guarda do banco (pasta só do serviço).
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct DbGuardFile {
    #[serde(default)]
    pub snapshot: Snapshot,
    /// Desde quando a burla atual está pendente (folga para a liberação legítima chegar ao guard).
    #[serde(default)]
    pub pending_since: Option<i64>,
}

/// CA-12 W: um ciclo "foto → comparar → restaurar" do banco do usuário.
/// - 1ª vez (sem foto ou foto ilegível): só grava a foto, nunca restaura a partir de lixo.
/// - `enforce = false` (Anti-Burla não está ativo no guard): aceita tudo e atualiza a foto.
/// - burla: fica pendente por `grace_secs` (o app grava OFF no banco antes de avisar o guard); se continuar, o banco
///   volta à foto e `violations` sai com `restored = true` (o chamador registra o tamper).
pub fn guard_db_cycle(
    snapshot_path: &std::path::Path,
    db_path: &std::path::Path,
    now: i64,
    enforce: bool,
    grace_secs: i64,
) -> Result<DbGuardOutcome, String> {
    if !db_path.is_file() {
        return Err(format!("banco ausente: {}", db_path.display()));
    }
    let saved: Option<DbGuardFile> = std::fs::read_to_string(snapshot_path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok());
    let save = |file: &DbGuardFile| -> Result<(), String> {
        let json = serde_json::to_string(file).map_err(|e| e.to_string())?;
        let tmp = snapshot_path.with_extension("json.tmp");
        std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, snapshot_path).map_err(|e| e.to_string())
    };
    let mut conn = Connection::open(db_path).map_err(|e| e.to_string())?;
    let _ = conn.busy_timeout(std::time::Duration::from_millis(2000));
    let next = read_snapshot(&conn, now).map_err(|e| e.to_string())?;
    let Some(saved) = saved else {
        save(&DbGuardFile { snapshot: next, pending_since: None })?;
        return Ok(DbGuardOutcome::default());
    };
    let violations = if enforce { diff_violations(&saved.snapshot, &next, now) } else { Vec::new() };
    if violations.is_empty() {
        let guardian_released = enforce && guardian_released(&saved.snapshot, &next);
        if next != saved.snapshot || saved.pending_since.is_some() {
            save(&DbGuardFile { snapshot: next, pending_since: None })?;
        }
        return Ok(DbGuardOutcome { guardian_released, ..Default::default() });
    }
    let since = saved.pending_since.unwrap_or(now);
    if now - since < grace_secs {
        if saved.pending_since.is_none() {
            save(&DbGuardFile { snapshot: saved.snapshot, pending_since: Some(now) })?;
        }
        return Ok(DbGuardOutcome { violations, ..Default::default() });
    }
    let prev = saved.snapshot;
    restore_at(&mut conn, &prev, &next, now).map_err(|e| e.to_string())?;
    if cfg(&prev, "tamper_reaction") == "restore_penalty" {
        let until = next_local_midnight(&conn, now);
        let _ = set_config_conn(&conn, "penalty_until", &until.to_string());
    }
    let fixed = read_snapshot(&conn, now).unwrap_or(prev);
    save(&DbGuardFile { snapshot: fixed, pending_since: None })?;
    Ok(DbGuardOutcome { violations, restored: true, ..Default::default() })
}

#[cfg(test)]
mod guard_db_cycle_tests {
    use super::*;

    const SCHEMA: &str = "CREATE TABLE app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_utc INTEGER NOT NULL);
         CREATE TABLE rules (entity_id TEXT PRIMARY KEY, display_name TEXT NOT NULL, daily_quota_seconds INTEGER NOT NULL,
            is_blocked_completely INTEGER NOT NULL DEFAULT 0, mode TEXT NOT NULL, ratchet_locked_until_utc INTEGER,
            updated_at_utc INTEGER NOT NULL, target_type TEXT NOT NULL DEFAULT 'APP', pattern TEXT,
            weekend_quota_seconds INTEGER, schedule_json TEXT);
         CREATE TABLE usage_intervals (interval_id TEXT PRIMARY KEY, entity_id TEXT NOT NULL, device_id TEXT NOT NULL,
            started_at_utc INTEGER NOT NULL, ended_at_utc INTEGER NOT NULL, synced INTEGER NOT NULL DEFAULT 0);
         CREATE TABLE whitelist_groups (group_id TEXT PRIMARY KEY, display_name TEXT NOT NULL, items TEXT NOT NULL, created_at_utc INTEGER NOT NULL);
         CREATE TABLE emergency_tokens (id INTEGER PRIMARY KEY, remaining_tokens INTEGER NOT NULL, leisure_locked_until_utc INTEGER NOT NULL, last_reset_month INTEGER NOT NULL);
         INSERT INTO emergency_tokens VALUES (1, 2, 0, 0);
         INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, updated_at_utc, target_type, pattern)
            VALUES ('r1', 'Parental Win', 0, 1, 'SELF_CONTROL', 1, 'GROUP', '{\"apps\":[],\"sites\":[\"example.com\"]}');";

    fn setup(name: &str, ab: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("chronos_gdc_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("chronos.db");
        let c = Connection::open(&db).unwrap();
        c.execute_batch(SCHEMA).unwrap();
        c.execute("INSERT INTO app_config VALUES ('anti_cheat_mode', ?1, 1)", [ab]).unwrap();
        (dir.join("db_snapshot.json"), db)
    }
    fn rule(db: &std::path::Path) -> (i64, i64) {
        let c = Connection::open(db).unwrap();
        c.query_row("SELECT is_blocked_completely, daily_quota_seconds FROM rules WHERE entity_id='r1'", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap_or((-1, -1))
    }
    fn exec(db: &std::path::Path, sql: &str) {
        Connection::open(db).unwrap().execute_batch(sql).unwrap();
    }

    #[test]
    fn ca12w_1_first_run_only_saves_snapshot() {
        let (snap, db) = setup("first", "CHALLENGE");
        let out = guard_db_cycle(&snap, &db, 1000, true, 0).unwrap();
        assert!(out.violations.is_empty() && !out.restored);
        assert!(snap.is_file(), "1ª vez grava a foto");
    }

    #[test]
    fn ca12w_2_loosened_rule_under_ab_is_restored() {
        let (snap, db) = setup("loosen", "CHALLENGE");
        guard_db_cycle(&snap, &db, 1000, true, 0).unwrap();
        exec(&db, "UPDATE rules SET is_blocked_completely=0, daily_quota_seconds=86400 WHERE entity_id='r1'");
        let out = guard_db_cycle(&snap, &db, 1005, true, 0).unwrap();
        assert!(out.restored && !out.violations.is_empty(), "{out:?}");
        assert_eq!(rule(&db), (1, 0));
        // ciclo seguinte: nada a fazer
        assert_eq!(guard_db_cycle(&snap, &db, 1010, true, 0).unwrap(), DbGuardOutcome::default());
    }

    #[test]
    fn ca12w_3_deleted_rule_and_ab_off_under_ab_are_restored() {
        let (snap, db) = setup("delete", "CHALLENGE");
        guard_db_cycle(&snap, &db, 1000, true, 0).unwrap();
        exec(&db, "DELETE FROM rules; UPDATE app_config SET value='OFF' WHERE key='anti_cheat_mode';");
        let out = guard_db_cycle(&snap, &db, 1005, true, 0).unwrap();
        assert!(out.restored);
        assert_eq!(rule(&db), (1, 0));
        let mode: String = Connection::open(&db).unwrap()
            .query_row("SELECT value FROM app_config WHERE key='anti_cheat_mode'", [], |r| r.get(0)).unwrap();
        assert_eq!(mode, "CHALLENGE");
    }

    #[test]
    fn ca12w_4_without_ab_changes_are_accepted() {
        let (snap, db) = setup("off", "OFF");
        guard_db_cycle(&snap, &db, 1000, true, 0).unwrap();
        exec(&db, "UPDATE rules SET is_blocked_completely=0, daily_quota_seconds=86400 WHERE entity_id='r1'");
        let out = guard_db_cycle(&snap, &db, 1005, true, 0).unwrap();
        assert!(!out.restored && out.violations.is_empty());
        assert_eq!(rule(&db), (0, 86400));
    }

    #[test]
    fn ca12w_5_tightening_under_ab_is_accepted() {
        let (snap, db) = setup("tight", "CHALLENGE");
        exec(&db, "UPDATE rules SET is_blocked_completely=0, daily_quota_seconds=3600 WHERE entity_id='r1'");
        guard_db_cycle(&snap, &db, 1000, true, 0).unwrap();
        exec(&db, "UPDATE rules SET daily_quota_seconds=600 WHERE entity_id='r1'");
        let out = guard_db_cycle(&snap, &db, 1005, true, 0).unwrap();
        assert!(!out.restored, "{out:?}");
        assert_eq!(rule(&db), (0, 600));
    }

    #[test]
    fn ca12w_6_missing_db_is_error_and_corrupt_snapshot_resets() {
        let (snap, db) = setup("missing", "CHALLENGE");
        std::fs::remove_file(&db).unwrap();
        assert!(guard_db_cycle(&snap, &db, 1000, true, 0).is_err(), "banco ausente → erro (o chamador decide)");
        let (snap2, db2) = setup("corrupt", "CHALLENGE");
        std::fs::write(&snap2, b"{nao e json").unwrap();
        let out = guard_db_cycle(&snap2, &db2, 1000, true, 0).unwrap();
        assert!(!out.restored, "foto ilegível = 1ª vez, nunca restaurar a partir de lixo");
        assert!(std::fs::read_to_string(&snap2).unwrap().starts_with('{'));
        assert!(serde_json::from_str::<DbGuardFile>(&std::fs::read_to_string(&snap2).unwrap()).is_ok());
    }

    #[test]
    fn ca12w_7_grace_lets_legit_release_arrive_then_restores() {
        let (snap, db) = setup("grace", "CHALLENGE");
        guard_db_cycle(&snap, &db, 1000, true, 8).unwrap();
        exec(&db, "UPDATE rules SET is_blocked_completely=0 WHERE entity_id='r1'");
        let o1 = guard_db_cycle(&snap, &db, 1005, true, 8).unwrap();
        assert!(!o1.restored && !o1.violations.is_empty(), "dentro da folga: pendente, sem restaurar");
        assert_eq!(rule(&db).0, 0);
        let o2 = guard_db_cycle(&snap, &db, 1010, true, 8).unwrap();
        assert!(!o2.restored, "1005+8 > 1010: ainda na folga");
        let o3 = guard_db_cycle(&snap, &db, 1013, true, 8).unwrap();
        assert!(o3.restored, "{o3:?}");
        assert_eq!(rule(&db).0, 1);
    }

    #[test]
    fn ca12w_8_release_reaching_guard_within_grace_is_accepted() {
        let (snap, db) = setup("release", "CHALLENGE");
        guard_db_cycle(&snap, &db, 1000, true, 8).unwrap();
        exec(&db, "UPDATE app_config SET value='OFF' WHERE key='anti_cheat_mode'");
        assert!(!guard_db_cycle(&snap, &db, 1005, true, 8).unwrap().restored);
        // o guard aceitou o desafio (ab_state OFF) → enforce=false
        assert_eq!(guard_db_cycle(&snap, &db, 1010, false, 8).unwrap(), DbGuardOutcome::default());
        exec(&db, "UPDATE rules SET is_blocked_completely=0 WHERE entity_id='r1'");
        assert!(!guard_db_cycle(&snap, &db, 1015, true, 8).unwrap().restored, "foto já tem AB OFF: nada a proteger");
        assert_eq!(rule(&db).0, 0);
    }
}
