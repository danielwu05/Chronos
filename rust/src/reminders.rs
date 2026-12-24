//! Configurable quota reminders (item 7): global + per-rule overrides, 1x/day per threshold,
//! persisted in `app_config` and reset at local midnight (`trusted_time`).

use std::collections::{BTreeMap, BTreeSet};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::db;

const REMINDER_BUSY_WAIT_MS: u64 = 50;

pub const GLOBAL_REMINDER_CONFIG_KEY: &str = "quota_reminder_config";
pub const FIRED_REMINDERS_STATE_KEY: &str = "quota_reminders_fired";
pub const REMINDER_EVENTS_QUEUE_KEY: &str = "quota_reminder_events";

pub fn default_percent_thresholds() -> Vec<i64> {
    vec![50, 80, 95]
}

pub fn default_remaining_minutes() -> Vec<i64> {
    vec![5]
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotaReminderConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_percent_thresholds")]
    pub percent_thresholds: Vec<i64>,
    #[serde(default = "default_true")]
    pub remaining_minutes_enabled: bool,
    #[serde(default = "default_remaining_minutes")]
    pub remaining_minutes: Vec<i64>,
}

fn default_true() -> bool {
    true
}

impl Default for QuotaReminderConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            percent_thresholds: default_percent_thresholds(),
            remaining_minutes_enabled: true,
            remaining_minutes: default_remaining_minutes(),
        }
    }
}

impl QuotaReminderConfig {
    pub fn normalized(mut self) -> Self {
        let mut pcts: BTreeSet<i64> = self
            .percent_thresholds
            .into_iter()
            .filter(|v| (1..=99).contains(v))
            .collect();
        if pcts.is_empty() && self.enabled && !self.remaining_minutes_enabled {
            // Allow empty percent list if user explicitly disabled percentages,
            // otherwise keep empty as configured.
        }
        self.percent_thresholds = pcts.drain_all();
        let mins: BTreeSet<i64> = self
            .remaining_minutes
            .into_iter()
            .filter(|v| (1..=1440).contains(v))
            .collect();
        self.remaining_minutes = mins.into_iter().collect();
        self
    }
}

trait DrainAll<T> {
    fn drain_all(&mut self) -> Vec<T>;
}

impl<T: Clone> DrainAll<T> for BTreeSet<T> {
    fn drain_all(&mut self) -> Vec<T> {
        let v: Vec<T> = self.iter().cloned().collect();
        self.clear();
        v
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleQuotaReminderConfig {
    pub use_global: bool,
    pub config: QuotaReminderConfig,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotaReminderEvent {
    pub seq: i64,
    pub entity_id: String,
    pub display_name: String,
    pub threshold_key: String,
    pub kind: String, // "percent" | "minutes"
    pub value: i64,
    pub level: String, // "info" | "warning" | "danger"
    pub remaining_seconds: i64,
    pub consumed_seconds: i64,
    pub daily_quota_seconds: i64,
    pub at_ms: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct FiredRemindersState {
    local_date: String,
    #[serde(default)]
    fired: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct ReminderEventsQueue {
    last_seq: i64,
    #[serde(default)]
    events: Vec<QuotaReminderEvent>,
}

#[derive(Clone, Debug)]
pub struct RuleReminderInput {
    pub entity_id: String,
    pub display_name: String,
    pub daily_quota_seconds: i64,
    pub consumed_seconds: i64,
    pub remaining_seconds: i64,
    pub schedule_json: Option<String>,
}

pub fn get_global_config() -> QuotaReminderConfig {
    let Some(conn_mutex) = db::try_get_conn() else {
        return QuotaReminderConfig::default();
    };
    let conn = conn_mutex.lock();
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM app_config WHERE key = ?1",
            [GLOBAL_REMINDER_CONFIG_KEY],
            |r| r.get(0),
        )
        .ok();
    drop(conn);
    match raw.and_then(|s| serde_json::from_str::<QuotaReminderConfig>(&s).ok()) {
        Some(cfg) => cfg.normalized(),
        None => QuotaReminderConfig::default(),
    }
}

/// Saves the global quota reminder configuration. Changing thresholds never loosens any rule,
/// so it is always allowed even when Anti-Burla is active.
pub fn set_global_config(cfg: QuotaReminderConfig) -> Result<(), String> {
    let normalized = cfg.normalized();
    let json = serde_json::to_string(&normalized).map_err(|e| e.to_string())?;
    db::set_config(GLOBAL_REMINDER_CONFIG_KEY, &json).map_err(|e| e.to_string())?;
    let _ = db::bump_state_revision();
    Ok(())
}

/// Parses optional per-rule quota reminder override from `rules.schedule_json`.
pub fn resolve_rule_config(
    schedule_json: Option<&str>,
    global: &QuotaReminderConfig,
) -> RuleQuotaReminderConfig {
    let raw = schedule_json.map(str::trim).unwrap_or("");
    if raw.is_empty() {
        return RuleQuotaReminderConfig {
            use_global: true,
            config: global.clone(),
        };
    }
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(raw) else {
        return RuleQuotaReminderConfig {
            use_global: true,
            config: global.clone(),
        };
    };
    let has_override = map
        .get("quota_reminder_override")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if !has_override {
        return RuleQuotaReminderConfig {
            use_global: true,
            config: global.clone(),
        };
    }
    let enabled = map
        .get("reminder_enabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(global.enabled);
    let percent_thresholds = map
        .get("reminder_percent_thresholds")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter_map(|x| x.as_i64()).collect())
        .unwrap_or_else(|| global.percent_thresholds.clone());
    let remaining_minutes_enabled = map
        .get("reminder_remaining_mins_enabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(global.remaining_minutes_enabled);
    let remaining_minutes = map
        .get("reminder_remaining_mins")
        .and_then(|v| v.as_array())
        .map(|arr| arr.iter().filter_map(|x| x.as_i64()).collect())
        .unwrap_or_else(|| global.remaining_minutes.clone());
    RuleQuotaReminderConfig {
        use_global: false,
        config: QuotaReminderConfig {
            enabled,
            percent_thresholds,
            remaining_minutes_enabled,
            remaining_minutes,
        }
        .normalized(),
    }
}

/// Saves or clears a per-rule quota reminder override inside `rules.schedule_json`.
/// Always allowed under Anti-Burla because reminders never loosen blocking.
pub fn set_rule_override(
    entity_id: &str,
    override_cfg: Option<QuotaReminderConfig>,
) -> Result<(), String> {
    let conn_mutex = db::try_get_conn().ok_or_else(|| "Banco não inicializado.".to_string())?;
    let now = crate::trusted_time::now_secs();
    let conn = conn_mutex.lock();
    let current_sched: Option<String> = conn
        .query_row(
            "SELECT schedule_json FROM rules WHERE entity_id = ?1",
            [entity_id],
            |r| r.get(0),
        )
        .map_err(|_| "Regra não encontrada.".to_string())?;

    let mut map = match current_sched
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok())
    {
        Some(serde_json::Value::Object(m)) => m,
        _ => serde_json::Map::new(),
    };

    match override_cfg {
        None => {
            map.remove("quota_reminder_override");
            map.remove("reminder_enabled");
            map.remove("reminder_percent_thresholds");
            map.remove("reminder_remaining_mins_enabled");
            map.remove("reminder_remaining_mins");
        }
        Some(cfg) => {
            let norm = cfg.normalized();
            map.insert("quota_reminder_override".to_string(), serde_json::json!(true));
            map.insert("reminder_enabled".to_string(), serde_json::json!(norm.enabled));
            map.insert(
                "reminder_percent_thresholds".to_string(),
                serde_json::json!(norm.percent_thresholds),
            );
            map.insert(
                "reminder_remaining_mins_enabled".to_string(),
                serde_json::json!(norm.remaining_minutes_enabled),
            );
            map.insert(
                "reminder_remaining_mins".to_string(),
                serde_json::json!(norm.remaining_minutes),
            );
        }
    }

    let next_sched = if map.is_empty() {
        None
    } else {
        Some(serde_json::Value::Object(map).to_string())
    };
    conn.execute(
        "UPDATE rules SET schedule_json = ?1, updated_at_utc = ?2 WHERE entity_id = ?3",
        rusqlite::params![next_sched, now, entity_id],
    )
    .map_err(|e| e.to_string())?;
    drop(conn);
    let _ = db::bump_state_revision();
    Ok(())
}

fn level_for_percent(pct: i64) -> &'static str {
    if pct >= 90 {
        "danger"
    } else if pct >= 75 {
        "warning"
    } else {
        "info"
    }
}

fn level_for_minutes(mins: i64) -> &'static str {
    if mins <= 2 {
        "danger"
    } else if mins <= 10 {
        "warning"
    } else {
        "info"
    }
}

fn current_wall_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn push_event(
    queue: &mut ReminderEventsQueue,
    new_events: &mut Vec<QuotaReminderEvent>,
    rule: &RuleReminderInput,
    kind: &str,
    value: i64,
    threshold_key: String,
    level: &str,
    at_ms: i64,
) {
    queue.last_seq += 1;
    let ev = QuotaReminderEvent {
        seq: queue.last_seq,
        entity_id: rule.entity_id.clone(),
        display_name: rule.display_name.clone(),
        threshold_key,
        kind: kind.to_string(),
        value,
        level: level.to_string(),
        remaining_seconds: rule.remaining_seconds,
        consumed_seconds: rule.consumed_seconds,
        daily_quota_seconds: rule.daily_quota_seconds,
        at_ms,
    };
    queue.events.push(ev.clone());
    new_events.push(ev);
}

/// Evaluates `rules` against global/per-rule thresholds at `now_utc`, persists 1x/day fired
/// state in `app_config` (resetting on local date rollover), and returns newly fired events.
pub fn evaluate_and_record_at(
    rules: &[RuleReminderInput],
    now_utc: i64,
) -> Vec<QuotaReminderEvent> {
    let Some(conn_mutex) = db::try_get_conn() else {
        return Vec::new();
    };
    let global = get_global_config();

    let conn = conn_mutex.lock();
    let (_, _, today_date) = db::local_day_bounds_and_date(&conn, now_utc);

    let state_raw: Option<String> = conn
        .query_row(
            "SELECT value FROM app_config WHERE key = ?1",
            [FIRED_REMINDERS_STATE_KEY],
            |r| r.get(0),
        )
        .ok();
    let mut state: FiredRemindersState = state_raw
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();

    let mut state_dirty = false;
    if state.local_date != today_date {
        state.local_date = today_date.clone();
        state.fired.clear();
        state_dirty = true;
    }

    let queue_raw: Option<String> = conn
        .query_row(
            "SELECT value FROM app_config WHERE key = ?1",
            [REMINDER_EVENTS_QUEUE_KEY],
            |r| r.get(0),
        )
        .ok();
    let mut queue: ReminderEventsQueue = queue_raw
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();

    let at_ms = current_wall_ms();
    let mut new_events: Vec<QuotaReminderEvent> = Vec::new();

    for rule in rules {
        if rule.daily_quota_seconds <= 0 || rule.remaining_seconds <= 0 {
            continue;
        }
        let resolved = resolve_rule_config(rule.schedule_json.as_deref(), &global);
        if !resolved.config.enabled {
            continue;
        }
        let fired_list = state.fired.entry(rule.entity_id.clone()).or_default();
        let mut fired_set: BTreeSet<String> = fired_list.iter().cloned().collect();

        let used_pct =
            ((rule.consumed_seconds.max(0) as f64) * 100.0) / (rule.daily_quota_seconds as f64);

        let mut chosen_pct: Option<i64> = None;
        for &pct in &resolved.config.percent_thresholds {
            let key = format!("pct:{pct}");
            if used_pct >= pct as f64 && !fired_set.contains(&key) {
                fired_set.insert(key);
                state_dirty = true;
                if chosen_pct.map_or(true, |best| pct > best) {
                    chosen_pct = Some(pct);
                }
            }
        }
        if let Some(pct) = chosen_pct {
            push_event(
                &mut queue,
                &mut new_events,
                rule,
                "percent",
                pct,
                format!("pct:{pct}"),
                level_for_percent(pct),
                at_ms,
            );
        }

        if resolved.config.remaining_minutes_enabled {
            let mut chosen_min: Option<i64> = None;
            for &mins in &resolved.config.remaining_minutes {
                let key = format!("min:{mins}");
                if mins * 60 >= rule.daily_quota_seconds {
                    if fired_set.insert(key) {
                        state_dirty = true;
                    }
                    continue;
                }
                if rule.remaining_seconds <= mins * 60 && !fired_set.contains(&key) {
                    fired_set.insert(key);
                    state_dirty = true;
                    if chosen_min.map_or(true, |best| mins < best) {
                        chosen_min = Some(mins);
                    }
                }
            }
            if let Some(mins) = chosen_min {
                push_event(
                    &mut queue,
                    &mut new_events,
                    rule,
                    "minutes",
                    mins,
                    format!("min:{mins}"),
                    level_for_minutes(mins),
                    at_ms,
                );
            }
        }

        *fired_list = fired_set.into_iter().collect();
    }

    if !new_events.is_empty() && queue.events.len() > 20 {
        let drain_n = queue.events.len() - 20;
        queue.events.drain(0..drain_n);
    }
    if state_dirty || !new_events.is_empty() {
        let saved = save_state_and_queue(
            &conn,
            state_dirty.then_some(&state),
            (!new_events.is_empty()).then_some(&queue),
            now_utc,
        );
        // Banco ocupado: nada foi gravado, então nada disparou; a próxima avaliação repete o aviso.
        if saved.is_err_and(|e| crate::attempts::is_sqlite_busy(&e)) {
            return Vec::new();
        }
    }

    new_events
}

/// Grava "já avisado" e a fila de avisos juntos (tudo ou nada), sem segurar a conexão se o banco estiver ocupado.
fn save_state_and_queue(
    conn: &rusqlite::Connection,
    state: Option<&FiredRemindersState>,
    queue: Option<&ReminderEventsQueue>,
    now_utc: i64,
) -> rusqlite::Result<()> {
    let _bt = crate::attempts::BusyTimeoutGuard::new(conn, REMINDER_BUSY_WAIT_MS);
    let tx = conn.unchecked_transaction()?;
    let rows = [
        (FIRED_REMINDERS_STATE_KEY, state.and_then(|s| serde_json::to_string(s).ok())),
        (REMINDER_EVENTS_QUEUE_KEY, queue.and_then(|q| serde_json::to_string(q).ok())),
    ];
    for (key, json) in rows {
        if let Some(json) = json {
            tx.execute(
                "INSERT INTO app_config (key, value, updated_at_utc)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
                rusqlite::params![key, json, now_utc],
            )?;
        }
    }
    tx.commit()
}

/// Evaluates all currently active rules in SQLite at `now_utc`.
pub fn evaluate_active_rules_at(now_utc: i64) -> Vec<QuotaReminderEvent> {
    if db::try_get_conn().is_none() {
        return Vec::new();
    }
    let statuses = crate::engine::get_all_site_rules_status();
    let schedules: BTreeMap<String, Option<String>> = crate::engine::get_all_rules()
        .into_iter()
        .map(|r| (r.entity_id, r.schedule_json))
        .collect();

    let mut inputs = Vec::new();
    for s in statuses {
        if s.is_blocked || s.daily_quota_seconds <= 0 || s.consumed_seconds <= 0 {
            continue;
        }
        if !crate::engine::is_entity_counting(&s.entity_id) {
            continue;
        }
        inputs.push(RuleReminderInput {
            entity_id: s.entity_id.clone(),
            display_name: s.display_name,
            daily_quota_seconds: s.daily_quota_seconds,
            consumed_seconds: s.consumed_seconds,
            remaining_seconds: s.remaining_seconds,
            schedule_json: schedules.get(&s.entity_id).cloned().flatten(),
        });
    }
    if inputs.is_empty() {
        // Still allow day rollover cleanup if date changed.
        return evaluate_and_record_at(&[], now_utc);
    }
    evaluate_and_record_at(&inputs, now_utc)
}

/// Evaluates a single foreground entity (e.g. from Android) against quota reminder thresholds.
pub fn evaluate_single_rule_at(
    entity_id: &str,
    display_name: &str,
    daily_quota_seconds: i64,
    consumed_seconds: i64,
    remaining_seconds: i64,
    now_utc: i64,
) -> Vec<QuotaReminderEvent> {
    let schedule_json = db::try_get_conn().and_then(|m| {
        let conn = m.lock();
        conn.query_row(
            "SELECT schedule_json FROM rules WHERE entity_id = ?1",
            [entity_id],
            |r| r.get::<_, Option<String>>(0),
        )
        .ok()
        .flatten()
    });
    evaluate_and_record_at(
        &[RuleReminderInput {
            entity_id: entity_id.to_string(),
            display_name: display_name.to_string(),
            daily_quota_seconds,
            consumed_seconds,
            remaining_seconds,
            schedule_json,
        }],
        now_utc,
    )
}

/// Returns reminder events with `seq > after_seq` (used by Flutter/Android/Pill/Extension).
pub fn events_since(after_seq: i64) -> Vec<QuotaReminderEvent> {
    let Some(conn_mutex) = db::try_get_conn() else {
        return Vec::new();
    };
    let conn = conn_mutex.lock();
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM app_config WHERE key = ?1",
            [REMINDER_EVENTS_QUEUE_KEY],
            |r| r.get(0),
        )
        .ok();
    let queue: ReminderEventsQueue = raw
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    queue
        .events
        .into_iter()
        .filter(|e| e.seq > after_seq)
        .collect()
}

pub fn latest_event() -> Option<QuotaReminderEvent> {
    events_since(0).into_iter().last()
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
        let db_file = std::env::temp_dir().join(format!("chronos_reminders_{tag}_{nanos}.db"));
        let _ = std::fs::remove_file(&db_file);
        db::init_db(db_file.to_str().unwrap()).unwrap();
        db_file
    }

    #[test]
    fn thresholds_fire_once_per_day_and_reset_on_local_day_rollover() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("rollover");

        // 1 hour quota = 3600 s; default thresholds = [50%, 80%, 95%] + 5 min remaining.
        let t_day1 = 1_750_040_000; // daytime
        let r_50 = vec![RuleReminderInput {
            entity_id: "yt".to_string(),
            display_name: "YouTube".to_string(),
            daily_quota_seconds: 3600,
            consumed_seconds: 1800,
            remaining_seconds: 1800,
            schedule_json: None,
        }];

        let ev1 = evaluate_and_record_at(&r_50, t_day1);
        assert_eq!(ev1.len(), 1);
        assert_eq!(ev1[0].threshold_key, "pct:50");
        assert_eq!(ev1[0].level, "info");

        // Repeated evaluation on the same local day must NOT refire 50%.
        assert!(evaluate_and_record_at(&r_50, t_day1 + 30).is_empty());

        // Crossing 80% fires once.
        let r_80 = vec![RuleReminderInput {
            consumed_seconds: 2880,
            remaining_seconds: 720,
            ..r_50[0].clone()
        }];
        let ev2 = evaluate_and_record_at(&r_80, t_day1 + 60);
        assert_eq!(ev2.len(), 1);
        assert_eq!(ev2[0].threshold_key, "pct:80");
        assert_eq!(ev2[0].level, "warning");

        // Crossing 5 min remaining (300 s) fires min:5.
        let r_5m = vec![RuleReminderInput {
            consumed_seconds: 3300,
            remaining_seconds: 300,
            ..r_50[0].clone()
        }];
        let ev3 = evaluate_and_record_at(&r_5m, t_day1 + 120);
        assert_eq!(ev3.len(), 1);
        assert_eq!(ev3[0].threshold_key, "min:5");

        // Next local day (+86400 s): state resets and 50% fires again!
        let ev_next_day = evaluate_and_record_at(&r_50, t_day1 + 86400);
        assert_eq!(ev_next_day.len(), 1);
        assert_eq!(ev_next_day[0].threshold_key, "pct:50");

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn per_rule_override_and_anti_cheat_freedom() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("override");

        crate::engine::save_rule(
            "yt",
            "YouTube",
            1000,
            "SELF_CONTROL",
            "SITE",
            "youtube.com",
            None,
            None,
        )
        .unwrap();
        crate::engine::enable_anti_cheat("CHALLENGE", None).unwrap();

        // Changing global and per-rule thresholds is free even with Anti-Burla active.
        set_global_config(QuotaReminderConfig {
            enabled: true,
            percent_thresholds: vec![25, 75],
            remaining_minutes_enabled: true,
            remaining_minutes: vec![3],
        })
        .expect("global reminder config allowed under Anti-Burla");

        set_rule_override(
            "yt",
            Some(QuotaReminderConfig {
                enabled: true,
                percent_thresholds: vec![60],
                remaining_minutes_enabled: false,
                remaining_minutes: vec![],
            }),
        )
        .expect("per-rule reminder override allowed under Anti-Burla");

        let rules = crate::engine::get_all_rules();
        let yt = rules.iter().find(|r| r.entity_id == "yt").unwrap();
        let resolved = resolve_rule_config(yt.schedule_json.as_deref(), &get_global_config());
        assert!(!resolved.use_global);
        assert_eq!(resolved.config.percent_thresholds, vec![60]);
        assert!(!resolved.config.remaining_minutes_enabled);

        let t0 = 1_750_040_000;
        let ev_at_50 = evaluate_and_record_at(
            &[RuleReminderInput {
                entity_id: "yt".to_string(),
                display_name: "YouTube".to_string(),
                daily_quota_seconds: 1000,
                consumed_seconds: 500,
                remaining_seconds: 500,
                schedule_json: yt.schedule_json.clone(),
            }],
            t0,
        );
        // Global had 25%, but rule overrode to 60% only -> nothing at 50%.
        assert!(ev_at_50.is_empty());

        let ev_at_60 = evaluate_and_record_at(
            &[RuleReminderInput {
                entity_id: "yt".to_string(),
                display_name: "YouTube".to_string(),
                daily_quota_seconds: 1000,
                consumed_seconds: 600,
                remaining_seconds: 400,
                schedule_json: yt.schedule_json.clone(),
            }],
            t0 + 10,
        );
        assert_eq!(ev_at_60.len(), 1);
        assert_eq!(ev_at_60[0].threshold_key, "pct:60");

        let _ = crate::engine::debug_disable_anti_cheat();
        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn minute_threshold_ge_quota_is_suppressed_and_multi_crossing_fires_only_extreme() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("remind2");

        // 1. Quota 300 s, thresholds [15, 5, 1] min, consumed 0 -> 0 events.
        set_global_config(QuotaReminderConfig {
            enabled: true,
            percent_thresholds: vec![],
            remaining_minutes_enabled: true,
            remaining_minutes: vec![15, 5, 1],
        })
        .unwrap();

        let t0 = 1_750_040_000;
        let ev_zero = evaluate_and_record_at(
            &[RuleReminderInput {
                entity_id: "r300".to_string(),
                display_name: "Example".to_string(),
                daily_quota_seconds: 300,
                consumed_seconds: 0,
                remaining_seconds: 300,
                schedule_json: None,
            }],
            t0,
        );
        assert!(ev_zero.is_empty(), "expected 0 events at start of 300s quota, got {ev_zero:?}");

        // Crossing 1 min remaining on 300s quota still fires min:1.
        let ev_1m = evaluate_and_record_at(
            &[RuleReminderInput {
                entity_id: "r300".to_string(),
                display_name: "Example".to_string(),
                daily_quota_seconds: 300,
                consumed_seconds: 240,
                remaining_seconds: 60,
                schedule_json: None,
            }],
            t0 + 240,
        );
        assert_eq!(ev_1m.len(), 1);
        assert_eq!(ev_1m[0].threshold_key, "min:1");

        // 2. Quota 3600 s, jump from 20 min remaining to 4 min -> 1 event (min:5), not 2.
        let base_3600 = RuleReminderInput {
            entity_id: "r3600_jump".to_string(),
            display_name: "Jump".to_string(),
            daily_quota_seconds: 3600,
            consumed_seconds: 2400,
            remaining_seconds: 1200,
            schedule_json: None,
        };
        assert!(evaluate_and_record_at(&[base_3600.clone()], t0).is_empty());

        let ev_jump = evaluate_and_record_at(
            &[RuleReminderInput {
                consumed_seconds: 3360,
                remaining_seconds: 240,
                ..base_3600.clone()
            }],
            t0 + 10,
        );
        assert_eq!(ev_jump.len(), 1, "expected only min:5, got {ev_jump:?}");
        assert_eq!(ev_jump[0].threshold_key, "min:5");

        // Subsequent step at 3 min must not refire min:15.
        assert!(evaluate_and_record_at(
            &[RuleReminderInput {
                consumed_seconds: 3420,
                remaining_seconds: 180,
                ..base_3600
            }],
            t0 + 70,
        )
        .is_empty());

        // 3. Quota 3600 s, normal sequential steps -> min:15, min:5, min:1 in order, 1 each.
        let base_seq = RuleReminderInput {
            entity_id: "r3600_seq".to_string(),
            display_name: "Seq".to_string(),
            daily_quota_seconds: 3600,
            consumed_seconds: 2700,
            remaining_seconds: 900,
            schedule_json: None,
        };
        let s1 = evaluate_and_record_at(&[base_seq.clone()], t0);
        assert_eq!(s1.len(), 1);
        assert_eq!(s1[0].threshold_key, "min:15");

        let s2 = evaluate_and_record_at(
            &[RuleReminderInput {
                consumed_seconds: 3300,
                remaining_seconds: 300,
                ..base_seq.clone()
            }],
            t0 + 600,
        );
        assert_eq!(s2.len(), 1);
        assert_eq!(s2[0].threshold_key, "min:5");

        let s3 = evaluate_and_record_at(
            &[RuleReminderInput {
                consumed_seconds: 3540,
                remaining_seconds: 60,
                ..base_seq
            }],
            t0 + 840,
        );
        assert_eq!(s3.len(), 1);
        assert_eq!(s3[0].threshold_key, "min:1");

        // 4. Percentages 50/80 crossed in same step -> 1 event (80).
        set_global_config(QuotaReminderConfig {
            enabled: true,
            percent_thresholds: vec![50, 80, 95],
            remaining_minutes_enabled: false,
            remaining_minutes: vec![],
        })
        .unwrap();

        let pct_rule = RuleReminderInput {
            entity_id: "rpct".to_string(),
            display_name: "Pct".to_string(),
            daily_quota_seconds: 1000,
            consumed_seconds: 820,
            remaining_seconds: 180,
            schedule_json: None,
        };
        let ev_pct = evaluate_and_record_at(&[pct_rule.clone()], t0);
        assert_eq!(ev_pct.len(), 1, "expected only pct:80, got {ev_pct:?}");
        assert_eq!(ev_pct[0].threshold_key, "pct:80");
        assert_eq!(ev_pct[0].value, 80);

        // Next step at 85% must not refire pct:50.
        assert!(evaluate_and_record_at(
            &[RuleReminderInput {
                consumed_seconds: 850,
                remaining_seconds: 150,
                ..pct_rule.clone()
            }],
            t0 + 30,
        )
        .is_empty());

        // 5. Day rollover resets fired thresholds again.
        let ev_rollover = evaluate_and_record_at(
            &[RuleReminderInput {
                consumed_seconds: 500,
                remaining_seconds: 500,
                ..pct_rule
            }],
            t0 + 86400,
        );
        assert_eq!(ev_rollover.len(), 1);
        assert_eq!(ev_rollover[0].threshold_key, "pct:50");

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn db_lock_reminder_is_short_and_fires_exactly_once_after_release() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("locked");
        let now = 1_750_040_000;
        let rules = [RuleReminderInput {
            entity_id: "yt".to_string(),
            display_name: "YouTube".to_string(),
            daily_quota_seconds: 3600,
            consumed_seconds: 1800,
            remaining_seconds: 1800,
            schedule_json: None,
        }];
        let ext = rusqlite::Connection::open(&db_file).unwrap();
        ext.execute_batch("BEGIN IMMEDIATE; INSERT OR REPLACE INTO app_config (key, value, updated_at_utc) VALUES ('ext_lock', '1', 1);")
            .unwrap();
        let mut fired = 0;
        for i in 0..2 {
            let (hold, ev) = crate::attempts::lock_probe::max_conn_wait_while(|| evaluate_and_record_at(&rules, now + i));
            eprintln!("[hold] reminders={hold:?}");
            assert!(hold < std::time::Duration::from_millis(300), "lembrete segurou o banco por {hold:?}");
            fired += ev.len();
        }
        crate::attempts::lock_probe::assert_busy_timeout_restored();
        ext.execute_batch("ROLLBACK;").unwrap();
        for i in 2..5 {
            fired += evaluate_and_record_at(&rules, now + i).len();
        }
        assert_eq!(fired, 1, "o aviso sai uma vez, sem se perder nem repetir");
        assert_eq!(events_since(0).len(), 1);
        let _ = std::fs::remove_file(db_file);
    }
}
