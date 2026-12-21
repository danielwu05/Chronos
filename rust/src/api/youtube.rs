//! Flutter bridge for YouTube content types (whitelist exemptions + analytics).

#[derive(Debug, Clone)]
pub struct YtContentTypeDto {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone)]
pub struct YtExemptTotalDto {
    pub type_id: String,
    pub label: String,
    pub seconds: i64,
}

#[derive(Debug, Clone)]
pub struct YtCustomRuleDto {
    /// Built-in id (e.g. `podcasts`) or a new custom id (e.g. `custom_minecraft`).
    pub type_id: String,
    pub name: String,
    pub channels: Vec<String>,
    pub keywords: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ExtensionUpdateStatusDto {
    pub auto_update: bool,
    /// Newest packaged extension version (served to browsers).
    pub latest_version: String,
    /// Newest Mozilla-signed version the app can deliver to Firefox ("" = none).
    pub firefox_latest_version: String,
}

#[flutter_rust_bridge::frb(sync)]
pub fn get_extension_update_status() -> ExtensionUpdateStatusDto {
    ExtensionUpdateStatusDto {
        auto_update: crate::local_api::extension_auto_update_enabled(),
        latest_version: crate::local_api::latest_extension_version_cached().unwrap_or_default(),
        firefox_latest_version: crate::firefox_updates::latest_firefox_version().unwrap_or_default(),
    }
}

/// When on, browser extensions check for and install the newest Chronos extension
/// as soon as the app packages a new version.
pub fn set_extension_auto_update(enabled: bool) {
    crate::local_api::set_extension_auto_update(enabled);
    crate::api::simple::trigger_daemon_nudge();
}

/// Asks every connected browser extension to check for an update right now.
pub fn request_extension_update_now() {
    crate::local_api::request_extension_update_now();
    crate::api::simple::trigger_daemon_nudge();
}

/// Built-in YouTube content types plus custom types created by the user.
#[flutter_rust_bridge::frb(sync)]
pub fn get_youtube_content_types() -> Vec<YtContentTypeDto> {
    let mut out: Vec<YtContentTypeDto> = crate::youtube::BUILTIN_TYPES
        .iter()
        .map(|(id, label)| YtContentTypeDto {
            id: id.to_string(),
            label: crate::i18n::tr_msg(label),
        })
        .collect();
    for rule in crate::youtube::custom_rules() {
        if !out.iter().any(|t| t.id == rule.type_id) {
            out.push(YtContentTypeDto {
                id: rule.type_id,
                label: rule.name,
            });
        }
    }
    out
}

#[flutter_rust_bridge::frb(sync)]
pub fn get_youtube_custom_rules() -> Vec<YtCustomRuleDto> {
    crate::youtube::custom_rules()
        .into_iter()
        .map(|r| YtCustomRuleDto {
            type_id: r.type_id,
            name: r.name,
            channels: r.channels,
            keywords: r.keywords,
        })
        .collect()
}

pub fn save_youtube_custom_rules(rules: Vec<YtCustomRuleDto>) -> crate::api::simple::ActionFeedback {
    let anti_cheat = crate::engine::get_anti_cheat_state().is_active;
    let native = rules
        .into_iter()
        .map(|r| crate::youtube::YtCustomRule {
            type_id: r.type_id,
            name: r.name,
            channels: r.channels,
            keywords: r.keywords,
        })
        .collect();
    match crate::youtube::save_custom_rules(native, anti_cheat) {
        Ok(()) => crate::api::simple::ActionFeedback {
            success: true,
            message: crate::i18n::tr_msg(&("Tipos personalizados do YouTube salvos.".to_string())),
        },
        Err(message) => crate::api::simple::ActionFeedback { success: false, message },
    }
}

/// Exempt (not quota-consuming) YouTube time per type over the last `days` days (1 = today).
pub fn get_youtube_exempt_totals(days: i64) -> Vec<YtExemptTotalDto> {
    let now = crate::trusted_time::now_secs();
    let since = if let Some(conn) = crate::db::try_get_conn() {
        let guard = conn.lock();
        let (today_start, _, _) = crate::db::local_day_bounds_and_date(&guard, now);
        crate::db::local_day_bounds_and_date(&guard, today_start + 43200 - (days.max(1) - 1) * 86400).0
    } else {
        let day_start = now - now.rem_euclid(86400);
        day_start - (days.max(1) - 1) * 86400
    };
    crate::youtube::exempt_totals_since(since)
        .into_iter()
        .map(|(type_id, seconds)| YtExemptTotalDto {
            label: crate::youtube::type_label(&type_id),
            type_id,
            seconds,
        })
        .collect()
}

/// Non-blocking YouTube video classification: returns cached types if available,
/// otherwise schedules a background lookup and returns `None`.
#[flutter_rust_bridge::frb(sync)]
pub fn classify_youtube_cached_or_spawn(video_id: String) -> Option<Vec<String>> {
    if !crate::youtube::is_valid_video_id(&video_id) {
        return None;
    }
    let yt = crate::youtube::YtRef {
        video_id,
        ..Default::default()
    };
    crate::youtube::classify_cached_or_spawn(&yt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_youtube_cached_or_spawn_returns_cached_types_and_rejects_invalid_id() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir().join(format!("chronos_api_yt_classify_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&db_file);
        crate::db::init_db(db_file.to_str().unwrap()).expect("init temp db");

        assert!(classify_youtube_cached_or_spawn("invalid".to_string()).is_none());

        crate::youtube::save_cached_video(&crate::youtube::YtVideoMeta {
            video_id: "EduVid99999".to_string(),
            category: "Education".to_string(),
            ..Default::default()
        });
        assert_eq!(
            classify_youtube_cached_or_spawn("EduVid99999".to_string()),
            Some(vec![crate::youtube::TYPE_EDUCATIONAL.to_string()])
        );

        let _ = std::fs::remove_file(db_file);
    }
}
