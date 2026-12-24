//! Degraded-mode rule evaluation from an out-of-database `RulesSnapshot`.
//!
//! When `chronos.db` is corrupt and cannot be opened under Anti-Cheat or Parental Mode,
//! platforms deliver a JSON snapshot of the last known rules/settings via
//! `load_rules_snapshot_json`. Effective daily quotas (weekday/weekend/holiday) are
//! halved (floor, minimum 60 s), tracked in memory via `DegradedUsage` (resets at local
//! midnight), and emergency tokens are refused.

use std::collections::BTreeMap;

use parking_lot::Mutex;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::adult::{self, AdultFilterSettings};
use crate::db::{self, WhitelistGroupItem};
use crate::engine::{
    self, AntiCheatStateItem, EvalEnvContext, ForegroundDecision, RuleEvalOutcome, SiteStatusItem,
    STAYFOCUSD_CHALLENGE_TEXT,
};
use crate::holidays;

pub const RULES_SNAPSHOT_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SnapshotRule {
    pub entity_id: String,
    pub display_name: String,
    pub daily_quota_seconds: i64,
    pub is_blocked_completely: bool,
    pub target_type: String,
    pub pattern: String,
    #[serde(default)]
    pub weekend_quota_seconds: Option<i64>,
    #[serde(default)]
    pub schedule_json: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub breath_seconds: i64,
    #[serde(default)]
    pub ratchet_locked_until_utc: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotWhitelistGroup {
    pub group_id: String,
    pub display_name: String,
    pub items: String,
    #[serde(default)]
    pub created_at_utc: i64,
}

impl From<&SnapshotWhitelistGroup> for WhitelistGroupItem {
    fn from(g: &SnapshotWhitelistGroup) -> Self {
        Self {
            group_id: g.group_id.clone(),
            display_name: g.display_name.clone(),
            items: g.items.clone(),
            created_at_utc: g.created_at_utc,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RulesSnapshot {
    pub version: u32,
    pub taken_at_utc: i64,
    #[serde(default)]
    pub rules: Vec<SnapshotRule>,
    #[serde(default)]
    pub whitelist_groups: Vec<SnapshotWhitelistGroup>,
    #[serde(default)]
    pub adult_filter: AdultFilterSettings,
    #[serde(default)]
    pub app_mode: String,
    #[serde(default)]
    pub anti_cheat_mode: String,
    #[serde(default)]
    pub anti_cheat_nuke_until_utc: i64,
    #[serde(default)]
    pub anti_cheat_current_text: String,
    #[serde(default)]
    pub custom_holidays: BTreeMap<String, String>,
    #[serde(default)]
    pub holiday_quotas: BTreeMap<String, i64>,
    #[serde(default)]
    pub penalty_until: i64,
    #[serde(default)]
    pub leisure_locked_start: i64,
    #[serde(default)]
    pub leisure_locked_until: i64,
}

impl RulesSnapshot {
    pub fn to_json(&self) -> Result<String, String> {
        serde_json::to_string(self)
            .map_err(|e| format!("Falha ao serializar snapshot de regras: {e}"))
    }

    pub fn from_json(json: &str) -> Result<Self, String> {
        let trimmed = json.trim();
        if trimmed.is_empty() {
            return Err("Snapshot de regras vazio.".to_string());
        }
        let parsed: Self = serde_json::from_str(trimmed)
            .map_err(|e| format!("Snapshot de regras inválido ou corrompido: {e}"))?;
        if parsed.version != RULES_SNAPSHOT_VERSION {
            return Err(format!(
                "Versão de snapshot não suportada: {} (esperado {RULES_SNAPSHOT_VERSION}).",
                parsed.version
            ));
        }
        Ok(parsed)
    }

    pub(crate) fn whitelist_items(&self) -> Vec<WhitelistGroupItem> {
        self.whitelist_groups.iter().map(WhitelistGroupItem::from).collect()
    }

    pub(crate) fn effective_adult_settings(&self) -> AdultFilterSettings {
        adult::normalize_settings(self.adult_filter.clone(), self.app_mode == "PARENTAL")
    }
}

#[derive(Debug, Clone)]
pub(crate) struct LocalTimeInfo {
    pub day_start: i64,
    pub day_end: i64,
    pub today_date: String,
    pub ymd: holidays::Ymd,
    pub dow: i32,
    pub cur_h: i32,
    pub cur_m: i32,
    pub cur_s: i32,
    pub is_weekend: bool,
}

pub(crate) fn local_time_info(now: i64) -> LocalTimeInfo {
    crate::locked_tz::local_time_info_at(now)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DegradedUsage {
    pub day_date: String,
    pub consumed_by_rule: BTreeMap<String, i64>,
    pub last_tick_at_by_rule: BTreeMap<String, i64>,
}

impl DegradedUsage {
    pub fn new() -> Self {
        Self::default()
    }

    fn ensure_day(&mut self, now: i64) {
        let today = local_time_info(now).today_date;
        if self.day_date != today {
            self.day_date = today;
            self.consumed_by_rule.clear();
            self.last_tick_at_by_rule.clear();
        }
    }

    pub fn consumed(&self, entity_id: &str, now: i64) -> i64 {
        let today = local_time_info(now).today_date;
        if self.day_date != today {
            return 0;
        }
        *self.consumed_by_rule.get(entity_id).unwrap_or(&0)
    }

    pub fn record_seconds(&mut self, entity_id: &str, seconds: i64, now: i64) -> i64 {
        self.ensure_day(now);
        let entry = self.consumed_by_rule.entry(entity_id.to_string()).or_insert(0);
        *entry = entry.saturating_add(seconds.max(0));
        *entry
    }

    pub fn record_interval_seconds(&mut self, entity_id: &str, seconds: i64, now: i64) -> i64 {
        let total = self.record_seconds(entity_id, seconds, now);
        self.last_tick_at_by_rule.insert(entity_id.to_string(), now);
        total
    }

    pub fn record_tick(
        &mut self,
        entity_id: &str,
        now: i64,
        last_noncounted: Option<i64>,
    ) -> i64 {
        self.ensure_day(now);
        let prev = self.last_tick_at_by_rule.get(entity_id).copied();
        if let Some(p) = prev {
            if now <= p {
                return *self.consumed_by_rule.get(entity_id).unwrap_or(&0);
            }
        }
        let inc = match prev {
            Some(p) if now - p <= 3 && !matches!(last_noncounted, Some(nc) if nc >= p && nc <= now) => {
                now - p
            }
            _ => 1,
        };
        self.last_tick_at_by_rule.insert(entity_id.to_string(), now);
        let entry = self.consumed_by_rule.entry(entity_id.to_string()).or_insert(0);
        *entry = entry.saturating_add(inc);
        *entry
    }

    pub fn reset(&mut self) {
        self.day_date.clear();
        self.consumed_by_rule.clear();
        self.last_tick_at_by_rule.clear();
    }
}

static LOADED_SNAPSHOT: Mutex<Option<RulesSnapshot>> = Mutex::new(None);
static DEGRADED_USAGE: Mutex<DegradedUsage> = Mutex::new(DegradedUsage {
    day_date: String::new(),
    consumed_by_rule: BTreeMap::new(),
    last_tick_at_by_rule: BTreeMap::new(),
});
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "android", test))]
static LAST_DEGRADED_LOAD_LOG: Mutex<Option<String>> = Mutex::new(None);

pub(crate) fn load_rules_snapshot(snapshot: RulesSnapshot) {
    *LOADED_SNAPSHOT.lock() = Some(snapshot);
    DEGRADED_USAGE.lock().reset();
}

pub fn load_rules_snapshot_json(json: &str) -> Result<(), String> {
    let parsed = RulesSnapshot::from_json(json)?;
    load_rules_snapshot(parsed);
    Ok(())
}

pub fn loaded_rules_snapshot() -> Option<RulesSnapshot> {
    LOADED_SNAPSHOT.lock().clone()
}

pub fn clear_loaded_rules_snapshot() {
    *LOADED_SNAPSHOT.lock() = None;
    DEGRADED_USAGE.lock().reset();
}

pub(crate) fn is_degraded_entity_counting(entity_id: &str, now: i64) -> bool {
    let today = local_time_info(now).today_date;
    let usage = DEGRADED_USAGE.lock();
    if usage.day_date != today {
        return false;
    }
    usage
        .last_tick_at_by_rule
        .get(entity_id)
        .copied()
        .is_some_and(|last| last >= now - 2)
}

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "android", test))]
pub(crate) fn record_degraded_load_log(msg: String) {
    eprintln!("{msg}");
    *LAST_DEGRADED_LOAD_LOG.lock() = Some(msg);
}

#[cfg(test)]
pub(crate) fn last_degraded_load_log() -> Option<String> {
    LAST_DEGRADED_LOAD_LOG.lock().clone()
}

#[cfg(target_os = "linux")]
pub fn rules_snapshot_from_vault_at(
    snap: &crate::vault::Snapshot,
    taken_at_utc: i64,
) -> RulesSnapshot {
    let mut rules: Vec<SnapshotRule> = snap
        .rules
        .iter()
        .map(|(entity_id, r)| SnapshotRule {
            entity_id: entity_id.clone(),
            display_name: r.display_name.clone(),
            daily_quota_seconds: r.daily_quota_seconds,
            is_blocked_completely: r.is_blocked_completely != 0,
            target_type: if r.target_type.trim().is_empty() {
                "APP".to_string()
            } else {
                r.target_type.clone()
            },
            pattern: r.pattern.clone().unwrap_or_default(),
            weekend_quota_seconds: r.weekend_quota_seconds,
            schedule_json: r.schedule_json.clone(),
            reason: None,
            icon: None,
            breath_seconds: 0,
            ratchet_locked_until_utc: r.ratchet_locked_until_utc,
        })
        .collect();
    rules.sort_by(|a, b| {
        a.display_name
            .cmp(&b.display_name)
            .then_with(|| a.entity_id.cmp(&b.entity_id))
    });

    let whitelist_groups = snap
        .whitelist
        .iter()
        .map(|(group_id, w)| SnapshotWhitelistGroup {
            group_id: group_id.clone(),
            display_name: w.display_name.clone(),
            items: w.items.clone(),
            created_at_utc: w.created_at_utc,
        })
        .collect();

    let cfg_str = |key: &str| snap.config.get(key).map(String::as_str);
    let app_mode = cfg_str("app_mode")
        .unwrap_or("SELF_CONTROL")
        .to_string();
    let adult_raw = cfg_str("adult_filter")
        .and_then(adult::parse_settings_json)
        .unwrap_or_default();
    let adult_filter = adult::normalize_settings(adult_raw, app_mode == "PARENTAL");

    let anti_cheat_mode = cfg_str("anti_cheat_mode")
        .unwrap_or("OFF")
        .to_string();
    let anti_cheat_nuke_until_utc = cfg_str("anti_cheat_nuke_until_utc")
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(0);
    let anti_cheat_current_text = cfg_str("anti_cheat_current_text")
        .unwrap_or_default()
        .to_string();

    let custom_holidays = cfg_str("custom_holidays")
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default();
    let holiday_quotas = cfg_str("holiday_quotas")
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default();

    let penalty_until = cfg_str("penalty_until")
        .and_then(|v| v.trim().parse::<i64>().ok())
        .unwrap_or(0);
    let leisure_locked_start = cfg_str("emergency_lock_start_utc")
        .and_then(|v| v.trim().parse::<i64>().ok())
        .unwrap_or(0);
    let leisure_locked_until = snap.tokens.map(|(_, locked)| locked).unwrap_or(0);

    RulesSnapshot {
        version: RULES_SNAPSHOT_VERSION,
        taken_at_utc,
        rules,
        whitelist_groups,
        adult_filter,
        app_mode,
        anti_cheat_mode,
        anti_cheat_nuke_until_utc,
        anti_cheat_current_text,
        custom_holidays,
        holiday_quotas,
        penalty_until,
        leisure_locked_start,
        leisure_locked_until,
    }
}

#[cfg(target_os = "linux")]
pub fn rules_snapshot_from_vault(snap: &crate::vault::Snapshot) -> RulesSnapshot {
    rules_snapshot_from_vault_at(snap, 0)
}

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "android", test))]
pub(crate) fn check_protection_allows_degraded_load(protection: &str, source_label: &str) -> bool {
    if protection == "none" {
        clear_loaded_rules_snapshot();
        record_degraded_load_log(format!(
            "[db-corrupt] proteção=none ({source_label}); seguindo sem bloqueio degradado"
        ));
        return false;
    }
    if protection == "unknown" {
        clear_loaded_rules_snapshot();
        record_degraded_load_log(format!(
            "[db-corrupt] estado de proteção=unknown ({source_label}); seguindo sem bloqueio degradado"
        ));
        return false;
    }
    true
}

/// Loads the rules snapshot from the Linux root vault when SQLite fails to open
/// under active Anti-Cheat or Parental protection. Clears any stale snapshot and
/// logs when protection is `"none"`, `"unknown"`, or the vault is missing/unreadable.
#[cfg(target_os = "linux")]
pub fn load_snapshot_from_vault_for_corrupt_db() -> bool {
    let protection = crate::vault::protection_state_outside_db();
    if !check_protection_allows_degraded_load(&protection, "sem AB/parental ou cofre ilegível") {
        return false;
    }
    let Some(state) = crate::vault::read_published_state() else {
        clear_loaded_rules_snapshot();
        record_degraded_load_log(format!(
            "[db-corrupt] proteção={protection}, mas não foi possível ler o cofre; seguindo sem bloqueio degradado"
        ));
        return false;
    };
    let taken_at = if state.updated_at > 0 {
        state.updated_at
    } else {
        crate::trusted_time::now_secs()
    };
    let snapshot = rules_snapshot_from_vault_at(&state.snapshot, taken_at);
    let rule_count = snapshot.rules.len();
    load_rules_snapshot(snapshot);
    record_degraded_load_log(format!(
        "[db-corrupt] snapshot do cofre carregado em modo degradado (proteção={protection}, regras={rule_count})"
    ));
    true
}

pub(crate) fn read_degraded_consumed(entity_id: &str, now: i64) -> i64 {
    DEGRADED_USAGE.lock().consumed(entity_id, now)
}

pub(crate) fn record_degraded_tick_usage(
    entity_id: &str,
    now: i64,
    last_noncounted: Option<i64>,
) -> i64 {
    DEGRADED_USAGE.lock().record_tick(entity_id, now, last_noncounted)
}

fn read_conn_config(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM app_config WHERE key = ?1", [key], |r| r.get(0))
        .ok()
}

pub fn snapshot_from_conn(conn: &Connection) -> RulesSnapshot {
    snapshot_from_conn_at(conn, crate::trusted_time::now_secs())
}

pub fn snapshot_from_conn_at(conn: &Connection, taken_at_utc: i64) -> RulesSnapshot {
    let rules = engine::get_all_rules_on_conn(conn)
        .into_iter()
        .map(|r| SnapshotRule {
            entity_id: r.entity_id,
            display_name: r.display_name,
            daily_quota_seconds: r.daily_quota_seconds,
            is_blocked_completely: r.is_blocked_completely,
            target_type: r.target_type,
            pattern: r.pattern,
            weekend_quota_seconds: r.weekend_quota_seconds,
            schedule_json: r.schedule_json,
            reason: r.reason,
            icon: r.icon,
            breath_seconds: r.breath_seconds,
            ratchet_locked_until_utc: r.ratchet_locked_until_utc,
        })
        .collect();

    let whitelist_groups = db::get_all_whitelist_groups_on_conn(conn)
        .into_iter()
        .map(|w| SnapshotWhitelistGroup {
            group_id: w.group_id,
            display_name: w.display_name,
            items: w.items,
            created_at_utc: w.created_at_utc,
        })
        .collect();

    let app_mode = read_conn_config(conn, "app_mode").unwrap_or_else(|| "SELF_CONTROL".to_string());
    let adult_raw = read_conn_config(conn, "adult_filter")
        .and_then(|raw| adult::parse_settings_json(&raw))
        .unwrap_or_default();
    let adult_filter = adult::normalize_settings(adult_raw, app_mode == "PARENTAL");

    let anti_cheat_mode = read_conn_config(conn, "anti_cheat_mode").unwrap_or_else(|| "OFF".to_string());
    let anti_cheat_nuke_until_utc = read_conn_config(conn, "anti_cheat_nuke_until_utc")
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(0);
    let anti_cheat_current_text = read_conn_config(conn, "anti_cheat_current_text").unwrap_or_default();

    let custom_holidays = read_conn_config(conn, "custom_holidays")
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    let holiday_quotas = read_conn_config(conn, "holiday_quotas")
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();

    let penalty_until = read_conn_config(conn, "penalty_until")
        .and_then(|v| v.trim().parse::<i64>().ok())
        .unwrap_or(0);
    let leisure_locked_start = read_conn_config(conn, "emergency_lock_start_utc")
        .and_then(|v| v.trim().parse::<i64>().ok())
        .unwrap_or(0);
    let leisure_locked_until: i64 = conn
        .query_row(
            "SELECT leisure_locked_until_utc FROM emergency_tokens WHERE id = 1",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);

    RulesSnapshot {
        version: RULES_SNAPSHOT_VERSION,
        taken_at_utc,
        rules,
        whitelist_groups,
        adult_filter,
        app_mode,
        anti_cheat_mode,
        anti_cheat_nuke_until_utc,
        anti_cheat_current_text,
        custom_holidays,
        holiday_quotas,
        penalty_until,
        leisure_locked_start,
        leisure_locked_until,
    }
}

/// Computes the degraded-mode effective quota for `rule` at `now`:
/// half of the effective day quota (weekday / weekend / holiday), floored in seconds,
/// with a minimum of 60 s for positive non-blocked quotas.
pub fn degraded_effective_quota(snapshot: &RulesSnapshot, rule: &SnapshotRule, now: i64) -> i64 {
    if rule.is_blocked_completely {
        return 0;
    }
    let lt = local_time_info(now);
    let base = if lt.is_weekend && rule.weekend_quota_seconds.unwrap_or(0) > 0 {
        rule.weekend_quota_seconds.unwrap()
    } else {
        rule.daily_quota_seconds
    };
    let is_holiday = holidays::national_holidays(lt.ymd.0).contains_key(&lt.ymd)
        || snapshot
            .custom_holidays
            .contains_key(&holidays::format_ymd(lt.ymd));
    let effective_day_quota = if is_holiday {
        snapshot
            .holiday_quotas
            .get(&rule.entity_id)
            .copied()
            .unwrap_or(base)
    } else {
        base
    };
    if effective_day_quota > 0 {
        (effective_day_quota / 2).max(60)
    } else {
        0
    }
}

pub(crate) fn build_eval_context(snapshot: &RulesSnapshot, now: i64) -> EvalEnvContext {
    let lt = local_time_info(now);
    EvalEnvContext {
        now,
        day_start: lt.day_start,
        day_end: lt.day_end,
        today_date: lt.today_date,
        day_of_week: lt.dow,
        cur_h: lt.cur_h,
        cur_m: lt.cur_m,
        cur_s: lt.cur_s,
        is_weekend: lt.is_weekend,
        penalty_until: snapshot.penalty_until,
        emergency_tokens: 0,
        leisure_locked_start: snapshot.leisure_locked_start,
        leisure_locked_until: snapshot.leisure_locked_until,
        emergency_bonuses: BTreeMap::new(),
        pomodoro_status: crate::pomodoro::PomodoroStatus {
            phase: crate::pomodoro::Phase::Off,
            cycle: 0,
            total_cycles: 0,
            remaining_secs: 0,
            phase_ends_utc: 0,
        },
        wl_groups: snapshot.whitelist_items(),
        reserve_caps: BTreeMap::new(),
    }
}

pub(crate) fn evaluate_rule_from_snapshot(
    snapshot: &RulesSnapshot,
    rule: &SnapshotRule,
    consumed_seconds: i64,
    item_whitelisted: bool,
    now: i64,
) -> RuleEvalOutcome {
    let ctx = build_eval_context(snapshot, now);
    let quota = degraded_effective_quota(snapshot, rule, now);
    engine::evaluate_rule_block_resolved(
        &rule.entity_id,
        quota,
        rule.is_blocked_completely,
        rule.schedule_json.as_deref(),
        consumed_seconds,
        item_whitelisted,
        &ctx,
    )
}

pub(crate) fn is_target_whitelisted_in_snapshot(
    snapshot: &RulesSnapshot,
    target: &str,
    title: &str,
) -> bool {
    let wl_groups = snapshot.whitelist_items();
    db::is_item_in_whitelist_groups(&wl_groups, target)
        || wl_groups
            .iter()
            .any(|wg| engine::whitelist_items_match_target(&wg.items, target, title))
}

pub fn evaluate_from_snapshot(
    snapshot: &RulesSnapshot,
    target: &str,
    now: i64,
) -> ForegroundDecision {
    let usage = DEGRADED_USAGE.lock();
    evaluate_from_snapshot_with_usage(snapshot, target, now, &usage)
}

pub fn evaluate_from_snapshot_with_usage(
    snapshot: &RulesSnapshot,
    target: &str,
    now: i64,
    usage: &DegradedUsage,
) -> ForegroundDecision {
    let clean_id = target.trim();
    let empty_decision = ForegroundDecision {
        identity: clean_id.to_string(),
        is_blocked: false,
        is_whitelisted: false,
        matched_entity_id: None,
        display_name: None,
        reason: String::new(),
        custom_reason: None,
        seconds_until_unlock: None,
        remaining_seconds: 0,
        daily_quota_seconds: 0,
        consumed_seconds: 0,
        breath_seconds: 0,
        requires_breath: false,
        breath_grace_until_utc: None,
    };
    if clean_id.is_empty() || crate::self_guard::is_chronos_target(clean_id) {
        return empty_decision;
    }

    let adult_cfg = snapshot.effective_adult_settings();
    if adult_cfg.enabled {
        if let Some(hit) = adult::check_with_loaded_domains(&adult_cfg, clean_id, "") {
            return ForegroundDecision {
                matched_entity_id: Some("adult_filter".to_string()),
                display_name: Some("Conteúdo adulto".to_string()),
                is_blocked: true,
                reason: "adult".to_string(),
                custom_reason: Some(adult::blocked_reason(&hit)),
                ..empty_decision
            };
        }
    }

    if is_target_whitelisted_in_snapshot(snapshot, clean_id, "") {
        return ForegroundDecision {
            is_whitelisted: true,
            ..empty_decision
        };
    }

    let ctx = build_eval_context(snapshot, now);
    let mut matching = Vec::new();
    for rule in &snapshot.rules {
        if engine::rule_matches_web_target(
            &rule.entity_id,
            &rule.target_type,
            &rule.pattern,
            clean_id,
            "",
        ) || engine::rule_matches_foreground_identity(
            &rule.entity_id,
            &rule.target_type,
            &rule.pattern,
            clean_id,
        ) {
            matching.push(rule);
        }
    }

    if matching.is_empty() {
        return empty_decision;
    }

    let mut any_non_whitelisted = false;
    let mut best_allowed: Option<ForegroundDecision> = None;

    for rule in matching {
        let consumed = usage.consumed(&rule.entity_id, now);
        let daily_quota = degraded_effective_quota(snapshot, rule, now);
        let outcome = engine::evaluate_rule_block_resolved(
            &rule.entity_id,
            daily_quota,
            rule.is_blocked_completely,
            rule.schedule_json.as_deref(),
            consumed,
            false,
            &ctx,
        );
        if outcome.is_whitelisted {
            continue;
        }
        any_non_whitelisted = true;

        let display = if rule.display_name.trim().is_empty() {
            clean_id.to_string()
        } else {
            rule.display_name.trim().to_string()
        };
        let custom_reason = rule
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        if outcome.is_blocked {
            return ForegroundDecision {
                identity: clean_id.to_string(),
                is_blocked: true,
                is_whitelisted: false,
                matched_entity_id: Some(rule.entity_id.clone()),
                display_name: Some(display),
                reason: outcome.reason.to_string(),
                custom_reason,
                seconds_until_unlock: outcome.seconds_until_unlock,
                remaining_seconds: 0,
                daily_quota_seconds: outcome.daily_quota_seconds,
                consumed_seconds: consumed,
                breath_seconds: rule.breath_seconds,
                requires_breath: false,
                breath_grace_until_utc: None,
            };
        }

        if outcome.is_active_day {
            let candidate = ForegroundDecision {
                identity: clean_id.to_string(),
                is_blocked: false,
                is_whitelisted: false,
                matched_entity_id: Some(rule.entity_id.clone()),
                display_name: Some(display),
                reason: String::new(),
                custom_reason,
                seconds_until_unlock: None,
                remaining_seconds: outcome.remaining_seconds,
                daily_quota_seconds: outcome.daily_quota_seconds,
                consumed_seconds: consumed,
                breath_seconds: rule.breath_seconds,
                requires_breath: false,
                breath_grace_until_utc: None,
            };
            let replace = match &best_allowed {
                None => true,
                Some(prev) => candidate.remaining_seconds < prev.remaining_seconds,
            };
            if replace {
                best_allowed = Some(candidate);
            }
        }
    }

    if !any_non_whitelisted {
        return ForegroundDecision {
            is_whitelisted: true,
            ..empty_decision
        };
    }

    best_allowed.unwrap_or(empty_decision)
}

pub(crate) fn snapshot_anti_cheat_state(
    snapshot: &RulesSnapshot,
    now: i64,
) -> AntiCheatStateItem {
    let mode = snapshot.anti_cheat_mode.as_str();
    let nuke_until = snapshot.anti_cheat_nuke_until_utc;
    let is_active = if mode == "NUKE" {
        now < nuke_until
    } else {
        mode == "CHALLENGE"
    };
    let remaining = if mode == "NUKE" && now < nuke_until {
        nuke_until - now
    } else {
        0
    };
    let challenge_text = if snapshot.anti_cheat_current_text.trim().is_empty() {
        STAYFOCUSD_CHALLENGE_TEXT.to_string()
    } else {
        snapshot.anti_cheat_current_text.clone()
    };
    AntiCheatStateItem {
        is_active,
        mode: if is_active { mode.to_string() } else { "OFF".to_string() },
        nuke_remaining_seconds: remaining,
        challenge_text,
    }
}

pub(crate) fn snapshot_site_rules_status_with_usage(
    snapshot: &RulesSnapshot,
    now: i64,
    usage: &DegradedUsage,
) -> Vec<SiteStatusItem> {
    let ctx = build_eval_context(snapshot, now);
    let mut list = Vec::new();
    for rule in &snapshot.rules {
        let consumed = usage.consumed(&rule.entity_id, now);
        let daily_quota = degraded_effective_quota(snapshot, rule, now);
        let outcome = engine::evaluate_rule_block_resolved(
            &rule.entity_id,
            daily_quota,
            rule.is_blocked_completely,
            rule.schedule_json.as_deref(),
            consumed,
            false,
            &ctx,
        );
        list.push(SiteStatusItem {
            entity_id: rule.entity_id.clone(),
            display_name: rule.display_name.clone(),
            target_type: rule.target_type.clone(),
            pattern: rule.pattern.clone(),
            daily_quota_seconds: outcome.daily_quota_seconds,
            consumed_seconds: consumed,
            remaining_seconds: outcome.remaining_seconds,
            is_blocked: outcome.is_blocked,
            emergency_tokens_remaining: 0,
            is_weekend: ctx.is_weekend,
            weekend_quota_seconds: rule.weekend_quota_seconds,
            breath_seconds: rule.breath_seconds,
            is_active_day: outcome.is_active_day,
            is_whitelisted: outcome.is_whitelisted,
        });
    }
    list
}

pub(crate) fn snapshot_site_rules_status(
    snapshot: &RulesSnapshot,
    now: i64,
) -> Vec<SiteStatusItem> {
    let usage = DEGRADED_USAGE.lock();
    snapshot_site_rules_status_with_usage(snapshot, now, &usage)
}

pub(crate) fn snapshot_site_rule_block_reason(
    snapshot: &RulesSnapshot,
    entity_id: &str,
    now: i64,
) -> &'static str {
    let Some(rule) = snapshot.rules.iter().find(|r| r.entity_id == entity_id) else {
        return "";
    };
    let consumed = read_degraded_consumed(entity_id, now);
    evaluate_rule_from_snapshot(snapshot, rule, consumed, false, now).reason
}

pub fn rules_snapshots_match_content(a: &RulesSnapshot, b: &RulesSnapshot) -> bool {
    let mut b_cmp = b.clone();
    b_cmp.taken_at_utc = a.taken_at_utc;
    *a == b_cmp
}

/// Records `[start, end)` into in-memory `DEGRADED_USAGE` for matching active, unblocked,
/// non-whitelisted snapshot rules without touching SQLite.
pub fn record_degraded_usage_interval(
    snapshot: &RulesSnapshot,
    identity: &str,
    start: i64,
    end: i64,
) -> bool {
    let clean_id = identity.trim();
    if clean_id.is_empty()
        || end <= start
        || crate::self_guard::is_chronos_target(clean_id)
    {
        return false;
    }
    if is_target_whitelisted_in_snapshot(snapshot, clean_id, "") {
        return false;
    }
    let mut recorded_any = false;
    let mut cursor = start;
    while cursor < end {
        let lt = local_time_info(cursor);
        let chunk_end = end.min(lt.day_end.max(cursor + 1));
        let eval_ts = if chunk_end == lt.day_end {
            (chunk_end - 1).max(cursor)
        } else {
            chunk_end
        };
        let elapsed = (chunk_end - cursor).max(0);
        if elapsed > 0 {
            let mut usage = DEGRADED_USAGE.lock();
            for rule in &snapshot.rules {
                let matches = engine::rule_matches_web_target(
                    &rule.entity_id,
                    &rule.target_type,
                    &rule.pattern,
                    clean_id,
                    "",
                ) || engine::rule_matches_foreground_identity(
                    &rule.entity_id,
                    &rule.target_type,
                    &rule.pattern,
                    clean_id,
                );
                if !matches {
                    continue;
                }
                let consumed = usage.consumed(&rule.entity_id, eval_ts);
                let outcome = evaluate_rule_from_snapshot(snapshot, rule, consumed, false, eval_ts);
                if !outcome.is_whitelisted && outcome.is_active_day && !outcome.is_blocked {
                    usage.record_interval_seconds(&rule.entity_id, elapsed, eval_ts);
                    recorded_any = true;
                }
            }
        }
        cursor = chunk_end;
    }
    recorded_any
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use crate::engine;

    fn open_isolated_conn() -> Connection {
        let conn = Connection::open_in_memory().expect("open in-memory db");
        db::init_schema_on_conn(&conn).expect("init schema");
        conn
    }

    fn insert_rule(
        conn: &Connection,
        entity_id: &str,
        display_name: &str,
        daily_quota: i64,
        blocked: bool,
        target_type: &str,
        pattern: &str,
        weekend_quota: Option<i64>,
        schedule_json: Option<&str>,
    ) {
        conn.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, updated_at_utc, target_type, pattern, weekend_quota_seconds, schedule_json)
             VALUES (?1, ?2, ?3, ?4, 'SELF_CONTROL', 1000, ?5, ?6, ?7, ?8)",
            rusqlite::params![
                entity_id,
                display_name,
                daily_quota,
                i32::from(blocked),
                target_type,
                pattern,
                weekend_quota,
                schedule_json,
            ],
        )
        .expect("insert rule");
    }

    fn set_cfg(conn: &Connection, key: &str, value: &str) {
        conn.execute(
            "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, 1000)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
            [key, value],
        )
        .expect("set config");
    }

    fn local_timestamp(year: i32, month: u32, day: u32, hour: u32, min: u32, sec: u32) -> i64 {
        let conn = Connection::open_in_memory().unwrap();
        let iso = format!("{year:04}-{month:02}-{day:02} {hour:02}:{min:02}:{sec:02}");
        conn.query_row(
            "SELECT CAST(strftime('%s', ?1, 'utc') AS INTEGER)",
            [iso],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn e3b1_1_snapshot_matches_evaluate_rule_block_resolved_for_10_targets() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_loaded_rules_snapshot();
        let conn = open_isolated_conn();
        insert_rule(&conn, "r_block", "Steam Block", 0, true, "APP", "steam", None, None);
        insert_rule(
            &conn,
            "r_quota",
            "Video & Social",
            3600,
            false,
            "SITE_GROUP",
            "youtube.com,reddit.com",
            None,
            None,
        );
        insert_rule(
            &conn,
            "r_kw",
            "Keyword Block",
            1200,
            false,
            "KEYWORD",
            "twitch",
            None,
            None,
        );
        let mut adult_cfg = AdultFilterSettings::default();
        adult_cfg.enabled = true;
        set_cfg(&conn, "adult_filter", &serde_json::to_string(&adult_cfg).unwrap());
        set_cfg(&conn, "anti_cheat_mode", "CHALLENGE");

        let snap = snapshot_from_conn(&conn);
        let _absent = db::DbAbsentGuard::new();
        // Monday 2026-06-08 14:00:00 local (non-holiday)
        let now = local_timestamp(2026, 6, 8, 14, 0, 0);
        let pre = engine::EvalEnvPre::from_conn_isolated(&conn, now);
        let ctx = engine::EvalEnvContext::from_conn(&conn, now, pre);

        let targets = [
            ("steam", Some(("r_block", 0, true, None))),
            ("STEAM", Some(("r_block", 0, true, None))),
            ("youtube.com", Some(("r_quota", 3600, false, None))),
            ("https://www.youtube.com/watch?v=123", Some(("r_quota", 3600, false, None))),
            ("reddit.com", Some(("r_quota", 3600, false, None))),
            ("https://twitch.tv/stream", Some(("r_kw", 1200, false, None))),
            ("https://pornhub.com", None),
            ("https://xvideos.com/video", None),
            ("https://wikipedia.org", None),
            ("notepad", None),
        ];

        for (target, expected_rule) in targets {
            let snap_dec = evaluate_from_snapshot(&snap, target, now);
            if target.contains("pornhub") || target.contains("xvideos") {
                assert!(snap_dec.is_blocked, "+18 target {target} must be blocked");
                continue;
            }
            match expected_rule {
                Some((eid, quota, forced, sched)) => {
                    let resolved = engine::evaluate_rule_block_resolved(
                        eid, quota, forced, sched, 0, false, &ctx,
                    );
                    assert_eq!(
                        snap_dec.is_blocked, resolved.is_blocked,
                        "mismatch is_blocked for {target}"
                    );
                    assert_eq!(
                        snap_dec.reason, resolved.reason,
                        "mismatch reason for {target}"
                    );
                }
                None => {
                    assert!(!snap_dec.is_blocked, "unmatched target {target} must be allowed");
                }
            }
        }
    }

    #[test]
    fn e3b1_2_degraded_quota_halving_min60_weekend_and_midnight_reset() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_loaded_rules_snapshot();
        let conn = open_isolated_conn();
        insert_rule(
            &conn,
            "r_3600",
            "YT",
            3600,
            false,
            "SITE",
            "youtube.com",
            Some(1200),
            None,
        );
        insert_rule(&conn, "r_90", "Mini", 90, false, "SITE", "mini.com", None, None);
        set_cfg(&conn, "custom_holidays", r#"{"2026-06-09":"Feriado Teste"}"#);
        set_cfg(&conn, "holiday_quotas", r#"{"r_3600":2400}"#);

        let snap = snapshot_from_conn(&conn);
        let _absent = db::DbAbsentGuard::new();
        // Wednesday 2026-06-10 15:00:00 local (weekday, non-holiday)
        let weekday_now = local_timestamp(2026, 6, 10, 15, 0, 0);
        // Tuesday 2026-06-09 15:00:00 local (custom holiday)
        let holiday_now = local_timestamp(2026, 6, 9, 15, 0, 0);
        // Saturday 2026-06-13 15:00:00 local (weekend, non-holiday)
        let weekend_now = local_timestamp(2026, 6, 13, 15, 0, 0);

        let mut usage = DegradedUsage::new();
        let d0 = evaluate_from_snapshot_with_usage(&snap, "youtube.com", weekday_now, &usage);
        assert!(!d0.is_blocked);
        assert_eq!(d0.daily_quota_seconds, 1800);
        assert_eq!(d0.remaining_seconds, 1800);

        // Up to 1800 s allowed (at 1799 consumed -> 1 s remaining; at 1800 consumed -> 1801st second blocked)
        usage.record_seconds("r_3600", 1799, weekday_now);
        let d1799 = evaluate_from_snapshot_with_usage(&snap, "youtube.com", weekday_now, &usage);
        assert!(!d1799.is_blocked, "1799s consumed out of 1800s must still allow");
        assert_eq!(d1799.remaining_seconds, 1);

        usage.record_seconds("r_3600", 1, weekday_now);
        let d1800 = evaluate_from_snapshot_with_usage(&snap, "youtube.com", weekday_now, &usage);
        assert!(d1800.is_blocked, "at 1800s consumed, 1801st second must block");
        assert_eq!(d1800.reason, "quota");

        // Minimum 60s when configured quota is 90s (90/2 = 45 -> min 60s)
        let d_min = evaluate_from_snapshot_with_usage(&snap, "mini.com", weekday_now, &usage);
        assert_eq!(d_min.daily_quota_seconds, 60);
        assert!(!d_min.is_blocked);
        usage.record_seconds("r_90", 60, weekday_now);
        assert!(evaluate_from_snapshot_with_usage(&snap, "mini.com", weekday_now, &usage).is_blocked);

        // Weekend uses half of weekend quota (1200 / 2 = 600)
        let d_wk = evaluate_from_snapshot_with_usage(&snap, "youtube.com", weekend_now, &usage);
        assert_eq!(d_wk.daily_quota_seconds, 600);
        assert!(!d_wk.is_blocked);

        // Holiday uses half of holiday quota (2400 / 2 = 1200)
        let d_hol = evaluate_from_snapshot_with_usage(&snap, "youtube.com", holiday_now, &usage);
        assert_eq!(d_hol.daily_quota_seconds, 1200);
        assert!(!d_hol.is_blocked);

        // Midnight resets DegradedUsage counter
        let before_midnight = local_timestamp(2026, 6, 10, 23, 59, 59);
        let after_midnight = local_timestamp(2026, 6, 11, 0, 0, 0);
        let mut midnight_usage = DegradedUsage::new();
        midnight_usage.record_seconds("r_3600", 1800, before_midnight);
        assert!(evaluate_from_snapshot_with_usage(&snap, "youtube.com", before_midnight, &midnight_usage).is_blocked);
        assert_eq!(midnight_usage.consumed("r_3600", after_midnight), 0);
        let after = evaluate_from_snapshot_with_usage(&snap, "youtube.com", after_midnight, &midnight_usage);
        assert!(!after.is_blocked);
        assert_eq!(after.remaining_seconds, 1800);
    }

    #[test]
    fn e3b1_3_whitelist_site_allowed() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_loaded_rules_snapshot();
        let conn = open_isolated_conn();
        insert_rule(
            &conn,
            "r_block_all",
            "Blocked Group",
            0,
            true,
            "SITE_GROUP",
            "youtube.com,reddit.com",
            None,
            None,
        );
        conn.execute(
            "INSERT INTO whitelist_groups (group_id, display_name, items, created_at_utc)
             VALUES ('wl1', 'Estudos', 'youtube.com', 1000)",
            [],
        )
        .unwrap();

        let snap = snapshot_from_conn(&conn);
        let _absent = db::DbAbsentGuard::new();
        let now = local_timestamp(2026, 6, 8, 12, 0, 0);

        let allowed = evaluate_from_snapshot(&snap, "https://www.youtube.com/watch?v=edu", now);
        assert!(!allowed.is_blocked);
        assert!(allowed.is_whitelisted);

        let blocked = evaluate_from_snapshot(&snap, "https://reddit.com", now);
        assert!(blocked.is_blocked);
        assert!(!blocked.is_whitelisted);
    }

    #[test]
    fn e3b1_4_schedule_window_22_02_at_23_and_10() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_loaded_rules_snapshot();
        let conn = open_isolated_conn();
        let sched = r#"{"days":[1,2,3,4,5,6,7],"time_window_enabled":true,"time_window_start":"22:00","time_window_end":"02:00","time_window_mode":"BLOCK_INSIDE"}"#;
        insert_rule(
            &conn,
            "r_win",
            "Noite",
            3600,
            false,
            "SITE",
            "twitch.tv",
            None,
            Some(sched),
        );

        let snap = snapshot_from_conn(&conn);
        let _absent = db::DbAbsentGuard::new();
        let at_23 = local_timestamp(2026, 6, 8, 23, 0, 0);
        let at_10 = local_timestamp(2026, 6, 8, 10, 0, 0);

        let dec_23 = evaluate_from_snapshot(&snap, "twitch.tv", at_23);
        assert!(dec_23.is_blocked, "22-02 BLOCK_INSIDE must block at 23:00");
        assert_eq!(dec_23.reason, "window");

        let dec_10 = evaluate_from_snapshot(&snap, "twitch.tv", at_10);
        assert!(!dec_10.is_blocked, "22-02 BLOCK_INSIDE must allow at 10:00");
    }

    #[test]
    fn e3b1_4b_emergency_token_refused_in_degraded_mode() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_loaded_rules_snapshot();
        let conn = open_isolated_conn();
        insert_rule(&conn, "r_yt", "YT", 3600, false, "SITE", "youtube.com", None, None);
        let json = snapshot_from_conn(&conn).to_json().unwrap();

        let _absent = db::DbAbsentGuard::new();
        load_rules_snapshot_json(&json).unwrap();
        let res = engine::use_emergency_token("r_yt");
        assert!(!res.success, "emergency token must be refused in degraded mode");
    }

    #[test]
    fn e3b1_5_no_panic_when_db_conn_absent() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_loaded_rules_snapshot();
        let conn = open_isolated_conn();
        insert_rule(&conn, "r_yt", "YT", 3600, false, "SITE", "youtube.com", None, None);
        set_cfg(&conn, "anti_cheat_mode", "CHALLENGE");
        let snap_json = snapshot_from_conn(&conn).to_json().unwrap();

        let _absent = db::DbAbsentGuard::new();

        // 1. Without snapshot: empty/safe state, zero panics
        let tick_empty = std::panic::catch_unwind(|| engine::tick_auto());
        assert!(tick_empty.is_ok(), "tick_auto without DB_CONN must not panic");

        let sites_empty = std::panic::catch_unwind(|| engine::get_all_site_rules_status());
        assert!(sites_empty.is_ok(), "get_all_site_rules_status without DB_CONN must not panic");
        assert!(sites_empty.unwrap().is_empty());

        let ac_empty = std::panic::catch_unwind(|| engine::get_anti_cheat_state());
        assert!(ac_empty.is_ok(), "get_anti_cheat_state without DB_CONN must not panic");
        assert!(!ac_empty.unwrap().is_active);

        // 2. With snapshot loaded: uses snapshot without panic
        load_rules_snapshot_json(&snap_json).unwrap();
        let sites_snap = std::panic::catch_unwind(|| engine::get_all_site_rules_status())
            .expect("get_all_site_rules_status with snapshot must not panic");
        assert_eq!(sites_snap.len(), 1);
        assert_eq!(sites_snap[0].entity_id, "r_yt");
        assert_eq!(sites_snap[0].daily_quota_seconds, 1800);
        assert_eq!(sites_snap[0].emergency_tokens_remaining, 0);

        let ac_snap = std::panic::catch_unwind(|| engine::get_anti_cheat_state())
            .expect("get_anti_cheat_state with snapshot must not panic");
        assert!(ac_snap.is_active);
        assert_eq!(ac_snap.mode, "CHALLENGE");

        let tick_snap = std::panic::catch_unwind(|| engine::tick_auto());
        assert!(tick_snap.is_ok(), "tick_auto with snapshot must not panic");
        clear_loaded_rules_snapshot();
    }

    #[test]
    fn e3b1_6_invalid_old_missing_version_json_rejected_clearly() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_loaded_rules_snapshot();

        assert!(load_rules_snapshot_json("").is_err());
        assert!(load_rules_snapshot_json("{corrupted").is_err());
        // Missing version
        assert!(load_rules_snapshot_json(r#"{"taken_at_utc":1000,"rules":[]}"#).is_err());
        // Old/unsupported version
        assert!(load_rules_snapshot_json(r#"{"version":0,"taken_at_utc":1000,"rules":[]}"#).is_err());
        assert!(load_rules_snapshot_json(r#"{"version":99,"taken_at_utc":1000,"rules":[]}"#).is_err());
        assert!(loaded_rules_snapshot().is_none());
    }

    #[test]
    fn e3b1_7_json_roundtrip_equal() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_loaded_rules_snapshot();
        let conn = open_isolated_conn();
        insert_rule(
            &conn,
            "r1",
            "Redes",
            1800,
            false,
            "GROUP",
            r#"{"apps":[{"name":"Discord","exec":"discord"}],"sites":["reddit.com"]}"#,
            Some(3600),
            Some(r#"{"days":[1,2,3],"time_window_enabled":true}"#),
        );
        conn.execute(
            "INSERT INTO whitelist_groups (group_id, display_name, items, created_at_utc)
             VALUES ('wl1', 'Work', 'docs.rs', 1234)",
            [],
        )
        .unwrap();
        set_cfg(&conn, "app_mode", "PARENTAL");
        set_cfg(&conn, "anti_cheat_mode", "CHALLENGE");

        let original = snapshot_from_conn(&conn);
        let json = original.to_json().expect("serialize snapshot");
        let parsed = RulesSnapshot::from_json(&json).expect("deserialize snapshot");
        assert_eq!(parsed, original);
    }

    #[cfg(target_os = "linux")]
    struct E3b2TestEnv {
        dir: std::path::PathBuf,
        prev_vault: Option<std::ffi::OsString>,
    }

    #[cfg(target_os = "linux")]
    impl E3b2TestEnv {
        fn new(label: &str) -> Self {
            clear_loaded_rules_snapshot();
            crate::reset_db_corrupt_tamper_logged();
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "chronos_{label}_{}_{}",
                std::process::id(),
                nanos
            ));
            std::fs::create_dir_all(&dir).expect("create temp test dir");
            let prev_vault = std::env::var_os("CHRONOS_VAULT_DIR");
            let vault_dir = dir.join("vault");
            unsafe { std::env::set_var("CHRONOS_VAULT_DIR", &vault_dir) };
            Self { dir, prev_vault }
        }

        fn db_path(&self) -> std::path::PathBuf {
            let name = if crate::profile::is_dev() {
                "chronos-dev.db"
            } else {
                "chronos.db"
            };
            self.dir.join(name)
        }

        fn write_vault_state(&self, state: &crate::vault::VaultState) {
            let user = crate::vault::current_user();
            let path = crate::vault::state_path(&user);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, serde_json::to_vec_pretty(state).unwrap()).unwrap();
        }
    }

    #[cfg(target_os = "linux")]
    impl Drop for E3b2TestEnv {
        fn drop(&mut self) {
            clear_loaded_rules_snapshot();
            crate::reset_db_corrupt_tamper_logged();
            match &self.prev_vault {
                Some(v) => unsafe { std::env::set_var("CHRONOS_VAULT_DIR", v) },
                None => unsafe { std::env::remove_var("CHRONOS_VAULT_DIR") },
            }
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn e3b2_1_rules_snapshot_from_vault_matches_db_snapshot_decisions() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_loaded_rules_snapshot();
        let conn = open_isolated_conn();
        let sched = r#"{"days":[1,2,3,4,5,6,7],"time_window_enabled":true,"time_window_start":"22:00","time_window_end":"02:00","time_window_mode":"BLOCK_INSIDE"}"#;
        insert_rule(
            &conn,
            "r_total",
            "Blocked Group",
            0,
            true,
            "SITE_GROUP",
            "reddit.com,vimeo.com",
            None,
            None,
        );
        insert_rule(&conn, "r_quota", "YT", 3600, false, "SITE", "youtube.com", None, None);
        insert_rule(
            &conn,
            "r_sched",
            "Noite",
            3600,
            false,
            "SITE",
            "twitch.tv",
            None,
            Some(sched),
        );
        conn.execute(
            "INSERT INTO whitelist_groups (group_id, display_name, items, created_at_utc)
             VALUES ('wl1', 'Estudos', 'vimeo.com', 1000)",
            [],
        )
        .unwrap();
        set_cfg(&conn, "anti_cheat_mode", "CHALLENGE");

        let at_23 = local_timestamp(2026, 6, 8, 23, 0, 0);
        let at_10 = local_timestamp(2026, 6, 8, 10, 0, 0);
        let db_snap = snapshot_from_conn_at(&conn, at_23);
        let vault_raw = crate::vault::read_snapshot(&conn, at_23).expect("read vault snapshot");
        let vault_snap = rules_snapshot_from_vault(&vault_raw);

        let _absent = db::DbAbsentGuard::new();
        for ts in [at_23, at_10] {
            for target in [
                "https://reddit.com",
                "https://vimeo.com/123",
                "https://youtube.com",
                "https://twitch.tv",
                "https://wikipedia.org",
            ] {
                let d_db = evaluate_from_snapshot(&db_snap, target, ts);
                let d_vault = evaluate_from_snapshot(&vault_snap, target, ts);
                assert_eq!(d_vault.is_blocked, d_db.is_blocked, "blocked mismatch for {target} at {ts}");
                assert_eq!(d_vault.is_whitelisted, d_db.is_whitelisted, "whitelist mismatch for {target} at {ts}");
                assert_eq!(d_vault.reason, d_db.reason, "reason mismatch for {target} at {ts}");
                assert_eq!(
                    d_vault.daily_quota_seconds, d_db.daily_quota_seconds,
                    "quota mismatch for {target} at {ts}"
                );
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn e3b2_2_fake_vault_and_cut_db_blocks_total_rule_and_allows_unmatched_via_status_and_api_check() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let env = E3b2TestEnv::new("e3b2_t2");
        let conn = open_isolated_conn();
        insert_rule(&conn, "r_total", "Reddit Block", 0, true, "SITE", "reddit.com", None, None);
        set_cfg(&conn, "anti_cheat_mode", "CHALLENGE");
        let snap = crate::vault::read_snapshot(&conn, 1_700_000_000).unwrap();
        env.write_vault_state(&crate::vault::VaultState {
            snapshot: snap,
            updated_at: 1_700_000_000,
            ..Default::default()
        });
        std::fs::write(env.db_path(), b"corrupt-truncated-db-bytes").unwrap();

        let _absent = db::DbAbsentGuard::new();
        assert!(!crate::api::simple::setup_database(env.dir.to_string_lossy().into_owned()));
        assert!(loaded_rules_snapshot().is_some(), "vault snapshot must be loaded");

        let statuses = engine::get_all_site_rules_status();
        let reddit = statuses.iter().find(|s| s.entity_id == "r_total").expect("r_total status");
        assert!(reddit.is_blocked, "total block rule must be blocked");

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = tokio::spawn(async move {
                loop {
                    let Ok((stream, _)) = listener.accept().await else {
                        break;
                    };
                    tokio::spawn(async move {
                        let _ = crate::local_api::handle_api_connection_on_port(stream, port).await;
                    });
                }
            });

            async fn get_check(port: u16, url: &str) -> serde_json::Value {
                let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
                let req = format!(
                    "GET /api/check?url={url} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
                );
                stream.write_all(req.as_bytes()).await.unwrap();
                let mut raw = Vec::new();
                stream.read_to_end(&mut raw).await.unwrap();
                let text = String::from_utf8_lossy(&raw);
                let body = text.split("\r\n\r\n").nth(1).unwrap_or("{}");
                serde_json::from_str(body).unwrap()
            }

            let blocked_res = get_check(port, "https%3A%2F%2Freddit.com%2F").await;
            assert_eq!(blocked_res["blocked"], true, "/api/check must block reddit.com: {blocked_res}");

            let free_res = get_check(port, "https%3A%2F%2Fwikipedia.org%2F").await;
            assert_eq!(free_res["blocked"], false, "/api/check must allow unmatched site: {free_res}");

            server.abort();
        });
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn e3b2_3_vault_quota_3600_allows_1800_then_blocks() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let env = E3b2TestEnv::new("e3b2_t3");
        let conn = open_isolated_conn();
        insert_rule(&conn, "r_yt", "YT", 3600, false, "SITE", "youtube.com", None, None);
        set_cfg(&conn, "anti_cheat_mode", "CHALLENGE");
        let snap = crate::vault::read_snapshot(&conn, 1_700_000_000).unwrap();
        env.write_vault_state(&crate::vault::VaultState {
            snapshot: snap,
            updated_at: 1_700_000_000,
            ..Default::default()
        });
        std::fs::write(env.db_path(), b"corrupt-db").unwrap();

        let _absent = db::DbAbsentGuard::new();
        assert!(!crate::api::simple::setup_database(env.dir.to_string_lossy().into_owned()));

        let now = crate::trusted_time::now_secs();
        let s0 = engine::get_all_site_rules_status();
        let yt0 = s0.iter().find(|s| s.entity_id == "r_yt").expect("r_yt status");
        assert_eq!(yt0.daily_quota_seconds, 1800);
        assert_eq!(yt0.remaining_seconds, 1800);
        assert!(!yt0.is_blocked);

        DEGRADED_USAGE.lock().record_seconds("r_yt", 1799, now);
        let s1 = engine::get_all_site_rules_status();
        let yt1 = s1.iter().find(|s| s.entity_id == "r_yt").unwrap();
        assert!(!yt1.is_blocked);
        assert_eq!(yt1.remaining_seconds, 1);

        DEGRADED_USAGE.lock().record_seconds("r_yt", 1, now);
        let s2 = engine::get_all_site_rules_status();
        let yt2 = s2.iter().find(|s| s.entity_id == "r_yt").unwrap();
        assert!(yt2.is_blocked, "must block after 1800s degraded quota is consumed");
        assert_eq!(yt2.remaining_seconds, 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn e3b2_4_missing_vault_or_corrupt_state_json_no_panic_no_block_logs() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        // Case 1: Missing vault (state.json absent)
        {
            *LAST_DEGRADED_LOAD_LOG.lock() = None;
            let env = E3b2TestEnv::new("e3b2_t4_missing");
            std::fs::write(env.db_path(), b"corrupt-db").unwrap();
            let _absent = db::DbAbsentGuard::new();
            let res = std::panic::catch_unwind(|| {
                crate::api::simple::setup_database(env.dir.to_string_lossy().into_owned())
            });
            assert_eq!(res.expect("must not panic on missing vault"), false);
            assert!(loaded_rules_snapshot().is_none());
            assert!(engine::get_all_site_rules_status().is_empty());
            assert!(!engine::evaluate_foreground("reddit.com", crate::trusted_time::now_secs()).is_blocked);
            assert!(last_degraded_load_log().is_some(), "missing vault must be logged");
        }

        // Case 2: Corrupted state.json
        {
            *LAST_DEGRADED_LOAD_LOG.lock() = None;
            let env = E3b2TestEnv::new("e3b2_t4_corrupt");
            let user = crate::vault::current_user();
            let state_file = crate::vault::state_path(&user);
            std::fs::create_dir_all(state_file.parent().unwrap()).unwrap();
            std::fs::write(&state_file, b"{corrupt json").unwrap();
            std::fs::write(env.db_path(), b"corrupt-db").unwrap();

            let _absent = db::DbAbsentGuard::new();
            let res = std::panic::catch_unwind(|| {
                crate::api::simple::setup_database(env.dir.to_string_lossy().into_owned())
            });
            assert_eq!(res.expect("must not panic on corrupt state.json"), false);
            assert!(loaded_rules_snapshot().is_none());
            assert!(engine::get_all_site_rules_status().is_empty());
            assert!(!engine::evaluate_foreground("reddit.com", crate::trusted_time::now_secs()).is_blocked);
            assert!(last_degraded_load_log().is_some(), "corrupt state.json must be logged");

            let log_path = crate::vault::tamper_log_path(&user);
            let events = crate::vault::read_tamper_events_from(&log_path, 10);
            assert!(
                events.iter().any(|e| e.kind == "db_corrupt"),
                "corrupt state.json + corrupt DB must log db_corrupt, got {events:?}"
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn e3b2_5_restore_discards_snapshot_and_returns_to_db() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let env = E3b2TestEnv::new("e3b2_t5");
        let db_file = env.db_path();
        db::init_db(&db_file.to_string_lossy()).expect("init good db");
        {
            let conn = db::get_conn().lock();
            insert_rule(&conn, "r_yt", "YT", 3600, false, "SITE", "youtube.com", None, None);
            set_cfg(&conn, "anti_cheat_mode", "CHALLENGE");
            let snap = crate::vault::read_snapshot(&conn, 1_700_000_000).unwrap();
            env.write_vault_state(&crate::vault::VaultState {
                snapshot: snap,
                updated_at: 1_700_000_000,
                ..Default::default()
            });
            let (bak, _) = db::backup_paths_for(&db_file);
            conn.execute("VACUUM INTO ?1", [&bak.to_string_lossy().into_owned()])
                .expect("create .bak");
        }

        // Corrupt the DB on disk and simulate app opening without DB_CONN
        std::fs::write(&db_file, b"corrupt-db-cut").unwrap();
        let mut absent = Some(db::DbAbsentGuard::new());
        assert!(!crate::api::simple::setup_database(env.dir.to_string_lossy().into_owned()));
        assert!(loaded_rules_snapshot().is_some());
        assert_eq!(engine::get_all_site_rules_status()[0].daily_quota_seconds, 1800);

        let now = crate::trusted_time::now_secs();
        DEGRADED_USAGE.lock().record_seconds("r_yt", 500, now);
        assert_eq!(read_degraded_consumed("r_yt", now), 500);

        // Restore DB -> snapshot & degraded counter discarded, engine reads DB again
        drop(absent.take());
        db::restore_database_from_backup_at(&db_file).expect("restore from backup");
        assert!(loaded_rules_snapshot().is_none(), "snapshot must be discarded after restore");
        assert_eq!(read_degraded_consumed("r_yt", now), 0, "degraded usage must be cleared after restore");

        let restored = engine::get_all_site_rules_status();
        let yt = restored.iter().find(|s| s.entity_id == "r_yt").unwrap();
        assert_eq!(yt.daily_quota_seconds, 3600, "engine must read full quota from restored DB");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn e3b2_7_no_ab_none_loads_no_snapshot() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let env = E3b2TestEnv::new("e3b2_t7");
        let conn = open_isolated_conn();
        insert_rule(&conn, "r_total", "Reddit", 0, true, "SITE", "reddit.com", None, None);
        set_cfg(&conn, "anti_cheat_mode", "OFF");
        set_cfg(&conn, "app_mode", "SELF_CONTROL");
        let snap = crate::vault::read_snapshot(&conn, 1_700_000_000).unwrap();
        env.write_vault_state(&crate::vault::VaultState {
            snapshot: snap,
            updated_at: 1_700_000_000,
            ..Default::default()
        });
        std::fs::write(env.db_path(), b"corrupt-db").unwrap();

        let _absent = db::DbAbsentGuard::new();
        assert_eq!(crate::protection_state_outside_db(), "none");
        assert!(!crate::api::simple::setup_database(env.dir.to_string_lossy().into_owned()));
        assert!(loaded_rules_snapshot().is_none(), "protection=none must not load snapshot");
        assert!(engine::get_all_site_rules_status().is_empty());
    }
}
