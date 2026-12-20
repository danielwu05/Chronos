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
    /// Local civil date `(year, month, day)` when the rule was created.
    /// `None` means a legacy rule (`created_at_utc == 0`), applied to all days.
    pub created_date: Option<(i32, u32, u32)>,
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
                if let Some(created) = rule.created_date {
                    if day.date < created {
                        continue;
                    }
                }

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

    // Warm locked_tz cache before taking DB_CONN lock so SQLite UDFs don't fall back on cold cache.
    let _ = crate::locked_tz::locked_tz();

    let (rules_data, min_day_str, usage_rows, today_str) = {
        let conn = conn_mutex.lock();

        let mut stmt = match conn.prepare(
            "SELECT entity_id, daily_quota_seconds, weekend_quota_seconds, schedule_json, is_blocked_completely,
                    CASE WHEN COALESCE(created_at_utc, 0) > 0
                         THEN chronos_localdate(created_at_utc)
                         ELSE NULL
                    END AS created_day_str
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
                row.get::<_, Option<String>>(5)?,
            ))
        });

        let rules_data = match rules_rows {
            Ok(mapped) => mapped
                .filter_map(Result::ok)
                .filter(|(eid, ..)| crate::sync::merge::is_rule_active_on_local_device(&conn, eid))
                .collect::<Vec<_>>(),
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
                "SELECT chronos_localdate(MIN(started_at_utc)) FROM usage_intervals",
                [],
                |r| r.get(0),
            )
            .ok()
            .flatten();

        let (_, today_end, today_str) =
            db::local_day_bounds_and_date(&conn, crate::trusted_time::now_secs());
        let mut usage_stmt = match conn.prepare(
            "SELECT
                chronos_localdate(started_at_utc) AS day_str,
                entity_id,
                SUM(ended_at_utc - started_at_utc) AS total_seconds
             FROM usage_intervals
             WHERE started_at_utc < ?1
             GROUP BY day_str, entity_id",
        ) {
            Ok(s) => s,
            Err(_) => return StreakDto { current: 0, best: 0 },
        };

        let usage_rows: Vec<(String, String, i64)> = match usage_stmt.query_map([today_end], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        }) {
            Ok(mapped) => mapped.filter_map(Result::ok).collect(),
            Err(_) => Vec::new(),
        };

        (rules_data, min_day_str, usage_rows, today_str)
    };

    let rules: Vec<RuleQuota> = rules_data
        .into_iter()
        .map(|(entity_id, daily, weekend, sched, blocked, created_day_str)| {
            let active_days = parse_active_days(sched.as_deref());
            let created_date = created_day_str.as_deref().and_then(holidays::parse_ymd);
            RuleQuota {
                entity_id,
                daily_quota_seconds: daily,
                weekend_quota_seconds: weekend,
                active_days,
                is_blocked_completely: blocked,
                created_date,
            }
        })
        .collect();

    let today = holidays::parse_ymd(&today_str).unwrap_or_else(holidays::today_local);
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
            created_date: None,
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

    #[test]
    fn test_streak_new_rule_does_not_fail_past_days() {
        let legacy = make_rule("old_rule", 3600);
        let mut new_rule = make_rule("calc", 60);
        new_rule.is_blocked_completely = true;
        new_rule.created_date = Some((2026, 11, 26));

        let rules = vec![legacy, new_rule];
        let days = vec![
            make_day(2026, 11, 24, false, &[("old_rule", 1000), ("calc", 1800)]),
            make_day(2026, 11, 25, false, &[("old_rule", 1200)]),
            make_day(2026, 11, 26, false, &[("old_rule", 500)]),
        ];

        let (current, best) = calculate_streak(&rules, &days);
        assert_eq!(current, 3);
        assert_eq!(best, 3);

        // If the blocked rule were a legacy rule (created_date = None), Day 1 would fail -> streak 2.
        let mut legacy_calc = make_rule("calc", 60);
        legacy_calc.is_blocked_completely = true;
        let (current_legacy, _) = calculate_streak(&[make_rule("old_rule", 3600), legacy_calc], &days);
        assert_eq!(current_legacy, 2);
    }

    struct EnvClockGuard {
        prev_tz: Option<std::ffi::OsString>,
    }

    impl EnvClockGuard {
        #[cfg(unix)]
        fn set_brt_and_time(target_utc_secs: i64) -> Self {
            extern "C" {
                fn tzset();
            }
            let prev_tz = std::env::var_os("TZ");
            std::env::set_var("TZ", "BRT3");
            unsafe {
                tzset();
            }
            let sys = crate::trusted_time::system_now_secs();
            crate::trusted_time::set_runtime_offset(target_utc_secs - sys);
            Self { prev_tz }
        }

        #[cfg(not(unix))]
        fn set_time_only(target_utc_secs: i64) -> Self {
            let prev_tz = std::env::var_os("TZ");
            let sys = crate::trusted_time::system_now_secs();
            crate::trusted_time::set_runtime_offset(target_utc_secs - sys);
            Self { prev_tz }
        }

        fn move_time(target_utc_secs: i64) {
            let sys = crate::trusted_time::system_now_secs();
            crate::trusted_time::set_runtime_offset(target_utc_secs - sys);
        }
    }

    impl Drop for EnvClockGuard {
        fn drop(&mut self) {
            crate::trusted_time::clear_runtime_offset();
            match &self.prev_tz {
                Some(v) => std::env::set_var("TZ", v),
                None => std::env::remove_var("TZ"),
            }
            #[cfg(unix)]
            unsafe {
                extern "C" {
                    fn tzset();
                }
                tzset();
            }
        }
    }

    fn brt_ts(y: i32, m: u32, d: u32, hour: i64, min: i64) -> i64 {
        // -03:00 -> UTC = local + 3 hours
        holidays::to_days(y, m, d) * 86400 + (hour + 3) * 3600 + min * 60
    }

    #[test]
    fn test_streak_rule_created_today_with_prior_usage_keeps_streak() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("new_rule_prior_usage");

        #[cfg(unix)]
        let _guard = EnvClockGuard::set_brt_and_time(brt_ts(2026, 11, 26, 14, 0));
        #[cfg(not(unix))]
        let _guard = EnvClockGuard::set_time_only(holidays::to_days(2026, 11, 26) * 86400 + 17 * 3600);

        // Existing rule created on Day 1 (2026-11-24).
        let day1_ts = holidays::to_days(2026, 11, 24) * 86400 + 15 * 3600;
        let day2_ts = holidays::to_days(2026, 11, 25) * 86400 + 15 * 3600;
        {
            let conn = db::get_conn().lock();
            conn.execute(
                "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, target_type, pattern, updated_at_utc, created_at_utc)
                 VALUES ('yt', 'YouTube', 3600, 'SELF_CONTROL', 'SITE', 'youtube.com', ?1, ?1)",
                [day1_ts],
            )
            .unwrap();
            // Simulate historical usage for 'calc' recorded before a rule for 'calc' existed.
            conn.execute("PRAGMA foreign_keys = OFF", []).unwrap();
            conn.execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc)
                 VALUES ('i1', 'yt', 'dev', ?1, ?2), ('i2', 'yt', 'dev', ?3, ?4), ('i3', 'calc', 'dev', ?1, ?5)",
                rusqlite::params![day1_ts, day1_ts + 600, day2_ts, day2_ts + 600, day1_ts + 1800],
            )
            .unwrap();
            conn.execute("PRAGMA foreign_keys = ON", []).unwrap();
        }

        // Before creating the new rule: 3-day streak (Nov 24, 25, 26).
        assert_eq!(get_streak().current, 3);

        // Creating a blocked rule today for an app with usage on Day 1 must NOT drop the streak.
        crate::engine::save_rule(
            "calc",
            "Calculator",
            0,
            "SELF_CONTROL",
            "APP",
            "calculator",
            None,
            None,
        )
        .unwrap();
        crate::engine::toggle_entity_block("calc", true).unwrap();

        assert_eq!(get_streak().current, 3);
        assert_eq!(get_streak().best, 3);

        let _ = std::fs::remove_file(db_file);
    }

    #[cfg(unix)]
    #[test]
    fn test_streak_midnight_boundary_minus_03_and_same_day_stability() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("midnight_brt");

        // Morning of 2026-11-26 in -03:00 (10:00 BRT = 13:00 UTC)
        let _guard = EnvClockGuard::set_brt_and_time(brt_ts(2026, 11, 26, 10, 0));

        let day1_ts = brt_ts(2026, 11, 24, 15, 0);
        let day2_ts = brt_ts(2026, 11, 25, 22, 30); // 2026-11-26 01:30 UTC, still Nov 25 in -03:00!
        {
            let conn = db::get_conn().lock();
            conn.execute(
                "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, target_type, pattern, updated_at_utc, created_at_utc)
                 VALUES ('yt', 'YouTube', 3600, 'SELF_CONTROL', 'SITE', 'youtube.com', ?1, 0)",
                [day1_ts],
            )
            .unwrap();
            // Explicitly verify legacy rule (created_at_utc = 0) applies to all history.
            conn.execute("UPDATE rules SET created_at_utc = 0 WHERE entity_id = 'yt'", [])
                .unwrap();
            conn.execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc)
                 VALUES ('u1', 'yt', 'dev', ?1, ?2), ('u2', 'yt', 'dev', ?3, ?4)",
                rusqlite::params![day1_ts, day1_ts + 500, day2_ts, day2_ts + 500],
            )
            .unwrap();
        }

        // Same day 10:00 -03:00 -> Nov 24, 25, 26 = 3 days.
        assert_eq!(holidays::today_local(), (2026, 11, 26));
        assert_eq!(get_streak().current, 3);

        // Same local day at 21:15 -03:00 == 2026-11-27 00:15 UTC (already next day in UTC!).
        EnvClockGuard::move_time(brt_ts(2026, 11, 26, 21, 15));
        assert_eq!(holidays::today_local(), (2026, 11, 26));
        assert_eq!(get_streak().current, 3);

        // Same local day at 23:55 -03:00 == 2026-11-27 02:55 UTC.
        EnvClockGuard::move_time(brt_ts(2026, 11, 26, 23, 55));
        assert_eq!(holidays::today_local(), (2026, 11, 26));
        assert_eq!(get_streak().current, 3);

        // Adding a new rule at 23:55 -03:00 (already Nov 27 UTC) must keep streak = 3.
        crate::engine::save_rule(
            "late_app",
            "Late App",
            600,
            "SELF_CONTROL",
            "APP",
            "late_app",
            None,
            None,
        )
        .unwrap();
        assert_eq!(get_streak().current, 3);

        // After local midnight: 2026-11-27 00:05 -03:00 == 2026-11-27 03:05 UTC -> 4 days!
        EnvClockGuard::move_time(brt_ts(2026, 11, 27, 0, 5));
        assert_eq!(holidays::today_local(), (2026, 11, 27));
        assert_eq!(get_streak().current, 4);

        let _ = std::fs::remove_file(db_file);
    }

    #[cfg(unix)]
    #[test]
    fn test_streak_ignores_future_day_intervals() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("future_day_streak");

        let _guard = EnvClockGuard::set_brt_and_time(brt_ts(2026, 11, 26, 12, 0));
        let day_d = brt_ts(2026, 11, 26, 10, 0);
        let day_next_midnight = brt_ts(2026, 11, 27, 0, 0);
        let day_d2 = brt_ts(2026, 11, 28, 12, 0);

        {
            let conn = db::get_conn().lock();
            conn.execute(
                "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, target_type, pattern, updated_at_utc, created_at_utc)
                 VALUES ('yt', 'YouTube', 600, 'SELF_CONTROL', 'SITE', 'youtube.com', ?1, ?1)",
                [day_d],
            )
            .unwrap();
            // Uso dentro da cota em D, estouro em D+1 00:00:00 e D+2 -> não deve quebrar nem contar dia futuro.
            conn.execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc)
                 VALUES ('u_d', 'yt', 'dev', ?1, ?2),
                        ('u_next', 'yt', 'dev', ?3, ?4),
                        ('u_d2', 'yt', 'dev', ?5, ?6)",
                rusqlite::params![day_d, day_d + 100, day_next_midnight, day_next_midnight + 1200, day_d2, day_d2 + 1200],
            )
            .unwrap();
        }

        let s = get_streak();
        assert_eq!(s.current, 1);
        assert_eq!(s.best, 1);

        let _ = std::fs::remove_file(db_file);
    }

    #[cfg(unix)]
    #[test]
    fn tz_lock_e3b1_2_streak_counts_locked_sp_day() {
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
                crate::trusted_time::clear_runtime_offset();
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
        let db_file = init_temp_db("e3b1_streak");

        db::set_config(crate::locked_tz::CONFIG_KEY, "America/Sao_Paulo").unwrap();
        crate::locked_tz::set_cache_for_test(
            jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap(),
        );

        let utc = |y: i16, m: i8, d: i8, h: i8, min: i8| {
            jiff::civil::date(y, m, d)
                .at(h, min, 0, 0)
                .to_zoned_datetime(jiff::tz::TimeZone::UTC)
                .unwrap()
                .timestamp()
                .as_second()
        };

        // Created 2026-12-05 12:00 SP = 15:00 UTC
        let created_ts = utc(2026, 12, 5, 15, 0);
        // Burst (>600s) on 2026-12-06 22:00 SP = 2026-12-07 01:00 UTC (already Dec 7 in Lisbon!)
        let burst_sp_dec6 = utc(2026, 12, 7, 1, 0);
        {
            let conn = db::get_conn().lock();
            conn.execute(
                "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, target_type, pattern, updated_at_utc, created_at_utc)
                 VALUES ('yt', 'YouTube', 600, 'SELF_CONTROL', 'SITE', 'youtube.com', ?1, ?1)",
                [created_ts],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc)
                 VALUES ('u1', 'yt', 'dev', ?1, ?2), ('u2', 'yt', 'dev', ?3, ?4)",
                rusqlite::params![created_ts + 60, created_ts + 160, burst_sp_dec6, burst_sp_dec6 + 800],
            )
            .unwrap();
        }

        // At 2026-12-07 22:30 SP = 2026-12-08 01:30 UTC: Dec 6 burst, Dec 7 ok => streak 1 in SP.
        // At 2026-12-08 10:00 SP = 2026-12-08 13:00 UTC: Dec 7 + Dec 8 ok => streak 2 in SP (Lisbon puts burst on Dec 7 => 1).
        let now_dec7_night = utc(2026, 12, 8, 1, 30);
        let sys_now = crate::trusted_time::system_now_secs();
        crate::trusted_time::set_runtime_offset(now_dec7_night - sys_now);
        assert_eq!(get_streak().current, 1, "2026-12-07 22:30 SP conta só dia 07 após estouro em 06");

        let now_dec8_morning = utc(2026, 12, 8, 13, 0);
        crate::trusted_time::set_runtime_offset(now_dec8_morning - sys_now);
        let s = get_streak();
        let _ = std::fs::remove_file(db_file);
        assert_eq!(s.current, 2, "estouro de 22:00 SP em 06/12 não pode cair em 07/12 (Lisboa)");
    }
}
