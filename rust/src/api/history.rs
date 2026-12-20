//! History export in CSV format for screen time analysis.

use std::path::{Path, PathBuf};

use crate::api::simple::ActionFeedback;
use crate::db;

fn default_export_dir() -> PathBuf {
    crate::profile::export_dir()
}

fn unique_csv_path(dir: &Path, stamp: &str) -> PathBuf {
    let primary = dir.join(format!("chronos-historico-{stamp}.csv"));
    if !primary.exists() {
        return primary;
    }
    for idx in 2..1000 {
        let candidate = dir.join(format!("chronos-historico-{stamp}-{idx}.csv"));
        if !candidate.exists() {
            return candidate;
        }
    }
    primary
}

pub(crate) fn escape_csv_field(val: &str) -> String {
    if val.contains('"') || val.contains(',') || val.contains('\n') || val.contains('\r') {
        format!("\"{}\"", val.replace('"', "\"\""))
    } else {
        val.to_string()
    }
}

pub(crate) fn export_history_to_dir(dir: &Path, days: u32) -> ActionFeedback {
    let conn_mutex = match db::try_get_conn() {
        Some(m) => m,
        None => {
            return ActionFeedback {
                success: false,
                message: crate::i18n::tr_msg("Banco de dados não foi inicializado!"),
            };
        }
    };

    if let Err(e) = std::fs::create_dir_all(dir) {
        return ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&format!("Erro ao criar pasta de destino: {e}")),
        };
    }

    let now = crate::trusted_time::now_secs();
    // Resolved before locking: tr_msg would re-lock the same DB mutex (S2-17).
    let lang = crate::i18n::current_lang();
    // Warm locked_tz cache before taking DB_CONN lock so SQLite UDFs don't fall back on cold cache.
    let _ = crate::locked_tz::locked_tz();
    let csv_data = {
        let conn = conn_mutex.lock();

        let days_count = if days == 0 { 30 } else { days as i64 };
        let (today_start, today_end, _) = db::local_day_bounds_and_date(&conn, now);
        let (cutoff_secs, _, _) =
            db::local_day_bounds_and_date(&conn, today_start + 43200 - ((days_count - 1) * 86400));

        let mut stmt = match conn.prepare(
            "SELECT
                chronos_localdate(u.started_at_utc) AS day_str,
                COALESCE(r.display_name, u.entity_id) AS rule_name,
                COALESCE(r.target_type, 'APP') AS target_type,
                SUM(u.ended_at_utc - u.started_at_utc) AS total_seconds
             FROM usage_intervals u
             LEFT JOIN rules r ON u.entity_id = r.entity_id
             WHERE u.started_at_utc >= ?1 AND u.started_at_utc < ?2
             GROUP BY day_str, u.entity_id
             ORDER BY day_str ASC, rule_name ASC",
        ) {
            Ok(s) => s,
            Err(e) => {
                return ActionFeedback {
                    success: false,
                    message: crate::i18n::tr_msg_in(&format!("Erro ao consultar histórico: {e}"), &lang),
                };
            }
        };

        let rows = stmt.query_map([cutoff_secs, today_end], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
            ))
        });

        let mapped_rows = match rows {
            Ok(r) => r,
            Err(e) => {
                return ActionFeedback {
                    success: false,
                    message: crate::i18n::tr_msg(&format!("Erro ao ler histórico: {e}")),
                };
            }
        };

        let mut csv = String::from("data,regra,tipo,segundos,minutos\n");
        for item in mapped_rows {
            let (day_str, rule_name, target_type, total_seconds) = match item {
                Ok(tuple) => tuple,
                Err(e) => {
                    return ActionFeedback {
                        success: false,
                        message: crate::i18n::tr_msg(&format!("Erro ao processar linha de histórico: {e}")),
                    };
                }
            };
            let minutes = total_seconds / 60;
            csv.push_str(&format!(
                "{},{},{},{},{}\n",
                escape_csv_field(&day_str),
                escape_csv_field(&rule_name),
                escape_csv_field(&target_type),
                total_seconds,
                minutes
            ));
        }

        csv
    };

    let stamp = db::format_local_backup_stamp(now);
    let target = unique_csv_path(dir, &stamp);
    let target_str = target.to_string_lossy().into_owned();

    let tmp_path = dir.join(format!(".chronos-historico-{}.tmp", std::process::id()));
    if let Err(e) = std::fs::write(&tmp_path, csv_data.as_bytes()) {
        return ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&format!("Erro ao salvar arquivo CSV: {e}")),
        };
    }

    if let Err(e) = std::fs::rename(&tmp_path, &target) {
        let _ = std::fs::remove_file(&tmp_path);
        return ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&format!("Erro ao finalizar arquivo CSV: {e}")),
        };
    }

    ActionFeedback {
        success: true,
        message: crate::i18n::tr_msg(&format!("Histórico exportado para '{target_str}'.")),
    }
}

pub fn export_history_csv(days: u32) -> ActionFeedback {
    export_history_to_dir(&default_export_dir(), days)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreakDto {
    pub current: u32,
    pub best: u32,
}

pub fn get_streak() -> StreakDto {
    crate::streak::get_streak()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn init_temp_db(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let db_file = std::env::temp_dir().join(format!("chronos_history_{tag}_{nanos}.db"));
        let _ = std::fs::remove_file(&db_file);
        db::init_db(db_file.to_str().unwrap()).unwrap();
        db_file
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("chronos_history_dir_{tag}_{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_escape_csv_field() {
        assert_eq!(escape_csv_field("Normal"), "Normal");
        assert_eq!(escape_csv_field("Name, with comma"), "\"Name, with comma\"");
        assert_eq!(escape_csv_field("Name \"quotes\""), "\"Name \"\"quotes\"\"\"");
        assert_eq!(escape_csv_field("Line1\nLine2"), "\"Line1\nLine2\"");
    }

    #[test]
    fn test_export_history_csv_aggregates_and_escapes() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _db = init_temp_db("hist");
        let export_dir = temp_dir("hist");

        crate::engine::save_rule(
            "rule1",
            "Code, \"Special\"",
            1800,
            "SELF_CONTROL",
            "APP",
            "code",
            None,
            None,
        )
        .unwrap();

        crate::engine::save_rule(
            "rule2",
            "YouTube",
            3600,
            "SELF_CONTROL",
            "SITE",
            "youtube.com",
            None,
            None,
        )
        .unwrap();

        let now = crate::trusted_time::now_secs();
        let today_start = {
            let conn = db::get_conn().lock();
            db::local_day_bounds_and_date(&conn, now).0
        };

        let day1_start = today_start - 86400;
        let day2_start = today_start;

        {
            let conn = db::get_conn().lock();
            // Day 1: rule1 = 120s (60s + 60s), rule2 = 300s
            conn.execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                 VALUES ('iv1', 'rule1', 'dev1', ?1, ?2, 0)",
                [day1_start + 100, day1_start + 160],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                 VALUES ('iv2', 'rule1', 'dev1', ?1, ?2, 0)",
                [day1_start + 200, day1_start + 260],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                 VALUES ('iv3', 'rule2', 'dev1', ?1, ?2, 0)",
                [day1_start + 300, day1_start + 600],
            )
            .unwrap();

            // Day 2: rule1 = 180s, rule2 = 120s (70s + 50s)
            conn.execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                 VALUES ('iv4', 'rule1', 'dev1', ?1, ?2, 0)",
                [day2_start + 100, day2_start + 280],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                 VALUES ('iv5', 'rule2', 'dev1', ?1, ?2, 0)",
                [day2_start + 300, day2_start + 370],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                 VALUES ('iv6', 'rule2', 'dev1', ?1, ?2, 0)",
                [day2_start + 400, day2_start + 450],
            )
            .unwrap();
        }

        let res = export_history_to_dir(&export_dir, 30);
        assert!(res.success, "Export should succeed: {}", res.message);

        let entries: Vec<_> = std::fs::read_dir(&export_dir)
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|ext| ext == "csv"))
            .collect();
        assert_eq!(entries.len(), 1);

        let csv_content = std::fs::read_to_string(entries[0].path()).unwrap();
        let lines: Vec<&str> = csv_content.lines().collect();

        assert_eq!(lines.len(), 5, "Expected 5 lines in CSV, got: {:?}", lines);
        assert_eq!(lines[0], "data,regra,tipo,segundos,minutos");

        assert!(csv_content.contains("\"Code, \"\"Special\"\"\""));

        assert!(lines.iter().any(|l| l.contains("\"Code, \"\"Special\"\"\"") && l.ends_with(",120,2")));
        assert!(lines.iter().any(|l| l.contains("YouTube") && l.ends_with(",300,5")));

        assert!(lines.iter().any(|l| l.contains("\"Code, \"\"Special\"\"\"") && l.ends_with(",180,3")));
        assert!(lines.iter().any(|l| l.contains("YouTube") && l.ends_with(",120,2")));
    }

    #[test]
    fn test_history_messages_translate_in_english() {
        assert_eq!(
            crate::i18n::tr_msg_in("Erro ao criar pasta de destino: Read-only file system (os error 30)", "en-US"),
            "Error creating destination folder: Read-only file system (os error 30)"
        );
        assert_eq!(
            crate::i18n::tr_msg_in("Histórico exportado para '/tmp/out.csv'.", "en-US"),
            "History exported to '/tmp/out.csv'."
        );
    }

    #[test]
    fn test_export_history_excludes_future_days_and_respects_midnight() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _db = init_temp_db("hist_future");
        let export_dir = temp_dir("hist_future");

        crate::engine::save_rule(
            "rule_f",
            "Notes",
            3600,
            "SELF_CONTROL",
            "APP",
            "notes",
            None,
            None,
        )
        .unwrap();

        let now = crate::trusted_time::now_secs();
        let (today_start, today_end, d2_date) = {
            let conn = db::get_conn().lock();
            let (ts, te, _) = db::local_day_bounds_and_date(&conn, now);
            let (_, _, d2) = db::local_day_bounds_and_date(&conn, te + 86_400 + 43_200);
            (ts, te, d2)
        };

        {
            let conn = db::get_conn().lock();
            conn.execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                 VALUES ('iv_today', 'rule_f', 'dev1', ?1, ?2, 0)",
                [today_start + 100, today_start + 160],
            )
            .unwrap();
            // Termina 23:59:59 de hoje -> dentro.
            conn.execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                 VALUES ('iv_2359', 'rule_f', 'dev1', ?1, ?2, 0)",
                [today_end - 11, today_end - 1],
            )
            .unwrap();
            // Começa 00:00:00 do dia seguinte -> fora.
            conn.execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                 VALUES ('iv_0000', 'rule_f', 'dev1', ?1, ?2, 0)",
                [today_end, today_end + 60],
            )
            .unwrap();
            // D+2 -> fora.
            conn.execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                 VALUES ('iv_d2', 'rule_f', 'dev1', ?1, ?2, 0)",
                [today_end + 86_400 + 100, today_end + 86_400 + 400],
            )
            .unwrap();
        }

        let res = export_history_to_dir(&export_dir, 7);
        assert!(res.success, "Export should succeed: {}", res.message);

        let csv_path = std::fs::read_dir(&export_dir)
            .unwrap()
            .flatten()
            .find(|e| e.path().extension().is_some_and(|ext| ext == "csv"))
            .unwrap()
            .path();
        let csv_content = std::fs::read_to_string(csv_path).unwrap();
        let lines: Vec<&str> = csv_content.lines().collect();

        assert!(!csv_content.contains(&d2_date), "linha D+2 não deve aparecer: {csv_content}");
        assert_eq!(lines.len(), 2, "apenas cabeçalho e linha de hoje: {:?}", lines);
        assert!(lines[1].ends_with(",70,1"), "esperado 70s hoje, obtido: {}", lines[1]);
    }

    #[cfg(unix)]
    #[test]
    fn tz_lock_e3b1_1_history_and_today_follow_locked_tz() {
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
        let db_file = init_temp_db("e3b1_hist");
        let export_dir = temp_dir("e3b1_hist");

        db::set_config(crate::locked_tz::CONFIG_KEY, "America/Sao_Paulo").unwrap();
        crate::locked_tz::set_cache_for_test(
            jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap(),
        );

        crate::engine::save_rule(
            "r_hist",
            "App Hist",
            1800,
            "SELF_CONTROL",
            "APP",
            "app.hist",
            None,
            None,
        )
        .unwrap();

        // 2026-12-07 22:00 SP = 2026-12-08 01:00 UTC (2026-12-08 in Lisbon!)
        let usage_start = jiff::civil::date(2026, 12, 8)
            .at(1, 0, 0, 0)
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .unwrap()
            .timestamp()
            .as_second();
        // 2026-12-07 22:30 SP = 2026-12-08 01:30 UTC
        let now_2230_sp = usage_start + 1800;

        {
            let conn = db::get_conn().lock();
            conn.execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                 VALUES ('iv_sp', 'r_hist', 'dev1', ?1, ?2, 0)",
                [usage_start, usage_start + 120],
            )
            .unwrap();
        }

        let sys_now = crate::trusted_time::system_now_secs();
        crate::trusted_time::set_runtime_offset(now_2230_sp - sys_now);
        let res = export_history_to_dir(&export_dir, 1);
        assert!(res.success, "Export should succeed: {}", res.message);

        let csv_path = std::fs::read_dir(&export_dir)
            .unwrap()
            .flatten()
            .find(|e| e.path().extension().is_some_and(|ext| ext == "csv"))
            .unwrap()
            .path();
        let file_name = csv_path.file_name().unwrap().to_string_lossy().into_owned();
        let csv_content = std::fs::read_to_string(&csv_path).unwrap();

        let _ = std::fs::remove_dir_all(&export_dir);
        let _ = std::fs::remove_file(&db_file);

        assert!(
            csv_content.contains("2026-12-07,App Hist,APP,120,2"),
            "22:00 SP deve cair no dia 2026-12-07: {csv_content}"
        );
        assert!(
            !csv_content.contains("2026-12-08"),
            "não deve cair em 2026-12-08 (Lisboa): {csv_content}"
        );
        assert!(
            file_name.contains("20261207-2230"),
            "timestamp do arquivo deve seguir SP (20261207-2230), obteve {file_name}"
        );
    }
}
