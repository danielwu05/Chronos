use std::collections::BTreeSet;
use std::path::PathBuf;

use parking_lot::Mutex;

use crate::{db, engine, trusted_time};

const ANDROID_CLOCK_STATE_KEY: &str = "android_clock_state";
static ANDROID_CLOCK_STATE: Mutex<Option<trusted_time::ClockState>> = Mutex::new(None);

#[derive(Debug, Clone)]
pub struct AndroidClockSyncResult {
    pub trusted_now_utc: i64,
    pub offset_seconds: i64,
    pub clock_tamper_detected: bool,
    pub event_detail: Option<String>,
}

/// Returns the private `<app_data_dir>/tamper.log` path derived from the open DB path.
pub(crate) fn tamper_log_path() -> Option<PathBuf> {
    // Sem pegar a trava do banco: é chamado de dentro de `with_conn` (rodada da nuvem, pareamento)
    // e pedir a trava de novo travava o app inteiro na tela de carregamento.
    db::db_file_path()
        .and_then(|p| p.parent().map(|dir| dir.join("tamper.log")))
        .or_else(|| Some(crate::profile::data_dir().join("tamper.log")))
}

pub(crate) fn rules_snapshot_path() -> Option<PathBuf> {
    tamper_log_path().and_then(|p| p.parent().map(|dir| dir.join("rules_snapshot.json")))
}

static ANDROID_SNAPSHOT_FILE_LOCK: Mutex<()> = Mutex::new(());
static ANDROID_SNAPSHOT_TMP_SEQ: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(1);

pub fn sync_android_rules_snapshot_to_path_with<F>(
    path: &std::path::Path,
    snapshot: &crate::rules_snapshot::RulesSnapshot,
    write_tmp_fn: F,
) -> Result<bool, String>
where
    F: FnOnce(&std::path::Path, &[u8]) -> std::io::Result<()>,
{
    let _guard = ANDROID_SNAPSHOT_FILE_LOCK.lock();
    if path.is_file() {
        if let Ok(raw) = std::fs::read_to_string(path) {
            if let Ok(existing) = crate::rules_snapshot::RulesSnapshot::from_json(&raw) {
                if crate::rules_snapshot::rules_snapshots_match_content(&existing, snapshot) {
                    return Ok(false);
                }
            }
        }
    }
    let Some(parent) = path.parent() else {
        return Err("caminho inválido para rules_snapshot.json".to_string());
    };
    std::fs::create_dir_all(parent)
        .map_err(|e| format!("falha ao criar pasta {}: {e}", parent.display()))?;
    let json = snapshot.to_json()?;
    let seq = ANDROID_SNAPSHOT_TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp_path = parent.join(format!(
        "rules_snapshot.json.{}.{seq}.tmp",
        std::process::id()
    ));
    if let Err(e) = write_tmp_fn(&tmp_path, json.as_bytes()) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("falha ao gravar {}: {e}", tmp_path.display()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o600));
    }
    if let Err(e) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("falha ao substituir {}: {e}", path.display()));
    }
    Ok(true)
}

#[flutter_rust_bridge::frb(ignore)]
pub fn sync_android_rules_snapshot_to_path(
    path: &std::path::Path,
    conn: &rusqlite::Connection,
    now_utc: i64,
) -> Result<bool, String> {
    let snapshot = crate::rules_snapshot::snapshot_from_conn_at(conn, now_utc);
    sync_android_rules_snapshot_to_path_with(path, &snapshot, |tmp, bytes| {
        std::fs::write(tmp, bytes)
    })
}

#[cfg(target_os = "android")]
pub(crate) fn sync_android_rules_snapshot_from_snapshot(
    snapshot: &crate::rules_snapshot::RulesSnapshot,
) {
    let Some(path) = rules_snapshot_path() else {
        return;
    };
    if let Err(e) = sync_android_rules_snapshot_to_path_with(&path, snapshot, |tmp, bytes| {
        std::fs::write(tmp, bytes)
    }) {
        eprintln!("[android-snapshot] aviso ao gravar cópia de regras: {e}");
    }
}

#[flutter_rust_bridge::frb(ignore)]
pub fn load_snapshot_from_android_for_corrupt_db_with(
    path: &std::path::Path,
    protection: &str,
) -> bool {
    if !crate::rules_snapshot::check_protection_allows_degraded_load(
        protection,
        "armazenamento Android",
    ) {
        return false;
    }
    let json = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            crate::rules_snapshot::clear_loaded_rules_snapshot();
            crate::rules_snapshot::record_degraded_load_log(format!(
                "[db-corrupt] proteção={protection}, mas não foi possível ler {}: {e}; seguindo sem bloqueio degradado",
                path.display()
            ));
            return false;
        }
    };
    match crate::rules_snapshot::load_rules_snapshot_json(&json) {
        Ok(()) => {
            let rule_count = crate::rules_snapshot::loaded_rules_snapshot()
                .map(|s| s.rules.len())
                .unwrap_or(0);
            crate::rules_snapshot::record_degraded_load_log(format!(
                "[db-corrupt] snapshot Android carregado em modo degradado (proteção={protection}, regras={rule_count})"
            ));
            true
        }
        Err(e) => {
            crate::rules_snapshot::clear_loaded_rules_snapshot();
            crate::rules_snapshot::record_degraded_load_log(format!(
                "[db-corrupt] proteção={protection}, mas {} está inválido ({e}); seguindo sem bloqueio degradado",
                path.display()
            ));
            false
        }
    }
}

pub fn load_snapshot_from_android_for_corrupt_db() -> bool {
    let protection = crate::protection_state_outside_db();
    let Some(path) = rules_snapshot_path() else {
        if crate::rules_snapshot::check_protection_allows_degraded_load(
            &protection,
            "armazenamento Android",
        ) {
            crate::rules_snapshot::clear_loaded_rules_snapshot();
            crate::rules_snapshot::record_degraded_load_log(format!(
                "[db-corrupt] proteção={protection}, mas caminho de rules_snapshot.json está indisponível; seguindo sem bloqueio degradado"
            ));
        }
        return false;
    };
    load_snapshot_from_android_for_corrupt_db_with(&path, &protection)
}

fn next_local_midnight(now: i64) -> i64 {
    crate::locked_tz::day_bounds(now).1
}

pub(crate) fn append_android_tamper_log(at_utc: i64, kind: &str, detail: &str) -> bool {
    if let Some(path) = tamper_log_path() {
        return crate::vault::log_tamper_to(&path, at_utc, kind, detail);
    }
    false
}

/// Syncs `trusted_time` on Android using `SystemClock.elapsedRealtime()` (ms)
/// as the monotonic reference, detecting and compensating wall-clock jumps.
pub fn sync_android_trusted_clock(
    elapsed_realtime_ms: i64,
    wall_now_secs: Option<i64>,
    boot_count: Option<i64>,
) -> AndroidClockSyncResult {
    let wall = wall_now_secs.unwrap_or_else(trusted_time::system_now_secs);
    let boot_id = boot_count
        .filter(|&c| c >= 0)
        .map(|c| format!("android_boot_{c}"))
        .unwrap_or_else(|| "android".to_string());

    let db_prev = if db::try_get_conn().is_some() {
        db::get_config(ANDROID_CLOCK_STATE_KEY)
            .and_then(|raw| serde_json::from_str::<trusted_time::ClockState>(&raw).ok())
    } else {
        None
    };
    let prev = db_prev
        .or_else(|| ANDROID_CLOCK_STATE.lock().clone())
        .unwrap_or_default();

    let (next, event) = trusted_time::advance_monotonic(&prev, &boot_id, wall, elapsed_realtime_ms);
    trusted_time::set_runtime_offset(next.offset);
    *ANDROID_CLOCK_STATE.lock() = Some(next.clone());

    if db::try_get_conn().is_some() {
        if let Ok(json) = serde_json::to_string(&next) {
            let _ = db::set_config(ANDROID_CLOCK_STATE_KEY, &json);
        }
    }

    let trusted_now = wall + next.offset;
    let clock_tamper_detected = event.is_some();
    if let Some(ref detail) = event {
        let _ = append_android_tamper_log(trusted_now, "clock_changed", detail);
        if db::try_get_conn().is_some() {
            let _ = db::bump_state_revision();
        }
    }

    AndroidClockSyncResult {
        trusted_now_utc: trusted_now,
        offset_seconds: next.offset,
        clock_tamper_detected,
        event_detail: event,
    }
}

/// Records the OS-reported IANA timezone ID from Kotlin (`TimeZone.getDefault().id`)
/// so Android timezone change detection does not rely on cached `jiff::TimeZone::try_system()`.
#[flutter_rust_bridge::frb(sync)]
pub fn set_android_system_timezone(iana: String) {
    let trimmed = iana.trim();
    if !trimmed.is_empty() {
        crate::locked_tz::set_android_system_tz_iana(Some(trimmed));
    }
}

/// Warms `locked_tz` and compares the OS timezone offset reported by Dart/Android
/// against the locked timezone's offset (without mutating `TZ` or calling `tzset`).
/// Returns `true` when the reported OS offset differs from the locked timezone offset.
#[flutter_rust_bridge::frb(sync)]
pub fn sync_local_timezone_offset(offset_seconds: i64) -> bool {
    let locked = crate::locked_tz::locked_tz();
    let _ = crate::locked_tz::check_and_handle_system_tz_change(trusted_time::now_secs());
    let now = trusted_time::system_now_secs();
    jiff::Timestamp::from_second(now)
        .map(|ts| i64::from(locked.to_offset(ts).seconds()) != offset_seconds)
        .unwrap_or(false)
}

/// Called when Android broadcasts `ACTION_TIME_CHANGED` or `ACTION_TIMEZONE_CHANGED`.
/// Re-syncs the monotonic clock and bumps state revision so schedules re-evaluate.
pub fn notify_android_time_changed(
    elapsed_realtime_ms: i64,
    wall_now_secs: Option<i64>,
    boot_count: Option<i64>,
) -> AndroidClockSyncResult {
    notify_android_time_changed_with_logger(
        elapsed_realtime_ms,
        wall_now_secs,
        boot_count,
        crate::log_tamper_platform,
    )
}

#[flutter_rust_bridge::frb(ignore)]
pub(crate) fn notify_android_time_changed_with_logger(
    elapsed_realtime_ms: i64,
    wall_now_secs: Option<i64>,
    boot_count: Option<i64>,
    log_tamper: impl FnOnce(&str, &str) -> bool,
) -> AndroidClockSyncResult {
    crate::platform::android_log_tz(&format!(
        "rust notify_android_time_changed elapsed={elapsed_realtime_ms} wall={wall_now_secs:?} boot={boot_count:?}"
    ));
    let res = sync_android_trusted_clock(elapsed_realtime_ms, wall_now_secs, boot_count);
    crate::locked_tz::invalidate_system_tz_cache();
    let _ = crate::locked_tz::check_and_handle_system_tz_change_with(
        res.trusted_now_utc,
        crate::locked_tz::system_tz_name,
        crate::locked_tz::is_tz_change_protected(),
        log_tamper,
    );
    if db::try_get_conn().is_some() {
        let _ = db::bump_state_revision();
    }
    res
}

/// Applies the engine's tamper penalty (`penalty_until = next local midnight`) when
/// `tamper_reaction == "restore_penalty"`. Returns `true` if a penalty was applied.
pub fn apply_android_tamper_penalty() -> bool {
    if db::try_get_conn().is_none() || engine::tamper_reaction() != "restore_penalty" {
        return false;
    }
    let now = trusted_time::now_secs();
    let until = next_local_midnight(now);
    let existing = db::get_config("penalty_until")
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(0);
    let final_until = existing.max(until);
    if db::set_config("penalty_until", &final_until.to_string()).is_ok() {
        let _ = db::bump_state_revision();
        return true;
    }
    false
}

/// Records an Android anti-cheat tamper event in `tamper.log` and optionally applies
/// the engine penalty if `tamper_reaction == "restore_penalty"`.
pub fn record_android_tamper_event(
    kind: String,
    detail: String,
    apply_penalty_if_configured: bool,
) -> bool {
    let now = trusted_time::now_secs();
    let logged = append_android_tamper_log(now, &kind, &detail);
    let penalized = if apply_penalty_if_configured {
        apply_android_tamper_penalty()
    } else {
        false
    };
    if logged && !penalized && db::try_get_conn().is_some() {
        let _ = db::bump_state_revision();
    }
    logged || penalized
}

/// Returns all normalized domains currently blocked by the Chronos engine
/// (forced blocks, schedules, Pomodoro Focus, tamper penalties, leisure locks,
/// or exhausted daily quotas), excluding any whitelisted rule or domain.
///
/// Used by Android's DNS-only `ChronosDnsVpnService`.
pub fn get_dns_blocked_domains() -> Vec<String> {
    if db::try_get_conn().is_none() && crate::rules_snapshot::loaded_rules_snapshot().is_none() {
        return Vec::new();
    }

    let wl_groups = db::get_all_whitelist_groups();
    let statuses = engine::get_all_site_rules_status();
    let mut blocked = BTreeSet::new();

    for status in statuses {
        if !status.is_blocked {
            continue;
        }
        if db::is_item_in_whitelist_groups(&wl_groups, &status.entity_id) {
            continue;
        }
        for host in engine::extract_site_hosts_from_rule(
            &status.entity_id,
            &status.target_type,
            &status.pattern,
        ) {
            if !db::is_item_in_whitelist_groups(&wl_groups, &host) {
                blocked.insert(host);
            }
        }
    }

    blocked.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn get_dns_blocked_domains_collects_only_blocked_non_whitelisted_site_hosts() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir().join(format!("chronos_android_dns_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&db_file);
        db::init_db(db_file.to_str().unwrap()).expect("init temp db");

        // Blocked SITE rule -> included (normalized without scheme/www/path)
        engine::save_rule(
            "yt_web",
            "YouTube",
            600,
            "SELF_CONTROL",
            "SITE",
            "https://www.youtube.com/",
            None,
            None,
        )
        .unwrap();
        engine::toggle_entity_block("yt_web", true).unwrap();

        // Allowed SITE rule -> excluded
        engine::save_rule(
            "wiki",
            "Wikipedia",
            3600,
            "SELF_CONTROL",
            "SITE",
            "wikipedia.org",
            None,
            None,
        )
        .unwrap();

        // Blocked GROUP rule -> extracts sites only, never Android app package names
        engine::save_rule(
            "social",
            "Redes Sociais",
            600,
            "SELF_CONTROL",
            "GROUP",
            r#"{"apps":[{"name":"Instagram","exec":"com.instagram.android"}],"sites":["instagram.com","tiktok.com/foryou"]}"#,
            None,
            None,
        )
        .unwrap();
        engine::toggle_entity_block("social", true).unwrap();

        // Blocked APP-only rule -> excluded
        engine::save_rule(
            "games",
            "Jogos",
            600,
            "SELF_CONTROL",
            "APP",
            "com.supercell.clashroyale",
            None,
            None,
        )
        .unwrap();
        engine::toggle_entity_block("games", true).unwrap();

        // Whitelisted domain -> excluded even inside a blocked SITE_GROUP
        engine::save_rule(
            "news",
            "News",
            600,
            "SELF_CONTROL",
            "SITE_GROUP",
            "reddit.com, docs.rust-lang.org",
            None,
            None,
        )
        .unwrap();
        engine::toggle_entity_block("news", true).unwrap();
        db::save_whitelist_group(
            "wl_dev",
            "Dev",
            r#"{"apps":[],"sites":["docs.rust-lang.org"]}"#,
        )
        .unwrap();

        let domains = get_dns_blocked_domains();
        assert_eq!(
            domains,
            vec![
                "instagram.com".to_string(),
                "reddit.com".to_string(),
                "youtube.com".to_string(),
            ]
        );

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn tamper_log_path_does_not_take_the_db_lock() {
        // Regressão: a rodada da nuvem grava o tamper segurando a trava do banco (`with_conn`); o
        // caminho do tamper.log pegava a mesma trava de novo e o app travava no carregamento.
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("chronos_android_lock_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let db_file = dir.join("chronos.db");
        db::init_db(db_file.to_str().unwrap()).expect("init temp db");
        let _held = db::get_conn().lock();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(tamper_log_path());
        });
        let got = rx
            .recv_timeout(std::time::Duration::from_secs(3))
            .expect("tamper_log_path travou esperando a trava do banco");
        assert_eq!(got, Some(dir.join("tamper.log")));
    }

    #[test]
    fn android_trusted_clock_and_tamper_penalty_work_end_to_end() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("chronos_android_a4a_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let db_file = dir.join("chronos.db");
        let _ = std::fs::remove_file(&db_file);
        db::init_db(db_file.to_str().unwrap()).expect("init temp db");

        // Reset clock & penalty state cleanly regardless of test execution order
        trusted_time::clear_runtime_offset();
        *ANDROID_CLOCK_STATE.lock() = None;
        let _ = db::set_config(ANDROID_CLOCK_STATE_KEY, "");
        let _ = db::set_config("penalty_until", "0");
        let _ = db::set_config("tamper_reaction", "restore");
        if let Some(log_path) = tamper_log_path() {
            let _ = std::fs::remove_file(log_path);
        }

        // 1. Initial sync sets monotonic baseline
        let r0 = sync_android_trusted_clock(50_000, Some(1_750_000_000), Some(1));
        assert!(!r0.clock_tamper_detected);
        assert_eq!(r0.offset_seconds, 0);
        assert_eq!(r0.trusted_now_utc, 1_750_000_000);

        // 2. Timezone change keeps UTC wall clock consistent -> no tamper, revision bumped
        let rev_before = db::get_state_revision();
        let r_tz = notify_android_time_changed(110_000, Some(1_750_000_060), Some(1));
        assert!(!r_tz.clock_tamper_detected);
        assert_eq!(r_tz.offset_seconds, 0);
        assert!(db::get_state_revision() > rev_before);

        // 3. Manual clock jump backward by 2 hours while elapsedRealtime advanced 10 s
        let r_jump = notify_android_time_changed(120_000, Some(1_750_000_070 - 7_200), Some(1));
        assert!(r_jump.clock_tamper_detected);
        assert_eq!(r_jump.offset_seconds, 7_200);
        assert_eq!(r_jump.trusted_now_utc, 1_750_000_070);
        assert_eq!(trusted_time::offset_secs(), 7_200);
        assert!(r_jump.event_detail.unwrap_or_default().contains("atrasado"));

        let log_path = tamper_log_path().expect("tamper.log path next to db");
        let events = crate::vault::read_tamper_events_from(&log_path, 10);
        assert!(events.iter().any(|e| e.kind == "clock_changed"));

        // 4. Tamper event with reaction = "restore" logs event without penalty
        assert!(record_android_tamper_event(
            "accessibility_disabled".to_string(),
            "Acessibilidade desligada".to_string(),
            false,
        ));
        assert!(!engine::penalty_active(trusted_time::now_secs()));

        // 5. On return with reaction = "restore_penalty", motor penalty activates
        engine::set_tamper_reaction("restore_penalty").unwrap();
        assert!(apply_android_tamper_penalty());
        assert!(engine::penalty_active(trusted_time::now_secs()));

        let events_after = crate::vault::read_tamper_events_from(&log_path, 10);
        assert!(events_after.iter().any(|e| e.kind == "accessibility_disabled"));

        // 6. sync_local_timezone_offset compares OS offset against locked_tz without mutating TZ
        #[cfg(unix)]
        {
            let prev_tz = std::env::var_os("TZ");
            db::set_config(crate::locked_tz::CONFIG_KEY, "America/Sao_Paulo").unwrap();
            let sp = jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap();
            crate::locked_tz::set_cache_for_test(sp.clone());
            std::env::set_var("TZ", "Europe/Lisbon");
            let sp_offset = jiff::Timestamp::from_second(trusted_time::system_now_secs())
                .map(|ts| i64::from(sp.to_offset(ts).seconds()))
                .unwrap_or(-10_800);
            assert!(!sync_local_timezone_offset(sp_offset));
            assert!(sync_local_timezone_offset(sp_offset + 3600));
            assert_eq!(
                std::env::var_os("TZ").as_deref(),
                Some(std::ffi::OsStr::new("Europe/Lisbon"))
            );
            match prev_tz {
                Some(v) => std::env::set_var("TZ", v),
                None => std::env::remove_var("TZ"),
            }
            extern "C" {
                fn tzset();
            }
            unsafe {
                tzset();
            }
        }

        // Cleanup
        crate::locked_tz::invalidate_cache();
        trusted_time::clear_runtime_offset();
        *ANDROID_CLOCK_STATE.lock() = None;
        let _ = db::set_config(ANDROID_CLOCK_STATE_KEY, "");
        let _ = db::set_config("penalty_until", "0");
        let _ = db::set_config("tamper_reaction", "restore");
        let _ = std::fs::remove_dir_all(&dir);
    }

    struct E3b4Cleanup(std::path::PathBuf);
    impl Drop for E3b4Cleanup {
        fn drop(&mut self) {
            crate::rules_snapshot::clear_loaded_rules_snapshot();
            crate::profile::clear_app_data_dir_for_test();
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn make_e3b4_dir(label: &str) -> (std::path::PathBuf, E3b4Cleanup) {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "chronos_e3b4_{label}_{}_{}",
            std::process::id(),
            nanos
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let cleanup = E3b4Cleanup(dir.clone());
        (dir, cleanup)
    }

    #[test]
    fn e3b4_1_rule_change_writes_snapshot_unchanged_skips_and_atomic_write_preserves_old() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::rules_snapshot::clear_loaded_rules_snapshot();
        let (dir, _cleanup) = make_e3b4_dir("t1");
        let db_file = dir.join("chronos.db");
        db::init_db(db_file.to_str().unwrap()).expect("init temp db");

        let expected_path = tamper_log_path()
            .unwrap()
            .parent()
            .unwrap()
            .join("rules_snapshot.json");
        assert_eq!(rules_snapshot_path(), Some(expected_path.clone()));

        engine::save_rule(
            "r_app",
            "App Bloqueado",
            0,
            "SELF_CONTROL",
            "APP",
            "com.blocked.app",
            None,
            None,
        )
        .unwrap();
        engine::toggle_entity_block("r_app", true).unwrap();
        db::save_whitelist_group("wl1", "Permitidos", "wikipedia.org").unwrap();
        db::set_config("anti_cheat_mode", "CHALLENGE").unwrap();

        let now = 1_750_000_000;
        let expected_snap = {
            let conn = db::get_conn().lock();
            let wrote = sync_android_rules_snapshot_to_path(&expected_path, &conn, now)
                .expect("write initial snapshot");
            assert!(wrote, "initial snapshot must be written");
            crate::rules_snapshot::snapshot_from_conn_at(&conn, now)
        };

        let raw_first = std::fs::read_to_string(&expected_path).expect("read snapshot file");
        let parsed_first = crate::rules_snapshot::RulesSnapshot::from_json(&raw_first).unwrap();
        assert_eq!(parsed_first, expected_snap);

        // Unchanged DB must NOT rewrite the file even at a newer timestamp
        {
            let conn = db::get_conn().lock();
            let wrote_again = sync_android_rules_snapshot_to_path(&expected_path, &conn, now + 60)
                .expect("unchanged sync ok");
            assert!(!wrote_again, "unchanged snapshot must not rewrite file");
        }
        assert_eq!(std::fs::read_to_string(&expected_path).unwrap(), raw_first);

        // Rule change updates the persisted snapshot
        engine::save_rule(
            "r_site",
            "Site Bloqueado",
            1800,
            "SELF_CONTROL",
            "SITE",
            "reddit.com",
            None,
            None,
        )
        .unwrap();
        let updated_snap = {
            let conn = db::get_conn().lock();
            let wrote_updated =
                sync_android_rules_snapshot_to_path(&expected_path, &conn, now + 120)
                    .expect("updated snapshot write");
            assert!(wrote_updated, "changed rules must update snapshot file");
            crate::rules_snapshot::snapshot_from_conn_at(&conn, now + 120)
        };
        let raw_updated = std::fs::read_to_string(&expected_path).unwrap();
        let parsed_updated = crate::rules_snapshot::RulesSnapshot::from_json(&raw_updated).unwrap();
        assert_eq!(parsed_updated, updated_snap);

        // Atomic write failure preserves previous valid file and leaves no .tmp file behind
        let mut mutated_snap = updated_snap.clone();
        mutated_snap.penalty_until = now + 9999;
        let fail_res =
            sync_android_rules_snapshot_to_path_with(&expected_path, &mutated_snap, |tmp, _| {
                std::fs::write(tmp, b"{partial-corrupt")?;
                Err(std::io::Error::other("simulated write failure"))
            });
        assert!(fail_res.is_err());
        assert_eq!(std::fs::read_to_string(&expected_path).unwrap(), raw_updated);
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "temp file must be cleaned up on failure");
    }

    #[test]
    fn e3b4_2_corrupt_db_with_ab_and_snapshot_loads_and_enforces_half_quota() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::rules_snapshot::clear_loaded_rules_snapshot();
        let (dir, _cleanup) = make_e3b4_dir("t2");
        let db_file = dir.join("chronos.db");
        db::init_db(db_file.to_str().unwrap()).expect("init temp db");

        engine::save_rule(
            "r_app_total",
            "App Total",
            0,
            "SELF_CONTROL",
            "APP",
            "com.blocked.app",
            None,
            None,
        )
        .unwrap();
        engine::toggle_entity_block("r_app_total", true).unwrap();
        engine::save_rule(
            "r_site_total",
            "Site Total",
            0,
            "SELF_CONTROL",
            "SITE",
            "blocked.example.com",
            None,
            None,
        )
        .unwrap();
        engine::toggle_entity_block("r_site_total", true).unwrap();
        engine::save_rule(
            "r_app_quota",
            "App Cota",
            3600,
            "SELF_CONTROL",
            "APP",
            "com.quota.app",
            None,
            None,
        )
        .unwrap();
        db::set_config("anti_cheat_mode", "CHALLENGE").unwrap();

        let snap_path = dir.join("rules_snapshot.json");
        let now = 1_750_000_000;
        {
            let conn = db::get_conn().lock();
            assert!(sync_android_rules_snapshot_to_path(&snap_path, &conn, now).unwrap());
        }

        // Corrupt the DB file and simulate DB unavailable
        std::fs::write(&db_file, b"corrupted-sqlite-header").unwrap();
        let _absent = db::DbAbsentGuard::new();
        crate::rules_snapshot::clear_loaded_rules_snapshot();

        assert!(load_snapshot_from_android_for_corrupt_db_with(&snap_path, "ab:0"));
        assert!(crate::rules_snapshot::loaded_rules_snapshot().is_some());

        // App total rule -> blocked
        let app_dec = engine::evaluate_foreground("com.blocked.app", now);
        assert!(app_dec.is_blocked);

        // Site total rule -> in DNS blocked domains and site status
        let dns = get_dns_blocked_domains();
        assert!(dns.contains(&"blocked.example.com".to_string()), "dns={dns:?}");

        // Quota 3600s -> halved to 1800s in degraded mode and counts in memory without DB
        let q0 = engine::evaluate_foreground("com.quota.app", now);
        assert!(!q0.is_blocked);
        assert_eq!(q0.daily_quota_seconds, 1800);
        assert!(engine::record_usage_interval("com.quota.app", now, now + 1800));
        let q_exhausted = engine::evaluate_foreground("com.quota.app", now + 1800);
        assert!(q_exhausted.is_blocked);
        assert_eq!(q_exhausted.reason, "quota");

        // Corrupt file on disk was never touched
        assert_eq!(std::fs::read(&db_file).unwrap(), b"corrupted-sqlite-header");

        // Restoring/reinitializing DB discards the in-memory degraded copy
        drop(_absent);
        db::init_db(db_file.with_file_name("restored.db").to_str().unwrap()).unwrap();
        assert!(crate::rules_snapshot::loaded_rules_snapshot().is_none());
    }

    #[test]
    fn e3b4_5_missing_or_corrupt_snapshot_logs_and_does_not_block() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::rules_snapshot::clear_loaded_rules_snapshot();
        let (dir, _cleanup) = make_e3b4_dir("t5");
        let _absent = db::DbAbsentGuard::new();

        // Missing file
        let missing = dir.join("rules_snapshot.json");
        assert!(!load_snapshot_from_android_for_corrupt_db_with(&missing, "ab:0"));
        assert!(crate::rules_snapshot::loaded_rules_snapshot().is_none());
        let log1 = crate::rules_snapshot::last_degraded_load_log().expect("missing file logged");
        assert!(log1.contains("rules_snapshot.json"));
        assert!(!engine::evaluate_foreground("com.blocked.app", 1_750_000_000).is_blocked);
        assert!(get_dns_blocked_domains().is_empty());

        // Corrupt JSON file
        std::fs::write(&missing, b"{invalid-json").unwrap();
        assert!(!load_snapshot_from_android_for_corrupt_db_with(&missing, "parental"));
        assert!(crate::rules_snapshot::loaded_rules_snapshot().is_none());
        let log2 = crate::rules_snapshot::last_degraded_load_log().expect("corrupt file logged");
        assert!(log2.contains("inválido") || log2.contains("rules_snapshot.json"));
    }

    #[test]
    fn e3b4_6_without_protection_does_not_load_snapshot() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::rules_snapshot::clear_loaded_rules_snapshot();
        let (dir, _cleanup) = make_e3b4_dir("t6");
        let db_file = dir.join("chronos.db");
        db::init_db(db_file.to_str().unwrap()).expect("init temp db");
        engine::save_rule(
            "r_app",
            "App",
            0,
            "SELF_CONTROL",
            "APP",
            "com.blocked.app",
            None,
            None,
        )
        .unwrap();
        engine::toggle_entity_block("r_app", true).unwrap();
        let snap_path = dir.join("rules_snapshot.json");
        {
            let conn = db::get_conn().lock();
            sync_android_rules_snapshot_to_path(&snap_path, &conn, 1_750_000_000).unwrap();
        }

        let _absent = db::DbAbsentGuard::new();
        assert!(!load_snapshot_from_android_for_corrupt_db_with(&snap_path, "none"));
        assert!(crate::rules_snapshot::loaded_rules_snapshot().is_none());
        let log = crate::rules_snapshot::last_degraded_load_log().expect("none protection logged");
        assert!(log.contains("none"));
    }

    #[cfg(unix)]
    #[test]
    fn tz_lock_e3a_4_next_local_midnight_follows_locked_tz() {
        extern "C" {
            fn tzset();
        }
        struct TzGuard(Option<std::ffi::OsString>);
        impl Drop for TzGuard {
            fn drop(&mut self) {
                extern "C" {
                    fn tzset();
                }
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
        let prev_tz = std::env::var_os("TZ");
        let _tz_guard = TzGuard(prev_tz);
        std::env::set_var("TZ", "Europe/Lisbon");
        unsafe {
            tzset();
        }

        db::init_db(":memory:").unwrap();
        db::set_config(crate::locked_tz::CONFIG_KEY, "America/Sao_Paulo").unwrap();
        crate::locked_tz::set_cache_for_test(
            jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap(),
        );

        // 2026-12-07 21:30 SP (-03:00) = 2026-12-08 00:30 UTC (00:30 Lisbon)
        // Next midnight in SP is 2026-12-08 00:00 SP = 2026-12-08 03:00 UTC.
        // Next midnight in Lisbon would be 2026-12-09 00:00 UTC.
        let now = jiff::civil::date(2026, 12, 8)
            .at(0, 30, 0, 0)
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .unwrap()
            .timestamp()
            .as_second();
        let expected_sp_midnight = jiff::civil::date(2026, 12, 8)
            .at(3, 0, 0, 0)
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .unwrap()
            .timestamp()
            .as_second();

        assert_eq!(next_local_midnight(now), expected_sp_midnight);
    }

    #[test]
    fn tz_lock_e6_notify_android_time_changed_with_injected_iana_logs_tz_changed() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        struct Guard(Option<std::ffi::OsString>, std::path::PathBuf);
        impl Drop for Guard {
            fn drop(&mut self) {
                match &self.0 {
                    Some(v) => unsafe { std::env::set_var("TZ", v) },
                    None => unsafe { std::env::remove_var("TZ") },
                }
                crate::locked_tz::set_android_system_tz_iana(None);
                crate::locked_tz::invalidate_cache();
                let _ = std::fs::remove_dir_all(&self.1);
            }
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("chronos_tz_e6_{}_{}", std::process::id(), nanos));
        let _ = std::fs::create_dir_all(&dir);
        let _guard = Guard(std::env::var_os("TZ"), dir.clone());
        unsafe { std::env::remove_var("TZ") };
        crate::locked_tz::invalidate_cache();

        let db_file = dir.join("chronos.db");
        db::init_db(db_file.to_str().unwrap()).expect("init temp db");
        db::set_config(crate::locked_tz::CONFIG_KEY, "America/Sao_Paulo").unwrap();
        crate::locked_tz::set_cache_for_test(
            jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap(),
        );
        engine::enable_anti_cheat("CHALLENGE", None).unwrap();
        trusted_time::clear_runtime_offset();
        *ANDROID_CLOCK_STATE.lock() = None;
        let _ = sync_android_trusted_clock(50_000, Some(1_750_000_000), Some(1));

        set_android_system_timezone("Asia/Tokyo".to_string());
        let res = notify_android_time_changed_with_logger(
            110_000,
            Some(1_750_000_060),
            Some(1),
            |kind, detail| append_android_tamper_log(trusted_time::now_secs(), kind, detail),
        );
        assert!(!res.clock_tamper_detected);

        let log_path = tamper_log_path().expect("tamper.log path");
        let events = crate::vault::read_tamper_events_from(&log_path, 10);
        let tz_events: Vec<_> = events.iter().filter(|e| e.kind == "tz_changed").collect();
        assert_eq!(tz_events.len(), 1, "expected 1 tz_changed event, got {tz_events:?}");
        assert!(tz_events[0].detail.contains("America/Sao_Paulo"));
        assert!(tz_events[0].detail.contains("Asia/Tokyo"));
    }
}
