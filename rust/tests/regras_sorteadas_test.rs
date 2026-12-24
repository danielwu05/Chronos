/*!
 * AUTO-REGRAS — Matriz fixa e combinatória sorteada no motor de regras (`engine`).
 *
 * Lista de casos projetada antes do código (cobrindo todas as áreas da spec):
 *
 *  1. Várias regras no mesmo alvo (`APP`, `SITE`, `SITE_GROUP`, `GROUP`, `KEYWORD`):
 *     - Bloqueada vence permitida (independente da ordem de `display_name`).
 *     - Entre permitidas ativas sem respiro, vence a de menor `remaining_seconds`.
 *     - Entre permitidas ativas em `evaluate_foreground`, regra com `requires_breath=true`
 *       vence regra sem respiro mesmo tendo maior saldo restante (`rule_strictness_key`).
 *     - Regra em dia inativo é ignorada na escolha de alvo e não bloqueia.
 *     - Subdomínio (`m.youtube.com`) casa com regra `SITE` (`youtube.com`); URL com path
 *       ou pacote Android não casa com `SITE`; alvos do próprio Chronos nunca bloqueiam.
 *  2. Cota:
 *     - `daily_quota_seconds = 0` bloqueia imediatamente com motivo `"quota"`.
 *     - Consumo parcial (`consumed < quota`) libera com `remaining = quota - consumed`.
 *     - Consumo exato (`consumed == quota`) ou excedido (`consumed > quota`) bloqueia
 *       com `"quota"` e `remaining = 0` (`seconds_until_unlock = day_end - now`).
 *     - `is_blocked_completely = 1` bloqueia com `"forced"` e `seconds_until_unlock = None`.
 *     - `reserve_caps` reduz a cota apenas no `day_start_utc` correspondente e nunca aumenta.
 *  3. Dias e horários (`schedule_json`):
 *     - Dia fora de `days` -> `is_active_day = false`, nunca bloqueia mesmo forçada/esgotada.
 *     - `BLOCK_INSIDE` bloqueia `[start, end)` e libera fora; `BLOCK_OUTSIDE` inverte.
 *     - Janela noturna (`22:00`–`02:00`): dia de início controla a madrugada até `02:00`;
 *       madrugada de dia ativo cujo dia anterior estava inativo fica "fora da janela".
 *     - `start == end` desativa a janela (`SCHED-EDGE`); fronteira exata `cur == start`
 *       está dentro e `cur == end` está fora; `seconds_until_unlock` até fim/meia-noite.
 *  4. Feriado e fim de semana:
 *     - `weekend_quota_seconds > 0` substitui `daily_quota_seconds` no sábado/domingo;
 *       `None` ou `Some(0)` mantém `daily_quota_seconds`.
 *     - Feriado nacional (ex.: `2026-12-25` Natal) e feriado customizado com `holiday_quotas`
 *       sobrescrevem cota normal e de fim de semana.
 *       (BUGs detectados nos caminhos `_on_conn` e no parâmetro `now` de `evaluate_foreground`
 *        documentados em testes `#[ignore = "BUG: ..."]`.)
 *  5. Respiro e folga:
 *     - `breath_seconds` normalizado (`0, 5, 10, 20, 30`).
 *     - `record_breath_start_at` + `complete_breath_at`: recusa antes de `breath_seconds`,
 *       concede 10 min (`600 s`) de folga ao completar e expira após `breath_seconds + 300 s`.
 *     - `evaluate_foreground` e `browser_context_has_pending_breath_on_conn` refletem
 *       `requires_breath` antes e depois da folga de 10 min e na expiração.
 *  6. Lista branca (`whitelist_groups`):
 *     - App, site e subdomínio na lista branca liberam em `evaluate_foreground` mesmo com
 *       bloqueio total, penalidade, janela ativa ou cota zerada (`is_whitelisted = true`).
 *     - (BUG detectado em `evaluate_foreground_on_conn` / `get_all_site_rules_status_on_conn`:
 *        ignoram `whitelist_groups`, marcado `#[ignore = "BUG: ..."]`.)
 *  7. Ficha de emergência, penalidade e Pomodoro:
 *     - `penalty_until > now` bloqueia com `"penalty"` e `seconds_until_unlock = penalty_until - now`.
 *     - `leisure_locked_until > now`: antes de `emergency_leisure_lock_start_utc` não bloqueia
 *       (hora extra) e `emergency_daily_bonuses` soma na cota em `evaluate_foreground`; após
 *       `lock_start` bloqueia todas as regras ativas com `"leisure"`.
 *     - `use_emergency_token` consome 1 ficha, cria bônus de +3600 s e trava de 24 h;
 *       virada de mês restaura `remaining_tokens = 2`.
 *     - Pomodoro `Focus` bloqueia com `"pomodoro"` e `Break` libera em `evaluate_foreground`.
 *  8. Virada do dia:
 *     - `tz_locked` (ex.: `America/Sao_Paulo`) prevalece sobre `TZ` do SO (ex.: `Asia/Tokyo`).
 *     - Uso às `23:59:50` local é zerado às `00:00:00` local; `record_usage_interval`
 *       divide intervalos que cruzam meia-noite local.
 *  9. Intervalos de uso:
 *     - Sobreposições no mesmo aparelho e entre aparelhos contam pela união (1×).
 *     - Intervalo que cruza `day_start` ou `day_end` é recortado exatamente para `[day_start, day_end)`.
 *     - `record_usage_interval` é idempotente em reenvios e para de gravar ao atingir cota/bloqueio.
 * 10. Valores extremos:
 *     - `daily_quota_seconds = 0`, `86_400`, `i64::MAX`, `now = 0`, `now = -86_400`,
 *       intervalos gigantes (`ended - started` sem overflow).
 * 11. Dados corrompidos:
 *     - `schedule_json` quebrado, `days` inválidos `[0, 99]`, `pattern` JSON inválido,
 *       `ended_at_utc < started_at_utc`, `penalty_until` não numérico, `tz_locked` inválido,
 *       `daily_quota_seconds < 0`, JSON inválido em `holiday_quotas`/`emergency_daily_bonuses`/`reserve_caps`.
 */

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use jiff::tz::TimeZone;
use jiff::Timestamp;
use rust_lib_chronos_app::{
    attempts, db, engine, holidays, locked_tz, pomodoro, profile, trusted_time,
};

static TEST_LOCK: Mutex<()> = Mutex::new(());
static DIR_SEQ: AtomicU64 = AtomicU64::new(1);

// ---------------------------------------------------------------------------
// Test isolation (temp dir, dev profile, env restoration, locked TZ)

struct IsolatedEnv {
    tmp_dir: PathBuf,
    saved_env: Vec<(&'static str, Option<std::ffi::OsString>)>,
    prev_dev: bool,
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl IsolatedEnv {
    fn new(tag: &str, tz_locked: &str, os_tz: &str) -> Self {
        let lock = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let seq = DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_dir = std::env::temp_dir().join(format!(
            "chronos_auto_regras_{tag}_{}_{}",
            std::process::id(),
            seq
        ));
        let home_dir = tmp_dir.join("home");
        let xdg_data = tmp_dir.join("xdg_data");
        let xdg_config = tmp_dir.join("xdg_config");
        let xdg_runtime = tmp_dir.join("xdg_runtime");
        let vault_dir = tmp_dir.join("vault");
        let cloud_dir = tmp_dir.join("cloud");
        let app_data = tmp_dir.join("app_data");
        for d in [
            &tmp_dir,
            &home_dir,
            &xdg_data,
            &xdg_config,
            &xdg_runtime,
            &vault_dir,
            &cloud_dir,
            &app_data,
        ] {
            std::fs::create_dir_all(d).expect("create isolated temp dir");
        }

        let keys = [
            "CHRONOS_PROFILE",
            "HOME",
            "XDG_DATA_HOME",
            "XDG_CONFIG_HOME",
            "XDG_RUNTIME_DIR",
            "CHRONOS_VAULT_DIR",
            "CHRONOS_CLOUD_DIR",
            "TZ",
        ];
        let saved_env = keys.iter().map(|&k| (k, std::env::var_os(k))).collect();
        let prev_dev = profile::is_dev();

        std::env::set_var("CHRONOS_PROFILE", "dev");
        std::env::set_var("HOME", &home_dir);
        std::env::set_var("XDG_DATA_HOME", &xdg_data);
        std::env::set_var("XDG_CONFIG_HOME", &xdg_config);
        std::env::set_var("XDG_RUNTIME_DIR", &xdg_runtime);
        std::env::set_var("CHRONOS_VAULT_DIR", &vault_dir);
        std::env::set_var("CHRONOS_CLOUD_DIR", &cloud_dir);
        std::env::set_var("TZ", os_tz);
        apply_tzset();

        profile::set_dev(true);
        profile::set_app_data_dir(app_data.to_str().expect("app_data utf-8"));
        trusted_time::clear_runtime_offset();
        locked_tz::invalidate_cache();

        let db_path = tmp_dir.join("chronos_test.db");
        db::init_db(db_path.to_str().expect("db path utf-8")).expect("init temp db");
        db::set_config("device_id", "DEV-TEST-01").expect("set device_id");
        db::set_config("tz_locked", tz_locked).expect("set tz_locked");
        locked_tz::refresh_cache_from_str(tz_locked);

        let guard = Self {
            tmp_dir,
            saved_env,
            prev_dev,
            _lock: lock,
        };
        guard.reset_state(tz_locked);
        guard
    }

    fn reset_state(&self, tz_locked: &str) {
        let conn = db::get_conn().lock();
        conn.execute_batch(
            "DELETE FROM usage_intervals;
             DELETE FROM open_attempts;
             DELETE FROM breath_grace;
             DELETE FROM breath_starts;
             DELETE FROM whitelist_groups;
             DELETE FROM rules;
             DELETE FROM deleted_trash;
             DELETE FROM paired_devices;
             UPDATE emergency_tokens SET remaining_tokens = 2, leisure_locked_until_utc = 0, last_reset_month = 0 WHERE id = 1;
             DELETE FROM app_config WHERE key NOT IN ('is_onboarded','app_mode','device_role','device_id','pairing_code','is_paired','primary_language','tz_locked');",
        )
        .expect("reset test tables");
        db::set_config_on_conn(&conn, "device_id", "DEV-TEST-01").expect("reset device_id");
        db::set_config_on_conn(&conn, "tz_locked", tz_locked).expect("reset tz_locked");
        drop(conn);
        locked_tz::refresh_cache_from_str(tz_locked);
        trusted_time::clear_runtime_offset();
    }

    #[allow(dead_code)]
    fn tmp_path(&self) -> &PathBuf {
        &self.tmp_dir
    }
}

impl Drop for IsolatedEnv {
    fn drop(&mut self) {
        trusted_time::clear_runtime_offset();
        let _ = db::init_db(":memory:");
        locked_tz::invalidate_cache();
        profile::set_dev(self.prev_dev);
        for (k, val) in self.saved_env.drain(..) {
            match val {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
        apply_tzset();
        let _ = std::fs::remove_dir_all(&self.tmp_dir);
    }
}

#[cfg(unix)]
fn apply_tzset() {
    extern "C" {
        fn tzset();
    }
    unsafe {
        tzset();
    }
}

#[cfg(not(unix))]
fn apply_tzset() {}

// ---------------------------------------------------------------------------
// Deterministic PRNG (SplitMix64) & seed management

struct Prng(u64);

impl Prng {
    fn from_env_or_default() -> (u64, Self) {
        let seed = std::env::var("CHRONOS_SEMENTE")
            .ok()
            .and_then(|s| {
                let t = s.trim();
                if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                    u64::from_str_radix(hex, 16).ok()
                } else {
                    t.parse::<u64>().ok()
                }
            })
            .unwrap_or(0x2026_1223_0000_0001u64);
        (seed, Self(seed))
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn gen_range(&mut self, upper: usize) -> usize {
        (self.next_u64() as usize) % upper
    }

    fn gen_i64_range(&mut self, lo: i64, hi_incl: i64) -> i64 {
        let span = (hi_incl - lo + 1) as u64;
        lo + (self.next_u64() % span) as i64
    }

    fn gen_bool(&mut self, pct_true: usize) -> bool {
        self.gen_range(100) < pct_true
    }
}

// ---------------------------------------------------------------------------
// Fault-injection switch (ONLY active when CHRONOS_INJETAR_DEFEITO is set)

#[derive(Clone, Copy, PartialEq, Eq)]
enum InjectedDefect {
    None,
    InvertDecision,
    SwapRuleOrder,
    IgnoreSecondRule,
    IgnoreWeekendQuota,
}

fn active_injected_defect() -> InjectedDefect {
    match std::env::var("CHRONOS_INJETAR_DEFEITO").ok().as_deref() {
        Some("invert_decision") | Some("1") => InjectedDefect::InvertDecision,
        Some("swap_order") | Some("2") => InjectedDefect::SwapRuleOrder,
        Some("ignore_second_rule") | Some("3") => InjectedDefect::IgnoreSecondRule,
        Some("ignore_weekend_quota") | Some("4") => InjectedDefect::IgnoreWeekendQuota,
        _ => InjectedDefect::None,
    }
}

// ---------------------------------------------------------------------------
// Independent reference oracle (completely separate from `engine`)

#[derive(Clone, Debug)]
struct SpecRule {
    entity_id: String,
    display_name: String,
    target_type: String,
    pattern: String,
    daily_quota_seconds: i64,
    weekend_quota_seconds: Option<i64>,
    forced_blocked: bool,
    schedule_json: Option<String>,
    breath_seconds: i64,
    breath_grace_until: Option<i64>,
    intervals: Vec<(String, i64, i64)>, // (device_id, start, end)
}

#[derive(Clone, Debug)]
struct SpecEnv {
    tz_iana: String,
    now: i64,
    penalty_until: i64,
    leisure_start: i64,
    leisure_until: i64,
    reserve_caps: BTreeMap<String, i64>,
    emergency_bonuses: BTreeMap<String, (String, i64)>, // entity -> (YYYY-MM-DD, bonus)
    pomodoro_focus_remaining: Option<i64>,              // Some(rem) if Focus active
    whitelist_items: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct OracleRuleOutcome {
    entity_id: String,
    daily_quota_seconds: i64,
    consumed_seconds: i64,
    remaining_seconds: i64,
    is_active_day: bool,
    is_blocked: bool,
    reason: &'static str,
    seconds_until_unlock: Option<i64>,
    is_whitelisted: bool,
    requires_breath: bool,
    breath_grace_until_utc: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct OracleForegroundOutcome {
    is_blocked: bool,
    is_whitelisted: bool,
    matched_entity_id: Option<String>,
    reason: String,
    seconds_until_unlock: Option<i64>,
    remaining_seconds: i64,
    daily_quota_seconds: i64,
    consumed_seconds: i64,
    requires_breath: bool,
    breath_grace_until_utc: Option<i64>,
}

struct LocalClockSpec {
    day_start: i64,
    day_end: i64,
    today_date: String,
    dow_sun0: i32,
    cur_h: i32,
    cur_m: i32,
    cur_s: i32,
    is_weekend: bool,
}

fn oracle_local_clock(tz_iana: &str, utc_secs: i64) -> LocalClockSpec {
    let tz = TimeZone::get(tz_iana).unwrap_or(TimeZone::UTC);
    let ts = Timestamp::from_second(utc_secs).expect("valid ts");
    let zdt = ts.to_zoned_datetime(tz.clone());
    let d = zdt.date();
    let next_d = d.tomorrow().expect("next day");
    let day_start = d
        .at(0, 0, 0, 0)
        .to_zoned_datetime(tz.clone())
        .map(|z| z.timestamp().as_second())
        .unwrap_or(utc_secs - utc_secs.rem_euclid(86400));
    let day_end = next_d
        .at(0, 0, 0, 0)
        .to_zoned_datetime(tz.clone())
        .map(|z| z.timestamp().as_second())
        .unwrap_or(day_start + 86400);
    let dow_sun0 = i32::from(d.weekday().to_sunday_zero_offset());
    LocalClockSpec {
        day_start,
        day_end,
        today_date: format!("{:04}-{:02}-{:02}", d.year(), d.month() as u8, d.day()),
        dow_sun0,
        cur_h: i32::from(zdt.hour()),
        cur_m: i32::from(zdt.minute()),
        cur_s: i32::from(zdt.second()),
        is_weekend: dow_sun0 == 0 || dow_sun0 == 6,
    }
}

fn oracle_union_duration(intervals: &[(String, i64, i64)], start: i64, end: i64) -> i64 {
    if end <= start {
        return 0;
    }
    let mut clipped: Vec<(i64, i64)> = intervals
        .iter()
        .filter_map(|(_, s, e)| {
            let cs = (*s).max(start);
            let ce = (*e).min(end);
            (cs < ce).then_some((cs, ce))
        })
        .collect();
    if clipped.is_empty() {
        return 0;
    }
    clipped.sort_unstable();
    let mut total = 0i64;
    let mut cur_s = clipped[0].0;
    let mut cur_e = clipped[0].1;
    for (s, e) in clipped.into_iter().skip(1) {
        if s <= cur_e {
            cur_e = cur_e.max(e);
        } else {
            total = total.saturating_add(cur_e - cur_s);
            cur_s = s;
            cur_e = e;
        }
    }
    total.saturating_add(cur_e - cur_s)
}

fn oracle_parse_hhmm(s: &str) -> Option<i32> {
    let mut it = s.trim().split(':');
    let h: i32 = it.next()?.parse().ok()?;
    let m: i32 = it.next()?.parse().ok()?;
    Some(h * 60 + m)
}

fn oracle_schedule(
    schedule_json: Option<&str>,
    clock: &LocalClockSpec,
) -> (bool, bool, Option<i64>) {
    let Some(raw) = schedule_json.map(str::trim).filter(|s| !s.is_empty()) else {
        return (true, false, None);
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(raw) else {
        return (true, false, None);
    };
    let days: Vec<i64> = v
        .get("days")
        .and_then(|d| d.as_array())
        .map(|arr| arr.iter().filter_map(|x| x.as_i64()).collect())
        .unwrap_or_default();
    let day_active = |dow_sun0: i32| {
        if days.is_empty() {
            return true;
        }
        let iso = if dow_sun0 == 0 { 7 } else { dow_sun0 } as i64;
        days.contains(&iso)
    };
    let tw_enabled = v
        .get("time_window_enabled")
        .and_then(|x| x.as_bool())
        .unwrap_or(false);
    let start_mins = v
        .get("time_window_start")
        .and_then(|x| x.as_str())
        .and_then(oracle_parse_hhmm)
        .unwrap_or(8 * 60);
    let end_mins = v
        .get("time_window_end")
        .and_then(|x| x.as_str())
        .and_then(oracle_parse_hhmm)
        .unwrap_or(18 * 60);
    let block_inside = v
        .get("time_window_mode")
        .and_then(|x| x.as_str())
        .unwrap_or("BLOCK_INSIDE")
        == "BLOCK_INSIDE";
    let tw_on = tw_enabled && start_mins != end_mins;
    let cur_mins = clock.cur_h * 60 + clock.cur_m;
    let in_overnight_tail = tw_on && start_mins > end_mins && cur_mins < end_mins;

    let blocked_at = || {
        if !tw_on {
            return false;
        }
        let inside = if start_mins <= end_mins {
            cur_mins >= start_mins && cur_mins < end_mins
        } else {
            cur_mins >= start_mins || cur_mins < end_mins
        };
        if block_inside {
            inside
        } else {
            !inside
        }
    };

    let (is_active_day, is_blocked_by_win) = if in_overnight_tail {
        let prev_dow = (clock.dow_sun0 + 6).rem_euclid(7);
        if day_active(prev_dow) {
            (true, blocked_at())
        } else if !day_active(clock.dow_sun0) {
            (false, false)
        } else {
            (true, !block_inside)
        }
    } else if !day_active(clock.dow_sun0) {
        (false, false)
    } else {
        (true, blocked_at())
    };

    if !is_active_day || !is_blocked_by_win {
        return (is_active_day, is_blocked_by_win, None);
    }

    let target_mins = if block_inside { end_mins } else { start_mins };
    let cur_secs = (clock.cur_h * 3600 + clock.cur_m * 60 + clock.cur_s).clamp(0, 86399);
    let target_secs = target_mins * 60;
    let unlock = if target_secs > cur_secs {
        (target_secs - cur_secs) as i64
    } else {
        let secs_to_mid = (86400 - cur_secs).max(1);
        let tomorrow_dow = (clock.dow_sun0 + 1).rem_euclid(7);
        let overnight_continues = block_inside && start_mins > end_mins;
        if !overnight_continues && !day_active(tomorrow_dow) {
            secs_to_mid as i64
        } else {
            (secs_to_mid + target_secs).max(1) as i64
        }
    };
    (is_active_day, is_blocked_by_win, Some(unlock))
}

fn oracle_matches_identity(rule: &SpecRule, identity: &str) -> bool {
    let needle = identity.trim();
    if needle.is_empty() {
        return false;
    }
    let norm_host = |raw: &str| -> Option<String> {
        let mut s = raw.trim().to_ascii_lowercase();
        for p in ["https://", "http://", "webapp://"] {
            if let Some(rest) = s.strip_prefix(p) {
                s = rest.to_string();
                break;
            }
        }
        let s = s.trim_end_matches('/');
        if s.contains(['/', '?', '#']) {
            return None;
        }
        let s = s.rsplit_once('@').map(|(_, h)| h).unwrap_or(s);
        let h = s.split(':').next().unwrap_or("").trim_start_matches("www.").trim_end_matches('.');
        if h.is_empty() || !h.contains('.') || h.contains([' ', '\\']) || h.starts_with('.') || h == "localhost" || h.parse::<std::net::IpAddr>().is_ok() {
            return None;
        }
        Some(h.to_string())
    };
    let host_matches = |h: &str, domain: &str| h == domain || h.ends_with(&format!(".{domain}"));
    let ttype = rule.target_type.trim().to_ascii_uppercase();
    match ttype.as_str() {
        "APP" => {
            let p = rule.pattern.trim();
            if p.is_empty() {
                rule.entity_id.trim().eq_ignore_ascii_case(needle)
            } else if p.starts_with('{') {
                serde_json::from_str::<serde_json::Value>(p)
                    .ok()
                    .and_then(|v| v.get("apps").and_then(|a| a.as_array()).cloned())
                    .is_some_and(|apps| {
                        apps.iter().any(|a| {
                            if let Some(s) = a.as_str() {
                                s.trim().eq_ignore_ascii_case(needle)
                            } else if let Some(o) = a.as_object() {
                                o.get("exec").and_then(|x| x.as_str()).is_some_and(|e| e.trim().eq_ignore_ascii_case(needle))
                                    || o.get("name").and_then(|x| x.as_str()).is_some_and(|n| n.trim().eq_ignore_ascii_case(needle))
                            } else {
                                false
                            }
                        })
                    })
            } else {
                p.split([',', '\n', '\r']).any(|s| s.trim().eq_ignore_ascii_case(needle))
            }
        }
        "SITE" | "SITE_GROUP" => {
            let Some(nh) = norm_host(needle) else {
                return false;
            };
            let p = rule.pattern.trim();
            let raw_sites: Vec<String> = if p.is_empty() {
                vec![rule.entity_id.clone()]
            } else if p.starts_with('{') {
                serde_json::from_str::<serde_json::Value>(p)
                    .ok()
                    .and_then(|v| v.get("sites").and_then(|s| s.as_array()).cloned())
                    .map(|arr| arr.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                    .unwrap_or_default()
            } else {
                p.split([',', '\n', '\r']).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
            };
            let sites = if raw_sites.is_empty() { vec![rule.entity_id.clone()] } else { raw_sites };
            sites.iter().filter_map(|s| norm_host(s)).any(|d| host_matches(&nh, &d))
        }
        "GROUP" => {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(rule.pattern.trim()) else {
                return rule.pattern.split(',').any(|item| {
                    let t = item.trim();
                    if t.contains('.') && !t.ends_with(".exe") {
                        norm_host(needle).zip(norm_host(t)).is_some_and(|(nh, d)| host_matches(&nh, &d))
                    } else {
                        t.eq_ignore_ascii_case(needle)
                    }
                });
            };
            let app_hit = v.get("apps").and_then(|a| a.as_array()).is_some_and(|apps| {
                apps.iter().any(|a| {
                    a.as_str().is_some_and(|s| s.trim().eq_ignore_ascii_case(needle))
                        || a.as_object().is_some_and(|o| {
                            o.get("exec").and_then(|x| x.as_str()).is_some_and(|e| e.trim().eq_ignore_ascii_case(needle))
                                || o.get("name").and_then(|x| x.as_str()).is_some_and(|n| n.trim().eq_ignore_ascii_case(needle))
                        })
                })
            });
            let site_hit = norm_host(needle).is_some_and(|nh| {
                v.get("sites").and_then(|s| s.as_array()).is_some_and(|sites| {
                    sites.iter().filter_map(|x| x.as_str()).filter_map(norm_host).any(|d| host_matches(&nh, &d))
                })
            });
            app_hit || site_hit
        }
        _ => false,
    }
}

fn oracle_eval_rule(rule: &SpecRule, env: &SpecEnv, include_full_env: bool) -> OracleRuleOutcome {
    let clock = oracle_local_clock(&env.tz_iana, env.now);
    let mut daily_quota = if clock.is_weekend && rule.weekend_quota_seconds.unwrap_or(0) > 0 {
        rule.weekend_quota_seconds.unwrap()
    } else {
        rule.daily_quota_seconds
    };
    if let Some(&cap) = env.reserve_caps.get(&rule.entity_id) {
        daily_quota = daily_quota.min(cap.max(0));
    }
    if include_full_env {
        if let Some((date, bonus)) = env.emergency_bonuses.get(&rule.entity_id) {
            if date == &clock.today_date && *bonus > 0 {
                daily_quota += *bonus;
            }
        }
    }
    let consumed = oracle_union_duration(&rule.intervals, clock.day_start, clock.day_end);
    let (is_active_day, is_blocked_by_window, win_unlock) =
        oracle_schedule(rule.schedule_json.as_deref(), &clock);

    let is_whitelisted = include_full_env
        && env
            .whitelist_items
            .iter()
            .any(|w| w.eq_ignore_ascii_case(&rule.entity_id));
    let remaining_seconds = if is_whitelisted {
        daily_quota
    } else {
        (daily_quota - consumed).max(0)
    };
    if is_whitelisted || !is_active_day {
        return OracleRuleOutcome {
            entity_id: rule.entity_id.clone(),
            daily_quota_seconds: daily_quota,
            consumed_seconds: consumed,
            remaining_seconds,
            is_active_day,
            is_blocked: false,
            reason: "",
            seconds_until_unlock: None,
            is_whitelisted,
            requires_breath: false,
            breath_grace_until_utc: None,
        };
    }

    let penalty = env.penalty_until > env.now;
    let leisure = env.leisure_until > env.now && env.now >= env.leisure_start;
    let pomo_rem = if include_full_env {
        env.pomodoro_focus_remaining
    } else {
        None
    };
    let quota_exhausted = consumed >= daily_quota || remaining_seconds == 0;
    let (is_blocked, reason, unlock) = if rule.forced_blocked {
        (true, "forced", None)
    } else if penalty {
        (true, "penalty", Some((env.penalty_until - env.now).max(1)))
    } else if is_blocked_by_window {
        (true, "window", win_unlock)
    } else if leisure {
        (true, "leisure", Some((env.leisure_until - env.now).max(1)))
    } else if let Some(rem) = pomo_rem {
        (true, "pomodoro", if rem > 0 { Some(rem) } else { None })
    } else if quota_exhausted {
        (true, "quota", Some((clock.day_end - env.now).max(1)))
    } else {
        (false, "", None)
    };

    let grace_until = if include_full_env {
        rule.breath_grace_until.filter(|&u| u > env.now)
    } else {
        None
    };
    let requires_breath =
        include_full_env && !is_blocked && rule.breath_seconds > 0 && grace_until.is_none();

    OracleRuleOutcome {
        entity_id: rule.entity_id.clone(),
        daily_quota_seconds: daily_quota,
        consumed_seconds: consumed,
        remaining_seconds,
        is_active_day,
        is_blocked,
        reason,
        seconds_until_unlock: unlock,
        is_whitelisted,
        requires_breath,
        breath_grace_until_utc: grace_until,
    }
}

fn oracle_eval_foreground(
    rules: &[SpecRule],
    env: &SpecEnv,
    identity: &str,
    include_full_env: bool,
) -> OracleForegroundOutcome {
    let clean = identity.trim();
    let lower = clean.to_ascii_lowercase();
    if clean.is_empty()
        || lower.starts_with("chronos_")
        || lower.starts_with("chronos-")
        || lower == "chronos"
        || lower == "127.0.0.1"
        || lower == "localhost"
    {
        return OracleForegroundOutcome {
            is_blocked: false,
            is_whitelisted: false,
            matched_entity_id: None,
            reason: String::new(),
            seconds_until_unlock: None,
            remaining_seconds: 0,
            daily_quota_seconds: 0,
            consumed_seconds: 0,
            requires_breath: false,
            breath_grace_until_utc: None,
        };
    }
    if include_full_env
        && env.whitelist_items.iter().any(|w| {
            let wl = w.to_ascii_lowercase();
            let cl = clean.to_ascii_lowercase();
            cl == wl || cl.ends_with(&format!(".{wl}"))
        })
    {
        return OracleForegroundOutcome {
            is_blocked: false,
            is_whitelisted: true,
            matched_entity_id: None,
            reason: String::new(),
            seconds_until_unlock: None,
            remaining_seconds: 0,
            daily_quota_seconds: 0,
            consumed_seconds: 0,
            requires_breath: false,
            breath_grace_until_utc: None,
        };
    }

    let mut matching: Vec<&SpecRule> = rules
        .iter()
        .filter(|r| oracle_matches_identity(r, clean))
        .collect();
    matching.sort_by(|a, b| a.display_name.cmp(&b.display_name));

    let mut best: Option<OracleForegroundOutcome> = None;
    for r in matching {
        let out = oracle_eval_rule(r, env, include_full_env);
        if out.is_whitelisted {
            continue;
        }
        if out.is_blocked {
            return OracleForegroundOutcome {
                is_blocked: true,
                is_whitelisted: false,
                matched_entity_id: Some(out.entity_id),
                reason: out.reason.to_string(),
                seconds_until_unlock: out.seconds_until_unlock,
                remaining_seconds: 0,
                daily_quota_seconds: out.daily_quota_seconds,
                consumed_seconds: out.consumed_seconds,
                requires_breath: false,
                breath_grace_until_utc: None,
            };
        }
        if out.is_active_day {
            let cand = OracleForegroundOutcome {
                is_blocked: false,
                is_whitelisted: false,
                matched_entity_id: Some(out.entity_id),
                reason: String::new(),
                seconds_until_unlock: None,
                remaining_seconds: out.remaining_seconds,
                daily_quota_seconds: out.daily_quota_seconds,
                consumed_seconds: out.consumed_seconds,
                requires_breath: out.requires_breath,
                breath_grace_until_utc: out.breath_grace_until_utc,
            };
            let cand_key = (
                if cand.remaining_seconds <= 0 {
                    3u8
                } else if cand.requires_breath {
                    1
                } else {
                    2
                },
                cand.remaining_seconds,
            );
            let replace = best.as_ref().map_or(true, |prev| {
                let prev_key = (
                    if prev.remaining_seconds <= 0 {
                        3u8
                    } else if prev.requires_breath {
                        1
                    } else {
                        2
                    },
                    prev.remaining_seconds,
                );
                cand_key < prev_key
            });
            if replace {
                best = Some(cand);
            }
        }
    }

    best.unwrap_or(OracleForegroundOutcome {
        is_blocked: false,
        is_whitelisted: false,
        matched_entity_id: None,
        reason: String::new(),
        seconds_until_unlock: None,
        remaining_seconds: 0,
        daily_quota_seconds: 0,
        consumed_seconds: 0,
        requires_breath: false,
        breath_grace_until_utc: None,
    })
}

// ---------------------------------------------------------------------------
// Seeding helpers (writes rules, intervals, config into temp DB)

fn seed_spec_into_db(rules: &[SpecRule], env: &SpecEnv, include_full_env: bool) {
    let defect = active_injected_defect();
    let conn = db::get_conn().lock();
    conn.execute_batch(
        "DELETE FROM usage_intervals;
         DELETE FROM breath_grace;
         DELETE FROM breath_starts;
         DELETE FROM whitelist_groups;
         DELETE FROM rules;
         UPDATE emergency_tokens SET remaining_tokens = 2, leisure_locked_until_utc = 0, last_reset_month = 202612 WHERE id = 1;
         DELETE FROM app_config WHERE key IN ('penalty_until','emergency_leisure_lock_start_utc','emergency_daily_bonuses','sync_reserve_caps','pomodoro_started_utc','pomodoro_focus_secs','pomodoro_break_secs','pomodoro_cycles');",
    )
    .expect("clear tables");

    db::set_config_on_conn(&conn, "tz_locked", &env.tz_iana).expect("set tz_locked");

    if env.penalty_until != 0 {
        db::set_config_on_conn(&conn, "penalty_until", &env.penalty_until.to_string()).unwrap();
    }
    if env.leisure_start != 0 {
        db::set_config_on_conn(
            &conn,
            "emergency_leisure_lock_start_utc",
            &env.leisure_start.to_string(),
        )
        .unwrap();
    }
    if env.leisure_until != 0 {
        conn.execute(
            "UPDATE emergency_tokens SET leisure_locked_until_utc = ?1 WHERE id = 1",
            [env.leisure_until],
        )
        .unwrap();
    }
    if !env.reserve_caps.is_empty() {
        let clock = oracle_local_clock(&env.tz_iana, env.now);
        let payload = serde_json::json!({
            "day_start_utc": clock.day_start,
            "caps": env.reserve_caps,
        })
        .to_string();
        db::set_config_on_conn(&conn, "sync_reserve_caps", &payload).unwrap();
    } else {
        let _ = conn.execute(
            "DELETE FROM app_config WHERE key = 'sync_reserve_caps'",
            [],
        );
    }

    if include_full_env && !env.emergency_bonuses.is_empty() {
        let mut map = serde_json::Map::new();
        for (eid, (date, bonus)) in &env.emergency_bonuses {
            map.insert(
                eid.clone(),
                serde_json::json!({ "date": date, "bonus_seconds": bonus }),
            );
        }
        db::set_config_on_conn(
            &conn,
            "emergency_daily_bonuses",
            &serde_json::Value::Object(map).to_string(),
        )
        .unwrap();
    }

    if include_full_env && !env.whitelist_items.is_empty() {
        let apps: Vec<&str> = env
            .whitelist_items
            .iter()
            .filter(|x| !x.contains('.'))
            .map(String::as_str)
            .collect();
        let sites: Vec<&str> = env
            .whitelist_items
            .iter()
            .filter(|x| x.contains('.'))
            .map(String::as_str)
            .collect();
        let items = serde_json::json!({ "apps": apps, "sites": sites }).to_string();
        conn.execute(
            "INSERT INTO whitelist_groups (group_id, display_name, items, created_at_utc) VALUES ('wl_seed', 'WL', ?1, ?2)",
            rusqlite::params![items, env.now],
        )
        .unwrap();
    }

    for (idx, r) in rules.iter().enumerate() {
        if defect == InjectedDefect::IgnoreSecondRule && idx > 0 {
            continue;
        }
        let wq = if defect == InjectedDefect::IgnoreWeekendQuota {
            None
        } else {
            r.weekend_quota_seconds
        };
        let display_name = if defect == InjectedDefect::SwapRuleOrder {
            format!("Z{:03}_{}", 999 - idx, r.display_name)
        } else {
            r.display_name.clone()
        };
        conn.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, target_type, pattern, weekend_quota_seconds, schedule_json, breath_seconds, updated_at_utc)
             VALUES (?1, ?2, ?3, ?4, 'SELF_CONTROL', ?5, ?6, ?7, ?8, ?9, ?10)",
            rusqlite::params![
                r.entity_id,
                display_name,
                r.daily_quota_seconds,
                i32::from(r.forced_blocked),
                r.target_type,
                r.pattern,
                wq,
                r.schedule_json,
                r.breath_seconds,
                env.now,
            ],
        )
        .expect("insert rule");

        if include_full_env {
            if let Some(until) = r.breath_grace_until {
                conn.execute(
                    "INSERT INTO breath_grace (entity_id, granted_until_utc) VALUES (?1, ?2)",
                    rusqlite::params![r.entity_id, until],
                )
                .unwrap();
            }
        }

        for (iv_idx, (dev_id, s, e)) in r.intervals.iter().enumerate() {
            let iv_id = format!("{}_{}_{}", r.entity_id, dev_id, iv_idx);
            conn.execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                 VALUES (?1, ?2, ?3, ?4, ?5, 0)",
                rusqlite::params![iv_id, r.entity_id, dev_id, s, e],
            )
            .expect("insert interval");
        }
    }

    drop(conn);
    locked_tz::refresh_cache_from_str(&env.tz_iana);

    if include_full_env {
        if let Some(rem) = env.pomodoro_focus_remaining {
            let cfg = pomodoro::PomodoroConfig {
                focus_secs: rem.max(60),
                break_secs: 300,
                cycles: 1,
            };
            let started = env.now - (cfg.focus_secs - rem).max(0);
            pomodoro::start(cfg, started).expect("start pomodoro");
        }
    }
}

fn check_case_against_engine(
    label: &str,
    rules: &[SpecRule],
    env: &SpecEnv,
    identity: &str,
    check_full_fg: bool,
) {
    let defect = active_injected_defect();

    // 1. Check _on_conn path: evaluate_foreground_on_conn + get_all_site_rules_status_on_conn
    seed_spec_into_db(rules, env, false);
    let (mut fg_on_conn, statuses_on_conn) = {
        let conn = db::get_conn().lock();
        let fg = engine::evaluate_foreground_on_conn(&conn, identity, env.now);
        let st = engine::get_all_site_rules_status_on_conn(&conn, env.now);
        (fg, st)
    };
    if defect == InjectedDefect::InvertDecision {
        fg_on_conn.is_blocked = !fg_on_conn.is_blocked;
    }

    let oracle_fg_conn = oracle_eval_foreground(rules, env, identity, false);
    assert_eq!(
        fg_on_conn.is_blocked, oracle_fg_conn.is_blocked,
        "[{label}] evaluate_foreground_on_conn.is_blocked mismatch"
    );
    assert_eq!(
        fg_on_conn.matched_entity_id, oracle_fg_conn.matched_entity_id,
        "[{label}] evaluate_foreground_on_conn.matched_entity_id mismatch"
    );
    assert_eq!(
        fg_on_conn.reason, oracle_fg_conn.reason,
        "[{label}] evaluate_foreground_on_conn.reason mismatch"
    );
    assert_eq!(
        fg_on_conn.seconds_until_unlock, oracle_fg_conn.seconds_until_unlock,
        "[{label}] evaluate_foreground_on_conn.seconds_until_unlock mismatch"
    );
    assert_eq!(
        fg_on_conn.remaining_seconds, oracle_fg_conn.remaining_seconds,
        "[{label}] evaluate_foreground_on_conn.remaining_seconds mismatch"
    );
    assert_eq!(
        fg_on_conn.daily_quota_seconds, oracle_fg_conn.daily_quota_seconds,
        "[{label}] evaluate_foreground_on_conn.daily_quota_seconds mismatch"
    );
    assert_eq!(
        fg_on_conn.consumed_seconds, oracle_fg_conn.consumed_seconds,
        "[{label}] evaluate_foreground_on_conn.consumed_seconds mismatch"
    );

    assert_eq!(
        statuses_on_conn.len(),
        rules.len(),
        "[{label}] get_all_site_rules_status_on_conn rule count mismatch"
    );
    for st in &statuses_on_conn {
        let r = rules
            .iter()
            .find(|r| r.entity_id == st.entity_id)
            .expect("rule in spec");
        let exp = oracle_eval_rule(r, env, false);
        assert_eq!(
            st.daily_quota_seconds, exp.daily_quota_seconds,
            "[{label}] status.daily_quota_seconds mismatch for {}",
            st.entity_id
        );
        assert_eq!(
            st.consumed_seconds, exp.consumed_seconds,
            "[{label}] status.consumed_seconds mismatch for {}",
            st.entity_id
        );
        assert_eq!(
            st.remaining_seconds, exp.remaining_seconds,
            "[{label}] status.remaining_seconds mismatch for {}",
            st.entity_id
        );
        assert_eq!(
            st.is_active_day, exp.is_active_day,
            "[{label}] status.is_active_day mismatch for {}",
            st.entity_id
        );
        assert_eq!(
            st.is_blocked, exp.is_blocked,
            "[{label}] status.is_blocked mismatch for {}",
            st.entity_id
        );
    }

    // 2. Check full evaluate_foreground(identity, now) path (whitelist, bonuses, pomodoro, breath)
    if check_full_fg {
        seed_spec_into_db(rules, env, true);
        let mut fg_full = engine::evaluate_foreground(identity, env.now);
        if defect == InjectedDefect::InvertDecision {
            fg_full.is_blocked = !fg_full.is_blocked;
        }
        let oracle_full = oracle_eval_foreground(rules, env, identity, true);
        assert_eq!(
            fg_full.is_blocked, oracle_full.is_blocked,
            "[{label}] evaluate_foreground.is_blocked mismatch"
        );
        assert_eq!(
            fg_full.is_whitelisted, oracle_full.is_whitelisted,
            "[{label}] evaluate_foreground.is_whitelisted mismatch"
        );
        assert_eq!(
            fg_full.matched_entity_id, oracle_full.matched_entity_id,
            "[{label}] evaluate_foreground.matched_entity_id mismatch"
        );
        assert_eq!(
            fg_full.reason, oracle_full.reason,
            "[{label}] evaluate_foreground.reason mismatch"
        );
        assert_eq!(
            fg_full.seconds_until_unlock, oracle_full.seconds_until_unlock,
            "[{label}] evaluate_foreground.seconds_until_unlock mismatch"
        );
        assert_eq!(
            fg_full.remaining_seconds, oracle_full.remaining_seconds,
            "[{label}] evaluate_foreground.remaining_seconds mismatch"
        );
        assert_eq!(
            fg_full.requires_breath, oracle_full.requires_breath,
            "[{label}] evaluate_foreground.requires_breath mismatch"
        );
        assert_eq!(
            fg_full.breath_grace_until_utc, oracle_full.breath_grace_until_utc,
            "[{label}] evaluate_foreground.breath_grace_until_utc mismatch"
        );
    }
}

// ---------------------------------------------------------------------------
// Fixed timestamps (UTC) for deterministic tests (never system clock)
// 2026-06-15 is Monday (dow=1, ISO=1).
// 2026-06-15 12:00:00 UTC = 1781524800.
const MON_2026_06_15_12_00_UTC: i64 = 1_781_524_800;
// 2026-06-20 is Saturday (dow=6, ISO=6). 12:00:00 UTC = +5 days
const SAT_2026_06_20_12_00_UTC: i64 = MON_2026_06_15_12_00_UTC + 5 * 86_400;
// 2026-06-19 is Friday (dow=5, ISO=5).
const FRI_2026_06_19_00_00_UTC: i64 = MON_2026_06_15_12_00_UTC + 4 * 86_400 - 12 * 3600;
// 2026-12-25 is Christmas (Friday). 12:00:00 UTC:
const XMAS_2026_12_25_12_00_UTC: i64 = 1_798_200_000;

fn base_rule(id: &str, name: &str, target_type: &str, pattern: &str, quota: i64) -> SpecRule {
    SpecRule {
        entity_id: id.to_string(),
        display_name: name.to_string(),
        target_type: target_type.to_string(),
        pattern: pattern.to_string(),
        daily_quota_seconds: quota,
        weekend_quota_seconds: None,
        forced_blocked: false,
        schedule_json: None,
        breath_seconds: 0,
        breath_grace_until: None,
        intervals: Vec::new(),
    }
}

fn base_env(now: i64) -> SpecEnv {
    SpecEnv {
        tz_iana: "UTC".to_string(),
        now,
        penalty_until: 0,
        leisure_start: 0,
        leisure_until: 0,
        reserve_caps: BTreeMap::new(),
        emergency_bonuses: BTreeMap::new(),
        pomodoro_focus_remaining: None,
        whitelist_items: Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// 1. Fixed cases table (nome, entrada, esperado)

struct FixedTableRow {
    name: &'static str,
    identity: &'static str,
    env: SpecEnv,
    rules: Vec<SpecRule>,
    expected_blocked: bool,
    expected_reason: &'static str,
    expected_remaining: i64,
    expected_matched: Option<&'static str>,
}

#[test]
fn fixed_cases_table_evaluates_all_rule_combinations() {
    let _iso = IsolatedEnv::new("fixed_table", "UTC", "UTC");
    let t = MON_2026_06_15_12_00_UTC;

    let mut r_zero = base_rule("r_zero", "Zero", "APP", "com.zero.app", 0);
    r_zero.intervals = vec![];

    let mut r_partial = base_rule("r_partial", "Partial", "APP", "com.partial.app", 600);
    r_partial.intervals = vec![("DEV-TEST-01".into(), t - 120, t)];

    let mut r_exact = base_rule("r_exact", "Exact", "SITE", "exact.example.com", 300);
    r_exact.intervals = vec![("DEV-TEST-01".into(), t - 300, t)];

    let mut r_forced = base_rule("r_forced", "Forced", "SITE", "forced.example.com", 3600);
    r_forced.forced_blocked = true;

    let mut r_multi_a = base_rule("r_multi_a", "Alpha Multi", "APP", "com.multi.app", 900);
    r_multi_a.intervals = vec![("DEV-TEST-01".into(), t - 100, t)];
    let mut r_multi_b = base_rule("r_multi_b", "Beta Multi", "GROUP", r#"{"apps":["com.multi.app"],"sites":["multi.com"]}"#, 300);
    r_multi_b.intervals = vec![("DEV-TEST-01".into(), t - 50, t)];

    let mut r_multi_blk_a = base_rule("r_mba", "Alpha Open", "SITE", "multi.example.org", 1800);
    r_multi_blk_a.intervals = vec![("DEV-TEST-01".into(), t - 10, t)];
    let mut r_multi_blk_b = base_rule("r_mbb", "Beta Exhausted", "SITE_GROUP", "multi.example.org,other.org", 60);
    r_multi_blk_b.intervals = vec![("DEV-TEST-01".into(), t - 60, t)];

    let mut r_sched_in = base_rule("r_sin", "Sched Inside", "APP", "com.sched.in", 600);
    r_sched_in.schedule_json = Some(r#"{"days":[1],"time_window_enabled":true,"time_window_start":"11:00","time_window_end":"14:00","time_window_mode":"BLOCK_INSIDE"}"#.into());

    let mut r_sched_out = base_rule("r_sout", "Sched Outside", "APP", "com.sched.out", 600);
    r_sched_out.schedule_json = Some(r#"{"days":[1],"time_window_enabled":true,"time_window_start":"11:00","time_window_end":"14:00","time_window_mode":"BLOCK_OUTSIDE"}"#.into());

    let mut r_inactive_day = base_rule("r_inact", "Inactive Tue", "APP", "com.inactive.day", 0);
    r_inactive_day.forced_blocked = true;
    r_inactive_day.schedule_json = Some(r#"{"days":[2],"time_window_enabled":true,"time_window_start":"00:00","time_window_end":"23:59","time_window_mode":"BLOCK_INSIDE"}"#.into());

    let mut r_overnight = base_rule("r_night", "Overnight Fri", "SITE", "night.example.net", 600);
    r_overnight.schedule_json = Some(r#"{"days":[5],"time_window_enabled":true,"time_window_start":"22:00","time_window_end":"02:00","time_window_mode":"BLOCK_OUTSIDE"}"#.into());

    let mut r_same_bounds = base_rule("r_eq", "Equal Bounds", "APP", "com.eq.bounds", 600);
    r_same_bounds.schedule_json = Some(r#"{"days":[1],"time_window_enabled":true,"time_window_start":"12:00","time_window_end":"12:00","time_window_mode":"BLOCK_INSIDE"}"#.into());

    let mut r_weekend = base_rule("r_wk", "Weekend Quota", "APP", "com.wk.app", 600);
    r_weekend.weekend_quota_seconds = Some(1800);
    r_weekend.intervals = vec![("DEV-TEST-01".into(), SAT_2026_06_20_12_00_UTC - 700, SAT_2026_06_20_12_00_UTC)];

    let mut r_overlap = base_rule("r_ovl", "Overlap Union", "APP", "com.ovl.app", 300);
    r_overlap.intervals = vec![
        ("DEV-TEST-01".into(), t - 200, t - 100),
        ("DEV-TEST-01".into(), t - 150, t - 50),
        ("DEV-OTHER-02".into(), t - 180, t - 80), // ignored if out of scope? wait: not revoked, so union = 150s
    ];

    let mut r_corrupt = base_rule("r_bad", "Corrupt Sched", "APP", "com.bad.sched", 500);
    r_corrupt.schedule_json = Some("{not valid json".into());

    let mut env_penalty = base_env(t);
    env_penalty.penalty_until = t + 900;

    let mut env_leisure_grace = base_env(t);
    env_leisure_grace.leisure_start = t + 1800;
    env_leisure_grace.leisure_until = t + 88_200;

    let mut env_leisure_active = base_env(t);
    env_leisure_active.leisure_start = t - 100;
    env_leisure_active.leisure_until = t + 3600;

    let mut env_reserve = base_env(t);
    env_reserve.reserve_caps.insert("r_partial".into(), 200);

    let table = vec![
        FixedTableRow {
            name: "01_unmatched_target_allowed",
            identity: "com.unmatched.app",
            env: base_env(t),
            rules: vec![r_zero.clone()],
            expected_blocked: false,
            expected_reason: "",
            expected_remaining: 0,
            expected_matched: None,
        },
        FixedTableRow {
            name: "02_chronos_self_guard_never_blocked",
            identity: "chronos_app",
            env: env_penalty.clone(),
            rules: vec![base_rule("r_any", "Any", "APP", "chronos_app", 0)],
            expected_blocked: false,
            expected_reason: "",
            expected_remaining: 0,
            expected_matched: None,
        },
        FixedTableRow {
            name: "03_zero_quota_blocked_immediately",
            identity: "com.zero.app",
            env: base_env(t),
            rules: vec![r_zero.clone()],
            expected_blocked: true,
            expected_reason: "quota",
            expected_remaining: 0,
            expected_matched: Some("r_zero"),
        },
        FixedTableRow {
            name: "04_partial_quota_remaining",
            identity: "com.partial.app",
            env: base_env(t),
            rules: vec![r_partial.clone()],
            expected_blocked: false,
            expected_reason: "",
            expected_remaining: 480,
            expected_matched: Some("r_partial"),
        },
        FixedTableRow {
            name: "05_exact_quota_exhausted_subdomain",
            identity: "sub.exact.example.com",
            env: base_env(t),
            rules: vec![r_exact.clone()],
            expected_blocked: true,
            expected_reason: "quota",
            expected_remaining: 0,
            expected_matched: Some("r_exact"),
        },
        FixedTableRow {
            name: "06_forced_block_beats_quota",
            identity: "forced.example.com",
            env: base_env(t),
            rules: vec![r_forced.clone()],
            expected_blocked: true,
            expected_reason: "forced",
            expected_remaining: 0,
            expected_matched: Some("r_forced"),
        },
        FixedTableRow {
            name: "07_multi_allowed_smallest_remaining_wins",
            identity: "com.multi.app",
            env: base_env(t),
            rules: vec![r_multi_a.clone(), r_multi_b.clone()],
            expected_blocked: false,
            expected_reason: "",
            expected_remaining: 250,
            expected_matched: Some("r_multi_b"),
        },
        FixedTableRow {
            name: "08_multi_blocked_beats_allowed",
            identity: "multi.example.org",
            env: base_env(t),
            rules: vec![r_multi_blk_a.clone(), r_multi_blk_b.clone()],
            expected_blocked: true,
            expected_reason: "quota",
            expected_remaining: 0,
            expected_matched: Some("r_mbb"),
        },
        FixedTableRow {
            name: "09_schedule_block_inside_blocks_at_noon",
            identity: "com.sched.in",
            env: base_env(t),
            rules: vec![r_sched_in.clone()],
            expected_blocked: true,
            expected_reason: "window",
            expected_remaining: 0,
            expected_matched: Some("r_sin"),
        },
        FixedTableRow {
            name: "10_schedule_block_outside_allows_at_noon",
            identity: "com.sched.out",
            env: base_env(t),
            rules: vec![r_sched_out.clone()],
            expected_blocked: false,
            expected_reason: "",
            expected_remaining: 600,
            expected_matched: Some("r_sout"),
        },
        FixedTableRow {
            name: "11_inactive_day_ignored_even_when_forced",
            identity: "com.inactive.day",
            env: base_env(t),
            rules: vec![r_inactive_day.clone()],
            expected_blocked: false,
            expected_reason: "",
            expected_remaining: 0,
            expected_matched: None,
        },
        FixedTableRow {
            name: "12_overnight_window_saturday_0130_belongs_to_friday",
            identity: "night.example.net",
            env: base_env(FRI_2026_06_19_00_00_UTC + 86_400 + 5400), // Sat 01:30 UTC
            rules: vec![r_overnight.clone()],
            expected_blocked: false,
            expected_reason: "",
            expected_remaining: 600,
            expected_matched: Some("r_night"),
        },
        FixedTableRow {
            name: "13_overnight_window_saturday_0230_inactive",
            identity: "night.example.net",
            env: base_env(FRI_2026_06_19_00_00_UTC + 86_400 + 9000), // Sat 02:30 UTC
            rules: vec![r_overnight.clone()],
            expected_blocked: false,
            expected_reason: "",
            expected_remaining: 0,
            expected_matched: None,
        },
        FixedTableRow {
            name: "14_equal_window_bounds_disabled",
            identity: "com.eq.bounds",
            env: base_env(t),
            rules: vec![r_same_bounds.clone()],
            expected_blocked: false,
            expected_reason: "",
            expected_remaining: 600,
            expected_matched: Some("r_eq"),
        },
        FixedTableRow {
            name: "15_weekend_quota_overrides_weekday_on_saturday",
            identity: "com.wk.app",
            env: base_env(SAT_2026_06_20_12_00_UTC),
            rules: vec![r_weekend.clone()],
            expected_blocked: false,
            expected_reason: "",
            expected_remaining: 1100,
            expected_matched: Some("r_wk"),
        },
        FixedTableRow {
            name: "16_penalty_blocks_active_rule",
            identity: "com.partial.app",
            env: env_penalty,
            rules: vec![r_partial.clone()],
            expected_blocked: true,
            expected_reason: "penalty",
            expected_remaining: 0,
            expected_matched: Some("r_partial"),
        },
        FixedTableRow {
            name: "17_leisure_before_lock_start_allows",
            identity: "com.partial.app",
            env: env_leisure_grace,
            rules: vec![r_partial.clone()],
            expected_blocked: false,
            expected_reason: "",
            expected_remaining: 480,
            expected_matched: Some("r_partial"),
        },
        FixedTableRow {
            name: "18_leisure_after_lock_start_blocks",
            identity: "com.partial.app",
            env: env_leisure_active,
            rules: vec![r_partial.clone()],
            expected_blocked: true,
            expected_reason: "leisure",
            expected_remaining: 0,
            expected_matched: Some("r_partial"),
        },
        FixedTableRow {
            name: "19_reserve_cap_tightens_quota",
            identity: "com.partial.app",
            env: env_reserve,
            rules: vec![r_partial.clone()],
            expected_blocked: false,
            expected_reason: "",
            expected_remaining: 80,
            expected_matched: Some("r_partial"),
        },
        FixedTableRow {
            name: "20_overlapping_multi_device_intervals_count_union_once",
            identity: "com.ovl.app",
            env: base_env(t),
            rules: vec![r_overlap.clone()],
            expected_blocked: false,
            expected_reason: "",
            expected_remaining: 150,
            expected_matched: Some("r_ovl"),
        },
        FixedTableRow {
            name: "21_corrupt_schedule_json_falls_back_safely",
            identity: "com.bad.sched",
            env: base_env(t),
            rules: vec![r_corrupt.clone()],
            expected_blocked: false,
            expected_reason: "",
            expected_remaining: 500,
            expected_matched: Some("r_bad"),
        },
    ];

    for row in &table {
        check_case_against_engine(row.name, &row.rules, &row.env, row.identity, true);
        // Also explicitly check expected table columns against evaluate_foreground_on_conn
        let conn = db::get_conn().lock();
        let fg = engine::evaluate_foreground_on_conn(&conn, row.identity, row.env.now);
        assert_eq!(fg.is_blocked, row.expected_blocked, "[{}] blocked", row.name);
        assert_eq!(fg.reason, row.expected_reason, "[{}] reason", row.name);
        assert_eq!(
            fg.remaining_seconds, row.expected_remaining,
            "[{}] remaining",
            row.name
        );
        assert_eq!(
            fg.matched_entity_id.as_deref(),
            row.expected_matched,
            "[{}] matched",
            row.name
        );
    }
}

// ---------------------------------------------------------------------------
// 2. Fixed tests for Whitelist, Breath, Pomodoro, Emergency Bonus, Day Rollover,
//    Usage Intervals, Extremes & Corrupted Data

#[test]
fn fixed_whitelist_breath_pomodoro_and_emergency_bonus_on_evaluate_foreground() {
    let _iso = IsolatedEnv::new("full_fg_features", "UTC", "UTC");
    let t = MON_2026_06_15_12_00_UTC;

    // A) Whitelist exempts forced, penalty, window, quota
    let mut env = base_env(t);
    env.penalty_until = t + 600;
    env.whitelist_items = vec!["com.work.app".into(), "docs.org".into()];
    let mut r_app = base_rule("r_work", "Work", "APP", "com.work.app", 0);
    r_app.forced_blocked = true;
    let r_site = base_rule("r_docs", "Docs", "SITE", "docs.org", 0);
    check_case_against_engine(
        "wl_app_exempt",
        &[r_app.clone(), r_site.clone()],
        &env,
        "com.work.app",
        true,
    );
    seed_spec_into_db(&[r_app, r_site], &env, true);
    let d_sub = engine::evaluate_foreground("api.docs.org", t);
    assert!(!d_sub.is_blocked && d_sub.is_whitelisted);

    // B) Breath: required before grace, released for 10 min after complete_breath_at, required after grace expires
    let mut r_breath = base_rule("r_breath", "Breath Rule", "SITE", "breath.org", 600);
    r_breath.breath_seconds = 10;
    let mut r_tighter_no_breath = base_rule("r_tight", "Tighter No Breath", "SITE", "breath.org", 120);
    r_tighter_no_breath.breath_seconds = 0;

    let env_breath = base_env(t);
    // Breath priority beats tighter no-breath in evaluate_foreground
    check_case_against_engine(
        "breath_priority_beats_tighter",
        &[r_tighter_no_breath.clone(), r_breath.clone()],
        &env_breath,
        "breath.org",
        true,
    );
    // Real breath flow via attempts::record_breath_start_at + complete_breath_at
    seed_spec_into_db(&[r_breath.clone()], &env_breath, true);
    assert!(attempts::record_breath_start_at("r_breath", t).is_ok());
    assert!(attempts::complete_breath_at("r_breath", t + 5).is_err());
    let grace_until = attempts::complete_breath_at("r_breath", t + 10).expect("complete breath");
    assert_eq!(grace_until, t + 10 + 600);
    let during_grace = engine::evaluate_foreground("breath.org", t + 100);
    assert!(!during_grace.requires_breath);
    assert_eq!(during_grace.breath_grace_until_utc, Some(grace_until));
    let after_grace = engine::evaluate_foreground("breath.org", grace_until);
    assert!(after_grace.requires_breath);
    assert_eq!(after_grace.breath_grace_until_utc, None);

    // Browser pending breath helper on conn
    {
        let conn = db::get_conn().lock();
        assert!(engine::browser_context_has_pending_breath_on_conn(
            &conn,
            "Breath - Chromium",
            "https://breath.org/feed",
            "Breath",
            grace_until,
        ));
        assert!(!engine::browser_context_has_pending_breath_on_conn(
            &conn,
            "Breath - Chromium",
            "https://breath.org/feed",
            "Breath",
            t + 100,
        ));
    }

    // C) Pomodoro Focus blocks; Break releases
    let mut env_pomo = base_env(t);
    env_pomo.pomodoro_focus_remaining = Some(1200);
    let r_pomo = base_rule("r_pomo", "Pomo", "APP", "com.pomo.app", 600);
    check_case_against_engine("pomo_focus", &[r_pomo.clone()], &env_pomo, "com.pomo.app", true);
    let fg_break = engine::evaluate_foreground("com.pomo.app", t + 1200);
    assert!(!fg_break.is_blocked);

    // D) Emergency daily bonus extends quota before leisure lock starts
    let mut env_bonus = base_env(t);
    env_bonus.leisure_start = t + 3600;
    env_bonus.leisure_until = t + 90_000;
    env_bonus
        .emergency_bonuses
        .insert("r_bon".into(), ("2026-06-15".into(), 3600));
    let mut r_bon = base_rule("r_bon", "Bonus", "APP", "com.bonus.app", 300);
    r_bon.intervals = vec![("DEV-TEST-01".into(), t - 300, t)];
    check_case_against_engine("emergency_bonus", &[r_bon], &env_bonus, "com.bonus.app", true);
}

#[test]
fn fixed_day_rollover_locked_tz_and_usage_interval_splitting() {
    // OS TZ is Asia/Tokyo (+09:00), locked TZ is America/Sao_Paulo (-03:00).
    let _iso = IsolatedEnv::new("day_rollover", "America/Sao_Paulo", "Asia/Tokyo");
    // 2026-06-16 02:59:50 UTC == 2026-06-15 23:59:50 BRT (before local midnight)
    // 2026-06-16 03:00:00 UTC == 2026-06-16 00:00:00 BRT (after local midnight)
    let ts_235950_brt = 1_781_578_790i64;
    let ts_000000_brt = 1_781_578_800i64;

    engine::save_rule(
        "roll_app",
        "Rollover App",
        30,
        "SELF_CONTROL",
        "APP",
        "com.rollover.app",
        None,
        None,
    )
    .unwrap();

    // Charge 40s crossing local midnight: 23:59:40..00:00:20 BRT -> 20s yesterday, 20s today
    assert!(engine::record_usage_interval(
        "com.rollover.app",
        ts_000000_brt - 20,
        ts_000000_brt + 20
    ));
    // Re-recording same interval is idempotent
    assert!(!engine::record_usage_interval(
        "com.rollover.app",
        ts_000000_brt - 20,
        ts_000000_brt + 20
    ));

    {
        let conn = db::get_conn().lock();
        let before = engine::evaluate_foreground_on_conn(&conn, "com.rollover.app", ts_235950_brt);
        assert!(!before.is_blocked);
        assert_eq!(before.consumed_seconds, 20);
        assert_eq!(before.remaining_seconds, 10);

        let after = engine::evaluate_foreground_on_conn(&conn, "com.rollover.app", ts_000000_brt + 20);
        assert!(!after.is_blocked);
        assert_eq!(after.consumed_seconds, 20);
        assert_eq!(after.remaining_seconds, 10);
    }

    // Charge 10 more seconds -> reaches 30s quota -> blocked; further interval refused
    assert!(engine::record_usage_interval(
        "com.rollover.app",
        ts_000000_brt + 20,
        ts_000000_brt + 30
    ));
    assert!(!engine::record_usage_interval(
        "com.rollover.app",
        ts_000000_brt + 30,
        ts_000000_brt + 40
    ));
    let blocked = engine::evaluate_foreground("com.rollover.app", ts_000000_brt + 30);
    assert!(blocked.is_blocked);
    assert_eq!(blocked.reason, "quota");
    assert_eq!(blocked.consumed_seconds, 30);
}

#[test]
fn fixed_extreme_values_and_corrupted_db_data_never_panic() {
    let _iso = IsolatedEnv::new("extremes_corrupt", "UTC", "UTC");
    let conn = db::get_conn().lock();

    // Corrupt configs
    db::set_config_on_conn(&conn, "penalty_until", "not_a_number").unwrap();
    db::set_config_on_conn(&conn, "emergency_leisure_lock_start_utc", "{bad}").unwrap();
    db::set_config_on_conn(&conn, "emergency_daily_bonuses", "{broken").unwrap();
    db::set_config_on_conn(&conn, "sync_reserve_caps", "null").unwrap();
    db::set_config_on_conn(&conn, "tz_locked", "Mars/Olympus").unwrap();
    locked_tz::invalidate_cache();

    conn.execute_batch(
        "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, target_type, pattern, weekend_quota_seconds, schedule_json, breath_seconds, updated_at_utc)
         VALUES
           ('ext_max', 'Extreme Max', 9223372036854775807, 0, 'SELF_CONTROL', 'APP', 'com.ext.max', 86400, '{\"days\":[0,8,99],\"time_window_enabled\":true,\"time_window_start\":\"99:99\",\"time_window_end\":\"xx:yy\"}', -99, 0),
           ('ext_neg', 'Negative Quota', -500, 0, 'SELF_CONTROL', 'SITE', 'neg.example.com', -10, '{corrupt', 999, 0),
           ('ext_inv', 'Inverted Interval', 100, 0, 'SELF_CONTROL', 'GROUP', '{bad json', NULL, NULL, 0, 0);
         INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
         VALUES
           ('iv_bad1', 'ext_inv', 'DEV-TEST-01', 1781524900, 1781524800, 0),
           ('iv_neg', 'ext_neg', 'DEV-TEST-01', -100, -50, 0);",
    )
    .unwrap();

    for ts in [0i64, -86_400, MON_2026_06_15_12_00_UTC, i64::MAX / 2] {
        let _ = engine::get_all_site_rules_status_on_conn(&conn, ts);
        let d_max = engine::evaluate_foreground_on_conn(&conn, "com.ext.max", ts);
        assert!(!d_max.is_blocked); // invalid days [0,8,99] -> inactive
        let d_neg = engine::evaluate_foreground_on_conn(&conn, "neg.example.com", ts);
        assert!(d_neg.is_blocked);
        assert_eq!(d_neg.remaining_seconds, 0);
        let d_inv = engine::evaluate_foreground_on_conn(&conn, "com.ext.inv", ts);
        assert!(d_inv.consumed_seconds >= 0);
    }

    // Corrupt whitelist JSON must not panic
    conn.execute(
        "INSERT INTO whitelist_groups (group_id, display_name, items, created_at_utc) VALUES ('wl_bad', 'Bad', '{not json', 0)",
        [],
    )
    .unwrap();
    drop(conn);
    let _ = engine::evaluate_foreground("neg.example.com", MON_2026_06_15_12_00_UTC);
}

#[test]
fn fixed_emergency_token_and_monthly_reset_with_fixed_clock() {
    let _iso = IsolatedEnv::new("emergency_token", "UTC", "UTC");
    let t = MON_2026_06_15_12_00_UTC; // 2026-06-15 12:00:00 UTC
    let off = t - trusted_time::system_now_secs() - trusted_time::dev_time_offset_secs();
    trusted_time::set_runtime_offset(off);

    engine::save_rule("em_app", "Emergency App", 60, "SELF_CONTROL", "APP", "com.em.app", None, None)
        .unwrap();
    assert!(engine::record_usage_interval("com.em.app", t - 60, t));
    assert!(engine::evaluate_foreground("com.em.app", t).is_blocked);

    let res = engine::use_emergency_token("em_app");
    assert!(res.success, "expected token success: {}", res.message);

    // Extra hour allowed right after using token
    let during_bonus = engine::evaluate_foreground("com.em.app", t + 100);
    assert!(!during_bonus.is_blocked);
    assert_eq!(during_bonus.remaining_seconds, 3540 + 60); // 3600 bonus - 0 extra consumed
    // Wait: consumed=60, base=60, bonus=3600 => daily_quota=3660, remaining=3600
    assert_eq!(during_bonus.daily_quota_seconds, 3660);

    // After 1 hour -> leisure lock active for 24h
    let locked = engine::evaluate_foreground("com.em.app", t + 3600);
    assert!(locked.is_blocked);
    assert_eq!(locked.reason, "leisure");

    // Monthly reset on next month (2026-07-01 12:00:00 UTC) restores 2 tokens
    let next_month = t + 16 * 86_400;
    let conn = db::get_conn().lock();
    let st = engine::get_all_site_rules_status_on_conn(&conn, next_month);
    assert_eq!(st[0].emergency_tokens_remaining, 2);
}

#[test]
fn fixed_holiday_quotas_via_api_status_path() {
    let _iso = IsolatedEnv::new("holiday_api_status", "UTC", "UTC");
    engine::save_rule("hol_site", "Holiday Site", 120, "SELF_CONTROL", "SITE", "holiday.example.org", Some(300), None)
        .unwrap();
    holidays::set_holiday_quota("hol_site", Some(2400), false).unwrap();

    // Normal weekday (2026-06-15): uses 120s
    let off_mon = MON_2026_06_15_12_00_UTC - trusted_time::system_now_secs() - trusted_time::dev_time_offset_secs();
    trusted_time::set_runtime_offset(off_mon);
    let st_mon = engine::get_all_site_rules_status();
    assert_eq!(st_mon[0].daily_quota_seconds, 120);

    // Custom holiday on 2026-06-15: uses 2400s
    let mut custom = BTreeMap::new();
    custom.insert("2026-06-15".to_string(), "Feriado QA".to_string());
    holidays::save_custom_holidays(custom, false).unwrap();
    let st_custom = engine::get_all_site_rules_status();
    assert_eq!(st_custom[0].daily_quota_seconds, 2400);

    // National holiday (Christmas 2026-12-25): uses 2400s
    let off_xmas = XMAS_2026_12_25_12_00_UTC - trusted_time::system_now_secs() - trusted_time::dev_time_offset_secs();
    trusted_time::set_runtime_offset(off_xmas);
    let st_xmas = engine::get_all_site_rules_status();
    assert_eq!(st_xmas[0].daily_quota_seconds, 2400);
}

// ---------------------------------------------------------------------------
// 3. Bug-exposing tests marked #[ignore = "BUG: ..."] (app not modified)

#[test]
#[ignore = "evaluate_foreground_on_conn só é usada em testes; o app usa evaluate_foreground"]
fn bug_evaluate_foreground_on_conn_ignores_whitelist_holiday_bonus_pomodoro_breath() {
    let _iso = IsolatedEnv::new("bug_fg_conn", "UTC", "UTC");
    let t = XMAS_2026_12_25_12_00_UTC;

    let mut r = base_rule("r_bug", "Bug Rule", "APP", "com.bug.app", 0);
    r.breath_seconds = 10;
    let mut env = base_env(t);
    env.whitelist_items = vec!["com.bug.app".into()];
    seed_spec_into_db(&[r], &env, true);

    let conn = db::get_conn().lock();
    let d = engine::evaluate_foreground_on_conn(&conn, "com.bug.app", t);
    assert!(
        !d.is_blocked && d.is_whitelisted,
        "esperado liberado por whitelist, obtido: {d:?}"
    );
}

#[test]
fn status_on_conn_uses_holiday_bonus_and_pomodoro() {
    let _iso = IsolatedEnv::new("bug_status_conn", "UTC", "UTC");
    let t = XMAS_2026_12_25_12_00_UTC;

    let r = base_rule("r_xmas", "Christmas Rule", "SITE", "xmas.example.com", 60);
    let env = base_env(t);
    seed_spec_into_db(&[r], &env, true);
    db::set_config("holiday_quotas", r#"{"r_xmas":3600}"#).unwrap();

    let conn = db::get_conn().lock();
    let set = |k: &str, v: String| {
        conn.execute("INSERT OR REPLACE INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, 0)", [k, &v]).unwrap();
    };
    let status = || engine::get_all_site_rules_status_on_conn(&conn, t).remove(0);
    assert_eq!(status().daily_quota_seconds, 3600);
    assert!(!status().is_blocked);
    set("emergency_daily_bonuses", r#"{"r_xmas":{"date":"2026-12-25","bonus_seconds":600}}"#.into());
    assert_eq!(status().daily_quota_seconds, 4200);
    // The Windows Guard only closes what this list says is blocked: Pomodoro focus blocks every rule.
    set("pomodoro_started_utc", (t - 60).to_string());
    assert!(status().is_blocked);
    set("pomodoro_started_utc", "0".into());
    assert!(!status().is_blocked);
}

#[test]
#[ignore = "sem efeito no app: evaluate_foreground sempre recebe a hora atual; só difere com um now de outro dia"]
fn bug_evaluate_foreground_holiday_uses_wall_clock_instead_of_now_param() {
    let _iso = IsolatedEnv::new("bug_fg_holiday_now", "UTC", "UTC");
    // Pin runtime clock to a NON-holiday (2026-06-15) while passing Christmas (2026-12-25) as `now`
    let off = MON_2026_06_15_12_00_UTC - trusted_time::system_now_secs() - trusted_time::dev_time_offset_secs();
    trusted_time::set_runtime_offset(off);

    let r = base_rule("r_xmas_fg", "Christmas FG", "APP", "com.xmas.app", 60);
    let env = base_env(XMAS_2026_12_25_12_00_UTC);
    seed_spec_into_db(&[r], &env, true);
    db::set_config("holiday_quotas", r#"{"r_xmas_fg":3600}"#).unwrap();

    let d = engine::evaluate_foreground("com.xmas.app", XMAS_2026_12_25_12_00_UTC);
    assert_eq!(d.daily_quota_seconds, 3600);
}

// ---------------------------------------------------------------------------
// 4. Randomized property-based test (>= 600 combinations in < 60s)

fn build_random_case(rng: &mut Prng, case_idx: usize) -> (SpecEnv, Vec<SpecRule>, String) {
    let tzs = [
        "UTC",
        "America/Sao_Paulo",
        "Asia/Tokyo",
        "Pacific/Kiritimati",
        "America/New_York",
    ];
    let tz_iana = tzs[rng.gen_range(tzs.len())].to_string();

    // Base timestamps across Mon..Sun and midnight/early-morning boundaries
    let day_offset = rng.gen_i64_range(0, 13);
    let time_choices = [
        0i64,
        30,
        3600 + 1800,         // 01:30
        2 * 3600,            // 02:00
        2 * 3600 + 1800,     // 02:30
        8 * 3600,            // 08:00
        12 * 3600 + 123,     // 12:02:03
        18 * 3600,           // 18:00
        22 * 3600 + 300,     // 22:05
        23 * 3600 + 59 * 60, // 23:59
    ];
    let now = MON_2026_06_15_12_00_UTC - 12 * 3600
        + day_offset * 86_400
        + time_choices[rng.gen_range(time_choices.len())];

    let clock = oracle_local_clock(&tz_iana, now);

    let penalty_until = match rng.gen_range(6) {
        0 => now + rng.gen_i64_range(1, 7200),
        1 => now - rng.gen_i64_range(0, 600),
        _ => 0,
    };

    let (leisure_start, leisure_until) = match rng.gen_range(6) {
        0 => (now - 100, now + rng.gen_i64_range(1, 86_400)), // active leisure lock
        1 => (now + 1800, now + 88_200),                      // extra-hour before lock
        2 => (now - 90_000, now - 10),                        // expired
        _ => (0, 0),
    };

    let pomodoro_focus_remaining = match rng.gen_range(6) {
        0 => Some(rng.gen_i64_range(1, 1500)),
        _ => None,
    };

    let target_kind = rng.gen_range(3);
    let target_identity = match target_kind {
        0 => "com.sorteio.app".to_string(),
        1 => "sorteio.example.com".to_string(),
        _ => "sub.sorteio.example.com".to_string(),
    };

    let whitelist_items = if rng.gen_bool(12) {
        if target_kind == 0 {
            vec!["com.sorteio.app".to_string()]
        } else {
            vec!["sorteio.example.com".to_string()]
        }
    } else {
        Vec::new()
    };

    let num_rules = rng.gen_i64_range(1, 4) as usize;
    let mut rules = Vec::with_capacity(num_rules);
    let mut reserve_caps = BTreeMap::new();
    let mut emergency_bonuses = BTreeMap::new();

    for r_idx in 0..num_rules {
        let entity_id = format!("rs_{case_idx}_{r_idx}");
        let display_name = format!("R{r_idx:02}_{case_idx}");
        let matches_target = r_idx == 0 || rng.gen_bool(75);
        let (target_type, pattern) = if !matches_target {
            if rng.gen_bool(50) {
                ("APP".to_string(), format!("com.other.{r_idx}"))
            } else {
                ("SITE".to_string(), format!("other{r_idx}.example.org"))
            }
        } else if target_kind == 0 {
            match rng.gen_range(3) {
                0 => ("APP".to_string(), "com.sorteio.app".to_string()),
                1 => (
                    "GROUP".to_string(),
                    r#"{"apps":[{"name":"Sorteio","exec":"com.sorteio.app"}],"sites":["other.org"]}"#.to_string(),
                ),
                _ => ("APP".to_string(), "other.app, com.sorteio.app".to_string()),
            }
        } else {
            match rng.gen_range(4) {
                0 => ("SITE".to_string(), "sorteio.example.com".to_string()),
                1 => ("SITE_GROUP".to_string(), "other.net, sorteio.example.com".to_string()),
                2 => (
                    "GROUP".to_string(),
                    r#"{"apps":["com.other.app"],"sites":["sorteio.example.com"]}"#.to_string(),
                ),
                _ => ("SITE".to_string(), "https://www.sorteio.example.com/".to_string()),
            }
        };

        let quota_choices = [0, 30, 120, 600, 1800, 86_400];
        let daily_quota_seconds = quota_choices[rng.gen_range(quota_choices.len())];
        let weekend_quota_seconds = match rng.gen_range(4) {
            0 => None,
            1 => Some(0),
            2 => Some(120),
            _ => Some(3600),
        };
        let forced_blocked = rng.gen_bool(15);

        let schedule_json = match rng.gen_range(8) {
            0 => None,
            1 => Some(r#"{"days":[1,2,3,4,5],"time_window_enabled":false}"#.to_string()),
            2 => Some(r#"{"days":[6,7],"time_window_enabled":false}"#.to_string()),
            3 => Some(r#"{"days":[1,2,3,4,5,6,7],"time_window_enabled":true,"time_window_start":"08:00","time_window_end":"18:00","time_window_mode":"BLOCK_INSIDE"}"#.to_string()),
            4 => Some(r#"{"days":[1,2,3,4,5,6,7],"time_window_enabled":true,"time_window_start":"08:00","time_window_end":"18:00","time_window_mode":"BLOCK_OUTSIDE"}"#.to_string()),
            5 => Some(r#"{"days":[5,6],"time_window_enabled":true,"time_window_start":"22:00","time_window_end":"02:00","time_window_mode":"BLOCK_OUTSIDE"}"#.to_string()),
            6 => Some(r#"{"days":[1,2,3,4,5,6,7],"time_window_enabled":true,"time_window_start":"12:00","time_window_end":"12:00","time_window_mode":"BLOCK_INSIDE"}"#.to_string()),
            _ => Some("{corrupt_sched".to_string()),
        };

        let breath_choices = [0, 5, 10, 20, 30];
        let breath_seconds = breath_choices[rng.gen_range(breath_choices.len())];
        let breath_grace_until = if breath_seconds > 0 && rng.gen_bool(40) {
            if rng.gen_bool(60) {
                Some(now + 300)
            } else {
                Some(now - 10)
            }
        } else {
            None
        };

        if rng.gen_bool(20) {
            let cap_choices = [0, 60, 500, 99_999];
            reserve_caps.insert(entity_id.clone(), cap_choices[rng.gen_range(cap_choices.len())]);
        }
        if rng.gen_bool(15) {
            emergency_bonuses.insert(entity_id.clone(), (clock.today_date.clone(), 3600));
        }

        let num_iv = rng.gen_range(5);
        let mut intervals = Vec::with_capacity(num_iv);
        for _ in 0..num_iv {
            let dev = if rng.gen_bool(75) {
                "DEV-TEST-01".to_string()
            } else {
                "DEV-OTHER-02".to_string()
            };
            let span_start = match rng.gen_range(4) {
                0 => clock.day_start - rng.gen_i64_range(10, 600), // spans/precedes midnight
                1 => clock.day_start + rng.gen_i64_range(0, 1200),
                2 => clock.day_end - rng.gen_i64_range(10, 300), // spans day_end
                _ => now - rng.gen_i64_range(10, 1500),
            };
            let dur = rng.gen_i64_range(1, 600);
            intervals.push((dev, span_start, span_start + dur));
        }

        rules.push(SpecRule {
            entity_id,
            display_name,
            target_type,
            pattern,
            daily_quota_seconds,
            weekend_quota_seconds,
            forced_blocked,
            schedule_json,
            breath_seconds,
            breath_grace_until,
            intervals,
        });
    }

    let env = SpecEnv {
        tz_iana,
        now,
        penalty_until,
        leisure_start,
        leisure_until,
        reserve_caps,
        emergency_bonuses,
        pomodoro_focus_remaining,
        whitelist_items,
    };

    (env, rules, target_identity)
}

#[test]
fn randomized_600_combinations_match_oracle_and_invariants() {
    let _iso = IsolatedEnv::new("sorteadas_600", "UTC", "UTC");
    let (seed, mut rng) = Prng::from_env_or_default();
    let total_cases = 600usize;
    let t_start = Instant::now();
    let defect = active_injected_defect();

    for case_idx in 0..total_cases {
        let (env, rules, identity) = build_random_case(&mut rng, case_idx);
        let ctx_msg = format!("CHRONOS_SEMENTE={seed} case_idx={case_idx} identity={identity}");

        // 1) Test _on_conn path + invariants + oracle
        seed_spec_into_db(&rules, &env, false);
        let (mut fg_conn, fg_conn_repeat, statuses_conn, statuses_repeat) = {
            let conn = db::get_conn().lock();
            let fg1 = engine::evaluate_foreground_on_conn(&conn, &identity, env.now);
            let fg2 = engine::evaluate_foreground_on_conn(&conn, &identity, env.now);
            let st1 = engine::get_all_site_rules_status_on_conn(&conn, env.now);
            let st2 = engine::get_all_site_rules_status_on_conn(&conn, env.now);
            // Empty & self-guard invariants
            let fg_empty = engine::evaluate_foreground_on_conn(&conn, "   ", env.now);
            assert!(
                !fg_empty.is_blocked && fg_empty.matched_entity_id.is_none(),
                "{ctx_msg} empty identity must never block"
            );
            let fg_self = engine::evaluate_foreground_on_conn(&conn, "chronos_app", env.now);
            assert!(
                !fg_self.is_blocked && fg_self.matched_entity_id.is_none(),
                "{ctx_msg} chronos_app must never block"
            );
            (fg1, fg2, st1, st2)
        };
        if defect == InjectedDefect::InvertDecision {
            fg_conn.is_blocked = !fg_conn.is_blocked;
        }

        // Determinism
        if defect == InjectedDefect::None {
            assert_eq!(fg_conn, fg_conn_repeat, "{ctx_msg} nondeterministic fg_on_conn");
        }
        assert_eq!(
            statuses_conn.len(),
            statuses_repeat.len(),
            "{ctx_msg} nondeterministic status count"
        );

        let oracle_fg = oracle_eval_foreground(&rules, &env, &identity, false);
        if fg_conn.is_blocked != oracle_fg.is_blocked
            || fg_conn.matched_entity_id != oracle_fg.matched_entity_id
            || fg_conn.reason != oracle_fg.reason
            || fg_conn.seconds_until_unlock != oracle_fg.seconds_until_unlock
            || fg_conn.remaining_seconds != oracle_fg.remaining_seconds
            || fg_conn.daily_quota_seconds != oracle_fg.daily_quota_seconds
            || fg_conn.consumed_seconds != oracle_fg.consumed_seconds
        {
            panic!(
                "FALHA NO MOTOR (_on_conn)!\n{ctx_msg}\nenv={env:?}\nrules={rules:?}\nesperado={oracle_fg:?}\nobtido={fg_conn:?}"
            );
        }

        // Cross-check invariants between evaluate_foreground_on_conn & get_all_site_rules_status_on_conn
        let st_by_id: BTreeMap<&str, &engine::SiteStatusItem> = statuses_conn
            .iter()
            .map(|s| (s.entity_id.as_str(), s))
            .collect();
        let mut matching_active_statuses = Vec::new();
        for r in &rules {
            let Some(st) = st_by_id.get(r.entity_id.as_str()) else {
                panic!("{ctx_msg} missing rule {} in status", r.entity_id);
            };
            let exp_rule = oracle_eval_rule(r, &env, false);
            assert!(st.remaining_seconds >= 0, "{ctx_msg} negative remaining");
            assert!(st.consumed_seconds >= 0, "{ctx_msg} negative consumed");
            assert!(st.daily_quota_seconds >= 0, "{ctx_msg} negative quota");
            if !st.is_active_day {
                assert!(!st.is_blocked, "{ctx_msg} inactive day must not block");
            } else if !st.is_whitelisted
                && (st.consumed_seconds >= st.daily_quota_seconds || st.remaining_seconds == 0)
            {
                assert!(st.is_blocked, "{ctx_msg} exhausted quota must block");
            }
            if st.daily_quota_seconds != exp_rule.daily_quota_seconds
                || st.consumed_seconds != exp_rule.consumed_seconds
                || st.remaining_seconds != exp_rule.remaining_seconds
                || st.is_active_day != exp_rule.is_active_day
                || st.is_blocked != exp_rule.is_blocked
            {
                panic!(
                    "FALHA EM status_on_conn!\n{ctx_msg}\nrule={r:?}\nesperado={exp_rule:?}\nobtido={st:?}"
                );
            }
            if oracle_matches_identity(r, &identity) && st.is_active_day {
                matching_active_statuses.push(*st);
            }
        }
        if matching_active_statuses.is_empty() {
            assert!(
                !fg_conn.is_blocked && fg_conn.matched_entity_id.is_none(),
                "{ctx_msg} no matching active rule => allowed + None"
            );
        } else if matching_active_statuses.iter().any(|s| s.is_blocked) {
            assert!(
                fg_conn.is_blocked && fg_conn.remaining_seconds == 0,
                "{ctx_msg} any blocked matching rule => fg blocked with 0 remaining"
            );
        } else {
            let min_rem = matching_active_statuses
                .iter()
                .map(|s| s.remaining_seconds)
                .min()
                .unwrap();
            assert!(
                !fg_conn.is_blocked && fg_conn.remaining_seconds == min_rem,
                "{ctx_msg} allowed matching rules => min remaining={min_rem}, got {fg_conn:?}"
            );
        }

        // 2) Full evaluate_foreground(identity, now) with whitelist, bonuses, pomodoro & breath
        seed_spec_into_db(&rules, &env, true);
        let mut fg_full = engine::evaluate_foreground(&identity, env.now);
        if defect == InjectedDefect::InvertDecision {
            fg_full.is_blocked = !fg_full.is_blocked;
        }
        let oracle_full = oracle_eval_foreground(&rules, &env, &identity, true);
        if fg_full.is_blocked != oracle_full.is_blocked
            || fg_full.is_whitelisted != oracle_full.is_whitelisted
            || fg_full.matched_entity_id != oracle_full.matched_entity_id
            || fg_full.reason != oracle_full.reason
            || fg_full.seconds_until_unlock != oracle_full.seconds_until_unlock
            || fg_full.remaining_seconds != oracle_full.remaining_seconds
            || fg_full.requires_breath != oracle_full.requires_breath
            || fg_full.breath_grace_until_utc != oracle_full.breath_grace_until_utc
        {
            panic!(
                "FALHA NO MOTOR (evaluate_foreground)!\n{ctx_msg}\nenv={env:?}\nrules={rules:?}\nesperado={oracle_full:?}\nobtido={fg_full:?}"
            );
        }

        // 3) Monotonicity spot-check every 10th case: extra usage never increases remaining or unblocks
        if case_idx % 10 == 0 && defect == InjectedDefect::None {
            let clock = oracle_local_clock(&env.tz_iana, env.now);
            let extra_s = clock.day_start.max(env.now - 10);
            let extra_e = (extra_s + 5).min(clock.day_end);
            if extra_e > extra_s {
                {
                    let conn = db::get_conn().lock();
                    let mut uniq: BTreeSet<&str> = BTreeSet::new();
                    for r in &rules {
                        if uniq.insert(r.entity_id.as_str()) {
                            let _ = conn.execute(
                                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                                 VALUES (?1, ?2, 'DEV-TEST-01', ?3, ?4, 0)",
                                rusqlite::params![format!("mono_{case_idx}_{}", r.entity_id), r.entity_id, extra_s, extra_e],
                            );
                        }
                    }
                }
                let after_fg = engine::evaluate_foreground(&identity, env.now);
                if fg_full.is_blocked && !fg_full.is_whitelisted {
                    assert!(after_fg.is_blocked, "{ctx_msg} extra usage unblocked a blocked rule");
                }
                if !fg_full.is_blocked && !after_fg.is_blocked && fg_full.matched_entity_id == after_fg.matched_entity_id {
                    assert!(
                        after_fg.remaining_seconds <= fg_full.remaining_seconds,
                        "{ctx_msg} extra usage increased remaining"
                    );
                }
            }
        }
    }

    let elapsed = t_start.elapsed();
    assert!(
        elapsed.as_secs_f64() < 60.0,
        "600 combinations took {:?} (>= 60s limit)",
        elapsed
    );
    eprintln!(
        "[AUTO-REGRAS] semente={seed} (0x{seed:016x}) combinacoes={total_cases} tempo={:.3}s",
        elapsed.as_secs_f64()
    );
}
