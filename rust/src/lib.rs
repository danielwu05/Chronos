pub mod adult;
pub mod api;
pub mod api_port_guard;
#[cfg(target_os = "linux")]
pub mod app_watchdog;
pub mod attempts;
pub mod browser_guard;
pub mod conflicts;
pub mod db;
pub mod detector;
pub mod dnd;
pub mod engine;
pub mod filter_guard;
pub mod reminders;
pub mod rules_snapshot;
pub mod guardian_release;
pub mod rules_vault;
#[cfg(target_os = "linux")]
pub mod firefox_updates;
pub mod grayscale;
pub mod holidays;
pub mod i18n;
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub mod launchers;
pub mod local_api;
pub mod locked_tz;
pub mod profile;
#[cfg(target_os = "linux")]
pub mod proxy;
pub mod steam_api;
pub mod streak;
pub mod sync;
pub mod trusted_time;
#[cfg(target_os = "linux")]
pub mod vault;
pub mod youtube;
pub mod nsfw_net;
pub mod platform;
pub mod screen_guard;
pub mod censor_overlay;
pub mod wrappers;
pub mod desktop_pill;
pub mod pill_theme;
pub mod self_guard;
mod frb_generated;
#[cfg(all(test, windows))]
mod test_crash_trap;

#[cfg(not(target_os = "linux"))]
pub mod firefox_updates {
    pub fn latest_firefox_version() -> Option<String> {
        None
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
pub mod launchers {
    pub struct InstalledGame {
        pub id: String,
        pub launcher: String,
        pub app_id: Option<i64>,
        pub title: String,
        pub tags: Vec<String>,
        pub genres: Vec<String>,
        pub categories: Vec<String>,
    }

    pub fn discover_installed_games(_enrich_via_steam: bool) -> Vec<InstalledGame> {
        Vec::new()
    }

    pub fn sync_launcher_proxy_if_configured() -> Result<(), String> {
        Ok(())
    }

    pub fn has_launcher_proxy_configured() -> bool {
        false
    }

    pub fn configure_native_launcher_proxy(_enable: bool) -> Result<String, String> {
        Err(crate::platform::UNSUPPORTED_MSG.to_string())
    }

    pub fn detect_and_enforce_launcher_filters() -> Result<(), String> {
        Ok(())
    }

    pub fn invalidate_launcher_caches() {}
}

#[cfg(not(target_os = "linux"))]
pub mod proxy {
    pub fn ensure_proxy_running() {}

    pub(crate) fn focus_filters_json_value(f: &crate::db::FocusFilters) -> serde_json::Value {
        crate::local_api::focus_filters_json_value(f)
    }

    pub(crate) fn known_domains_for_app(app_lower: &str) -> &'static [&'static str] {
        crate::engine::known_domains_for_app(app_lower)
    }

    pub(crate) fn is_whitelisted_target(target: &str, title: &str) -> bool {
        crate::engine::is_whitelisted_target(target, title)
    }
}

#[cfg(not(target_os = "linux"))]
pub mod vault {
    use std::path::Path;

    #[derive(Debug, Clone, Default)]
    pub struct VaultState {
        pub clock: crate::trusted_time::ClockState,
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
    pub struct TamperEvent {
        pub at: i64,
        pub kind: String,
        pub detail: String,
    }

    pub fn current_user() -> String {
        std::env::var("USERNAME").unwrap_or_default()
    }

    pub fn env_override(_name: &str) -> Option<std::ffi::OsString> {
        None
    }

    pub fn read_published_state() -> Option<VaultState> {
        None
    }

    pub fn log_tamper_to(path: &Path, at: i64, kind: &str, detail: &str) -> bool {
        use std::io::Write;
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let line = serde_json::to_string(&TamperEvent {
            at,
            kind: kind.to_string(),
            detail: detail.to_string(),
        })
        .unwrap_or_default();
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            return writeln!(f, "{line}").is_ok();
        }
        false
    }

    pub fn log_tamper(_user: &str, _at: i64, _kind: &str, _detail: &str) {
        #[cfg(target_os = "android")]
        if let Some(path) = crate::api::android::tamper_log_path() {
            let _ = log_tamper_to(&path, _at, _kind, _detail);
        }
    }

    pub fn read_tamper_events_from(path: &Path, limit: usize) -> Vec<TamperEvent> {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Vec::new();
        };
        let mut out: Vec<TamperEvent> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        out.reverse();
        out.truncate(limit);
        out
    }

    pub fn read_tamper_events(_user: &str, _limit: usize) -> Vec<TamperEvent> {
        #[cfg(target_os = "android")]
        if let Some(path) = crate::api::android::tamper_log_path() {
            return read_tamper_events_from(&path, _limit);
        }
        #[cfg(target_os = "windows")]
        {
            if cfg!(test) && std::env::var_os("CHRONOS_PROGRAM_DATA_DIR").is_none() {
                return Vec::new();
            }
            let store_dir = crate::platform::windows::guard::windows_program_data_dir();
            let primary =
                crate::platform::windows::admin_contract::contract_tamper_log_path(&store_dir);
            let mut out = read_tamper_events_from(&primary, usize::MAX);
            let fallback = crate::profile::data_dir().join("tamper.log");
            if fallback != primary {
                for ev in read_tamper_events_from(&fallback, usize::MAX) {
                    if !out.contains(&ev) {
                        out.push(ev);
                    }
                }
            }
            out.sort_by(|a, b| b.at.cmp(&a.at));
            out.truncate(_limit);
            return out;
        }
        #[cfg(not(target_os = "windows"))]
        Vec::new()
    }
}

#[cfg(target_os = "android")]
static ANDROID_PROTECTION_STATE: parking_lot::Mutex<Option<String>> =
    parking_lot::Mutex::new(None);

static DB_CORRUPT_TAMPER_LOGGED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub(crate) fn reset_db_corrupt_tamper_logged() {
    DB_CORRUPT_TAMPER_LOGGED.store(false, std::sync::atomic::Ordering::SeqCst);
}

/// Normalizes a protection state string to one of `"ab:<fim_utc>" | "parental" | "none" | "unknown"`.
pub fn normalize_protection_state(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed == "none" || trimmed == "parental" || trimmed == "unknown" {
        return trimmed.to_string();
    }
    if let Some(rest) = trimmed.strip_prefix("ab:") {
        if rest.trim().parse::<i64>().is_ok() {
            return format!("ab:{}", rest.trim());
        }
        return "ab:0".to_string();
    }
    "unknown".to_string()
}

pub fn set_android_protection_state_outside_db(state: &str) {
    #[cfg(target_os = "android")]
    {
        *ANDROID_PROTECTION_STATE.lock() = Some(normalize_protection_state(state));
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = state;
    }
}

/// Reads protection state outside the SQLite database:
/// `"ab:<fim_utc>" | "parental" | "none" | "unknown"` (fail-closed on `"unknown"`).
pub fn protection_state_outside_db() -> String {
    #[cfg(target_os = "linux")]
    {
        vault::protection_state_outside_db()
    }
    #[cfg(target_os = "windows")]
    {
        platform::windows::guard::protection_state_outside_db()
    }
    #[cfg(target_os = "android")]
    {
        ANDROID_PROTECTION_STATE
            .lock()
            .clone()
            .unwrap_or_else(|| "unknown".to_string())
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "android")))]
    {
        "none".to_string()
    }
}

/// Appends a tamper event using the platform's tamper store:
/// Linux -> `vault::log_tamper`, Windows -> `guard_log_tamper`, Android -> `append_android_tamper_log`.
pub fn log_tamper_platform(kind: &str, detail: &str) -> bool {
    #[cfg(target_os = "linux")]
    {
        let now = trusted_time::now_secs();
        vault::log_tamper(&vault::current_user(), now, kind, detail);
        true
    }
    #[cfg(target_os = "windows")]
    {
        platform::windows::guard::guard_log_tamper(kind, detail)
    }
    #[cfg(target_os = "android")]
    {
        let now = trusted_time::now_secs();
        api::android::append_android_tamper_log(now, kind, detail)
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "android")))]
    {
        let _ = (kind, detail);
        false
    }
}

/// Logs `db_corrupt` outside the database once per corrupt opening when protection != `"none"`.
pub fn log_db_corrupt_tamper_once(reason: &str, protection_state: &str) -> bool {
    let normalized = normalize_protection_state(protection_state);
    if normalized == "none" {
        return false;
    }
    if DB_CORRUPT_TAMPER_LOGGED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return false;
    }
    let detail = if reason.trim().is_empty() {
        format!("Banco de dados danificado com proteção ativa ({normalized})")
    } else {
        format!(
            "Banco de dados danificado ({}): proteção={normalized}",
            reason.trim()
        )
    };
    log_tamper_platform("db_corrupt", &detail)
}

#[cfg(test)]
mod adversarial_tests;
#[cfg(test)]
mod adversarial_tests_2;
#[cfg(test)]
mod adversarial_tests_3;
#[cfg(all(test, target_os = "linux"))]
mod vault_pgj2_tests;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Mutex;

    pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn test_quarantine_dedupes_and_remembers_reviews() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir().join(format!("chronos_quar_{}.db", std::process::id()));
        db::init_db(db_file.to_str().unwrap()).unwrap();
        {
            let conn = db::get_conn().lock();
            conn.execute("DELETE FROM install_quarantine", []).unwrap();
            // Old scans: same AppImage, different mounts, one row per scan.
            for (id, path, st) in [
                ("quar_obs_1", "/tmp/.mount_Obs1aB2c/obsidian", "APPROVED"),
                ("quar_obs_2", "/tmp/.mount_Obs9zZ8y/obsidian", "QUARANTINED"),
                ("quar_obs_3", "/tmp/.mount_Obs7qQ6w/obsidian", "QUARANTINED"),
            ] {
                conn.execute(
                    "INSERT INTO install_quarantine (request_id, app_identifier, display_name, platform, status, requested_at_utc) VALUES (?1, ?2, 'obsidian', 'linux', ?3, 0)",
                    (id, path, st),
                )
                .unwrap();
            }
        }
        // A scan (whatever runs on this machine) dedupes; the reviewed row is kept.
        let items = engine::scan_system_untrusted_processes();
        let obs: Vec<_> = items.iter().filter(|i| i.display_name == "obsidian").collect();
        assert_eq!(obs.len(), 1);
        assert_eq!(obs[0].status, "APPROVED");
        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn test_db_lifecycle_and_resets() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // Usa arquivo em tmp para os testes unitários
        let temp_dir = std::env::temp_dir();
        let db_file = temp_dir.join(format!("chronos_test_{}.db", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        let db_path = db_file.to_str().unwrap();

        assert!(db::init_db(db_path).is_ok());

        // Estatísticas iniciais (sem regras preset automáticas)
        let stats = db::get_database_stats().expect("Stats must load");
        assert_eq!(stats.total_rules, 0, "Nenhuma regra preset deve ser criada automaticamente");
        assert_eq!(stats.emergency_tokens, 2, "Tokens iniciais devem ser 2");

        // Cria uma regra de teste para validar ciclo de vida e catraca
        assert!(engine::save_rule("youtube", "YouTube", 1800, "SELF_CONTROL", "SITE_GROUP", "{\"apps\":[],\"sites\":[\"youtube.com\",\"reels\"]}", None, None).is_ok());

        // Simula travamento da catraca
        assert!(engine::activate_ratchet_lock("youtube", 24));
        let rules_before = engine::get_all_rules();
        let yt = rules_before.iter().find(|r| r.entity_id == "youtube").unwrap();
        assert!(yt.ratchet_locked_until_utc.is_some());

        // Tentar aumentar a cota deve falhar devido à catraca
        let fail_res = engine::update_quota_ratchet("youtube", 99999);
        assert!(!fail_res.success, "Catraca ativa deve bloquear aumento de cota");

        // Reduzir cota deve ser permitido mesmo com catraca
        let ok_res = engine::update_quota_ratchet("youtube", 100);
        assert!(ok_res.success, "Redução de cota deve ser permitida");

        // Destravar catraca (Modo debug / teste)
        assert!(db::debug_unlock_ratchet("youtube").is_ok());
        let unblocked_res = engine::update_quota_ratchet("youtube", 5000);
        assert!(unblocked_res.success, "Após destravar, aumento deve ser permitido");

        // Consumir token de emergência
        let token_res = engine::use_emergency_token("youtube");
        assert!(token_res.success);
        let stats_after_token = db::get_database_stats().unwrap();
        assert_eq!(stats_after_token.emergency_tokens, 1);

        // Recarregar tokens
        assert!(db::refill_emergency_tokens().is_ok());
        let stats_refill = db::get_database_stats().unwrap();
        assert_eq!(stats_refill.emergency_tokens, 2);

        // Valida get_all_site_rules_status sem deadlock concorrente
        assert!(engine::save_rule("site_test", "Site Test", 1200, "SELF_CONTROL", "SITE", "example.com", None, None).is_ok());
        assert!(db::save_whitelist_group("wl_test", "Whitelist Test", "example.com,spotify").is_ok());
        let statuses = engine::get_all_site_rules_status();
        assert!(!statuses.is_empty(), "Status das regras deve carregar sem deadlock");

        // Reset completo do banco
        assert!(db::reset_database_full().is_ok());
        let stats_reset = db::get_database_stats().unwrap();
        assert_eq!(stats_reset.total_intervals, 0);
        assert_eq!(stats_reset.emergency_tokens, 2);

        // Limpa arquivo de teste
        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn test_list_installed_apps() {
        let start = std::time::Instant::now();
        let apps = engine::list_installed_desktop_apps();
        println!("Found {} apps in {:?}", apps.len(), start.elapsed());
    }

    #[test]
    fn test_group_rich_apps_and_whitelist() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let pattern = r#"{"apps":[{"name":"Counter-Strike 2","exec":"steam"},{"name":"Discord","exec":"discord"}],"sites":["youtube.com","reels"]}"#;
        let (apps, sites) = engine::parse_group_pattern_rich(pattern);
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].name, "Counter-Strike 2");
        assert_eq!(apps[0].exec, "steam");
        assert!(apps[0].is_launcher());
        assert!(!apps[1].is_launcher());
        assert_eq!(sites.len(), 2);
        assert_eq!(sites[0], "youtube.com");
        assert_eq!(sites[1], "reels");

        // Whitelist estruturada
        let temp_dir = std::env::temp_dir();
        let db_file = temp_dir.join(format!("chronos_wl_test_{}.db", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        assert!(db::init_db(db_file.to_str().unwrap()).is_ok());

        assert!(db::save_whitelist_group("wl_study", "Estudos", pattern).is_ok());
        let wl_groups = db::get_all_whitelist_groups();
        assert_eq!(wl_groups.len(), 1);
        assert!(db::is_item_in_whitelist_groups(&wl_groups, "Counter-Strike 2"));
        assert!(db::is_item_in_whitelist_groups(&wl_groups, "discord"));
        assert!(db::is_item_in_whitelist_groups(&wl_groups, "youtube.com"));
        assert!(!db::is_item_in_whitelist_groups(&wl_groups, "facebook.com"));

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn test_analytics_and_theme_mode() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let temp_dir = std::env::temp_dir();
        let db_file = temp_dir.join(format!("chronos_analytics_test_{}.db", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        let db_path = db_file.to_str().unwrap();

        assert!(db::init_db(db_path).is_ok());

        // Test theme mode defaults to dark and toggles correctly
        assert_eq!(db::get_theme_mode(), "dark");
        assert!(db::set_theme_mode("light"));
        assert_eq!(db::get_theme_mode(), "light");
        assert!(db::set_theme_mode("system"));
        assert_eq!(db::get_theme_mode(), "system");

        // Test analytics summary (empty DB initial state)
        let summary = db::get_analytics_summary().expect("Analytics summary should load");
        assert_eq!(summary.total_consumed_today_seconds, 0);
        assert_eq!(summary.total_consumed_7d_seconds, 0);
        assert_eq!(summary.daily_breakdown_7d.len(), 7);
        assert!(summary.top_entities_7d.is_empty());

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn test_focus_filters_persistence() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let temp_dir = std::env::temp_dir();
        let db_file = temp_dir.join(format!("chronos_filters_test_{}.db", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        let db_path = db_file.to_str().unwrap();

        assert!(db::init_db(db_path).is_ok());

        // Default: yt_block_shorts / ig_block_reels / tt_block_feed = true; legacy coarse flags = false
        let initial = db::get_focus_filters();
        assert!(!initial.block_shorts);
        assert!(initial.yt_block_shorts);
        assert!(initial.ig_block_reels);
        assert!(initial.tt_block_feed);
        assert!(!initial.grayscale_mode);
        assert!(!initial.global_grayscale);

        // Update filters and verify legacy coarse contamination is normalized away
        let mut updated = db::FocusFilters::default();
        updated.block_shorts = true;
        updated.grayscale_mode = false;
        updated.educational_only = true;
        updated.block_feed = true;
        updated.block_comments = true;
        updated.block_notifications = false;
        updated.yt_block_shorts = true;
        updated.yt_educational_mode = true;
        updated.ig_block_reels = true;
        updated.tt_block_feed = true;
        updated.rd_block_feed = true;
        updated.tw_block_feed = true;
        updated.li_block_feed = true;
        updated.global_grayscale = true;
        updated.global_block_notifications = true;
        updated.hud_scale = 2.4; // Clamped to 1.60
        updated.launcher_filter_enabled = true;
        updated.launcher_blocked_tags = vec![
            "Action".to_string(),
            "  ação ".to_string(),
            "Soulslike".to_string(),
        ];
        updated.launcher_blocked_names = vec!["Counter-Strike".to_string(), "counter-strike".to_string()];
        assert!(db::set_focus_filters(&updated));

        let loaded = db::get_focus_filters();
        assert!(!loaded.block_shorts);
        assert!(loaded.grayscale_mode);
        assert!(!loaded.educational_only);
        assert!(!loaded.block_feed);
        assert!(!loaded.block_comments);
        assert!(loaded.block_notifications);
        assert!(loaded.yt_block_shorts);
        assert!(loaded.yt_educational_mode);
        assert!(loaded.ig_block_reels);
        assert!(loaded.tt_block_feed);
        assert!(loaded.rd_block_feed);
        assert!(loaded.tw_block_feed);
        assert!(loaded.li_block_feed);
        assert!(loaded.global_grayscale);
        assert!(loaded.global_block_notifications);
        assert!((loaded.hud_scale - 1.6).abs() < 1e-6);
        assert!(loaded.launcher_filter_enabled);
        // Both "Action" and "ação" canonicalize to "Action" and deduplicate to 1 canonical entry; "Soulslike" canonicalizes to Steam's "Souls-like"
        assert_eq!(loaded.launcher_blocked_names, vec!["Counter-Strike".to_string()]);
        assert_eq!(
            loaded.launcher_blocked_tags,
            vec!["Action".to_string(), "Souls-like".to_string()]
        );

        // Verify primary language persistence & revision bump
        assert_eq!(db::get_primary_language(), "en-US");
        assert!(db::set_primary_language("en-US").is_ok());
        assert_eq!(db::get_primary_language(), "en-US");
        assert_eq!(db::normalize_primary_language("zh_TW"), "zh-Hant");
        assert_eq!(db::normalize_primary_language("zh-Hant"), "zh-Hant");
        assert_eq!(db::normalize_primary_language("zh_CN.UTF-8"), "zh-Hans");
        assert_eq!(db::normalize_primary_language("zh-Hans"), "zh-Hans");
        assert_eq!(db::get_steam_language_and_country(), ("english", "US"));
        assert!(db::set_primary_language("pt-BR").is_ok());
        assert_eq!(db::get_steam_language_and_country(), ("brazilian", "BR"));

        // Anti-Burla lock: adding rules is allowed when active; removing tags/names or turning OFF is blocked
        let mut with_extra = loaded.clone();
        with_extra.launcher_blocked_tags.push("FPS".to_string());
        with_extra.launcher_blocked_names.push("Dota 2".to_string());
        assert!(db::set_focus_filters_checked(&with_extra, true).is_ok());

        // Sending "Ação" instead of "Action" under Anti-Burla still maps to canonical "Action" and is allowed
        let mut localized_equiv = db::get_focus_filters();
        localized_equiv.launcher_blocked_tags = vec![
            "Ação".to_string(),
            "Souls-like".to_string(),
            "FPS".to_string(),
        ];
        assert!(db::set_focus_filters_checked(&localized_equiv, true).is_ok());

        let mut remove_tag = db::get_focus_filters();
        remove_tag.launcher_blocked_tags.retain(|t| t != "FPS");
        assert!(db::set_focus_filters_checked(&remove_tag, true).is_err());

        let mut remove_name = db::get_focus_filters();
        remove_name.launcher_blocked_names.retain(|n| n != "Dota 2");
        assert!(db::set_focus_filters_checked(&remove_name, true).is_err());

        let mut turn_off = db::get_focus_filters();
        turn_off.launcher_filter_enabled = false;
        assert!(db::set_focus_filters_checked(&turn_off, true).is_err());

        // Allowed when Anti-Burla is inactive
        assert!(db::set_focus_filters_checked(&remove_tag, false).is_ok());
        assert!(db::set_focus_filters_checked(&turn_off, false).is_ok());

        // Verify SQLite Steam metadata cache roundtrip
        let sample_meta = steam_api::GameMetadata {
            app_id: Some(730),
            title: "Counter-Strike 2".to_string(),
            tags: vec!["FPS".to_string(), "Multiplayer".to_string()],
            genres: vec!["Action".to_string()],
            categories: vec![],
            source: "test".to_string(),
        };
        steam_api::save_cached_metadata("appid:730", &sample_meta);
        let cached = steam_api::lookup_cached_only(Some(730), "Counter-Strike 2").expect("cache hit");
        assert_eq!(cached.title, "Counter-Strike 2");
        assert!(cached.tags.contains(&"FPS".to_string()));

        let _ = std::fs::remove_file(db_file);
    }
}
pub mod pomodoro;
