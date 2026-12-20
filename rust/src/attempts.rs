//! Breath before opening (10-minute grace window) and open-attempt tracking (`open_attempts`).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::db;

pub const ALLOWED_BREATH_SECONDS: [i64; 5] = [0, 5, 10, 20, 30];
pub const BREATH_GRACE_SECS: i64 = 600;
pub const ANTI_REPEAT_SECS: i64 = 5;

pub const ATTEMPT_KIND_BLOCKED: &str = "blocked";
pub const ATTEMPT_KIND_GAVE_UP: &str = "gave_up";
pub const ATTEMPT_KIND_OPENED: &str = "opened";

static ATTEMPT_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn is_valid_attempt_kind(kind: &str) -> bool {
    matches!(kind, ATTEMPT_KIND_BLOCKED | ATTEMPT_KIND_GAVE_UP | ATTEMPT_KIND_OPENED)
}

pub fn normalize_breath_seconds(secs: i64) -> i64 {
    if secs <= 0 {
        0
    } else if secs <= 7 {
        5
    } else if secs <= 15 {
        10
    } else if secs <= 25 {
        20
    } else {
        30
    }
}

/// Returns whether `entity_id` currently has an active 10-minute breath grace window at `now_utc`.
pub fn has_active_breath_grace_at(entity_id: &str, now_utc: i64) -> bool {
    breath_grace_until_at(entity_id, now_utc).is_some_and(|until| until > now_utc)
}

/// Returns the expiration timestamp of `entity_id`'s breath grace window on `conn` if active at `now_utc`.
pub fn breath_grace_until_on_conn(
    conn: &rusqlite::Connection,
    entity_id: &str,
    now_utc: i64,
) -> Option<i64> {
    let clean = entity_id.trim();
    if clean.is_empty() {
        return None;
    }
    let until: Option<i64> = conn
        .query_row(
            "SELECT granted_until_utc FROM breath_grace WHERE entity_id = ?1",
            [clean],
            |r| r.get(0),
        )
        .ok();
    until.filter(|u| *u > now_utc)
}

/// Returns the expiration timestamp of `entity_id`'s breath grace window if active at `now_utc`.
pub fn breath_grace_until_at(entity_id: &str, now_utc: i64) -> Option<i64> {
    let clean = entity_id.trim();
    if clean.is_empty() {
        return None;
    }
    let conn_mutex = db::try_get_conn()?;
    let conn = conn_mutex.lock();
    breath_grace_until_on_conn(&conn, clean, now_utc)
}

/// Grants a 10-minute breath grace window for `entity_id` starting at `now_utc`.
pub fn grant_breath_grace_at(entity_id: &str, now_utc: i64) -> Result<i64, String> {
    let clean = entity_id.trim();
    if clean.is_empty() {
        return Err("Entidade inválida.".to_string());
    }
    let until = now_utc.saturating_add(BREATH_GRACE_SECS);
    let conn_mutex = db::try_get_conn().ok_or_else(|| "Banco de dados não inicializado.".to_string())?;
    let conn = conn_mutex.lock();
    conn.execute(
        "INSERT INTO breath_grace (entity_id, granted_until_utc)
         VALUES (?1, ?2)
         ON CONFLICT(entity_id) DO UPDATE SET granted_until_utc = excluded.granted_until_utc",
        rusqlite::params![clean, until],
    )
    .map_err(|e| e.to_string())?;
    Ok(until)
}

pub fn grant_breath_grace(entity_id: &str) -> Result<i64, String> {
    grant_breath_grace_at(entity_id, crate::trusted_time::now_secs())
}

/// Records the start of a breath prompt for `entity_id` at `now_utc`.
/// Preserves an existing active start (within `breath_seconds + 300s`) so repeated alerts
/// or a second tab do not reset an ongoing countdown.
pub fn record_breath_start_at(entity_id: &str, now_utc: i64) -> Result<(), String> {
    let clean = entity_id.trim();
    if clean.is_empty() {
        return Err("Entidade inválida.".to_string());
    }
    let conn_mutex = db::try_get_conn().ok_or_else(|| "Banco de dados não inicializado.".to_string())?;
    let conn = conn_mutex.lock();

    let rule: Option<(String, i64)> = conn
        .query_row(
            "SELECT entity_id, COALESCE(breath_seconds, 0)
             FROM rules
             WHERE LOWER(entity_id) = LOWER(?1)
             LIMIT 1",
            [clean],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    let Some((canonical_id, breath_seconds)) = rule else {
        return Err("Regra não encontrada.".to_string());
    };
    if breath_seconds <= 0 {
        return Err("Respiro não configurado para esta regra.".to_string());
    }

    let existing: Option<i64> = conn
        .query_row(
            "SELECT started_at_utc FROM breath_starts WHERE LOWER(entity_id) = LOWER(?1) LIMIT 1",
            [&canonical_id],
            |r| r.get(0),
        )
        .ok();
    if let Some(prev) = existing {
        if prev <= now_utc && now_utc.saturating_sub(prev) <= breath_seconds.saturating_add(300) {
            return Ok(());
        }
    }

    conn.execute("DELETE FROM breath_starts WHERE LOWER(entity_id) = LOWER(?1)", [&canonical_id])
        .map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO breath_starts (entity_id, started_at_utc) VALUES (?1, ?2)",
        rusqlite::params![canonical_id, now_utc],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn record_breath_start(entity_id: &str) -> Result<(), String> {
    record_breath_start_at(entity_id, crate::trusted_time::now_secs())
}

/// Clears any recorded breath start for `entity_id` (e.g., when user gives up).
pub fn clear_breath_start(entity_id: &str) {
    let clean = entity_id.trim();
    if clean.is_empty() {
        return;
    }
    if let Some(conn_mutex) = db::try_get_conn() {
        let conn = conn_mutex.lock();
        let _ = conn.execute(
            "DELETE FROM breath_starts WHERE LOWER(entity_id) = LOWER(?1)",
            [clean],
        );
    }
}

/// Validates that `entity_id` is an existing rule with `breath_seconds > 0` and has a breath start
/// recorded at least `breath_seconds` earlier (not in the future), then grants the 10-minute grace window.
pub fn complete_breath_at(entity_id: &str, now_utc: i64) -> Result<i64, String> {
    let clean = entity_id.trim();
    if clean.is_empty() {
        return Err("Entidade inválida.".to_string());
    }
    let conn_mutex = db::try_get_conn().ok_or_else(|| "Banco de dados não inicializado.".to_string())?;
    let conn = conn_mutex.lock();

    let rule: Option<(String, i64)> = conn
        .query_row(
            "SELECT entity_id, COALESCE(breath_seconds, 0)
             FROM rules
             WHERE LOWER(entity_id) = LOWER(?1)
             LIMIT 1",
            [clean],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    let Some((canonical_id, breath_seconds)) = rule else {
        return Err("Regra não encontrada.".to_string());
    };
    if breath_seconds <= 0 {
        return Err("Respiro não configurado para esta regra.".to_string());
    }

    let started_at: Option<i64> = conn
        .query_row(
            "SELECT started_at_utc FROM breath_starts WHERE LOWER(entity_id) = LOWER(?1) LIMIT 1",
            [&canonical_id],
            |r| r.get(0),
        )
        .ok();
    let Some(started_at) = started_at else {
        return Err("Respiro não iniciado.".to_string());
    };

    if started_at > now_utc {
        return Err("Início do respiro inválido.".to_string());
    }
    let elapsed = now_utc.saturating_sub(started_at);
    if elapsed < breath_seconds {
        return Err("Aguarde o fim do respiro.".to_string());
    }
    if elapsed > breath_seconds.saturating_add(300) {
        conn.execute(
            "DELETE FROM breath_starts WHERE LOWER(entity_id) = LOWER(?1)",
            [&canonical_id],
        )
        .map_err(|e| e.to_string())?;
        return Err("Respiro expirado, comece de novo.".to_string());
    }

    conn.execute(
        "DELETE FROM breath_starts WHERE LOWER(entity_id) = LOWER(?1)",
        [&canonical_id],
    )
    .map_err(|e| e.to_string())?;

    let until = now_utc.saturating_add(BREATH_GRACE_SECS);
    conn.execute(
        "INSERT INTO breath_grace (entity_id, granted_until_utc)
         VALUES (?1, ?2)
         ON CONFLICT(entity_id) DO UPDATE SET granted_until_utc = excluded.granted_until_utc",
        rusqlite::params![canonical_id, until],
    )
    .map_err(|e| e.to_string())?;
    Ok(until)
}

/// Records an open attempt (`blocked`, `gave_up`, `opened`) at `now_utc`.
/// Deduplicates repeats for the same entity and kind within [`ANTI_REPEAT_SECS`] (< 5 s).
pub fn record_attempt_at(entity: &str, rule_id: &str, kind: &str, now_utc: i64) -> bool {
    let clean_entity = entity.trim();
    let clean_rule = rule_id.trim();
    let clean_kind = kind.trim();
    if clean_entity.is_empty()
        || clean_rule.is_empty()
        || !is_valid_attempt_kind(clean_kind)
    {
        return false;
    }
    let Some(conn_mutex) = db::try_get_conn() else {
        return false;
    };
    let conn = conn_mutex.lock();

    let is_recent_repeat: bool = conn
        .query_row(
            "SELECT EXISTS(
                SELECT 1 FROM open_attempts
                WHERE LOWER(entity) = LOWER(?1)
                  AND kind = ?2
                  AND ABS(?3 - ts_utc) < ?4
            )",
            rusqlite::params![clean_entity, clean_kind, now_utc, ANTI_REPEAT_SECS],
            |r| r.get(0),
        )
        .unwrap_or(false);
    if is_recent_repeat {
        return false;
    }

    let device_id: String = conn
        .query_row(
            "SELECT value FROM app_config WHERE key = 'device_id'",
            [],
            |r| r.get(0),
        )
        .unwrap_or_else(|_| "DEV-0001".to_string());

    let seq = ATTEMPT_SEQ.fetch_add(1, Ordering::Relaxed);
    let id = format!("{}_{}_{}_{}", device_id, clean_kind, now_utc, seq);

    conn.execute(
        "INSERT INTO open_attempts (id, entity, rule_id, kind, ts_utc, device_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        rusqlite::params![id, clean_entity, clean_rule, clean_kind, now_utc, device_id],
    )
    .is_ok()
}

pub fn record_attempt(entity: &str, rule_id: &str, kind: &str) -> bool {
    record_attempt_at(entity, rule_id, kind, crate::trusted_time::now_secs())
}

/// Counts attempts today (local day) for a rule or entity (used by block screens: "N× hoje").
pub fn attempts_today_for_rule_at(rule_id_or_entity: &str, now_utc: i64) -> i64 {
    let clean = rule_id_or_entity.trim();
    if clean.is_empty() {
        return 0;
    }
    let Some(conn_mutex) = db::try_get_conn() else {
        return 0;
    };
    let conn = conn_mutex.lock();
    let (day_start, day_end, _) = db::local_day_bounds_and_date(&conn, now_utc);
    conn.query_row(
        "SELECT COUNT(*) FROM open_attempts
         WHERE (LOWER(rule_id) = LOWER(?1) OR LOWER(entity) = LOWER(?1))
           AND ts_utc >= ?2 AND ts_utc < ?3",
        rusqlite::params![clean, day_start, day_end],
        |r| r.get(0),
    )
    .unwrap_or(0)
}

pub fn attempts_today_for_rule(rule_id_or_entity: &str) -> i64 {
    attempts_today_for_rule_at(rule_id_or_entity, crate::trusted_time::now_secs())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DailyAttemptsPoint {
    pub day_label: String,
    pub date_str: String,
    pub total_count: i64,
    pub blocked_count: i64,
    pub gave_up_count: i64,
    pub opened_count: i64,
    pub is_today: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TopAttemptEntity {
    pub rule_id: String,
    pub display_name: String,
    pub target_type: String,
    pub total_count: i64,
    pub blocked_count: i64,
    pub gave_up_count: i64,
    pub opened_count: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttemptsSummary {
    pub total_today: i64,
    pub blocked_today: i64,
    pub gave_up_today: i64,
    pub opened_today: i64,
    pub total_7d: i64,
    pub gave_up_7d: i64,
    pub daily_breakdown_7d: Vec<DailyAttemptsPoint>,
    pub top_entities_7d: Vec<TopAttemptEntity>,
}

pub fn get_attempts_summary_at(days: u32, now_utc: i64) -> AttemptsSummary {
    let empty = AttemptsSummary {
        total_today: 0,
        blocked_today: 0,
        gave_up_today: 0,
        opened_today: 0,
        total_7d: 0,
        gave_up_7d: 0,
        daily_breakdown_7d: Vec::new(),
        top_entities_7d: Vec::new(),
    };
    let Some(conn_mutex) = db::try_get_conn() else {
        return empty;
    };
    let _ = crate::locked_tz::locked_tz();
    let conn = conn_mutex.lock();
    let days_i64 = days.clamp(1, 30) as i64;
    let (today_start, today_end, today_str) = db::local_day_bounds_and_date(&conn, now_utc);
    let window_start =
        db::local_day_bounds_and_date(&conn, today_start + 43200 - (days_i64 - 1) * 86400).0;

    let mut daily_map: HashMap<String, (i64, i64, i64, i64)> = HashMap::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT chronos_localdate(ts_utc) AS d,
                COUNT(*) AS total,
                SUM(CASE WHEN kind = 'blocked' THEN 1 ELSE 0 END) AS blocked_c,
                SUM(CASE WHEN kind = 'gave_up' THEN 1 ELSE 0 END) AS gave_up_c,
                SUM(CASE WHEN kind = 'opened' THEN 1 ELSE 0 END) AS opened_c
         FROM open_attempts
         WHERE ts_utc >= ?1 AND ts_utc < ?2
         GROUP BY d",
    ) {
        if let Ok(rows) = stmt.query_map([window_start, today_end], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
            ))
        }) {
            for (d, tot, blk, gu, op) in rows.flatten() {
                daily_map.insert(d, (tot, blk, gu, op));
            }
        }
    }

    let mut daily_breakdown_7d = Vec::new();
    let mut total_7d = 0;
    let mut gave_up_7d = 0;
    for offset in (0..days_i64).rev() {
        let day_ts = today_start - offset * 86400 + 43200;
        let info = crate::locked_tz::local_time_info_for_conn(&conn, day_ts);
        let date_str = info.today_date;
        let dow = info.dow;
        let day_label = match dow {
            0 => "Dom",
            1 => "Seg",
            2 => "Ter",
            3 => "Qua",
            4 => "Qui",
            5 => "Sex",
            _ => "Sáb",
        }
        .to_string();
        let (tot, blk, gu, op) = daily_map.get(&date_str).copied().unwrap_or((0, 0, 0, 0));
        total_7d += tot;
        gave_up_7d += gu;
        daily_breakdown_7d.push(DailyAttemptsPoint {
            day_label,
            date_str: date_str.clone(),
            total_count: tot,
            blocked_count: blk,
            gave_up_count: gu,
            opened_count: op,
            is_today: date_str == today_str,
        });
    }

    let (total_today, blocked_today, gave_up_today, opened_today) =
        daily_map.get(&today_str).copied().unwrap_or((0, 0, 0, 0));

    let mut top_entities_7d = Vec::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT a.rule_id,
                COALESCE(NULLIF(TRIM(r.display_name), ''), MAX(a.entity), a.rule_id) AS dname,
                COALESCE(r.target_type, 'APP') AS ttype,
                COUNT(*) AS total,
                SUM(CASE WHEN a.kind = 'blocked' THEN 1 ELSE 0 END) AS blocked_c,
                SUM(CASE WHEN a.kind = 'gave_up' THEN 1 ELSE 0 END) AS gave_up_c,
                SUM(CASE WHEN a.kind = 'opened' THEN 1 ELSE 0 END) AS opened_c
         FROM open_attempts a
         LEFT JOIN rules r ON LOWER(r.entity_id) = LOWER(a.rule_id)
         WHERE a.ts_utc >= ?1 AND a.ts_utc < ?2
         GROUP BY LOWER(a.rule_id)
         ORDER BY total DESC, gave_up_c DESC, dname ASC
         LIMIT 10",
    ) {
        if let Ok(rows) = stmt.query_map([window_start, today_end], |r| {
            Ok(TopAttemptEntity {
                rule_id: r.get(0)?,
                display_name: r.get(1)?,
                target_type: r.get(2)?,
                total_count: r.get(3)?,
                blocked_count: r.get(4)?,
                gave_up_count: r.get(5)?,
                opened_count: r.get(6)?,
            })
        }) {
            top_entities_7d = rows.flatten().collect();
        }
    }

    AttemptsSummary {
        total_today,
        blocked_today,
        gave_up_today,
        opened_today,
        total_7d,
        gave_up_7d,
        daily_breakdown_7d,
        top_entities_7d,
    }
}

pub fn get_attempts_summary(days: u32) -> AttemptsSummary {
    get_attempts_summary_at(days, crate::trusted_time::now_secs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn init_temp_db(tag: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let db_file = std::env::temp_dir().join(format!("chronos_attempts_{tag}_{nanos}.db"));
        let _ = std::fs::remove_file(&db_file);
        db::init_db(db_file.to_str().unwrap()).unwrap();
        db_file
    }

    #[test]
    fn breath_grace_lasts_ten_minutes_and_expires_with_trusted_time() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("grace");

        let t0 = 1_750_000_000;
        assert!(!has_active_breath_grace_at("youtube", t0));

        let until = grant_breath_grace_at("youtube", t0).unwrap();
        assert_eq!(until, t0 + 600);
        assert!(has_active_breath_grace_at("youtube", t0));
        assert!(has_active_breath_grace_at("youtube", t0 + 599));
        // Exactly at 10 min (600 s), grace has expired.
        assert!(!has_active_breath_grace_at("youtube", t0 + 600));
        assert!(!has_active_breath_grace_at("other_rule", t0 + 10));

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn open_attempts_dedupe_within_5_seconds_and_aggregate_summary() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("dedupe");

        crate::engine::save_rule(
            "yt_rule",
            "YouTube",
            1800,
            "SELF_CONTROL",
            "SITE",
            "youtube.com",
            None,
            None,
        )
        .unwrap();

        let base = 1_750_000_000;
        assert!(record_attempt_at("youtube.com", "yt_rule", ATTEMPT_KIND_BLOCKED, base));
        // Within < 5s for same entity and kind: must NOT count again.
        assert!(!record_attempt_at("youtube.com", "yt_rule", ATTEMPT_KIND_BLOCKED, base + 4));
        // Exactly at 5s: counts again.
        assert!(record_attempt_at("youtube.com", "yt_rule", ATTEMPT_KIND_BLOCKED, base + 5));
        // Different kind ("gave_up") counts separately.
        assert!(record_attempt_at("youtube.com", "yt_rule", ATTEMPT_KIND_GAVE_UP, base + 6));
        assert!(record_attempt_at("youtube.com", "yt_rule", ATTEMPT_KIND_OPENED, base + 20));
        // Invalid kind is rejected.
        assert!(!record_attempt_at("youtube.com", "yt_rule", "unknown", base + 30));

        assert_eq!(attempts_today_for_rule_at("yt_rule", base + 25), 4);
        let summary = get_attempts_summary_at(7, base + 25);
        assert_eq!(summary.total_today, 4);
        assert_eq!(summary.blocked_today, 2);
        assert_eq!(summary.gave_up_today, 1);
        assert_eq!(summary.opened_today, 1);
        assert_eq!(summary.total_7d, 4);
        assert_eq!(summary.gave_up_7d, 1);
        assert_eq!(summary.top_entities_7d.len(), 1);
        assert_eq!(summary.top_entities_7d[0].display_name, "YouTube");
        assert_eq!(summary.top_entities_7d[0].total_count, 4);
        assert_eq!(summary.top_entities_7d[0].gave_up_count, 1);

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn sec1_complete_breath_requires_existing_rule_start_and_elapsed_time() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("sec1_breath_gate");

        crate::engine::save_rule(
            "yt_breath",
            "YouTube",
            1800,
            "SELF_CONTROL",
            "SITE",
            "youtube.com",
            None,
            None,
        )
        .unwrap();
        crate::engine::set_rule_breath_seconds("yt_breath", 30).unwrap();

        // 1. Sem início registrado -> recusa
        assert!(crate::screen_guard::complete_breath_at("yt_breath", None, 1_750_000_000).is_err());

        // 2. Regra inexistente -> recusa (tanto start quanto complete)
        assert!(record_breath_start_at("regra_que_nao_existe", 1_750_000_000).is_err());
        assert!(crate::screen_guard::complete_breath_at("regra_que_nao_existe", None, 1_750_000_100).is_err());

        // 3. Início há 5 s com respiro de 30 s -> recusa
        let t0 = 1_750_000_000;
        record_breath_start_at("yt_breath", t0).unwrap();
        assert!(crate::screen_guard::complete_breath_at("yt_breath", None, t0 + 5).is_err());
        assert!(!has_active_breath_grace_at("yt_breath", t0 + 5));

        // 4. Início há 31 s -> concede (e consome o início para impedir reuso)
        let until = crate::screen_guard::complete_breath_at("yt_breath", Some("youtube.com"), t0 + 31).unwrap();
        assert_eq!(until, t0 + 31 + BREATH_GRACE_SECS);
        assert!(has_active_breath_grace_at("yt_breath", t0 + 31));
        assert!(crate::screen_guard::complete_breath_at("yt_breath", None, t0 + 700).is_err());

        // 5. Relógio voltando (início no futuro) -> recusa
        record_breath_start_at("yt_breath", t0 + 2000).unwrap();
        assert!(crate::screen_guard::complete_breath_at("yt_breath", None, t0 + 1900).is_err());
        assert!(!has_active_breath_grace_at("yt_breath", t0 + 1900));

        // 6. Desistir limpa o início registrado
        clear_breath_start("yt_breath");
        assert!(crate::screen_guard::complete_breath_at("yt_breath", None, t0 + 2100).is_err());

        // 7. Limite exato (+300 s aceita) e expirado (+301 s recusa e apaga início)
        let t1 = t0 + 3000;
        record_breath_start_at("yt_breath", t1).unwrap();
        let exact_ok = crate::screen_guard::complete_breath_at("yt_breath", None, t1 + 30 + 300);
        assert!(exact_ok.is_ok(), "limite exato +300s deve aceitar: {exact_ok:?}");

        let t2 = t0 + 5000;
        record_breath_start_at("yt_breath", t2).unwrap();
        let expired = crate::screen_guard::complete_breath_at("yt_breath", None, t2 + 30 + 301);
        assert_eq!(
            expired.err().as_deref(),
            Some("Respiro expirado, comece de novo."),
            "após +301s deve recusar como expirado"
        );
        // Início expirado foi apagado: tentar novamente (mesmo em t2 + 35) diz não iniciado
        assert_eq!(
            crate::screen_guard::complete_breath_at("yt_breath", None, t2 + 35)
                .err()
                .as_deref(),
            Some("Respiro não iniciado.")
        );

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn breath_expiration_respects_dev_clock() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev_dev = crate::profile::is_dev();
        crate::profile::set_dev(true);
        crate::trusted_time::reset_dev_time_offset();

        let db_file = init_temp_db("breath_dev_clock");
        crate::engine::save_rule("yt_dev", "YouTube", 1800, "SELF_CONTROL", "SITE", "youtube.com", None, None).unwrap();
        crate::engine::set_rule_breath_seconds("yt_dev", 30).unwrap();

        crate::screen_guard::start_breath("yt_dev").unwrap();
        crate::trusted_time::add_dev_time_offset_secs(3600);
        let res = crate::screen_guard::complete_breath("yt_dev", Some("youtube.com"));
        assert_eq!(res.err().as_deref(), Some("Respiro expirado, comece de novo."));

        crate::trusted_time::reset_dev_time_offset();
        crate::profile::set_dev(prev_dev);
        let _ = std::fs::remove_file(db_file);
    }

    #[cfg(unix)]
    #[test]
    fn tz_lock_e3b1_3_attempts_today_follow_locked_tz() {
        struct TzGuard(Option<std::ffi::OsString>);
        impl TzGuard {
            fn set(tz: &str) -> Self {
                extern "C" {
                    fn tzset();
                }
                let prev = std::env::var_os("TZ");
                std::env::set_var("TZ", tz);
                unsafe {
                    tzset();
                }
                Self(prev)
            }
        }
        impl Drop for TzGuard {
            fn drop(&mut self) {
                extern "C" {
                    fn tzset();
                }
                crate::locked_tz::invalidate_cache();
                match &self.0 {
                    Some(v) => std::env::set_var("TZ", v),
                    None => std::env::remove_var("TZ"),
                }
                unsafe {
                    tzset();
                }
            }
        }

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _tz = TzGuard::set("Europe/Lisbon");
        let db_file = init_temp_db("e3b1_attempts");

        db::set_config(crate::locked_tz::CONFIG_KEY, "America/Sao_Paulo").unwrap();
        crate::locked_tz::set_cache_for_test(
            jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap(),
        );

        // Monday 2026-12-07 22:30 SP = Tuesday 2026-12-08 01:30 UTC (and 01:30 Lisbon!)
        let attempt_2230_sp = jiff::civil::date(2026, 12, 8)
            .at(1, 30, 0, 0)
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .unwrap()
            .timestamp()
            .as_second();

        assert!(record_attempt_at("youtube.com", "yt", "blocked", attempt_2230_sp));
        assert_eq!(attempts_today_for_rule_at("yt", attempt_2230_sp), 1);

        let summary = get_attempts_summary_at(7, attempt_2230_sp);
        let _ = std::fs::remove_file(db_file);

        assert_eq!(summary.total_today, 1, "tentativa às 22:30 SP deve aparecer em hoje");
        assert_eq!(summary.blocked_today, 1);
        let last = summary.daily_breakdown_7d.last().unwrap();
        assert_eq!(last.date_str, "2026-12-07");
        assert_eq!(last.day_label, "Seg");
        assert!(last.is_today);
        assert_eq!(last.total_count, 1);
    }
}
