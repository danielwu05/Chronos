//! Breath before opening (10-minute grace window) and open-attempt tracking (`open_attempts`).

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Once, OnceLock};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};

use crate::db;

pub const ALLOWED_BREATH_SECONDS: [i64; 5] = [0, 5, 10, 20, 30];
pub const BREATH_GRACE_SECS: i64 = 600;
pub const ANTI_REPEAT_SECS: i64 = 5;

const DB_WRITE_WAIT_MS: u64 = 100;
const FLUSH_BUSY_WAIT_MS: u64 = 0;
const FLUSH_IDLE_WAIT_MS: u64 = 80;
const FLUSH_BATCH_LIMIT: usize = 50;
const DEFAULT_BUSY_TIMEOUT_MS: u64 = 5000;
const MAX_PENDING_ATTEMPTS: usize = 500;
pub(crate) const DB_BUSY_MESSAGE: &str =
    "O Chronos está gravando outros dados agora. Tente de novo em alguns segundos.";

pub const ATTEMPT_KIND_BLOCKED: &str = "blocked";
pub const ATTEMPT_KIND_GAVE_UP: &str = "gave_up";
pub const ATTEMPT_KIND_OPENED: &str = "opened";

static ATTEMPT_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug)]
struct PendingAttempt {
    seq: u64,
    entity: String,
    entity_lower: String,
    rule_id: String,
    kind: String,
    ts_utc: i64,
}

#[derive(Default)]
struct PendingQueueState {
    queue: VecDeque<PendingAttempt>,
    overflow_logged: bool,
}

static PENDING_QUEUE: OnceLock<(parking_lot::Mutex<PendingQueueState>, parking_lot::Condvar)> =
    OnceLock::new();
static FLUSHER_STARTED: Once = Once::new();

fn pending_queue() -> &'static (parking_lot::Mutex<PendingQueueState>, parking_lot::Condvar) {
    PENDING_QUEUE.get_or_init(|| {
        (
            parking_lot::Mutex::new(PendingQueueState::default()),
            parking_lot::Condvar::new(),
        )
    })
}

/// Espera curta por escrita nesta conexão; ao sair (inclusive em erro) devolve os 5 s globais (CA-15).
pub(crate) struct BusyTimeoutGuard<'a> {
    conn: &'a rusqlite::Connection,
}

impl<'a> BusyTimeoutGuard<'a> {
    pub(crate) fn new(conn: &'a rusqlite::Connection, ms: u64) -> Self {
        let _ = conn.busy_timeout(Duration::from_millis(ms));
        Self { conn }
    }
}

impl Drop for BusyTimeoutGuard<'_> {
    fn drop(&mut self) {
        let _ = self
            .conn
            .busy_timeout(Duration::from_millis(DEFAULT_BUSY_TIMEOUT_MS));
    }
}

pub(crate) fn is_sqlite_busy(err: &rusqlite::Error) -> bool {
    matches!(
        err,
        rusqlite::Error::SqliteFailure(ffi_err, _)
            if matches!(
                ffi_err.code,
                rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
            )
    )
}

/// Espera total de quem precisa da confirmação da gravação (respiro, ficha): abaixo do limite dos
/// clientes HTTP (5 s), para o erro chegar a eles. Dorme SEM a conexão, para o `/api/check` seguir respondendo.
pub(crate) const USER_WRITE_WAIT: Duration = Duration::from_secs(3);
/// O tick também inicia respiros: mais que isto deixaria um buraco (> 3 s) na contagem de uso.
const BREATH_START_WAIT: Duration = Duration::from_secs(2);
pub(crate) const BUSY_RETRY_SLEEP: Duration = Duration::from_millis(40);

/// Roda `f` sem esperar pela trava de escrita; ocupado → solta a conexão, dorme e repete até `max_wait`.
/// `f` precisa ser tudo ou nada: ela recomeça do zero a cada tentativa.
fn retry_while_busy<T>(
    max_wait: Duration,
    mut f: impl FnMut(&Connection) -> rusqlite::Result<Result<T, String>>,
) -> Result<T, String> {
    let deadline = Instant::now() + max_wait;
    loop {
        let conn_mutex =
            db::try_get_conn().ok_or_else(|| "Banco de dados não inicializado.".to_string())?;
        let outcome = {
            let conn = conn_mutex.lock();
            let _bt = BusyTimeoutGuard::new(&conn, 0);
            f(&conn)
        };
        match outcome {
            Ok(done) => return done,
            Err(e) if !is_sqlite_busy(&e) => return Err(e.to_string()),
            Err(_) if Instant::now() >= deadline => return Err(DB_BUSY_MESSAGE.to_string()),
            Err(_) => std::thread::sleep(BUSY_RETRY_SLEEP),
        }
    }
}

fn is_repeat_in_queue(
    queue: &VecDeque<PendingAttempt>,
    entity_lower: &str,
    kind: &str,
    now_utc: i64,
) -> bool {
    queue.iter().any(|item| {
        item.entity_lower == entity_lower
            && item.kind == kind
            && (now_utc as i128 - item.ts_utc as i128).abs() < ANTI_REPEAT_SECS as i128
    })
}

enum AttemptWriteOutcome {
    Inserted,
    Repeat,
    Busy,
    NonBusyError,
}

fn check_recent_repeat_on_conn(
    conn: &rusqlite::Connection,
    clean_entity: &str,
    clean_kind: &str,
    now_utc: i64,
) -> Result<bool, rusqlite::Error> {
    conn.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM open_attempts
            WHERE LOWER(entity) = LOWER(?1)
              AND kind = ?2
              AND ABS(?3 - ts_utc) < ?4
        )",
        rusqlite::params![clean_entity, clean_kind, now_utc, ANTI_REPEAT_SECS],
        |r| r.get(0),
    )
}

fn try_insert_attempt_on_conn(
    conn: &rusqlite::Connection,
    clean_entity: &str,
    clean_rule: &str,
    clean_kind: &str,
    now_utc: i64,
) -> AttemptWriteOutcome {
    match check_recent_repeat_on_conn(conn, clean_entity, clean_kind, now_utc) {
        Ok(true) => return AttemptWriteOutcome::Repeat,
        Ok(false) => {}
        Err(e) if is_sqlite_busy(&e) => return AttemptWriteOutcome::Busy,
        Err(_) => return AttemptWriteOutcome::NonBusyError,
    }

    let device_id: String = match conn.query_row(
        "SELECT value FROM app_config WHERE key = 'device_id'",
        [],
        |r| r.get(0),
    ) {
        Ok(id) => id,
        Err(e) if is_sqlite_busy(&e) => return AttemptWriteOutcome::Busy,
        Err(_) => "DEV-0001".to_string(),
    };

    let seq = ATTEMPT_SEQ.fetch_add(1, Ordering::Relaxed);
    let id = format!("{}_{}_{}_{}", device_id, clean_kind, now_utc, seq);

    match conn.execute(
        "INSERT INTO open_attempts (id, entity, rule_id, kind, ts_utc, device_id)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        rusqlite::params![id, clean_entity, clean_rule, clean_kind, now_utc, device_id],
    ) {
        Ok(_) => AttemptWriteOutcome::Inserted,
        Err(e) if is_sqlite_busy(&e) => AttemptWriteOutcome::Busy,
        Err(_) => AttemptWriteOutcome::NonBusyError,
    }
}

fn ensure_flusher_started() {
    FLUSHER_STARTED.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("chronos-attempt-flusher".into())
            .spawn(run_pending_flusher);
    });
}

fn enqueue_attempt(entity: &str, rule_id: &str, kind: &str, ts_utc: i64) -> bool {
    ensure_flusher_started();
    let (lock, cvar) = pending_queue();
    let entity_lower = entity.to_lowercase();
    let mut state = lock.lock();
    if is_repeat_in_queue(&state.queue, &entity_lower, kind, ts_utc) {
        return false;
    }
    if state.queue.len() >= MAX_PENDING_ATTEMPTS {
        state.queue.pop_front();
        if !state.overflow_logged {
            state.overflow_logged = true;
            eprintln!(
                "[attempts] fila de tentativas cheia ({MAX_PENDING_ATTEMPTS}); descartando mais antigas"
            );
        }
    }
    let seq = ATTEMPT_SEQ.fetch_add(1, Ordering::Relaxed);
    state.queue.push_back(PendingAttempt {
        seq,
        entity: entity.to_string(),
        entity_lower,
        rule_id: rule_id.to_string(),
        kind: kind.to_string(),
        ts_utc,
    });
    cvar.notify_one();
    true
}

fn run_pending_flusher() {
    let (lock, cvar) = pending_queue();
    loop {
        {
            let mut state = lock.lock();
            while state.queue.is_empty() {
                cvar.wait(&mut state);
            }
        }

        let Some(conn_mutex) = db::try_get_conn() else {
            let mut state = lock.lock();
            if !state.queue.is_empty() {
                cvar.wait_for(&mut state, Duration::from_millis(FLUSH_IDLE_WAIT_MS));
            }
            continue;
        };

        let Some(conn) = conn_mutex.try_lock_for(Duration::from_millis(DB_WRITE_WAIT_MS)) else {
            let mut state = lock.lock();
            if !state.queue.is_empty() {
                cvar.wait_for(&mut state, Duration::from_millis(FLUSH_IDLE_WAIT_MS));
            }
            continue;
        };

        let batch: Vec<PendingAttempt> = {
            let state = lock.lock();
            state.queue.iter().take(FLUSH_BATCH_LIMIT).cloned().collect()
        };
        if batch.is_empty() {
            drop(conn);
            continue;
        }

        let mut processed_seqs: Vec<u64> = Vec::with_capacity(batch.len());
        let mut hit_busy = false;
        {
            let _bt = BusyTimeoutGuard::new(&conn, FLUSH_BUSY_WAIT_MS);
            for item in &batch {
                match try_insert_attempt_on_conn(
                    &conn,
                    &item.entity,
                    &item.rule_id,
                    &item.kind,
                    item.ts_utc,
                ) {
                    AttemptWriteOutcome::Inserted
                    | AttemptWriteOutcome::Repeat
                    | AttemptWriteOutcome::NonBusyError => {
                        processed_seqs.push(item.seq);
                    }
                    AttemptWriteOutcome::Busy => {
                        hit_busy = true;
                        break;
                    }
                }
            }
        }
        drop(conn);

        if !processed_seqs.is_empty() {
            let mut state = lock.lock();
            for seq in processed_seqs {
                if state.queue.front().is_some_and(|front| front.seq == seq) {
                    state.queue.pop_front();
                } else if let Some(pos) = state.queue.iter().position(|x| x.seq == seq) {
                    state.queue.remove(pos);
                }
            }
            if state.queue.is_empty() {
                state.overflow_logged = false;
            }
        }

        if hit_busy {
            let mut state = lock.lock();
            if !state.queue.is_empty() {
                cvar.wait_for(&mut state, Duration::from_millis(FLUSH_IDLE_WAIT_MS));
            }
        }
    }
}

#[cfg(test)]
fn clear_pending_queue_for_test() {
    let (lock, _) = pending_queue();
    let mut state = lock.lock();
    state.queue.clear();
    state.overflow_logged = false;
}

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
    retry_while_busy(BREATH_START_WAIT, |conn| {
        let (canonical_id, breath_seconds) = match breath_rule_on_conn(conn, clean)? {
            Ok(rule) => rule,
            Err(msg) => return Ok(Err(msg)),
        };
        if let Some(prev) = breath_started_at_on_conn(conn, &canonical_id)? {
            if prev <= now_utc && now_utc.saturating_sub(prev) <= breath_seconds.saturating_add(300) {
                return Ok(Ok(()));
            }
        }
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM breath_starts WHERE LOWER(entity_id) = LOWER(?1)", [&canonical_id])?;
        tx.execute(
            "INSERT INTO breath_starts (entity_id, started_at_utc) VALUES (?1, ?2)",
            rusqlite::params![canonical_id, now_utc],
        )?;
        tx.commit()?;
        Ok(Ok(()))
    })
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
    let _ = retry_while_busy(USER_WRITE_WAIT, |conn| {
        conn.execute("DELETE FROM breath_starts WHERE LOWER(entity_id) = LOWER(?1)", [clean])
            .map(|_| Ok(()))
    });
}

/// Validates that `entity_id` is an existing rule with `breath_seconds > 0` and has a breath start
/// recorded at least `breath_seconds` earlier (not in the future), then grants the 10-minute grace window.
pub fn complete_breath_at(entity_id: &str, now_utc: i64) -> Result<i64, String> {
    let clean = entity_id.trim();
    if clean.is_empty() {
        return Err("Entidade inválida.".to_string());
    }
    retry_while_busy(USER_WRITE_WAIT, |conn| {
        // Recusas comuns não precisam da trava de escrita: respondem na hora mesmo com o banco ocupado.
        if let BreathCheck::Refuse(msg) = check_breath_on_conn(conn, clean, now_utc)? {
            return Ok(Err(msg));
        }
        // Consumir o início e liberar é tudo ou nada; reconfere com a escrita já garantida.
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        let (canonical_id, granted) = match check_breath_on_conn(&tx, clean, now_utc)? {
            BreathCheck::Refuse(msg) => return Ok(Err(msg)),
            BreathCheck::Expired(id) => (id, false),
            BreathCheck::Grant(id) => (id, true),
        };
        tx.execute("DELETE FROM breath_starts WHERE LOWER(entity_id) = LOWER(?1)", [&canonical_id])?;
        let until = now_utc.saturating_add(BREATH_GRACE_SECS);
        if granted {
            tx.execute(
                "INSERT INTO breath_grace (entity_id, granted_until_utc)
                 VALUES (?1, ?2)
                 ON CONFLICT(entity_id) DO UPDATE SET granted_until_utc = excluded.granted_until_utc",
                rusqlite::params![canonical_id, until],
            )?;
        }
        tx.commit()?;
        Ok(if granted {
            Ok(until)
        } else {
            Err("Respiro expirado, comece de novo.".to_string())
        })
    })
}

enum BreathCheck {
    Refuse(String),
    Expired(String),
    Grant(String),
}

fn breath_rule_on_conn(conn: &Connection, clean: &str) -> rusqlite::Result<Result<(String, i64), String>> {
    let rule: Option<(String, i64)> = conn
        .query_row(
            "SELECT entity_id, COALESCE(breath_seconds, 0)
             FROM rules
             WHERE LOWER(entity_id) = LOWER(?1)
             LIMIT 1",
            [clean],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(match rule {
        None => Err("Regra não encontrada.".to_string()),
        Some((_, secs)) if secs <= 0 => Err("Respiro não configurado para esta regra.".to_string()),
        Some(found) => Ok(found),
    })
}

fn breath_started_at_on_conn(conn: &Connection, canonical_id: &str) -> rusqlite::Result<Option<i64>> {
    conn.query_row(
        "SELECT started_at_utc FROM breath_starts WHERE LOWER(entity_id) = LOWER(?1) LIMIT 1",
        [canonical_id],
        |r| r.get(0),
    )
    .optional()
}

fn check_breath_on_conn(conn: &Connection, clean: &str, now_utc: i64) -> rusqlite::Result<BreathCheck> {
    let (canonical_id, breath_seconds) = match breath_rule_on_conn(conn, clean)? {
        Ok(rule) => rule,
        Err(msg) => return Ok(BreathCheck::Refuse(msg)),
    };
    let Some(started_at) = breath_started_at_on_conn(conn, &canonical_id)? else {
        return Ok(BreathCheck::Refuse("Respiro não iniciado.".to_string()));
    };
    if started_at > now_utc {
        return Ok(BreathCheck::Refuse("Início do respiro inválido.".to_string()));
    }
    let elapsed = now_utc.saturating_sub(started_at);
    Ok(if elapsed < breath_seconds {
        BreathCheck::Refuse("Aguarde o fim do respiro.".to_string())
    } else if elapsed > breath_seconds.saturating_add(300) {
        BreathCheck::Expired(canonical_id)
    } else {
        BreathCheck::Grant(canonical_id)
    })
}

/// Records an open attempt (`blocked`, `gave_up`, `opened`) at `now_utc`.
/// Deduplicates repeats for the same entity and kind within [`ANTI_REPEAT_SECS`] (< 5 s).
/// Waits at most ~100 ms on a locked DB before queueing in memory for background persistence.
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

    let entity_lower = clean_entity.to_lowercase();
    let queue_non_empty = {
        let (lock, _) = pending_queue();
        let state = lock.lock();
        if is_repeat_in_queue(&state.queue, &entity_lower, clean_kind, now_utc) {
            return false;
        }
        !state.queue.is_empty()
    };

    if queue_non_empty {
        if let Some(conn) = conn_mutex.try_lock() {
            let _bt = BusyTimeoutGuard::new(&conn, 0);
            match check_recent_repeat_on_conn(&conn, clean_entity, clean_kind, now_utc) {
                Ok(true) => return false,
                Err(e) if !is_sqlite_busy(&e) => return false,
                Ok(false) | Err(_) => {}
            }
        }
        return enqueue_attempt(clean_entity, clean_rule, clean_kind, now_utc);
    }

    let Some(conn) = conn_mutex.try_lock_for(Duration::from_millis(DB_WRITE_WAIT_MS)) else {
        return enqueue_attempt(clean_entity, clean_rule, clean_kind, now_utc);
    };

    let queue_became_non_empty = {
        let (lock, _) = pending_queue();
        let state = lock.lock();
        if is_repeat_in_queue(&state.queue, &entity_lower, clean_kind, now_utc) {
            return false;
        }
        !state.queue.is_empty()
    };
    if queue_became_non_empty {
        {
            let _bt = BusyTimeoutGuard::new(&conn, 0);
            match check_recent_repeat_on_conn(&conn, clean_entity, clean_kind, now_utc) {
                Ok(true) => return false,
                Err(e) if !is_sqlite_busy(&e) => return false,
                Ok(false) | Err(_) => {}
            }
        }
        drop(conn);
        return enqueue_attempt(clean_entity, clean_rule, clean_kind, now_utc);
    }

    let outcome = {
        let _bt = BusyTimeoutGuard::new(&conn, DB_WRITE_WAIT_MS);
        try_insert_attempt_on_conn(&conn, clean_entity, clean_rule, clean_kind, now_utc)
    };
    drop(conn);

    match outcome {
        AttemptWriteOutcome::Inserted => true,
        AttemptWriteOutcome::Repeat | AttemptWriteOutcome::NonBusyError => false,
        AttemptWriteOutcome::Busy => enqueue_attempt(clean_entity, clean_rule, clean_kind, now_utc),
    }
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

/// Mede quanto tempo quem precisa da conexão (`/api/check`) espera enquanto `f` roda.
#[cfg(test)]
pub(crate) mod lock_probe {
    use std::time::{Duration, Instant};

    pub(crate) fn max_conn_wait_while<T: Send>(f: impl FnOnce() -> T + Send) -> (Duration, T) {
        std::thread::scope(|s| {
            let h = s.spawn(f);
            let mut max = Duration::ZERO;
            loop {
                let t0 = Instant::now();
                drop(crate::db::get_conn().lock());
                max = max.max(t0.elapsed());
                if h.is_finished() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            (max, h.join().unwrap())
        })
    }

    pub(crate) fn assert_busy_timeout_restored() {
        let ms: i64 = crate::db::get_conn()
            .lock()
            .query_row("PRAGMA busy_timeout", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ms, 5000, "busy_timeout global tem de voltar a 5 s");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn init_temp_db(tag: &str) -> std::path::PathBuf {
        clear_pending_queue_for_test();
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

    #[test]
    fn db_lock_free_writes_synchronously_before_return() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("free_sync");
        let ts = 1_750_000_000;
        assert!(record_attempt_at("free.local", "r_free", ATTEMPT_KIND_BLOCKED, ts));
        let count: i64 = db::get_conn()
            .lock()
            .query_row(
                "SELECT COUNT(*) FROM open_attempts WHERE entity = 'free.local' AND ts_utc = ?1",
                [ts],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);
        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn db_lock_non_busy_error_returns_false_without_queueing() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("non_busy_err");
        {
            let conn = db::get_conn().lock();
            conn.execute("DROP TABLE open_attempts", []).unwrap();
        }
        assert!(!record_attempt_at("err.local", "r_err", ATTEMPT_KIND_BLOCKED, 1_750_000_000));
        let timeout_ms: i64 = db::get_conn()
            .lock()
            .query_row("PRAGMA busy_timeout", [], |r| r.get(0))
            .unwrap();
        assert_eq!(timeout_ms, 5000, "busy_timeout must remain 5000ms after non-busy error");
        {
            let conn = db::get_conn().lock();
            conn.execute_batch(
                "CREATE TABLE open_attempts (
                    id TEXT PRIMARY KEY,
                    entity TEXT NOT NULL,
                    rule_id TEXT NOT NULL,
                    kind TEXT NOT NULL,
                    ts_utc INTEGER NOT NULL,
                    device_id TEXT NOT NULL DEFAULT 'local_device'
                );",
            )
            .unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
        let count: i64 = db::get_conn()
            .lock()
            .query_row("SELECT COUNT(*) FROM open_attempts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 0, "non-busy error must not enter pending queue");
        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn db_lock_busy_queues_preserves_order_and_timestamp_and_restores_busy_timeout() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("busy_order");

        let ext = rusqlite::Connection::open(&db_file).unwrap();
        ext.execute_batch("BEGIN IMMEDIATE; INSERT OR REPLACE INTO app_config (key, value, updated_at_utc) VALUES ('ext_lock', '1', 1);").unwrap();

        let t0 = std::time::Instant::now();
        assert!(record_attempt_at("first.local", "r_ord", ATTEMPT_KIND_BLOCKED, 1_750_000_010));
        assert!(
            t0.elapsed() < std::time::Duration::from_millis(500),
            "locked attempt took too long: {:?}",
            t0.elapsed()
        );
        assert!(record_attempt_at("second.local", "r_ord", ATTEMPT_KIND_GAVE_UP, 1_750_000_020));

        let timeout_ms: i64 = db::get_conn()
            .lock()
            .query_row("PRAGMA busy_timeout", [], |r| r.get(0))
            .unwrap();
        assert_eq!(timeout_ms, 5000, "busy_timeout must be restored to 5000ms after busy attempt");

        let locked_count: i64 = db::get_conn()
            .lock()
            .query_row("SELECT COUNT(*) FROM open_attempts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(locked_count, 0);

        ext.execute_batch("COMMIT;").unwrap();
        drop(ext);

        let dl = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut rows: Vec<(String, String, String, i64)> = Vec::new();
        while std::time::Instant::now() < dl {
            rows = {
                let conn = db::get_conn().lock();
                let mut stmt = conn
                    .prepare("SELECT entity, rule_id, kind, ts_utc FROM open_attempts ORDER BY rowid ASC")
                    .unwrap();
                stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                    .unwrap()
                    .flatten()
                    .collect()
            };
            if rows.len() == 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!(
            rows,
            vec![
                ("first.local".to_string(), "r_ord".to_string(), "blocked".to_string(), 1_750_000_010),
                ("second.local".to_string(), "r_ord".to_string(), "gave_up".to_string(), 1_750_000_020),
            ]
        );
        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn db_lock_dedupes_same_entity_within_5s_while_queued() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("busy_dedupe");

        let ext = rusqlite::Connection::open(&db_file).unwrap();
        ext.execute_batch("BEGIN IMMEDIATE; INSERT OR REPLACE INTO app_config (key, value, updated_at_utc) VALUES ('ext_lock', '1', 1);").unwrap();

        let base = 1_750_000_100;
        assert!(record_attempt_at("dup.local", "r_dup", ATTEMPT_KIND_BLOCKED, base));
        assert!(!record_attempt_at("dup.local", "r_dup", ATTEMPT_KIND_BLOCKED, base + 1));
        assert!(!record_attempt_at("DUP.LOCAL", "r_dup", ATTEMPT_KIND_BLOCKED, base + 4));
        assert!(record_attempt_at("dup.local", "r_dup", ATTEMPT_KIND_BLOCKED, base + 5));

        ext.execute_batch("COMMIT;").unwrap();
        drop(ext);

        let dl = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut count = 0i64;
        while std::time::Instant::now() < dl {
            count = db::get_conn()
                .lock()
                .query_row("SELECT COUNT(*) FROM open_attempts WHERE entity = 'dup.local'", [], |r| r.get(0))
                .unwrap();
            if count == 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!(count, 2);
        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn db_lock_queue_caps_at_500_discarding_oldest() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("busy_cap500");

        let ext = rusqlite::Connection::open(&db_file).unwrap();
        ext.execute_batch("BEGIN IMMEDIATE; INSERT OR REPLACE INTO app_config (key, value, updated_at_utc) VALUES ('ext_lock', '1', 1);").unwrap();

        let t0 = std::time::Instant::now();
        for i in 0..600i64 {
            assert!(record_attempt_at(&format!("cap_{i}.local"), "r_cap", ATTEMPT_KIND_BLOCKED, 1_750_000_000 + i));
        }
        assert!(
            t0.elapsed() < std::time::Duration::from_secs(3),
            "600 locked attempts took too long: {:?}",
            t0.elapsed()
        );

        ext.execute_batch("COMMIT;").unwrap();
        drop(ext);

        // Item sai da fila só depois de gravado: fila vazia = tudo no banco.
        let dl = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !pending_queue().0.lock().queue.is_empty() {
            assert!(std::time::Instant::now() < dl, "a fila não esvaziou");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let (count, distinct, oldest, newest): (i64, i64, i64, i64) = db::get_conn()
            .lock()
            .query_row(
                "SELECT COUNT(*), COUNT(DISTINCT entity), MIN(ts_utc), MAX(ts_utc) FROM open_attempts",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(count, distinct);
        assert_eq!(newest, 1_750_000_599);
        assert_eq!(newest - oldest + 1, count, "buraco entre as tentativas mais novas");
        // Um lote já copiado pelo gravador pode salvar itens que a fila cheia descartou em seguida (dado real a mais).
        assert!((500..=500 + FLUSH_BATCH_LIMIT as i64).contains(&count), "count={count}");
        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn db_lock_db_swap_with_queued_items_does_not_panic_and_writes_to_new_db() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_a = init_temp_db("swap_a");
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let db_b = std::env::temp_dir().join(format!("chronos_attempts_swap_b_{nanos}.db"));
        let _ = std::fs::remove_file(&db_b);

        let ext_a = rusqlite::Connection::open(&db_a).unwrap();
        ext_a.execute_batch("BEGIN IMMEDIATE; INSERT OR REPLACE INTO app_config (key, value, updated_at_utc) VALUES ('ext_lock', '1', 1);").unwrap();

        assert!(record_attempt_at("swap.local", "r_swap", ATTEMPT_KIND_BLOCKED, 1_750_000_555));

        // Troca o banco atual enquanto item está na fila e db_a segue travado.
        db::init_db(db_b.to_str().unwrap()).unwrap();

        let dl = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut count_b = 0i64;
        while std::time::Instant::now() < dl {
            count_b = db::get_conn()
                .lock()
                .query_row(
                    "SELECT COUNT(*) FROM open_attempts WHERE entity = 'swap.local' AND ts_utc = 1750000555",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            if count_b == 1 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!(count_b, 1, "queued attempt must flush to swapped current DB");

        ext_a.execute_batch("COMMIT;").unwrap();
        drop(ext_a);
        let _ = std::fs::remove_file(db_a);
        let _ = std::fs::remove_file(db_b);
    }

    /// Trava a escrita do banco como outro processo faria.
    fn lock_writes(db_file: &std::path::Path) -> rusqlite::Connection {
        let ext = rusqlite::Connection::open(db_file).unwrap();
        ext.execute_batch("BEGIN IMMEDIATE; INSERT OR REPLACE INTO app_config (key, value, updated_at_utc) VALUES ('ext_lock', '1', 1);")
            .unwrap();
        ext
    }

    fn breath_rows(table: &str) -> i64 {
        db::get_conn()
            .lock()
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }

    fn seed_breath_rule(id: &str) {
        crate::engine::save_rule(id, "Respiro", 1800, "SELF_CONTROL", "SITE", "breath.example", None, None).unwrap();
        crate::engine::set_rule_breath_seconds(id, 5).unwrap();
    }

    #[test]
    fn db_lock_breath_writes_never_hold_the_connection_nor_report_false_success() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("breath_locked");
        seed_breath_rule("r_bl");
        let t0 = 1_750_000_000;
        record_breath_start_at("r_bl", t0).unwrap();

        let ext = lock_writes(&db_file);
        let (hold, res) = crate::attempts::lock_probe::max_conn_wait_while(|| complete_breath_at("r_bl", t0 + 6));
        eprintln!("[hold] complete_breath={hold:?}");
        assert!(res.is_err(), "sem gravar não pode liberar: {res:?}");
        assert!(hold < Duration::from_millis(300), "complete_breath segurou o banco por {hold:?}");
        assert!(!has_active_breath_grace_at("r_bl", t0 + 7));

        let (hold, _) = crate::attempts::lock_probe::max_conn_wait_while(|| clear_breath_start("r_bl"));
        eprintln!("[hold] clear_breath_start={hold:?}");
        assert!(hold < Duration::from_millis(300), "clear_breath_start segurou o banco por {hold:?}");

        // Início vencido: precisa regravar, e o banco está ocupado.
        let (hold, res) = crate::attempts::lock_probe::max_conn_wait_while(|| record_breath_start_at("r_bl", t0 + 5000));
        eprintln!("[hold] record_breath_start={hold:?}");
        assert!(res.is_err());
        assert!(hold < Duration::from_millis(300), "record_breath_start segurou o banco por {hold:?}");
        crate::attempts::lock_probe::assert_busy_timeout_restored();

        ext.execute_batch("ROLLBACK;").unwrap();
        // O início não foi consumido pela tentativa que falhou: a pessoa conclui sem refazer o respiro.
        assert!(complete_breath_at("r_bl", t0 + 8).is_ok());
        assert_eq!((breath_rows("breath_starts"), breath_rows("breath_grace")), (0, 1));
        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn db_lock_breath_complete_waits_for_a_short_lock_and_then_grants_once() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("breath_short");
        seed_breath_rule("r_bs");
        let t0 = 1_750_000_000;
        record_breath_start_at("r_bs", t0).unwrap();
        let ext = lock_writes(&db_file);
        std::thread::scope(|s| {
            let h = s.spawn(|| complete_breath_at("r_bs", t0 + 6));
            std::thread::sleep(Duration::from_millis(700));
            ext.execute_batch("ROLLBACK;").unwrap();
            assert_eq!(h.join().unwrap(), Ok(t0 + 6 + BREATH_GRACE_SECS));
        });
        assert!(complete_breath_at("r_bs", t0 + 7).is_err(), "um início vale uma liberação só");
        crate::attempts::lock_probe::assert_busy_timeout_restored();
        let _ = std::fs::remove_file(db_file);
    }

    /// O início só pode ser consumido junto com a liberação (tudo ou nada).
    #[test]
    fn breath_complete_is_atomic_when_the_grant_cannot_be_written() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("breath_atomic");
        seed_breath_rule("r_ba");
        let t0 = 1_750_000_000;
        record_breath_start_at("r_ba", t0).unwrap();
        db::get_conn()
            .lock()
            .execute_batch("CREATE TRIGGER no_grace BEFORE INSERT ON breath_grace BEGIN SELECT RAISE(ABORT, 'x'); END;")
            .unwrap();
        assert!(complete_breath_at("r_ba", t0 + 6).is_err());
        assert_eq!(breath_rows("breath_starts"), 1, "o início não pode sumir sem a liberação");
        crate::attempts::lock_probe::assert_busy_timeout_restored();
        let _ = std::fs::remove_file(db_file);
    }
}
