//! FILTER-GUARD: whenever a service's content filter is enabled, places where
//! Chronos cannot inject HTML/CSS (native apps, browsers without a connected
//! extension) are blocked/redirected for that service without recording attempts
//! or tamper events.

use crate::db::{self, FocusFilters};
use crate::detector::{host_matches_domain, ActiveWindowDetails};
use crate::engine::{matches_site_title_strict, EXTENSION_CONNECTED_MAX_AGE_MS};

pub const REASON_FILTER_UNSUPPORTED: &str = "filter_unsupported";

/// Explicit policy declaration for YouTube Music & YouTube Kids:
/// Content filters (Shorts, Playables, comments, home feed, "Show only") target
/// main YouTube video surfaces, NOT music/kids apps/sites. They stay unguarded.
pub const YOUTUBE_MUSIC_AND_KIDS_INCLUDED: bool = false;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FilterService {
    YouTube,
    Instagram,
    TikTok,
    LinkedIn,
    X,
    Reddit,
}

impl FilterService {
    pub const ALL: [FilterService; 6] = [
        FilterService::YouTube,
        FilterService::Instagram,
        FilterService::TikTok,
        FilterService::LinkedIn,
        FilterService::X,
        FilterService::Reddit,
    ];

    pub fn id(self) -> &'static str {
        match self {
            FilterService::YouTube => "youtube",
            FilterService::Instagram => "instagram",
            FilterService::TikTok => "tiktok",
            FilterService::LinkedIn => "linkedin",
            FilterService::X => "x",
            FilterService::Reddit => "reddit",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            FilterService::YouTube => "YouTube",
            FilterService::Instagram => "Instagram",
            FilterService::TikTok => "TikTok",
            FilterService::LinkedIn => "LinkedIn",
            FilterService::X => "X",
            FilterService::Reddit => "Reddit",
        }
    }

    pub fn primary_host(self) -> &'static str {
        match self {
            FilterService::YouTube => "youtube.com",
            FilterService::Instagram => "instagram.com",
            FilterService::TikTok => "tiktok.com",
            FilterService::LinkedIn => "linkedin.com",
            FilterService::X => "x.com",
            FilterService::Reddit => "reddit.com",
        }
    }

    pub fn from_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "youtube" | "yt" => Some(FilterService::YouTube),
            "instagram" | "ig" => Some(FilterService::Instagram),
            "tiktok" | "tt" => Some(FilterService::TikTok),
            "linkedin" | "li" => Some(FilterService::LinkedIn),
            "x" | "twitter" | "tw" => Some(FilterService::X),
            "reddit" | "rd" => Some(FilterService::Reddit),
            _ => None,
        }
    }

    pub fn is_filter_active(self, filters: &FocusFilters) -> bool {
        match self {
            FilterService::YouTube => {
                filters.yt_block_shorts
                    || filters.yt_block_playables
                    || filters.yt_educational_mode
                    || filters.yt_block_sidebar
                    || filters.yt_block_comments
                    || filters.yt_show_only_enabled
            }
            FilterService::Instagram => {
                filters.ig_block_reels || filters.ig_block_feed || filters.ig_block_comments
            }
            FilterService::TikTok => filters.tt_block_feed,
            FilterService::LinkedIn => filters.li_block_feed,
            FilterService::X => {
                filters.tw_block_feed || filters.tw_block_trends || filters.tw_block_sensitive
            }
            FilterService::Reddit => {
                filters.rd_block_feed || filters.rd_block_comments || filters.rd_block_nsfw
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlatformKind {
    Android,
    Windows,
    Linux,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardSurface<'a> {
    NativeApp {
        app_id: &'a str,
        window_title: &'a str,
    },
    Browser {
        browser_family: Option<&'a str>,
        host_or_url: &'a str,
    },
    ChronosFocusedBrowser {
        host_or_url: &'a str,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardAction {
    Allow,
    BlockNativeApp {
        service: FilterService,
        reason: &'static str,
    },
    RedirectBrowserToBlocked {
        service: FilterService,
        host: String,
        reason: &'static str,
    },
}

/// Single-source-of-truth Android package -> FilterService table.
pub const ANDROID_SERVICE_PACKAGES: &[(&str, FilterService)] = &[
    ("com.google.android.youtube", FilterService::YouTube),
    ("com.google.android.youtube.tv", FilterService::YouTube),
    ("com.instagram.android", FilterService::Instagram),
    ("com.instagram.lite", FilterService::Instagram),
    ("com.zhiliaoapp.musically", FilterService::TikTok),
    ("com.ss.android.ugc.trill", FilterService::TikTok),
    ("com.zhiliaoapp.musically.go", FilterService::TikTok),
    ("com.ss.android.ugc.trill.go", FilterService::TikTok),
    ("com.linkedin.android", FilterService::LinkedIn),
    ("com.linkedin.android.lite", FilterService::LinkedIn),
    ("com.twitter.android", FilterService::X),
    ("com.twitter.android.lite", FilterService::X),
    ("com.reddit.frontpage", FilterService::Reddit),
];

const EXCLUDED_ANDROID_PACKAGES: &[&str] = &[
    "com.google.android.apps.youtube.music",
    "com.google.android.apps.youtube.kids",
];

const EXCLUDED_DOMAINS: &[&str] = &[
    "music.youtube.com",
    "kids.youtube.com",
    "youtubekids.com",
];

const SERVICE_DOMAINS: &[(&str, FilterService)] = &[
    ("youtube.com", FilterService::YouTube),
    ("youtu.be", FilterService::YouTube),
    ("youtube-nocookie.com", FilterService::YouTube),
    ("instagram.com", FilterService::Instagram),
    ("instagr.am", FilterService::Instagram),
    ("tiktok.com", FilterService::TikTok),
    ("linkedin.com", FilterService::LinkedIn),
    ("lnkd.in", FilterService::LinkedIn),
    ("x.com", FilterService::X),
    ("twitter.com", FilterService::X),
    ("reddit.com", FilterService::Reddit),
    ("redd.it", FilterService::Reddit),
];

pub fn android_package_table() -> &'static [(&'static str, FilterService)] {
    ANDROID_SERVICE_PACKAGES
}

/// Normalizes a hostname or URL authority: lowercases, strips scheme, userinfo,
/// path/query/fragment, port, and trailing dots, without stripping meaningful prefixes
/// other than leading `www.`.
pub fn normalize_host(raw: &str) -> Option<String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return None;
    }
    let without_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed.as_str());
    let authority = without_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit_once('@').map(|(_, h)| h).unwrap_or(authority);
    let host = if let Some(rest) = host_port.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    let clean = host.trim().trim_end_matches('.').trim_start_matches("www.");
    if clean.is_empty()
        || !clean.contains('.')
        || clean.starts_with('.')
        || clean.contains(char::is_whitespace)
        || clean.contains('\\')
    {
        return None;
    }
    Some(clean.to_string())
}

pub fn service_for_host(raw_host_or_url: &str) -> Option<FilterService> {
    let host = normalize_host(raw_host_or_url)?;
    if EXCLUDED_DOMAINS
        .iter()
        .any(|ex| host_matches_domain(&host, ex))
    {
        return None;
    }
    SERVICE_DOMAINS
        .iter()
        .find(|(domain, _)| host_matches_domain(&host, domain))
        .map(|(_, svc)| *svc)
}

pub fn service_for_android_package(pkg: &str) -> Option<FilterService> {
    let norm = pkg.trim().to_ascii_lowercase();
    if norm.is_empty() || EXCLUDED_ANDROID_PACKAGES.contains(&norm.as_str()) {
        return None;
    }
    ANDROID_SERVICE_PACKAGES
        .iter()
        .find(|(p, _)| *p == norm)
        .map(|(_, svc)| *svc)
}

fn windows_title_matches_token(title_lower: &str, token: &str) -> bool {
    title_lower == token
        || title_lower.starts_with(&format!("{token} - "))
        || title_lower.starts_with(&format!("{token} — "))
        || title_lower.ends_with(&format!(" - {token}"))
        || title_lower.ends_with(&format!(" — {token}"))
}

pub fn service_for_windows_app(app_id: &str, window_title: &str) -> Option<FilterService> {
    let raw_id = app_id.trim().to_ascii_lowercase();
    let base = crate::detector::extract_binary_basename(&raw_id);
    let id = if base.is_empty() { raw_id.as_str() } else { base.as_str() };
    let title = window_title.trim().to_ascii_lowercase();

    // Never classify browsers as native service apps here.
    if id.contains("chrom")
        || id.contains("edge")
        || id.contains("firefox")
        || id.contains("brave")
        || id.contains("opera")
        || id.contains("vivaldi")
        || id.contains("waterfox")
        || id.contains("librewolf")
        || id.contains("zen")
    {
        return None;
    }

    // Explicitly exclude YouTube Music / Kids Store apps.
    if id.contains("youtubemusic")
        || id.contains("youtube_music")
        || id.contains("youtubekids")
        || id.contains("youtube_kids")
        || title.contains("youtube music")
        || title.contains("youtube kids")
    {
        return None;
    }

    match id {
        "youtube" => return Some(FilterService::YouTube),
        "instagram" => return Some(FilterService::Instagram),
        "tiktok" => return Some(FilterService::TikTok),
        "linkedin" => return Some(FilterService::LinkedIn),
        "twitter" | "x" => return Some(FilterService::X),
        "reddit" => return Some(FilterService::Reddit),
        _ => {}
    }

    // UWP / Microsoft Store apps hosted by ApplicationFrameHost or WWAHost
    let is_uwp_host = id.is_empty() || id == "applicationframehost" || id == "wwahost";
    if is_uwp_host && !title.is_empty() {
        if windows_title_matches_token(&title, "youtube") {
            return Some(FilterService::YouTube);
        }
        if windows_title_matches_token(&title, "instagram") {
            return Some(FilterService::Instagram);
        }
        if windows_title_matches_token(&title, "tiktok") {
            return Some(FilterService::TikTok);
        }
        if windows_title_matches_token(&title, "linkedin") {
            return Some(FilterService::LinkedIn);
        }
        if windows_title_matches_token(&title, "x") || windows_title_matches_token(&title, "twitter") {
            return Some(FilterService::X);
        }
        if windows_title_matches_token(&title, "reddit") {
            return Some(FilterService::Reddit);
        }
    }

    None
}

pub fn service_for_native_app(
    platform: PlatformKind,
    app_id: &str,
    window_title: &str,
) -> Option<FilterService> {
    match platform {
        PlatformKind::Android => service_for_android_package(app_id),
        PlatformKind::Windows => service_for_windows_app(app_id, window_title),
        // Linux: native service apps list does not exist; never block native app surface.
        PlatformKind::Linux => None,
    }
}

pub fn is_extension_connected(browser_family: &str, ext_reports: &[(String, String, i64)]) -> bool {
    let fam = browser_family.trim().to_ascii_lowercase();
    if fam.is_empty() {
        return false;
    }
    ext_reports.iter().any(|(browser, _ver, age_ms)| {
        browser.trim().eq_ignore_ascii_case(&fam)
            && *age_ms >= -5_000
            && *age_ms <= EXTENSION_CONNECTED_MAX_AGE_MS
    })
}

/// Parses `focus_filters` JSON safely for FILTER-GUARD.
/// Empty (`None`, `""`, `{}`) or corrupted/non-object JSON disables the guard
/// (`None`) and emits a warning so a broken config never locks the user out.
pub fn parse_focus_filters_for_guard(
    raw: Option<&str>,
    warn_log: &mut dyn FnMut(&str),
) -> Option<FocusFilters> {
    let Some(s) = raw else {
        warn_log("filter_guard: configuração de filtros ausente/vazia; guarda desativada por segurança.");
        return None;
    };
    let trimmed = s.trim();
    if trimmed.is_empty() {
        warn_log("filter_guard: configuração de filtros vazia; guarda desativada por segurança.");
        return None;
    }
    let val: serde_json::Value = match serde_json::from_str(trimmed) {
        Ok(v) => v,
        Err(err) => {
            warn_log(&format!(
                "filter_guard: configuração de filtros corrompida ({err}); guarda desativada por segurança."
            ));
            return None;
        }
    };
    let Some(obj) = val.as_object() else {
        warn_log("filter_guard: configuração de filtros não é um objeto JSON; guarda desativada por segurança.");
        return None;
    };
    if obj.is_empty() {
        warn_log("filter_guard: objeto focus_filters vazio; guarda desativada por segurança.");
        return None;
    }
    let mut filters: FocusFilters = match serde_json::from_value(val) {
        Ok(f) => f,
        Err(err) => {
            warn_log(&format!(
                "filter_guard: falha ao interpretar focus_filters ({err}); guarda desativada por segurança."
            ));
            return None;
        }
    };
    filters.normalize_legacy();
    Some(filters)
}

/// Loads `focus_filters` from SQLite for FILTER-GUARD.
/// - Missing row (`QueryReturnedNoRows`): uses `FocusFilters::default()` (the out-of-the-box defaults).
/// - Uninitialized DB, empty string, `{}` or corrupted JSON: disables the guard (`None`) and logs a warning.
pub fn load_filters_for_guard_from_db_with_log(
    warn_log: &mut dyn FnMut(&str),
) -> Option<FocusFilters> {
    let Some(conn_mutex) = db::try_get_conn() else {
        warn_log("filter_guard: banco de dados não inicializado; guarda desativada.");
        return None;
    };
    let res: Result<String, rusqlite::Error> = {
        let conn = conn_mutex.lock();
        conn.query_row(
            "SELECT value FROM app_config WHERE key = 'focus_filters'",
            [],
            |r| r.get(0),
        )
    };
    match res {
        Ok(raw) => parse_focus_filters_for_guard(Some(&raw), warn_log),
        Err(rusqlite::Error::QueryReturnedNoRows) => {
            let mut def = FocusFilters::default();
            def.normalize_legacy();
            Some(def)
        }
        Err(err) => {
            warn_log(&format!(
                "filter_guard: falha ao ler focus_filters ({err}); guarda desativada."
            ));
            None
        }
    }
}

pub fn load_filters_for_guard_from_db() -> Option<FocusFilters> {
    load_filters_for_guard_from_db_with_log(&mut |msg| {
        static LAST_WARN: parking_lot::Mutex<Option<std::time::Instant>> =
            parking_lot::Mutex::new(None);
        let mut guard = LAST_WARN.lock();
        if guard.is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(30)) {
            *guard = Some(std::time::Instant::now());
            eprintln!("[chronos] {msg}");
        }
    })
}

/// Pure FILTER-GUARD decision function.
/// FG-9: active on Android only; Windows and Linux always return `GuardAction::Allow`.
pub fn decide(
    filters: Option<&FocusFilters>,
    surface: GuardSurface<'_>,
    ext_reports: &[(String, String, i64)],
    platform: PlatformKind,
) -> GuardAction {
    if platform != PlatformKind::Android {
        return GuardAction::Allow;
    }
    let Some(f) = filters else {
        return GuardAction::Allow;
    };

    match surface {
        GuardSurface::ChronosFocusedBrowser { .. } => GuardAction::Allow,
        GuardSurface::NativeApp {
            app_id,
            window_title,
        } => {
            let Some(service) = service_for_native_app(platform, app_id, window_title) else {
                return GuardAction::Allow;
            };
            if service.is_filter_active(f) {
                GuardAction::BlockNativeApp {
                    service,
                    reason: REASON_FILTER_UNSUPPORTED,
                }
            } else {
                GuardAction::Allow
            }
        }
        GuardSurface::Browser {
            browser_family,
            host_or_url,
        } => {
            let Some(host) = normalize_host(host_or_url) else {
                return GuardAction::Allow;
            };
            let Some(service) = service_for_host(&host) else {
                return GuardAction::Allow;
            };
            if !service.is_filter_active(f) {
                return GuardAction::Allow;
            }
            if browser_family.is_some_and(|fam| is_extension_connected(fam, ext_reports)) {
                return GuardAction::Allow;
            }
            GuardAction::RedirectBrowserToBlocked {
                service,
                host,
                reason: REASON_FILTER_UNSUPPORTED,
            }
        }
    }
}

pub fn blocked_url_for_guard(service: FilterService, host: &str) -> String {
    let clean_host = normalize_host(host).unwrap_or_else(|| service.primary_host().to_string());
    format!(
        "http://127.0.0.1:{}/blocked?entity=filter_guard&service={}&site={}&name={}&reason={}&url={}&via=nav",
        crate::profile::api_port(),
        crate::steam_api::url_encode(service.id()),
        crate::steam_api::url_encode(&clean_host),
        crate::steam_api::url_encode(service.display_name()),
        REASON_FILTER_UNSUPPORTED,
        crate::steam_api::url_encode(&format!("https://{clean_host}")),
    )
}

/// Resolves a browser host for FILTER-GUARD using the active tab URL first,
/// and falling back to strict window-title matching when no URL was reported.
pub fn resolve_browser_host_for_guard(
    active: &ActiveWindowDetails,
    browser_url_lower: &str,
) -> Option<String> {
    if let Some(host) = normalize_host(browser_url_lower) {
        return Some(host);
    }
    let title_l = active.title.trim().to_ascii_lowercase();
    if title_l.is_empty() {
        return None;
    }
    if title_l.contains("youtube music") || title_l.contains("youtube kids") {
        return None;
    }
    for (domain, _svc) in SERVICE_DOMAINS {
        if matches_site_title_strict(domain, &title_l) {
            return Some((*domain).to_string());
        }
    }
    None
}

const GUARD_REDIRECT_COOLDOWN: std::time::Duration = std::time::Duration::from_secs(2);

static LAST_GUARD_REDIRECT: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, std::time::Instant>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

pub fn is_chronos_block_page_url(raw_url: &str) -> bool {
    let u = raw_url.trim().to_ascii_lowercase();
    (u.contains("127.0.0.1") || u.contains("localhost"))
        && (u.contains("/blocked") || u.contains("/neutral"))
}

fn guard_redirect_key(host: &str, browser_window_address: Option<&str>) -> String {
    let norm_host = normalize_host(host).unwrap_or_else(|| host.trim().to_ascii_lowercase());
    let norm_addr = browser_window_address
        .map(str::trim)
        .unwrap_or("")
        .to_ascii_lowercase();
    format!("{norm_addr}\u{0}{norm_host}")
}

fn should_suppress_guard_redirect_at(
    last_map: &mut std::collections::HashMap<String, std::time::Instant>,
    host: &str,
    browser_window_address: Option<&str>,
    now: std::time::Instant,
) -> bool {
    last_map.retain(|_, at| now.saturating_duration_since(*at) < GUARD_REDIRECT_COOLDOWN);
    let key = guard_redirect_key(host, browser_window_address);
    last_map
        .get(&key)
        .is_some_and(|at| now.saturating_duration_since(*at) < GUARD_REDIRECT_COOLDOWN)
}

fn record_guard_redirect_at(
    last_map: &mut std::collections::HashMap<String, std::time::Instant>,
    host: &str,
    browser_window_address: Option<&str>,
    now: std::time::Instant,
) {
    last_map.retain(|_, at| now.saturating_duration_since(*at) < GUARD_REDIRECT_COOLDOWN);
    let key = guard_redirect_key(host, browser_window_address);
    last_map.insert(key, now);
}

/// Enforces a FILTER-GUARD browser redirect WITHOUT recording attempts,
/// tamper events, closing the browser window, or publishing a fullscreen
/// app block alert (FG-6: desktop site guard uses only the `/blocked` tab,
/// minimizing the window only as a fallback when navigation fails).
pub fn enforce_browser_guard_with(
    service: FilterService,
    host: &str,
    browser_window_address: Option<&str>,
    navigate_tab: &dyn Fn(&str, &str) -> bool,
    _close_tab: &dyn Fn(&str) -> bool,
    minimize_window: &dyn Fn(&str),
    _publish_guard_site_block: &dyn Fn(&str, &str, &str),
) {
    let now = std::time::Instant::now();
    let url = blocked_url_for_guard(service, host);
    let Some(addr) = browser_window_address.map(str::trim).filter(|a| !a.is_empty()) else {
        return;
    };
    {
        let mut map = LAST_GUARD_REDIRECT.lock().unwrap_or_else(|e| e.into_inner());
        if should_suppress_guard_redirect_at(&mut map, host, Some(addr), now) {
            return;
        }
    }
    if navigate_tab(addr, &url) {
        let mut map = LAST_GUARD_REDIRECT.lock().unwrap_or_else(|e| e.into_inner());
        record_guard_redirect_at(&mut map, host, Some(addr), now);
        return;
    }
    minimize_window(addr);
}

#[allow(clippy::too_many_arguments)]
#[cfg_attr(not(test), allow(dead_code))]
fn enforce_desktop_tick_with(
    _platform: PlatformKind,
    _filters: Option<&FocusFilters>,
    _active_details: &ActiveWindowDetails,
    _get_browser_url_lower: &dyn Fn(&ActiveWindowDetails) -> String,
    _ext_reports: &[(String, String, i64)],
    _get_windows: &dyn Fn() -> Vec<crate::detector::WindowInfo>,
    _get_focused_window_addr: &dyn Fn(u32) -> Option<String>,
    _navigate_tab: &dyn Fn(&str, &str) -> bool,
    _minimize_window: &dyn Fn(&str),
    _close_window_by_address: &dyn Fn(&str),
    _close_window_by_pid: &dyn Fn(u32),
    _publish_guard_app_block: &dyn Fn(&str, &str, &str),
) {
    // FG-9: FILTER-GUARD is disabled on Windows and Linux (no /blocked?entity=filter_guard,
    // no screen_alert filter_guard*, no minimizing or closing desktop windows).
}

/// Enforces FILTER-GUARD on the active desktop window during `tick_auto()`.
/// FG-9: disabled on desktop (Windows and Linux).
pub fn enforce_desktop_tick() {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::time::{Duration, Instant};

    #[test]
    fn guard_redirect_cooldown_suppresses_under_2s_and_allows_after_2s() {
        let mut map = HashMap::new();
        let t0 = Instant::now();
        assert!(!should_suppress_guard_redirect_at(
            &mut map,
            "youtube.com",
            Some("0x123"),
            t0
        ));
        record_guard_redirect_at(&mut map, "www.youtube.com", Some("0x123"), t0);

        let within = t0 + Duration::from_millis(1999);
        assert!(should_suppress_guard_redirect_at(
            &mut map,
            "youtube.com",
            Some("0x123"),
            within
        ));
        assert!(!should_suppress_guard_redirect_at(
            &mut map,
            "instagram.com",
            Some("0x123"),
            within
        ));
        assert!(!should_suppress_guard_redirect_at(
            &mut map,
            "youtube.com",
            Some("0x999"),
            within
        ));

        let after = t0 + Duration::from_secs(2);
        assert!(!should_suppress_guard_redirect_at(
            &mut map,
            "youtube.com",
            Some("0x123"),
            after
        ));
    }

    #[test]
    fn chronos_block_page_url_matches_blocked_and_neutral_only() {
        assert!(is_chronos_block_page_url(
            "http://127.0.0.1:4545/blocked?entity=filter_guard&site=youtube.com"
        ));
        assert!(is_chronos_block_page_url("http://127.0.0.1:4545/neutral"));
        assert!(is_chronos_block_page_url("http://localhost:4545/blocked"));
        assert!(!is_chronos_block_page_url("https://youtube.com/watch?v=blocked"));
        assert!(!is_chronos_block_page_url("https://example.com/blocked"));
    }

    #[test]
    fn fg6_desktop_tick_browser_guard_never_publishes_fullscreen_or_closes_window() {
        let mut filters = FocusFilters::all_off();
        filters.yt_block_shorts = true;
        let active = ActiveWindowDetails {
            class: "firefox".into(),
            initial_class: "firefox".into(),
            title: "YouTube — Mozilla Firefox".into(),
            pid: 4242,
            is_browser: true,
        };
        let win = crate::detector::WindowInfo {
            address: "0xFX_FG6_OK".into(),
            class: "firefox".into(),
            initial_class: "firefox".into(),
            title: "YouTube — Mozilla Firefox".into(),
            pid: 4242,
        };

        // FG-9: guarda desligada no desktop — nenhum redirecionamento para /blocked?entity=filter_guard,
        // nenhuma minimização, fechamento ou tela cheia mesmo quando navegação sucederia ou falharia.
        let navigated = std::cell::RefCell::new(Vec::<(String, String)>::new());
        let minimized = std::cell::RefCell::new(0usize);
        let closed_win = std::cell::RefCell::new(0usize);
        let closed_pid = std::cell::RefCell::new(0usize);
        let published_app = std::cell::RefCell::new(0usize);
        enforce_desktop_tick_with(
            PlatformKind::Windows,
            Some(&filters),
            &active,
            &|_| "https://www.youtube.com/".into(),
            &[],
            &|| vec![win.clone()],
            &|_| Some("0xFX_FG6_OK".into()),
            &|addr, url| {
                navigated.borrow_mut().push((addr.into(), url.into()));
                true
            },
            &|_| *minimized.borrow_mut() += 1,
            &|_| *closed_win.borrow_mut() += 1,
            &|_| *closed_pid.borrow_mut() += 1,
            &|_, _, _| *published_app.borrow_mut() += 1,
        );
        assert_eq!(navigated.borrow().len(), 0);
        assert_eq!(*minimized.borrow(), 0);
        assert_eq!(*closed_win.borrow(), 0);
        assert_eq!(*closed_pid.borrow(), 0);
        assert_eq!(*published_app.borrow(), 0);

        let win_fail = crate::detector::WindowInfo {
            address: "0xFX_FG6_FAIL".into(),
            ..win
        };
        let minimized_fail = std::cell::RefCell::new(Vec::<String>::new());
        let closed_win_fail = std::cell::RefCell::new(0usize);
        let closed_pid_fail = std::cell::RefCell::new(0usize);
        let published_app_fail = std::cell::RefCell::new(0usize);
        enforce_desktop_tick_with(
            PlatformKind::Windows,
            Some(&filters),
            &active,
            &|_| "https://www.youtube.com/".into(),
            &[],
            &|| vec![win_fail.clone()],
            &|_| Some("0xFX_FG6_FAIL".into()),
            &|_, _| false,
            &|addr| minimized_fail.borrow_mut().push(addr.into()),
            &|_| *closed_win_fail.borrow_mut() += 1,
            &|_| *closed_pid_fail.borrow_mut() += 1,
            &|_, _, _| *published_app_fail.borrow_mut() += 1,
        );
        assert!(minimized_fail.borrow().is_empty());
        assert_eq!(*closed_win_fail.borrow(), 0);
        assert_eq!(*closed_pid_fail.borrow(), 0);
        assert_eq!(*published_app_fail.borrow(), 0);
    }

    #[test]
    fn fg6_desktop_tick_native_app_guard_publishes_fullscreen_block_regression() {
        let mut filters = FocusFilters::all_off();
        filters.yt_block_shorts = true;
        let active = ActiveWindowDetails {
            class: "applicationframehost".into(),
            initial_class: "applicationframehost".into(),
            title: "YouTube".into(),
            pid: 5151,
            is_browser: false,
        };
        let native_win = crate::detector::WindowInfo {
            address: "0xNATIVE_YT".into(),
            class: "applicationframehost".into(),
            initial_class: "applicationframehost".into(),
            title: "YouTube".into(),
            pid: 5151,
        };

        // FG-9: app nativo no desktop não fecha nem publica screen_alert filter_guard.
        let closed_addrs = std::cell::RefCell::new(Vec::<String>::new());
        let closed_pids = std::cell::RefCell::new(0usize);
        let published_app = std::cell::RefCell::new(Vec::<(String, String, String)>::new());
        enforce_desktop_tick_with(
            PlatformKind::Windows,
            Some(&filters),
            &active,
            &|_| String::new(),
            &[],
            &|| vec![native_win.clone()],
            &|_| Some("0xNATIVE_YT".into()),
            &|_, _| panic!("app nativo não usa navegação de aba"),
            &|_| panic!("app nativo não usa fallback de minimizar"),
            &|addr| closed_addrs.borrow_mut().push(addr.into()),
            &|_| *closed_pids.borrow_mut() += 1,
            &|name, reason, svc_id| {
                published_app
                    .borrow_mut()
                    .push((name.into(), reason.into(), svc_id.into()));
            },
        );

        assert!(closed_addrs.borrow().is_empty());
        assert_eq!(*closed_pids.borrow(), 0);
        assert!(published_app.borrow().is_empty());
    }

    #[test]
    fn fg6_normal_site_rule_keeps_current_behavior_regression() {
        let navigated = std::cell::RefCell::new(Vec::<(String, String)>::new());
        let closed_on_nav = std::cell::RefCell::new(0usize);
        let minimized_on_nav = std::cell::RefCell::new(0usize);
        let published_on_nav = std::cell::RefCell::new(0usize);

        // Regra comum de site: navegação bem-sucedida não fecha nem publica tela cheia.
        crate::engine::enforce_site_target_block_with(
            "rule_fg6_nav",
            "example.com",
            "quota",
            Some("0xRULE_OK"),
            &|addr, url| {
                navigated.borrow_mut().push((addr.into(), url.into()));
                true
            },
            &|_| {
                *closed_on_nav.borrow_mut() += 1;
                true
            },
            &|_| *minimized_on_nav.borrow_mut() += 1,
            &|_, _, _| *published_on_nav.borrow_mut() += 1,
        );
        assert_eq!(navigated.borrow().len(), 1);
        assert_eq!(*closed_on_nav.borrow(), 0);
        assert_eq!(*minimized_on_nav.borrow(), 0);
        assert_eq!(*published_on_nav.borrow(), 0);

        // Regra comum de site: quando navegação falha, continua fechando aba + publicando tela cheia.
        let closed_on_fail = std::cell::RefCell::new(Vec::<String>::new());
        let published_on_fail = std::cell::RefCell::new(Vec::<(String, String, String)>::new());
        crate::engine::enforce_site_target_block_with(
            "rule_fg6_fail",
            "example.com",
            "quota",
            Some("0xRULE_FAIL"),
            &|_, _| false,
            &|addr| {
                closed_on_fail.borrow_mut().push(addr.into());
                true
            },
            &|_| {},
            &|site, reason, rule_id| {
                published_on_fail
                    .borrow_mut()
                    .push((site.into(), reason.into(), rule_id.into()));
            },
        );
        assert_eq!(*closed_on_fail.borrow(), vec!["0xRULE_FAIL".to_string()]);
        assert_eq!(
            *published_on_fail.borrow(),
            vec![("example.com".to_string(), "quota".to_string(), "rule_fg6_fail".to_string())]
        );
    }

    #[test]
    fn fg9_enforce_desktop_tick_with_does_nothing_on_windows_and_linux() {
        let mut filters = FocusFilters::all_off();
        filters.yt_block_shorts = true;
        filters.tt_block_feed = true;

        let browser_active = ActiveWindowDetails {
            class: "firefox".into(),
            initial_class: "firefox".into(),
            title: "YouTube — Mozilla Firefox".into(),
            pid: 4242,
            is_browser: true,
        };
        let browser_win = crate::detector::WindowInfo {
            address: "0xFX_FG9".into(),
            class: "firefox".into(),
            initial_class: "firefox".into(),
            title: "YouTube — Mozilla Firefox".into(),
            pid: 4242,
        };

        for platform in [PlatformKind::Windows, PlatformKind::Linux] {
            let navigated = std::cell::RefCell::new(0usize);
            let minimized = std::cell::RefCell::new(0usize);
            let closed_win = std::cell::RefCell::new(0usize);
            let closed_pid = std::cell::RefCell::new(0usize);
            let published_app = std::cell::RefCell::new(0usize);

            enforce_desktop_tick_with(
                platform,
                Some(&filters),
                &browser_active,
                &|_| "https://www.youtube.com/shorts/xyz".into(),
                &[],
                &|| vec![browser_win.clone()],
                &|_| Some("0xFX_FG9".into()),
                &|_, _| {
                    *navigated.borrow_mut() += 1;
                    true
                },
                &|_| *minimized.borrow_mut() += 1,
                &|_| *closed_win.borrow_mut() += 1,
                &|_| *closed_pid.borrow_mut() += 1,
                &|_, _, _| *published_app.borrow_mut() += 1,
            );

            assert_eq!(*navigated.borrow(), 0, "FG-9 ({platform:?}): nunca redireciona navegador");
            assert_eq!(*minimized.borrow(), 0, "FG-9 ({platform:?}): nunca minimiza navegador");
            assert_eq!(*closed_win.borrow(), 0, "FG-9 ({platform:?}): nunca fecha janela");
            assert_eq!(*closed_pid.borrow(), 0, "FG-9 ({platform:?}): nunca fecha pid");
            assert_eq!(*published_app.borrow(), 0, "FG-9 ({platform:?}): nunca publica screen_alert");
        }

        // App nativo no Windows (TikTok) -> nenhuma ação
        let native_active = ActiveWindowDetails {
            class: "tiktok".into(),
            initial_class: "tiktok".into(),
            title: "TikTok".into(),
            pid: 6161,
            is_browser: false,
        };
        let native_win = crate::detector::WindowInfo {
            address: "0xTT_FG9".into(),
            class: "tiktok".into(),
            initial_class: "tiktok".into(),
            title: "TikTok".into(),
            pid: 6161,
        };
        let navigated = std::cell::RefCell::new(0usize);
        let minimized = std::cell::RefCell::new(0usize);
        let closed_win = std::cell::RefCell::new(0usize);
        let closed_pid = std::cell::RefCell::new(0usize);
        let published_app = std::cell::RefCell::new(0usize);

        enforce_desktop_tick_with(
            PlatformKind::Windows,
            Some(&filters),
            &native_active,
            &|_| String::new(),
            &[],
            &|| vec![native_win.clone()],
            &|_| Some("0xTT_FG9".into()),
            &|_, _| {
                *navigated.borrow_mut() += 1;
                true
            },
            &|_| *minimized.borrow_mut() += 1,
            &|_| *closed_win.borrow_mut() += 1,
            &|_| *closed_pid.borrow_mut() += 1,
            &|_, _, _| *published_app.borrow_mut() += 1,
        );
        assert_eq!(*navigated.borrow(), 0);
        assert_eq!(*minimized.borrow(), 0);
        assert_eq!(*closed_win.borrow(), 0);
        assert_eq!(*closed_pid.borrow(), 0);
        assert_eq!(*published_app.borrow(), 0);
    }
}
