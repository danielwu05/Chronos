//! Export/import of Chronos settings (rules, whitelist groups, allow-listed config). See docs/handoff.md.

use std::collections::{BTreeMap, HashSet};
use std::io::Write;
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::db::{self, BackupOpenAttemptRecord, BackupRuleRecord, BackupWhitelistRecord};

pub const BACKUP_FORMAT: &str = "chronos-backup";
pub const BACKUP_VERSION: u32 = 1;

/// Explicit allowlist of `app_config` preference keys safe to export/import.
/// Never includes `usage_intervals`, emergency tokens, `anti_cheat_mode` /
/// `anti_cheat_nuke_until_utc` / `anti_cheat_current_text`, onboarding/device/pairing,
/// vault/tamper penalty, `app_bundle_dir`, `state_revision`, or caches.
pub const CONFIG_ALLOWLIST: &[&str] = &[
    "theme_mode",
    "ui_style",
    "focus_filters",
    "grayscale_config",
    "yt_custom_rules",
    "adult_filter",
    "block_private_browsing",
    "block_guest_mode",
    "anti_cheat_custom_texts",
    "challenge_strength_check",
    "custom_holidays",
    "holiday_quotas",
    "desktop_pill_enabled",
    "desktop_pill_autohide",
    "desktop_pill_hide_when_app_open",
    "desktop_pill_pos",
    "ext_auto_update",
    "tamper_reaction",
    "pomodoro_focus_secs",
    "pomodoro_break_secs",
    "pomodoro_cycles",
    "global_breath_seconds",
    "quota_reminder_config",
    "dnd_during_focus",
];

#[derive(Debug, Clone)]
pub struct BackupResult {
    pub success: bool,
    pub message: String,
    pub path: String,
    pub rules_count: i64,
    pub whitelist_groups_count: i64,
    pub config_count: i64,
}

#[derive(Debug, Clone)]
pub struct BackupFileDto {
    pub path: String,
    pub file_name: String,
    pub modified_utc: i64,
    pub size_bytes: i64,
}

#[derive(Debug, Clone)]
pub struct BackupPathsDto {
    pub export_dir: String,
    pub search_dirs: Vec<String>,
    pub example_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BackupPayload {
    format: String,
    version: u32,
    exported_at_utc: i64,
    #[serde(default)]
    rules: Vec<BackupRuleRecord>,
    #[serde(default)]
    whitelist_groups: Vec<BackupWhitelistRecord>,
    #[serde(default)]
    config: BTreeMap<String, String>,
    #[serde(default)]
    open_attempts: Vec<BackupOpenAttemptRecord>,
}

fn err_result(path: &str, msg: &str) -> BackupResult {
    BackupResult {
        success: false,
        message: crate::i18n::tr_msg(msg),
        path: path.to_string(),
        rules_count: 0,
        whitelist_groups_count: 0,
        config_count: 0,
    }
}

fn default_export_dir() -> PathBuf {
    crate::profile::export_dir()
}

fn default_search_dirs() -> Vec<PathBuf> {
    crate::profile::backup_search_dirs()
}

#[flutter_rust_bridge::frb(sync)]
pub fn get_backup_paths() -> BackupPathsDto {
    let export = default_export_dir();
    let search = default_search_dirs();
    let example = export.join("chronos-backup-20261120-1200.json");
    BackupPathsDto {
        export_dir: export.to_string_lossy().into_owned(),
        search_dirs: search.into_iter().map(|p| p.to_string_lossy().into_owned()).collect(),
        example_path: example.to_string_lossy().into_owned(),
    }
}

fn now_utc_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn trigger_daemon_nudge() {
    crate::local_api::notify_state_changed();
    std::thread::spawn(|| {
        if let Ok(addr) = crate::profile::api_host().parse::<SocketAddr>() {
            if let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(120)) {
                let _ = stream.set_write_timeout(Some(Duration::from_millis(120)));
                let _ = stream.write_all(
                    b"POST /api/nudge HTTP/1.1\r\nHost: 127.0.0.1:4545\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
                let _ = stream.flush();
            }
        }
    });
}

pub fn is_allowed_config_key(key: &str) -> bool {
    CONFIG_ALLOWLIST.contains(&key)
}

fn build_backup_payload() -> BackupPayload {
    let rules = db::get_all_rules_for_backup();
    let whitelist_groups = db::get_all_whitelist_groups()
        .into_iter()
        .map(|g| BackupWhitelistRecord {
            group_id: g.group_id,
            display_name: g.display_name,
            items: g.items,
            created_at_utc: g.created_at_utc,
        })
        .collect();
    let config = db::get_config_entries_by_allowlist(CONFIG_ALLOWLIST);
    let open_attempts = db::get_open_attempts_for_backup();
    BackupPayload {
        format: BACKUP_FORMAT.to_string(),
        version: BACKUP_VERSION,
        exported_at_utc: now_utc_secs(),
        rules,
        whitelist_groups,
        config,
        open_attempts,
    }
}

fn unique_backup_path(dir: &Path, stamp: &str) -> PathBuf {
    let primary = dir.join(format!("chronos-backup-{stamp}.json"));
    if !primary.exists() {
        return primary;
    }
    for idx in 2..1000 {
        let candidate = dir.join(format!("chronos-backup-{stamp}-{idx}.json"));
        if !candidate.exists() {
            return candidate;
        }
    }
    primary
}

pub(crate) fn export_settings_to_dir(dir: &Path) -> BackupResult {
    if db::try_get_conn().is_none() {
        return err_result("", "Banco de dados não foi inicializado!");
    }
    if let Err(e) = std::fs::create_dir_all(dir) {
        return err_result(
            &dir.to_string_lossy(),
            &format!("Erro ao criar pasta de backup: {e}"),
        );
    }
    let payload = build_backup_payload();
    let stamp = db::format_local_backup_stamp(payload.exported_at_utc);
    let target = unique_backup_path(dir, &stamp);
    let target_str = target.to_string_lossy().into_owned();

    let json = match serde_json::to_string_pretty(&payload) {
        Ok(s) => s,
        Err(e) => return err_result(&target_str, &format!("Erro ao gerar arquivo de backup: {e}")),
    };

    let tmp_path = dir.join(format!(".chronos-backup-{}.tmp", std::process::id()));
    if let Err(e) = std::fs::write(&tmp_path, json.as_bytes()) {
        return err_result(&target_str, &format!("Erro ao salvar arquivo de backup: {e}"));
    }
    if let Err(e) = std::fs::rename(&tmp_path, &target) {
        let _ = std::fs::remove_file(&tmp_path);
        return err_result(&target_str, &format!("Erro ao salvar arquivo de backup: {e}"));
    }

    let rules_count = payload.rules.len() as i64;
    let whitelist_groups_count = payload.whitelist_groups.len() as i64;
    let config_count = payload.config.len() as i64;
    BackupResult {
        success: true,
        message: crate::i18n::tr_msg(&format!("Backup exportado para '{target_str}'.")),
        path: target_str,
        rules_count,
        whitelist_groups_count,
        config_count,
    }
}

pub(crate) fn list_backup_files_in_dirs(dirs: &[PathBuf]) -> Vec<BackupFileDto> {
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !name.starts_with("chronos-backup-") || !name.ends_with(".json") {
                continue;
            }
            let full_path = path.to_string_lossy().into_owned();
            if !seen.insert(full_path.clone()) {
                continue;
            }
            let meta = std::fs::metadata(&path).ok();
            let modified_utc = meta
                .as_ref()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let size_bytes = meta.as_ref().map(|m| m.len() as i64).unwrap_or(0);
            items.push(BackupFileDto {
                path: full_path,
                file_name: name.to_string(),
                modified_utc,
                size_bytes,
            });
        }
    }
    items.sort_by(|a, b| {
        b.modified_utc
            .cmp(&a.modified_utc)
            .then_with(|| b.file_name.cmp(&a.file_name))
    });
    items
}

fn sanitize_config_entry(key: &str, value: &str) -> Option<String> {
    if !is_allowed_config_key(key) {
        return None;
    }
    match key {
        "focus_filters" => {
            let mut filters: db::FocusFilters = serde_json::from_str(value).ok()?;
            filters.normalize_legacy();
            filters.launcher_blocked_tags =
                crate::steam_api::canonicalize_tags_to_english(&filters.launcher_blocked_tags);
            serde_json::to_string(&filters).ok()
        }
        "global_breath_seconds" => {
            let n = value.trim().parse::<i64>().ok()?;
            Some(crate::attempts::normalize_breath_seconds(n).to_string())
        }
        "quota_reminder_config" => {
            let cfg: crate::reminders::QuotaReminderConfig = serde_json::from_str(value).ok()?;
            serde_json::to_string(&cfg.normalized()).ok()
        }
        _ => Some(value.to_string()),
    }
}

pub fn export_settings_to_file() -> BackupResult {
    export_settings_to_dir(&default_export_dir())
}

pub fn list_backup_files() -> Vec<BackupFileDto> {
    list_backup_files_in_dirs(&default_search_dirs())
}

pub fn import_settings_from_file(path: String) -> BackupResult {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return err_result("", "Informe o caminho do arquivo de backup.");
    }
    if db::try_get_conn().is_none() {
        return err_result(trimmed, "Banco de dados não foi inicializado!");
    }
    if crate::engine::get_anti_cheat_state().is_active {
        return err_result(
            trimmed,
            "Modo Anti-Burla está ativo! Desative o Anti-Burla antes de importar configurações.",
        );
    }

    let raw = match std::fs::read_to_string(trimmed) {
        Ok(s) => s,
        Err(e) => {
            return err_result(
                trimmed,
                &format!("Não foi possível ler o arquivo de backup: {e}"),
            );
        }
    };

    let payload: BackupPayload = match serde_json::from_str(&raw) {
        Ok(p) => p,
        Err(e) => {
            return err_result(trimmed, &format!("Arquivo de backup inválido: {e}"));
        }
    };

    if payload.format != BACKUP_FORMAT {
        return err_result(trimmed, "Arquivo de backup inválido: formato desconhecido.");
    }
    if payload.version != BACKUP_VERSION {
        return err_result(
            trimmed,
            &format!("Versão de backup não suportada: {}.", payload.version),
        );
    }

    for rule in &payload.rules {
        if rule.entity_id.trim().is_empty() || rule.display_name.trim().is_empty() {
            return err_result(
                trimmed,
                "Arquivo de backup inválido: regra sem identificador ou nome.",
            );
        }
    }
    for group in &payload.whitelist_groups {
        if group.group_id.trim().is_empty() || group.display_name.trim().is_empty() {
            return err_result(
                trimmed,
                "Arquivo de backup inválido: grupo de lista branca sem identificador ou nome.",
            );
        }
    }

    let allowed_config: Vec<(String, String)> = payload
        .config
        .iter()
        .filter_map(|(k, v)| sanitize_config_entry(k, v).map(|clean| (k.clone(), clean)))
        .collect();

    let ignored_self_block = payload.rules.iter().any(|r| {
        crate::self_guard::rule_targets_chronos(
            &r.entity_id,
            &r.target_type,
            &r.pattern,
        )
    });

    match db::apply_backup_import_with_attempts(
        &payload.rules,
        &payload.whitelist_groups,
        &allowed_config,
        &payload.open_attempts,
    ) {
        Ok((rules_count, whitelist_groups_count, config_count)) => {
            trigger_daemon_nudge();
            let mut message = crate::i18n::tr_msg(&format!(
                "Backup importado: {} regra(s), {} grupo(s), {} preferência(s).",
                rules_count, whitelist_groups_count, config_count
            ));
            if ignored_self_block {
                message.push(' ');
                message.push_str(&crate::i18n::tr_msg("O Chronos não pode bloquear a si mesmo."));
            }
            BackupResult {
                success: true,
                message,
                path: trimmed.to_string(),
                rules_count: rules_count as i64,
                whitelist_groups_count: whitelist_groups_count as i64,
                config_count: config_count as i64,
            }
        }
        Err(e) => err_result(trimmed, &format!("Erro ao importar backup: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn init_temp_db(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let db_file = std::env::temp_dir().join(format!("chronos_backup_{tag}_{nanos}.db"));
        let _ = std::fs::remove_file(&db_file);
        db::init_db(db_file.to_str().unwrap()).unwrap();
        db_file
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("chronos_backup_dir_{tag}_{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn round_trip_export_and_import_preserves_settings_and_merges() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db1 = init_temp_db("rt1");
        let export_dir = temp_dir("rt");

        crate::engine::save_rule(
            "youtube",
            "YouTube",
            1800,
            "SELF_CONTROL",
            "SITE",
            "youtube.com",
            Some(3600),
            Some(r#"{"days":[1,2,3,4,5]}"#),
        )
        .unwrap();
        crate::engine::set_rule_icon("youtube", Some("smart_display")).unwrap();
        db::save_whitelist_group("wl_study", "Estudos", "docs.google.com").unwrap();
        assert!(db::set_theme_mode("light"));
        assert!(db::set_ui_style("aurora"));
        db::set_primary_language("pt-BR").unwrap();
        let mut ff = db::FocusFilters::default();
        ff.yt_block_sidebar = true;
        ff.hud_alpha = 0.75;
        assert!(db::set_focus_filters(&ff));
        crate::holidays::save_custom_holidays(
            [("2026-12-31".to_string(), "Ano Novo".to_string())]
                .into_iter()
                .collect(),
            false,
        )
        .unwrap();
        db::set_config("anti_cheat_mode", "CHALLENGE").unwrap();
        db::set_config("anti_cheat_nuke_until_utc", "9999999999").unwrap();
        db::set_config("device_id", "DEV-ORIG").unwrap();

        let exp = export_settings_to_dir(&export_dir);
        assert!(exp.success, "export failed: {}", exp.message);
        assert_eq!(exp.rules_count, 1);
        assert_eq!(exp.whitelist_groups_count, 1);
        assert!(Path::new(&exp.path).is_file());

        // Exported file must not include forbidden keys
        let exported_json: BackupPayload =
            serde_json::from_str(&std::fs::read_to_string(&exp.path).unwrap()).unwrap();
        assert_eq!(exported_json.format, BACKUP_FORMAT);
        assert_eq!(exported_json.version, BACKUP_VERSION);
        assert!(!exported_json.config.contains_key("anti_cheat_mode"));
        assert!(!exported_json.config.contains_key("anti_cheat_nuke_until_utc"));
        assert!(!exported_json.config.contains_key("device_id"));
        assert!(!exported_json.config.contains_key("is_onboarded"));
        assert!(!exported_json.config.contains_key("primary_language"));

        let listed = list_backup_files_in_dirs(&[export_dir.clone()]);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].path, exp.path);

        // Import into a fresh DB that already has another rule ("reddit") -> merge keeps "reddit"
        let db2 = init_temp_db("rt2");
        crate::engine::save_rule(
            "reddit",
            "Reddit",
            900,
            "SELF_CONTROL",
            "SITE",
            "reddit.com",
            None,
            None,
        )
        .unwrap();
        db::set_config("device_id", "DEV-NEW").unwrap();
        db::set_primary_language("zh-Hant").unwrap();

        let imp = import_settings_from_file(exp.path.clone());
        assert!(imp.success, "import failed: {}", imp.message);
        assert_eq!(imp.rules_count, 1);
        assert_eq!(imp.whitelist_groups_count, 1);
        assert_eq!(imp.config_count, exp.config_count);

        let rules = crate::engine::get_all_rules();
        assert_eq!(rules.len(), 2, "merge must keep pre-existing rules");
        let yt = rules.iter().find(|r| r.entity_id == "youtube").unwrap();
        assert_eq!(yt.daily_quota_seconds, 1800);
        assert_eq!(yt.weekend_quota_seconds, Some(3600));
        assert_eq!(yt.schedule_json.as_deref(), Some(r#"{"days":[1,2,3,4,5]}"#));
        assert_eq!(yt.icon.as_deref(), Some("smart_display"));

        let wl = db::get_all_whitelist_groups();
        assert_eq!(wl.len(), 1);
        assert_eq!(wl[0].group_id, "wl_study");

        assert_eq!(db::get_theme_mode(), "light");
        assert_eq!(db::get_ui_style(), "aurora");
        assert_eq!(db::get_primary_language(), "zh-Hant");
        assert!(db::get_focus_filters().yt_block_sidebar);
        assert_eq!(
            crate::holidays::custom_holidays().get("2026-12-31").map(String::as_str),
            Some("Ano Novo")
        );
        // Device identity must remain untouched
        assert_eq!(db::get_config("device_id").as_deref(), Some("DEV-NEW"));

        let _ = std::fs::remove_dir_all(export_dir);
        let _ = std::fs::remove_file(db1);
        let _ = std::fs::remove_file(db2);
    }

    #[test]
    fn forbidden_keys_in_backup_file_are_ignored() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = init_temp_db("forbidden");
        let dir = temp_dir("forbidden");

        db::set_config("device_id", "DEV-KEEP").unwrap();
        db::set_config("app_mode", "PARENTAL").unwrap();
        db::set_config("anti_cheat_mode", "OFF").unwrap();

        let file = dir.join("chronos-backup-20261120-1200.json");
        let raw = serde_json::json!({
            "format": "chronos-backup",
            "version": 1,
            "exported_at_utc": 1700000000,
            "rules": [],
            "whitelist_groups": [],
            "config": {
                "theme_mode": "light",
                "device_id": "DEV-HACKED",
                "app_mode": "SELF_CONTROL",
                "anti_cheat_mode": "NUKE",
                "anti_cheat_nuke_until_utc": "9999999999",
                "penalty_until": "9999999999",
                "app_bundle_dir": "/tmp/evil",
                "pomodoro_started_utc": "123456"
            }
        });
        std::fs::write(&file, raw.to_string()).unwrap();

        let res = import_settings_from_file(file.to_string_lossy().into_owned());
        assert!(res.success, "{}", res.message);
        assert_eq!(res.config_count, 1, "only allow-listed theme_mode imported");
        assert_eq!(db::get_theme_mode(), "light");
        assert_eq!(db::get_config("device_id").as_deref(), Some("DEV-KEEP"));
        assert_eq!(db::get_config("app_mode").as_deref(), Some("PARENTAL"));
        assert_eq!(db::get_config("anti_cheat_mode").as_deref(), Some("OFF"));
        assert_eq!(db::get_config("penalty_until"), None);
        assert_eq!(db::get_config("app_bundle_dir"), None);
        assert_eq!(db::get_config("pomodoro_started_utc"), None);

        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_file(db);
    }

    #[test]
    fn unknown_version_or_format_returns_error_without_changing_db() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = init_temp_db("version");
        let dir = temp_dir("version");

        assert!(db::set_theme_mode("dark"));
        let bad_ver = dir.join("chronos-backup-badver.json");
        std::fs::write(
            &bad_ver,
            serde_json::json!({
                "format": "chronos-backup",
                "version": 99,
                "exported_at_utc": 1700000000,
                "rules": [{
                    "entity_id": "evil",
                    "display_name": "Evil",
                    "daily_quota_seconds": 10
                }],
                "whitelist_groups": [],
                "config": { "theme_mode": "light" }
            })
            .to_string(),
        )
        .unwrap();

        let res = import_settings_from_file(bad_ver.to_string_lossy().into_owned());
        assert!(!res.success);
        assert_eq!(db::get_theme_mode(), "dark");
        assert!(crate::engine::get_all_rules().is_empty());

        let bad_fmt = dir.join("chronos-backup-badfmt.json");
        std::fs::write(
            &bad_fmt,
            serde_json::json!({
                "format": "other-app",
                "version": 1,
                "exported_at_utc": 1700000000,
                "rules": [],
                "whitelist_groups": [],
                "config": { "theme_mode": "light" }
            })
            .to_string(),
        )
        .unwrap();
        let res_fmt = import_settings_from_file(bad_fmt.to_string_lossy().into_owned());
        assert!(!res_fmt.success);
        assert_eq!(db::get_theme_mode(), "dark");

        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_file(db);
    }

    #[test]
    fn import_refused_when_anti_cheat_is_active_without_changes() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = init_temp_db("anticheat");
        let dir = temp_dir("anticheat");

        assert!(db::set_theme_mode("dark"));
        crate::engine::enable_anti_cheat("CHALLENGE", None).unwrap();

        let file = dir.join("chronos-backup-20261120-1201.json");
        std::fs::write(
            &file,
            serde_json::json!({
                "format": "chronos-backup",
                "version": 1,
                "exported_at_utc": 1700000000,
                "rules": [{
                    "entity_id": "discord",
                    "display_name": "Discord",
                    "daily_quota_seconds": 600
                }],
                "whitelist_groups": [{
                    "group_id": "wl_all",
                    "display_name": "Tudo",
                    "items": "discord"
                }],
                "config": { "theme_mode": "light" }
            })
            .to_string(),
        )
        .unwrap();

        let res = import_settings_from_file(file.to_string_lossy().into_owned());
        assert!(!res.success);
        assert_eq!(db::get_theme_mode(), "dark");
        assert!(crate::engine::get_all_rules().is_empty());
        assert!(db::get_all_whitelist_groups().is_empty());

        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_file(db);
    }

    #[test]
    fn import_cannot_loosen_ratchet_locked_rule() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = init_temp_db("ratchet");
        let dir = temp_dir("ratchet");

        crate::engine::save_rule("discord", "Discord", 600, "SELF_CONTROL", "APP", "discord", Some(900), Some(r#"{"days":[1]}"#)).unwrap();
        assert!(crate::engine::activate_ratchet_lock("discord", 24));
        // A rule without the ratchet is still freely replaced.
        crate::engine::save_rule("steam", "Steam", 600, "SELF_CONTROL", "APP", "steam", None, None).unwrap();
        crate::engine::save_rule("reddit", "Reddit", 600, "SELF_CONTROL", "SITE", "reddit.com", None, None).unwrap();
        assert!(crate::engine::activate_ratchet_lock("reddit", 24));

        let file = dir.join("chronos-backup-20261120-1202.json");
        std::fs::write(
            &file,
            serde_json::json!({
                "format": "chronos-backup",
                "version": 1,
                "exported_at_utc": 1700000000,
                "rules": [
                    { "entity_id": "discord", "display_name": "Discord", "daily_quota_seconds": 7200,
                      "weekend_quota_seconds": 9000, "is_blocked_completely": false,
                      "pattern": "nothing-matches", "schedule_json": null },
                    { "entity_id": "reddit", "display_name": "Reddit", "daily_quota_seconds": 600,
                      "weekend_quota_seconds": 9000, "target_type": "SITE", "pattern": "reddit.com" },
                    { "entity_id": "steam", "display_name": "Steam", "daily_quota_seconds": 3600 }
                ],
                "whitelist_groups": [],
                "config": {}
            })
            .to_string(),
        )
        .unwrap();

        let res = import_settings_from_file(file.to_string_lossy().into_owned());
        assert!(res.success, "import failed: {}", res.message);

        let rules = crate::engine::get_all_rules();
        let d = rules.iter().find(|r| r.entity_id == "discord").unwrap();
        assert_eq!(d.daily_quota_seconds, 600, "ratchet: quota must not increase");
        assert_eq!(d.weekend_quota_seconds, Some(900), "ratchet: weekend quota must not increase");
        assert_eq!(d.pattern, "discord", "ratchet: pattern must not change");
        assert_eq!(d.schedule_json.as_deref(), Some(r#"{"days":[1]}"#), "ratchet: schedule must not change");
        let r = rules.iter().find(|r| r.entity_id == "reddit").unwrap();
        assert_eq!(r.weekend_quota_seconds, Some(600), "ratchet: new weekend quota capped at current daily");
        let st = rules.iter().find(|r| r.entity_id == "steam").unwrap();
        assert_eq!(st.daily_quota_seconds, 3600, "unlocked rule is replaced normally");

        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_file(db);
    }

    #[test]
    fn old_backup_primary_language_is_ignored_and_local_choice_persists() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_path = init_temp_db("lang_ignore");
        let dir = temp_dir("lang_ignore");

        db::set_primary_language("en-US").unwrap();
        let file = dir.join("chronos-backup-old-lang.json");
        let raw = serde_json::json!({
            "format": "chronos-backup",
            "version": 1,
            "exported_at_utc": 1700000000,
            "rules": [],
            "whitelist_groups": [],
            "config": {
                "theme_mode": "light",
                "primary_language": "pt-BR"
            }
        });
        std::fs::write(&file, raw.to_string()).unwrap();

        let res = import_settings_from_file(file.to_string_lossy().into_owned());
        assert!(res.success, "{}", res.message);
        assert_eq!(res.config_count, 1, "only theme_mode imported, not primary_language");
        assert_eq!(db::get_primary_language(), "en-US");

        // Chosen language (zh-Hant) survives import and DB reopen
        db::set_primary_language("zh-Hant").unwrap();
        let res2 = import_settings_from_file(file.to_string_lossy().into_owned());
        assert!(res2.success, "{}", res2.message);
        assert_eq!(db::get_primary_language(), "zh-Hant");

        db::init_db(db_path.to_str().unwrap()).unwrap();
        assert_eq!(db::get_primary_language(), "zh-Hant");

        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_file(db_path);
    }

    #[test]
    fn self_block_backup_import_succeeds_with_warning_and_rule_has_no_effect() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_path = init_temp_db("self_block_bk");
        let dir = temp_dir("self_block_bk");
        let file = dir.join("chronos-backup-self.json");
        let raw = serde_json::json!({
            "format": "chronos-backup",
            "version": 1,
            "exported_at_utc": 1700000000,
            "rules": [
                {
                    "entity_id": "bk_chronos",
                    "display_name": "Chronos",
                    "daily_quota_seconds": 0,
                    "is_blocked_completely": true,
                    "mode": "SELF_CONTROL",
                    "target_type": "GROUP",
                    "pattern": "{\"apps\":[{\"name\":\"Chronos\",\"exec\":\"chronos_app\"}],\"sites\":[\"127.0.0.1\"]}"
                }
            ],
            "whitelist_groups": [],
            "config": {}
        });
        std::fs::write(&file, raw.to_string()).unwrap();

        let res = import_settings_from_file(file.to_string_lossy().into_owned());
        assert!(res.success, "backup deve importar sem erro: {}", res.message);
        assert!(
            res.message.contains("não pode bloquear a si mesmo") || res.message.contains("Chronos"),
            "importação deve trazer aviso quando há regra mirando o Chronos: {}",
            res.message
        );
        let now = crate::trusted_time::now_secs();
        assert!(!crate::engine::evaluate_foreground("chronos_app", now).is_blocked);
        assert!(!crate::engine::evaluate_foreground("127.0.0.1", now).is_blocked);

        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_file(db_path);
    }
}
