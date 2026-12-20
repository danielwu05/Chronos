//! Flutter bridge for the adult content filter (domain list, SafeSearch, family DNS).

use crate::api::simple::ActionFeedback;

#[derive(Debug, Clone)]
pub struct AdultFilterDto {
    pub enabled: bool,
    pub use_domain_list: bool,
    pub safe_search: bool,
    pub log_attempts: bool,
    pub allowlist: Vec<String>,
    pub dns_protection: bool,
    pub dns_provider: String,
    /// Local image AI (blurs +18 images in the browser extension).
    pub image_ai: bool,
    /// Whole-screen image AI (any app; Hyprland only).
    pub screen_ai: bool,
    /// Whole-screen image AI mode: `"cover"` or `"censor"`.
    pub screen_mode: String,
    /// Whole-screen image AI sensitivity: `"explicit"`, `"balanced"`, `"strict"`, or `"custom"`.
    pub screen_sensitivity: String,
    /// Per-category thresholds for whole-screen image AI (0.30..=0.95).
    pub screen_threshold_porn: f64,
    pub screen_threshold_hentai: f64,
    pub screen_threshold_sexy: f64,
    pub screen_threshold_combined: f64,
    /// Parental mode keeps the filter always on (UI hides the off switch).
    pub parental_forced: bool,
    /// Number of adult domains currently loaded from the public list.
    pub domain_list_size: i64,
}

#[derive(Debug, Clone)]
pub struct AdultAttemptDto {
    pub at_utc: i64,
    pub site: String,
    pub method: String,
}

#[derive(Debug, Clone)]
pub struct DnsProviderDto {
    pub id: String,
    pub label: String,
}

#[flutter_rust_bridge::frb(sync)]
pub fn get_adult_filter() -> AdultFilterDto {
    let s = crate::adult::settings();
    if s.enabled && s.use_domain_list {
        crate::adult::ensure_domain_list_loaded_async();
    }
    AdultFilterDto {
        enabled: s.enabled,
        use_domain_list: s.use_domain_list,
        safe_search: s.safe_search,
        log_attempts: s.log_attempts,
        allowlist: s.allowlist,
        dns_protection: s.dns_protection,
        dns_provider: s.dns_provider,
        image_ai: s.image_ai,
        screen_ai: s.screen_ai,
        screen_mode: s.screen_mode,
        screen_sensitivity: s.screen_sensitivity,
        screen_threshold_porn: s.screen_threshold_porn,
        screen_threshold_hentai: s.screen_threshold_hentai,
        screen_threshold_sexy: s.screen_threshold_sexy,
        screen_threshold_combined: s.screen_threshold_combined,
        parental_forced: crate::adult::is_parental_mode(),
        domain_list_size: crate::adult::domain_list_size() as i64,
    }
}

/// Saves the filter. Loosening is refused under anti-cheat; parental mode cannot disable.
/// The caller then applies `dns_protection`/`safe_search` system-wide through the guard.
pub fn save_adult_filter(filter: AdultFilterDto) -> ActionFeedback {
    let anti_cheat = crate::engine::get_anti_cheat_state().is_active;
    let next = crate::adult::AdultFilterSettings {
        enabled: filter.enabled,
        use_domain_list: filter.use_domain_list,
        safe_search: filter.safe_search,
        log_attempts: filter.log_attempts,
        allowlist: filter.allowlist,
        dns_protection: filter.dns_protection,
        dns_provider: filter.dns_provider,
        image_ai: filter.image_ai,
        screen_ai: filter.screen_ai,
        screen_mode: filter.screen_mode,
        screen_sensitivity: filter.screen_sensitivity,
        screen_threshold_porn: filter.screen_threshold_porn,
        screen_threshold_hentai: filter.screen_threshold_hentai,
        screen_threshold_sexy: filter.screen_threshold_sexy,
        screen_threshold_combined: filter.screen_threshold_combined,
    };
    match crate::adult::save_settings(next, anti_cheat) {
        Ok(()) => {
            crate::api::simple::trigger_daemon_nudge();
            ActionFeedback { success: true, message: crate::i18n::tr_msg("Filtro de conteúdo adulto salvo.") }
        }
        Err(message) => ActionFeedback { success: false, message: crate::i18n::tr_msg(&message) },
    }
}

#[flutter_rust_bridge::frb(sync)]
pub fn get_adult_attempts(limit: u32) -> Vec<AdultAttemptDto> {
    crate::adult::recent_attempts(limit as usize)
        .into_iter()
        .map(|(at_utc, site, method)| AdultAttemptDto { at_utc, site, method })
        .collect()
}

pub fn log_adult_attempt(url: String, kind: String) {
    crate::adult::log_social_attempt(&url, &kind);
}

#[flutter_rust_bridge::frb(sync)]
pub fn get_dns_providers() -> Vec<DnsProviderDto> {
    crate::adult::DNS_PROVIDERS
        .iter()
        .map(|(id, label)| DnsProviderDto { id: id.to_string(), label: crate::i18n::tr_msg(label) })
        .collect()
}

/// Incognito/private browsing block (default on).
#[flutter_rust_bridge::frb(sync)]
pub fn get_private_browsing_block() -> bool {
    crate::adult::private_browsing_blocked()
}

/// Saves the choice; turning it off is refused under anti-cheat. The caller then
/// applies it system-wide through the guard (`set-incognito`).
pub fn set_private_browsing_block(blocked: bool) -> ActionFeedback {
    let anti_cheat = crate::engine::get_anti_cheat_state().is_active;
    match crate::adult::set_private_browsing_blocked(blocked, anti_cheat) {
        Ok(true) => {
            crate::api::simple::trigger_daemon_nudge();
            ActionFeedback { success: true, message: crate::i18n::tr_msg(crate::adult::INCOGNITO_ACCESS_HELP) }
        }
        Ok(false) => {
            crate::api::simple::trigger_daemon_nudge();
            ActionFeedback { success: true, message: String::new() }
        }
        Err(message) => ActionFeedback { success: false, message: crate::i18n::tr_msg(&message) },
    }
}

/// Guest mode + new profile block in Chromium browsers (default on).
#[flutter_rust_bridge::frb(sync)]
pub fn get_guest_mode_block() -> bool {
    crate::adult::guest_mode_blocked()
}

/// Saves the guest mode block choice; turning it off is refused under anti-cheat.
/// The caller then applies it system-wide through the guard (`set-guest`).
pub fn set_guest_mode_block(blocked: bool) -> ActionFeedback {
    let anti_cheat = crate::engine::get_anti_cheat_state().is_active;
    match crate::adult::set_guest_mode_blocked(blocked, anti_cheat) {
        Ok(()) => {
            crate::api::simple::trigger_daemon_nudge();
            ActionFeedback { success: true, message: String::new() }
        }
        Err(message) => ActionFeedback { success: false, message: crate::i18n::tr_msg(&message) },
    }
}

/// Whether the current network's DNS (router/provider) already blocks adult sites.
pub fn network_dns_filters_adult() -> bool {
    crate::adult::network_dns_filters_adult()
}

#[derive(Debug, Clone)]
pub struct IncognitoAccessDto {
    /// Browsers with Chronos running (reported in the last 2 minutes).
    pub browsers: i64,
    /// Of those, how many lack "Allow in incognito".
    pub denied: i64,
    /// Browsers (chrome, chromium, brave, ...) whose extension lacks incognito access.
    pub denied_browsers: Vec<String>,
    /// Browsers that reported recently (open, extension running).
    pub reported_browsers: Vec<String>,
}

/// Whether the Chronos extension may run in incognito windows in each open browser.
#[flutter_rust_bridge::frb(sync)]
pub fn get_incognito_access() -> IncognitoAccessDto {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let (known, denied) = crate::adult::incognito_access_summary(now);
    let by_browser = crate::adult::incognito_access_by_browser(now);
    let mut denied_browsers: Vec<String> =
        by_browser.iter().filter(|(_, ok)| !ok).map(|(b, _)| b.clone()).filter(|b| !b.is_empty()).collect();
    denied_browsers.dedup();
    let mut reported_browsers: Vec<String> = by_browser.iter().map(|(b, _)| b.clone()).filter(|b| !b.is_empty()).collect();
    reported_browsers.sort();
    reported_browsers.dedup();
    IncognitoAccessDto { browsers: known as i64, denied: denied as i64, denied_browsers, reported_browsers }
}

/// Whether the whole-screen detector can run here (Hyprland + grim).
#[flutter_rust_bridge::frb(sync)]
pub fn screen_ai_supported() -> bool {
    crate::screen_guard::supported()
}

#[derive(Debug, Clone)]
pub struct ScreenAlertDto {
    /// Grows by one per event (0 = none yet).
    pub seq: i64,
    pub at_ms: i64,
    /// `adult` (+18 on screen), `app` (blocked app closed), `site` (blocked site tab closed), or `breath` (breath pause before opening)
    pub kind: String,
    /// Window class (adult) or app/rule display name (app/breath)
    pub name: String,
    /// For `app`: quota | window | forced | penalty | leisure
    pub reason: String,
    /// Hyprland window address (for `adult` or `breath`, e.g. `0x55...`) so the user can close it.
    pub address: String,
    /// Matched rule `entity_id` (for `app` or `breath`).
    pub entity_id: String,
    /// Countdown seconds when `kind == "breath"`.
    pub breath_seconds: i64,
}

/// Last screen alert (the app shows a full-screen cover when `seq` changes).
#[flutter_rust_bridge::frb(sync)]
pub fn get_screen_alert() -> ScreenAlertDto {
    let path = crate::screen_guard::alert_path();
    let v: serde_json::Value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let kind = s("kind");
    #[cfg(not(target_os = "android"))]
    if crate::screen_guard::is_filter_guard_alert_kind(&kind) {
        crate::screen_guard::clear_stale_filter_guard_alert_at(&path);
        return ScreenAlertDto {
            seq: 0,
            at_ms: 0,
            kind: String::new(),
            name: String::new(),
            reason: String::new(),
            address: String::new(),
            entity_id: String::new(),
            breath_seconds: 0,
        };
    }
    let at_ms = v.get("at_ms").and_then(|x| x.as_i64()).unwrap_or(0);
    #[cfg(not(target_os = "android"))]
    if kind.is_empty() && at_ms == 0 {
        return ScreenAlertDto {
            seq: 0,
            at_ms: 0,
            kind: String::new(),
            name: String::new(),
            reason: String::new(),
            address: String::new(),
            entity_id: String::new(),
            breath_seconds: 0,
        };
    }
    ScreenAlertDto {
        seq: v.get("seq").and_then(|x| x.as_i64()).unwrap_or(0),
        at_ms,
        kind,
        name: s("name"),
        reason: s("reason"),
        address: s("address"),
        entity_id: s("entity_id"),
        breath_seconds: v.get("breath_seconds").and_then(|x| x.as_i64()).unwrap_or(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn log_adult_attempt_persists_into_adult_block_events() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let db_file = std::env::temp_dir().join(format!("chronos_adult_api_{nanos}.db"));
        let _ = std::fs::remove_file(&db_file);
        crate::db::init_db(db_file.to_str().unwrap()).unwrap();

        let mut cfg = crate::adult::settings();
        cfg.enabled = true;
        cfg.log_attempts = true;
        crate::adult::save_settings(cfg, false).unwrap();

        log_adult_attempt(
            "https://www.example.org/gallery".to_string(),
            "image".to_string(),
        );
        let attempts = get_adult_attempts(10);
        assert_eq!(attempts.len(), 1);
        assert_eq!(attempts[0].site, "Imagens +18 — example.org");
        assert_eq!(attempts[0].method, "imagem");

        let _ = std::fs::remove_file(&db_file);
    }

    struct AppDataDirGuard(std::path::PathBuf);
    impl Drop for AppDataDirGuard {
        fn drop(&mut self) {
            crate::profile::clear_app_data_dir_for_test();
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn adult_domain_list_path_returns_none_when_missing_or_empty_and_some_when_valid() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let temp_dir = std::env::temp_dir().join(format!(
            "chronos_adult_list_path_{}_{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&temp_dir).unwrap();
        let _dir_guard = AppDataDirGuard(temp_dir.clone());
        crate::profile::set_app_data_dir(temp_dir.to_str().unwrap());

        let data_dir = crate::profile::data_dir();
        std::fs::create_dir_all(&data_dir).unwrap();
        let file_path = data_dir.join("adult_domains.txt");

        assert_eq!(adult_domain_list_path(), None);

        std::fs::write(&file_path, b"").unwrap();
        assert_eq!(adult_domain_list_path(), None);

        std::fs::write(&file_path, b"0.0.0.0 some-adult-site.example\n").unwrap();
        assert_eq!(
            adult_domain_list_path(),
            Some(file_path.to_string_lossy().into_owned())
        );
    }
}

/// ADULT-1: o host/URL está na lista +18 do núcleo (sementes + lista completa)? Não olha
/// ligado/desligado nem a lista de permitidos (quem chama decide). Síncrono: é só uma consulta em memória.
#[flutter_rust_bridge::frb(sync)]
pub fn adult_is_listed_domain(host: String) -> bool {
    crate::adult::is_listed_domain(&host)
}

/// ADULT-1b: caminho de `adult_domains.txt` quando existe e não está vazio (`None` caso contrário).
#[flutter_rust_bridge::frb(sync)]
pub fn adult_domain_list_path() -> Option<String> {
    crate::adult::domain_list_path()
}
