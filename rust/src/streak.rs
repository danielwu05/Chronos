//! Streak calculation: consecutive days within quota.
//!
//! A day counts towards the streak if NO active rule burst its quota on that day.
//! Inactive days and holidays do not break the streak. Days with no usage count.

use std::collections::{BTreeMap, HashMap};

use crate::api::history::StreakDto;
use crate::db;
use crate::holidays;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleQuota {
    pub entity_id: String,
    pub daily_quota_seconds: i64,
    pub weekend_quota_seconds: Option<i64>,
    /// Active ISO weekdays (1 = Monday .. 7 = Sunday).
    /// If None or empty, active all 7 days.
    pub active_days: Option<Vec<u8>>,
    pub is_blocked_completely: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayUsage {
    /// Civil date (year, month 1..=12, day 1..=31).
    pub date: (i32, u32, u32),
    /// Whether this day is a holiday.
    pub is_holiday: bool,
    /// Consumption per rule: entity_id -> consumed_seconds.
    pub rule_consumption: BTreeMap<String, i64>,
}

/// Parses active days from a rule's `schedule_json` if configured.
pub fn parse_active_days(schedule_json: Option<&str>) -> Option<Vec<u8>> {
    let s = schedule_json?.trim();
    if s.is_empty() {
        return None;
    }
    let parsed: serde_json::Value = serde_json::from_str(s).ok()?;
    let days_arr = parsed.get("days")?.as_array()?;
    if days_arr.is_empty() {
        return None;
    }
    let days: Vec<u8> = days_arr
        .iter()
        .filter_map(|v| v.as_i64().map(|n| n as u8))
        .collect();
    if days.is_empty() {
        None
    } else {
        Some(days)
    }
}

/// Pure function: calculates (current_streak, best_streak) over a chronological series of days.
///
/// Rules:
/// - If `rules` is empty or `days` is empty, returns (0, 0).
/// - A day counts if NO active rule burst its quota on that day.
/// - If a day is a holiday, rules cannot burst on that day ("feriado não quebra a sequência"); the day counts.
/// - If a rule is inactive on a day (e.g. outside its `active_days`), it cannot burst on that day ("dia inativo da regra não quebra a sequência").
/// - A day with no usage counts as long as no rule burst ("dia sem uso conta").
/// - When a day fails (a rule burst its quota), current streak resets to 0.
pub fn calculate_streak(rules: &[RuleQuota], days: &[DayUsage]) -> (u32, u32) {
    if rules.is_empty() || days.is_empty() {
        return (0, 0);
    }

    let mut current_streak: u32 = 0;
    let mut best_streak: u32 = 0;

    for day in days {
        let is_holiday = day.is_holiday;
        let days_count = holidays::to_days(day.date.0, day.date.1, day.date.2);
        // ISO day of week: 1 = Monday .. 7 = Sunday (1970-01-01 was Thursday = 4)
        let iso_dow = (((days_count + 3) % 7 + 7) % 7 + 1) as u8;
        let is_weekend = iso_dow == 6 || iso_dow == 7;

        let mut day_failed = false;

        if !is_holiday {
            for rule in rules {
                let is_active = match &rule.active_days {
                    Some(active_list) if !active_list.is_empty() => active_list.contains(&iso_dow),
                    _ => true,
                };

                if !is_active {
                    continue;
                }

                let effective_quota = if rule.is_blocked_completely {
                    0
                } else if is_weekend && rule.weekend_quota_seconds.unwrap_or(0) > 0 {
                    rule.weekend_quota_seconds.unwrap()
                } else {
                    rule.daily_quota_seconds
                };

                let consumed = day.rule_consumption.get(&rule.entity_id).copied().unwrap_or(0);

                if consumed > effective_quota {
                    day_failed = true;
                    break;
                }
            }
        }

        if day_failed {
            current_streak = 0;
        } else {
            current_streak += 1;
            if current_streak > best_streak {
                best_streak = current_streak;
            }
        }
    }

    (current_streak, best_streak)
}

/// Reads rules and usage from the database, executes the streak calculation,
/// updates `streak_best` in `app_config` if a new record is reached, and returns `StreakDto`.
pub fn get_streak() -> StreakDto {
    let conn_mutex = match db::try_get_conn() {
        Some(m) => m,
        None => return StreakDto { current: 0, best: 0 },
    };

    // Read config BEFORE taking the DB lock: get_config locks the same non-reentrant mutex
    // (doing it inside the block deadlocked the whole database).
    let persisted_best: u32 = db::get_config("streak_best")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);

    let (rules_data, min_day_str, usage_rows) = {
        let conn = conn_mutex.lock();

        let mut stmt = match conn.prepare(
            "SELECT entity_id, daily_quota_seconds, weekend_quota_seconds, schedule_json, is_blocked_completely
             FROM rules",
        ) {
            Ok(s) => s,
            Err(_) => return StreakDto { current: 0, best: 0 },
        };

        let rules_rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, Option<i64>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, i32>(4)? == 1,
            ))
        });

        let rules_data = match rules_rows {
            Ok(mapped) => mapped.filter_map(Result::ok).collect::<Vec<_>>(),
            Err(_) => return StreakDto { current: 0, best: 0 },
        };

        if rules_data.is_empty() {
            return StreakDto {
                current: 0,
                best: persisted_best,
            };
        }

        let min_day_str: Option<String> = conn
            .query_row(
                "SELECT date(MIN(started_at_utc), 'unixepoch', 'localtime') FROM usage_intervals",
                [],
                |r| r.get(0),
            )
            .ok()
            .flatten();

        let mut usage_stmt = match conn.prepare(
            "SELECT
                date(started_at_utc, 'unixepoch', 'localtime') AS day_str,
                entity_id,
                SUM(ended_at_utc - started_at_utc) AS total_seconds
             FROM usage_intervals
             GROUP BY day_str, entity_id",
        ) {
            Ok(s) => s,
            Err(_) => return StreakDto { current: 0, best: 0 },
        };

        let usage_rows: Vec<(String, String, i64)> = match usage_stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        }) {
            Ok(mapped) => mapped.filter_map(Result::ok).collect(),
            Err(_) => Vec::new(),
        };

        (rules_data, min_day_str, usage_rows)
    };

    let rules: Vec<RuleQuota> = rules_data
        .into_iter()
        .map(|(entity_id, daily, weekend, sched, blocked)| {
            let active_days = parse_active_days(sched.as_deref());
            RuleQuota {
                entity_id,
                daily_quota_seconds: daily,
                weekend_quota_seconds: weekend,
                active_days,
                is_blocked_completely: blocked,
            }
        })
        .collect();

    let today = holidays::today_local();
    let today_days = holidays::to_days(today.0, today.1, today.2);

    let start_days = min_day_str
        .and_then(|s| holidays::parse_ymd(&s))
        .map(|ymd| holidays::to_days(ymd.0, ymd.1, ymd.2))
        .unwrap_or(today_days)
        .min(today_days);

    let mut usage_by_day: HashMap<String, BTreeMap<String, i64>> = HashMap::new();
    for (day_str, entity_id, total_seconds) in usage_rows {
        usage_by_day
            .entry(day_str)
            .or_default()
            .insert(entity_id, total_seconds);
    }

    let mut days = Vec::with_capacity((today_days - start_days + 1) as usize);
    for d in start_days..=today_days {
        let ymd = holidays::from_days(d);
        let day_str = holidays::format_ymd(ymd);
        let is_holiday = holidays::holiday_name(ymd).is_some();
        let consumption = usage_by_day.remove(&day_str).unwrap_or_default();
        days.push(DayUsage {
            date: ymd,
            is_holiday,
            rule_consumption: consumption,
        });
    }

    let (current, calculated_best) = calculate_streak(&rules, &days);

    let best = persisted_best.max(calculated_best).max(current);

    if best > persisted_best {
        let _ = db::set_config("streak_best", &best.to_string());
    }

    StreakDto { current, best }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_rule(id: &str, daily_quota: i64) -> RuleQuota {
        RuleQuota {
            entity_id: id.to_string(),
            daily_quota_seconds: daily_quota,
            weekend_quota_seconds: None,
            active_days: None,
            is_blocked_completely: false,
        }
    }

    fn make_day(y: i32, m: u32, d: u32, is_holiday: bool, usage: &[(&str, i64)]) -> DayUsage {
        let mut map = BTreeMap::new();
        for (id, sec) in usage {
            map.insert(id.to_string(), *sec);
        }
        DayUsage {
            date: (y, m, d),
            is_holiday,
            rule_consumption: map,
        }
    }

    #[test]
    fn test_streak_continuous_sequence() {
        // 3 consecutive days within quota -> current: 3, best: 3
        let rules = vec![make_rule("r1", 3600)];
        let days = vec![
            make_day(2026, 11, 1, false, &[("r1", 1000)]),
            make_day(2026, 11, 2, false, &[("r1", 2000)]),
            make_day(2026, 11, 3, false, &[("r1", 3500)]),
        ];

        let (current, best) = calculate_streak(&rules, &days);
        assert_eq!(current, 3);
        assert_eq!(best, 3);
    }

    #[test]
    fn test_streak_break_resets_current() {
        // Day 1: ok (streak 1)
        // Day 2: exceeded (streak resets to 0)
        // Day 3: ok (streak 1)
        // Final: current: 1, best: 1
        let rules = vec![make_rule("r1", 3600)];
        let days = vec![
            make_day(2026, 11, 1, false, &[("r1", 1000)]),
            make_day(2026, 11, 2, false, &[("r1", 5000)]),
            make_day(2026, 11, 3, false, &[("r1", 500)]),
        ];

        let (current, best) = calculate_streak(&rules, &days);
        assert_eq!(current, 1);
        assert_eq!(best, 1);
    }

    #[test]
    fn test_streak_holiday_does_not_break() {
        // Day 1: ok (streak 1)
        // Day 2: holiday with high consumption exceeding quota (holiday does not break!) -> counts (streak 2)
        // Day 3: ok (streak 3)
        // Final: current: 3, best: 3
        let rules = vec![make_rule("r1", 3600)];
        let days = vec![
            make_day(2026, 11, 1, false, &[("r1", 1000)]),
            make_day(2026, 11, 2, true, &[("r1", 99999)]),
            make_day(2026, 11, 3, false, &[("r1", 2000)]),
        ];

        let (current, best) = calculate_streak(&rules, &days);
        assert_eq!(current, 3);
        assert_eq!(best, 3);
    }

    #[test]
    fn test_streak_day_without_usage_counts() {
        // Day 1: ok (streak 1)
        // Day 2: 0 usage -> counts! (streak 2)
        // Day 3: ok (streak 3)
        // Final: current: 3, best: 3
        let rules = vec![make_rule("r1", 3600)];
        let days = vec![
            make_day(2026, 11, 1, false, &[("r1", 1000)]),
            make_day(2026, 11, 2, false, &[]),
            make_day(2026, 11, 3, false, &[("r1", 1500)]),
        ];

        let (current, best) = calculate_streak(&rules, &days);
        assert_eq!(current, 3);
        assert_eq!(best, 3);
    }

    #[test]
    fn test_streak_inactive_day_does_not_break() {
        // 2026-11-06 is Friday (ISO dow 5)
        // 2026-11-07 is Saturday (ISO dow 6)
        // 2026-11-08 is Sunday (ISO dow 7)
        // Rule r1 is only active Monday-Friday (days: [1,2,3,4,5])
        // On Saturday, r1 usage is 9999 (above quota), but it is inactive -> does not break!
        let mut r1 = make_rule("r1", 1800);
        r1.active_days = Some(vec![1, 2, 3, 4, 5]);

        let rules = vec![r1];
        let days = vec![
            make_day(2026, 11, 6, false, &[("r1", 1000)]),
            make_day(2026, 11, 7, false, &[("r1", 9999)]),
            make_day(2026, 11, 8, false, &[("r1", 0)]),
        ];

        let (current, best) = calculate_streak(&rules, &days);
        assert_eq!(current, 3);
        assert_eq!(best, 3);
    }

    fn init_temp_db(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let db_file = std::env::temp_dir().join(format!("chronos_streak_{tag}_{nanos}.db"));
        let _ = std::fs::remove_file(&db_file);
        db::init_db(db_file.to_str().unwrap()).unwrap();
        db_file
    }

    #[test]
    fn test_streak_db_integration_and_persistence() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _db = init_temp_db("db_test");

        crate::engine::save_rule(
            "rule_streak",
            "App Streak",
            3600,
            "SELF_CONTROL",
            "APP",
            "app_streak",
            None,
            None,
        )
        .unwrap();

        let streak1 = get_streak();
        // Today has 0 usage, so streak is 1, best is 1
        assert_eq!(streak1.current, 1);
        assert_eq!(streak1.best, 1);

        // Verify streak_best persisted in app_config
        assert_eq!(db::get_config("streak_best"), Some("1".to_string()));

        // Simulate an older higher best in app_config
        db::set_config("streak_best", "10").unwrap();
        let streak2 = get_streak();
        assert_eq!(streak2.current, 1);
        assert_eq!(streak2.best, 10);
    }
}
