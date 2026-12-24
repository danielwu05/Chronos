//! Desktop pill: the Chronos HUD, on screen from login. It replaced the browser
//! extension's pill and has the same features, drawn by the daemon via the platform
//! HUD host ([`crate::platform::PillHost`], Wayland layer-shell on Linux): always on top.
//!
//! - Compact: [eye] • "YouTube · 23:41" — the counted entity with the least time left;
//!   with a browser focused, the rule of the current tab's site ("Navegação livre").
//! - Click: panel with two tabs.
//!   * Tempo: current session (left, used, quota, tokens, what is being monitored) and
//!     every limit; groups expand to show their sites and apps.
//!   * Filtros: pill opacity / size / "hide to eye", every focus filter switch
//!     (Detox, YouTube, Instagram, TikTok, Reddit, X, LinkedIn) and Launchers & games:
//!     on/off plus tags and game names with Steam suggestions (Anti-Bypass locks
//!     removals). Changes show a short toast.
//!   Header buttons: hide the pill, open the Chronos window, close the panel.
//! - Drag (pill, eye or panel): moves it; the position is saved.
//! - Eye button: shrinks it to a draggable eye (click to bring it back).
//! - Optional auto-hide while nothing is being counted; tray menu shows/hides it.
//!
//! On compositors without layer-shell (GNOME) it stays off; the tray icon shows the
//! time left there.

use std::collections::HashSet;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::pill_theme::{self, PillPalette, Rgb};
use crate::platform::{PillFrontend, PillKey, PillSurfacePlan, ScreenRect};

// ------------------------------------------------------------------ settings

const ENABLED_KEY: &str = "desktop_pill_enabled";
const POS_KEY: &str = "desktop_pill_pos";
const EYE_KEY: &str = "desktop_pill_eye";
const AUTOHIDE_KEY: &str = "desktop_pill_autohide";
const AUTO_HIDE_FULLSCREEN_KEY: &str = "desktop_pill_auto_hide_fullscreen";
const HIDE_WHEN_APP_OPEN_KEY: &str = "desktop_pill_hide_when_app_open";
pub const APP_VISIBLE_TTL: Duration = Duration::from_secs(15);
const MARGIN: i32 = 16;

fn cfg(key: &str) -> Option<String> {
    crate::db::try_get_conn().and_then(|_| crate::db::get_config(key))
}

pub fn enabled() -> bool {
    cfg(ENABLED_KEY).map_or(true, |v| v != "0")
}

pub fn set_enabled(on: bool) -> Result<(), String> {
    crate::db::set_config(ENABLED_KEY, if on { "1" } else { "0" }).map_err(|e| e.to_string())?;
    if on {
        // Turning it on also brings back a pill hidden with the eye button.
        let _ = crate::db::set_config(EYE_KEY, "0");
    }
    let _ = crate::db::bump_state_revision();
    SETTINGS_DIRTY.store(true, std::sync::atomic::Ordering::SeqCst);
    Ok(())
}

/// Hide the pill while nothing is being counted (off by default).
pub fn autohide() -> bool {
    cfg(AUTOHIDE_KEY).is_some_and(|v| v == "1")
}

pub fn set_autohide(on: bool) -> Result<(), String> {
    crate::db::set_config(AUTOHIDE_KEY, if on { "1" } else { "0" }).map_err(|e| e.to_string())?;
    let _ = crate::db::bump_state_revision();
    SETTINGS_DIRTY.store(true, std::sync::atomic::Ordering::SeqCst);
    Ok(())
}

/// Hide the pill while a fullscreen window is focused and screen sharing is active (on by default).
pub fn auto_hide_fullscreen() -> bool {
    cfg(AUTO_HIDE_FULLSCREEN_KEY).map_or(true, |v| v != "0" && v != "false")
}

pub fn set_auto_hide_fullscreen(on: bool) -> Result<(), String> {
    crate::db::set_config(AUTO_HIDE_FULLSCREEN_KEY, if on { "1" } else { "0" })
        .map_err(|e| e.to_string())?;
    let _ = crate::db::bump_state_revision();
    SETTINGS_DIRTY.store(true, std::sync::atomic::Ordering::SeqCst);
    Ok(())
}

/// Pure decision: hide the pill only when the toggle is enabled, the focused window
/// is in fullscreen, and screen sharing is active.
pub fn should_auto_hide(fullscreen: bool, sharing: bool, toggle: bool) -> bool {
    toggle && fullscreen && sharing
}

/// Hide the pill while the main Chronos window is open/visible (off by default).
pub fn hide_when_app_open() -> bool {
    cfg(HIDE_WHEN_APP_OPEN_KEY).is_some_and(|v| v == "1" || v == "true")
}

pub fn set_hide_when_app_open(on: bool) -> Result<(), String> {
    crate::db::set_config(HIDE_WHEN_APP_OPEN_KEY, if on { "1" } else { "0" })
        .map_err(|e| e.to_string())?;
    let _ = crate::db::bump_state_revision();
    SETTINGS_DIRTY.store(true, std::sync::atomic::Ordering::SeqCst);
    Ok(())
}

/// Deadline until which the main app window is considered open (heartbeat safety TTL).
static APP_VISIBLE_UNTIL: parking_lot::Mutex<Option<Instant>> = parking_lot::Mutex::new(None);

/// Pure decision: hide the pill only when the toggle is enabled and the app's
/// visibility heartbeat is still valid (`now < app_visible_until`).
pub fn should_hide_for_app(toggle: bool, app_visible_until: Option<Instant>, now: Instant) -> bool {
    toggle && app_visible_until.is_some_and(|until| now < until)
}

pub fn app_visible_until() -> Option<Instant> {
    *APP_VISIBLE_UNTIL.lock()
}

pub fn set_app_visible(visible: bool) {
    set_app_visible_at(visible, Instant::now());
}

pub fn set_app_visible_at(visible: bool, now: Instant) {
    let mut guard = APP_VISIBLE_UNTIL.lock();
    if visible {
        let was_active = guard.is_some_and(|until| now < until);
        *guard = Some(now + APP_VISIBLE_TTL);
        drop(guard);
        if !was_active {
            mark_dirty();
        }
    } else {
        *guard = None;
        drop(guard);
        mark_dirty();
    }
}

/// Set when the visibility changes from outside the pill thread (shortcut, tray,
/// settings) so the pill reacts at once instead of on its next 1 s refresh.
static SETTINGS_DIRTY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn mark_dirty() {
    SETTINGS_DIRTY.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// Alt+Shift+C (like the browser pill): visible -> fully hidden (no eye left on
/// screen); hidden or shrunk to the eye -> visible. Returns whether it is now visible.
pub fn toggle_visibility() -> Result<bool, String> {
    let eye = cfg(EYE_KEY).is_some_and(|v| v == "1");
    let shown = if !enabled() || eye {
        set_enabled(true)?; // also clears the eye
        true
    } else {
        set_enabled(false)?;
        false
    };
    SETTINGS_DIRTY.store(true, std::sync::atomic::Ordering::SeqCst);
    Ok(shown)
}

/// Global shortcut text shown in the app.
pub const SHORTCUT: &str = "Alt+Shift+C";

/// Forgets a dragged position (the pill goes back to the bottom-right corner).
pub fn reset_position() -> Result<(), String> {
    crate::db::set_config(POS_KEY, "").map_err(|e| e.to_string())
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Settings {
    enabled: bool,
    alpha: f32,
    scale: f32,
    hide_to_eye: bool,
    eye: bool,
    autohide: bool,
    auto_hide_fullscreen: bool,
    hide_when_app_open: bool,
    pos: Option<(i32, i32)>,
    pos_screen: Option<(i32, i32)>,
}

fn parse_saved_pill_pos(raw: &str) -> Option<((i32, i32), Option<(i32, i32)>)> {
    let (xy_part, screen_part) = match raw.split_once('@') {
        Some((xy, sc)) => (xy, Some(sc)),
        None => (raw, None),
    };
    let (x, y) = xy_part.split_once(',')?;
    let pos = (x.trim().parse().ok()?, y.trim().parse().ok()?);
    let screen = screen_part.and_then(|sc| {
        let (w, h) = sc.split_once(',')?;
        let sw: i32 = w.trim().parse().ok()?;
        let sh: i32 = h.trim().parse().ok()?;
        (sw > 0 && sh > 0).then_some((sw, sh))
    });
    Some((pos, screen))
}

fn resolve_pill_anchor(
    pos: Option<(i32, i32)>,
    pos_screen: Option<(i32, i32)>,
    compact: (i32, i32),
    usable: Option<ScreenRect>,
    output_size: (i32, i32),
) -> (bool, (i32, i32)) {
    let (ow, oh) = output_size;
    let area = usable.unwrap_or(ScreenRect { x: 0, y: 0, w: ow, h: oh });
    // Taskbar thickness on the right and bottom edges (0 when it is elsewhere, hidden or not known).
    let (inset_r, inset_b) = ((ow - area.x - area.w).max(0), (oh - area.y - area.h).max(0));
    let default_anchor = (ow - inset_r - MARGIN, oh - inset_b - MARGIN);
    let Some((x, y)) = pos else {
        return (false, default_anchor);
    };
    match pos_screen {
        // Saved by a version that measured from the area without the taskbar.
        Some(screen) if screen != output_size && screen == (area.w, area.h) => {
            (false, (x + area.x + compact.0, y + area.y + compact.1))
        }
        Some((sw, sh)) if (sw, sh) != output_size => {
            let right_dist = sw - (x + compact.0);
            let bottom_dist = sh - (y + compact.1);
            // Put over the taskbar on purpose: keep the exact distance instead of the default margin.
            let on_taskbar = right_dist < inset_r || bottom_dist < inset_b;
            let was_near_corner = (right_dist - inset_r).abs() <= MARGIN + 48
                && (bottom_dist - inset_b).abs() <= MARGIN + 48;
            if was_near_corner && !on_taskbar {
                return (true, default_anchor);
            }
            let min_dist = if on_taskbar { 0 } else { MARGIN };
            let ax = if x + compact.0 / 2 >= sw / 2 {
                ow - right_dist.max(min_dist)
            } else {
                x + compact.0
            };
            let ay = if y + compact.1 / 2 >= sh / 2 {
                oh - bottom_dist.max(min_dist)
            } else {
                y + compact.1
            };
            (false, (ax, ay))
        }
        None => (true, default_anchor),
        _ => (false, (x + compact.0, y + compact.1)),
    }
}

fn read_settings() -> Settings {
    // Before the database is open (daemon startup), use the defaults.
    let filters = match crate::db::try_get_conn() {
        Some(_) => crate::db::get_focus_filters(),
        None => crate::db::FocusFilters::default(),
    };
    let parsed_pos = cfg(POS_KEY).and_then(|p| parse_saved_pill_pos(&p));
    Settings {
        enabled: enabled(),
        alpha: crate::db::clamp_hud_alpha(filters.hud_alpha) as f32,
        scale: crate::db::clamp_hud_scale(filters.hud_scale) as f32,
        hide_to_eye: filters.hud_hide_to_eye,
        eye: cfg(EYE_KEY).is_some_and(|v| v == "1"),
        autohide: autohide(),
        auto_hide_fullscreen: auto_hide_fullscreen(),
        hide_when_app_open: hide_when_app_open(),
        pos: parsed_pos.map(|(p, _)| p),
        pos_screen: parsed_pos.and_then(|(_, s)| s),
    }
}

// ------------------------------------------------------------------ data

#[derive(Clone, Debug, PartialEq)]
pub enum Hero {
    Rule {
        name: String,
        remaining: i64,
        consumed: i64,
        quota: i64,
        blocked: bool,
        counting: bool,
        /// Site host when the rule matched the browser tab.
        host: Option<String>,
        /// Detected activity label (focused app/site/group or background playback).
        activity: Option<String>,
    },
    FreeBrowsing {
        host: String,
    },
    Idle,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub remaining: i64,
    pub blocked: bool,
    pub counting: bool,
    /// Group members: (is_site, label).
    pub items: Vec<(bool, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub hero: Hero,
    pub rows: Vec<Row>,
    pub tokens: i64,
}

impl Snapshot {
    fn empty() -> Self {
        Snapshot { hero: Hero::Idle, rows: Vec::new(), tokens: 0 }
    }
}

pub fn format_remaining(secs: i64) -> String {
    let s = secs.max(0);
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

/// Urgency of a remaining time: 0 = plenty, 1 = under 10 min, 2 = under 2 min.
pub fn urgency(remaining: i64) -> u8 {
    if remaining < 120 {
        2
    } else if remaining < 600 {
        1
    } else {
        0
    }
}

/// Kept for the tray: what is counted with the least time left.
#[derive(Debug, Clone, PartialEq)]
pub struct PillContent {
    pub text: String,
    pub urgency: u8,
}

pub fn content_for(counting: &[(String, i64)]) -> Option<PillContent> {
    let (name, rem) = counting.iter().min_by_key(|(_, r)| *r)?;
    Some(PillContent { text: format!("{name} · {}", format_remaining(*rem)), urgency: urgency(*rem) })
}

/// The counted entity with the least time left right now: (name, remaining seconds).
pub fn counting_now() -> Option<(String, i64)> {
    crate::engine::get_all_site_rules_status()
        .into_iter()
        .filter(|s| !s.is_blocked && s.daily_quota_seconds > 0 && crate::engine::is_entity_counting(&s.entity_id))
        .map(|s| (crate::i18n::tr_msg(&s.display_name), s.remaining_seconds))
        .min_by_key(|(_, r)| *r)
}

fn url_host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split(['/', '?', '#', ':']).next().unwrap_or("").trim_start_matches("www.").to_string()
}

/// Strips trailing browser branding from a lowercased window title so it can be
/// compared against the active browser tab title.
fn strip_browser_suffix(win_lower: &str) -> &str {
    let t = win_lower.trim();
    const SUFFIXES: &[&str] = &[
        " - google chrome",
        " - chromium",
        " - brave",
        " - microsoft edge",
        " - opera",
        " - vivaldi",
        " — mozilla firefox",
        " - mozilla firefox",
        " — zen browser",
        " - zen browser",
        " — waterfox",
        " - waterfox",
        " — librewolf",
        " - librewolf",
    ];
    for suf in SUFFIXES {
        if let Some(stem) = t.strip_suffix(suf) {
            return stem.trim();
        }
    }
    if matches!(
        t,
        "google chrome" | "chromium" | "brave" | "mozilla firefox" | "zen browser" | "waterfox" | "librewolf"
    ) {
        return "";
    }
    t
}

/// Validates `/tmp/chronos_active_tab.json` against freshness and the live browser window
/// title so a quick tab or window switch never shows the previous tab's rule.
fn reconcile_browser_tab(
    active: &crate::detector::ActiveWindowDetails,
    tab_json: Option<&serde_json::Value>,
    now_ms: i64,
) -> Option<(String, String)> {
    if !active.is_browser {
        return None;
    }
    let v = tab_json?;
    let ts = v.get("timestamp_ms").and_then(|t| t.as_i64()).unwrap_or(0);
    if (now_ms - ts).abs() > crate::youtube::ACTIVE_TAB_FRESH_MS {
        return None;
    }
    let url = v.get("url").and_then(|u| u.as_str()).unwrap_or("").trim().to_lowercase();
    if url.is_empty() {
        return None;
    }
    let title = v.get("title").and_then(|t| t.as_str()).unwrap_or("").trim().to_lowercase();
    let source = v
        .get("source")
        .and_then(|s| s.as_str())
        .unwrap_or("extension")
        .trim()
        .to_lowercase();
    let win_lower = active.title.to_lowercase();
    let win_stripped = strip_browser_suffix(&win_lower);
    if source != "proxy" && !title.is_empty() {
        if win_stripped.is_empty() {
            return None;
        }
        let host = url_host(&url);
        let host_root = host.split('.').next().unwrap_or("");
        let prefix: String = win_stripped.chars().take(8).collect();
        let matches = win_stripped == title
            || win_stripped.contains(&title)
            || title.contains(win_stripped)
            || (win_stripped.chars().count() >= 8 && title.contains(&prefix))
            || (host_root.len() >= 3 && win_stripped.contains(host_root));
        if !matches {
            return None;
        }
    }
    Some((url, title))
}

/// Sites, keywords and apps of a rule.
fn rule_members(s: &crate::engine::SiteStatusItem) -> (Vec<String>, Vec<String>) {
    match s.target_type.as_str() {
        "SITE" | "KEYWORD" => {
            let items: Vec<String> = if s.pattern.is_empty() {
                vec![s.entity_id.clone()]
            } else {
                s.pattern
                    .split(',')
                    .map(|p| p.trim().to_string())
                    .filter(|p| !p.is_empty())
                    .collect()
            };
            (items, Vec::new())
        }
        "SITE_GROUP" | "GROUP" => {
            let (sites, apps, keywords) = crate::local_api::parse_group_pattern_details(&s.pattern);
            let mut patterns = sites;
            patterns.extend(keywords);
            let apps = apps
                .iter()
                .filter_map(|a| {
                    a.get("name").or_else(|| a.get("exec")).and_then(|n| n.as_str()).map(str::to_string)
                        .or_else(|| a.as_str().map(str::to_string))
                })
                .collect();
            (patterns, apps)
        }
        _ => (Vec::new(), Vec::new()),
    }
}

/// Whether a rule (site, site group, group, or web-mapped app) covers the browser URL.
#[cfg(test)]
fn rule_matches_url(s: &crate::engine::SiteStatusItem, url: &str) -> bool {
    let host = url_host(url);
    if s.target_type == "APP" {
        let target = if s.pattern.is_empty() { &s.entity_id } else { &s.pattern };
        return app_matches_browser_host(&s.display_name, target, &host);
    }
    if rule_members(s)
        .0
        .iter()
        .any(|p| crate::engine::matches_site_or_keyword(p, "", url, ""))
    {
        return true;
    }
    if s.target_type == "GROUP" {
        let (apps, _) = crate::engine::parse_group_pattern_rich(&s.pattern);
        return apps
            .iter()
            .any(|a| !a.is_launcher() && app_matches_browser_host(&a.name, &a.exec, &host));
    }
    false
}

fn app_matches_browser_host(name: &str, exec: &str, host: &str) -> bool {
    let app = crate::engine::AppTarget {
        name: name.to_string(),
        exec: exec.to_string(),
    };
    crate::engine::app_matches_browser_host(&app, host)
}

trait DetectionEnv {
    fn is_process_running(&mut self, exec: &str) -> bool;
    fn is_steam_appid_running(&mut self, app_id: i64) -> bool;
    fn is_media_playing_for_patterns(&self, patterns: &[String]) -> (bool, Option<String>);
    fn is_url_whitelisted(&self, url: &str, title: &str) -> bool;
    fn is_yt_exempt(&self, yt_related: bool, browser_focused: bool, from_focused_browser: bool) -> bool;
}

static PILL_DETECTOR: std::sync::OnceLock<parking_lot::Mutex<crate::detector::ActivityDetector>> =
    std::sync::OnceLock::new();

fn pill_detector() -> &'static parking_lot::Mutex<crate::detector::ActivityDetector> {
    PILL_DETECTOR.get_or_init(|| parking_lot::Mutex::new(crate::detector::ActivityDetector::new()))
}

struct LiveDetectionEnv;

impl DetectionEnv for LiveDetectionEnv {
    fn is_process_running(&mut self, exec: &str) -> bool {
        pill_detector().lock().is_process_running(exec)
    }
    fn is_steam_appid_running(&mut self, app_id: i64) -> bool {
        pill_detector().lock().is_steam_appid_running(app_id)
    }
    fn is_media_playing_for_patterns(&self, patterns: &[String]) -> (bool, Option<String>) {
        crate::detector::ActivityDetector::is_media_playing_for_patterns(patterns)
    }
    fn is_url_whitelisted(&self, url: &str, title: &str) -> bool {
        crate::proxy::is_whitelisted_target(url, title)
    }
    fn is_yt_exempt(&self, yt_related: bool, browser_focused: bool, from_focused_browser: bool) -> bool {
        crate::youtube::current_exemption(yt_related, browser_focused, from_focused_browser).is_some()
    }
}

struct SnapshotCtx<'a> {
    status: &'a [crate::engine::SiteStatusItem],
    schedules: &'a std::collections::HashMap<String, Option<String>>,
    wl_groups: &'a [crate::db::WhitelistGroupItem],
    active: &'a crate::detector::ActiveWindowDetails,
    browser_ctx: &'a (String, String),
    all_windows: &'a [crate::detector::WindowInfo],
    cur_h: i32,
    cur_m: i32,
    dow: i32,
}

#[derive(Clone, Debug)]
struct EvaluatedRule {
    active: bool,
    focused: bool,
    counting: bool,
    label: Option<String>,
}

fn active_window_matches_app(
    app: &crate::engine::AppTarget,
    active: &crate::detector::ActiveWindowDetails,
    win_lower: &str,
) -> bool {
    if app.is_webapp() {
        return crate::detector::WindowInfo {
            title: String::new(),
            ..active.as_window_info()
        }
        .matches_app(&app.name, &app.exec);
    }

    let name_lower = app.name.trim().to_lowercase();
    let exec_lower = app.exec.trim().to_lowercase();
    let base_exec = crate::detector::extract_binary_basename(&exec_lower);
    let class_hit = (!active.class.is_empty()
        && (active.class == name_lower
            || active.class == exec_lower
            || (!base_exec.is_empty() && active.class == base_exec)))
        || (!active.initial_class.is_empty()
            && (active.initial_class == name_lower
                || active.initial_class == exec_lower
                || (!base_exec.is_empty() && active.initial_class == base_exec)))
        || (!active.is_browser
            && crate::detector::WindowInfo { title: String::new(), ..active.as_window_info() }
                .matches_app(&app.name, &app.exec));
    if class_hit {
        return true;
    }
    !win_lower.is_empty()
        && !active.is_browser
        && !name_lower.is_empty()
        && (win_lower == name_lower
            || win_lower.starts_with(&format!("{name_lower} - "))
            || win_lower.ends_with(&format!(" - {name_lower}")))
}

fn eval_app_activity(
    app: &crate::engine::AppTarget,
    active: &crate::detector::ActiveWindowDetails,
    win_lower: &str,
    browser_host: &str,
    all_windows: &[crate::detector::WindowInfo],
    env: &mut dyn DetectionEnv,
) -> Option<(bool, bool, String)> {
    if app.is_launcher_hosted_game() {
        let steam_app_id = app.extract_steam_app_id();
        if active.as_window_info().matches_game_window(&app.name, steam_app_id) {
            return Some((true, false, format!("Jogo '{}' em foco", app.name)));
        }
        if all_windows
            .iter()
            .any(|w| w.matches_game_window(&app.name, steam_app_id))
        {
            return Some((false, false, format!("Jogo '{}' com janela aberta", app.name)));
        }
        if let Some(appid) = steam_app_id {
            if env.is_steam_appid_running(appid) {
                return Some((false, false, format!("Jogo '{}' em execução (AppID {})", app.name, appid)));
            }
        }
        return None;
    }

    if active_window_matches_app(app, active, win_lower) {
        return Some((true, false, format!("App '{}' em foco", app.name)));
    }
    if !app.is_launcher() && active.is_browser && app_matches_browser_host(&app.name, &app.exec, browser_host) {
        return Some((true, true, format!("App '{}' no navegador", app.name)));
    }
    if all_windows.iter().any(|w| w.matches_app(&app.name, &app.exec)) {
        return Some((false, false, format!("App '{}' com janela aberta", app.name)));
    }
    if !app.is_launcher() && !app.is_webapp() && env.is_process_running(&app.exec) {
        return Some((false, false, format!("App '{}' em 2º plano", app.name)));
    }
    None
}

fn evaluate_rule(
    s: &crate::engine::SiteStatusItem,
    ctx: &SnapshotCtx<'_>,
    env: &mut dyn DetectionEnv,
) -> EvaluatedRule {
    let sched = ctx.schedules.get(&s.entity_id).and_then(|v| v.as_deref());
    let (is_active_day, _) = crate::engine::evaluate_schedule_window(sched, ctx.cur_h, ctx.cur_m, ctx.dow);
    if !is_active_day || crate::db::is_item_in_whitelist_groups(ctx.wl_groups, &s.entity_id) {
        return EvaluatedRule {
            active: false,
            focused: false,
            counting: false,
            label: None,
        };
    }

    let win_lower = ctx.active.title.to_lowercase();
    let (browser_url_lower, browser_title_lower) = (&ctx.browser_ctx.0, &ctx.browser_ctx.1);
    let browser_host = if browser_url_lower.is_empty() {
        String::new()
    } else {
        url_host(browser_url_lower)
    };
    let url_whitelisted = !browser_url_lower.is_empty()
        && env.is_url_whitelisted(browser_url_lower, browser_title_lower);

    let effective_browser_host = if url_whitelisted { "" } else { browser_host.as_str() };
    let mut matched: Option<(bool, bool, String)> = None;

    match s.target_type.as_str() {
        "GROUP" => {
            let (apps, sites) = crate::engine::parse_group_pattern_with_keywords(&s.pattern);
            for app in &apps {
                if crate::db::is_item_in_whitelist_groups(ctx.wl_groups, &app.name)
                    || crate::db::is_item_in_whitelist_groups(ctx.wl_groups, &app.exec)
                {
                    continue;
                }
                if let Some(hit) =
                    eval_app_activity(app, ctx.active, &win_lower, effective_browser_host, ctx.all_windows, env)
                {
                    let focused = hit.0;
                    let take = match &matched {
                        None => true,
                        Some((cur_focused, _, _)) => !*cur_focused && focused,
                    };
                    if take {
                        matched = Some(hit);
                    }
                    if focused {
                        break;
                    }
                }
            }
            if !matched.as_ref().is_some_and(|(f, _, _)| *f) {
                for d in &sites {
                    if crate::db::is_item_in_whitelist_groups(ctx.wl_groups, d) || url_whitelisted {
                        continue;
                    }
                    if crate::engine::matches_site_or_keyword(
                        d,
                        &win_lower,
                        browser_url_lower,
                        browser_title_lower,
                    ) {
                        matched = Some((
                            true,
                            ctx.active.is_browser,
                            format!("Sessão '{}' ativa via web/palavra '{}'", s.display_name, d),
                        ));
                        break;
                    }
                }
            }
            if matched.is_none() {
                let app_names: Vec<String> = apps
                    .iter()
                    .filter(|a| {
                        !crate::db::is_item_in_whitelist_groups(ctx.wl_groups, &a.name)
                            && !crate::db::is_item_in_whitelist_groups(ctx.wl_groups, &a.exec)
                    })
                    .map(|a| a.name.clone())
                    .collect();
                let (has_app_media, app_media_title) = env.is_media_playing_for_patterns(&app_names);
                if has_app_media {
                    matched = Some((
                        false,
                        false,
                        format!(
                            "Sessão '{}' em reprodução: {}",
                            s.display_name,
                            app_media_title.unwrap_or_default()
                        ),
                    ));
                } else {
                    let active_sites: Vec<String> = sites
                        .into_iter()
                        .filter(|d| !crate::db::is_item_in_whitelist_groups(ctx.wl_groups, d))
                        .collect();
                    let (has_media, media_title) = env.is_media_playing_for_patterns(&active_sites);
                    if has_media {
                        matched = Some((
                            false,
                            false,
                            format!(
                                "Sessão '{}' em reprodução: {}",
                                s.display_name,
                                media_title.unwrap_or_default()
                            ),
                        ));
                    }
                }
            }
        }
        "SITE_GROUP" | "KEYWORD" | "SITE" => {
            let items: Vec<String> = if s.pattern.is_empty() {
                vec![s.entity_id.clone()]
            } else if s.pattern.trim().starts_with('{') {
                let (sites, _, keywords) = crate::local_api::parse_group_pattern_details(&s.pattern);
                let mut all = sites;
                all.extend(keywords);
                all
            } else {
                s.pattern
                    .split(',')
                    .map(|p| p.trim().to_string())
                    .filter(|p| !p.is_empty())
                    .collect()
            };
            for item in &items {
                if crate::db::is_item_in_whitelist_groups(ctx.wl_groups, item) || url_whitelisted {
                    continue;
                }
                if crate::engine::matches_site_or_keyword(
                    item,
                    &win_lower,
                    browser_url_lower,
                    browser_title_lower,
                ) {
                    matched = Some((
                        true,
                        ctx.active.is_browser,
                        format!("'{}' ativo via '{}'", s.display_name, item),
                    ));
                    break;
                }
            }
            if matched.is_none() {
                let active_items: Vec<String> = items
                    .into_iter()
                    .filter(|it| !crate::db::is_item_in_whitelist_groups(ctx.wl_groups, it))
                    .collect();
                let (has_media, media_title) = env.is_media_playing_for_patterns(&active_items);
                if has_media {
                    matched = Some((
                        false,
                        false,
                        format!("'{}' em reprodução: {}", s.display_name, media_title.unwrap_or_default()),
                    ));
                }
            }
        }
        _ => {
            let proc_target = if s.pattern.is_empty() { &s.entity_id } else { &s.pattern };
            if !crate::db::is_item_in_whitelist_groups(ctx.wl_groups, &s.display_name)
                && !crate::db::is_item_in_whitelist_groups(ctx.wl_groups, proc_target)
            {
                let app = crate::engine::AppTarget {
                    name: s.display_name.clone(),
                    exec: proc_target.to_string(),
                };
                if let Some(hit) =
                    eval_app_activity(&app, ctx.active, &win_lower, effective_browser_host, ctx.all_windows, env)
                {
                    matched = Some(hit);
                } else {
                    let (has_media, media_title) =
                        env.is_media_playing_for_patterns(&[proc_target.to_string()]);
                    if has_media {
                        matched = Some((
                            false,
                            false,
                            format!("Tocando em 2º plano: {}", media_title.unwrap_or_default()),
                        ));
                    }
                }
            }
        }
    }

    let Some((focused, from_browser, label)) = matched else {
        return EvaluatedRule {
            active: false,
            focused: false,
            counting: false,
            label: None,
        };
    };

    let yt_related = crate::youtube::rule_is_youtube_related(&s.entity_id, &s.display_name, &s.pattern);
    let yt_exempt = env.is_yt_exempt(
        yt_related,
        ctx.active.is_browser,
        from_browser && ctx.active.is_browser,
    );
    let counting = !s.is_blocked && !yt_exempt && s.daily_quota_seconds > 0;
    EvaluatedRule {
        active: true,
        focused,
        counting,
        label: Some(label),
    }
}

fn snapshot_with(ctx: &SnapshotCtx<'_>, env: &mut dyn DetectionEnv) -> Snapshot {
    let tokens = ctx.status.first().map_or(0, |s| s.emergency_tokens_remaining);
    let evals: Vec<EvaluatedRule> = ctx
        .status
        .iter()
        .map(|s| evaluate_rule(s, ctx, env))
        .collect();

    let rows: Vec<Row> = ctx
        .status
        .iter()
        .zip(&evals)
        .filter(|(s, _)| s.daily_quota_seconds > 0 || s.is_blocked)
        .map(|(s, ev)| {
            let items = if matches!(s.target_type.as_str(), "GROUP" | "SITE_GROUP") {
                let (sites, apps) = rule_members(s);
                sites
                    .into_iter()
                    .map(|x| (true, x))
                    .chain(apps.into_iter().map(|x| (false, x)))
                    .collect()
            } else {
                Vec::new()
            };
            Row {
                id: s.entity_id.clone(),
                name: crate::i18n::tr_msg(&s.display_name),
                remaining: s.remaining_seconds,
                blocked: s.is_blocked,
                counting: ev.counting,
                items,
            }
        })
        .collect();

    let make_rule_hero =
        |s: &crate::engine::SiteStatusItem, ev: &EvaluatedRule, host: Option<String>| Hero::Rule {
            name: crate::i18n::tr_msg(&s.display_name),
            remaining: s.remaining_seconds,
            consumed: s.consumed_seconds,
            quota: s.daily_quota_seconds,
            blocked: s.is_blocked,
            counting: ev.counting,
            host,
            activity: ev.label.clone(),
        };

    let browser_host = if ctx.browser_ctx.0.is_empty() {
        String::new()
    } else {
        url_host(&ctx.browser_ctx.0)
    };

    let hero = if ctx.active.is_browser {
        let best_focused = ctx
            .status
            .iter()
            .zip(&evals)
            .filter(|(s, ev)| ev.focused && (s.daily_quota_seconds > 0 || s.is_blocked))
            .min_by_key(|(s, ev)| (!s.is_blocked, !ev.counting, s.remaining_seconds));
        match best_focused {
            Some((s, ev)) => make_rule_hero(
                s,
                ev,
                (!browser_host.is_empty()).then_some(browser_host),
            ),
            None => Hero::FreeBrowsing { host: browser_host },
        }
    } else {
        let best_focused = ctx
            .status
            .iter()
            .zip(&evals)
            .filter(|(s, ev)| ev.focused && (s.daily_quota_seconds > 0 || s.is_blocked))
            .min_by_key(|(s, ev)| (!s.is_blocked, !ev.counting, s.remaining_seconds));
        if let Some((s, ev)) = best_focused {
            make_rule_hero(s, ev, None)
        } else {
            ctx.status
                .iter()
                .zip(&evals)
                .filter(|(s, ev)| ev.active && ev.counting && !s.is_blocked && s.daily_quota_seconds > 0)
                .min_by_key(|(s, _)| s.remaining_seconds)
                .map(|(s, ev)| make_rule_hero(s, ev, None))
                .unwrap_or(Hero::Idle)
        }
    };

    Snapshot { hero, rows, tokens }
}

fn live_browser_context(active: &crate::detector::ActiveWindowDetails) -> (String, String) {
    if !active.is_browser {
        return (String::new(), String::new());
    }
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let tab_json: Option<serde_json::Value> =
        std::fs::read_to_string(crate::detector::WindowInfo::active_tab_file_path())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok());
    if let Some(pair) = reconcile_browser_tab(active, tab_json.as_ref(), now_ms) {
        return pair;
    }
    // Fallback to recent browser history matching the live window title (skipping any stale tab JSON).
    let win_lower = active.title.to_lowercase();
    let win_stripped = strip_browser_suffix(&win_lower);
    if !win_stripped.is_empty() {
        for (h_url, h_title) in crate::detector::ActivityDetector::query_recent_browser_history()
            .into_iter()
            .take(25)
        {
            let host = url_host(&h_url);
            let root = host.split('.').next().unwrap_or("");
            if (!h_title.is_empty() && win_stripped.contains(&h_title))
                || (root.len() >= 3 && win_stripped.contains(root))
            {
                return (h_url, h_title);
            }
        }
    }
    (String::new(), String::new())
}

fn local_dow_hm(conn: &rusqlite::Connection, utc_secs: i64) -> (i32, i32, i32) {
    let info = crate::locked_tz::local_time_info_for_conn(conn, utc_secs);
    (info.dow, info.cur_h, info.cur_m)
}

fn snapshot() -> Snapshot {
    let Some(conn_mutex) = crate::db::try_get_conn() else {
        return Snapshot::empty();
    };
    let _ = crate::locked_tz::locked_tz();
    let (dow, cur_h, cur_m): (i32, i32, i32) = {
        let conn = conn_mutex.lock();
        local_dow_hm(&conn, crate::trusted_time::now_secs())
    };
    let status = crate::engine::get_all_site_rules_status();
    let schedules: std::collections::HashMap<String, Option<String>> = crate::engine::get_all_rules()
        .into_iter()
        .map(|r| (r.entity_id, r.schedule_json))
        .collect();
    let wl_groups = crate::db::get_all_whitelist_groups();
    let active = crate::detector::ActivityDetector::get_active_window_details();
    let browser_ctx = live_browser_context(&active);
    let all_windows = crate::detector::ActivityDetector::get_all_windows_info();
    let ctx = SnapshotCtx {
        status: &status,
        schedules: &schedules,
        wl_groups: &wl_groups,
        active: &active,
        browser_ctx: &browser_ctx,
        all_windows: &all_windows,
        cur_h,
        cur_m,
        dow,
    };
    let mut env = LiveDetectionEnv;
    snapshot_with(&ctx, &mut env)
}

fn t(pt: &str) -> String {
    crate::i18n::tr_msg(pt)
}

/// Compact pill text.
pub fn compact_text(hero: &Hero) -> String {
    match hero {
        Hero::Rule { name, blocked: true, .. } => format!("{name} · {}", t("BLOQUEADO")),
        Hero::Rule { name, remaining, .. } => {
            let name: String = name.chars().take(26).collect();
            format!("{name} · {}", format_remaining(*remaining))
        }
        Hero::FreeBrowsing { .. } => t("Navegação livre"),
        Hero::Idle => "Chronos".to_string(),
    }
}

// ------------------------------------------------------------------ focus filters

#[derive(Clone, Copy)]
enum FilterAccent {
    Primary,
    Warning,
    Danger,
    Muted,
}

impl FilterAccent {
    fn color(self, p: &PillPalette) -> Rgb {
        match self {
            FilterAccent::Primary => p.primary,
            FilterAccent::Warning => p.warning,
            FilterAccent::Danger => p.danger,
            FilterAccent::Muted => p.muted,
        }
    }
}

/// (section title, accent role, [(key, label)]) — the same switches as the browser pill.
const FILTER_GROUPS: &[(&str, FilterAccent, &[(&str, &str)])] = &[
    (
        "DETOX GLOBAL",
        FilterAccent::Primary,
        &[("globalGrayscale", "Modo Preto e Branco (Grayscale)"), ("globalBlockNotifications", "Bloquear Notificações / Badges")],
    ),
    (
        "YOUTUBE",
        FilterAccent::Danger,
        &[
            ("ytBlockShorts", "Bloquear Shorts"),
            ("ytBlockPlayables", "Bloquear Playables"),
            ("ytEducationalMode", "Ocultar Feed da Home"),
            ("ytBlockSidebar", "Ocultar Vídeos Relacionados"),
            ("ytBlockComments", "Ocultar Comentários"),
        ],
    ),
    (
        "INSTAGRAM",
        FilterAccent::Danger,
        &[("igBlockReels", "Bloquear Reels"), ("igBlockFeed", "Bloquear Feed Principal"), ("igBlockComments", "Ocultar Comentários")],
    ),
    ("TIKTOK", FilterAccent::Primary, &[("ttBlockFeed", "Bloquear Feed Recomendado")]),
    (
        "REDDIT",
        FilterAccent::Warning,
        &[("rdBlockFeed", "Bloquear Feed Principal"), ("rdBlockComments", "Ocultar Comentários"), ("rdBlockNsfw", "Bloquear Conteúdo +18")],
    ),
    (
        "X (TWITTER)",
        FilterAccent::Muted,
        &[("twBlockFeed", "Bloquear Timeline"), ("twBlockTrends", "Ocultar Assuntos do Momento"), ("twBlockSensitive", "Bloquear Conteúdo +18")],
    ),
    ("LINKEDIN", FilterAccent::Primary, &[("liBlockFeed", "Bloquear Feed de Notícias")]),
];

fn filter_flag(f: &crate::db::FocusFilters, key: &str) -> bool {
    match key {
        "globalGrayscale" => f.global_grayscale,
        "globalBlockNotifications" => f.global_block_notifications,
        "ytBlockShorts" => f.yt_block_shorts,
        "ytBlockPlayables" => f.yt_block_playables,
        "ytEducationalMode" => f.yt_educational_mode,
        "ytBlockSidebar" => f.yt_block_sidebar,
        "ytBlockComments" => f.yt_block_comments,
        "ytShowOnlyEnabled" => f.yt_show_only_enabled,
        "igBlockReels" => f.ig_block_reels,
        "igBlockFeed" => f.ig_block_feed,
        "igBlockComments" => f.ig_block_comments,
        "ttBlockFeed" => f.tt_block_feed,
        "rdBlockFeed" => f.rd_block_feed,
        "rdBlockComments" => f.rd_block_comments,
        "rdBlockNsfw" => f.rd_block_nsfw,
        "twBlockFeed" => f.tw_block_feed,
        "twBlockTrends" => f.tw_block_trends,
        "twBlockSensitive" => f.tw_block_sensitive,
        "liBlockFeed" => f.li_block_feed,
        "hudHideToEye" => f.hud_hide_to_eye,
        "launcherFilterEnabled" => f.launcher_filter_enabled,
        _ => false,
    }
}

fn set_filter_flag(f: &mut crate::db::FocusFilters, key: &str, v: bool) {
    match key {
        "globalGrayscale" => {
            f.global_grayscale = v;
            f.grayscale_mode = v;
        }
        "globalBlockNotifications" => {
            f.global_block_notifications = v;
            f.block_notifications = v;
        }
        "ytBlockShorts" => f.yt_block_shorts = v,
        "ytBlockPlayables" => f.yt_block_playables = v,
        "ytEducationalMode" => f.yt_educational_mode = v,
        "ytBlockSidebar" => f.yt_block_sidebar = v,
        "ytBlockComments" => f.yt_block_comments = v,
        "ytShowOnlyEnabled" => f.yt_show_only_enabled = v,
        "igBlockReels" => f.ig_block_reels = v,
        "igBlockFeed" => f.ig_block_feed = v,
        "igBlockComments" => f.ig_block_comments = v,
        "ttBlockFeed" => f.tt_block_feed = v,
        "rdBlockFeed" => f.rd_block_feed = v,
        "rdBlockComments" => f.rd_block_comments = v,
        "rdBlockNsfw" => f.rd_block_nsfw = v,
        "twBlockFeed" => f.tw_block_feed = v,
        "twBlockTrends" => f.tw_block_trends = v,
        "twBlockSensitive" => f.tw_block_sensitive = v,
        "liBlockFeed" => f.li_block_feed = v,
        "hudHideToEye" => f.hud_hide_to_eye = v,
        "launcherFilterEnabled" => f.launcher_filter_enabled = v,
        _ => {}
    }
}

fn toggle_group_all(f: &mut crate::db::FocusFilters, group_idx: usize) -> bool {
    let Some((_, _, items)) = FILTER_GROUPS.get(group_idx) else {
        return false;
    };
    let all_on = !items.is_empty() && items.iter().all(|(k, _)| filter_flag(f, k));
    let target = !all_on;
    for (k, _) in items.iter() {
        set_filter_flag(f, k, target);
    }
    target
}

/// Saves filters with the same Anti-Bypass checks as the app; Err = message to show.
fn save_filters(next: &crate::db::FocusFilters) -> Result<(), String> {
    let anti = crate::engine::get_anti_cheat_state().is_active;
    crate::db::set_focus_filters_checked(next, anti)
        .map(|_| {
            crate::local_api::notify_state_changed();
        })
        .map_err(|e| t(&e))
}

fn toggle_filter_checked(current: &crate::db::FocusFilters, key: &str) -> Result<(&'static str, bool), String> {
    let mut next = current.clone();
    let v = !filter_flag(&next, key);
    if key == "ytShowOnlyEnabled" && v && next.yt_show_only_types.is_empty() {
        return Err(t("Escolha ao menos um tipo antes."));
    }
    set_filter_flag(&mut next, key, v);
    save_filters(&next)?;
    Ok((if v { "Filtro ativado" } else { "Filtro desativado" }, true))
}

fn toggle_yt_show_only_type_checked(current: &crate::db::FocusFilters, type_id: &str) -> Result<&'static str, String> {
    let mut next = current.clone();
    let key = type_id.trim().to_lowercase();
    let added = if let Some(pos) = next.yt_show_only_types.iter().position(|t| t.eq_ignore_ascii_case(&key)) {
        next.yt_show_only_types.remove(pos);
        false
    } else {
        next.yt_show_only_types.push(key);
        true
    };
    save_filters(&next)?;
    Ok(if added { "Adicionado" } else { "Removido" })
}

fn toggle_adult_field(s: &mut crate::adult::AdultFilterSettings, key: &str) -> bool {
    let target = match key {
        "enabled" => &mut s.enabled,
        "use_domain_list" => &mut s.use_domain_list,
        "safe_search" => &mut s.safe_search,
        "image_ai" => &mut s.image_ai,
        "screen_ai" => &mut s.screen_ai,
        "log_attempts" => &mut s.log_attempts,
        _ => return false,
    };
    *target = !*target;
    *target
}

fn save_adult_checked(next: crate::adult::AdultFilterSettings) -> Result<(), String> {
    let anti = crate::engine::get_anti_cheat_state().is_active;
    crate::adult::save_settings(next, anti)
        .map(|_| {
            crate::local_api::notify_state_changed();
        })
        .map_err(|e| t(&e))
}

fn save_adult_screen_mode_checked(mode: &str) -> Result<(), String> {
    let mut next = crate::adult::settings();
    next.screen_mode = crate::adult::normalize_screen_mode(mode);
    save_adult_checked(next)
}

fn save_adult_screen_sensitivity_checked(sensitivity: &str) -> Result<(), String> {
    // A sensitivity is a preset: apply its thresholds too (they are what the detector and the
    // Anti-Burla "loosening" check use), exactly like the app's selector.
    let next = crate::adult::settings()
        .with_sensitivity(crate::nsfw_net::Sensitivity::from_str_or_default(sensitivity));
    save_adult_checked(next)
}

fn save_tamper_reaction_checked(reaction: &str) -> Result<(), String> {
    crate::engine::set_tamper_reaction(reaction)
        .map(|_| {
            let _ = crate::db::bump_state_revision();
            crate::local_api::notify_state_changed();
        })
        .map_err(|e| t(&e))
}

fn save_theme_mode(mode: &str) -> Result<(), String> {
    if !matches!(mode, "dark" | "light" | "system") {
        return Err("Invalid theme mode".to_string());
    }
    if crate::db::set_theme_mode(mode) {
        let _ = crate::db::bump_state_revision();
        crate::local_api::notify_state_changed();
        Ok(())
    } else {
        Err(t("Falha ao salvar preferência de tema no banco."))
    }
}

fn save_ui_style(style: &str) -> Result<(), String> {
    if !pill_theme::STYLES.contains(&style) {
        return Err("Invalid style".to_string());
    }
    if crate::db::set_ui_style(style) {
        let _ = crate::db::bump_state_revision();
        crate::local_api::notify_state_changed();
        Ok(())
    } else {
        Err(t("Falha ao salvar preferência de estilo no banco."))
    }
}

fn save_primary_language(lang: &str) -> Result<(), String> {
    crate::db::set_primary_language(lang)
        .map(|_| {
            crate::local_api::notify_state_changed();
        })
        .map_err(|e| t(&format!("Erro ao salvar idioma: {e}")))
}

/// Everything the Filtros tab shows.
#[derive(Clone, Debug, PartialEq)]
struct FilterView {
    filters_json: String,
    anti_cheat: bool,
    grayscale_locked: bool,
    /// Display names of the blocked tags (English canonical -> shown name).
    tag_names: Vec<(String, String)>,
    theme_mode: String,
    ui_style: String,
    primary_language: String,
    adult: crate::adult::AdultFilterSettings,
    adult_parental_forced: bool,
    screen_ai_supported: bool,
    tamper_reaction: String,
    ext_auto_update: bool,
    autohide: bool,
    auto_hide_fullscreen: bool,
}

impl Default for FilterView {
    fn default() -> Self {
        Self {
            filters_json: String::new(),
            anti_cheat: false,
            grayscale_locked: false,
            tag_names: Vec::new(),
            theme_mode: "dark".into(),
            ui_style: "minimalSlate".into(),
            primary_language: "en-US".into(),
            adult: crate::adult::AdultFilterSettings::default(),
            adult_parental_forced: false,
            screen_ai_supported: true,
            tamper_reaction: "restore".into(),
            ext_auto_update: true,
            autohide: false,
            auto_hide_fullscreen: true,
        }
    }
}

fn filter_view(f: &crate::db::FocusFilters) -> FilterView {
    let has_db = crate::db::try_get_conn().is_some();
    let anti_cheat = has_db && crate::engine::get_anti_cheat_state().is_active;
    let (_, steam_lang, _) = if has_db {
        crate::local_api::resolve_lang_prefs(None)
    } else {
        ("pt-BR".to_string(), "brazilian", "BR")
    };
    let map = crate::steam_api::translate_tags_for_display(&f.launcher_blocked_tags, steam_lang);
    let tag_names = f
        .launcher_blocked_tags
        .iter()
        .map(|tag| (tag.clone(), map.get(tag).cloned().unwrap_or_else(|| tag.clone())))
        .collect();
    if !has_db {
        return FilterView {
            filters_json: serde_json::to_string(f).unwrap_or_default(),
            tag_names,
            ..Default::default()
        };
    }
    let raw_style = crate::db::get_ui_style();
    let ui_style = if pill_theme::STYLES.contains(&raw_style.as_str()) {
        raw_style
    } else {
        "minimalSlate".into()
    };
    FilterView {
        filters_json: serde_json::to_string(f).unwrap_or_default(),
        anti_cheat,
        grayscale_locked: anti_cheat && crate::grayscale::is_browser_enforced_now(),
        tag_names,
        theme_mode: crate::db::get_theme_mode(),
        ui_style,
        primary_language: crate::db::get_primary_language(),
        adult: crate::adult::settings(),
        adult_parental_forced: crate::adult::is_parental_mode(),
        screen_ai_supported: crate::screen_guard::supported(),
        tamper_reaction: crate::engine::tamper_reaction(),
        ext_auto_update: crate::local_api::extension_auto_update_enabled(),
        autohide: autohide(),
        auto_hide_fullscreen: auto_hide_fullscreen(),
    }
}

// ------------------------------------------------------------------ drawing

/// Process-wide CJK fallback cache keyed by `(bold, traditional)`, loaded asynchronously
/// on a background thread so expanding Appearance or switching styles never blocks the UI.
type CjkKey = (bool, bool);
static CJK_CACHE: std::sync::OnceLock<
    parking_lot::Mutex<std::collections::HashMap<CjkKey, Option<std::sync::Arc<fontdue::Font>>>>,
> = std::sync::OnceLock::new();
static CJK_LOADING: std::sync::OnceLock<parking_lot::Mutex<HashSet<CjkKey>>> =
    std::sync::OnceLock::new();
static CJK_READY_REV: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Process-wide parsed style body fonts cache `(regular, bold)` keyed by family name,
/// warmed once in a background thread after the pill starts.
type StyleFontPair = (std::sync::Arc<fontdue::Font>, std::sync::Arc<fontdue::Font>);
static STYLE_FONT_CACHE: std::sync::OnceLock<
    parking_lot::Mutex<std::collections::HashMap<String, StyleFontPair>>,
> = std::sync::OnceLock::new();
static STYLE_PREWARM_STARTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn cjk_cache() -> &'static parking_lot::Mutex<
    std::collections::HashMap<CjkKey, Option<std::sync::Arc<fontdue::Font>>>,
> {
    CJK_CACHE.get_or_init(|| parking_lot::Mutex::new(std::collections::HashMap::new()))
}

fn cjk_loading() -> &'static parking_lot::Mutex<HashSet<CjkKey>> {
    CJK_LOADING.get_or_init(|| parking_lot::Mutex::new(HashSet::new()))
}

fn style_font_cache() -> &'static parking_lot::Mutex<std::collections::HashMap<String, StyleFontPair>> {
    STYLE_FONT_CACHE.get_or_init(|| parking_lot::Mutex::new(std::collections::HashMap::new()))
}

fn spawn_cjk_load(bold: bool, traditional: bool) {
    let key = (bold, traditional);
    {
        let mut loading = cjk_loading().lock();
        if !loading.insert(key) {
            return;
        }
    }
    let _ = std::thread::Builder::new()
        .name("chronos-pill-cjk-font".into())
        .spawn(move || {
            let loaded = load_cjk(bold, traditional).map(std::sync::Arc::new);
            let found = loaded.is_some();
            cjk_cache().lock().insert(key, loaded);
            cjk_loading().lock().remove(&key);
            if found {
                CJK_READY_REV.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                mark_dirty();
            }
        });
}

fn prewarm_style_fonts_async() {
    if STYLE_PREWARM_STARTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("chronos-pill-font-prewarm".into())
        .spawn(|| {
            let env_dir = std::env::var_os("CHRONOS_FONTS_DIR")
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let dirs = style_font_dirs();
            let mut seen = HashSet::new();
            for &style in pill_theme::STYLES {
                let family = pill_theme::font_body_for(style);
                if !seen.insert(family) {
                    continue;
                }
                let cache_key = format!("{family}\0{env_dir}");
                if style_font_cache().lock().contains_key(&cache_key) {
                    continue;
                }
                if let Some((r, b)) = load_font_pair_in_dirs(family, &dirs) {
                    style_font_cache().lock().insert(cache_key, (r, b));
                }
            }
        });
}

/// A font plus a CJK fallback for the characters it lacks (Chinese UI: Liberation /
/// DejaVu have no ideographs and showed empty boxes).
struct FontFace {
    main: std::sync::Arc<fontdue::Font>,
    bold: bool,
    /// Local mirrors of the shared CJK fallback so `pick` returns `&fontdue::Font`
    /// without locking after the first hit.
    cjk_sc: std::cell::OnceCell<std::sync::Arc<fontdue::Font>>,
    cjk_tc: std::cell::OnceCell<std::sync::Arc<fontdue::Font>>,
}

impl FontFace {
    fn new(main: std::sync::Arc<fontdue::Font>, bold: bool) -> Self {
        FontFace {
            main,
            bold,
            cjk_sc: std::cell::OnceCell::new(),
            cjk_tc: std::cell::OnceCell::new(),
        }
    }

    fn pick(&self, ch: char) -> &fontdue::Font {
        if ch.is_ascii() || self.main.lookup_glyph_index(ch) != 0 {
            return &self.main;
        }
        let traditional = crate::i18n::current_lang() == "zh-Hant";
        let cell = if traditional { &self.cjk_tc } else { &self.cjk_sc };
        if let Some(cjk) = cell.get() {
            return if cjk.lookup_glyph_index(ch) != 0 { cjk } else { &self.main };
        }
        let cached = cjk_cache().lock().get(&(self.bold, traditional)).cloned();
        match cached {
            Some(Some(arc)) => {
                let _ = cell.set(arc);
                let cjk = cell.get().expect("OnceCell set");
                if cjk.lookup_glyph_index(ch) != 0 { cjk } else { &self.main }
            }
            Some(None) => &self.main,
            None => {
                spawn_cjk_load(self.bold, traditional);
                &self.main
            }
        }
    }

    #[cfg(test)]
    fn preload_cjk_sync(&self) {
        let traditional = crate::i18n::current_lang() == "zh-Hant";
        let key = (self.bold, traditional);
        if cjk_cache().lock().get(&key).is_none() {
            let loaded = load_cjk(self.bold, traditional).map(std::sync::Arc::new);
            cjk_cache().lock().insert(key, loaded);
        }
    }
}

struct Fonts {
    bold: FontFace,
    regular: FontFace,
}

const APP_BUNDLE_DIR_KEY: &str = "app_bundle_dir";

fn style_font_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs = Vec::new();
    if let Some(env_dir) = std::env::var_os("CHRONOS_FONTS_DIR") {
        let s = env_dir.to_string_lossy();
        if !s.trim().is_empty() {
            dirs.push(std::path::PathBuf::from(env_dir));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            dirs.push(exe_dir.join("../data/flutter_assets/assets/fonts"));
            dirs.push(exe_dir.join("data/flutter_assets/assets/fonts"));
        }
    }
    if let Some(bundle_dir) = cfg(APP_BUNDLE_DIR_KEY)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        dirs.push(std::path::PathBuf::from(bundle_dir).join("data/flutter_assets/assets/fonts"));
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.trim().is_empty() {
            dirs.push(std::path::PathBuf::from(home).join(".local/share/chronos/fonts"));
        }
    }
    let profile_fonts = crate::profile::data_dir().join("fonts");
    if !dirs.contains(&profile_fonts) {
        dirs.push(profile_fonts);
    }
    #[cfg(debug_assertions)]
    {
        dirs.push(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../assets/fonts"));
    }
    dirs
}

fn style_font_file_in_dirs(family: &str, weight: u16, dirs: &[std::path::PathBuf]) -> Option<Vec<u8>> {
    if family.is_empty() || family.contains('/') || family.contains('\\') || family.contains("..") {
        return None;
    }
    let file_name = format!("{family}-{weight}.ttf");
    for dir in dirs {
        let path = dir.join(family).join(&file_name);
        if let Ok(bytes) = std::fs::read(&path) {
            return Some(bytes);
        }
    }
    None
}

/// Looks up `<dir>/<Family>/<Family>-<weight>.ttf` across the style font search paths.
#[cfg(test)]
fn style_font_file(family: &str, weight: u16) -> Option<Vec<u8>> {
    style_font_file_in_dirs(family, weight, &style_font_dirs())
}

fn parse_ttf(bytes: Vec<u8>) -> Option<fontdue::Font> {
    fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).ok()
}

fn load_font_pair_in_dirs(family: &str, dirs: &[std::path::PathBuf]) -> Option<StyleFontPair> {
    let regular = style_font_file_in_dirs(family, 400, dirs)
        .and_then(parse_ttf)
        .map(std::sync::Arc::new);
    let bold = style_font_file_in_dirs(family, 700, dirs)
        .or_else(|| style_font_file_in_dirs(family, 600, dirs))
        .and_then(parse_ttf)
        .map(std::sync::Arc::new);
    match (regular, bold) {
        (Some(r), Some(b)) => Some((r, b)),
        (Some(r), None) => Some((std::sync::Arc::clone(&r), r)),
        (None, Some(b)) => Some((std::sync::Arc::clone(&b), b)),
        (None, None) => None,
    }
}

fn load_fonts_for(family: &str) -> Option<Fonts> {
    let env_dir = std::env::var_os("CHRONOS_FONTS_DIR")
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let cache_key = format!("{family}\0{env_dir}");
    if let Some((r, b)) = style_font_cache().lock().get(&cache_key).cloned() {
        return Some(Fonts {
            bold: FontFace::new(b, true),
            regular: FontFace::new(r, false),
        });
    }
    let dirs = style_font_dirs();
    let (r, b) = load_font_pair_in_dirs(family, &dirs)?;
    style_font_cache()
        .lock()
        .insert(cache_key, (std::sync::Arc::clone(&r), std::sync::Arc::clone(&b)));
    Some(Fonts {
        bold: FontFace::new(b, true),
        regular: FontFace::new(r, false),
    })
}

struct FontCache {
    active_family: &'static str,
    last_attempted_family: &'static str,
    by_family: std::collections::HashMap<&'static str, std::rc::Rc<Fonts>>,
}

impl FontCache {
    fn init(family: &'static str) -> Option<(Self, std::rc::Rc<Fonts>)> {
        let mut by_family = std::collections::HashMap::new();
        if let Some(fonts) = load_fonts_for(family) {
            let rc = std::rc::Rc::new(fonts);
            by_family.insert(family, std::rc::Rc::clone(&rc));
            return Some((
                Self {
                    active_family: family,
                    last_attempted_family: family,
                    by_family,
                },
                rc,
            ));
        }
        let fallback = std::rc::Rc::new(load_fonts()?);
        Some((
            Self {
                active_family: "",
                last_attempted_family: family,
                by_family,
            },
            fallback,
        ))
    }

    fn switch_to(
        &mut self,
        family: &'static str,
        current: &mut std::rc::Rc<Fonts>,
        needs_update: &mut bool,
    ) -> bool {
        if family == self.last_attempted_family {
            return false;
        }
        self.last_attempted_family = family;
        if let Some(cached) = self.by_family.get(family) {
            if self.active_family != family {
                *current = std::rc::Rc::clone(cached);
                self.active_family = family;
                *needs_update = true;
                return true;
            }
            return false;
        }
        if let Some(loaded) = load_fonts_for(family) {
            let rc = std::rc::Rc::new(loaded);
            self.by_family.insert(family, std::rc::Rc::clone(&rc));
            *current = rc;
            self.active_family = family;
            *needs_update = true;
            return true;
        }
        false
    }
}

fn font_file(pattern: &str) -> Option<Vec<u8>> {
    let path = std::process::Command::new("fc-match")
        .args(["-f", "%{file}", pattern])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|p| !p.is_empty())?;
    std::fs::read(path).ok()
}

/// Chinese font (Simplified or Traditional), checked to really contain ideographs.
fn load_cjk(bold: bool, traditional: bool) -> Option<fontdue::Font> {
    let weight = if bold { ":bold" } else { "" };
    let region = if traditional { "TC" } else { "SC" };
    let candidates = [
        format!("Noto Sans CJK {region}{weight}"),
        format!("Source Han Sans {}{weight}", if traditional { "TW" } else { "CN" }),
        format!("WenQuanYi Micro Hei{weight}"),
        format!("Droid Sans Fallback{weight}"),
        format!("sans:lang={}{weight}", if traditional { "zh-tw" } else { "zh-cn" }),
    ];
    for pattern in candidates {
        let Some(spec) = std::process::Command::new("fc-match")
            .args(["-f", "%{file}:%{index}", &pattern])
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        else {
            continue;
        };
        let (file, index) = spec.rsplit_once(':').map_or((spec.as_str(), 0), |(f, i)| (f, i.parse().unwrap_or(0)));
        let Ok(bytes) = std::fs::read(file) else { continue };
        let settings = fontdue::FontSettings { collection_index: index, ..Default::default() };
        if let Ok(font) = fontdue::Font::from_bytes(bytes, settings) {
            if font.lookup_glyph_index('中') != 0 && font.lookup_glyph_index('時') != 0 {
                return Some(font);
            }
        }
    }
    None
}

fn load_fonts() -> Option<Fonts> {
    let bold = std::sync::Arc::new(parse_ttf(font_file("sans:bold")?)?);
    let regular = font_file("sans")
        .and_then(parse_ttf)
        .map(std::sync::Arc::new)
        .unwrap_or_else(|| std::sync::Arc::clone(&bold));
    Some(Fonts { bold: FontFace::new(bold, true), regular: FontFace::new(regular, false) })
}

fn urgency_color(p: &PillPalette, u: u8) -> Rgb {
    match u {
        2 => p.danger,
        1 => p.warning,
        _ => p.primary,
    }
}

/// High-contrast foreground (near-black or white) on top of `bg`.
fn contrast_on(bg: Rgb) -> Rgb {
    let lum = 0.299 * bg.0 + 0.587 * bg.1 + 0.114 * bg.2;
    if lum > 150.0 {
        (12.0, 14.0, 18.0)
    } else {
        (255.0, 255.0, 255.0)
    }
}

#[inline]
fn rrect_sdf(px: f32, py: f32, x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let (hx, hy) = (w * 0.5, h * 0.5);
    let qx = (px - (x + hx)).abs() - (hx - r);
    let qy = (py - (y + hy)).abs() - (hy - r);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

/// Premultiplied ARGB8888 (B, G, R, A in memory) canvas addressed in logical units.
/// A zero-size canvas only measures (nothing is drawn). `clip` limits drawing to a
/// vertical band (logical units) for the scrolled panel content.
struct Canvas<'a> {
    buf: &'a mut [u8],
    w: u32,
    h: u32,
    k: f32,
    clip: (f32, f32),
}

impl Canvas<'_> {
    fn put(&mut self, x: i64, y: i64, c: Rgb, a: f32) {
        if a <= 0.0 || x < 0 || y < 0 || x >= self.w as i64 || y >= self.h as i64 {
            return;
        }
        let ly = (y as f32 + 0.5) / self.k;
        if ly < self.clip.0 || ly > self.clip.1 {
            return;
        }
        let i = ((y as u32 * self.w + x as u32) * 4) as usize;
        if a >= 1.0 {
            self.buf[i] = c.2 as u8;
            self.buf[i + 1] = c.1 as u8;
            self.buf[i + 2] = c.0 as u8;
            self.buf[i + 3] = 255;
            return;
        }
        let inv = 1.0 - a;
        self.buf[i] = (c.2 * a + self.buf[i] as f32 * inv) as u8;
        self.buf[i + 1] = (c.1 * a + self.buf[i + 1] as f32 * inv) as u8;
        self.buf[i + 2] = (c.0 * a + self.buf[i + 2] as f32 * inv) as u8;
        self.buf[i + 3] = (255.0 * a + self.buf[i + 3] as f32 * inv) as u8;
    }

    /// Antialiased shape from a signed-distance function over a logical rectangle.
    #[allow(clippy::too_many_arguments)]
    fn shape(&mut self, x: f32, y: f32, w: f32, h: f32, c: Rgb, alpha: f32, sdf: impl Fn(f32, f32) -> f32) {
        if self.w == 0 {
            return;
        }
        let k = self.k;
        let (x0, y0) = ((x * k).floor() as i64 - 1, (y * k).floor() as i64 - 1);
        let (x1, y1) = (((x + w) * k).ceil() as i64 + 1, ((y + h) * k).ceil() as i64 + 1);
        for py in y0.max(0)..y1.min(self.h as i64) {
            for px in x0.max(0)..x1.min(self.w as i64) {
                let (lx, ly) = ((px as f32 + 0.5) / k, (py as f32 + 0.5) / k);
                let d = sdf(lx, ly) * k;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                self.put(px, py, c, cov * alpha);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rrect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgb, alpha: f32) {
        if self.w == 0 {
            return;
        }
        let r = r.min(w / 2.0).min(h / 2.0);
        let k = self.k;
        // Device rows/columns: the solid inside is filled directly; only pixels near the
        // rounded corners and the border evaluate the distance (the panel background was
        // most of a 10 ms frame).
        let (x0, y0) = ((x * k).floor() as i64 - 1, (y * k).floor() as i64 - 1);
        let (x1, y1) = (((x + w) * k).ceil() as i64 + 1, ((y + h) * k).ceil() as i64 + 1);
        let (ix0, ix1) = (((x + r) * k).ceil() as i64, ((x + w - r) * k).floor() as i64);
        let (iy0, iy1) = (((y + r) * k).ceil() as i64, ((y + h - r) * k).floor() as i64);
        let (ex0, ex1) = ((x * k).ceil() as i64 + 1, ((x + w) * k).floor() as i64 - 1);
        let (ey0, ey1) = ((y * k).ceil() as i64 + 1, ((y + h) * k).floor() as i64 - 1);
        for py in y0.max(0)..y1.min(self.h as i64) {
            let row_inside_v = py >= iy0 && py < iy1;
            let row_inside_e = py >= ey0 && py < ey1;
            for px in x0.max(0)..x1.min(self.w as i64) {
                let col_inside_h = px >= ix0 && px < ix1;
                let col_inside_e = px >= ex0 && px < ex1;
                if (row_inside_v && col_inside_e) || (col_inside_h && row_inside_e) {
                    self.put(px, py, c, alpha);
                    continue;
                }
                let (lx, ly) = ((px as f32 + 0.5) / k, (py as f32 + 0.5) / k);
                let cov = (0.5 - rrect_sdf(lx, ly, x, y, w, h, r) * k).clamp(0.0, 1.0);
                self.put(px, py, c, cov * alpha);
            }
        }
    }

    /// Rounded-rectangle outline (only pixels near the outline are evaluated).
    #[allow(clippy::too_many_arguments)]
    fn rrect_line(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, width: f32, c: Rgb) {
        if self.w == 0 {
            return;
        }
        let r = r.min(w / 2.0).min(h / 2.0);
        let k = self.k;
        let (x0, y0) = ((x * k).floor() as i64 - 1, (y * k).floor() as i64 - 1);
        let (x1, y1) = (((x + w) * k).ceil() as i64 + 1, ((y + h) * k).ceil() as i64 + 1);
        // Skip the inside: farther than the corner radius + line width from every edge.
        let m = ((r + width + 1.0) * k).ceil() as i64;
        for py in y0.max(0)..y1.min(self.h as i64) {
            let inner_row = py > y0 + m && py < y1 - m;
            for px in x0.max(0)..x1.min(self.w as i64) {
                if inner_row && px > x0 + m && px < x1 - m {
                    continue;
                }
                let (lx, ly) = ((px as f32 + 0.5) / k, (py as f32 + 0.5) / k);
                let d = rrect_sdf(lx, ly, x, y, w, h, r);
                let sd = (d + width / 2.0).abs() - width / 2.0;
                let cov = (0.5 - sd * k).clamp(0.0, 1.0);
                self.put(px, py, c, cov);
            }
        }
    }

    /// Background shape drawn first on a cleared buffer: written, not blended (rows of
    /// the solid inside are block copies).
    #[allow(clippy::too_many_arguments)]
    fn bg_rrect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: Rgb, alpha: f32) {
        if self.w == 0 {
            return;
        }
        let r = r.min(w / 2.0).min(h / 2.0);
        let k = self.k;
        let px_of = |a: f32| [(c.2 * a) as u8, (c.1 * a) as u8, (c.0 * a) as u8, (255.0 * a) as u8];
        let solid = px_of(alpha);
        let (x0, x1) = (((x * k).floor() as i64).max(0), (((x + w) * k).ceil() as i64).min(self.w as i64));
        let (y0, y1) = (((y * k).floor() as i64).max(0), (((y + h) * k).ceil() as i64).min(self.h as i64));
        let rk = (r * k).ceil() as i64 + 1;
        for py in y0..y1 {
            let ly = (py as f32 + 0.5) / k;
            if ly < self.clip.0 || ly > self.clip.1 {
                continue;
            }
            let near_v = py < y0 + rk || py >= y1 - rk;
            let row = (py as u32 * self.w) as usize * 4;
            // Solid middle of the row.
            let (sx0, sx1) = if near_v { (x0 + rk, x1 - rk) } else { (x0 + 1, x1 - 1) };
            if sx1 > sx0 {
                for chunk in self.buf[row + sx0 as usize * 4..row + sx1 as usize * 4].chunks_exact_mut(4) {
                    chunk.copy_from_slice(&solid);
                }
            }
            // Edges (antialiased).
            let mut edge = |px: i64| {
                let lx = (px as f32 + 0.5) / k;
                let d = rrect_sdf(lx, ly, x, y, w, h, r);
                let cov = (0.5 - d * k).clamp(0.0, 1.0);
                let i = row + px as usize * 4;
                self.buf[i..i + 4].copy_from_slice(&px_of(alpha * cov));
            };
            for px in x0..(sx0.max(x0)).min(x1) {
                edge(px);
            }
            for px in (sx1.max(sx0).max(x0))..x1 {
                edge(px);
            }
        }
    }

    fn circle(&mut self, cx: f32, cy: f32, r: f32, c: Rgb, alpha: f32) {
        self.shape(cx - r, cy - r, 2.0 * r, 2.0 * r, c, alpha, |px, py| {
            ((px - cx).powi(2) + (py - cy).powi(2)).sqrt() - r
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, c: Rgb) {
        let (minx, miny) = (x1.min(x2) - width, y1.min(y2) - width);
        let (dx, dy) = (x2 - x1, y2 - y1);
        let len2 = (dx * dx + dy * dy).max(1e-6);
        self.shape(minx, miny, (x1 - x2).abs() + 2.0 * width, (y1 - y2).abs() + 2.0 * width, c, 1.0, |px, py| {
            let tt = (((px - x1) * dx + (py - y1) * dy) / len2).clamp(0.0, 1.0);
            let (qx, qy) = (x1 + tt * dx, y1 + tt * dy);
            ((px - qx).powi(2) + (py - qy).powi(2)).sqrt() - width / 2.0
        });
    }

    /// Draws text with its baseline at `baseline` (clipped to `max_w`, with "…");
    /// returns the logical width drawn.
    #[allow(clippy::too_many_arguments)]
    fn text(&mut self, font: &FontFace, x: f32, baseline: f32, px: f32, s: &str, c: Rgb, max_w: f32) -> f32 {
        let full = text_width(font, s, px);
        let shown: String = if full <= max_w {
            s.to_string()
        } else {
            let ell = text_width(font, "…", px);
            let mut acc = 0.0;
            let mut out = String::new();
            for ch in s.chars() {
                let w = font.pick(ch).metrics(ch, px).advance_width;
                if acc + w + ell > max_w {
                    break;
                }
                acc += w;
                out.push(ch);
            }
            out.push('…');
            out
        };
        if self.w == 0 {
            return text_width(font, &shown, px);
        }
        let k = self.k;
        let mut pen = x * k;
        for ch in shown.chars() {
            let glyph = rasterize_cached(font.pick(ch), ch, px * k);
            let (m, bitmap) = (&glyph.0, &glyph.1);
            let gx = (pen + m.xmin as f32).round() as i64;
            let gy = (baseline * k - m.height as f32 - m.ymin as f32).round() as i64;
            for by in 0..m.height {
                for bx in 0..m.width {
                    let cov = bitmap[by * m.width + bx] as f32 / 255.0;
                    self.put(gx + bx as i64, gy + by as i64, c, cov);
                }
            }
            pen += m.advance_width;
        }
        pen / k - x
    }
}

thread_local! {
    /// Rasterized glyphs per (font, char, size): text no longer re-rasterizes every frame.
    static GLYPHS: std::cell::RefCell<std::collections::HashMap<(usize, char, u32), std::rc::Rc<(fontdue::Metrics, Vec<u8>)>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

fn rasterize_cached(font: &fontdue::Font, ch: char, px: f32) -> std::rc::Rc<(fontdue::Metrics, Vec<u8>)> {
    let key = (font as *const fontdue::Font as usize, ch, (px * 16.0).round() as u32);
    GLYPHS.with(|g| {
        let mut g = g.borrow_mut();
        if g.len() > 6000 {
            g.clear();
        }
        g.entry(key).or_insert_with(|| std::rc::Rc::new(font.rasterize(ch, px))).clone()
    })
}

fn text_width(font: &FontFace, s: &str, px: f32) -> f32 {
    s.chars().map(|c| font.pick(c).metrics(c, px).advance_width).sum()
}

/// Eye icon (open or crossed out) centered at (cx, cy).
fn eye_icon(c: &mut Canvas, cx: f32, cy: f32, size: f32, crossed: bool, color: Rgb) {
    let w = size * 0.95;
    let h = size * 0.6;
    c.shape(cx - w / 2.0, cy - h / 2.0, w, h, color, 1.0, |px, py| {
        let (nx, ny) = ((px - cx) / (w / 2.0), (py - cy) / (h / 2.0));
        let r = (nx * nx + ny * ny).sqrt();
        ((r - 1.0) * h / 2.0).abs() - 0.7
    });
    c.circle(cx, cy, size * 0.15, color, 1.0);
    if crossed {
        c.line(cx - w / 2.0, cy + h / 2.0 + 1.0, cx + w / 2.0, cy - h / 2.0 - 1.0, 1.5, color);
    }
}

/// "Open in window" icon: a box corner with an arrow to the top-right.
fn expand_icon(c: &mut Canvas, cx: f32, cy: f32, size: f32, color: Rgb) {
    let s = size / 2.0;
    let (x0, y0, x1, y1) = (cx - s, cy - s, cx + s, cy + s);
    c.line(x0, y0 + s * 0.5, x0, y1, 1.5, color);
    c.line(x0, y1, x1 - s * 0.5, y1, 1.5, color);
    c.line(cx - s * 0.1, cy + s * 0.1, x1, y0, 1.5, color);
    c.line(x1 - s * 0.8, y0, x1, y0, 1.5, color);
    c.line(x1, y0, x1, y0 + s * 0.8, 1.5, color);
}

fn close_icon(c: &mut Canvas, cx: f32, cy: f32, size: f32, color: Rgb) {
    let s = size / 2.0;
    c.line(cx - s, cy - s, cx + s, cy + s, 1.6, color);
    c.line(cx - s, cy + s, cx + s, cy - s, 1.6, color);
}

fn chevron(c: &mut Canvas, cx: f32, cy: f32, open: bool, color: Rgb) {
    if open {
        c.line(cx - 4.0, cy - 2.0, cx, cy + 2.0, 1.5, color);
        c.line(cx, cy + 2.0, cx + 4.0, cy - 2.0, 1.5, color);
    } else {
        c.line(cx - 2.0, cy - 4.0, cx + 2.0, cy, 1.5, color);
        c.line(cx + 2.0, cy, cx - 2.0, cy + 4.0, 1.5, color);
    }
}

fn lock_icon(c: &mut Canvas, cx: f32, cy: f32, color: Rgb) {
    c.rrect(cx - 3.5, cy - 1.0, 7.0, 5.5, 1.0, color, 1.0);
    c.shape(cx - 3.0, cy - 5.5, 6.0, 5.0, color, 1.0, |px, py| {
        let d = ((px - cx).powi(2) + (py - (cy - 1.5)).powi(2)).sqrt() - 2.5;
        if py > cy - 1.0 {
            1.0
        } else {
            d.abs() - 0.6
        }
    });
}

/// Small globe (site) or window (app) glyph for group members.
fn member_icon(c: &mut Canvas, cx: f32, cy: f32, site: bool, color: Rgb) {
    if site {
        c.shape(cx - 5.0, cy - 5.0, 10.0, 10.0, color, 1.0, |px, py| {
            (((px - cx).powi(2) + (py - cy).powi(2)).sqrt() - 4.2).abs() - 0.6
        });
        c.line(cx - 4.0, cy, cx + 4.0, cy, 1.0, color);
        c.line(cx, cy - 4.0, cx, cy + 4.0, 1.0, color);
    } else {
        c.rrect_line(cx - 4.5, cy - 4.0, 9.0, 8.0, 1.5, 1.1, color);
        c.line(cx - 4.0, cy - 1.5, cx + 4.0, cy - 1.5, 1.0, color);
    }
}

fn switch(c: &mut Canvas, x: f32, y: f32, on: bool, alpha: f32, p: &PillPalette) {
    let (w, h) = (30.0, 16.0);
    let track = if on { p.primary } else { p.line };
    c.rrect(x, y, w, h, p.radius_sm, track, alpha.max(0.9));
    let kx = if on { x + w - h / 2.0 } else { x + h / 2.0 };
    let kr = h / 2.0 - 2.5;
    let knob = contrast_on(track);
    if p.radius_sm == 0.0 {
        c.rrect(kx - kr, y + 2.5, 2.0 * kr, 2.0 * kr, 0.0, knob, 1.0);
    } else {
        c.circle(kx, y + h / 2.0, kr, knob, 1.0);
    }
}

// ------------------------------------------------------------------ layout

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Compact,
    Panel,
    Eye,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tab {
    Tempo,
    Filtros,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Slider {
    Alpha,
    Scale,
}

#[derive(Clone, PartialEq, Debug)]
enum Action {
    Hide,
    Show,
    OpenPanel,
    ClosePanel,
    OpenApp,
    /// Shrinks the pill to the eye or hides it completely depending on `hud_hide_to_eye`.
    Disable,
    SetTab(Tab),
    ToggleGroup(String),
    ToggleGroupAll(usize),
    ToggleFilter(&'static str),
    ToggleAutohide,
    ToggleAutoHideFullscreen,
    SetThemeMode(&'static str),
    SetUiStyle(&'static str),
    SetLanguage(&'static str),
    ToggleYtType(&'static str),
    ToggleAdult(&'static str),
    SetAdultScreenMode(&'static str),
    SetAdultScreenSensitivity(&'static str),
    SetTamperReaction(&'static str),
    ToggleExtAutoUpdate,
    Slider(Slider),
    FocusInput(usize),
    AddInput(usize),
    PickSuggestion(usize, usize),
    RemoveChip(usize, usize),
}

#[derive(Clone, Debug)]
struct Hit {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    action: Action,
}

/// Text field state of the Launchers section (0 = tags, 1 = game names).
#[derive(Clone, Default, Debug, PartialEq)]
struct Input {
    text: String,
    /// (shown label, value saved)
    suggestions: Vec<(String, String)>,
    selected: Option<usize>,
}

/// Everything the panel needs to draw (the interactive state lives in `Pill`).
struct View<'a> {
    snap: &'a Snapshot,
    fonts: &'a Fonts,
    palette: &'a PillPalette,
    alpha: f32,
    tab: Tab,
    scroll: f32,
    expanded: &'a HashSet<String>,
    filters: &'a crate::db::FocusFilters,
    fview: &'a FilterView,
    slider_preview: Option<(Slider, f32)>,
    inputs: &'a [Input; 2],
    focus: Option<usize>,
    toast: Option<&'a (String, bool)>,
}

const COMPACT_H: f32 = 30.0;
const EYE_D: f32 = 30.0;
const PANEL_W: f32 = 330.0;
const HEADER_H: f32 = 40.0;
const TABS_H: f32 = 34.0;
const PANEL_MAX_H: f32 = 520.0;

fn hero_color(p: &PillPalette, hero: &Hero) -> Rgb {
    match hero {
        Hero::Rule { blocked: true, .. } => p.danger,
        Hero::Rule { remaining, .. } => urgency_color(p, urgency(*remaining)),
        _ => p.muted,
    }
}

pub fn quota_notice_color(level: &str, p: &PillPalette) -> Rgb {
    match level {
        "danger" => p.danger,
        "warning" => p.warning,
        _ => p.primary,
    }
}

pub fn format_quota_notice_text(display_name: &str, kind: &str, value: i64) -> String {
    if kind == "percent" {
        format!("{display_name} · {value}%")
    } else {
        format!("{display_name} · {value}m")
    }
}

#[allow(dead_code)]
fn compact_size(snap: &Snapshot, fonts: &Fonts) -> (f32, f32) {
    compact_size_with_notice(snap, fonts, None)
}

fn compact_size_with_notice(
    snap: &Snapshot,
    fonts: &Fonts,
    quota_notice: Option<(&str, &str)>,
) -> (f32, f32) {
    let label = quota_notice
        .map(|(text, _)| text.to_string())
        .unwrap_or_else(|| compact_text(&snap.hero));
    let tw = text_width(&fonts.bold, &label, 14.0);
    ((27.0 + tw + 34.0).ceil(), COMPACT_H)
}

/// Draws the compact pill or the eye; returns the hit areas.
#[allow(dead_code, clippy::too_many_arguments)]
fn draw_small(
    c: &mut Canvas,
    mode: Mode,
    snap: &Snapshot,
    fonts: &Fonts,
    p: &PillPalette,
    alpha: f32,
    w: f32,
    h: f32,
) -> Vec<Hit> {
    draw_small_with_notice(c, mode, snap, fonts, p, alpha, w, h, None)
}

/// Draws the compact pill or the eye with an optional 3-second quota threshold notice.
#[allow(clippy::too_many_arguments)]
fn draw_small_with_notice(
    c: &mut Canvas,
    mode: Mode,
    snap: &Snapshot,
    fonts: &Fonts,
    p: &PillPalette,
    alpha: f32,
    w: f32,
    h: f32,
    quota_notice: Option<(&str, &str)>,
) -> Vec<Hit> {
    let mut hits = Vec::new();
    let bw = p.border_width;
    let inset = (bw / 2.0).max(0.5);
    if mode == Mode::Eye {
        let r = if p.radius_md == 0.0 { 0.0 } else { w / 2.0 };
        c.bg_rrect(0.0, 0.0, w, h, r, p.bg, alpha);
        let line_color = quota_notice.map_or(p.line, |(_, lvl)| quota_notice_color(lvl, p));
        c.rrect_line(inset, inset, w - 2.0 * inset, h - 2.0 * inset, r, bw, line_color);
        eye_icon(c, w / 2.0, h / 2.0, 16.0, false, p.text);
        hits.push(Hit { x: 0.0, y: 0.0, w, h, action: Action::Show });
        return hits;
    }
    let (dot_color, line_color, text_str, text_color) = if let Some((notice_text, level)) = quota_notice {
        let nc = quota_notice_color(level, p);
        (nc, nc, notice_text.to_string(), nc)
    } else {
        (hero_color(p, &snap.hero), p.line, compact_text(&snap.hero), p.text)
    };
    c.bg_rrect(0.0, 0.0, w, h, p.radius_md, p.bg, alpha);
    c.rrect_line(inset, inset, w - 2.0 * inset, h - 2.0 * inset, p.radius_md, bw, line_color);
    c.circle(16.0, h / 2.0, 4.5, dot_color, 1.0);
    c.text(&fonts.bold, 27.0, h / 2.0 + 5.0, 14.0, &text_str, text_color, w - 59.0);
    hits.push(Hit { x: 0.0, y: 0.0, w: (w - 30.0).max(0.0), h, action: Action::OpenPanel });
    eye_icon(c, w - 18.0, h / 2.0, 14.0, true, p.muted);
    hits.push(Hit { x: (w - 30.0).max(0.0), y: 0.0, w: 30.0, h, action: Action::Hide });
    hits
}

/// Content of the Tempo tab starting at `y`; returns the y after it.
fn draw_tempo(c: &mut Canvas, v: &View, w: f32, mut y: f32, hits: &mut Vec<Hit>) -> f32 {
    let f = v.fonts;
    let p = v.palette;
    // Current session card.
    let card_h = 96.0;
    c.rrect(10.0, y, w - 20.0, card_h, p.radius_md, p.card, v.alpha.max(0.85));
    c.rrect_line(10.0, y, w - 20.0, card_h, p.radius_md, p.border_width, p.line);
    match &v.snap.hero {
        Hero::Rule { name, remaining, consumed, quota, blocked, counting, host, activity } => {
            let hc = hero_color(p, &v.snap.hero);
            c.circle(22.0, y + 17.0, 4.0, hc, 1.0);
            let nw = c.text(&f.bold, 32.0, y + 21.0, 13.0, name, p.text, w - 150.0);
            let label = if *blocked {
                t("Bloqueado")
            } else if *counting {
                t("Contando agora")
            } else {
                t("Em pausa")
            };
            c.text(&f.regular, 40.0 + nw, y + 21.0, 11.0, &label, p.muted, w - 70.0 - nw);
            let big = if *blocked { t("BLOQUEADO") } else { format_remaining(*remaining) };
            c.text(&f.bold, 20.0, y + 52.0, 24.0, &big, hc, w - 40.0);
            let info = format!(
                "{} {} · {} {} · {} {}/2",
                t("Consumido:"),
                format_remaining(*consumed),
                t("Cota:"),
                format_remaining(*quota),
                t("Fichas:"),
                v.snap.tokens
            );
            c.text(&f.regular, 20.0, y + 70.0, 11.0, &info, p.muted, w - 40.0);
            let activity_line = match (activity, host) {
                (Some(act), _) if !act.is_empty() => t(act),
                (_, Some(h)) if !h.is_empty() => format!("{} {h}", if *blocked { t("Bloqueado em") } else { t("Monitorando") }),
                _ => t("Fora do navegador"),
            };
            c.text(&f.regular, 20.0, y + 86.0, 11.0, &activity_line, p.muted, w - 40.0);
        }
        Hero::FreeBrowsing { host } => {
            c.text(&f.bold, 20.0, y + 30.0, 16.0, &t("Navegação livre"), p.primary, w - 40.0);
            c.text(&f.regular, 20.0, y + 50.0, 12.0, &t("Sem limite ativo neste site"), p.muted, w - 40.0);
            let sub = if host.is_empty() { t("navegador") } else { format!("{} {host}", t("Filtros de foco ativos em")) };
            c.text(&f.regular, 20.0, y + 68.0, 11.0, &sub, p.muted, w - 40.0);
            c.text(&f.regular, 20.0, y + 86.0, 11.0, &format!("{} {}/2", t("Fichas:"), v.snap.tokens), p.muted, w - 40.0);
        }
        Hero::Idle => {
            c.text(&f.bold, 20.0, y + 30.0, 16.0, &t("Nada sendo contado"), p.text, w - 40.0);
            c.text(&f.regular, 20.0, y + 50.0, 12.0, &t("O tempo aparece aqui quando algo com limite estiver em uso."), p.muted, w - 40.0);
            c.text(&f.regular, 20.0, y + 70.0, 11.0, &format!("{} {}/2", t("Fichas:"), v.snap.tokens), p.muted, w - 40.0);
        }
    }
    y += card_h + 12.0;
    c.text(&f.bold, 14.0, y + 10.0, 11.0, &t("SITES E SESSÕES MONITORADAS"), p.muted, w - 28.0);
    y += 18.0;
    if v.snap.rows.is_empty() {
        c.text(&f.regular, 14.0, y + 14.0, 12.0, &t("Nenhum site ou sessão monitorada configurada."), p.muted, w - 28.0);
        return y + 24.0;
    }
    for row in &v.snap.rows {
        let color = if row.blocked { p.danger } else { urgency_color(p, urgency(row.remaining)) };
        let rh = 26.0;
        if row.counting {
            c.circle(18.0, y + rh / 2.0, 3.5, color, 1.0);
        }
        let value = if row.blocked { t("BLOQUEADO") } else { format_remaining(row.remaining) };
        let vw = text_width(&f.bold, &value, 12.0);
        let group = !row.items.is_empty();
        let name_x = if group { 40.0 } else { 28.0 };
        if group {
            let open = v.expanded.contains(&row.id);
            chevron(c, 30.0, y + rh / 2.0, open, p.muted);
            hits.push(Hit { x: 0.0, y, w, h: rh, action: Action::ToggleGroup(row.id.clone()) });
        }
        c.text(&f.regular, name_x, y + 17.0, 12.0, &row.name, p.text, w - name_x - 24.0 - vw);
        c.text(&f.bold, w - 14.0 - vw, y + 17.0, 12.0, &value, color, vw + 2.0);
        y += rh;
        if group && v.expanded.contains(&row.id) {
            // Members as chips, wrapped.
            let mut x = 40.0;
            let ch = 20.0;
            for (site, label) in &row.items {
                let tw = text_width(&f.regular, label, 11.0).min(200.0);
                let cw = tw + 26.0;
                if x + cw > w - 12.0 && x > 40.0 {
                    x = 40.0;
                    y += ch + 4.0;
                }
                c.rrect(x, y, cw, ch, p.radius_sm, p.card, 1.0);
                c.rrect_line(x, y, cw, ch, p.radius_sm, p.border_width, p.line);
                member_icon(c, x + 11.0, y + ch / 2.0, *site, p.muted);
                c.text(&f.regular, x + 20.0, y + 14.0, 11.0, label, p.text, tw + 1.0);
                x += cw + 4.0;
            }
            y += ch + 8.0;
        }
    }
    y
}

/// Draws a switch row with an optional Anti-Bypass lock icon; returns updated `y`.
#[allow(clippy::too_many_arguments)]
fn draw_switch_row(
    c: &mut Canvas,
    f: &Fonts,
    p: &PillPalette,
    x: f32,
    w: f32,
    y: f32,
    label: &str,
    on: bool,
    locked: bool,
    action: Action,
    hits: &mut Vec<Hit>,
) -> f32 {
    let text_max = if locked { w - x - 64.0 } else { w - x - 52.0 };
    c.text(&f.regular, x, y + 15.0, 12.0, label, p.text, text_max);
    if locked {
        lock_icon(c, w - 54.0, y + 12.0, p.warning);
    }
    switch(c, w - 44.0, y + 4.0, on, 1.0, p);
    hits.push(Hit { x: 0.0, y, w, h: 24.0, action });
    y + 24.0
}

/// Draws a wrapped row of selectable chips `(id, label, selected, locked)`; returns updated `y`.
#[allow(clippy::too_many_arguments)]
fn draw_chip_row<F>(
    c: &mut Canvas,
    f: &Fonts,
    p: &PillPalette,
    x0: f32,
    w: f32,
    mut y: f32,
    items: &[(&'static str, String, bool, bool)],
    hits: &mut Vec<Hit>,
    mut make_action: F,
) -> f32
where
    F: FnMut(&'static str) -> Action,
{
    let mut x = x0;
    let ch = 22.0;
    for &(id, ref label, selected, locked) in items {
        let tw = text_width(&f.regular, label, 11.0).min(w - x0 - 40.0);
        let cw = tw + if locked { 28.0 } else { 18.0 };
        if x + cw > w - 14.0 && x > x0 {
            x = x0;
            y += ch + 4.0;
        }
        let fg = if selected {
            c.rrect(x, y, cw, ch, p.radius_sm, p.primary, 1.0);
            contrast_on(p.primary)
        } else {
            c.rrect(x, y, cw, ch, p.radius_sm, p.card, 1.0);
            c.rrect_line(x, y, cw, ch, p.radius_sm, p.border_width, p.line);
            p.text
        };
        c.text(&f.regular, x + 9.0, y + 15.0, 11.0, label, fg, tw + 1.0);
        if locked {
            lock_icon(c, x + cw - 11.0, y + ch / 2.0, if selected { fg } else { p.warning });
        }
        hits.push(Hit { x, y, w: cw, h: ch, action: make_action(id) });
        x += cw + 4.0;
    }
    if !items.is_empty() {
        y += ch + 6.0;
    }
    y
}

/// Draws a collapsible section header with optional badge and master switch; returns `(y, open)`.
#[allow(clippy::too_many_arguments)]
fn draw_section_header(
    c: &mut Canvas,
    v: &View,
    w: f32,
    mut y: f32,
    id: &str,
    title: &str,
    accent: Rgb,
    badge: &str,
    master_switch: Option<(bool, bool, Action)>,
    hits: &mut Vec<Hit>,
) -> (f32, bool) {
    let f = v.fonts;
    let p = v.palette;
    c.line(14.0, y, w - 14.0, y, 1.0, p.line);
    y += 6.0;
    let open = v.expanded.contains(id);
    if let Some((on, locked, sw_action)) = master_switch {
        c.text(&f.bold, 14.0, y + 14.0, 11.0, title, accent, w - 134.0);
        if locked {
            lock_icon(c, w - 76.0, y + 11.0, p.warning);
        } else {
            c.text(&f.regular, w - 102.0, y + 14.0, 10.5, badge, p.muted, 34.0);
        }
        switch(c, w - 66.0, y + 3.0, on, 1.0, p);
        hits.push(Hit { x: w - 68.0, y, w: 36.0, h: 22.0, action: sw_action });
    } else {
        c.text(&f.bold, 14.0, y + 14.0, 11.0, title, accent, w - 126.0);
        if !badge.is_empty() {
            let bw = text_width(&f.regular, badge, 10.5).min(88.0);
            c.text(&f.regular, w - 30.0 - bw, y + 14.0, 10.5, badge, p.muted, bw + 2.0);
        }
    }
    chevron(c, w - 20.0, y + 11.0, open, p.muted);
    hits.push(Hit { x: 0.0, y, w, h: 22.0, action: Action::ToggleGroup(id.to_string()) });
    (y + 24.0, open)
}

/// Content of the Filtros tab starting at `y`; returns the y after it.
fn draw_filters(c: &mut Canvas, v: &View, w: f32, mut y: f32, hits: &mut Vec<Hit>) -> f32 {
    let f = v.fonts;
    let p = v.palette;
    let fl = v.filters;
    let fv = v.fview;
    let track_r = if p.radius_sm == 0.0 { 0.0 } else { 2.0 };
    // Pill settings.
    c.text(&f.bold, 14.0, y + 12.0, 11.0, &t("PÍLULA"), p.muted, w - 28.0);
    y += 20.0;
    for (kind, label, value, min, max) in [
        (Slider::Alpha, t("Opacidade"), crate::db::clamp_hud_alpha(fl.hud_alpha) as f32, 0.15f32, 1.0f32),
        (Slider::Scale, t("Tamanho"), crate::db::clamp_hud_scale(fl.hud_scale) as f32, 0.7, 1.6),
    ] {
        let value = match v.slider_preview {
            Some((k, val)) if k == kind => val,
            _ => value,
        };
        c.text(&f.regular, 14.0, y + 15.0, 12.0, &label, p.text, 90.0);
        let (tx, tw) = (110.0, w - 110.0 - 56.0);
        let frac = ((value - min) / (max - min)).clamp(0.0, 1.0);
        c.rrect(tx, y + 9.0, tw, 4.0, track_r, p.line, 1.0);
        c.rrect(tx, y + 9.0, tw * frac, 4.0, track_r, p.primary, 1.0);
        c.circle(tx + tw * frac, y + 11.0, 6.5, p.text, 1.0);
        c.text(&f.bold, w - 48.0, y + 15.0, 11.0, &format!("{}%", (value * 100.0).round()), p.muted, 40.0);
        hits.push(Hit { x: tx - 8.0, y, w: tw + 16.0, h: 22.0, action: Action::Slider(kind) });
        y += 26.0;
    }
    y = draw_switch_row(
        c,
        f,
        p,
        14.0,
        w,
        y,
        &t("Ao esconder, virar olho arrastável"),
        fl.hud_hide_to_eye,
        false,
        Action::ToggleFilter("hudHideToEye"),
        hits,
    );
    y = draw_switch_row(
        c,
        f,
        p,
        14.0,
        w,
        y,
        &t("Esconder sem contagem"),
        fv.autohide,
        false,
        Action::ToggleAutohide,
        hits,
    );
    y = draw_switch_row(
        c,
        f,
        p,
        14.0,
        w,
        y,
        &t("Esconder em tela cheia ao compartilhar"),
        fv.auto_hide_fullscreen,
        false,
        Action::ToggleAutoHideFullscreen,
        hits,
    );
    y += 6.0;

    // Appearance & Language (collapsible).
    let style_lbl = t(pill_theme::style_label(&fv.ui_style));
    let (next_y, app_open) = draw_section_header(
        c,
        v,
        w,
        y,
        "filter:APPEARANCE",
        &t("APARÊNCIA & IDIOMA"),
        p.primary,
        &style_lbl,
        None,
        hits,
    );
    y = next_y;
    if app_open {
        c.text(&f.bold, 22.0, y + 12.0, 10.5, &t("Tema"), p.muted, w - 36.0);
        y += 17.0;
        let theme_items = [
            ("dark", t("Escuro"), fv.theme_mode == "dark", false),
            ("light", t("Claro"), fv.theme_mode == "light", false),
            ("system", t("Sistema"), fv.theme_mode == "system", false),
        ];
        y = draw_chip_row(c, f, p, 22.0, w, y, &theme_items, hits, Action::SetThemeMode);

        c.text(&f.bold, 22.0, y + 12.0, 10.5, &t("Estilo"), p.muted, w - 36.0);
        y += 17.0;
        let style_items: Vec<(&'static str, String, bool, bool)> = pill_theme::STYLES
            .iter()
            .map(|&s| (s, t(pill_theme::style_label(s)), fv.ui_style == s, false))
            .collect();
        y = draw_chip_row(c, f, p, 22.0, w, y, &style_items, hits, Action::SetUiStyle);

        c.text(&f.bold, 22.0, y + 12.0, 10.5, &t("Idioma"), p.muted, w - 36.0);
        y += 17.0;
        let lang_items = [
            ("pt-BR", "Português".to_string(), fv.primary_language == "pt-BR", false),
            ("en-US", "English".to_string(), fv.primary_language == "en-US", false),
            ("zh-Hans", "简体中文".to_string(), fv.primary_language == "zh-Hans", false),
            ("zh-Hant", "繁體中文".to_string(), fv.primary_language == "zh-Hant", false),
        ];
        y = draw_chip_row(c, f, p, 22.0, w, y, &lang_items, hits, Action::SetLanguage);
        y += 2.0;
    }

    // Focus filter switches (collapsible per app/platform with a master on/off switch).
    for (g_idx, (title, accent, items)) in FILTER_GROUPS.iter().enumerate() {
        let id = format!("filter:{title}");
        let on_count = items.iter().filter(|(k, _)| filter_flag(fl, k)).count();
        let all_on = !items.is_empty() && on_count == items.len();
        let count_txt = format!("{on_count}/{}", items.len());
        let (next_y, open) = draw_section_header(
            c,
            v,
            w,
            y,
            &id,
            title,
            accent.color(p),
            &count_txt,
            Some((all_on, false, Action::ToggleGroupAll(g_idx))),
            hits,
        );
        y = next_y;
        if open {
            for &(key, label) in items.iter() {
                let on = filter_flag(fl, key);
                let locked = fv.anti_cheat
                    && on
                    && (matches!(key, "rdBlockNsfw" | "twBlockSensitive")
                        || (key == "globalGrayscale" && fv.grayscale_locked));
                y = draw_switch_row(c, f, p, 22.0, w, y, &t(label), on, locked, Action::ToggleFilter(key), hits);
            }
            if *title == "YOUTUBE" {
                let yt_locked = fv.anti_cheat && fl.yt_show_only_enabled;
                y = draw_switch_row(
                    c,
                    f,
                    p,
                    22.0,
                    w,
                    y,
                    &t("Mostrar apenas estes tipos"),
                    fl.yt_show_only_enabled,
                    yt_locked,
                    Action::ToggleFilter("ytShowOnlyEnabled"),
                    hits,
                );
                let type_items: Vec<(&'static str, String, bool, bool)> = crate::youtube::BUILTIN_TYPES
                    .iter()
                    .map(|&(id, label)| {
                        let sel = fl.yt_show_only_types.iter().any(|x| x.eq_ignore_ascii_case(id));
                        let chip_locked = yt_locked && !sel;
                        (id, t(label), sel, chip_locked)
                    })
                    .collect();
                y = draw_chip_row(c, f, p, 22.0, w, y, &type_items, hits, Action::ToggleYtType);
            }
            y += 4.0;
        }
    }

    // Adult content filter (collapsible; Parental locks enabled, Anti-Bypass blocks loosening).
    let ad = &fv.adult;
    let ad_badge = if ad.enabled { "ON" } else { "OFF" };
    let ad_header_locked = fv.adult_parental_forced || (fv.anti_cheat && ad.enabled);
    let (next_y, ad_open) = draw_section_header(
        c,
        v,
        w,
        y,
        "filter:ADULT",
        &t("CONTEÚDO ADULTO"),
        p.danger,
        ad_badge,
        Some((ad.enabled, ad_header_locked, Action::ToggleAdult("enabled"))),
        hits,
    );
    y = next_y;
    if ad_open {
        if fv.adult_parental_forced {
            lock_icon(c, 26.0, y + 10.0, p.warning);
            c.text(&f.regular, 36.0, y + 14.0, 11.0, &t("Modo parental: filtro sempre ligado"), p.warning, w - 50.0);
            y += 20.0;
        } else {
            y = draw_switch_row(
                c,
                f,
                p,
                22.0,
                w,
                y,
                &t("Ativar filtro +18"),
                ad.enabled,
                fv.anti_cheat && ad.enabled,
                Action::ToggleAdult("enabled"),
                hits,
            );
        }
        if ad.enabled {
            let lock_off = fv.anti_cheat;
            y = draw_switch_row(c, f, p, 22.0, w, y, &t("Lista de sites adultos"), ad.use_domain_list, lock_off && ad.use_domain_list, Action::ToggleAdult("use_domain_list"), hits);
            y = draw_switch_row(c, f, p, 22.0, w, y, &t("SafeSearch forçado"), ad.safe_search, lock_off && ad.safe_search, Action::ToggleAdult("safe_search"), hits);
            y = draw_switch_row(c, f, p, 22.0, w, y, &t("IA de imagens local"), ad.image_ai, lock_off && ad.image_ai, Action::ToggleAdult("image_ai"), hits);
            y = draw_switch_row(c, f, p, 22.0, w, y, &t("IA de tela inteira"), ad.screen_ai, lock_off && ad.screen_ai, Action::ToggleAdult("screen_ai"), hits);
            if !fv.screen_ai_supported {
                c.text(&f.regular, 22.0, y + 11.0, 10.5, &t("IA na tela inteira não suportada neste compositor."), p.muted, w - 36.0);
                y += 16.0;
            }
            if ad.screen_ai {
                c.text(&f.bold, 22.0, y + 12.0, 10.5, &t("Modo IA tela"), p.muted, w - 36.0);
                y += 17.0;
                let censor_locked = fv.anti_cheat && ad.screen_mode != "censor";
                let mode_items = [
                    ("cover", t("Cobrir tela"), ad.screen_mode != "censor", false),
                    ("censor", t("Censurar imagem"), ad.screen_mode == "censor", censor_locked),
                ];
                y = draw_chip_row(c, f, p, 22.0, w, y, &mode_items, hits, Action::SetAdultScreenMode);

                c.text(&f.bold, 22.0, y + 12.0, 10.5, &t("Sensibilidade"), p.muted, w - 36.0);
                y += 17.0;
                let current_sens = crate::adult::normalize_screen_sensitivity(&ad.screen_sensitivity);
                let sens_rank = match current_sens.as_str() {
                    "explicit" => 0,
                    "strict" => 2,
                    _ => 1,
                };
                let sens_items = [
                    ("explicit", t("Só explícito"), current_sens == "explicit", fv.anti_cheat && 0 < sens_rank),
                    ("balanced", t("Equilibrado"), current_sens == "balanced", fv.anti_cheat && 1 < sens_rank),
                    ("strict", t("Rigoroso"), current_sens == "strict", false),
                ];
                y = draw_chip_row(c, f, p, 22.0, w, y, &sens_items, hits, Action::SetAdultScreenSensitivity);
            }
            y = draw_switch_row(c, f, p, 22.0, w, y, &t("Registrar tentativas"), ad.log_attempts, lock_off && ad.log_attempts, Action::ToggleAdult("log_attempts"), hits);
        }
        y += 4.0;
    }

    // Protection & Extensions (tamper reaction + extension auto-update).
    let (next_y, prot_open) = draw_section_header(
        c,
        v,
        w,
        y,
        "filter:PROTECTION",
        &t("PROTEÇÃO & EXTENSÕES"),
        p.warning,
        "",
        None,
        hits,
    );
    y = next_y;
    if prot_open {
        c.text(&f.bold, 22.0, y + 12.0, 10.5, &t("Ao detectar burla"), p.muted, w - 36.0);
        y += 17.0;
        let penalty_on = fv.tamper_reaction == "restore_penalty";
        let restore_locked = fv.anti_cheat && penalty_on;
        let reaction_items = [
            ("restore", t("Restaurar e registrar"), !penalty_on, restore_locked),
            ("restore_penalty", t("Bloquear tudo até 00:00"), penalty_on, false),
        ];
        y = draw_chip_row(c, f, p, 22.0, w, y, &reaction_items, hits, Action::SetTamperReaction);
        y = draw_switch_row(
            c,
            f,
            p,
            22.0,
            w,
            y,
            &t("Atualizar extensões automaticamente"),
            fv.ext_auto_update,
            false,
            Action::ToggleExtAutoUpdate,
            hits,
        );
        y += 4.0;
    }

    // Launchers & games (collapsible, with master switch on header).
    let launchers_id = "filter:LAUNCHERS".to_string();
    let launchers_count = if fl.launcher_filter_enabled { "1/1" } else { "0/1" };
    let (next_y, launchers_open) = draw_section_header(
        c,
        v,
        w,
        y,
        &launchers_id,
        &t("LAUNCHERS & JOGOS"),
        p.primary,
        launchers_count,
        Some((fl.launcher_filter_enabled, fv.anti_cheat && fl.launcher_filter_enabled, Action::ToggleFilter("launcherFilterEnabled"))),
        hits,
    );
    y = next_y;
    if launchers_open {
    y = draw_switch_row(
        c,
        f,
        p,
        22.0,
        w,
        y,
        &t("Bloquear jogos por tag/nome (Launchers & Web)"),
        fl.launcher_filter_enabled,
        fv.anti_cheat && fl.launcher_filter_enabled,
        Action::ToggleFilter("launcherFilterEnabled"),
        hits,
    );
    y += 2.0;
    if v.fview.anti_cheat {
        lock_icon(c, 20.0, y + 10.0, p.warning);
        c.text(&f.regular, 30.0, y + 14.0, 11.0, &t("Anti-Burla ativo: desative para remover tags/nomes ou desligar o filtro."), p.warning, w - 44.0);
        y += 20.0;
    }
    let tag_chips: Vec<String> = v.fview.tag_names.iter().map(|(_, shown)| shown.clone()).collect();
    for (idx, label, placeholder, chips) in [
        (0usize, t("Tags bloqueadas"), t("Buscar tag (ex: Ação, Souls-like, Terror)..."), tag_chips),
        (1usize, t("Jogos bloqueados por nome"), t("Buscar jogo na Steam..."), fl.launcher_blocked_names.clone()),
    ] {
        c.text(&f.bold, 14.0, y + 12.0, 11.0, &label, p.muted, w - 28.0);
        y += 18.0;
        // Text field + add button.
        let focused = v.focus == Some(idx);
        let (fx, fw, fh) = (14.0, w - 14.0 - 70.0, 26.0);
        c.rrect(fx, y, fw, fh, p.radius_sm, p.card, 1.0);
        c.rrect_line(fx, y, fw, fh, p.radius_sm, p.border_width, if focused { p.primary } else { p.line });
        let input = &v.inputs[idx];
        if input.text.is_empty() && !focused {
            c.text(&f.regular, fx + 8.0, y + 17.0, 12.0, &placeholder, p.muted, fw - 16.0);
        } else {
            let tw = c.text(&f.regular, fx + 8.0, y + 17.0, 12.0, &input.text, p.text, fw - 16.0);
            if focused {
                c.line(fx + 9.0 + tw, y + 6.0, fx + 9.0 + tw, y + fh - 6.0, 1.2, p.primary);
            }
        }
        hits.push(Hit { x: fx, y, w: fw, h: fh, action: Action::FocusInput(idx) });
        c.rrect(w - 64.0, y, 50.0, fh, p.radius_sm, p.primary, 1.0);
        c.text(&f.bold, w - 55.0, y + 17.0, 12.0, "+ Add", contrast_on(p.primary), 40.0);
        hits.push(Hit { x: w - 64.0, y, w: 50.0, h: fh, action: Action::AddInput(idx) });
        y += fh + 4.0;
        // Suggestions dropdown.
        if focused && !input.suggestions.is_empty() {
            let sh = 22.0;
            let n = input.suggestions.len().min(6);
            c.rrect(fx, y, fw, sh * n as f32 + 6.0, p.radius_sm, p.bg, 1.0);
            c.rrect_line(fx, y, fw, sh * n as f32 + 6.0, p.radius_sm, p.border_width, p.line);
            let item_r = (p.radius_sm - 2.0).max(0.0);
            for (i, (shown, _)) in input.suggestions.iter().take(6).enumerate() {
                let ry = y + 3.0 + i as f32 * sh;
                let selected = input.selected == Some(i);
                let item_text = if selected && p.card == p.bg {
                    c.rrect(fx + 3.0, ry, fw - 6.0, sh, item_r, p.primary, 1.0);
                    contrast_on(p.primary)
                } else {
                    if selected {
                        c.rrect(fx + 3.0, ry, fw - 6.0, sh, item_r, p.card, 1.0);
                    }
                    p.text
                };
                c.text(&f.regular, fx + 10.0, ry + 15.0, 12.0, shown, item_text, fw - 20.0);
                hits.push(Hit { x: fx, y: ry, w: fw, h: sh, action: Action::PickSuggestion(idx, i) });
            }
            y += sh * n as f32 + 10.0;
        }
        // Chips.
        let mut x = 14.0;
        let ch = 22.0;
        for (i, chip) in chips.iter().enumerate() {
            let tw = text_width(&f.regular, chip, 11.0).min(220.0);
            let cw = tw + 30.0;
            if x + cw > w - 12.0 && x > 14.0 {
                x = 14.0;
                y += ch + 4.0;
            }
            c.rrect(x, y, cw, ch, p.radius_sm, p.card, 1.0);
            c.rrect_line(x, y, cw, ch, p.radius_sm, p.border_width, p.line);
            c.text(&f.regular, x + 9.0, y + 15.0, 11.0, chip, p.text, tw + 1.0);
            if v.fview.anti_cheat {
                lock_icon(c, x + cw - 11.0, y + ch / 2.0, p.warning);
            } else {
                close_icon(c, x + cw - 11.0, y + ch / 2.0, 6.0, p.muted);
            }
            hits.push(Hit { x: x + cw - 20.0, y, w: 20.0, h: ch, action: Action::RemoveChip(idx, i) });
            x += cw + 4.0;
        }
        if !chips.is_empty() {
            y += ch + 6.0;
        }
        y += 6.0;
    }
    }
    y + 6.0
}

/// Draws the panel at logical width `w` and height `h` (0 = measure only); returns the
/// hit areas and the content height (before scrolling).
fn draw_panel(c: &mut Canvas, v: &View, w: f32, h: f32) -> (Vec<Hit>, f32) {
    let mut hits = Vec::new();
    let f = v.fonts;
    let p = v.palette;
    let bw = p.border_width;
    let inset = (bw / 2.0).max(0.5);
    c.bg_rrect(0.0, 0.0, w, h, p.radius_md, p.bg, v.alpha);
    c.rrect_line(inset, inset, w - 2.0 * inset, h - 2.0 * inset, p.radius_md, bw, p.line);
    // Header: title, hide, open the app, close.
    c.text(&f.bold, 14.0, 25.0, 13.0, "Chronos", p.text, 120.0);
    c.text(&f.regular, 82.0, 25.0, 11.0, &t("Pílula & Filtros de Foco"), p.muted, w - 200.0);
    eye_icon(c, w - 82.0, 20.0, 15.0, true, p.muted);
    hits.push(Hit { x: w - 96.0, y: 6.0, w: 28.0, h: 28.0, action: Action::Disable });
    expand_icon(c, w - 52.0, 20.0, 12.0, p.text);
    hits.push(Hit { x: w - 66.0, y: 6.0, w: 28.0, h: 28.0, action: Action::OpenApp });
    close_icon(c, w - 22.0, 20.0, 10.0, p.muted);
    hits.push(Hit { x: w - 36.0, y: 6.0, w: 28.0, h: 28.0, action: Action::ClosePanel });
    // Tabs.
    let ty = HEADER_H;
    let tw = (w - 20.0) / 2.0;
    for (i, (tab, label)) in [(Tab::Tempo, t("Tempo")), (Tab::Filtros, t("Filtros"))].into_iter().enumerate() {
        let x = 10.0 + i as f32 * tw;
        let active = v.tab == tab;
        if active {
            c.rrect(x, ty, tw, TABS_H - 6.0, p.radius_sm, p.card, 1.0);
            c.rrect_line(x, ty, tw, TABS_H - 6.0, p.radius_sm, p.border_width, p.line);
        }
        let lw = text_width(&f.bold, &label, 12.0);
        c.text(&f.bold, x + (tw - lw) / 2.0, ty + 18.0, 12.0, &label, if active { p.primary } else { p.muted }, tw);
        hits.push(Hit { x, y: ty, w: tw, h: TABS_H - 6.0, action: Action::SetTab(tab) });
    }
    // Scrolled content, clipped below the tabs.
    let top = HEADER_H + TABS_H;
    let saved_clip = c.clip;
    c.clip = (top, if h > 0.0 { h - 6.0 } else { f32::MAX });
    let mut content_hits = Vec::new();
    let start = top + 4.0 - v.scroll;
    let end = match v.tab {
        Tab::Tempo => draw_tempo(c, v, w, start, &mut content_hits),
        Tab::Filtros => draw_filters(c, v, w, start, &mut content_hits),
    };
    c.clip = saved_clip;
    let content_h = end - start + 8.0;
    hits.extend(content_hits.into_iter().filter(|hit| hit.y + hit.h > top && (h <= 0.0 || hit.y < h - 6.0)));
    // Toast.
    if let Some((msg, ok)) = v.toast {
        let tw = (text_width(&f.regular, msg, 12.0) + 24.0).min(w - 24.0);
        let ty = if h > 0.0 { h - 40.0 } else { 0.0 };
        let toast_bg = if *ok { p.primary } else { p.danger };
        let toast_r = if p.radius_sm == 0.0 { 0.0 } else { 14.0 };
        c.rrect((w - tw) / 2.0, ty, tw, 28.0, toast_r, toast_bg, 0.96);
        c.text(&f.regular, (w - tw) / 2.0 + 12.0, ty + 18.0, 12.0, msg, contrast_on(toast_bg), tw - 24.0);
    }
    (hits, content_h)
}

// ------------------------------------------------------------------ pill frontend

#[derive(Clone, Debug)]
enum RepeatAction {
    BackSpace,
    Text(String),
}

#[derive(Clone, Debug)]
struct RepeatKey {
    raw_code: u32,
    action: RepeatAction,
    next_at: Instant,
    interval: Duration,
}

struct Pill {
    fonts: std::rc::Rc<Fonts>,
    font_cache: FontCache,
    palette: PillPalette,
    mode: Mode,
    settings: Settings,
    snap: Snapshot,
    /// Surface size (user size applied) and top-left position in output coordinates.
    size: (u32, u32),
    pos: (i32, i32),
    last_output_size: Option<(i32, i32)>,
    /// Screen area without the taskbar, relative to the screen (`None` = the whole screen).
    usable_area: Option<ScreenRect>,
    hits: Vec<Hit>,
    drawn_key: Option<String>,
    press: Option<(f64, f64)>,
    dragging: bool,
    // Panel state.
    tab: Tab,
    scroll: f32,
    content_h: f32,
    expanded: HashSet<String>,
    filters: crate::db::FocusFilters,
    fview: FilterView,
    slider: Option<(Slider, f32)>,
    inputs: [Input; 2],
    focus: Option<usize>,
    toast: Option<(String, bool, Instant)>,
    quota_notice: Option<(String, String, Instant)>,
    last_quota_seq: i64,
    suggest_tx: mpsc::Sender<(usize, String, Vec<(String, String)>)>,
    suggest_rx: mpsc::Receiver<(usize, String, Vec<(String, String)>)>,
    suggest_due: Option<(usize, Instant)>,
    key_repeat: Option<RepeatKey>,
    /// Redraw requested by an event; done at most once per compositor frame.
    needs_update: bool,
    source: Option<fn() -> Snapshot>,
    last_update: Instant,
    last_state_rev: i64,
    open_app_requested: bool,
    auto_hidden_fullscreen: bool,
    auto_hidden_app: bool,
}

impl Pill {
    fn new(source: Option<fn() -> Snapshot>, start_panel: Option<Tab>) -> Result<Self, String> {
        let palette = pill_theme::current();
        let (font_cache, fonts) = FontCache::init(palette.font_body).ok_or("no font (fc-match)")?;
        prewarm_style_fonts_async();
        let (suggest_tx, suggest_rx) = mpsc::channel();
        let filters = match crate::db::try_get_conn() {
            Some(_) => crate::db::get_focus_filters(),
            None => crate::db::FocusFilters::default(),
        };
        let fview = filter_view(&filters);
        let last_state_rev = crate::db::try_get_conn().map_or(0, |_| crate::db::get_state_revision());
        let last_quota_seq = crate::reminders::latest_event().map_or(0, |e| e.seq);
        let settings = read_settings();
        let auto_hidden_app =
            should_hide_for_app(settings.hide_when_app_open, app_visible_until(), Instant::now());
        Ok(Self {
            fonts,
            font_cache,
            palette,
            mode: if start_panel.is_some() { Mode::Panel } else { Mode::Compact },
            settings,
            snap: Snapshot::empty(),
            size: (0, 0),
            pos: (0, 0),
            last_output_size: None,
            usable_area: None,
            hits: Vec::new(),
            drawn_key: None,
            press: None,
            dragging: false,
            tab: start_panel.unwrap_or(Tab::Tempo),
            scroll: 0.0,
            content_h: 0.0,
            expanded: HashSet::new(),
            filters,
            fview,
            slider: None,
            inputs: [Input::default(), Input::default()],
            focus: None,
            toast: None,
            quota_notice: None,
            last_quota_seq,
            suggest_tx,
            suggest_rx,
            suggest_due: None,
            key_repeat: None,
            needs_update: true,
            source,
            last_update: Instant::now() - Duration::from_secs(5),
            last_state_rev,
            open_app_requested: false,
            auto_hidden_fullscreen: false,
            auto_hidden_app,
        })
    }

    fn detect_auto_hide_fullscreen(&self) -> bool {
        if !self.settings.auto_hide_fullscreen {
            return false;
        }
        let plat = crate::platform::current();
        let fullscreen = plat
            .active_window()
            .focused_window()
            .ok()
            .flatten()
            .is_some_and(|w| w.fullscreen);
        if !fullscreen {
            return false;
        }
        let sharing = plat.screen_capture().is_screen_sharing().unwrap_or(false);
        should_auto_hide(fullscreen, sharing, self.settings.auto_hide_fullscreen)
    }

    fn visible_mode(&self) -> Option<Mode> {
        let s = &self.settings;
        if !s.enabled {
            return None;
        }
        if s.hide_when_app_open && self.auto_hidden_app {
            return None;
        }
        if s.eye {
            return if s.hide_to_eye { Some(Mode::Eye) } else { None };
        }
        if s.autohide && self.mode != Mode::Panel && self.snap.hero == Hero::Idle {
            return None;
        }
        if s.auto_hide_fullscreen && self.auto_hidden_fullscreen {
            return None;
        }
        Some(self.mode)
    }

    fn clamp_pos(&self, output_size: (i32, i32), x: i32, y: i32) -> (i32, i32) {
        let (ow, oh) = output_size;
        let (w, h) = (self.size.0 as i32, self.size.1 as i32);
        (x.clamp(0, (ow - w).max(0)), y.clamp(0, (oh - h).max(0)))
    }

    fn active_quota_notice(&self) -> Option<(&str, &str)> {
        self.quota_notice
            .as_ref()
            .filter(|(_, _, at)| at.elapsed() < Duration::from_secs(3))
            .map(|(txt, lvl, _)| (txt.as_str(), lvl.as_str()))
    }

    fn compact_px(&self) -> (i32, i32) {
        let us = self.settings.scale;
        let (cw, ch) = compact_size_with_notice(&self.snap, &self.fonts, self.active_quota_notice());
        ((cw * us).ceil() as i32, (ch * us).ceil() as i32)
    }

    fn view(&self) -> View<'_> {
        View {
            snap: &self.snap,
            fonts: &self.fonts,
            palette: &self.palette,
            alpha: self.settings.alpha,
            tab: self.tab,
            scroll: self.scroll,
            expanded: &self.expanded,
            filters: &self.filters,
            fview: &self.fview,
            slider_preview: self.slider,
            inputs: &self.inputs,
            focus: self.focus,
            toast: None,
        }
    }

    /// Logical size of a mode (panel height follows its content, up to a maximum).
    fn mode_size(&mut self, output_size: (i32, i32), mode: Mode) -> (f32, f32) {
        match mode {
            Mode::Eye => (EYE_D, EYE_D),
            Mode::Compact => compact_size_with_notice(&self.snap, &self.fonts, self.active_quota_notice()),
            Mode::Panel => {
                let mut empty: [u8; 0] = [];
                let mut measure = Canvas { buf: &mut empty, w: 0, h: 0, k: 1.0, clip: (0.0, f32::MAX) };
                let v = View { scroll: 0.0, ..self.view() };
                let (_, content_h) = draw_panel(&mut measure, &v, PANEL_W, 0.0);
                self.content_h = content_h;
                let (_, oh) = output_size;
                (PANEL_W, panel_height(content_h, oh, self.settings.scale))
            }
        }
    }

    fn render_key(&self, mode: Mode, scale: u32) -> String {
        let toast = self
            .toast
            .as_ref()
            .filter(|(_, _, at)| at.elapsed() < Duration::from_millis(2600))
            .map(|(m, ok, _)| (m.clone(), *ok));
        let qnotice = self.active_quota_notice().map(|(m, l)| (m.to_string(), l.to_string()));
        format!(
            "{mode:?}{:?}{:?}{:?}{:?}{}{:?}{:?}{}{:?}{:?}{:?}{:?}{:?}{:?}{:?}{}",
            self.snap,
            self.settings,
            self.palette,
            std::rc::Rc::as_ptr(&self.fonts),
            scale.max(1),
            self.size,
            self.tab,
            self.scroll,
            self.expanded,
            self.fview,
            self.slider,
            self.inputs,
            self.focus,
            toast,
            qnotice,
            CJK_READY_REV.load(std::sync::atomic::Ordering::Relaxed)
        )
    }

    fn toast(&mut self, msg: impl Into<String>, ok: bool) {
        self.toast = Some((msg.into(), ok, Instant::now()));
    }

    fn reload_filters(&mut self) {
        if crate::db::try_get_conn().is_some() {
            self.filters = crate::db::get_focus_filters();
            self.fview = filter_view(&self.filters);
        }
    }

    fn apply_filters(&mut self, next: crate::db::FocusFilters, ok_msg: &str) {
        match save_filters(&next) {
            Ok(()) => self.toast(t(ok_msg), true),
            Err(e) => self.toast(e, false),
        }
        self.reload_filters();
    }

    fn slider_value_at(&self, kind: Slider, lx: f64) -> f32 {
        let w = PANEL_W;
        let (tx, tw) = (110.0, w - 110.0 - 56.0);
        let (min, max) = match kind {
            Slider::Alpha => (0.15, 1.0),
            Slider::Scale => (0.7, 1.6),
        };
        let x = (lx / self.settings.scale as f64) as f32;
        let frac = ((x - tx) / tw).clamp(0.0, 1.0);
        ((min + frac * (max - min)) * 100.0).round() / 100.0
    }

    fn commit_slider(&mut self) {
        let Some((kind, value)) = self.slider.take() else { return };
        let mut next = self.filters.clone();
        match kind {
            Slider::Alpha => next.hud_alpha = value as f64,
            Slider::Scale => next.hud_scale = value as f64,
        }
        self.apply_filters(next, "Pílula atualizada");
    }

    fn add_from_input(&mut self, idx: usize, value: Option<String>) {
        let raw = value.unwrap_or_else(|| self.inputs[idx].text.trim().to_string());
        if raw.is_empty() {
            return;
        }
        let mut next = self.filters.clone();
        let list = if idx == 0 { &mut next.launcher_blocked_tags } else { &mut next.launcher_blocked_names };
        if list.iter().any(|x| x.eq_ignore_ascii_case(&raw)) {
            self.toast(t("Já está na lista."), false);
            return;
        }
        list.push(raw);
        self.inputs[idx] = Input::default();
        self.apply_filters(next, "Adicionado");
    }

    fn remove_chip(&mut self, idx: usize, i: usize) {
        let mut next = self.filters.clone();
        let list = if idx == 0 { &mut next.launcher_blocked_tags } else { &mut next.launcher_blocked_names };
        if i < list.len() {
            list.remove(i);
            self.apply_filters(next, "Removido");
        }
    }

    /// Steam suggestions in the background (the panel keeps responding).
    fn request_suggestions(&mut self, idx: usize) {
        let q = self.inputs[idx].text.trim().to_string();
        let min = if idx == 0 { 1 } else { 2 };
        if q.chars().count() < min {
            self.inputs[idx].suggestions.clear();
            self.inputs[idx].selected = None;
            return;
        }
        let tx = self.suggest_tx.clone();
        std::thread::spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
            let kind = if idx == 0 { "tag" } else { "game" };
            let payload = rt.block_on(crate::local_api::handle_launchers_autocomplete_payload(kind, &q, None));
            let list = payload
                .get("results")
                .and_then(|r| r.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|it| {
                            if idx == 0 {
                                let value = it.get("canonicalEn").and_then(|v| v.as_str())?.to_string();
                                let shown = it.get("displayName").and_then(|v| v.as_str()).unwrap_or(&value).to_string();
                                Some((shown, value))
                            } else {
                                let title = it.get("title").and_then(|v| v.as_str())?.to_string();
                                Some((title.clone(), title))
                            }
                        })
                        .take(6)
                        .collect()
                })
                .unwrap_or_default();
            let _ = tx.send((idx, q, list));
        });
    }

    /// Shrinks to the draggable eye when `hud_hide_to_eye` is on, or hides the pill completely.
    fn hide_pill(&mut self) {
        self.mode = Mode::Compact;
        if read_settings().hide_to_eye {
            let _ = crate::db::set_config(EYE_KEY, "1");
            let _ = crate::db::bump_state_revision();
        } else {
            let _ = set_enabled(false);
        }
        crate::local_api::notify_state_changed();
    }

    fn act(&mut self, action: Action, lx: f64) {
        if !matches!(action, Action::FocusInput(_) | Action::PickSuggestion(..) | Action::AddInput(_)) {
            self.focus = None;
        }
        match action {
            Action::Hide | Action::Disable => self.hide_pill(),
            Action::Show => {
                let _ = crate::db::set_config(EYE_KEY, "0");
            }
            Action::OpenPanel => {
                self.mode = Mode::Panel;
                self.reload_filters();
            }
            Action::ClosePanel => self.mode = Mode::Compact,
            Action::OpenApp => {
                self.mode = Mode::Compact;
                self.open_app_requested = true;
            }
            Action::SetTab(tab) => {
                self.tab = tab;
                self.scroll = 0.0;
                self.reload_filters();
            }
            Action::ToggleGroup(id) => {
                if !self.expanded.remove(&id) {
                    self.expanded.insert(id);
                }
            }
            Action::ToggleGroupAll(idx) => {
                let mut next = self.filters.clone();
                let turned_on = toggle_group_all(&mut next, idx);
                self.apply_filters(next, if turned_on { "Filtro ativado" } else { "Filtro desativado" });
            }
            Action::ToggleFilter(key) => {
                match toggle_filter_checked(&self.filters, key) {
                    Ok((msg, ok)) => self.toast(t(msg), ok),
                    Err(e) => self.toast(e, false),
                }
                self.reload_filters();
            }
            Action::ToggleAutohide => {
                let next = !autohide();
                match set_autohide(next) {
                    Ok(()) => {
                        crate::local_api::notify_state_changed();
                        self.toast(t(if next { "Filtro ativado" } else { "Filtro desativado" }), true);
                    }
                    Err(e) => self.toast(e, false),
                }
                self.reload_filters();
            }
            Action::ToggleAutoHideFullscreen => {
                let next = !auto_hide_fullscreen();
                match set_auto_hide_fullscreen(next) {
                    Ok(()) => {
                        crate::local_api::notify_state_changed();
                        self.toast(t(if next { "Filtro ativado" } else { "Filtro desativado" }), true);
                    }
                    Err(e) => self.toast(e, false),
                }
                self.reload_filters();
            }
            Action::SetThemeMode(mode) => {
                match save_theme_mode(mode) {
                    Ok(()) => {
                        refresh_theme(&mut self.palette, &mut self.font_cache, &mut self.fonts, &mut self.needs_update);
                        self.toast(t("Pílula atualizada"), true);
                    }
                    Err(e) => self.toast(e, false),
                }
                self.reload_filters();
            }
            Action::SetUiStyle(style) => {
                match save_ui_style(style) {
                    Ok(()) => {
                        refresh_theme(&mut self.palette, &mut self.font_cache, &mut self.fonts, &mut self.needs_update);
                        self.toast(t("Pílula atualizada"), true);
                    }
                    Err(e) => self.toast(e, false),
                }
                self.reload_filters();
            }
            Action::SetLanguage(lang) => {
                match save_primary_language(lang) {
                    Ok(()) => self.toast(t("Pílula atualizada"), true),
                    Err(e) => self.toast(e, false),
                }
                self.reload_filters();
            }
            Action::ToggleYtType(type_id) => {
                match toggle_yt_show_only_type_checked(&self.filters, type_id) {
                    Ok(msg) => self.toast(t(msg), true),
                    Err(e) => self.toast(e, false),
                }
                self.reload_filters();
            }
            Action::ToggleAdult(key) => {
                let mut next = crate::adult::settings();
                if key == "screen_ai" && !next.screen_ai && !self.fview.screen_ai_supported {
                    self.toast(t("IA na tela inteira não suportada neste compositor."), false);
                    return;
                }
                toggle_adult_field(&mut next, key);
                match save_adult_checked(next) {
                    Ok(()) => self.toast(t("Filtro de conteúdo adulto salvo."), true),
                    Err(e) => self.toast(e, false),
                }
                self.reload_filters();
            }
            Action::SetAdultScreenMode(mode) => {
                match save_adult_screen_mode_checked(mode) {
                    Ok(()) => self.toast(t("Filtro de conteúdo adulto salvo."), true),
                    Err(e) => self.toast(e, false),
                }
                self.reload_filters();
            }
            Action::SetAdultScreenSensitivity(sensitivity) => {
                match save_adult_screen_sensitivity_checked(sensitivity) {
                    Ok(()) => self.toast(t("Filtro de conteúdo adulto salvo."), true),
                    Err(e) => self.toast(e, false),
                }
                self.reload_filters();
            }
            Action::SetTamperReaction(reaction) => {
                match save_tamper_reaction_checked(reaction) {
                    Ok(()) => self.toast(t("Reação a burlas salva."), true),
                    Err(e) => self.toast(e, false),
                }
                self.reload_filters();
            }
            Action::ToggleExtAutoUpdate => {
                let next = !crate::local_api::extension_auto_update_enabled();
                crate::local_api::set_extension_auto_update(next);
                crate::local_api::notify_state_changed();
                self.toast(t(if next { "Filtro ativado" } else { "Filtro desativado" }), true);
                self.reload_filters();
            }
            Action::Slider(kind) => {
                self.slider = Some((kind, self.slider_value_at(kind, lx)));
            }
            Action::FocusInput(i) => self.focus = Some(i),
            Action::AddInput(i) => {
                let pick = self.inputs[i].selected.and_then(|s| self.inputs[i].suggestions.get(s)).map(|s| s.1.clone());
                self.add_from_input(i, pick);
                self.focus = Some(i);
            }
            Action::PickSuggestion(i, s) => {
                let value = self.inputs[i].suggestions.get(s).map(|x| x.1.clone());
                self.add_from_input(i, value);
                self.focus = Some(i);
            }
            Action::RemoveChip(i, c) => self.remove_chip(i, c),
        }
        self.settings = read_settings();
        self.needs_update = true;
    }
}

impl PillFrontend for Pill {
    fn on_configure(&mut self) {
        self.drawn_key = None;
        self.needs_update = true;
    }

    fn on_closed(&mut self) {
        self.drawn_key = None;
        self.hits.clear();
        self.press = None;
        self.dragging = false;
        self.focus = None;
        self.key_repeat = None;
    }

    fn on_scale_changed(&mut self, _scale: u32) {
        self.drawn_key = None;
        self.needs_update = true;
    }

    fn on_output_updated(&mut self) {
        self.needs_update = true;
    }

    fn on_pointer_press(&mut self, x: f64, y: f64) {
        let us = self.settings.scale as f64;
        let (hx, hy) = ((x / us) as f32, (y / us) as f32);
        let hit = self
            .hits
            .iter()
            .find(|h| hx >= h.x && hx < h.x + h.w && hy >= h.y && hy < h.y + h.h)
            .map(|h| h.action.clone());
        if let Some(Action::Slider(kind)) = hit {
            self.focus = None;
            self.slider = Some((kind, self.slider_value_at(kind, x)));
            self.needs_update = true;
            return;
        }
        self.press = Some((x, y));
        self.dragging = false;
    }

    fn on_pointer_motion(&mut self, x: f64, y: f64, output_size: (i32, i32)) -> Option<(i32, i32)> {
        if let Some((kind, _)) = self.slider {
            self.slider = Some((kind, self.slider_value_at(kind, x)));
            self.needs_update = true;
            return None;
        }
        let (px, py) = self.press?;
        let (dx, dy) = (x - px, y - py);
        if !self.dragging && dx.hypot(dy) < 5.0 {
            return None;
        }
        self.dragging = true;
        let (nx, ny) = self.clamp_pos(output_size, self.pos.0 + dx.round() as i32, self.pos.1 + dy.round() as i32);
        if (nx, ny) != self.pos {
            self.pos = (nx, ny);
            Some((nx, ny))
        } else {
            None
        }
    }

    fn on_pointer_release(&mut self) {
        if self.slider.is_some() {
            self.commit_slider();
            self.settings = read_settings();
            self.needs_update = true;
            return;
        }
        let was_drag = self.dragging;
        self.dragging = false;
        let Some((lx, ly)) = self.press.take() else {
            return;
        };
        if was_drag {
            // Saved as the compact pill's top-left (bottom-right corner kept) + screen size.
            let compact = self.compact_px();
            let corner = (self.pos.0 + self.size.0 as i32, self.pos.1 + self.size.1 as i32);
            let saved = (corner.0 - compact.0, corner.1 - compact.1);
            let screen_part = self
                .last_output_size
                .map(|(ow, oh)| format!("@{ow},{oh}"))
                .unwrap_or_default();
            let _ = crate::db::set_config(POS_KEY, &format!("{},{}{}", saved.0, saved.1, screen_part));
            self.settings = read_settings();
            return;
        }
        let us = self.settings.scale as f64;
        let (hx, hy) = ((lx / us) as f32, (ly / us) as f32);
        let hit = self
            .hits
            .iter()
            .find(|h| hx >= h.x && hx < h.x + h.w && hy >= h.y && hy < h.y + h.h)
            .map(|h| h.action.clone());
        match hit {
            Some(action) => self.act(action, lx),
            None if self.focus.is_some() => {
                self.focus = None;
                self.needs_update = true;
            }
            None => {}
        }
    }

    fn on_pointer_scroll(&mut self, discrete: i32, absolute: f64) {
        if self.mode == Mode::Panel {
            let delta = axis_scroll_delta(discrete, absolute);
            apply_scroll_event(&mut self.scroll, &mut self.needs_update, delta);
        }
    }

    fn on_pointer_leave(&mut self) {
        if !self.dragging && self.slider.is_none() {
            self.press = None;
        }
    }

    fn on_keyboard_leave(&mut self) {
        self.key_repeat = None;
        if self.focus.take().is_some() {
            self.needs_update = true;
        }
    }

    fn on_key_press(
        &mut self,
        key: PillKey,
        raw_code: u32,
        repeat_enabled: bool,
        repeat_delay: Duration,
        repeat_interval: Duration,
    ) {
        let Some(idx) = self.focus else {
            self.key_repeat = None;
            return;
        };
        let input = &mut self.inputs[idx];
        match key {
            PillKey::BackSpace => {
                let action = RepeatAction::BackSpace;
                self.apply_repeat_action(&action);
                if repeat_enabled {
                    self.key_repeat = Some(RepeatKey {
                        raw_code,
                        action,
                        next_at: Instant::now() + repeat_delay,
                        interval: repeat_interval,
                    });
                }
            }
            PillKey::Enter => {
                self.key_repeat = None;
                let pick = input.selected.and_then(|s| input.suggestions.get(s)).map(|s| s.1.clone());
                self.add_from_input(idx, pick);
                self.needs_update = true;
            }
            PillKey::Escape => {
                self.key_repeat = None;
                if input.suggestions.is_empty() {
                    self.focus = None;
                } else {
                    input.suggestions.clear();
                    input.selected = None;
                }
                self.needs_update = true;
            }
            PillKey::Down => {
                self.key_repeat = None;
                let n = input.suggestions.len().min(6);
                if n > 0 {
                    input.selected = Some(input.selected.map_or(0, |s| (s + 1) % n));
                }
                self.needs_update = true;
            }
            PillKey::Up => {
                self.key_repeat = None;
                let n = input.suggestions.len().min(6);
                if n > 0 {
                    input.selected = Some(input.selected.map_or(n - 1, |s| (s + n - 1) % n));
                }
                self.needs_update = true;
            }
            PillKey::Text(clean) => {
                if !clean.is_empty() {
                    let action = RepeatAction::Text(clean);
                    self.apply_repeat_action(&action);
                    if repeat_enabled {
                        self.key_repeat = Some(RepeatKey {
                            raw_code,
                            action,
                            next_at: Instant::now() + repeat_delay,
                            interval: repeat_interval,
                        });
                    }
                }
            }
            PillKey::Other => {}
        }
    }

    fn on_key_release(&mut self, raw_code: u32) {
        if self.key_repeat.as_ref().is_some_and(|r| r.raw_code == raw_code) {
            self.key_repeat = None;
        }
    }

    fn tick(&mut self, now: Instant) {
        self.tick_key_repeat(now);
        // Steam suggestions (debounced while typing).
        if let Some((idx, due)) = self.suggest_due {
            if now >= due {
                self.suggest_due = None;
                self.request_suggestions(idx);
                self.needs_update = true;
            }
        }
        let mut got = false;
        while let Ok((idx, q, list)) = self.suggest_rx.try_recv() {
            if self.inputs[idx].text.trim() == q {
                self.inputs[idx].suggestions = list;
                self.inputs[idx].selected = None;
                got = true;
            }
        }
        // Toast expiry.
        if self
            .toast
            .as_ref()
            .is_some_and(|(_, _, at)| at.elapsed() >= Duration::from_millis(2600))
        {
            self.toast = None;
            got = true;
        }
        // 3-second quota threshold notice expiry & polling.
        if self
            .quota_notice
            .as_ref()
            .is_some_and(|(_, _, at)| at.elapsed() >= Duration::from_secs(3))
        {
            self.quota_notice = None;
            got = true;
        }
        if let Some(ev) = crate::reminders::latest_event() {
            if ev.seq > self.last_quota_seq {
                self.last_quota_seq = ev.seq;
                self.quota_notice = Some((
                    format_quota_notice_text(&ev.display_name, &ev.kind, ev.value),
                    ev.level,
                    Instant::now(),
                ));
                got = true;
            }
        }
        if got {
            self.needs_update = true;
        }
        #[cfg(test)]
        if SCROLL_TEST.load(std::sync::atomic::Ordering::SeqCst) {
            self.scroll += 45.0; // like a fast wheel, every ~60 ms
            self.needs_update = true;
        }
        let busy = self.press.is_some() || self.slider.is_some() || self.focus.is_some();
        let dirty = SETTINGS_DIRTY.swap(false, std::sync::atomic::Ordering::SeqCst);
        let rev_changed = !busy
            && crate::db::try_get_conn().is_some_and(|_| {
                let rev = crate::db::get_state_revision();
                if rev != self.last_state_rev {
                    self.last_state_rev = rev;
                    true
                } else {
                    false
                }
            });
        if dirty || rev_changed || (self.last_update.elapsed() >= Duration::from_millis(1000) && !busy) {
            self.last_update = now;
            self.settings = read_settings();
            self.auto_hidden_fullscreen = if self.source.is_none() {
                self.detect_auto_hide_fullscreen()
            } else {
                false
            };
            self.auto_hidden_app =
                should_hide_for_app(self.settings.hide_when_app_open, app_visible_until(), now);
            refresh_theme(
                &mut self.palette,
                &mut self.font_cache,
                &mut self.fonts,
                &mut self.needs_update,
            );
            self.snap = match self.source {
                Some(f) => f(),
                None => snapshot(),
            };
            if dirty || rev_changed || (self.mode == Mode::Panel && self.tab == Tab::Filtros) {
                self.reload_filters();
            }
            self.needs_update = true;
        } else {
            let next_hidden_app =
                should_hide_for_app(self.settings.hide_when_app_open, app_visible_until(), now);
            if next_hidden_app != self.auto_hidden_app {
                self.auto_hidden_app = next_hidden_app;
                self.needs_update = true;
            }
        }
    }

    fn poll_timeout_ms(&self, now: Instant) -> i32 {
        self.key_repeat.as_ref().map_or(60, |rk| {
            (rk.next_at.saturating_duration_since(now).as_millis() as i32).clamp(1, 60)
        })
    }

    fn take_pending_redraw(&mut self, frame_pending: Option<Instant>, now: Instant) -> bool {
        take_pending_update(&mut self.needs_update, frame_pending, now)
    }

    fn set_usable_area(&mut self, area: ScreenRect) {
        self.usable_area = Some(area);
    }

    fn plan_surface(&mut self, output_size: (i32, i32)) -> Option<PillSurfacePlan> {
        let mode = self.visible_mode()?;
        let us = self.settings.scale;
        let (lw, lh) = self.mode_size(output_size, mode);
        let size = ((lw * us).ceil() as u32, (lh * us).ceil() as u32);
        let (clamped, _) = clamp_panel_scroll(self.scroll, self.content_h, lh);
        self.scroll = clamped;
        let compact = self.compact_px();
        let (clear_pos, (ax, ay)) = resolve_pill_anchor(
            self.settings.pos,
            self.settings.pos_screen,
            compact,
            self.usable_area,
            output_size,
        );
        self.last_output_size = Some(output_size);
        if clear_pos {
            let _ = reset_position();
            self.settings.pos = None;
            self.settings.pos_screen = None;
        }
        self.size = size;
        let pos = if self.dragging {
            self.pos
        } else {
            self.clamp_pos(output_size, ax - size.0 as i32, ay - size.1 as i32)
        };
        self.pos = pos;
        Some(PillSurfacePlan {
            width: size.0,
            height: size.1,
            x: pos.0,
            y: pos.1,
            wants_keyboard: mode == Mode::Panel,
        })
    }

    fn needs_redraw_pixels(&self, scale: u32) -> bool {
        let Some(mode) = self.visible_mode() else {
            return false;
        };
        let key = self.render_key(mode, scale);
        self.drawn_key.as_deref() != Some(key.as_str())
    }

    fn draw(&mut self, buf: &mut [u8], width: u32, height: u32, scale: u32) {
        let Some(mode) = self.visible_mode() else {
            return;
        };
        let bs = scale.max(1);
        let key = self.render_key(mode, bs);
        let toast = self
            .toast
            .as_ref()
            .filter(|(_, _, at)| at.elapsed() < Duration::from_millis(2600))
            .map(|(m, ok, _)| (m.clone(), *ok));
        let us = self.settings.scale;
        let (lw, lh) = (self.size.0 as f32 / us, self.size.1 as f32 / us);
        buf.fill(0);
        let mut canvas = Canvas { buf, w: width, h: height, k: bs as f32 * us, clip: (0.0, f32::MAX) };
        let hits = match mode {
            Mode::Panel => {
                let panel_toast = toast.or_else(|| {
                    self.active_quota_notice()
                        .map(|(txt, lvl)| (txt.to_string(), lvl != "danger"))
                });
                let v = View {
                    snap: &self.snap,
                    fonts: &self.fonts,
                    palette: &self.palette,
                    alpha: self.settings.alpha,
                    tab: self.tab,
                    scroll: self.scroll,
                    expanded: &self.expanded,
                    filters: &self.filters,
                    fview: &self.fview,
                    slider_preview: self.slider,
                    inputs: &self.inputs,
                    focus: self.focus,
                    toast: panel_toast.as_ref(),
                };
                draw_panel(&mut canvas, &v, lw, lh).0
            }
            _ => draw_small_with_notice(
                &mut canvas,
                mode,
                &self.snap,
                &self.fonts,
                &self.palette,
                self.settings.alpha,
                lw,
                lh,
                self.active_quota_notice(),
            ),
        };
        self.hits = hits;
        self.drawn_key = Some(key);
    }

    fn take_open_app_request(&mut self) -> bool {
        std::mem::take(&mut self.open_app_requested)
    }
}

fn apply_input_edit(input: &mut Input, action: &RepeatAction) -> bool {
    let changed = match action {
        RepeatAction::BackSpace => input.text.pop().is_some(),
        RepeatAction::Text(clean) => {
            if !clean.is_empty() && input.text.chars().count() < 60 {
                input.text.push_str(clean);
                true
            } else {
                false
            }
        }
    };
    if changed {
        input.selected = None;
    }
    changed
}

fn step_key_repeat(
    focus: Option<usize>,
    inputs: &mut [Input; 2],
    key_repeat: &mut Option<RepeatKey>,
    now: Instant,
) -> Option<(usize, Instant)> {
    let mut rk = key_repeat.take()?;
    let idx = focus?;
    let mut suggest = None;
    if now >= rk.next_at {
        if apply_input_edit(&mut inputs[idx], &rk.action) {
            suggest = Some((idx, now + Duration::from_millis(250)));
        }
        let step = rk.interval.max(Duration::from_millis(10));
        while rk.next_at <= now {
            rk.next_at += step;
        }
    }
    *key_repeat = Some(rk);
    suggest
}

fn panel_height(content_h: f32, output_h: i32, scale: f32) -> f32 {
    let max_h = PANEL_MAX_H.min(output_h as f32 / scale - 2.0 * MARGIN as f32);
    (HEADER_H + TABS_H + content_h).min(max_h)
}

fn clamp_panel_scroll(scroll: f32, content_h: f32, panel_h: f32) -> (f32, f32) {
    let max_scroll = (content_h - (panel_h - HEADER_H - TABS_H)).max(0.0);
    (scroll.clamp(0.0, max_scroll), max_scroll)
}

fn axis_scroll_delta(discrete: i32, absolute: f64) -> f32 {
    if discrete != 0 { discrete as f32 * 40.0 } else { absolute as f32 }
}

fn apply_scroll_event(scroll: &mut f32, needs_update: &mut bool, delta: f32) {
    if delta != 0.0 {
        *scroll = (*scroll + delta).max(0.0);
        *needs_update = true;
    }
}

fn take_pending_update(needs_update: &mut bool, frame_pending: Option<Instant>, now: Instant) -> bool {
    let waiting = frame_pending.is_some_and(|at| now.saturating_duration_since(at) < Duration::from_millis(100));
    if *needs_update && !waiting {
        *needs_update = false;
        true
    } else {
        false
    }
}

impl Pill {
    fn apply_repeat_action(&mut self, action: &RepeatAction) -> bool {
        let Some(idx) = self.focus else {
            self.key_repeat = None;
            return false;
        };
        let changed = apply_input_edit(&mut self.inputs[idx], action);
        if changed {
            self.suggest_due = Some((idx, Instant::now() + Duration::from_millis(250)));
        }
        self.needs_update = true;
        changed
    }

    fn tick_key_repeat(&mut self, now: Instant) {
        if self.key_repeat.is_none() {
            return;
        }
        if let Some(due) = step_key_repeat(self.focus, &mut self.inputs, &mut self.key_repeat, now) {
            self.suggest_due = Some(due);
        }
        if self.key_repeat.is_some() {
            self.needs_update = true;
        }
    }
}

#[cfg(test)]
static SCROLL_TEST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn refresh_palette(palette: &mut PillPalette, needs_update: &mut bool) -> bool {
    let next = pill_theme::current();
    if *palette != next {
        *palette = next;
        *needs_update = true;
        true
    } else {
        false
    }
}

fn refresh_theme(
    palette: &mut PillPalette,
    font_cache: &mut FontCache,
    fonts: &mut std::rc::Rc<Fonts>,
    needs_update: &mut bool,
) -> bool {
    let palette_changed = refresh_palette(palette, needs_update);
    let font_changed = font_cache.switch_to(palette.font_body, fonts, needs_update);
    palette_changed || font_changed
}

fn make_default_frontend() -> Result<Box<dyn PillFrontend>, String> {
    Ok(Box::new(Pill::new(None, None)?))
}

static PILL_SPAWNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Runs the pill on its own thread for the daemon's lifetime via [`crate::platform::PillHost`].
pub fn spawn() {
    if PILL_SPAWNED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    if crate::platform::current().pill_host().spawn(make_default_frontend).is_err() {
        PILL_SPAWNED.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

// ------------------------------------------------------------------ tray icon

/// Short label for the tray icon: minutes ("23") or hours ("2h").
pub fn tray_label(remaining: i64) -> String {
    let m = remaining.max(0) / 60;
    if m >= 60 {
        format!("{}h", (m / 60).min(99))
    } else {
        m.to_string()
    }
}

/// 64x64 PNG tray icon: colored rounded square (urgency) with the label in white.
pub fn render_tray_icon(label: &str, urgency: u8) -> Option<Vec<u8>> {
    crate::platform::current()
        .tray_icon()
        .render_icon_png(label, urgency)
        .ok()
}


#[cfg(test)]
pub(crate) fn sample_snapshot() -> Snapshot {
    Snapshot {
        hero: Hero::Rule {
            name: "YouTube".into(),
            remaining: 1421,
            consumed: 2179,
            quota: 3600,
            blocked: false,
            counting: true,
            host: Some("youtube.com".into()),
            activity: Some("'YouTube' ativo via 'youtube.com'".into()),
        },
        rows: vec![
            Row { id: "yt".into(), name: "YouTube".into(), remaining: 1421, blocked: false, counting: true, items: vec![] },
            Row {
                id: "g".into(),
                name: "Redes sociais".into(),
                remaining: 300,
                blocked: false,
                counting: false,
                items: vec![(true, "instagram.com".into()), (true, "x.com".into()), (false, "Discord".into())],
            },
            Row { id: "ig".into(), name: "Instagram".into(), remaining: 0, blocked: true, counting: false, items: vec![] },
        ],
        tokens: 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_filters() -> (crate::db::FocusFilters, FilterView) {
        let f = crate::db::FocusFilters {
            hud_alpha: 0.9,
            hud_scale: 1.0,
            hud_hide_to_eye: true,
            yt_block_shorts: true,
            launcher_filter_enabled: true,
            launcher_blocked_names: vec!["Valorant".into()],
            ..Default::default()
        };
        let fv = FilterView {
            tag_names: vec![("Souls-like".into(), "Souls-like".into()), ("Horror".into(), "Terror".into())],
            ..Default::default()
        };
        (f, fv)
    }

    #[test]
    fn texts_and_urgency() {
        assert_eq!(format_remaining(3725), "1:02:05");
        assert_eq!(format_remaining(-5), "00:00");
        assert_eq!(urgency(90), 2);
        assert_eq!(urgency(300), 1);
        assert_eq!(urgency(3000), 0);
        assert_eq!(compact_text(&sample_snapshot().hero), "YouTube · 23:41");
        assert_eq!(compact_text(&Hero::Idle), "Chronos");
        let c = content_for(&[("YouTube".into(), 1500), ("Steam".into(), 300)]).unwrap();
        assert_eq!((c.text.as_str(), c.urgency), ("Steam · 05:00", 1));
    }

    #[test]
    fn url_rule_matching() {
        let item = |t: &str, p: &str| crate::engine::SiteStatusItem {
            entity_id: "x".into(),
            display_name: "X".into(),
            target_type: t.into(),
            pattern: p.into(),
            daily_quota_seconds: 60,
            consumed_seconds: 0,
            remaining_seconds: 60,
            is_blocked: false,
            emergency_tokens_remaining: 2,
            is_weekend: false,
            weekend_quota_seconds: None,
            breath_seconds: 0,
            is_active_day: true,
            is_whitelisted: false,
        };
        assert!(rule_matches_url(&item("SITE", "youtube.com"), "https://www.youtube.com/watch?v=1"));
        assert!(rule_matches_url(&item("SITE_GROUP", r#"{"apps":[],"sites":["reddit.com"]}"#), "https://reddit.com/r/rust"));
        assert!(!rule_matches_url(&item("SITE", "youtube.com"), "https://google.com/search?q=x"));
        assert!(!rule_matches_url(&item("APP", "steam"), "https://store.steampowered.com"));
        assert_eq!(url_host("https://www.github.com/a?b"), "github.com");
        let (_, apps) = rule_members(&item("GROUP", r#"{"apps":[{"name":"Discord","exec":"discord"}],"sites":[]}"#));
        assert_eq!(apps, vec!["Discord".to_string()]);
    }

    #[test]
    fn shortcut_toggles_visibility() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = std::env::temp_dir().join(format!("chronos_pill_toggle_{}.db", std::process::id()));
        crate::db::init_db(db.to_str().unwrap()).unwrap();
        set_enabled(false).unwrap();
        assert!(toggle_visibility().unwrap(), "hidden -> shown");
        assert!(enabled());
        assert!(!toggle_visibility().unwrap(), "shown -> fully hidden, no eye");
        assert!(!enabled());
        assert!(toggle_visibility().unwrap());
        let _ = crate::db::set_config(EYE_KEY, "1");
        assert!(toggle_visibility().unwrap(), "eye -> shown");
        assert!(enabled() && cfg(EYE_KEY).as_deref() == Some("0"));
        let _ = std::fs::remove_file(db);
    }

    #[test]
    fn every_filter_key_round_trips() {
        let mut f = crate::db::FocusFilters::default();
        for (_, _, items) in FILTER_GROUPS {
            for (key, _) in items.iter() {
                set_filter_flag(&mut f, key, true);
                assert!(filter_flag(&f, key), "{key} on");
                set_filter_flag(&mut f, key, false);
                assert!(!filter_flag(&f, key), "{key} off");
            }
        }
    }

    #[test]
    fn panel_tabs_render_with_hits() {
        let Some(fonts) = load_fonts() else { return };
        let snap = sample_snapshot();
        let (filters, fview) = sample_filters();
        let pal = pill_theme::palette("minimalSlate", true);
        let mut expanded = HashSet::new();
        expanded.insert("g".to_string());
        let inputs = [Input { text: "sou".into(), suggestions: vec![("Souls-like".into(), "Souls-like".into())], selected: Some(0) }, Input::default()];
        for tab in [Tab::Tempo, Tab::Filtros] {
            let v = View {
                snap: &snap,
                fonts: &fonts,
                palette: &pal,
                alpha: 0.9,
                tab,
                scroll: 0.0,
                expanded: &expanded,
                filters: &filters,
                fview: &fview,
                slider_preview: None,
                inputs: &inputs,
                focus: Some(0),
                toast: None,
            };
            let mut empty: [u8; 0] = [];
            let mut m = Canvas { buf: &mut empty, w: 0, h: 0, k: 1.0, clip: (0.0, f32::MAX) };
            let (_, content_h) = draw_panel(&mut m, &v, PANEL_W, 0.0);
            assert!(content_h > 100.0);
            let h = (HEADER_H + TABS_H + content_h).min(PANEL_MAX_H);
            let (pw, ph) = ((PANEL_W * 2.0) as u32, (h * 2.0).ceil() as u32);
            let mut buf = vec![0u8; (pw * ph * 4) as usize];
            let mut c = Canvas { buf: &mut buf, w: pw, h: ph, k: 2.0, clip: (0.0, f32::MAX) };
            let (hits, _) = draw_panel(&mut c, &v, PANEL_W, h);
            let has = |f: &dyn Fn(&Action) -> bool| hits.iter().any(|h| f(&h.action));
            assert!(has(&|a| matches!(a, Action::OpenApp)) && has(&|a| matches!(a, Action::Disable)));
            match tab {
                Tab::Tempo => assert!(has(&|a| matches!(a, Action::ToggleGroup(_)))),
                Tab::Filtros => {
                    assert!(has(&|a| matches!(a, Action::ToggleGroupAll(1))));
                    assert!(has(&|a| matches!(a, Action::ToggleAutoHideFullscreen)));
                    assert!(has(&|a| matches!(a, Action::Slider(Slider::Alpha))));

                    // Launchers header sits at the bottom (below PANEL_MAX_H fold); scrolling reveals it.
                    let v_bot = View { scroll: (content_h - (h - HEADER_H - TABS_H)).max(0.0), ..v };
                    let mut buf_bot = vec![0u8; (pw * ph * 4) as usize];
                    let mut c_bot = Canvas { buf: &mut buf_bot, w: pw, h: ph, k: 2.0, clip: (0.0, f32::MAX) };
                    let (hits_bot, _) = draw_panel(&mut c_bot, &v_bot, PANEL_W, h);
                    assert!(hits_bot.iter().any(|h| matches!(h.action, Action::ToggleGroup(ref id) if id == "filter:LAUNCHERS")));

                    // Expanding YouTube and Launchers exposes individual toggles and fields.
                    let mut exp = expanded.clone();
                    exp.insert("filter:YOUTUBE".into());
                    exp.insert("filter:LAUNCHERS".into());
                    let v_open = View { expanded: &exp, ..v };
                    let mut m_buf: [u8; 0] = [];
                    let mut mc = Canvas { buf: &mut m_buf, w: 0, h: 0, k: 1.0, clip: (0.0, f32::MAX) };
                    let (_, open_h) = draw_panel(&mut mc, &v_open, PANEL_W, 0.0);
                    let mut buf_open = vec![0u8; (pw * ph * 4) as usize];
                    let mut c_open = Canvas { buf: &mut buf_open, w: pw, h: ph, k: 2.0, clip: (0.0, f32::MAX) };
                    let (hits_open, _) = draw_panel(&mut c_open, &v_open, PANEL_W, h);
                    assert!(hits_open.iter().any(|h| matches!(h.action, Action::ToggleFilter("ytBlockShorts"))));
                    assert!(hits_open.iter().any(|h| matches!(h.action, Action::ToggleFilter("ytBlockPlayables"))));

                    // The launcher fields sit below the fold: scrolled to the end they
                    // become clickable.
                    let scrolled = View { scroll: (open_h - (h - HEADER_H - TABS_H)).max(0.0), ..v_open };
                    let mut buf2 = vec![0u8; (pw * ph * 4) as usize];
                    let mut c2 = Canvas { buf: &mut buf2, w: pw, h: ph, k: 2.0, clip: (0.0, f32::MAX) };
                    let (hits2, _) = draw_panel(&mut c2, &scrolled, PANEL_W, h);
                    assert!(buf2.iter().any(|&b| b != 0), "scrolled panel must draw visible pixels");
                    assert!(hits2.iter().any(|h| matches!(h.action, Action::FocusInput(0))));
                    assert!(hits2.iter().any(|h| matches!(h.action, Action::PickSuggestion(0, 0))));
                    assert!(hits2.iter().any(|h| matches!(h.action, Action::RemoveChip(1, 0))));
                }
            }
        }
        for mode in [Mode::Compact, Mode::Eye] {
            let (lw, lh) = if mode == Mode::Eye { (EYE_D, EYE_D) } else { compact_size(&snap, &fonts) };
            let (w, h) = ((lw * 2.0) as u32, (lh * 2.0) as u32);
            let mut buf = vec![0u8; (w * h * 4) as usize];
            let mut c = Canvas { buf: &mut buf, w, h, k: 2.0, clip: (0.0, f32::MAX) };
            let small_hits = draw_small(&mut c, mode, &snap, &fonts, &pal, 0.9, lw, lh);
            assert!(!small_hits.is_empty());
            if mode == Mode::Compact {
                let open_hit = small_hits.iter().find(|x| x.action == Action::OpenPanel).unwrap();
                let hide_hit = small_hits.iter().find(|x| x.action == Action::Hide).unwrap();
                assert!(hide_hit.x >= open_hit.x + open_hit.w, "hide button must sit on the right");
            }
        }
    }

    #[test]
    fn tray_icon_png() {
        assert_eq!(tray_label(23 * 60 + 59), "23");
        assert_eq!(tray_label(2 * 3600 + 5), "2h");
        let Some(png) = render_tray_icon("23", 1) else { return };
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    }

    #[test]
    fn key_repeat_applies_and_stops_on_release() {
        let mut inputs = [Input::default(), Input::default()];
        let t0 = Instant::now();
        let mut repeat = Some(RepeatKey {
            raw_code: 30,
            action: RepeatAction::Text("a".into()),
            next_at: t0 + Duration::from_millis(400),
            interval: Duration::from_millis(40),
        });
        assert!(apply_input_edit(&mut inputs[0], &RepeatAction::Text("a".into())));
        assert_eq!(inputs[0].text, "a");

        // Before initial delay, nothing repeats.
        assert!(step_key_repeat(Some(0), &mut inputs, &mut repeat, t0 + Duration::from_millis(200)).is_none());
        assert_eq!(inputs[0].text, "a");

        // After delay, repeats once and schedules next_at.
        assert!(step_key_repeat(Some(0), &mut inputs, &mut repeat, t0 + Duration::from_millis(405)).is_some());
        assert_eq!(inputs[0].text, "aa");

        // BackSpace repeat deletes characters.
        let mut bs = Some(RepeatKey {
            raw_code: 14,
            action: RepeatAction::BackSpace,
            next_at: t0 + Duration::from_millis(450),
            interval: Duration::from_millis(40),
        });
        assert!(step_key_repeat(Some(0), &mut inputs, &mut bs, t0 + Duration::from_millis(455)).is_some());
        assert_eq!(inputs[0].text, "a");

        // Losing focus clears active key repeat.
        assert!(step_key_repeat(None, &mut inputs, &mut bs, t0 + Duration::from_millis(500)).is_none());
        assert!(bs.is_none());
    }

    #[test]
    fn group_master_toggle_turns_all_on_then_off() {
        let mut f = crate::db::FocusFilters::default();
        // YouTube (index 1) has some flags on (shorts/playables) and others off: first toggle turns all ON.
        assert!(toggle_group_all(&mut f, 1));
        assert!(f.yt_block_shorts && f.yt_block_playables && f.yt_educational_mode && f.yt_block_sidebar && f.yt_block_comments);
        // When all are ON, next toggle turns all OFF.
        assert!(!toggle_group_all(&mut f, 1));
        assert!(!f.yt_block_shorts && !f.yt_block_playables && !f.yt_educational_mode && !f.yt_block_sidebar && !f.yt_block_comments);
    }

    #[test]
    fn filtros_scroll_clamps_beyond_content_and_renders_valid_hits() {
        let Some(fonts) = load_fonts() else { return };
        let snap = sample_snapshot();
        let (filters, fview) = sample_filters();
        let pal = pill_theme::palette("minimalSlate", true);
        let mut expanded = HashSet::new();
        expanded.insert("filter:YOUTUBE".into());
        expanded.insert("filter:LAUNCHERS".into());
        let inputs = [
            Input { text: "sou".into(), suggestions: vec![("Souls-like".into(), "Souls-like".into())], selected: Some(0) },
            Input::default(),
        ];
        let base = View {
            snap: &snap,
            fonts: &fonts,
            palette: &pal,
            alpha: 0.9,
            tab: Tab::Filtros,
            scroll: 0.0,
            expanded: &expanded,
            filters: &filters,
            fview: &fview,
            slider_preview: None,
            inputs: &inputs,
            focus: Some(0),
            toast: None,
        };
        let mut empty: [u8; 0] = [];
        let mut measure = Canvas { buf: &mut empty, w: 0, h: 0, k: 1.0, clip: (0.0, f32::MAX) };
        let (_, content_h) = draw_panel(&mut measure, &base, PANEL_W, 0.0);
        let lh = panel_height(content_h, 1080, 1.0);
        assert!(content_h > lh - HEADER_H - TABS_H, "expanded Filtros must overflow viewport");

        let mut scroll = 0.0f32;
        let mut needs_update = false;
        while scroll <= content_h + 1500.0 {
            apply_scroll_event(&mut scroll, &mut needs_update, axis_scroll_delta(5, 0.0));
        }
        assert!(needs_update);

        let (clamped, max_scroll) = clamp_panel_scroll(scroll, content_h, lh);
        assert!(max_scroll > 0.0);
        assert!((0.0..=max_scroll).contains(&clamped));
        assert!((clamped - max_scroll).abs() < f32::EPSILON);

        let (pw, ph) = ((PANEL_W * 2.0) as u32, (lh * 2.0).ceil() as u32);
        let mut buf = vec![0u8; (pw * ph * 4) as usize];
        let mut canvas = Canvas { buf: &mut buf, w: pw, h: ph, k: 2.0, clip: (0.0, f32::MAX) };
        let scrolled = View { scroll: clamped, ..base };
        let (hits, _) = draw_panel(&mut canvas, &scrolled, PANEL_W, lh);

        assert!(buf.iter().any(|&b| b != 0), "RGBA buffer must contain rendered pixels");
        assert!(buf.chunks_exact(4).any(|px| px[3] != 0), "RGBA buffer must contain non-zero alpha");
        assert!(!hits.is_empty());
        let top = HEADER_H + TABS_H;
        for hit in &hits {
            assert!(hit.w > 0.0 && hit.h > 0.0, "hit {:?} must have positive size", hit.action);
            assert!(hit.x >= 0.0 && hit.x + hit.w <= PANEL_W + 0.5, "hit {:?} out of horizontal bounds", hit.action);
            assert!(hit.y + hit.h > 0.0 && hit.y < lh, "hit {:?} out of vertical bounds", hit.action);
        }
        let bottom_hit = hits
            .iter()
            .find(|h| matches!(h.action, Action::RemoveChip(1, 0)))
            .expect("bottom launcher chip hit must be visible when clamped to max_scroll");
        assert!(bottom_hit.y >= top && bottom_hit.y + bottom_hit.h <= lh);
        let cx = bottom_hit.x + bottom_hit.w * 0.5;
        let cy = bottom_hit.y + bottom_hit.h * 0.5;
        assert!(hits.iter().any(|h| cx >= h.x && cx < h.x + h.w && cy >= h.y && cy < h.y + h.h));

        // Scrolling past the top clamps back to 0.0.
        apply_scroll_event(&mut scroll, &mut needs_update, -(content_h * 4.0));
        assert_eq!(scroll, 0.0);
        assert_eq!(clamp_panel_scroll(scroll, content_h, lh).0, 0.0);
    }

    #[test]
    fn scroll_events_while_frame_pending_preserve_needs_update() {
        let t0 = Instant::now();
        let mut frame_pending = Some(t0);
        let mut needs_update = false;
        let mut scroll = 0.0f32;

        for (dt_ms, delta) in [(10, axis_scroll_delta(1, 0.0)), (35, axis_scroll_delta(0, 25.0)), (70, axis_scroll_delta(2, 0.0))] {
            apply_scroll_event(&mut scroll, &mut needs_update, delta);
            assert!(needs_update, "scroll event must set needs_update");
            assert!(
                !take_pending_update(&mut needs_update, frame_pending, t0 + Duration::from_millis(dt_ms)),
                "must defer redraw while frame_pending is active"
            );
            assert!(needs_update, "deferred flush must not drop needs_update");
        }
        assert_eq!(scroll, 145.0);

        // Next frame callback clears frame_pending and consumes needs_update without losing accumulated scroll.
        frame_pending = None;
        assert!(take_pending_update(&mut needs_update, frame_pending, t0 + Duration::from_millis(75)));
        assert!(!needs_update);
        assert_eq!(scroll, 145.0);

        // Stuck frame callback fallback (>= 100 ms) also flushes pending scroll updates.
        frame_pending = Some(t0);
        apply_scroll_event(&mut scroll, &mut needs_update, axis_scroll_delta(1, 0.0));
        assert!(take_pending_update(&mut needs_update, frame_pending, t0 + Duration::from_millis(100)));
        assert!(!needs_update);
        assert_eq!(scroll, 185.0);
    }

    #[test]
    fn panel_renders_in_all_styles() {
        let Some(fonts) = load_fonts() else { return };
        let snap = sample_snapshot();
        let (filters, fview) = sample_filters();
        let mut expanded = HashSet::new();
        expanded.insert("g".to_string());
        expanded.insert("filter:LAUNCHERS".to_string());
        let inputs = [
            Input { text: "sou".into(), suggestions: vec![("Souls-like".into(), "Souls-like".into())], selected: Some(0) },
            Input::default(),
        ];

        for &style in pill_theme::STYLES {
            for dark in [false, true] {
                let pal = pill_theme::palette(style, dark);
                for tab in [Tab::Tempo, Tab::Filtros] {
                    let v = View {
                        snap: &snap,
                        fonts: &fonts,
                        palette: &pal,
                        alpha: 0.94,
                        tab,
                        scroll: 0.0,
                        expanded: &expanded,
                        filters: &filters,
                        fview: &fview,
                        slider_preview: None,
                        inputs: &inputs,
                        focus: Some(0),
                        toast: Some(&("Filtro ativado".to_string(), true)),
                    };
                    let mut empty: [u8; 0] = [];
                    let mut m = Canvas { buf: &mut empty, w: 0, h: 0, k: 1.0, clip: (0.0, f32::MAX) };
                    let (_, content_h) = draw_panel(&mut m, &v, PANEL_W, 0.0);
                    let lh = (HEADER_H + TABS_H + content_h).min(PANEL_MAX_H);
                    let (pw, ph) = ((PANEL_W * 2.0) as u32, (lh * 2.0).ceil() as u32);
                    let mut buf = vec![0u8; (pw * ph * 4) as usize];
                    let mut c = Canvas { buf: &mut buf, w: pw, h: ph, k: 2.0, clip: (0.0, f32::MAX) };
                    let (hits, _) = draw_panel(&mut c, &v, PANEL_W, lh);
                    assert!(buf.iter().any(|&b| b != 0), "{style} dark={dark} {tab:?}: empty pixel buffer");
                    assert!(!hits.is_empty(), "{style} dark={dark} {tab:?}: empty hits");
                }
                for mode in [Mode::Compact, Mode::Eye] {
                    let (lw, lh) = if mode == Mode::Eye { (EYE_D, EYE_D) } else { compact_size(&snap, &fonts) };
                    let (w, h) = ((lw * 2.0) as u32, (lh * 2.0).ceil() as u32);
                    let mut buf = vec![0u8; (w * h * 4) as usize];
                    let mut c = Canvas { buf: &mut buf, w, h, k: 2.0, clip: (0.0, f32::MAX) };
                    let small_hits = draw_small(&mut c, mode, &snap, &fonts, &pal, 0.94, lw, lh);
                    assert!(buf.iter().any(|&b| b != 0), "{style} dark={dark} {mode:?}: empty pixel buffer");
                    assert!(!small_hits.is_empty(), "{style} dark={dark} {mode:?}: empty hits");
                }
            }
        }
    }

    #[test]
    fn palette_change_marks_needs_update() {
        let _lock = crate::tests::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let db = std::env::temp_dir().join(format!(
            "chronos_pill_palette_update_{}.db",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        crate::db::init_db(db.to_str().unwrap()).unwrap();
        assert!(crate::db::set_ui_style("minimalSlate"));
        assert!(crate::db::set_theme_mode("dark"));

        let mut palette = pill_theme::current();
        assert_eq!(palette, pill_theme::palette("minimalSlate", true));
        let mut needs_update = false;

        assert!(!refresh_palette(&mut palette, &mut needs_update));
        assert!(!needs_update);

        assert!(crate::db::set_ui_style("brutalist"));
        assert!(refresh_palette(&mut palette, &mut needs_update));
        assert_eq!(palette, pill_theme::palette("brutalist", true));
        assert!(needs_update);

        needs_update = false;
        assert!(crate::db::set_theme_mode("light"));
        assert!(refresh_palette(&mut palette, &mut needs_update));
        assert_eq!(palette, pill_theme::palette("brutalist", false));
        assert!(needs_update);

        let _ = std::fs::remove_file(db);
    }

    pub(super) struct EnvVarGuard {
        key: &'static str,
        prev: Option<std::ffi::OsString>,
    }

    impl EnvVarGuard {
        pub(super) fn set(key: &'static str, val: impl AsRef<std::ffi::OsStr>) -> Self {
            let prev = std::env::var_os(key);
            std::env::set_var(key, val);
            Self { key, prev }
        }

        fn remove(key: &'static str) -> Self {
            let prev = std::env::var_os(key);
            std::env::remove_var(key);
            Self { key, prev }
        }
    }

    impl Drop for EnvVarGuard {
        fn drop(&mut self) {
            match &self.prev {
                Some(v) => std::env::set_var(self.key, v),
                None => std::env::remove_var(self.key),
            }
        }
    }

    /// Resolves `assets/fonts` across native builds, relocated test binaries (`rust/testbin`),
    /// and cross-compiled Windows binaries where `CARGO_MANIFEST_DIR` is a Linux path.
    fn test_fonts_dir() -> std::path::PathBuf {
        let mut roots = vec![std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))];
        if let Ok(cwd) = std::env::current_dir() {
            roots.push(cwd);
        }
        if let Ok(exe) = std::env::current_exe() {
            roots.push(exe);
        }
        for root in roots {
            for ancestor in root.ancestors() {
                let candidate = ancestor.join("assets/fonts");
                if candidate.join("Inter/Inter-400.ttf").is_file() {
                    return candidate;
                }
            }
        }
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/fonts")
    }

    #[test]
    fn style_font_file_finds_inter_and_returns_none_for_missing() {
        let _lock = crate::tests::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let repo_fonts = test_fonts_dir();
        let _env = EnvVarGuard::set("CHRONOS_FONTS_DIR", &repo_fonts);

        let inter = style_font_file("Inter", 400).expect("Inter-400.ttf must load via CHRONOS_FONTS_DIR");
        assert!(parse_ttf(inter).is_some(), "Inter-400.ttf must parse");

        // All 7 style body fonts have 400 & 700 weights in assets/fonts.
        for &style in pill_theme::STYLES {
            let family = pill_theme::palette(style, true).font_body;
            assert!(
                load_fonts_for(family).is_some(),
                "style {style} font_body={family} must load"
            );
        }

        assert!(style_font_file("NonExistentFamilyXYZ", 400).is_none());
        assert!(style_font_file("../Inter", 400).is_none());
    }

    #[test]
    fn style_font_file_reads_app_bundle_dir_from_db() {
        let _lock = crate::tests::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _env = EnvVarGuard::remove("CHRONOS_FONTS_DIR");

        let uniq = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let db = std::env::temp_dir().join(format!("chronos_pill_bundle_dir_{uniq}.db"));
        let bundle_dir = std::env::temp_dir().join(format!("chronos_pill_bundle_{uniq}"));
        let family_dir = bundle_dir.join("data/flutter_assets/assets/fonts/BundleOnlyFont");
        std::fs::create_dir_all(&family_dir).unwrap();

        let sample_ttf = test_fonts_dir().join("Inter/Inter-400.ttf");
        let expected_bytes = std::fs::read(&sample_ttf).unwrap();
        std::fs::write(family_dir.join("BundleOnlyFont-400.ttf"), &expected_bytes).unwrap();

        crate::db::init_db(db.to_str().unwrap()).unwrap();
        crate::db::set_config(APP_BUNDLE_DIR_KEY, bundle_dir.to_str().unwrap()).unwrap();

        let loaded = style_font_file("BundleOnlyFont", 400)
            .expect("must find font inside db app_bundle_dir/data/flutter_assets/assets/fonts");
        assert_eq!(loaded, expected_bytes);

        let _ = crate::db::set_config(APP_BUNDLE_DIR_KEY, "");
        let _ = std::fs::remove_dir_all(&bundle_dir);
        let _ = std::fs::remove_file(&db);
    }

    #[test]
    fn font_cache_reloads_on_family_change_and_keeps_current_on_missing() {
        let _lock = crate::tests::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let repo_fonts = test_fonts_dir();
        let _env = EnvVarGuard::set("CHRONOS_FONTS_DIR", &repo_fonts);

        let db = std::env::temp_dir().join(format!(
            "chronos_pill_font_cache_{}.db",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        crate::db::init_db(db.to_str().unwrap()).unwrap();
        assert!(crate::db::set_ui_style("minimalSlate"));
        assert!(crate::db::set_theme_mode("dark"));

        let mut palette = pill_theme::current();
        let (mut cache, mut fonts) = FontCache::init(palette.font_body).expect("Inter fonts");
        let inter_ptr = std::rc::Rc::clone(&fonts);
        let mut needs_update = false;

        // Same style/family: no reload, no redraw.
        assert!(!refresh_theme(&mut palette, &mut cache, &mut fonts, &mut needs_update));
        assert!(!needs_update);
        assert!(std::rc::Rc::ptr_eq(&fonts, &inter_ptr));

        // Switch to iosClean (Manrope): reloads fonts and marks needs_update.
        assert!(crate::db::set_ui_style("iosClean"));
        assert!(refresh_theme(&mut palette, &mut cache, &mut fonts, &mut needs_update));
        assert_eq!(palette.font_body, "Manrope");
        assert!(needs_update);
        assert!(!std::rc::Rc::ptr_eq(&fonts, &inter_ptr));

        // Switch back to minimalSlate (Inter): served from per-family cache.
        needs_update = false;
        assert!(crate::db::set_ui_style("minimalSlate"));
        assert!(refresh_theme(&mut palette, &mut cache, &mut fonts, &mut needs_update));
        assert_eq!(palette.font_body, "Inter");
        assert!(needs_update);
        assert!(std::rc::Rc::ptr_eq(&fonts, &inter_ptr));

        // Missing family: keeps current font without panicking.
        needs_update = false;
        assert!(!cache.switch_to("NonExistentFamilyXYZ", &mut fonts, &mut needs_update));
        assert!(!needs_update);
        assert!(std::rc::Rc::ptr_eq(&fonts, &inter_ptr));

        let _ = std::fs::remove_file(db);
    }

    #[derive(Default)]
    struct FakeDetectionEnv {
        running_procs: Vec<String>,
        running_steam_appids: Vec<i64>,
        media: Option<(String, String)>,
        whitelisted_urls: Vec<String>,
        yt_exempt: bool,
    }

    impl DetectionEnv for FakeDetectionEnv {
        fn is_process_running(&mut self, exec: &str) -> bool {
            let e = exec.to_lowercase();
            self.running_procs.iter().any(|p| p.to_lowercase() == e)
        }
        fn is_steam_appid_running(&mut self, app_id: i64) -> bool {
            self.running_steam_appids.contains(&app_id)
        }
        fn is_media_playing_for_patterns(&self, patterns: &[String]) -> (bool, Option<String>) {
            let Some((pat, title)) = &self.media else {
                return (false, None);
            };
            let pl = pat.to_lowercase();
            if patterns.iter().any(|p| {
                let low = p.to_lowercase();
                low == pl || pl.contains(&low) || low.contains(&pl)
            }) {
                (true, Some(title.clone()))
            } else {
                (false, None)
            }
        }
        fn is_url_whitelisted(&self, url: &str, _title: &str) -> bool {
            let u = url.to_lowercase();
            self.whitelisted_urls.iter().any(|w| u.contains(&w.to_lowercase()))
        }
        fn is_yt_exempt(&self, yt_related: bool, _browser_focused: bool, _from_focused_browser: bool) -> bool {
            yt_related && self.yt_exempt
        }
    }

    fn rule_status(id: &str, name: &str, target_type: &str, pattern: &str, rem: i64, blocked: bool) -> crate::engine::SiteStatusItem {
        crate::engine::SiteStatusItem {
            entity_id: id.into(),
            display_name: name.into(),
            target_type: target_type.into(),
            pattern: pattern.into(),
            daily_quota_seconds: 1800,
            consumed_seconds: (1800 - rem).max(0),
            remaining_seconds: rem,
            is_blocked: blocked,
            emergency_tokens_remaining: 2,
            is_weekend: false,
            weekend_quota_seconds: None,
            breath_seconds: 0,
            is_active_day: true,
            is_whitelisted: false,
        }
    }

    #[test]
    fn snapshot_detects_app_site_group_idle_and_fast_window_switch() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = std::env::temp_dir().join("chronos_pill_snapshot_lang_test.db");
        let _ = std::fs::remove_file(&db);
        crate::db::init_db(db.to_str().unwrap()).unwrap();
        crate::db::set_primary_language("pt-BR").unwrap();
        let status = vec![
            rule_status("discord", "Discord", "APP", "discord", 600, false),
            rule_status("youtube", "YouTube", "SITE", "youtube.com", 900, false),
            rule_status(
                "social",
                "Redes",
                "GROUP",
                r#"{"apps":[{"name":"Telegram","exec":"telegram-desktop"}],"sites":["instagram.com"]}"#,
                300,
                false,
            ),
            rule_status("cs2", "CS2", "APP", "steam://rungameid/730", 1200, false),
        ];
        let schedules = std::collections::HashMap::new();

        // 1. Focused native app (Discord) -> shows Discord + activity label, no browser host.
        let discord_win = crate::detector::ActiveWindowDetails {
            class: "discord".into(),
            initial_class: "discord".into(),
            title: "general - Discord".into(),
            pid: 100,
            is_browser: false,
        };
        let empty_ctx = (String::new(), String::new());
        let mut env = FakeDetectionEnv::default();
        let snap_app = snapshot_with(
            &SnapshotCtx {
                status: &status,
                schedules: &schedules,
                wl_groups: &[],
                active: &discord_win,
                browser_ctx: &empty_ctx,
                all_windows: &[],
                cur_h: 12,
                cur_m: 0,
                dow: 1,
            },
            &mut env,
        );
        assert_eq!(compact_text(&snap_app.hero), "Discord · 10:00");
        match &snap_app.hero {
            Hero::Rule { name, counting, host, activity, .. } => {
                assert_eq!(name, "Discord");
                assert!(*counting);
                assert!(host.is_none());
                assert_eq!(activity.as_deref(), Some("App 'Discord' em foco"));
            }
            other => panic!("expected Rule hero for Discord, got {other:?}"),
        }

        // 2. Steam game in focus via steam_app_730 class -> shows CS2 game activity.
        let cs2_win = crate::detector::ActiveWindowDetails {
            class: "steam_app_730".into(),
            initial_class: "steam_app_730".into(),
            title: "Counter-Strike 2".into(),
            pid: 101,
            is_browser: false,
        };
        let snap_game = snapshot_with(
            &SnapshotCtx {
                status: &status,
                schedules: &schedules,
                wl_groups: &[],
                active: &cs2_win,
                browser_ctx: &empty_ctx,
                all_windows: &[],
                cur_h: 12,
                cur_m: 0,
                dow: 1,
            },
            &mut env,
        );
        assert_eq!(compact_text(&snap_game.hero), "CS2 · 20:00");
        match &snap_game.hero {
            Hero::Rule { activity, .. } => assert_eq!(activity.as_deref(), Some("Jogo 'CS2' em foco")),
            other => panic!("expected Rule hero for CS2, got {other:?}"),
        }

        // 3. Browser focused on a rule site (youtube.com) even if Discord is running in background.
        let chrome_yt = crate::detector::ActiveWindowDetails {
            class: "google-chrome".into(),
            initial_class: "google-chrome".into(),
            title: "Rust Conf - YouTube - Google Chrome".into(),
            pid: 200,
            is_browser: true,
        };
        let yt_ctx = ("https://www.youtube.com/watch?v=abc".into(), "rust conf - youtube".into());
        let mut env_bg = FakeDetectionEnv { running_procs: vec!["discord".into()], ..Default::default() };
        let snap_site = snapshot_with(
            &SnapshotCtx {
                status: &status,
                schedules: &schedules,
                wl_groups: &[],
                active: &chrome_yt,
                browser_ctx: &yt_ctx,
                all_windows: &[],
                cur_h: 12,
                cur_m: 0,
                dow: 1,
            },
            &mut env_bg,
        );
        assert_eq!(compact_text(&snap_site.hero), "YouTube · 15:00");
        match &snap_site.hero {
            Hero::Rule { host, counting, activity, .. } => {
                assert_eq!(host.as_deref(), Some("youtube.com"));
                assert!(*counting);
                assert_eq!(activity.as_deref(), Some("'YouTube' ativo via 'youtube.com'"));
            }
            other => panic!("expected Rule hero for YouTube, got {other:?}"),
        }

        // 4. Group with background app (Telegram) + focused site (instagram.com): focused site wins.
        let chrome_ig = crate::detector::ActiveWindowDetails {
            class: "google-chrome".into(),
            initial_class: "google-chrome".into(),
            title: "Instagram - Google Chrome".into(),
            pid: 200,
            is_browser: true,
        };
        let ig_ctx = ("https://www.instagram.com/".into(), "instagram".into());
        let mut env_group = FakeDetectionEnv { running_procs: vec!["telegram-desktop".into()], ..Default::default() };
        let snap_group = snapshot_with(
            &SnapshotCtx {
                status: &status,
                schedules: &schedules,
                wl_groups: &[],
                active: &chrome_ig,
                browser_ctx: &ig_ctx,
                all_windows: &[],
                cur_h: 12,
                cur_m: 0,
                dow: 1,
            },
            &mut env_group,
        );
        assert_eq!(compact_text(&snap_group.hero), "Redes · 05:00");
        match &snap_group.hero {
            Hero::Rule { host, activity, .. } => {
                assert_eq!(host.as_deref(), Some("instagram.com"));
                assert_eq!(activity.as_deref(), Some("Sessão 'Redes' ativa via web/palavra 'instagram.com'"));
            }
            other => panic!("expected Rule hero for Redes group, got {other:?}"),
        }

        // 5. Unmonitored non-browser window with nothing running -> Hero::Idle ("Chronos").
        let term_win = crate::detector::ActiveWindowDetails {
            class: "kitty".into(),
            initial_class: "kitty".into(),
            title: "bash".into(),
            pid: 300,
            is_browser: false,
        };
        let snap_idle = snapshot_with(
            &SnapshotCtx {
                status: &status,
                schedules: &schedules,
                wl_groups: &[],
                active: &term_win,
                browser_ctx: &empty_ctx,
                all_windows: &[],
                cur_h: 12,
                cur_m: 0,
                dow: 1,
            },
            &mut env,
        );
        assert_eq!(snap_idle.hero, Hero::Idle);
        assert_eq!(compact_text(&snap_idle.hero), "Chronos");

        // 6. Quick tab / window switch: stale / mismatched active_tab.json is rejected by reconcile_browser_tab.
        let now_ms = 1_700_000_000_000i64;
        let tab_yt = serde_json::json!({
            "url": "https://www.youtube.com/watch?v=123",
            "title": "Funny Cat Video",
            "source": "extension",
            "timestamp_ms": now_ms - 400,
        });
        // Matching Chrome window -> accepted.
        assert_eq!(
            reconcile_browser_tab(
                &crate::detector::ActiveWindowDetails {
                    class: "google-chrome".into(),
                    title: "Funny Cat Video - YouTube - Google Chrome".into(),
                    is_browser: true,
                    ..Default::default()
                },
                Some(&tab_yt),
                now_ms
            ),
            Some(("https://www.youtube.com/watch?v=123".into(), "funny cat video".into()))
        );
        // Fast switch to Google Docs tab before extension updates JSON -> rejected!
        let docs_win = crate::detector::ActiveWindowDetails {
            class: "google-chrome".into(),
            title: "Project Plan - Google Docs - Google Chrome".into(),
            is_browser: true,
            ..Default::default()
        };
        assert_eq!(reconcile_browser_tab(&docs_win, Some(&tab_yt), now_ms), None);
        let reconciled_empty = reconcile_browser_tab(&docs_win, Some(&tab_yt), now_ms).unwrap_or_default();
        let snap_switched = snapshot_with(
            &SnapshotCtx {
                status: &status,
                schedules: &schedules,
                wl_groups: &[],
                active: &docs_win,
                browser_ctx: &reconciled_empty,
                all_windows: &[],
                cur_h: 12,
                cur_m: 0,
                dow: 1,
            },
            &mut env,
        );
        assert_eq!(snap_switched.hero, Hero::FreeBrowsing { host: String::new() });
        assert_eq!(compact_text(&snap_switched.hero), "Navegação livre");

        // Fast switch to empty/new Chrome window ("Google Chrome") -> also rejected!
        let blank_chrome = crate::detector::ActiveWindowDetails {
            class: "google-chrome".into(),
            title: "Google Chrome".into(),
            is_browser: true,
            ..Default::default()
        };
        assert_eq!(reconcile_browser_tab(&blank_chrome, Some(&tab_yt), now_ms), None);

        // Stale timestamp (> ACTIVE_TAB_FRESH_MS) -> rejected even with matching title.
        assert_eq!(
            reconcile_browser_tab(
                &chrome_yt,
                Some(&tab_yt),
                now_ms + crate::youtube::ACTIVE_TAB_FRESH_MS + 100
            ),
            None
        );

        // Fast switch away from browser to non-browser window -> Idle (not YouTube).
        assert_eq!(reconcile_browser_tab(&term_win, Some(&tab_yt), now_ms), None);
    }

    #[test]
    fn new_filter_items_render_in_all_styles() {
        let Some(fonts) = load_fonts() else { return };
        let snap = sample_snapshot();
        let filters = crate::db::FocusFilters {
            yt_show_only_enabled: true,
            yt_show_only_types: vec!["educacional".into(), "tutoriais".into()],
            rd_block_nsfw: true,
            tw_block_sensitive: true,
            launcher_filter_enabled: true,
            ..Default::default()
        };
        let fview = FilterView {
            anti_cheat: true,
            adult: crate::adult::AdultFilterSettings {
                enabled: true,
                screen_ai: true,
                screen_mode: "cover".into(),
                screen_sensitivity: "strict".into(),
                ..Default::default()
            },
            tamper_reaction: "restore_penalty".into(),
            autohide: true,
            ..Default::default()
        };
        let mut expanded = HashSet::new();
        expanded.insert("filter:APPEARANCE".into());
        expanded.insert("filter:YOUTUBE".into());
        expanded.insert("filter:ADULT".into());
        expanded.insert("filter:PROTECTION".into());
        let inputs = [Input::default(), Input::default()];

        for &style in pill_theme::STYLES {
            for dark in [false, true] {
                let pal = pill_theme::palette(style, dark);
                let v = View {
                    snap: &snap,
                    fonts: &fonts,
                    palette: &pal,
                    alpha: 0.94,
                    tab: Tab::Filtros,
                    scroll: 0.0,
                    expanded: &expanded,
                    filters: &filters,
                    fview: &fview,
                    slider_preview: None,
                    inputs: &inputs,
                    focus: None,
                    toast: None,
                };
                let mut empty: [u8; 0] = [];
                let mut m = Canvas { buf: &mut empty, w: 0, h: 0, k: 1.0, clip: (0.0, f32::MAX) };
                let (_, content_h) = draw_panel(&mut m, &v, PANEL_W, 0.0);
                let full_h = HEADER_H + TABS_H + content_h + 16.0;
                let (pw, ph) = ((PANEL_W * 2.0) as u32, (full_h * 2.0).ceil() as u32);
                let mut buf = vec![0u8; (pw * ph * 4) as usize];
                let mut c = Canvas { buf: &mut buf, w: pw, h: ph, k: 2.0, clip: (0.0, f32::MAX) };
                let (hits, _) = draw_panel(&mut c, &v, PANEL_W, full_h);
                assert!(buf.iter().any(|&b| b != 0), "{style} dark={dark}: empty pixels");
                for hit in &hits {
                    assert!(hit.x >= 0.0 && hit.x + hit.w <= PANEL_W + 0.5, "{style} dark={dark}: hit {:?} out of x bounds", hit.action);
                    assert!(hit.w > 0.0 && hit.h > 0.0);
                }
                let has = |pred: &dyn Fn(&Action) -> bool| hits.iter().any(|h| pred(&h.action));
                assert!(has(&|a| matches!(a, Action::ToggleAutohide)), "{style}: missing ToggleAutohide");
                assert!(has(&|a| matches!(a, Action::ToggleAutoHideFullscreen)), "{style}: missing ToggleAutoHideFullscreen");
                assert!(has(&|a| matches!(a, Action::SetThemeMode("dark"))), "{style}: missing SetThemeMode");
                assert!(has(&|a| matches!(a, Action::SetUiStyle("aurora"))), "{style}: missing SetUiStyle");
                assert!(has(&|a| matches!(a, Action::SetLanguage("en-US"))), "{style}: missing SetLanguage");
                assert!(has(&|a| matches!(a, Action::ToggleFilter("ytShowOnlyEnabled"))), "{style}: missing ytShowOnlyEnabled");
                assert!(has(&|a| matches!(a, Action::ToggleYtType("educacional"))), "{style}: missing ToggleYtType");
                assert!(has(&|a| matches!(a, Action::ToggleAdult("enabled"))), "{style}: missing Adult enabled");
                assert!(has(&|a| matches!(a, Action::ToggleAdult("safe_search"))), "{style}: missing Adult safe_search");
                assert!(has(&|a| matches!(a, Action::ToggleAdult("screen_ai"))), "{style}: missing Adult screen_ai");
                assert!(has(&|a| matches!(a, Action::SetAdultScreenMode("censor"))), "{style}: missing SetAdultScreenMode");
                assert!(has(&|a| matches!(a, Action::SetAdultScreenSensitivity("explicit"))), "{style}: missing SetAdultScreenSensitivity(explicit)");
                assert!(has(&|a| matches!(a, Action::SetAdultScreenSensitivity("balanced"))), "{style}: missing SetAdultScreenSensitivity(balanced)");
                assert!(has(&|a| matches!(a, Action::SetAdultScreenSensitivity("strict"))), "{style}: missing SetAdultScreenSensitivity(strict)");
                assert!(has(&|a| matches!(a, Action::SetTamperReaction("restore_penalty"))), "{style}: missing SetTamperReaction");
                assert!(has(&|a| matches!(a, Action::ToggleExtAutoUpdate)), "{style}: missing ToggleExtAutoUpdate");
            }
        }
    }

    #[test]
    fn new_hud_settings_persist_and_enforce_anti_bypass() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = std::env::temp_dir().join(format!(
            "chronos_pill_new_opts_{}.db",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        crate::db::init_db(db.to_str().unwrap()).unwrap();

        // 1. Simple HUD settings round-trip through FilterView.
        set_autohide(true).unwrap();
        save_theme_mode("light").unwrap();
        save_ui_style("aurora").unwrap();
        save_primary_language("en-US").unwrap();
        crate::local_api::set_extension_auto_update(false);

        let fv = filter_view(&crate::db::get_focus_filters());
        assert!(fv.autohide);
        assert_eq!(fv.theme_mode, "light");
        assert_eq!(fv.ui_style, "aurora");
        assert_eq!(fv.primary_language, "en-US");
        assert!(!fv.ext_auto_update);

        // 2. YouTube "Show only" requires at least one type before enabling.
        let cur = crate::db::get_focus_filters();
        assert!(toggle_filter_checked(&cur, "ytShowOnlyEnabled").is_err());
        assert!(toggle_yt_show_only_type_checked(&crate::db::get_focus_filters(), "educacional").is_ok());
        assert!(toggle_yt_show_only_type_checked(&crate::db::get_focus_filters(), "musica").is_ok());
        assert!(toggle_filter_checked(&crate::db::get_focus_filters(), "ytShowOnlyEnabled").is_ok());

        // Enable Adult filter + Reddit/X +18 + Tamper penalty before locking Anti-Burla.
        let mut ad = crate::adult::settings();
        ad.enabled = true;
        ad.screen_ai = true;
        ad.screen_mode = "cover".into();
        save_adult_checked(ad).unwrap();
        assert!(toggle_filter_checked(&crate::db::get_focus_filters(), "rdBlockNsfw").is_ok());
        assert!(toggle_filter_checked(&crate::db::get_focus_filters(), "twBlockSensitive").is_ok());
        save_tamper_reaction_checked("restore_penalty").unwrap();

        // 3. Activate Anti-Burla: loosening any protected option must be refused!
        crate::engine::enable_anti_cheat("CHALLENGE", None).unwrap();
        assert!(filter_view(&crate::db::get_focus_filters()).anti_cheat);

        // YouTube "Show only": cannot disable, cannot add a new type ("podcasts"), CAN tighten by removing "musica".
        assert!(toggle_filter_checked(&crate::db::get_focus_filters(), "ytShowOnlyEnabled").is_err());
        assert!(toggle_yt_show_only_type_checked(&crate::db::get_focus_filters(), "podcasts").is_err());
        assert!(toggle_yt_show_only_type_checked(&crate::db::get_focus_filters(), "musica").is_ok());

        // Reddit / X +18 cannot be turned off under Anti-Burla.
        assert!(toggle_filter_checked(&crate::db::get_focus_filters(), "rdBlockNsfw").is_err());
        assert!(toggle_filter_checked(&crate::db::get_focus_filters(), "twBlockSensitive").is_err());

        // Adult filter: cannot disable or switch screen_mode from "cover" to "censor".
        let mut try_off = crate::adult::settings();
        toggle_adult_field(&mut try_off, "enabled");
        assert!(save_adult_checked(try_off).is_err());
        let mut try_log_off = crate::adult::settings();
        try_log_off.log_attempts = true;
        save_adult_checked(try_log_off).unwrap(); // tightening allowed
        let mut try_log_back_off = crate::adult::settings();
        try_log_back_off.log_attempts = false;
        assert!(save_adult_checked(try_log_back_off).is_err());
        assert!(save_adult_screen_mode_checked("censor").is_err());

        // Screen sensitivity: lowering (balanced -> explicit, strict -> balanced/explicit) is blocked; raising (balanced -> strict) is allowed.
        assert!(save_adult_screen_sensitivity_checked("explicit").is_err());
        assert!(save_adult_screen_sensitivity_checked("strict").is_ok());
        assert_eq!(crate::adult::settings().screen_sensitivity, "strict");
        assert!(save_adult_screen_sensitivity_checked("balanced").is_err());
        assert!(save_adult_screen_sensitivity_checked("explicit").is_err());

        // Tamper reaction: cannot revert from "restore_penalty" to "restore" under Anti-Burla.
        assert!(save_tamper_reaction_checked("restore").is_err());

        // Deactivate Anti-Burla (debug): loosening works again unless parental mode forces adult filter.
        crate::engine::debug_disable_anti_cheat().unwrap();
        assert!(save_tamper_reaction_checked("restore").is_ok());
        assert!(save_adult_screen_mode_checked("censor").is_ok());
        assert!(save_adult_screen_sensitivity_checked("explicit").is_ok());
        assert_eq!(crate::adult::settings().screen_sensitivity, "explicit");

        // Parental mode locks adult filter ON even without Anti-Burla.
        crate::db::set_config("app_mode", "PARENTAL").unwrap();
        assert!(filter_view(&crate::db::get_focus_filters()).adult_parental_forced);
        let mut ad_off = crate::adult::settings();
        ad_off.enabled = false;
        assert!(save_adult_checked(ad_off).is_err());

        let _ = std::fs::remove_file(db);
    }

    #[test]
    fn should_auto_hide_decision_and_toggle_persistence() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        assert!(should_auto_hide(true, true, true));
        assert!(!should_auto_hide(false, true, true));
        assert!(!should_auto_hide(true, false, true));
        assert!(!should_auto_hide(true, true, false));
        assert!(!should_auto_hide(false, false, true));
        assert!(!should_auto_hide(false, false, false));

        let db = std::env::temp_dir().join(format!(
            "chronos_pill_fs_autohide_{}.db",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        crate::db::init_db(db.to_str().unwrap()).unwrap();

        // Default ON when key is absent.
        assert!(auto_hide_fullscreen());
        assert!(read_settings().auto_hide_fullscreen);
        assert!(filter_view(&crate::db::get_focus_filters()).auto_hide_fullscreen);

        // Toggle OFF persists.
        set_auto_hide_fullscreen(false).unwrap();
        assert!(!auto_hide_fullscreen());
        assert!(!read_settings().auto_hide_fullscreen);
        assert!(!filter_view(&crate::db::get_focus_filters()).auto_hide_fullscreen);
        assert_eq!(crate::db::get_config(AUTO_HIDE_FULLSCREEN_KEY).as_deref(), Some("0"));

        // Toggle ON persists.
        set_auto_hide_fullscreen(true).unwrap();
        assert!(auto_hide_fullscreen());
        assert!(read_settings().auto_hide_fullscreen);
        assert!(filter_view(&crate::db::get_focus_filters()).auto_hide_fullscreen);
        assert_eq!(crate::db::get_config(AUTO_HIDE_FULLSCREEN_KEY).as_deref(), Some("1"));

        // Pill::visible_mode hides when auto_hidden_fullscreen is active and returns when cleared or disabled.
        if let Ok(mut pill) = Pill::new(Some(sample_snapshot), None) {
            pill.snap = sample_snapshot();
            assert_eq!(pill.visible_mode(), Some(Mode::Compact));
            pill.auto_hidden_fullscreen = true;
            assert_eq!(pill.visible_mode(), None);
            // Turning toggle off brings pill back immediately.
            pill.settings.auto_hide_fullscreen = false;
            assert_eq!(pill.visible_mode(), Some(Mode::Compact));
            // Turning toggle back on while still fullscreen+sharing hides it again.
            pill.settings.auto_hide_fullscreen = true;
            assert_eq!(pill.visible_mode(), None);
            // Exiting fullscreen/sharing brings pill back.
            pill.auto_hidden_fullscreen = false;
            assert_eq!(pill.visible_mode(), Some(Mode::Compact));
        }

        let _ = std::fs::remove_file(db);
    }

    #[test]
    fn should_hide_for_app_decision_and_toggle_persistence() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        // Off -> never hides, even with valid heartbeat.
        assert!(!should_hide_for_app(false, Some(now + APP_VISIBLE_TTL), now));
        assert!(!should_hide_for_app(false, None, now));
        // On + valid heartbeat -> hides.
        assert!(should_hide_for_app(true, Some(now + APP_VISIBLE_TTL), now));
        assert!(should_hide_for_app(true, Some(now + Duration::from_secs(1)), now));
        // On + expired heartbeat -> shows.
        assert!(!should_hide_for_app(true, Some(now), now));
        assert!(!should_hide_for_app(true, Some(now + Duration::from_secs(5)), now + Duration::from_secs(15)));
        // On + cleared (visible:false) -> shows.
        assert!(!should_hide_for_app(true, None, now));

        let db = std::env::temp_dir().join(format!(
            "chronos_pill_hide_app_open_{}.db",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        crate::db::init_db(db.to_str().unwrap()).unwrap();
        *APP_VISIBLE_UNTIL.lock() = None;

        // Default OFF when key is absent.
        assert!(!hide_when_app_open());
        assert!(!read_settings().hide_when_app_open);

        // Toggle ON persists.
        set_hide_when_app_open(true).unwrap();
        assert!(hide_when_app_open());
        assert!(read_settings().hide_when_app_open);
        assert_eq!(crate::db::get_config(HIDE_WHEN_APP_OPEN_KEY).as_deref(), Some("1"));

        // Heartbeat sets deadline to now + 15s and marks dirty; visible:false clears and marks dirty.
        let t0 = Instant::now();
        let _ = SETTINGS_DIRTY.swap(false, std::sync::atomic::Ordering::SeqCst);
        set_app_visible_at(true, t0);
        assert_eq!(app_visible_until(), Some(t0 + APP_VISIBLE_TTL));
        assert!(SETTINGS_DIRTY.load(std::sync::atomic::Ordering::SeqCst));

        let _ = SETTINGS_DIRTY.swap(false, std::sync::atomic::Ordering::SeqCst);
        set_app_visible_at(false, t0 + Duration::from_secs(2));
        assert_eq!(app_visible_until(), None);
        assert!(SETTINGS_DIRTY.load(std::sync::atomic::Ordering::SeqCst));

        // Pill::visible_mode + tick reacts to heartbeat, visible:false, and TTL expiry.
        if let Ok(mut pill) = Pill::new(Some(sample_snapshot), None) {
            pill.snap = sample_snapshot();
            let base = Instant::now();
            set_app_visible_at(true, base);
            pill.tick(base);
            assert_eq!(pill.visible_mode(), None);

            // Within 15s TTL -> still hidden.
            pill.tick(base + Duration::from_secs(10));
            assert_eq!(pill.visible_mode(), None);

            // Past 15s TTL without heartbeat -> pill returns (crash/hang safety).
            pill.tick(base + Duration::from_secs(16));
            assert_eq!(pill.visible_mode(), Some(Mode::Compact));

            // Renewed heartbeat hides again; visible:false shows immediately.
            let t1 = base + Duration::from_secs(20);
            set_app_visible_at(true, t1);
            pill.tick(t1);
            assert_eq!(pill.visible_mode(), None);
            set_app_visible_at(false, t1 + Duration::from_secs(1));
            pill.tick(t1 + Duration::from_secs(1));
            assert_eq!(pill.visible_mode(), Some(Mode::Compact));

            // Alt+Shift+C (enabled=false) and eye mode still combine properly.
            set_app_visible_at(true, t1 + Duration::from_secs(2));
            pill.tick(t1 + Duration::from_secs(2));
            assert_eq!(pill.visible_mode(), None);
            crate::db::set_config(EYE_KEY, "1").unwrap();
            set_app_visible_at(false, t1 + Duration::from_secs(3));
            pill.tick(t1 + Duration::from_secs(3));
            assert_eq!(pill.visible_mode(), Some(Mode::Eye));
            assert!(toggle_visibility().unwrap());
            pill.tick(t1 + Duration::from_secs(4));
            assert_eq!(pill.visible_mode(), Some(Mode::Compact));
        }

        // Toggle OFF persists and prevents hiding even with active heartbeat.
        set_app_visible_at(true, Instant::now());
        set_hide_when_app_open(false).unwrap();
        assert!(!hide_when_app_open());
        assert!(!read_settings().hide_when_app_open);
        assert_eq!(crate::db::get_config(HIDE_WHEN_APP_OPEN_KEY).as_deref(), Some("0"));
        assert!(!should_hide_for_app(hide_when_app_open(), app_visible_until(), Instant::now()));

        *APP_VISIBLE_UNTIL.lock() = None;
        let _ = std::fs::remove_file(db);
    }

    #[test]
    fn webapp_does_not_match_unrelated_browser_or_background_process() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let status = vec![
            rule_status("discord_web", "Discord", "APP", "webapp://discord.com/channels/@me", 600, false),
            rule_status("hey_legacy", "HEY", "APP", "omarchy-launch-webapp", 600, false),
        ];
        let schedules = std::collections::HashMap::new();

        let mut env = FakeDetectionEnv {
            running_procs: vec![
                "chromium".into(),
                "google-chrome".into(),
                "omarchy-launch-webapp".into(),
            ],
            ..Default::default()
        };
        let active_browser = crate::detector::ActiveWindowDetails {
            class: "chromium".into(),
            initial_class: "chromium".into(),
            title: "Docs - Chromium".into(),
            pid: 200,
            is_browser: true,
        };
        let all_windows = vec![crate::detector::WindowInfo {
            address: "0x1".into(),
            class: "chromium".into(),
            initial_class: "chromium".into(),
            title: "Docs - Chromium".into(),
            pid: 200,
        }];
        let google_ctx = ("https://docs.rs/".to_string(), "Docs".to_string());

        let snap = snapshot_with(
            &SnapshotCtx {
                status: &status,
                schedules: &schedules,
                wl_groups: &[],
                active: &active_browser,
                browser_ctx: &google_ctx,
                all_windows: &all_windows,
                cur_h: 12,
                cur_m: 0,
                dow: 1,
            },
            &mut env,
        );
        assert_eq!(snap.hero, Hero::FreeBrowsing { host: "docs.rs".into() });

        // Focused Discord PWA window IS detected.
        let pwa_active = crate::detector::ActiveWindowDetails {
            class: "chrome-discord.com__channels_@me-Default".into(),
            initial_class: "chrome-discord.com__channels_@me-Default".into(),
            title: "Discord".into(),
            pid: 201,
            is_browser: true,
        };
        let empty_ctx = (String::new(), String::new());
        let snap_pwa = snapshot_with(
            &SnapshotCtx {
                status: &status,
                schedules: &schedules,
                wl_groups: &[],
                active: &pwa_active,
                browser_ctx: &empty_ctx,
                all_windows: &[],
                cur_h: 12,
                cur_m: 0,
                dow: 1,
            },
            &mut env,
        );
        match snap_pwa.hero {
            Hero::Rule { name, counting, .. } => {
                assert_eq!(name, "Discord");
                assert!(counting);
            }
            other => panic!("expected Discord Rule hero for PWA window, got {other:?}"),
        }
    }

    #[test]
    fn appearance_expand_and_style_switches_do_not_block() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let repo_fonts = test_fonts_dir();
        let _env = EnvVarGuard::set("CHRONOS_FONTS_DIR", &repo_fonts);
        let db = std::env::temp_dir().join(format!(
            "chronos_pill_appearance_fast_{}.db",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        crate::db::init_db(db.to_str().unwrap()).unwrap();
        assert!(crate::db::set_ui_style("minimalSlate"));
        assert!(crate::db::set_theme_mode("dark"));

        // Wall-clock limits: one load spike on a busy machine is not a blocking UI. A real block (loading
        // fonts synchronously) repeats on every cold start, so only three slow cold starts in a row fail.
        let mut slow = Vec::new();
        for _ in 0..3 {
            cjk_cache().lock().clear();
            if let Some(cache) = STYLE_FONT_CACHE.get() {
                cache.lock().clear();
            }
            match cold_start_appearance_steps() {
                Ok(()) => {
                    let _ = std::fs::remove_file(db);
                    return;
                }
                Err(step) => slow.push(step),
            }
        }
        panic!("blocked on 3 cold starts: {slow:?}");
    }

    /// Expands Appearance and switches styles on a new pill; `Err` names the first step over 500 ms.
    fn cold_start_appearance_steps() -> Result<(), String> {
        let within = |step: &str, since: std::time::Instant| match since.elapsed() {
            t if t < Duration::from_millis(500) => Ok(()),
            t => Err(format!("{step} took {t:?}")),
        };
        let mut pill = Pill::new(Some(sample_snapshot), Some(Tab::Filtros)).expect("pill");
        let output = (1920, 1080);
        let draw_once = |p: &mut Pill| {
            let plan = p.plan_surface(output).expect("plan");
            let bs = 2u32;
            let (pw, ph) = (plan.width * bs, plan.height * bs);
            let mut buf = vec![0u8; (pw * ph * 4) as usize];
            p.draw(&mut buf, pw, ph, bs);
        };

        draw_once(&mut pill);

        // First expand of Appearance must not block on synchronous CJK font loading.
        let t1 = std::time::Instant::now();
        pill.act(Action::ToggleGroup("filter:APPEARANCE".into()), 0.0);
        draw_once(&mut pill);
        within("1st expand", t1)?;
        assert!(pill.hits.iter().any(|h| matches!(h.action, Action::SetUiStyle("aurora"))));

        // Collapse and re-expand must stay fast.
        pill.act(Action::ToggleGroup("filter:APPEARANCE".into()), 0.0);
        draw_once(&mut pill);
        let t2 = std::time::Instant::now();
        pill.act(Action::ToggleGroup("filter:APPEARANCE".into()), 0.0);
        draw_once(&mut pill);
        within("2nd expand", t2)?;

        // Switching through all 8 styles with Appearance open must stay non-blocking.
        for &style in pill_theme::STYLES {
            let ts = std::time::Instant::now();
            pill.act(Action::SetUiStyle(style), 0.0);
            draw_once(&mut pill);
            within(style, ts)?;
        }
        Ok(())
    }

    #[test]
    fn hide_button_respects_hide_to_eye_option() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _env = EnvVarGuard::set("CHRONOS_FONTS_DIR", &test_fonts_dir());
        let db = std::env::temp_dir().join(format!(
            "chronos_pill_hide_to_eye_{}.db",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        crate::db::init_db(db.to_str().unwrap()).unwrap();

        let mut pill = Pill::new(Some(sample_snapshot), Some(Tab::Tempo)).expect("pill");
        pill.snap = sample_snapshot();
        let mut rx = crate::local_api::subscribe_state_events();

        // Option ON (default): expanded panel hide button reduces to eye and notifies app.
        assert!(read_settings().hide_to_eye);
        assert_eq!(pill.visible_mode(), Some(Mode::Panel));
        let rev0 = crate::db::get_state_revision();
        pill.act(Action::Disable, 0.0);
        assert_eq!(cfg(EYE_KEY).as_deref(), Some("1"));
        assert!(enabled());
        assert_eq!(pill.mode, Mode::Compact);
        assert_eq!(pill.visible_mode(), Some(Mode::Eye));
        let rev1 = crate::db::get_state_revision();
        assert!(rev1 > rev0);
        assert_eq!(rx.try_recv().ok(), Some(rev1));

        // Option OFF: expanded panel hide button disables/hides the pill completely and notifies app.
        set_enabled(true).unwrap();
        pill.act(Action::OpenPanel, 0.0);
        pill.act(Action::ToggleFilter("hudHideToEye"), 0.0);
        assert!(!read_settings().hide_to_eye);
        while rx.try_recv().is_ok() {}

        let rev2 = crate::db::get_state_revision();
        pill.act(Action::Disable, 0.0);
        assert!(!enabled());
        assert_eq!(cfg(ENABLED_KEY).as_deref(), Some("0"));
        assert_eq!(pill.mode, Mode::Compact);
        assert_eq!(pill.visible_mode(), None);
        let rev3 = crate::db::get_state_revision();
        assert!(rev3 > rev2);
        assert_eq!(rx.try_recv().ok(), Some(rev3));

        // Compact pill hide button follows the same rule in both states.
        set_enabled(true).unwrap();
        pill.act(Action::ClosePanel, 0.0);
        while rx.try_recv().is_ok() {}
        let rev4 = crate::db::get_state_revision();
        pill.act(Action::Hide, 0.0);
        assert!(!enabled());
        assert_eq!(pill.visible_mode(), None);
        let rev5 = crate::db::get_state_revision();
        assert!(rev5 > rev4);
        assert_eq!(rx.try_recv().ok(), Some(rev5));

        set_enabled(true).unwrap();
        pill.act(Action::ToggleFilter("hudHideToEye"), 0.0);
        assert!(read_settings().hide_to_eye);
        while rx.try_recv().is_ok() {}
        let rev6 = crate::db::get_state_revision();
        pill.act(Action::Hide, 0.0);
        assert_eq!(cfg(EYE_KEY).as_deref(), Some("1"));
        assert!(enabled());
        assert_eq!(pill.visible_mode(), Some(Mode::Eye));
        let rev7 = crate::db::get_state_revision();
        assert!(rev7 > rev6);
        assert_eq!(rx.try_recv().ok(), Some(rev7));

        let _ = std::fs::remove_file(db);
    }
}

#[cfg(test)]
mod preview {
    use super::*;

    /// Renders compact, eye and both panel tabs:
    /// `CHRONOS_PILL_PREVIEW=/path/out.ppm cargo test --lib -- --ignored pill_preview`
    #[test]
    #[ignore]
    fn pill_preview() {
        let out = std::env::var("CHRONOS_PILL_PREVIEW").expect("CHRONOS_PILL_PREVIEW");
        let fonts = load_fonts().expect("font");
        let k = 1.5f32;
        let snap = sample_snapshot();
        let filters = crate::db::FocusFilters {
            hud_alpha: 0.94,
            hud_scale: 1.0,
            hud_hide_to_eye: true,
            yt_block_shorts: true,
            ig_block_reels: true,
            launcher_filter_enabled: true,
            launcher_blocked_names: vec!["Valorant".into(), "League of Legends".into()],
            ..Default::default()
        };
        let fview = FilterView {
            tag_names: vec![("Souls-like".into(), "Souls-like".into()), ("Horror".into(), "Terror".into())],
            ..Default::default()
        };
        let mut expanded = HashSet::new();
        expanded.insert("g".to_string());
        let inputs = [
            Input { text: "sou".into(), suggestions: vec![("Souls-like".into(), "Souls-like".into()), ("Soulslike Platformer".into(), "x".into())], selected: Some(0) },
            Input::default(),
        ];
        let mut tiles: Vec<(u32, u32, Vec<u8>)> = Vec::new();
        let pal = pill_theme::palette("minimalSlate", true);
        for mode in [Mode::Compact, Mode::Eye] {
            let (lw, lh) = if mode == Mode::Eye { (EYE_D, EYE_D) } else { compact_size(&snap, &fonts) };
            let (w, h) = ((lw * k).ceil() as u32, (lh * k).ceil() as u32);
            let mut buf = vec![0u8; (w * h * 4) as usize];
            let mut c = Canvas { buf: &mut buf, w, h, k, clip: (0.0, f32::MAX) };
            draw_small(&mut c, mode, &snap, &fonts, &pal, 0.94, lw, lh);
            tiles.push((w, h, buf));
        }
        for (tab, scroll) in [(Tab::Tempo, 0.0), (Tab::Filtros, 0.0), (Tab::Filtros, 470.0)] {
            let v = View {
                snap: &snap,
                fonts: &fonts,
                palette: &pal,
                alpha: 0.94,
                tab,
                scroll,
                expanded: &expanded,
                filters: &filters,
                fview: &fview,
                slider_preview: None,
                inputs: &inputs,
                focus: Some(0),
                toast: if scroll > 0.0 { Some(&("Filtro ativado".to_string(), true)) } else { None },
            };
            let mut empty: [u8; 0] = [];
            let mut m = Canvas { buf: &mut empty, w: 0, h: 0, k: 1.0, clip: (0.0, f32::MAX) };
            let (_, content_h) = draw_panel(&mut m, &v, PANEL_W, 0.0);
            let lh = (HEADER_H + TABS_H + content_h).min(PANEL_MAX_H);
            let (w, h) = ((PANEL_W * k).ceil() as u32, (lh * k).ceil() as u32);
            let mut buf = vec![0u8; (w * h * 4) as usize];
            let mut c = Canvas { buf: &mut buf, w, h, k, clip: (0.0, f32::MAX) };
            draw_panel(&mut c, &v, PANEL_W, lh);
            tiles.push((w, h, buf));
        }
        // Small tiles in a column on the left, panels side by side.
        let width: u32 = tiles.iter().skip(2).map(|t| t.0 + 16).sum::<u32>() + tiles[0].0 + 32;
        let height: u32 = tiles.iter().map(|t| t.1).max().unwrap() + 32;
        let mut img = vec![[70u8, 74, 82]; (width * height) as usize];
        let mut place = |tile: &(u32, u32, Vec<u8>), ox: u32, oy: u32| {
            let (w, h, buf) = tile;
            for y in 0..*h {
                for x in 0..*w {
                    let i = ((y * w + x) * 4) as usize;
                    let a = buf[i + 3] as f32 / 255.0;
                    let o = ((oy + y) * width + ox + x) as usize;
                    let bg = img[o];
                    img[o] = [
                        (buf[i + 2] as f32 + bg[0] as f32 * (1.0 - a)) as u8,
                        (buf[i + 1] as f32 + bg[1] as f32 * (1.0 - a)) as u8,
                        (buf[i] as f32 + bg[2] as f32 * (1.0 - a)) as u8,
                    ];
                }
            }
        };
        place(&tiles[0], 16, 16);
        place(&tiles[1], 16, 16 + tiles[0].1 + 16);
        let mut ox = tiles[0].0 + 32;
        for tile in tiles.iter().skip(2) {
            place(tile, ox, 16);
            ox += tile.0 + 16;
        }
        let mut ppm = format!("P6\n{width} {height}\n255\n").into_bytes();
        for p in img {
            ppm.extend(p);
        }
        std::fs::write(out, ppm).unwrap();
    }

    /// Render cost of the panel: `cargo test --release --lib -- --ignored pill_bench --nocapture`
    #[test]
    #[ignore]
    fn pill_bench() {
        let fonts = load_fonts().expect("font");
        let snap = sample_snapshot();
        let filters = crate::db::FocusFilters { hud_alpha: 0.94, hud_scale: 1.0, ..Default::default() };
        let fview = FilterView::default();
        let expanded = HashSet::new();
        let inputs = [Input::default(), Input::default()];
        let pal = pill_theme::palette("minimalSlate", true);
        for tab in [Tab::Tempo, Tab::Filtros] {
            let v = View { snap: &snap, fonts: &fonts, palette: &pal, alpha: 0.94, tab, scroll: 0.0, expanded: &expanded, filters: &filters, fview: &fview, slider_preview: None, inputs: &inputs, focus: None, toast: None };
            let (w, h) = ((PANEL_W * 2.0) as u32, (PANEL_MAX_H * 2.0) as u32);
            let mut buf = vec![0u8; (w * h * 4) as usize];
            let t0 = std::time::Instant::now();
            for _ in 0..10 {
                let mut empty: [u8; 0] = [];
                let mut m = Canvas { buf: &mut empty, w: 0, h: 0, k: 1.0, clip: (0.0, f32::MAX) };
                draw_panel(&mut m, &v, PANEL_W, 0.0);
            }
            let measure = t0.elapsed() / 10;
            let t1 = std::time::Instant::now();
            for _ in 0..10 {
                buf.fill(0);
                let mut c = Canvas { buf: &mut buf, w, h, k: 2.0, clip: (0.0, f32::MAX) };
                draw_panel(&mut c, &v, PANEL_W, PANEL_MAX_H);
            }
            eprintln!("{tab:?}: measure {:?}  draw {:?}", measure, t1.elapsed() / 10);
        }
    }

    /// Cost of expanding Appearance in the panel and switching all 8 styles:
    /// `cargo test --manifest-path rust/Cargo.toml --release --lib -- --ignored pill_appearance_bench --nocapture`
    #[test]
    #[ignore]
    fn pill_appearance_bench() {
        let repo_fonts = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../assets/fonts");
        let _env = super::tests::EnvVarGuard::set("CHRONOS_FONTS_DIR", &repo_fonts);
        let db = std::env::temp_dir().join(format!(
            "chronos_pill_appearance_bench_{}.db",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        crate::db::init_db(db.to_str().unwrap()).unwrap();
        let _ = crate::db::set_ui_style("minimalSlate");
        let _ = crate::db::set_theme_mode("dark");

        let t_init = std::time::Instant::now();
        let mut pill = Pill::new(Some(sample_snapshot), Some(Tab::Filtros)).expect("pill");
        eprintln!("Pill::new: {:?}", t_init.elapsed());

        let output = (1920, 1080);
        let render_once = |p: &mut Pill| {
            let plan = p.plan_surface(output).unwrap();
            let bs = 2u32;
            let (pw, ph) = (plan.width * bs, plan.height * bs);
            let mut buf = vec![0u8; (pw * ph * 4) as usize];
            p.draw(&mut buf, pw, ph, bs);
        };

        render_once(&mut pill);

        // 1st expand of filter:APPEARANCE
        let t_first = std::time::Instant::now();
        pill.act(Action::ToggleGroup("filter:APPEARANCE".into()), 0.0);
        render_once(&mut pill);
        eprintln!("Appearance 1st expand: {:?}", t_first.elapsed());

        // Collapse and 2nd expand
        pill.act(Action::ToggleGroup("filter:APPEARANCE".into()), 0.0);
        render_once(&mut pill);
        let t_second = std::time::Instant::now();
        pill.act(Action::ToggleGroup("filter:APPEARANCE".into()), 0.0);
        render_once(&mut pill);
        eprintln!("Appearance 2nd expand: {:?}", t_second.elapsed());

        // Switch through all 8 styles while Appearance is open
        let t_styles = std::time::Instant::now();
        for &style in pill_theme::STYLES {
            let ts = std::time::Instant::now();
            pill.act(Action::SetUiStyle(style), 0.0);
            render_once(&mut pill);
            eprintln!("  style {style}: {:?}", ts.elapsed());
        }
        eprintln!("8 style switches total: {:?}", t_styles.elapsed());

        let _ = std::fs::remove_file(db);
    }

    /// Shows the real pill (sample data) on the desktop for a few seconds:
    /// `CHRONOS_PILL_SECS=4 cargo test --lib -- --ignored live_pill --nocapture`
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore]
    fn live_pill() {
        let secs = std::env::var("CHRONOS_PILL_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(4);
        let panel = match std::env::var("CHRONOS_PILL_PANEL").as_deref() {
            Ok("tempo") => Some(Tab::Tempo),
            Ok("filtros") => Some(Tab::Filtros),
            _ => None,
        };
        crate::platform::linux::pill::run_session_with(
            || Ok(Box::new(Pill::new(Some(sample_snapshot), panel)?)),
            Some(Duration::from_secs(secs)),
            true,
        )
        .expect("session");
    }

    /// Opens the Filtros panel and keeps scrolling past the end:
    /// `cargo test --lib -- --ignored live_scroll --nocapture`
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore]
    fn live_scroll() {
        SCROLL_TEST.store(true, std::sync::atomic::Ordering::SeqCst);
        crate::platform::linux::pill::run_session_with(
            || Ok(Box::new(Pill::new(Some(sample_snapshot), Some(Tab::Filtros))?)),
            Some(Duration::from_secs(5)),
            true,
        )
        .expect("session");
    }

    /// Moves the live pill by 300 px at t=1.5 s (to measure compositor animation):
    /// `cargo test --lib -- --ignored live_move --nocapture`
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore]
    fn live_move() {
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(1500));
            let _ = crate::db::set_config(POS_KEY, "200,200");
        });
        let db = std::env::temp_dir().join(format!("chronos_pill_move_{}.db", std::process::id()));
        crate::db::init_db(db.to_str().unwrap()).unwrap();
        let _ = crate::db::set_config(POS_KEY, "500,200");
        crate::platform::linux::pill::run_session_with(
            || Ok(Box::new(Pill::new(Some(sample_snapshot), None)?)),
            Some(Duration::from_secs(3)),
            true,
        )
        .expect("session");
        let _ = std::fs::remove_file(db);
    }

    #[test]
    fn all_pill_setters_bump_state_revision() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db = std::env::temp_dir().join(format!(
            "chronos_pill_rev_bump_{}.db",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        crate::db::init_db(db.to_str().unwrap()).unwrap();

        let assert_bumps = |label: &str, f: &dyn Fn()| {
            let before = crate::db::get_state_revision();
            f();
            let after = crate::db::get_state_revision();
            assert!(after > before, "{label}: expected state_revision to increment ({before} -> {after})");
        };

        assert_bumps("set_enabled(false)", &|| set_enabled(false).unwrap());
        assert_bumps("set_enabled(true)", &|| set_enabled(true).unwrap());
        assert_bumps("toggle_visibility", &|| {
            let _ = toggle_visibility().unwrap();
        });
        assert_bumps("set_autohide", &|| set_autohide(true).unwrap());
        assert_bumps("set_auto_hide_fullscreen", &|| set_auto_hide_fullscreen(false).unwrap());
        assert_bumps("set_hide_when_app_open", &|| set_hide_when_app_open(true).unwrap());
        assert_bumps("save_theme_mode", &|| save_theme_mode("light").unwrap());
        assert_bumps("save_ui_style", &|| save_ui_style("aurora").unwrap());
        assert_bumps("save_primary_language", &|| save_primary_language("en-US").unwrap());
        assert_bumps("toggle_filter_checked", &|| {
            toggle_filter_checked(&crate::db::get_focus_filters(), "ytBlockShorts").unwrap();
        });
        assert_bumps("toggle_yt_show_only_type_checked", &|| {
            toggle_yt_show_only_type_checked(&crate::db::get_focus_filters(), "educacional").unwrap();
        });
        assert_bumps("save_adult_checked", &|| {
            let mut ad = crate::adult::settings();
            ad.enabled = true;
            ad.screen_ai = true;
            save_adult_checked(ad).unwrap();
        });
        assert_bumps("save_adult_screen_mode_checked", &|| {
            save_adult_screen_mode_checked("censor").unwrap();
        });
        assert_bumps("save_adult_screen_sensitivity_checked", &|| {
            save_adult_screen_sensitivity_checked("strict").unwrap();
        });
        assert_bumps("save_tamper_reaction_checked", &|| {
            save_tamper_reaction_checked("restore_penalty").unwrap();
        });
        assert_bumps("set_extension_auto_update", &|| {
            crate::local_api::set_extension_auto_update(false);
        });
        assert_bumps("save_filters(group/slider/launchers)", &|| {
            let mut f = crate::db::get_focus_filters();
            f.hud_alpha = 0.8;
            f.hud_scale = 1.2;
            save_filters(&f).unwrap();
        });

        // App-side setters also bump state_revision so the pill & SSE stay in sync.
        assert_bumps("api::simple::set_theme_mode", &|| {
            assert!(crate::api::simple::set_theme_mode("dark".into()).success);
        });
        assert_bumps("api::simple::set_ui_style", &|| {
            assert!(crate::api::simple::set_ui_style("brutalist".into()).success);
        });
        assert_bumps("api::tamper::set_tamper_reaction", &|| {
            assert!(crate::api::tamper::set_tamper_reaction("restore".into()).success);
        });
        assert_bumps("api::pomodoro::start_pomodoro", &|| {
            assert!(crate::api::pomodoro::start_pomodoro(25, 5, 2).success);
        });
        assert_bumps("api::pomodoro::stop_pomodoro", &|| {
            assert!(crate::api::pomodoro::stop_pomodoro().success);
        });

        // Notification broadcast fires for pill toggles too.
        let mut rx = crate::local_api::subscribe_state_events();
        let before_disable = crate::db::get_state_revision();
        set_enabled(false).unwrap();
        crate::local_api::notify_state_changed();
        let rev_msg = rx.try_recv().expect("expected state event after pill disable");
        assert!(rev_msg > before_disable);

        let _ = std::fs::remove_file(db);
    }

    #[test]
    fn pill_anchor_returns_to_corner_on_resolution_change() {
        let compact = (160, 30);
        // Unsaved pos always tracks the bottom-right corner of the new output size.
        assert_eq!(
            resolve_pill_anchor(None, None, compact, None, (1920, 986)),
            (false, (1920 - MARGIN, 986 - MARGIN))
        );
        // Saved near old bottom-right corner snaps to new corner and clears saved pos.
        assert_eq!(
            resolve_pill_anchor(Some((848, 722)), Some((1024, 768)), compact, None, (1920, 986)),
            (true, (1920 - MARGIN, 986 - MARGIN))
        );
        // Legacy "x,y" without screen dimensions resets to corner both on startup and on resolution change.
        assert_eq!(
            resolve_pill_anchor(Some((832, 908)), None, compact, None, (1912, 938)),
            (true, (1912 - MARGIN, 938 - MARGIN))
        );
        assert_eq!(
            resolve_pill_anchor(Some((832, 908)), None, compact, None, (1920, 986)),
            (true, (1920 - MARGIN, 986 - MARGIN))
        );
        // Saved away from the corner (e.g. top-left) preserves position on resolution change.
        assert_eq!(
            resolve_pill_anchor(Some((40, 40)), Some((1024, 768)), compact, None, (1920, 986)),
            (false, (40 + compact.0, 40 + compact.1))
        );
    }

    /// Windows: the pill may be dragged over the taskbar, but its default corner stays clear of the clock.
    #[test]
    fn pill_anchor_may_sit_on_the_taskbar() {
        let compact = (160, 30);
        let out = (1920, 1080);
        let bottom = Some(ScreenRect { x: 0, y: 0, w: 1920, h: 1032 });
        let at = |pos, screen, usable, out| resolve_pill_anchor(pos, screen, compact, usable, out);
        // Never moved: above the taskbar, wherever the taskbar is.
        assert_eq!(at(None, None, bottom, out), (false, (1920 - MARGIN, 1032 - MARGIN)));
        let right = Some(ScreenRect { x: 0, y: 0, w: 1860, h: 1080 });
        assert_eq!(at(None, None, right, out), (false, (1860 - MARGIN, 1080 - MARGIN)));
        let top = Some(ScreenRect { x: 0, y: 48, w: 1920, h: 1032 });
        assert_eq!(at(None, None, top, out), (false, (1920 - MARGIN, 1080 - MARGIN)));
        // Auto-hidden taskbar: the usable area is the whole screen.
        let whole = Some(ScreenRect { x: 0, y: 0, w: 1920, h: 1080 });
        assert_eq!(at(None, None, whole, out), (false, (1920 - MARGIN, 1080 - MARGIN)));
        // Dragged to the very corner: stays exactly there.
        assert_eq!(at(Some((1760, 1050)), Some(out), bottom, out), (false, (1920, 1080)));
        // ... and after a resolution change it is still in the corner, over the taskbar.
        let small = Some(ScreenRect { x: 0, y: 0, w: 1280, h: 672 });
        assert_eq!(at(Some((1760, 1050)), Some(out), small, (1280, 720)), (false, (1280, 720)));
        // Default-looking spot above the taskbar goes back to the default one.
        assert_eq!(at(Some((1744, 986)), Some(out), small, (1280, 720)), (true, (1280 - MARGIN, 672 - MARGIN)));
    }

    /// Older versions saved the position relative to the area without the taskbar.
    #[test]
    fn pill_anchor_converts_positions_saved_without_the_taskbar() {
        let compact = (160, 30);
        let out = (1920, 1080);
        let bottom = Some(ScreenRect { x: 0, y: 0, w: 1920, h: 1032 });
        let top = Some(ScreenRect { x: 0, y: 48, w: 1920, h: 1032 });
        let left = Some(ScreenRect { x: 60, y: 0, w: 1860, h: 1080 });
        let at = |pos, screen, usable| resolve_pill_anchor(Some(pos), Some(screen), compact, usable, out);
        assert_eq!(at((300, 1002), (1920, 1032), bottom), (false, (460, 1032)));
        assert_eq!(at((300, 10), (1920, 1032), top), (false, (460, 88)));
        assert_eq!(at((0, 200), (1860, 1080), left), (false, (220, 230)));
    }

    #[test]
    fn fg7_desktop_pill_texts_never_mention_navegador_focado() {
        let mut texts = vec![
            compact_text(&Hero::Idle),
            compact_text(&Hero::FreeBrowsing { host: "youtube.com".into() }),
            compact_text(&Hero::Rule {
                name: "YouTube".into(),
                remaining: 120,
                consumed: 60,
                quota: 180,
                blocked: false,
                counting: true,
                host: Some("youtube.com".into()),
                activity: None,
            }),
            compact_text(&Hero::Rule {
                name: "YouTube".into(),
                remaining: 0,
                consumed: 180,
                quota: 180,
                blocked: true,
                counting: false,
                host: Some("youtube.com".into()),
                activity: None,
            }),
            t("Fora do navegador"),
            t("navegador"),
            t("Filtros de foco ativos em"),
            t("Navegação livre"),
        ];
        for (title, _, switches) in FILTER_GROUPS {
            texts.push((*title).to_string());
            for (_, label) in *switches {
                texts.push((*label).to_string());
            }
        }
        for txt in texts {
            let lower = txt.to_lowercase();
            assert!(
                !lower.contains("navegador focado") && !lower.contains("focused browser"),
                "FG-7: pílula do desktop não deve citar 'Navegador focado': {txt}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn tz_lock_e3b2_3_pill_dow_hm_follows_locked_tz() {
        extern "C" {
            fn tzset();
        }
        struct Guard(Option<std::ffi::OsString>);
        impl Drop for Guard {
            fn drop(&mut self) {
                extern "C" {
                    fn tzset();
                }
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
        let _guard = Guard(std::env::var_os("TZ"));
        std::env::set_var("TZ", "Europe/Lisbon");
        unsafe {
            tzset();
        }

        crate::db::init_db(":memory:").unwrap();
        crate::db::set_config(crate::locked_tz::CONFIG_KEY, "America/Sao_Paulo").unwrap();
        crate::locked_tz::set_cache_for_test(
            jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap(),
        );

        // Friday 2026-07-17 22:00 SP (-03:00) = Saturday 2026-07-18 01:00 UTC = Saturday 02:00 Lisbon
        let fri_2200_sp = jiff::civil::date(2026, 7, 18)
            .at(1, 0, 0, 0)
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .unwrap()
            .timestamp()
            .as_second();
        let conn = crate::db::get_conn().lock();
        assert_eq!(local_dow_hm(&conn, fri_2200_sp), (5, 22, 0));
    }
}

#[cfg(test)]
mod cjk_preview {
    use super::*;
    /// `CHRONOS_PILL_PREVIEW=/path/out.ppm cargo test --lib -- --ignored cjk_preview`
    #[test]
    #[ignore]
    fn cjk_preview() {
        let out = std::env::var("CHRONOS_PILL_PREVIEW").expect("CHRONOS_PILL_PREVIEW");
        let t0 = std::time::Instant::now();
        let fonts = load_fonts().expect("font");
        fonts.bold.preload_cjk_sync();
        eprintln!("fonts loaded in {:?}", t0.elapsed());
        assert!(!std::ptr::eq(fonts.bold.pick('中'), &*fonts.bold.main), "CJK fallback found");
        let k = 2.0f32;
        let texts = ["哔哩哔哩 · 23:41", "正在计时 · 已屏蔽", "時間 · 過濾器 · 防繞過", "YouTube · Ação · 23:41"];
        let (w, h) = ((320.0 * k) as u32, (40.0 * k * texts.len() as f32) as u32);
        let mut buf = vec![0u8; (w * h * 4) as usize];
        let mut c = Canvas { buf: &mut buf, w, h, k, clip: (0.0, f32::MAX) };
        let pal = pill_theme::palette("minimalSlate", true);
        c.bg_rrect(0.0, 0.0, 320.0, 40.0 * texts.len() as f32, 12.0, pal.bg, 1.0);
        for (i, t) in texts.iter().enumerate() {
            c.text(&fonts.bold, 14.0, 26.0 + i as f32 * 40.0, 16.0, t, pal.text, 300.0);
        }
        let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
        for p in buf.chunks(4) {
            ppm.extend([p[2], p[1], p[0]]);
        }
        std::fs::write(out, ppm).unwrap();
    }
}
