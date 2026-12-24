//! Persistent local API & block-page server (`127.0.0.1:4545`) for Chronos Focus.
//!
//! Shares SQLite WAL state cleanly with the Flutter GUI process so browser
//! extensions, focus filters, site quota rules, and the `/blocked` UI remain
//! active even when the Chronos window is closed.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::io::{AsyncWrite, AsyncWriteExt};
#[cfg(target_os = "linux")]
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, Notify};

use crate::{db, engine, launchers, proxy, steam_api};

pub const API_DEFAULT_PORT: u16 = 4545;
static FILTER_REVISION: AtomicU64 = AtomicU64::new(1);
static STATE_EVENT_TX: OnceLock<broadcast::Sender<i64>> = OnceLock::new();
static WATCHDOG_NOTIFY: OnceLock<Arc<Notify>> = OnceLock::new();
#[cfg(any(target_os = "linux", test))]
const NAV_TIMELINE_MAX_BYTES: u64 = 256 * 1024;
#[cfg(any(target_os = "linux", test))]
static NAV_TIMELINE_LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

fn state_event_sender() -> &'static broadcast::Sender<i64> {
    STATE_EVENT_TX.get_or_init(|| {
        let (tx, _) = broadcast::channel(64);
        tx
    })
}

fn watchdog_notify() -> &'static Arc<Notify> {
    WATCHDOG_NOTIFY.get_or_init(|| Arc::new(Notify::new()))
}

pub fn subscribe_state_events() -> broadcast::Receiver<i64> {
    state_event_sender().subscribe()
}

pub fn subscribe_watchdog_notify() -> Arc<Notify> {
    watchdog_notify().clone()
}

/// Renders the deterministic PAC script. With Anti-Cheat active, external traffic
/// has no `; DIRECT` fallback (if the proxy is down, browsing stops until it returns),
/// while `localhost`, `127.*` (including `/blocked` on `:4545`), `::1`, and private LANs stay `DIRECT`.
pub fn render_proxy_pac(proxy_port: u16, anti_cheat_active: bool) -> String {
    let proxy_line = if anti_cheat_active {
        format!("PROXY 127.0.0.1:{proxy_port}")
    } else {
        format!("PROXY 127.0.0.1:{proxy_port}; DIRECT")
    };
    format!(
        r#"function FindProxyForURL(url, host) {{
  if (isPlainHostName(host) ||
      shExpMatch(host, "127.*") ||
      shExpMatch(host, "10.*") ||
      shExpMatch(host, "192.168.*") ||
      host === "localhost" ||
      host === "::1") {{
    return "DIRECT";
  }}
  return "{proxy_line}";
}}
"#
    )
}

#[cfg(target_os = "linux")]
pub fn sync_user_pac_files_in_home(
    home: &std::path::Path,
    proxy_port: u16,
    anti_cheat_active: bool,
) {
    let pac = render_proxy_pac(proxy_port, anti_cheat_active);
    let chronos_dir = home.join(".local/share/chronos");
    if chronos_dir.is_dir() {
        let _ = std::fs::write(chronos_dir.join("proxy.pac"), &pac);
    }
    let ca_dir = chronos_dir.join("ca");
    if ca_dir.is_dir() {
        let _ = std::fs::write(ca_dir.join("proxy.pac"), &pac);
    }
}

/// Rewrites user-local `proxy.pac` copies on Linux release builds when Anti-Cheat changes state.
/// System PAC and browser policies are updated within <= 5 s by `chronos-guard watch` (root).
pub fn sync_linux_pac_and_guard_on_ab_change(_anti_cheat_active: bool) {
    #[cfg(all(target_os = "linux", not(test)))]
    {
        if crate::profile::is_dev() {
            return;
        }
        if let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) {
            sync_user_pac_files_in_home(&home, crate::profile::proxy_port(), _anti_cheat_active);
        }
    }
}

/// Dispara invalidação de caches de launcher e acorda imediatamente SSE + watchdog + pílula.
pub fn notify_state_changed() -> i64 {
    FILTER_REVISION.fetch_add(1, Ordering::Relaxed);
    launchers::invalidate_launcher_caches();
    crate::desktop_pill::mark_dirty();
    let rev = db::get_state_revision();
    let _ = state_event_sender().send(rev);
    watchdog_notify().notify_waiters();
    rev
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn is_valid_chromium_extension_id(id: &str) -> bool {
    let trimmed = id.trim();
    trimmed.len() == 32
        && trimmed
            .bytes()
            .all(|b| matches!(b, b'a'..=b'p' | b'A'..=b'P'))
}

#[cfg(any(target_os = "linux", test))]
fn load_registered_chromium_extension_ids() -> Vec<String> {
    #[cfg(test)]
    if std::env::var_os("CHRONOS_DATA_DIR").is_none() {
        return Vec::new();
    }
    let path = crate::profile::data_dir().join("registered_chrome_extension_ids.json");
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(list) = serde_json::from_str::<Vec<String>>(&raw) else {
        return Vec::new();
    };
    list.into_iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| is_valid_chromium_extension_id(s))
        .collect()
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn validate_origin_with_registered(
    raw: &str,
    server_port: u16,
    registered_ids: &[String],
) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let chrome_prefix = "chrome-extension://";
    if trimmed.len() > chrome_prefix.len()
        && trimmed[..chrome_prefix.len()].eq_ignore_ascii_case(chrome_prefix)
    {
        let ext_id = &trimmed[chrome_prefix.len()..];
        if ext_id.eq_ignore_ascii_case(CHROMIUM_EXTENSION_ID) {
            return true;
        }
        return is_valid_chromium_extension_id(ext_id)
            && registered_ids
                .iter()
                .any(|reg| is_valid_chromium_extension_id(reg) && ext_id.eq_ignore_ascii_case(reg));
    }
    let moz_prefix = "moz-extension://";
    if trimmed.len() > moz_prefix.len()
        && trimmed[..moz_prefix.len()].eq_ignore_ascii_case(moz_prefix)
    {
        let rest = &trimmed[moz_prefix.len()..];
        return !rest.is_empty()
            && rest
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    }
    trimmed.eq_ignore_ascii_case(&format!("http://127.0.0.1:{server_port}"))
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn validate_origin(raw: &str, server_port: u16) -> bool {
    let registered = load_registered_chromium_extension_ids();
    validate_origin_with_registered(raw, server_port, &registered)
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn check_request_origin<'a>(
    headers: &'a [(String, String)],
    server_port: u16,
) -> Result<Option<&'a str>, ()> {
    let mut found: Option<&'a str> = None;
    for (k, v) in headers {
        if k.eq_ignore_ascii_case("origin") {
            if found.is_some() {
                return Err(());
            }
            found = Some(v.as_str());
        }
    }
    match found {
        None => Ok(None),
        Some(raw) => {
            let trimmed = raw.trim();
            if validate_origin(trimmed, server_port) {
                Ok(Some(trimmed))
            } else {
                Err(())
            }
        }
    }
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn route_requires_origin(path: &str) -> bool {
    matches!(
        path,
        "/api/breath/start"
            | "/api/breath/complete"
            | "/api/breath/give-up"
            | "/api/emergency-token"
    ) || path.starts_with("/api/token/")
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn is_safe_http_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

#[cfg(target_os = "linux")]
fn build_cors_headers(allowed_origin: Option<&str>) -> Vec<(&'static str, &str)> {
    let mut headers = Vec::with_capacity(4);
    if let Some(origin) = allowed_origin {
        headers.push(("Access-Control-Allow-Origin", origin));
        headers.push(("Vary", "Origin"));
    }
    headers.push(("Access-Control-Allow-Methods", "GET, POST, OPTIONS"));
    headers.push((
        "Access-Control-Allow-Headers",
        "Content-Type, Authorization, X-Chronos-Token",
    ));
    headers
}

/// Runs the local HTTP API & block page listener until terminated.
#[cfg(target_os = "linux")]
pub async fn run_local_api_server(bind_addr: &str) -> Result<(), String> {
    let listener = TcpListener::bind(bind_addr)
        .await
        .map_err(|e| format!("Failed binding local API on {bind_addr}: {e}"))?;
    let server_port = listener
        .local_addr()
        .map(|a| a.port())
        .unwrap_or_else(|_| crate::profile::api_port());
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            continue;
        };
        tokio::spawn(async move {
            let _ = handle_api_connection_on_port(stream, server_port).await;
        });
    }
}

#[cfg(any(target_os = "linux", test))]
fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                    continue;
                }
                out.push(b'%');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(any(target_os = "linux", test))]
fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn split_path_and_query(target: &str) -> (&str, HashMap<String, String>) {
    let (path, qs) = match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target, ""),
    };
    let mut params = HashMap::new();
    for pair in qs.split('&').filter(|p| !p.is_empty()) {
        if let Some((k, v)) = pair.split_once('=') {
            params.insert(percent_decode(k), percent_decode(v));
        } else {
            params.insert(percent_decode(pair), String::new());
        }
    }
    (path, params)
}

#[cfg(target_os = "linux")]
fn html_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Serializes `input` as a JSON string literal safe for inline `<script>` tags.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn json_for_script(input: &str) -> String {
    let raw = serde_json::to_string(input).unwrap_or_else(|_| "\"\"".to_string());
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(target_os = "linux")]
fn read_active_tab_file() -> Option<serde_json::Value> {
    std::fs::read_to_string(crate::detector::WindowInfo::active_tab_file_path())
        .ok()
        .and_then(|c| serde_json::from_str(&c).ok())
}

/// Ler, juntar e gravar é uma operação só: os pedidos do navegador rodam em paralelo e usam o mesmo temporário.
#[cfg(target_os = "linux")]
static ACTIVE_TAB_FILE_LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

#[cfg(target_os = "linux")]
fn write_active_tab_file(v: &serde_json::Value) {
    let path = crate::detector::WindowInfo::active_tab_file_path();
    let tmp = path.with_extension(format!("json.{}", std::process::id()));
    if std::fs::write(&tmp, v.to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

/// Merges a browser report into the active-tab file.
/// - `focused`: the focused tab (`url`/`title`), when the report includes it;
/// - `audible`: `Some((url, title))` when the report also describes the audible tab
///   (`/api/status`), `None` when it does not (`/api/check` from a content script) — in
///   that case the previous audible tab is kept, with its own timestamp.
/// The focused and audible parts expire independently (see `youtube::ACTIVE_TAB_FRESH_MS`).
#[cfg(any(target_os = "linux", test))]
pub(crate) fn merge_active_tab_report(
    previous: Option<serde_json::Value>,
    focused: Option<(&str, &str)>,
    audible: Option<(&str, &str)>,
    now_ms: i64,
    source: &str,
    reporter: &str,
) -> serde_json::Value {
    let own = crate::profile::api_host();
    let prev = previous.unwrap_or_else(|| serde_json::json!({}));
    let s = |k: &str| prev.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let n = |k: &str| prev.get(k).and_then(|v| v.as_i64()).unwrap_or(0);
    let clean = |u: &str| if u.contains(&own) { String::new() } else { u.trim().to_string() };

    let (url, title, ts) = match focused {
        Some((u, t)) if !u.trim().is_empty() => (clean(u), t.trim().to_string(), now_ms),
        _ => (s("url"), s("title"), n("timestamp_ms")),
    };
    // Several browsers can report at once (e.g. Chrome + Chromium). A browser with nothing
    // playing may only clear audio it reported itself; another browser's fresh audible tab
    // is kept until it expires.
    let prev_reporter = s("audible_reporter");
    let prev_audible_fresh = !s("audible_url").is_empty()
        && (now_ms - n("audible_timestamp_ms")).abs() <= crate::youtube::AUDIBLE_TAB_FRESH_MS;
    let (a_url, a_title, a_ts, a_rep) = match audible {
        Some((u, _)) if u.trim().is_empty() && prev_audible_fresh && !prev_reporter.is_empty() && prev_reporter != reporter => {
            (s("audible_url"), s("audible_title"), n("audible_timestamp_ms"), prev_reporter.clone())
        }
        Some((u, t)) => (clean(u), t.trim().to_string(), now_ms, reporter.to_string()),
        None => (s("audible_url"), s("audible_title"), n("audible_timestamp_ms").max(0), prev_reporter.clone()),
    };
    serde_json::json!({
        "url": url,
        "title": title,
        "audible_url": a_url,
        "audible_title": a_title,
        "source": source,
        "timestamp_ms": ts,
        "audible_timestamp_ms": a_ts,
        "audible_reporter": a_rep,
    })
}

#[cfg(any(target_os = "linux", test))]
fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

/// Full report from the extension background (`/api/status`): focused + audible tabs.
#[cfg(target_os = "linux")]
fn record_active_browser_tab(url: &str, title: &str, audible_url: &str, audible_title: &str, reporter: &str) {
    let focused = (!url.trim().is_empty()).then_some((url, title));
    let _file = ACTIVE_TAB_FILE_LOCK.lock();
    let merged = merge_active_tab_report(read_active_tab_file(), focused, Some((audible_url, audible_title)), now_millis(), "extension", reporter);
    write_active_tab_file(&merged);
}

/// Focused-tab-only report (`/api/check` from the page's content script, or the proxy):
/// keeps the audible tab.
#[cfg(target_os = "linux")]
pub(crate) fn record_focused_browser_tab(url: &str, title: &str, source: &str) {
    if url.trim().is_empty() {
        return;
    }
    let _file = ACTIVE_TAB_FILE_LOCK.lock();
    let merged = merge_active_tab_report(read_active_tab_file(), Some((url, title)), None, now_millis(), source, "");
    write_active_tab_file(&merged);
}

/// A tab closed: forget the focused tab but keep the audible one (it may still be playing).
#[cfg(target_os = "linux")]
fn clear_focused_browser_tab() {
    let _file = ACTIVE_TAB_FILE_LOCK.lock();
    if let Some(mut v) = read_active_tab_file() {
        v["url"] = serde_json::json!("");
        v["title"] = serde_json::json!("");
        v["timestamp_ms"] = serde_json::json!(0);
        write_active_tab_file(&v);
    }
}

#[cfg(any(target_os = "linux", test))]
fn update_bool_field(target: &mut bool, obj: &serde_json::Map<String, serde_json::Value>, keys: &[&str]) {
    for k in keys {
        if let Some(v) = obj.get(*k).and_then(|val| val.as_bool()) {
            *target = v;
            return;
        }
    }
}

#[cfg(any(target_os = "linux", test))]
fn update_clamped_f64_field(
    target: &mut f64,
    obj: &serde_json::Map<String, serde_json::Value>,
    keys: &[&str],
    clamp: fn(f64) -> f64,
) {
    for k in keys {
        if let Some(v) = obj.get(*k).and_then(|val| val.as_f64()) {
            *target = clamp(v);
            return;
        }
    }
}

#[cfg(any(target_os = "linux", test))]
fn update_string_list_field(
    target: &mut Vec<String>,
    obj: &serde_json::Map<String, serde_json::Value>,
    keys: &[&str],
) {
    for k in keys {
        if let Some(arr) = obj.get(*k).and_then(|val| val.as_array()) {
            let items: Vec<String> = arr
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect();
            *target = db::normalize_term_list(&items);
            return;
        }
    }
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn merge_focus_filters(mut current: db::FocusFilters, obj: &serde_json::Map<String, serde_json::Value>) -> db::FocusFilters {
    update_bool_field(&mut current.yt_block_shorts, obj, &["ytBlockShorts", "yt_block_shorts"]);
    update_bool_field(&mut current.yt_block_playables, obj, &["ytBlockPlayables", "yt_block_playables"]);
    update_bool_field(&mut current.yt_educational_mode, obj, &["ytEducationalMode", "yt_educational_mode"]);
    update_bool_field(&mut current.yt_block_sidebar, obj, &["ytBlockSidebar", "yt_block_sidebar"]);
    update_bool_field(&mut current.yt_block_comments, obj, &["ytBlockComments", "yt_block_comments"]);
    update_bool_field(&mut current.yt_show_only_enabled, obj, &["ytShowOnlyEnabled", "yt_show_only_enabled"]);
    update_string_list_field(&mut current.yt_show_only_types, obj, &["ytShowOnlyTypes", "yt_show_only_types"]);

    update_bool_field(&mut current.ig_block_reels, obj, &["igBlockReels", "ig_block_reels"]);
    update_bool_field(&mut current.ig_block_feed, obj, &["igBlockFeed", "ig_block_feed"]);
    update_bool_field(&mut current.ig_block_comments, obj, &["igBlockComments", "ig_block_comments"]);

    update_bool_field(&mut current.tt_block_feed, obj, &["ttBlockFeed", "tt_block_feed"]);

    update_bool_field(&mut current.rd_block_feed, obj, &["rdBlockFeed", "rd_block_feed"]);
    update_bool_field(&mut current.rd_block_comments, obj, &["rdBlockComments", "rd_block_comments"]);

    update_bool_field(&mut current.tw_block_feed, obj, &["twBlockFeed", "tw_block_feed"]);
    update_bool_field(&mut current.tw_block_trends, obj, &["twBlockTrends", "tw_block_trends"]);
    update_bool_field(&mut current.rd_block_nsfw, obj, &["rdBlockNsfw", "rd_block_nsfw"]);
    update_bool_field(&mut current.tw_block_sensitive, obj, &["twBlockSensitive", "tw_block_sensitive"]);

    update_bool_field(&mut current.li_block_feed, obj, &["liBlockFeed", "li_block_feed"]);

    update_bool_field(
        &mut current.global_grayscale,
        obj,
        &["globalGrayscale", "global_grayscale", "grayscaleMode", "grayscale_mode"],
    );
    update_bool_field(
        &mut current.global_block_notifications,
        obj,
        &[
            "globalBlockNotifications",
            "global_block_notifications",
            "blockNotifications",
            "block_notifications",
        ],
    );
    update_clamped_f64_field(
        &mut current.hud_alpha,
        obj,
        &["hudAlpha", "hud_alpha"],
        db::clamp_hud_alpha,
    );
    update_clamped_f64_field(
        &mut current.hud_scale,
        obj,
        &["hudScale", "hud_scale"],
        db::clamp_hud_scale,
    );
    update_bool_field(&mut current.hud_hide_to_eye, obj, &["hudHideToEye", "hud_hide_to_eye"]);
    update_bool_field(
        &mut current.launcher_filter_enabled,
        obj,
        &["launcherFilterEnabled", "launcher_filter_enabled"],
    );
    update_string_list_field(
        &mut current.launcher_blocked_tags,
        obj,
        &["launcherBlockedTags", "launcher_blocked_tags"],
    );
    update_string_list_field(
        &mut current.launcher_blocked_names,
        obj,
        &["launcherBlockedNames", "launcher_blocked_names"],
    );
    current.normalize_legacy();
    current
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn apply_focus_filters_update(
    obj: &serde_json::Map<String, serde_json::Value>,
) -> (bool, bool, String, db::FocusFilters) {
    let anti_cheat = engine::get_anti_cheat_state();
    let candidate = merge_focus_filters(db::get_focus_filters(), obj);
    match db::set_focus_filters_checked(&candidate, anti_cheat.is_active) {
        Ok(saved) => {
            notify_state_changed();
            if saved.launcher_filter_enabled && crate::launchers::has_launcher_proxy_configured() {
                std::thread::spawn(|| {
                    let _ = crate::launchers::sync_launcher_proxy_if_configured();
                });
            }
            (true, false, "Filtros atualizados.".to_string(), saved)
        }
        Err(msg) => (false, anti_cheat.is_active, msg, db::get_focus_filters()),
    }
}

#[cfg(target_os = "linux")]
fn split_url_host_and_path(url: &str) -> (String, String) {
    let trimmed = url.trim();
    let after_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    if after_scheme.is_empty() || after_scheme.starts_with('/') {
        return (String::new(), after_scheme.to_string());
    }
    match after_scheme.find('/') {
        Some(idx) => {
            let host_port = &after_scheme[..idx];
            let host = host_port.split(':').next().unwrap_or(host_port).to_ascii_lowercase();
            (host, after_scheme[idx..].to_string())
        }
        None => {
            let host = after_scheme.split(':').next().unwrap_or(after_scheme).to_ascii_lowercase();
            (host, "/".to_string())
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) async fn handle_launchers_resolve_payload(req_body: &[u8]) -> Result<serde_json::Value, String> {
    let parsed: serde_json::Value =
        serde_json::from_slice(req_body).map_err(|_| "Invalid JSON".to_string())?;
    let filters = run_blocking_api(db::get_focus_filters).await?;
    let has_rules = filters.launcher_filter_enabled
        && (!filters.launcher_blocked_tags.is_empty() || !filters.launcher_blocked_names.is_empty());
    let force_lookup = parsed.get("forceLookup").and_then(|v| v.as_bool()).unwrap_or(false);

    #[derive(Clone)]
    struct InputItem {
        id: String,
        app_id: Option<i64>,
        title: String,
        site_tags: Vec<String>,
        is_search_query: bool,
    }

    let parse_i64_array = |val: Option<&serde_json::Value>| -> Vec<i64> {
        val.and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|n| n.as_i64()).collect())
            .unwrap_or_default()
    };

    let mut inputs: Vec<InputItem> = Vec::new();
    if let Some(arr) = parsed.get("items").and_then(|v| v.as_array()) {
        for (idx, item) in arr.iter().take(120).enumerate() {
            let id = item
                .get("id")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| idx.to_string());
            let url = item.get("url").and_then(|v| v.as_str()).unwrap_or("");
            let (url_host, url_path) = split_url_host_and_path(url);
            let url_hint = if !url_host.is_empty() {
                steam_api::extract_launcher_url_hint(&url_host, &url_path)
            } else {
                None
            };

            let app_id = item
                .get("appId")
                .and_then(|v| v.as_i64())
                .filter(|&n| n > 0)
                .or_else(|| steam_api::extract_steam_appid_from_url(url))
                .or_else(|| url_hint.as_ref().and_then(|h| h.0));

            let raw_title = item.get("title").and_then(|v| v.as_str()).unwrap_or("").trim();
            let mut title = if steam_api::is_generic_storefront_title(raw_title) {
                String::new()
            } else {
                raw_title.to_string()
            };

            let mut site_tags: Vec<String> = item
                .get("siteTags")
                .and_then(|v| v.as_array())
                .map(|t| t.iter().filter_map(|s| s.as_str().map(str::to_string)).collect())
                .unwrap_or_default();

            let site_tag_ids = parse_i64_array(item.get("siteTagIds"));
            let desc_ids = parse_i64_array(item.get("descIds"));
            if !site_tag_ids.is_empty() || !desc_ids.is_empty() {
                site_tags.extend(steam_api::lookup_tag_names_by_ids(&site_tag_ids, &desc_ids));
            }

            let mut is_search_query = item
                .get("isSearchQuery")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let is_single_game_page = item
                .get("isSingleGamePage")
                .or_else(|| item.get("isDetailPage"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if let Some((_, hint_title, url_tags, hint_is_search)) = url_hint {
                is_search_query = is_search_query || hint_is_search;
                site_tags.extend(url_tags);
                if title.is_empty() && !hint_title.is_empty() && !steam_api::is_generic_storefront_title(&hint_title) {
                    title = hint_title;
                }
                if is_search_query && !title.is_empty() {
                    // Explicit search term on store search can target either a blocked name or tag
                    site_tags.push(title.clone());
                }
            }

            let normalized_site_tags = db::normalize_term_list(&site_tags);
            if is_single_game_page
                && !is_search_query
                && !title.is_empty()
                && !steam_api::is_generic_storefront_title(&title)
                && !normalized_site_tags.is_empty()
            {
                steam_api::save_learned_dom_metadata_with_appid(
                    app_id,
                    &title,
                    &normalized_site_tags,
                );
            }

            inputs.push(InputItem {
                id,
                app_id,
                title,
                site_tags: normalized_site_tags,
                is_search_query,
            });
        }
    }

    let mut batch_res = steam_api::BatchMetadataResult::default();
    if has_rules || force_lookup {
        let app_ids: Vec<i64> = inputs.iter().filter_map(|i| i.app_id).collect();
        if !app_ids.is_empty() {
            batch_res = steam_api::fetch_batch_by_appids_with_status_async(&app_ids).await;
        }
    }

    let mut initial_resolutions: Vec<steam_api::MetadataResolution> =
        Vec::with_capacity(inputs.len());
    let mut remote_tasks: Vec<(String, Option<i64>, String)> = Vec::new();
    let mut queued_keys = std::collections::HashSet::new();
    let mut item_pending_keys: Vec<Option<String>> = vec![None; inputs.len()];

    for (idx, item) in inputs.iter().enumerate() {
        let mut transient_error = item
            .app_id
            .is_some_and(|id| batch_res.failed_ids.contains(&id));
        let meta = item
            .app_id
            .and_then(|id| batch_res.found.get(&id).cloned())
            .or_else(|| {
                steam_api::lookup_cached_only(item.app_id, &item.title).filter(|m| {
                    !m.all_filter_terms().is_empty() && !steam_api::is_dom_learned_only(m)
                })
            });

        let pre_matched = steam_api::match_game_against_filters(
            &item.title,
            &item.site_tags,
            meta.as_ref(),
            &filters,
        );

        let needs_title_cascade = item.app_id.is_none() && meta.is_none();
        if needs_title_cascade
            && pre_matched.is_none()
            && !item.is_search_query
            && !item.title.is_empty()
            && !steam_api::is_generic_storefront_title(&item.title)
            && (has_rules || force_lookup)
        {
            let dedup_key = format!(
                "{}:{}",
                item.app_id.unwrap_or(0),
                steam_api::normalize_match_text(&item.title)
            );
            item_pending_keys[idx] = Some(dedup_key.clone());
            if queued_keys.insert(dedup_key.clone()) {
                if remote_tasks.len() < 24 {
                    remote_tasks.push((dedup_key, item.app_id, item.title.clone()));
                } else {
                    transient_error = true;
                }
            }
        }
        initial_resolutions.push(steam_api::MetadataResolution {
            metadata: meta,
            transient_error,
        });
    }

    let mut resolved_by_key: HashMap<String, steam_api::MetadataResolution> = HashMap::new();
    if !remote_tasks.is_empty() {
        let batch_deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(6);
        let mut join_set = tokio::task::JoinSet::new();
        let mut iter = remote_tasks.into_iter();
        for _ in 0..6 {
            if let Some((key, app_id, title)) = iter.next() {
                join_set.spawn(async move {
                    let res =
                        steam_api::resolve_game_metadata_with_status_async(app_id, &title).await;
                    (key, res)
                });
            }
        }
        loop {
            let Ok(next_res) = tokio::time::timeout_at(batch_deadline, join_set.join_next()).await
            else {
                join_set.abort_all();
                break;
            };
            let Some(joined) = next_res else {
                break;
            };
            if let Ok((key, res)) = joined {
                resolved_by_key.insert(key, res);
            }
            if let Some((key, app_id, title)) = iter.next() {
                join_set.spawn(async move {
                    let res =
                        steam_api::resolve_game_metadata_with_status_async(app_id, &title).await;
                    (key, res)
                });
            }
        }
    }

    let mut results = Vec::with_capacity(inputs.len());
    for (idx, item) in inputs.into_iter().enumerate() {
        let mut resolution = std::mem::take(&mut initial_resolutions[idx]);
        if let Some(dedup_key) = item_pending_keys[idx].as_ref() {
            if let Some(found) = resolved_by_key.get(dedup_key) {
                resolution = found.clone();
            } else {
                // Deadline aborted this task before completion -> treat as transient failure.
                resolution.transient_error = true;
            }
        }

        let decision = steam_api::decide_app_block(
            &item.title,
            &item.site_tags,
            &resolution,
            &filters,
            "Página",
        );
        let display_title = resolution
            .metadata
            .as_ref()
            .map(|m| m.title.clone())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| item.title.clone());
        let resolved_appid = resolution
            .metadata
            .as_ref()
            .and_then(|m| m.app_id)
            .or(item.app_id);
        let tags = resolution
            .metadata
            .as_ref()
            .map(|m| m.all_filter_terms())
            .unwrap_or_else(|| item.site_tags.clone());

        results.push(serde_json::json!({
            "id": item.id,
            "appId": resolved_appid,
            "title": display_title,
            "tags": tags,
            "blocked": decision.blocked,
            "matchType": decision.match_type,
            "matchedTerm": decision.matched_term,
            "reason": decision.reason,
            "transientError": decision.transient_error,
        }));
    }

    Ok(serde_json::json!({
        "success": true,
        "filterEnabled": filters.launcher_filter_enabled,
        "results": results,
    }))
}

pub(crate) fn resolve_lang_prefs(requested_lang: Option<&str>) -> (String, &'static str, &'static str) {
    let raw: String = requested_lang
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| db::normalize_primary_language(s).to_string())
        .unwrap_or_else(db::get_primary_language);
    if raw == "pt-BR" {
        (raw, "brazilian", "BR")
    } else {
        (raw, "english", "US")
    }
}

pub(crate) fn parse_group_pattern_details(pattern: &str) -> (Vec<String>, Vec<serde_json::Value>, Vec<String>) {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return (Vec::new(), Vec::new(), Vec::new());
    }
    if trimmed.starts_with('{') {
        if let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(trimmed)
        {
            let sites: Vec<String> = map
                .get("sites")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|item| {
                            item.as_str()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(|s| s.to_string())
                                .or_else(|| {
                                    item.as_object()
                                        .and_then(|o| o.get("domain").or_else(|| o.get("url")).or_else(|| o.get("name")))
                                        .and_then(|v| v.as_str())
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty())
                                        .map(|s| s.to_string())
                                })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let apps: Vec<serde_json::Value> = map
                .get("apps")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|item| {
                            if let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                                Some(serde_json::json!({ "name": s, "exec": s }))
                            } else if let Some(o) = item.as_object() {
                                let name = o.get("name").and_then(|v| v.as_str()).map(str::trim).unwrap_or("");
                                let exec = o.get("exec").and_then(|v| v.as_str()).map(str::trim).unwrap_or(name);
                                if name.is_empty() && exec.is_empty() {
                                    None
                                } else {
                                    Some(serde_json::json!({
                                        "name": if name.is_empty() { exec } else { name },
                                        "exec": exec,
                                    }))
                                }
                            } else {
                                None
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            let keywords: Vec<String> = map
                .get("keywords")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|item| item.as_str().map(str::trim).filter(|s| !s.is_empty()).map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            return (sites, apps, keywords);
        }
    }
    let sites: Vec<String> = trimmed
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect();
    (sites, Vec::new(), Vec::new())
}

#[cfg(target_os = "linux")]
pub(crate) async fn handle_launchers_tags_payload_for_lang(
    requested_lang: Option<&str>,
) -> serde_json::Value {
    let req_lang = requested_lang.map(str::to_string);
    let (primary_lang, steam_lang, _) =
        run_blocking_api(move || resolve_lang_prefs(req_lang.as_deref()))
            .await
            .unwrap_or_else(|_| ("pt-BR".to_string(), "brazilian", "BR"));
    let raw_map = steam_api::ensure_tag_catalog_cached_async().await;
    let localized = steam_api::get_popular_steam_tags_localized(steam_lang);
    let display_tags: Vec<String> = localized.iter().map(|t| t.display_name.clone()).collect();
    let tag_map: serde_json::Map<String, serde_json::Value> = raw_map
        .into_iter()
        .map(|(tid, names)| {
            (
                tid.to_string(),
                serde_json::json!(db::normalize_term_list(&names)),
            )
        })
        .collect();
    serde_json::json!({
        "success": true,
        "primaryLanguage": primary_lang,
        "steamLanguage": steam_lang,
        "tags": display_tags,
        "tagItems": localized,
        "tagMap": tag_map,
    })
}

pub(crate) async fn handle_launchers_autocomplete_payload(
    kind: &str,
    query: &str,
    requested_lang: Option<&str>,
) -> serde_json::Value {
    let req_lang = requested_lang.map(str::to_string);
    #[cfg(target_os = "linux")]
    let (primary_lang, steam_lang, country) =
        run_blocking_api(move || resolve_lang_prefs(req_lang.as_deref()))
            .await
            .unwrap_or_else(|_| ("pt-BR".to_string(), "brazilian", "BR"));
    #[cfg(not(target_os = "linux"))]
    let (primary_lang, steam_lang, country) = resolve_lang_prefs(req_lang.as_deref());
    if kind.eq_ignore_ascii_case("game") || kind.eq_ignore_ascii_case("games") {
        let results =
            steam_api::search_game_suggestions_async(query, steam_lang, country, 10).await;
        serde_json::json!({
            "success": true,
            "kind": "game",
            "primaryLanguage": primary_lang,
            "steamLanguage": steam_lang,
            "results": results,
        })
    } else {
        let results = steam_api::search_tag_suggestions_async(query, steam_lang, 12).await;
        serde_json::json!({
            "success": true,
            "kind": "tag",
            "primaryLanguage": primary_lang,
            "steamLanguage": steam_lang,
            "results": results,
        })
    }
}

pub(crate) fn focus_filters_json_value(f: &db::FocusFilters) -> serde_json::Value {
    serde_json::json!({
        "blockShorts": false,
        "grayscaleMode": f.global_grayscale,
        "educationalOnly": false,
        "blockFeed": false,
        "blockComments": false,
        "blockNotifications": f.global_block_notifications,
        "ytBlockShorts": f.yt_block_shorts,
        "ytBlockPlayables": f.yt_block_playables,
        "ytEducationalMode": f.yt_educational_mode,
        "ytBlockSidebar": f.yt_block_sidebar,
        "ytBlockComments": f.yt_block_comments,
        "ytShowOnlyEnabled": f.yt_show_only_enabled,
        "ytShowOnlyTypes": f.yt_show_only_types,
        "igBlockReels": f.ig_block_reels,
        "igBlockFeed": f.ig_block_feed,
        "igBlockComments": f.ig_block_comments,
        "ttBlockFeed": f.tt_block_feed,
        "rdBlockFeed": f.rd_block_feed,
        "rdBlockComments": f.rd_block_comments,
        "twBlockFeed": f.tw_block_feed,
        "twBlockTrends": f.tw_block_trends,
        "rdBlockNsfw": f.rd_block_nsfw,
        "twBlockSensitive": f.tw_block_sensitive,
        "liBlockFeed": f.li_block_feed,
        "globalGrayscale": f.global_grayscale,
        "globalBlockNotifications": f.global_block_notifications,
        "hudAlpha": db::clamp_hud_alpha(f.hud_alpha),
        "hudHideToEye": f.hud_hide_to_eye,
        "hudScale": db::clamp_hud_scale(f.hud_scale),
        "launcherFilterEnabled": f.launcher_filter_enabled,
        "launcherBlockedTags": f.launcher_blocked_tags,
        "launcherBlockedNames": f.launcher_blocked_names,
    })
}

pub(crate) fn build_focus_filters_envelope(filters: &db::FocusFilters) -> serde_json::Value {
    let anti_cheat = engine::get_anti_cheat_state();
    let (primary_lang, steam_lang, _) = resolve_lang_prefs(None);
    let tag_display_map =
        steam_api::translate_tags_for_display(&filters.launcher_blocked_tags, steam_lang);
    serde_json::json!({
        "revision": filters_revision(filters),
        "stateRevision": db::get_state_revision(),
        "antiCheatActive": anti_cheat.is_active,
        "antiCheatMode": anti_cheat.mode,
        "primaryLanguage": primary_lang,
        "steamLanguage": steam_lang,
        "themeMode": db::get_theme_mode(),
        "uiStyle": db::get_ui_style(),
        "tagDisplayMap": tag_display_map,
        "focusFilters": proxy::focus_filters_json_value(filters),
    })
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn build_status_payload() -> serde_json::Value {
    let now = crate::trusted_time::now_secs();
    let pomo = crate::pomodoro::current_at(now);
    let focus_active = pomo.phase == crate::pomodoro::Phase::Focus;
    let sites = engine::get_all_site_rules_status();
    let sites_json: Vec<serde_json::Value> = sites
        .into_iter()
        .map(|s| {
            let (group_sites, group_apps, group_keywords) =
                parse_group_pattern_details(&s.pattern);
            let grace_until = crate::attempts::breath_grace_until_at(&s.entity_id, now);
            let requires_breath = s.is_active_day
                && !s.is_whitelisted
                && !s.is_blocked
                && s.breath_seconds > 0
                && grace_until.is_none();
            let focus_block = s.is_blocked
                && focus_active
                && engine::site_rule_block_reason(&s.entity_id, now) == "pomodoro";
            let mut item = serde_json::json!({
                "entityId": s.entity_id,
                "displayName": s.display_name,
                "targetType": s.target_type,
                "pattern": s.pattern,
                "groupSites": group_sites,
                "groupApps": group_apps,
                "groupKeywords": group_keywords,
                "dailyQuotaSeconds": s.daily_quota_seconds,
                "consumedSeconds": s.consumed_seconds,
                "remainingSeconds": s.remaining_seconds,
                "isBlocked": s.is_blocked,
                "counting": !s.is_blocked && engine::is_entity_counting(&s.entity_id),
                "emergencyTokensRemaining": s.emergency_tokens_remaining,
                "isWeekend": s.is_weekend,
                "weekendQuotaSeconds": s.weekend_quota_seconds,
                "breathSeconds": s.breath_seconds,
                "breathGraceUntil": grace_until,
                "requiresBreath": requires_breath,
            });
            if focus_block {
                if let Some(obj) = item.as_object_mut() {
                    obj.insert("blockReason".to_string(), serde_json::json!("focus"));
                    if pomo.phase_ends_utc > 0 {
                        obj.insert("focusEndsAt".to_string(), serde_json::json!(pomo.phase_ends_utc));
                    }
                }
            }
            item
        })
        .collect();

    let filters = db::get_focus_filters();
    let anti_cheat = engine::get_anti_cheat_state();
    let (primary_lang, steam_lang, _) = resolve_lang_prefs(None);
    let tag_display_map =
        steam_api::translate_tags_for_display(&filters.launcher_blocked_tags, steam_lang);
    let quota_notice = crate::reminders::latest_event().map(|ev| {
        serde_json::json!({
            "seq": ev.seq,
            "entityId": ev.entity_id,
            "displayName": ev.display_name,
            "kind": ev.kind,
            "value": ev.value,
            "level": ev.level,
            "remainingSeconds": ev.remaining_seconds,
            "atMs": ev.at_ms,
        })
    });
    serde_json::json!({
        "online": true,
        "port": crate::profile::api_port(),
        "serverVersion": "1.2.0",
        "revision": filters_revision(&filters),
        "stateRevision": db::get_state_revision(),
        "primaryLanguage": primary_lang,
        "steamLanguage": steam_lang,
        "tagDisplayMap": tag_display_map,
        "antiCheatActive": anti_cheat.is_active,
        "antiCheatMode": anti_cheat.mode,
        "sites": sites_json,
        "focusFilters": proxy::focus_filters_json_value(&filters),
        "extensionUpdate": extension_update_status_json(),
        "adultFilter": crate::adult::status_json(),
        "quotaNotice": quota_notice,
        "nowUtc": now,
    })
}

/// Browser-extension self-update hints read by `background.js`:
/// newest packaged version, whether auto-update is on, and a nonce bumped by
/// "Atualizar agora" in the app settings.
pub fn extension_update_status_json() -> serde_json::Value {
    serde_json::json!({
        "latestVersion": latest_extension_version_cached().unwrap_or_default(),
        "autoUpdate": extension_auto_update_enabled(),
        "requestNonce": db::get_config("ext_update_request_nonce").unwrap_or_default(),
        "firefoxLatestVersion": crate::firefox_updates::latest_firefox_version().unwrap_or_default(),
    })
}

pub fn extension_auto_update_enabled() -> bool {
    db::get_config("ext_auto_update").map_or(true, |v| v != "false")
}

pub fn set_extension_auto_update(enabled: bool) {
    let _ = db::set_config("ext_auto_update", if enabled { "true" } else { "false" });
    let _ = db::bump_state_revision();
}

pub fn request_extension_update_now() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .to_string();
    let _ = db::set_config("ext_update_request_nonce", &nonce);
    let _ = db::bump_state_revision();
}

static LATEST_EXT_VERSION: parking_lot::Mutex<Option<(std::path::PathBuf, std::time::SystemTime, String)>> =
    parking_lot::Mutex::new(None);

/// Version of the CRX served at `/extension/chronos.crx`, cached by file mtime
/// (`/api/status` is polled every 1.5s).
pub fn latest_extension_version_cached() -> Option<String> {
    let path = find_chromium_extension_crx()?;
    let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok()?;
    let mut guard = LATEST_EXT_VERSION.lock();
    if let Some((p, t, v)) = guard.as_ref() {
        if *p == path && *t == mtime {
            return Some(v.clone());
        }
    }
    let v = crx_manifest_version(&path)?;
    *guard = Some((path, mtime, v.clone()));
    Some(v)
}

fn filters_revision(f: &db::FocusFilters) -> String {
    let mem_rev = FILTER_REVISION.load(Ordering::Relaxed);
    let db_rev = db::get_state_revision();
    let anti_cheat = engine::get_anti_cheat_state();
    let ac_flag: u8 = if anti_cheat.is_active { 1 } else { 0 };
    let lang = db::get_primary_language();
    let theme_mode = db::get_theme_mode();
    let ui_style = db::get_ui_style();
    let json = proxy::focus_filters_json_value(f).to_string();
    let mut hash: u32 = 2166136261;
    for b in json
        .bytes()
        .chain(lang.bytes())
        .chain(theme_mode.bytes())
        .chain(ui_style.bytes())
        .chain(anti_cheat.mode.bytes())
        .chain(std::iter::once(ac_flag))
    {
        hash ^= b as u32;
        hash = hash.wrapping_mul(16777619);
    }
    format!("{mem_rev}:{db_rev}:{ac_flag}:{hash}")
}

/// Streams real-time SSE `chronos_update` events whenever in-memory or SQLite revision advances.
pub async fn write_sse_stream<W: AsyncWrite + Unpin>(writer: &mut W) -> Result<(), String> {
    write_sse_stream_with_origin(writer, None).await
}

/// Streams real-time SSE `chronos_update` events, echoing `Access-Control-Allow-Origin` only for
/// an already-validated origin (never `*`).
pub async fn write_sse_stream_with_origin<W: AsyncWrite + Unpin>(
    writer: &mut W,
    allowed_origin: Option<&str>,
) -> Result<(), String> {
    let mut head = String::from(
        "HTTP/1.1 200 OK\r\n\
         Content-Type: text/event-stream; charset=utf-8\r\n\
         Cache-Control: no-cache, no-store, must-revalidate\r\n\
         Connection: keep-alive\r\n",
    );
    if let Some(origin) = allowed_origin {
        head.push_str(&format!("Access-Control-Allow-Origin: {origin}\r\nVary: Origin\r\n"));
    }
    head.push_str("\r\n");
    writer
        .write_all(head.as_bytes())
        .await
        .map_err(|e| format!("SSE header write failed: {e}"))?;
    let _ = writer.flush().await;

    let mut rx = subscribe_state_events();
    let mut last_rev = filters_revision(&db::get_focus_filters());
    let init_payload = build_focus_filters_envelope(&db::get_focus_filters()).to_string();
    let init_event = format!("event: chronos_update\ndata: {init_payload}\n\n");
    if writer.write_all(init_event.as_bytes()).await.is_err() {
        return Ok(());
    }
    let _ = writer.flush().await;

    let mut keepalive_ticks: u32 = 0;
    loop {
        match tokio::time::timeout(Duration::from_millis(250), rx.recv()).await {
            Ok(Ok(_)) | Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {
                let filters = db::get_focus_filters();
                last_rev = filters_revision(&filters);
                let payload = build_focus_filters_envelope(&filters).to_string();
                let msg = format!("event: chronos_update\ndata: {payload}\n\n");
                if writer.write_all(msg.as_bytes()).await.is_err() {
                    break;
                }
                let _ = writer.flush().await;
                keepalive_ticks = 0;
            }
            Ok(Err(tokio::sync::broadcast::error::RecvError::Closed)) => break,
            Err(_) => {
                let filters = db::get_focus_filters();
                let current_rev = filters_revision(&filters);
                if current_rev != last_rev {
                    last_rev = current_rev;
                    launchers::invalidate_launcher_caches();
                    watchdog_notify().notify_waiters();
                    let payload = build_focus_filters_envelope(&filters).to_string();
                    let msg = format!("event: chronos_update\ndata: {payload}\n\n");
                    if writer.write_all(msg.as_bytes()).await.is_err() {
                        break;
                    }
                    let _ = writer.flush().await;
                    keepalive_ticks = 0;
                } else {
                    keepalive_ticks += 1;
                    if keepalive_ticks >= 60 {
                        keepalive_ticks = 0;
                        if writer.write_all(b": keepalive\n\n").await.is_err() {
                            break;
                        }
                        let _ = writer.flush().await;
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn format_minutes(seconds: i64) -> String {
    let h = seconds / 3600;
    let m = (seconds % 3600) / 60;
    if h > 0 {
        if m > 0 {
            format!("{h}h {m}m")
        } else {
            format!("{h}h")
        }
    } else {
        format!("{m}m")
    }
}

#[cfg(target_os = "linux")]
fn extract_host_from_url_str(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let without_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed);
    let host_port = without_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let host = host_port.split(':').next().unwrap_or("");
    let clean = host.trim().trim_start_matches("www.");
    if clean.contains('.') && !clean.contains(char::is_whitespace) {
        clean.to_string()
    } else {
        String::new()
    }
}

#[cfg(target_os = "linux")]
fn format_local_hhmm(ts: i64) -> Option<String> {
    if ts <= 0 {
        return None;
    }
    let s = crate::locked_tz::format_local(ts, "%H:%M");
    (!s.is_empty()).then_some(s)
}

/// Block page in the app language (texts translated by `i18n::localize_html`).
#[cfg(target_os = "linux")]
#[allow(clippy::too_many_arguments)]
fn render_blocked_html(
    display_name: &str,
    entity_id: &str,
    original_url: &str,
    daily_quota_text: &str,
    emergency_tokens: i64,
    custom_reason: Option<&str>,
    same_origin_api: bool,
    attempts_today: i64,
    is_completely_blocked: bool,
    is_guardian_managed: bool,
    rule_name: Option<&str>,
) -> String {
    render_blocked_html_with_focus(
        display_name,
        entity_id,
        original_url,
        daily_quota_text,
        emergency_tokens,
        custom_reason,
        same_origin_api,
        attempts_today,
        is_completely_blocked,
        is_guardian_managed,
        rule_name,
        false,
        None,
    )
}

#[cfg(target_os = "linux")]
#[allow(clippy::too_many_arguments)]
fn render_blocked_html_with_focus(
    display_name: &str,
    entity_id: &str,
    original_url: &str,
    daily_quota_text: &str,
    emergency_tokens: i64,
    custom_reason: Option<&str>,
    same_origin_api: bool,
    attempts_today: i64,
    is_completely_blocked: bool,
    is_guardian_managed: bool,
    rule_name: Option<&str>,
    is_focus_block: bool,
    focus_end_hhmm: Option<&str>,
) -> String {
    let reason = custom_reason.map(|r| {
        if r.eq_ignore_ascii_case("focus") {
            r.to_string()
        } else {
            crate::i18n::tr_msg(r)
        }
    });
    crate::i18n::localize_html(&render_blocked_html_pt_with_focus(
        display_name,
        entity_id,
        original_url,
        daily_quota_text,
        emergency_tokens,
        reason.as_deref(),
        same_origin_api,
        attempts_today,
        is_completely_blocked,
        is_guardian_managed,
        rule_name,
        cfg!(target_os = "android"),
        is_focus_block,
        focus_end_hhmm,
    ))
}

#[cfg(target_os = "linux")]
#[allow(clippy::too_many_arguments)]
fn render_blocked_html_pt(
    display_name: &str,
    entity_id: &str,
    original_url: &str,
    daily_quota_text: &str,
    emergency_tokens: i64,
    custom_reason: Option<&str>,
    same_origin_api: bool,
    attempts_today: i64,
    is_completely_blocked: bool,
    is_guardian_managed: bool,
    rule_name: Option<&str>,
) -> String {
    render_blocked_html_pt_for_platform(
        display_name,
        entity_id,
        original_url,
        daily_quota_text,
        emergency_tokens,
        custom_reason,
        same_origin_api,
        attempts_today,
        is_completely_blocked,
        is_guardian_managed,
        rule_name,
        cfg!(target_os = "android"),
    )
}

#[cfg(target_os = "linux")]
fn filter_guard_notice_html(safe_name: &str, is_android: bool) -> String {
    if is_android {
        r#"<div class="token-section" style="border-color:rgba(255,255,255,0.1);background:rgba(255,255,255,0.03);">
      <div class="token-text" style="color:#8b949e;margin-bottom:0;">Abra este serviço em um navegador compatível com a extensão do Chronos ou no <strong>Navegador focado</strong> (ou desative todos os filtros do serviço para liberar aqui).</div>
    </div>"#
            .to_string()
    } else {
        format!(
            r#"<div class="token-section" style="border-color:rgba(255,255,255,0.1);background:rgba(255,255,255,0.03);">
      <div class="token-text" style="color:#8b949e;margin-bottom:0;">Para abrir {safe_name}, use um navegador com a extensão do Chronos (Chrome, Edge, Firefox…) ou desative os filtros do serviço para liberar aqui.</div>
    </div>"#
        )
    }
}

#[cfg(target_os = "linux")]
fn render_neutral_html() -> String {
    crate::i18n::localize_html(
        r#"<!DOCTYPE html>
<html lang="pt-BR">
<head>
  <meta charset="UTF-8">
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <title>Aba Segura - Chronos</title>
  <style>
    * { box-sizing: border-box; margin: 0; padding: 0; }
    body { background: radial-gradient(circle at 50% 20%, #1a1e24 0%, #0d1117 80%, #080a0d 100%); color: #e6edf3; font-family: system-ui, -apple-system, sans-serif; min-height: 100vh; display: flex; align-items: center; justify-content: center; padding: 24px; }
    .container { max-width: 520px; width: 100%; background: rgba(22, 27, 34, 0.85); border: 1px solid rgba(255, 255, 255, 0.12); border-radius: 20px; padding: 40px 32px; text-align: center; box-shadow: 0 20px 50px rgba(0, 0, 0, 0.6); }
    h1 { font-size: 24px; font-weight: 800; color: #fff; margin-bottom: 12px; }
    p { font-size: 15px; color: #8b949e; line-height: 1.6; }
  </style>
</head>
<body>
  <div class="container">
    <h1>Você saiu da página bloqueada</h1>
    <p>Não havia uma página anterior nesta aba. Você pode fechar esta guia ou digitar outro endereço na barra do navegador.</p>
  </div>
</body>
</html>"#,
    )
}

#[cfg(any(target_os = "linux", test))]
fn html_escape_breath(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn render_breath_html(
    entity_id: &str,
    display_name: &str,
    secs: i64,
    original_url: &str,
) -> String {
    let clamped_secs = secs.clamp(1, 60);
    let clean_name = if display_name.trim().is_empty() {
        if entity_id.trim().is_empty() {
            "este site"
        } else {
            entity_id.trim()
        }
    } else {
        display_name.trim()
    };
    let safe_url = if is_safe_http_url(original_url) {
        original_url.trim()
    } else {
        ""
    };
    let safe_name_html = html_escape_breath(clean_name);
    let js_entity = json_for_script(entity_id.trim());
    let js_name = json_for_script(clean_name);
    let js_url = json_for_script(safe_url);

    format!(
        r#"<!DOCTYPE html>
<html lang="pt-BR">
<head>
  <meta charset="UTF-8">
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <title>Chronos Focus — Respiro</title>
  <style>
    :root {{
      color-scheme: dark;
      --bg: #0f1115;
      --card: #1b1e23;
      --border: #2d3748;
      --text: #f8fafc;
      --muted: #94a3b8;
      --warn: #ffb300;
      --primary: #64ffda;
    }}
    * {{ box-sizing: border-box; margin: 0; padding: 0; }}
    body {{
      min-height: 100vh;
      background: var(--bg);
      color: var(--text);
      font-family: system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
      display: flex;
      align-items: center;
      justify-content: center;
      padding: 24px;
    }}
    .card {{
      width: 100%;
      max-width: 520px;
      background: var(--card);
      border: 1px solid var(--border);
      border-radius: 18px;
      padding: 36px 28px;
      text-align: center;
      box-shadow: 0 20px 50px rgba(0, 0, 0, 0.45);
    }}
    .badge {{
      display: inline-block;
      padding: 5px 14px;
      border-radius: 999px;
      font-size: 12px;
      font-weight: 800;
      letter-spacing: 0.08em;
      color: var(--warn);
      background: rgba(255, 179, 0, 0.14);
      border: 1px solid rgba(255, 179, 0, 0.45);
      margin-bottom: 18px;
    }}
    .countdown {{
      font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
      font-size: 56px;
      font-weight: 900;
      color: var(--warn);
      margin-bottom: 16px;
    }}
    h1 {{
      font-size: 24px;
      line-height: 1.3;
      margin-bottom: 10px;
      color: var(--text);
    }}
    .subtitle {{
      font-size: 14px;
      color: var(--muted);
      margin-bottom: 28px;
    }}
    .actions {{
      display: flex;
      gap: 12px;
      justify-content: center;
      flex-wrap: wrap;
    }}
    button {{
      border-radius: 10px;
      padding: 12px 22px;
      font-size: 15px;
      font-weight: 700;
      cursor: pointer;
      border: 1px solid transparent;
      transition: opacity 0.15s ease, transform 0.1s ease;
    }}
    button:active:not(:disabled) {{ transform: scale(0.98); }}
    .btn-give-up {{
      background: var(--primary);
      color: #0b1116;
    }}
    .btn-open {{
      background: transparent;
      color: var(--text);
      border-color: var(--border);
    }}
    .btn-open:disabled {{
      opacity: 0.45;
      cursor: not-allowed;
    }}
    .error {{
      margin-top: 16px;
      font-size: 13px;
      color: #f87171;
    }}
  </style>
</head>
<body>
  <main class="card">
    <div id="breath-badge" class="badge">RESPIRO</div>
    <div id="breath-countdown" class="countdown">{clamped_secs}s</div>
    <h1 id="breath-question">Ainda quer abrir {safe_name_html}?</h1>
    <p id="breath-subtitle" class="subtitle">Janela de graça de 10 min após abrir.</p>
    <div class="actions">
      <button id="btn-give-up" class="btn-give-up" type="button">Desistir</button>
      <button id="btn-open" class="btn-open" type="button" disabled>Abrir ({clamped_secs})</button>
    </div>
    <p id="breath-error" class="error" hidden></p>
  </main>
  <script>
    (function () {{
      const entityId = {js_entity};
      const displayName = {js_name};
      const targetUrl = {js_url};
      const totalSecs = {clamped_secs};
      let remaining = totalSecs;
      let done = false;

      const countdownEl = document.getElementById('breath-countdown');
      const giveUpBtn = document.getElementById('btn-give-up');
      const openBtn = document.getElementById('btn-open');
      const errorEl = document.getElementById('breath-error');

      function renderCountdown() {{
        if (countdownEl) countdownEl.textContent = remaining + 's';
        if (openBtn) {{
          openBtn.disabled = remaining > 0 || done;
          openBtn.textContent = remaining > 0 ? 'Abrir (' + remaining + ')' : 'Abrir';
        }}
      }}

      function showError(msg) {{
        if (errorEl) {{
          errorEl.textContent = msg || 'Não foi possível concluir o respiro. Tente novamente.';
          errorEl.hidden = false;
        }}
      }}

      renderCountdown();

      let deadlineMs = Date.now() + totalSecs * 1000 + 250;
      const timer = setInterval(function () {{
        remaining = Math.max(0, Math.ceil((deadlineMs - Date.now()) / 1000));
        renderCountdown();
        if (remaining <= 0) {{
          clearInterval(timer);
        }}
      }}, 250);

      if (entityId) {{
        fetch('/api/breath/start', {{
          method: 'POST',
          headers: {{ 'Content-Type': 'application/json' }},
          body: JSON.stringify({{ entityId: entityId, entity: targetUrl || displayName }})
        }})
          .then(function () {{
            deadlineMs = Math.max(deadlineMs, Date.now() + totalSecs * 1000 + 250);
          }})
          .catch(function () {{}});
      }}

      if (giveUpBtn) {{
        giveUpBtn.addEventListener('click', async function () {{
          if (done) return;
          done = true;
          clearInterval(timer);
          giveUpBtn.disabled = true;
          if (openBtn) openBtn.disabled = true;
          try {{
            if (entityId) {{
              await fetch('/api/breath/give-up', {{
                method: 'POST',
                headers: {{ 'Content-Type': 'application/json' }},
                body: JSON.stringify({{ entityId: entityId, entity: targetUrl || displayName }})
              }});
            }}
          }} catch (_) {{}}
          window.location.replace('about:blank');
        }});
      }}

      if (openBtn) {{
        openBtn.addEventListener('click', async function () {{
          if (done || remaining > 0) return;
          done = true;
          clearInterval(timer);
          openBtn.disabled = true;
          if (giveUpBtn) giveUpBtn.disabled = true;
          if (errorEl) {{
            errorEl.hidden = true;
            errorEl.textContent = '';
          }}
          const failOpen = function (msg) {{
            done = false;
            renderCountdown();
            if (giveUpBtn) giveUpBtn.disabled = false;
            showError(msg);
          }};
          try {{
            const resp = await fetch('/api/breath/complete', {{
              method: 'POST',
              headers: {{ 'Content-Type': 'application/json' }},
              body: JSON.stringify({{ entityId: entityId, entity: targetUrl || displayName }})
            }});
            const data = resp.ok ? await resp.json() : null;
            if (!data || data.success !== true) {{
              failOpen((data && data.message) || '');
              return;
            }}
            if (targetUrl && /^https?:\/\//i.test(targetUrl)) {{
              window.location.replace(targetUrl);
            }}
          }} catch (_) {{
            failOpen('');
          }}
        }});
      }}
    }})();
  </script>
</body>
</html>"#
    )
}

#[cfg(target_os = "linux")]
#[allow(clippy::too_many_arguments)]
fn render_blocked_html_pt_for_platform(
    display_name: &str,
    entity_id: &str,
    original_url: &str,
    daily_quota_text: &str,
    emergency_tokens: i64,
    custom_reason: Option<&str>,
    same_origin_api: bool,
    attempts_today: i64,
    is_completely_blocked: bool,
    is_guardian_managed: bool,
    rule_name: Option<&str>,
    is_android: bool,
) -> String {
    render_blocked_html_pt_with_focus(
        display_name,
        entity_id,
        original_url,
        daily_quota_text,
        emergency_tokens,
        custom_reason,
        same_origin_api,
        attempts_today,
        is_completely_blocked,
        is_guardian_managed,
        rule_name,
        is_android,
        false,
        None,
    )
}

#[cfg(target_os = "linux")]
#[allow(clippy::too_many_arguments)]
fn render_blocked_html_pt_with_focus(
    display_name: &str,
    entity_id: &str,
    original_url: &str,
    daily_quota_text: &str,
    emergency_tokens: i64,
    custom_reason: Option<&str>,
    same_origin_api: bool,
    attempts_today: i64,
    is_completely_blocked: bool,
    is_guardian_managed: bool,
    rule_name: Option<&str>,
    is_android: bool,
    is_focus_block: bool,
    focus_end_hhmm: Option<&str>,
) -> String {
    let safe_name = html_escape(display_name);
    let safe_quota = html_escape(daily_quota_text);
    let safe_rule = rule_name
        .map(str::trim)
        .filter(|r| !r.is_empty() && !r.eq_ignore_ascii_case(display_name.trim()))
        .map(html_escape);
    let is_filter_guard = entity_id == "filter_guard"
        || custom_reason.is_some_and(|r| r.eq_ignore_ascii_case(crate::filter_guard::REASON_FILTER_UNSUPPORTED));
    let is_adult_block = entity_id == "adult_filter";
    let is_focus = !is_filter_guard
        && !is_adult_block
        && entity_id != "launcher_filter"
        && (is_focus_block || custom_reason.is_some_and(|r| r.eq_ignore_ascii_case("focus")));
    let is_launcher_block = !is_filter_guard
        && !is_adult_block
        && !is_focus
        && (entity_id == "launcher_filter" || custom_reason.is_some());
    let badge_text = if is_filter_guard {
        "Filtro Sem Suporte"
    } else if is_adult_block {
        "Filtro de Conteúdo Adulto"
    } else if is_launcher_block {
        "Filtro de Jogos & Launchers"
    } else if is_focus {
        "Modo Foco (Pomodoro)"
    } else if is_completely_blocked {
        "Bloqueio Total"
    } else {
        "Limite de Tempo Esgotado"
    };
    let headline_text = if is_filter_guard {
        "Filtro Sem Suporte Neste Navegador"
    } else if is_adult_block {
        "Conteúdo Adulto Bloqueado"
    } else if is_launcher_block {
        "Conteúdo de Jogo Bloqueado"
    } else {
        "Site Indisponível"
    };
    let reason_html = if is_filter_guard {
        format!(
            r#"O filtro do <span class="site-target">{safe_name}</span> está ligado. Use o {safe_name} no navegador com a extensão do Chronos — <strong>filtro sem suporte neste navegador</strong>."#
        )
    } else if is_adult_block {
        let safe_reason = html_escape(custom_reason.unwrap_or("Conteúdo adulto").trim());
        format!(r#"Esta página foi bloqueada pelo filtro de conteúdo adulto: <strong>{safe_reason}</strong>."#)
    } else if is_focus {
        format!(
            r#"O site <span class="site-target">{safe_name}</span> fica bloqueado até o fim do foco."#
        )
    } else if let Some(r) = custom_reason.filter(|s| !s.trim().is_empty()) {
        let safe_reason = html_escape(r.trim());
        format!(
            r#"O conteúdo <span class="site-target">{safe_name}</span> (loja, página do jogo, guias, discussões ou artworks) foi bloqueado: <strong>{safe_reason}</strong>."#
        )
    } else if is_completely_blocked {
        format!(
            r#"O site <span class="site-target">{safe_name}</span> está em bloqueio total."#
        )
    } else {
        format!(
            r#"O site <span class="site-target">{safe_name}</span> não está disponível pois o seu tempo de tela diário acabou."#
        )
    };
    let js_url = json_for_script(original_url);
    let js_entity = json_for_script(entity_id);
    let js_name = json_for_script(display_name);

    let info_rows_html = if is_filter_guard {
        r#"<div class="info-row"><span class="info-label">Motivo:</span><span class="info-value">Filtro sem suporte neste navegador</span></div>
      <div class="info-row"><span class="info-label">Status de segurança:</span><span class="info-value" style="color:#3fb950;">Proteção de Filtro Ativa pelo Chronos</span></div>"#
            .to_string()
    } else if is_launcher_block {
        format!(
            r#"<div class="info-row"><span class="info-label">Regra ativa:</span><span class="info-value">{safe_quota}</span></div>
      <div class="info-row"><span class="info-label">Status de segurança:</span><span class="info-value" style="color:#3fb950;">Bloqueio Ativo pelo Chronos</span></div>"#
        )
    } else {
        let rule_row = if !is_adult_block {
            safe_rule
                .as_deref()
                .map(|r| format!(r#"<div class="info-row"><span class="info-label">Regra ativa:</span><span class="info-value">{r}</span></div>"#))
                .unwrap_or_default()
        } else {
            String::new()
        };
        let attempts_row = if attempts_today > 0 {
            format!(
                r#"<div class="info-row"><span class="info-label">Tentativas hoje:</span><span class="info-value" style="color:#ff7b72;">Você tentou abrir {safe_name} {attempts_today}× hoje</span></div>"#
            )
        } else {
            String::new()
        };
        if is_completely_blocked && !is_focus {
            format!(
                r#"{rule_row}{attempts_row}
      <div class="info-row"><span class="info-label">Status de segurança:</span><span class="info-value" style="color:#3fb950;">Bloqueio Ativo pelo Chronos</span></div>"#
            )
        } else {
            let release_text = if is_focus {
                focus_end_hhmm
                    .filter(|s| !s.is_empty())
                    .map(|h| format!("{} (fim do foco)", html_escape(h)))
                    .unwrap_or_else(|| "Fim do foco".to_string())
            } else {
                "Amanhã à meia-noite (00:00)".to_string()
            };
            format!(
                r#"{rule_row}<div class="info-row"><span class="info-label">Tempo de tela diário:</span><span class="info-value">{safe_quota}</span></div>
      {attempts_row}
      <div class="info-row"><span class="info-label">Próxima liberação:</span><span class="info-value">{release_text}</span></div>
      <div class="info-row"><span class="info-label">Status de segurança:</span><span class="info-value" style="color:#3fb950;">Bloqueio Ativo pelo Chronos</span></div>"#
            )
        }
    };

    let token_block = if is_filter_guard {
        filter_guard_notice_html(&safe_name, is_android)
    } else if is_adult_block {
        r#"<div class="token-section" style="border-color:rgba(255,255,255,0.1);background:rgba(255,255,255,0.03);">
      <div class="token-text" style="color:#8b949e;margin-bottom:0;">Tokens de emergência não liberam conteúdo adulto. Se esta página foi bloqueada por engano, adicione-a às <strong>Exceções</strong> do Filtro de Conteúdo Adulto (Anti-Burla deve estar desativado).</div>
    </div>"#
            .to_string()
    } else if is_launcher_block {
        r#"<div class="token-section" style="border-color:rgba(255,255,255,0.1);background:rgba(255,255,255,0.03);">
      <div class="token-text" style="color:#8b949e;margin-bottom:0;">Para liberar este conteúdo, remova a tag ou nome correspondente nas configurações de <strong>Launchers & Jogos</strong> (Anti-Burla deve estar desativado).</div>
    </div>"#
            .to_string()
    } else if is_focus {
        r#"<div class="token-section" style="border-color:rgba(255,255,255,0.1);background:rgba(255,255,255,0.03);">
      <div class="token-text" style="color:#8b949e;margin-bottom:0;">Durante o Modo Foco (Pomodoro), tokens de emergência não liberam este site.</div>
    </div>"#
            .to_string()
    } else if is_guardian_managed {
        r#"<div class="token-section" style="border-color:rgba(255,255,255,0.1);background:rgba(255,255,255,0.03);">
      <div class="token-text" style="color:#8b949e;margin-bottom:0;">Regras do responsável não aceitam token de emergência.</div>
    </div>"#
            .to_string()
    } else if is_completely_blocked {
        r#"<div class="token-section" style="border-color:rgba(255,255,255,0.1);background:rgba(255,255,255,0.03);">
      <div class="token-text" style="color:#8b949e;margin-bottom:0;">Esta regra está em bloqueio total e não pode usar token de emergência.</div>
    </div>"#
            .to_string()
    } else if emergency_tokens > 0 {
        format!(
            r#"<div class="token-section">
      <div class="token-text">Você possui <strong>{emergency_tokens} token(s)</strong> de emergência disponíveis este mês.</div>
      <button id="btn-token" class="btn-token" onclick="consumeToken()">Usar Token de Emergência (+1h)</button>
      <div id="status-msg" class="status-msg"></div>
    </div>"#
        )
    } else {
        r#"<div class="token-section" style="border-color:rgba(255,255,255,0.1);background:rgba(255,255,255,0.03);">
      <div class="token-text" style="color:#8b949e;margin-bottom:0;">Nenhum token de emergência restante para este mês.</div>
    </div>"#
            .to_string()
    };

    let api_prefix = if same_origin_api { "/__chronos_api__" } else { "/api" };
    let poll_script = if is_filter_guard {
        r#"setInterval(async () => {
      try {
        const res = await fetch('/api/check?from=blockpage&entity=filter_guard&url=' + encodeURIComponent(originalUrl || displayName));
        const data = await res.json();
        if (data && data.blocked === false && originalUrl && originalUrl.startsWith('http')) {
          window.location.href = originalUrl;
        }
      } catch (_) {}
    }, 5000);"#
            .to_string()
    } else if is_launcher_block {
        format!(
            r#"setInterval(async () => {{
      try {{
        const res = await fetch('{api_prefix}/launchers/resolve', {{
          method: 'POST',
          headers: {{ 'Content-Type': 'application/json' }},
          body: JSON.stringify({{ items: [{{ id: 'self', url: originalUrl, title: displayName }}] }})
        }});
        const data = await res.json();
        const item = data && Array.isArray(data.results) ? data.results[0] : null;
        if (item && item.blocked === false && originalUrl && originalUrl.startsWith('http')) {{
          window.location.href = originalUrl;
        }}
      }} catch (_) {{}}
    }}, 5000);"#
        )
    } else {
        r#"setInterval(async () => {
      try {
        const res = await fetch('/api/check?from=blockpage&url=' + encodeURIComponent(originalUrl || entityId));
        const data = await res.json();
        if (data && data.blocked === false && originalUrl && originalUrl.startsWith('http')) {
          window.location.href = originalUrl;
        }
      } catch (_) {}
    }, 5000);"#
            .to_string()
    };

    format!(
        r#"<!DOCTYPE html>
<html lang="pt-BR">
<head>
  <meta charset="UTF-8">
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <title>{headline_text} - Chronos</title>
  <style>
    * {{ box-sizing: border-box; margin: 0; padding: 0; }}
    body {{ background: radial-gradient(circle at 50% 20%, #1a1e24 0%, #0d1117 80%, #080a0d 100%); color: #e6edf3; font-family: system-ui, -apple-system, sans-serif; min-height: 100vh; display: flex; flex-direction: column; align-items: center; justify-content: center; padding: 24px; line-height: 1.5; }}
    .container {{ max-width: 620px; width: 100%; background: rgba(22, 27, 34, 0.85); border: 1px solid rgba(248, 81, 73, 0.35); border-radius: 20px; padding: 44px 36px; text-align: center; box-shadow: 0 20px 50px rgba(0, 0, 0, 0.6); }}
    .badge {{ display: inline-block; background: rgba(248, 81, 73, 0.2); color: #ff7b72; font-size: 12px; font-weight: 700; letter-spacing: 1.2px; text-transform: uppercase; padding: 6px 14px; border-radius: 20px; border: 1px solid rgba(248, 81, 73, 0.4); margin-bottom: 16px; }}
    h1 {{ font-size: 28px; font-weight: 800; color: #fff; margin-bottom: 12px; }}
    .site-target {{ color: #f85149; font-weight: 800; }}
    p.message {{ font-size: 16px; color: #8b949e; margin-bottom: 28px; }}
    .card-info {{ background: rgba(13, 17, 23, 0.7); border: 1px solid rgba(255,255,255,0.08); border-radius: 14px; padding: 18px 20px; margin-bottom: 28px; text-align: left; }}
    .info-row {{ display: flex; justify-content: space-between; padding: 8px 0; border-bottom: 1px solid rgba(255,255,255,0.05); font-size: 14px; }}
    .info-row:last-child {{ border-bottom: none; }}
    .info-label {{ color: #8b949e; }}
    .info-value {{ font-weight: 600; color: #e6edf3; }}
    .token-section {{ background: rgba(210, 153, 34, 0.1); border: 1px solid rgba(210, 153, 34, 0.3); border-radius: 14px; padding: 18px 20px; margin-bottom: 26px; }}
    .token-text {{ font-size: 14px; color: #d29922; margin-bottom: 12px; font-weight: 500; }}
    .btn-token {{ background: linear-gradient(135deg, #d29922 0%, #b07d12 100%); color: #000; font-size: 14px; font-weight: 700; border: none; padding: 12px 24px; border-radius: 10px; cursor: pointer; }}
    .status-msg {{ margin-top: 10px; font-size: 13px; font-weight: 600; display: none; }}
    .footer {{ margin-top: 24px; font-size: 12px; color: #484f58; }}
    .btn-back {{ display: inline-block; margin-bottom: 22px; background: transparent; color: #e6edf3; font-size: 15px; font-weight: 700; border: 1px solid rgba(255,255,255,0.25); padding: 11px 26px; border-radius: 10px; cursor: pointer; }}
  </style>
</head>
<body>
  <div class="container">
    <div class="badge">{badge_text}</div>
    <h1>{headline_text}</h1>
    <p class="message">{reason_html}</p>
    <div class="card-info">
      {info_rows_html}
    </div>
    <button id="btn-back" class="btn-back" onclick="chronosGoBack()">← Voltar</button>
    {token_block}
    <div class="footer">Chronos Focus Engine • Offline-first Productivity Guard</div>
  </div>
  <script>
    const originalUrl = {js_url};
    const entityId = {js_entity};
    const displayName = {js_name};
    const isFilterGuard = {is_filter_guard};
    // BLOCK-PAGE: "Voltar" leva à página anterior ao site bloqueado com 1 toque (sem página vazia).
    (function () {{
      var KEY = 'chronosBlockedLeftAt';
      var isReload = false;
      var leavingBack = false;
      var currentTarget = originalUrl || entityId;
      try {{
        var nav = performance.getEntriesByType('navigation')[0];
        isReload = !!nav && nav.type === 'reload';
      }} catch (_) {{}}
      function leaveGuardWithoutHistory() {{
        leavingBack = true;
        try {{ window.close(); }} catch (_) {{}}
        try {{ window.location.replace('/neutral'); }} catch (_) {{}}
      }}
      function leaveToPrevious(steps) {{
        if (history.length > steps) {{
          leavingBack = true;
          history.go(-steps);
          return;
        }}
        if (isFilterGuard) {{
          leaveGuardWithoutHistory();
        }}
      }}
      // via=nav: o Chronos levou a aba do site para cá (o site ficou no histórico): pula os dois.
      var viaNav = /[?&]via=nav(&|$)/.test(location.search);
      window.chronosGoBack = function () {{
        try {{ sessionStorage.removeItem(KEY); }} catch (_) {{}}
        leaveToPrevious(viaNav ? 2 : 1);
      }};
      try {{
        var rawLeft = sessionStorage.getItem(KEY);
        if (rawLeft) {{
          sessionStorage.removeItem(KEY);
          var parsedLeft = JSON.parse(rawLeft);
          var leftAt = Number(parsedLeft && parsedLeft.at ? parsedLeft.at : 0);
          var leftTarget = (parsedLeft && parsedLeft.target) || '';
          var fromBlockPage = document.referrer && document.referrer.indexOf(location.origin + '/blocked') === 0;
          if (!isReload && !fromBlockPage && leftAt && Date.now() - leftAt < 5000 && (!leftTarget || leftTarget === currentTarget)) {{
            leaveToPrevious(viaNav ? 2 : 1);
          }}
        }}
      }} catch (_) {{}}
      window.addEventListener('pagehide', function () {{
        if (leavingBack) return;
        try {{ sessionStorage.setItem(KEY, JSON.stringify({{ at: Date.now(), target: currentTarget }})); }} catch (_) {{}}
      }});
    }})();
    async function consumeToken() {{
      const btn = document.getElementById('btn-token');
      const status = document.getElementById('status-msg');
      if (!btn) return;
      btn.disabled = true;
      btn.innerText = 'Ativando token...';
      try {{
        const resp = await fetch('/api/emergency-token?entityId=' + encodeURIComponent(entityId), {{ method: 'POST' }});
        const data = await resp.json();
        if (data.success) {{
          if (status) {{ status.style.display = 'block'; status.style.color = '#3fb950'; status.innerText = '✓ Token ativado! Retornando ao site...'; }}
          setTimeout(() => {{
            if (originalUrl && originalUrl.startsWith('http')) window.location.href = originalUrl;
            else window.location.reload();
          }}, 1200);
        }} else {{
          btn.disabled = false;
          btn.innerText = 'Usar Token de Emergência (+1h)';
          if (status) {{ status.style.display = 'block'; status.style.color = '#f85149'; status.innerText = data.message || 'Falha ao ativar token.'; }}
        }}
      }} catch (_) {{ btn.disabled = false; }}
    }}
    {poll_script}
  </script>
</body>
</html>"#
    )
}

#[cfg(target_os = "linux")]
pub(crate) fn render_launcher_blocked_html(
    title: &str,
    reason: &str,
    original_url: &str,
    same_origin_api: bool,
) -> String {
    render_blocked_html(
        title,
        "launcher_filter",
        original_url,
        "Filtro de Conteúdo (Steam API / Launchers)",
        0,
        Some(reason),
        same_origin_api,
        0,
        false,
        false,
        None,
    )
}

/// Public URL Chromium policies use to self-update the force-installed extension.
/// Chromium's extension updater fetches over the network stack, which cannot read
/// `file://` update manifests or CRX codebases, so they are served over loopback HTTP.
pub const EXTENSION_UPDATE_URL: &str = "http://127.0.0.1:4545/extension/update.xml";
pub const CHROMIUM_EXTENSION_ID: &str = "jmbcpjljbgjabggbblfajojeahficjgi";

fn chromium_extension_crx_candidates() -> [std::path::PathBuf; 3] {
    [
        std::path::PathBuf::from("/usr/local/share/chronos/chronos.crx"),
        crate::profile::data_dir().join("guard/build/chronos.crx"),
        crate::profile::data_dir().join("chronos_extension.crx"),
    ]
}

fn find_chromium_extension_crx_in(candidates: &[std::path::PathBuf]) -> Option<std::path::PathBuf> {
    candidates
        .iter()
        .filter(|p| p.is_file())
        .max_by_key(|p| {
            crx_manifest_version(p)
                .map(|v| version_sort_key(&v))
                .unwrap_or_default()
        })
        .cloned()
}

fn find_chromium_extension_crx() -> Option<std::path::PathBuf> {
    find_chromium_extension_crx_in(&chromium_extension_crx_candidates())
}

fn version_sort_key(v: &str) -> Vec<u64> {
    v.split('.').map(|n| n.trim().parse::<u64>().unwrap_or(0)).collect()
}

/// Reads `manifest.json`'s `version` straight out of a CRX3 file (header + zip).
pub(crate) fn crx_manifest_version(path: &std::path::Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() < 12 || &bytes[..4] != b"Cr24" {
        return None;
    }
    let header_len = u32::from_le_bytes(bytes[8..12].try_into().ok()?) as usize;
    let zip = bytes.get(12 + header_len..)?;
    let manifest = read_zip_entry(zip, "manifest.json")?;
    let parsed: serde_json::Value = serde_json::from_slice(&manifest).ok()?;
    parsed.get("version")?.as_str().map(str::to_string)
}

fn extension_reports_path() -> std::path::PathBuf {
    crate::profile::data_dir().join("extension_reports.json")
}

type ExtensionReportCache = HashMap<(std::path::PathBuf, String), (String, i64, i64)>;

fn extension_report_cache() -> &'static parking_lot::Mutex<ExtensionReportCache> {
    static LAST: std::sync::OnceLock<parking_lot::Mutex<ExtensionReportCache>> = std::sync::OnceLock::new();
    LAST.get_or_init(Default::default)
}

/// Version and live heartbeat each browser's extension reported last.
/// Updates in-memory freshness on every call and flushes `extension_reports.json` at most every 15 s
/// (or immediately when the browser/version changes).
pub fn record_extension_report(browser: &str, ver: &str) {
    let browser_norm = browser.trim().to_ascii_lowercase();
    let ver_trimmed = ver.trim();
    if browser_norm.is_empty() || browser_norm.len() > 24 || ver_trimmed.len() > 24 {
        return;
    }
    let path = extension_reports_path();
    let now = chrono_now_ms();
    let mut should_write = false;
    {
        let mut last = extension_report_cache().lock();
        let key = (path.clone(), browser_norm.clone());
        let prev = last.get(&key).cloned();
        let (prev_ver, _prev_seen, prev_written) = prev.unwrap_or_default();
        let effective_ver = if ver_trimmed.is_empty() {
            prev_ver.clone()
        } else {
            ver_trimmed.to_string()
        };
        if !effective_ver.is_empty() && (effective_ver != prev_ver || now - prev_written >= 4_000) {
            should_write = true;
        }
        let next_written = if should_write { now } else { prev_written };
        last.insert(key, (effective_ver.clone(), now, next_written));
        if !should_write || effective_ver.is_empty() {
            return;
        }
        let mut map: serde_json::Map<String, serde_json::Value> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        map.insert(browser_norm, serde_json::json!({ "ver": effective_ver, "ts": now }));
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, serde_json::Value::Object(map).to_string()).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

pub(crate) const INTERNAL_TAB_MAX_AGE_MS: i64 = 10_000;

type InternalTabCache = HashMap<(String, String), (bool, i64)>;

fn internal_tab_cache() -> &'static parking_lot::Mutex<InternalTabCache> {
    static CACHE: std::sync::OnceLock<parking_lot::Mutex<InternalTabCache>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Records whether a browser extension's focused active tab is an internal/uninjectable page
/// (`chrome:`, `edge:`, `about:`, stores, etc.). Returns `true` when the browser's effective
/// internal-tab state flipped.
pub fn record_extension_internal_tab(browser: &str, reporter: &str, is_internal: bool) -> bool {
    record_extension_internal_tab_at(browser, reporter, is_internal, chrono_now_ms())
}

pub(crate) fn record_extension_internal_tab_at(
    browser: &str,
    reporter: &str,
    is_internal: bool,
    now_ms: i64,
) -> bool {
    let browser_norm = browser.trim().to_ascii_lowercase();
    let reporter_norm = reporter.trim().to_string();
    if browser_norm.is_empty()
        || browser_norm.len() > 24
        || reporter_norm.is_empty()
        || reporter_norm.len() > 24
    {
        return false;
    }
    let mut cache = internal_tab_cache().lock();
    let was_active = cache.iter().any(|((b, _), (flag, ts))| {
        b == &browser_norm
            && *flag
            && (now_ms - *ts) >= -5_000
            && (now_ms - *ts) <= INTERNAL_TAB_MAX_AGE_MS
    });
    cache.retain(|_, (_, ts)| (now_ms - *ts) <= 60_000);
    cache.insert((browser_norm.clone(), reporter_norm), (is_internal, now_ms));
    let is_active = cache.iter().any(|((b, _), (flag, ts))| {
        b == &browser_norm
            && *flag
            && (now_ms - *ts) >= -5_000
            && (now_ms - *ts) <= INTERNAL_TAB_MAX_AGE_MS
    });
    was_active != is_active
}

/// `(browser, is_internal, age_ms)` for every recorded extension internal-tab report.
pub fn internal_tab_reports() -> Vec<(String, bool, i64)> {
    internal_tab_reports_at(chrono_now_ms())
}

pub(crate) fn internal_tab_reports_at(now_ms: i64) -> Vec<(String, bool, i64)> {
    let cache = internal_tab_cache().lock();
    cache
        .iter()
        .map(|((browser, _), (is_internal, ts))| (browser.clone(), *is_internal, now_ms - *ts))
        .collect()
}

pub fn has_fresh_internal_tab_report() -> bool {
    has_fresh_internal_tab_report_at(chrono_now_ms())
}

pub(crate) fn has_fresh_internal_tab_report_at(now_ms: i64) -> bool {
    let cache = internal_tab_cache().lock();
    cache.values().any(|(is_internal, ts)| {
        *is_internal && (now_ms - *ts) >= -5_000 && (now_ms - *ts) <= INTERNAL_TAB_MAX_AGE_MS
    })
}

fn chrono_now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// (browser, version, ms since the report) for every browser that reported.
pub fn extension_reports() -> Vec<(String, String, i64)> {
    let now = chrono_now_ms();
    let path = extension_reports_path();
    let mut merged: HashMap<String, (String, i64)> = HashMap::new();
    let map: serde_json::Map<String, serde_json::Value> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    for (b, v) in map {
        let ver = v.get("ver").and_then(|x| x.as_str()).unwrap_or("").to_string();
        let ts = v.get("ts").and_then(|x| x.as_i64()).unwrap_or(0);
        merged.insert(b.to_ascii_lowercase(), (ver, ts));
    }
    {
        let last = extension_report_cache().lock();
        for ((cached_path, browser), (ver, seen_ts, _)) in last.iter() {
            if *cached_path != path {
                continue;
            }
            match merged.get_mut(browser) {
                Some((cur_ver, cur_ts)) => {
                    if *seen_ts > *cur_ts {
                        *cur_ts = *seen_ts;
                    }
                    if cur_ver.is_empty() && !ver.is_empty() {
                        *cur_ver = ver.clone();
                    }
                }
                None => {
                    merged.insert(browser.clone(), (ver.clone(), *seen_ts));
                }
            }
        }
    }
    merged
        .into_iter()
        .map(|(b, (ver, ts))| (b, ver, now - ts))
        .collect()
}

#[cfg(target_os = "linux")]
pub(crate) fn read_zip_entry_pub(zip: &[u8], wanted: &str) -> Option<Vec<u8>> {
    read_zip_entry(zip, wanted)
}

#[cfg(target_os = "linux")]
pub(crate) fn version_sort_key_pub(v: &str) -> Vec<u64> {
    version_sort_key(v)
}

/// Minimal local-file-header zip reader (stored or raw-deflate entries).
fn read_zip_entry(zip: &[u8], wanted: &str) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut i = 0usize;
    while i + 30 <= zip.len() && zip[i..i + 4] == [0x50, 0x4b, 0x03, 0x04] {
        let u16_at = |o: usize| u16::from_le_bytes([zip[o], zip[o + 1]]) as usize;
        let u32_at = |o: usize| u32::from_le_bytes([zip[o], zip[o + 1], zip[o + 2], zip[o + 3]]) as usize;
        let flags = u16_at(i + 6);
        let method = u16_at(i + 8);
        let comp_size = u32_at(i + 18);
        let name_len = u16_at(i + 26);
        let extra_len = u16_at(i + 28);
        let name = std::str::from_utf8(zip.get(i + 30..i + 30 + name_len)?).ok()?;
        let data_start = i + 30 + name_len + extra_len;
        if flags & 0x08 != 0 {
            // Sizes in a data descriptor (Mozilla-signed XPIs): use the central directory.
            return read_zip_entry_central(zip, wanted);
        }
        let data = zip.get(data_start..data_start + comp_size)?;
        if name == wanted {
            return match method {
                0 => Some(data.to_vec()),
                8 => {
                    let mut out = Vec::new();
                    flate2::read::DeflateDecoder::new(data).read_to_end(&mut out).ok()?;
                    Some(out)
                }
                _ => None,
            };
        }
        i = data_start + comp_size;
    }
    read_zip_entry_central(zip, wanted)
}

/// Zip reader through the central directory (handles data descriptors).
fn read_zip_entry_central(zip: &[u8], wanted: &str) -> Option<Vec<u8>> {
    use std::io::Read;
    let u16_at = |o: usize| -> Option<usize> { Some(u16::from_le_bytes([*zip.get(o)?, *zip.get(o + 1)?]) as usize) };
    let u32_at = |o: usize| -> Option<usize> {
        Some(u32::from_le_bytes([*zip.get(o)?, *zip.get(o + 1)?, *zip.get(o + 2)?, *zip.get(o + 3)?]) as usize)
    };
    // End of central directory record (search the last 64 KiB).
    let start = zip.len().saturating_sub(65_557);
    let eocd = (start..zip.len().saturating_sub(21)).rev().find(|&i| zip[i..i + 4] == [0x50, 0x4b, 0x05, 0x06])?;
    let entries = u16_at(eocd + 10)?;
    let mut p = u32_at(eocd + 16)?;
    for _ in 0..entries {
        if zip.get(p..p + 4)? != [0x50, 0x4b, 0x01, 0x02] {
            return None;
        }
        let method = u16_at(p + 10)?;
        let comp_size = u32_at(p + 20)?;
        let name_len = u16_at(p + 28)?;
        let extra_len = u16_at(p + 30)?;
        let comment_len = u16_at(p + 32)?;
        let local = u32_at(p + 42)?;
        let name = std::str::from_utf8(zip.get(p + 46..p + 46 + name_len)?).ok()?;
        if name == wanted {
            let lname = u16_at(local + 26)?;
            let lextra = u16_at(local + 28)?;
            let data_start = local + 30 + lname + lextra;
            let data = zip.get(data_start..data_start + comp_size)?;
            return match method {
                0 => Some(data.to_vec()),
                8 => {
                    let mut out = Vec::new();
                    flate2::read::DeflateDecoder::new(data).read_to_end(&mut out).ok()?;
                    Some(out)
                }
                _ => None,
            };
        }
        p += 46 + name_len + extra_len + comment_len;
    }
    None
}

#[cfg(target_os = "linux")]
pub(crate) fn chromium_extension_update_manifest_from(candidates: &[std::path::PathBuf]) -> Option<String> {
    let crx = find_chromium_extension_crx_in(candidates)?;
    let version = crx_manifest_version(&crx)?;
    let crx_url = format!("{}/extension/chronos.crx", crate::profile::api_base());
    Some(format!(
        "<?xml version='1.0' encoding='UTF-8'?>\n\
<gupdate xmlns='http://www.google.com/update2/response' protocol='2.0'>\n\
  <app appid='{CHROMIUM_EXTENSION_ID}'>\n\
    <updatecheck codebase='{crx_url}' version='{version}' />\n\
  </app>\n\
</gupdate>\n"
    ))
}

#[cfg(target_os = "linux")]
pub(crate) fn chromium_extension_update_manifest() -> Option<String> {
    chromium_extension_update_manifest_from(&chromium_extension_crx_candidates())
}

#[cfg(target_os = "linux")]
async fn run_blocking_api<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| format!("API blocking task failed: {e}"))
}

#[cfg(target_os = "linux")]
async fn execute_api_check_with_warm<F, Fut>(
    target: &str,
    title: &str,
    url: &str,
    record_tab: bool,
    warm_fn: F,
) -> Result<String, String>
where
    F: FnOnce(String) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    if record_tab {
        let url_rec = url.to_string();
        let title_rec = title.to_string();
        run_blocking_api(move || {
            record_focused_browser_tab(&url_rec, &title_rec, "extension");
        })
        .await?;
    }
    let target_owned = target.to_string();
    let title_owned = title.to_string();
    warm_fn(target_owned.clone()).await;

    run_blocking_api(move || {
        if let Some(hit) = crate::adult::check(&target_owned, &title_owned) {
            serde_json::json!({
                "blocked": true,
                "entityId": "adult_filter",
                "displayName": "Conteúdo adulto",
                "reason": crate::adult::blocked_reason(&hit),
                "remainingSeconds": 0,
                "dailyQuotaSeconds": 0,
                "targetType": "ADULT",
            })
            .to_string()
        } else if let Some(safe) = crate::adult::safe_search_target(&target_owned) {
            // Extension applies SafeSearch right away (browser policies reload slowly).
            serde_json::json!({ "blocked": false, "safeSearchRedirect": safe }).to_string()
        } else if proxy::is_whitelisted_target(&target_owned, &title_owned) {
            r#"{"blocked":false,"whitelisted":true}"#.to_string()
        } else {
            let now = crate::trusted_time::now_secs();
            let sites = engine::get_all_site_rules_status();
            if let Some(matched) = proxy::find_matching_rule(&target_owned, &title_owned, &sites) {
                let grace_until = crate::attempts::breath_grace_until_at(&matched.entity_id, now);
                let requires_breath =
                    !matched.is_blocked && matched.breath_seconds > 0 && grace_until.is_none();
                let mut payload = serde_json::json!({
                    "blocked": matched.is_blocked,
                    "entityId": matched.entity_id,
                    "displayName": matched.display_name,
                    "remainingSeconds": matched.remaining_seconds,
                    "dailyQuotaSeconds": matched.daily_quota_seconds,
                    "emergencyTokensRemaining": matched.emergency_tokens_remaining,
                    "targetType": matched.target_type,
                    "counting": !matched.is_blocked && engine::is_entity_counting(&matched.entity_id),
                    "breathSeconds": matched.breath_seconds,
                    "breathGraceUntil": grace_until,
                    "requiresBreath": requires_breath,
                });
                if matched.is_blocked && engine::site_rule_block_reason(&matched.entity_id, now) == "pomodoro" {
                    let pomo = crate::pomodoro::current_at(now);
                    if pomo.phase == crate::pomodoro::Phase::Focus {
                        if let Some(obj) = payload.as_object_mut() {
                            obj.insert("blockReason".to_string(), serde_json::json!("focus"));
                            if pomo.phase_ends_utc > 0 {
                                obj.insert("focusEndsAt".to_string(), serde_json::json!(pomo.phase_ends_utc));
                            }
                        }
                    }
                }
                payload.to_string()
            } else {
                r#"{"blocked":false,"matched":false}"#.to_string()
            }
        }
    })
    .await
}

#[cfg(target_os = "linux")]
pub(crate) async fn handle_api_connection_on_port(stream: TcpStream, server_port: u16) -> Result<(), String> {
    handle_api_connection_on_port_with_profile(stream, server_port, crate::profile::is_dev()).await
}

#[cfg(target_os = "linux")]
async fn handle_api_connection_on_port_with_profile(
    mut stream: TcpStream,
    server_port: u16,
    is_dev: bool,
) -> Result<(), String> {
    let Some(req) = proxy::read_http_head(&mut stream).await? else {
        return Ok(());
    };
    if !req.is_request {
        return Ok(());
    }

    let origin_check = check_request_origin(&req.headers, server_port);

    if req.method_or_status.eq_ignore_ascii_case("OPTIONS") {
        match origin_check {
            Ok(allowed_origin) => {
                let cors = build_cors_headers(allowed_origin);
                proxy::send_simple_response(&mut stream, "204 No Content", "text/plain", &cors, b"")
                    .await?;
            }
            Err(()) => {
                proxy::send_simple_response(
                    &mut stream,
                    "403 Forbidden",
                    "application/json; charset=utf-8",
                    &[],
                    br#"{"success":false,"error":"forbidden origin"}"#,
                )
                .await?;
            }
        }
        let _ = stream.shutdown().await;
        return Ok(());
    }

    let (path, query) = split_path_and_query(&req.target_or_reason);
    let allowed_origin = if path.starts_with("/api/") {
        match origin_check {
            Ok(None) if route_requires_origin(path) => {
                proxy::send_simple_response(
                    &mut stream,
                    "403 Forbidden",
                    "application/json; charset=utf-8",
                    &[],
                    br#"{"success":false,"error":"forbidden origin"}"#,
                )
                .await?;
                let _ = stream.shutdown().await;
                return Ok(());
            }
            Ok(orig) => orig,
            Err(()) => {
                proxy::send_simple_response(
                    &mut stream,
                    "403 Forbidden",
                    "application/json; charset=utf-8",
                    &[],
                    br#"{"success":false,"error":"forbidden origin"}"#,
                )
                .await?;
                let _ = stream.shutdown().await;
                return Ok(());
            }
        }
    } else {
        None
    };
    let cors_headers = build_cors_headers(allowed_origin);

    let req_body = if !req.body_start.is_empty()
        || proxy::get_header(&req.headers, "content-length").is_some()
        || proxy::get_header(&req.headers, "transfer-encoding")
            .map(|v| v.to_ascii_lowercase().contains("chunked"))
            .unwrap_or(false)
    {
        let (body, _) =
            proxy::read_body_bytes(&mut stream, &req.body_start, &req.headers, false, 1024 * 1024)
                .await?;
        body
    } else {
        Vec::new()
    };

    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;

    match path {
        "/extension/update.xml" => {
            eprintln!(
                "chronos ext update: {} {} ua={}",
                req.method_or_status,
                req.target_or_reason,
                proxy::get_header(&req.headers, "user-agent").unwrap_or("")
            );
            let (status, ctype, body) = match chromium_extension_update_manifest() {
                Some(xml) => ("200 OK", "application/xml; charset=utf-8", xml.into_bytes()),
                None => ("404 Not Found", "text/plain", b"no crx".to_vec()),
            };
            proxy::send_simple_response(&mut stream, status, ctype, &[("Cache-Control", "no-store")], &body)
                .await?;
        }
        "/extension/chronos.crx" => {
            eprintln!("chronos ext crx download: {}", req.target_or_reason);
            match find_chromium_extension_crx().and_then(|p| std::fs::read(p).ok()) {
                Some(bytes) => {
                    proxy::send_simple_response(
                        &mut stream,
                        "200 OK",
                        "application/x-chrome-extension",
                        &[("Cache-Control", "no-store")],
                        &bytes,
                    )
                    .await?
                }
                None => {
                    proxy::send_simple_response(&mut stream, "404 Not Found", "text/plain", &[], b"no crx")
                        .await?
                }
            }
        }
        "/api/ping" => {
            let body = serde_json::json!({
                "pong": true,
                "daemon": "chronos_proxy",
                "timestamp": now_ms,
            })
            .to_string();
            proxy::send_simple_response(
                &mut stream,
                "200 OK",
                "application/json; charset=utf-8",
                &cors_headers,
                body.as_bytes(),
            )
            .await?;
        }
        "/api/status" => {
            let (body, trigger_grayscale) = run_blocking_api(move || {
                let active_url = query.get("activeUrl").map(String::as_str).unwrap_or("");
                let active_title = query.get("activeTitle").map(String::as_str).unwrap_or("");
                let audible_url = query.get("audibleUrl").map(String::as_str).unwrap_or("");
                let audible_title = query.get("audibleTitle").map(String::as_str).unwrap_or("");
                let reporter = query.get("reporter").map(String::as_str).unwrap_or("");
                record_active_browser_tab(active_url, active_title, audible_url, audible_title, reporter);
                let mut trigger_grayscale = false;
                if let Some(browser) = query.get("browser") {
                    if let Some(ver) = query.get("ver") {
                        record_extension_report(browser, ver);
                    }
                    if let Some(internal) = query.get("internalTab") {
                        let is_internal = internal == "1" || internal.eq_ignore_ascii_case("true");
                        if record_extension_internal_tab(browser, reporter, is_internal) {
                            trigger_grayscale = true;
                        }
                    }
                }
                if let Some(inc) = query.get("incognito") {
                    // Lock: incognito stays available only while the extension runs there.
                    let browser = query.get("browser").map(String::as_str).unwrap_or("");
                    if crate::adult::record_incognito_access(reporter, inc == "1", browser) {
                        eprintln!("chronos: extensão {reporter} sem acesso ao anônimo; bloqueando a guia anônima de novo");
                        crate::adult::relock_private_browsing();
                    }
                }
                (build_status_payload().to_string(), trigger_grayscale)
            })
            .await?;
            if trigger_grayscale {
                tokio::task::spawn_blocking(|| {
                    crate::grayscale::apply_current_with_origin("tick", false, false);
                });
            }
            proxy::send_simple_response(
                &mut stream,
                "200 OK",
                "application/json; charset=utf-8",
                &cors_headers,
                body.as_bytes(),
            )
            .await?;
        }
        "/api/focus-filters" => {
            let is_post = req.method_or_status.eq_ignore_ascii_case("POST");
            let (status, body) = run_blocking_api(move || {
                if is_post {
                    if let Ok(serde_json::Value::Object(obj)) =
                        serde_json::from_slice::<serde_json::Value>(&req_body)
                    {
                        if let Some(lang_val) = obj
                            .get("primaryLanguage")
                            .or_else(|| obj.get("language"))
                            .and_then(|v| v.as_str())
                        {
                            let _ = db::set_primary_language(lang_val);
                        }
                        let (ok, anti_cheat_locked, message, updated) =
                            apply_focus_filters_update(&obj);
                        let status = if anti_cheat_locked {
                            "403 Forbidden"
                        } else {
                            "200 OK"
                        };
                        let mut payload = build_focus_filters_envelope(&updated);
                        if let Some(map) = payload.as_object_mut() {
                            map.insert("success".to_string(), serde_json::json!(ok));
                            map.insert(
                                "antiCheatLocked".to_string(),
                                serde_json::json!(anti_cheat_locked),
                            );
                            map.insert("message".to_string(), serde_json::json!(message));
                        }
                        (status, payload.to_string().into_bytes())
                    } else {
                        ("400 Bad Request", br#"{"error":"Invalid JSON"}"#.to_vec())
                    }
                } else {
                    let filters = db::get_focus_filters();
                    let mut payload = build_focus_filters_envelope(&filters);
                    if let Some(map) = payload.as_object_mut() {
                        map.insert("success".to_string(), serde_json::json!(true));
                    }
                    ("200 OK", payload.to_string().into_bytes())
                }
            })
            .await?;
            proxy::send_simple_response(
                &mut stream,
                status,
                "application/json; charset=utf-8",
                &cors_headers,
                &body,
            )
            .await?;
        }
        "/api/language" => {
            let is_post = req.method_or_status.eq_ignore_ascii_case("POST");
            let (status, body) = run_blocking_api(move || {
                if is_post {
                    if let Ok(serde_json::Value::Object(obj)) =
                        serde_json::from_slice::<serde_json::Value>(&req_body)
                    {
                        let raw = obj
                            .get("primaryLanguage")
                            .or_else(|| obj.get("language"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("pt-BR");
                        let saved = db::set_primary_language(raw).unwrap_or_else(|_| db::get_primary_language());
                        let rev = notify_state_changed();
                        let body = serde_json::json!({
                            "success": true,
                            "primaryLanguage": saved,
                            "stateRevision": rev,
                        })
                        .to_string();
                        ("200 OK", body.into_bytes())
                    } else {
                        ("400 Bad Request", br#"{"success":false,"error":"Invalid JSON"}"#.to_vec())
                    }
                } else {
                    let (primary_lang, steam_lang, _) = resolve_lang_prefs(query.get("lang").map(String::as_str));
                    let body = serde_json::json!({
                        "success": true,
                        "primaryLanguage": primary_lang,
                        "steamLanguage": steam_lang,
                    })
                    .to_string();
                    ("200 OK", body.into_bytes())
                }
            })
            .await?;
            proxy::send_simple_response(
                &mut stream,
                status,
                "application/json; charset=utf-8",
                &cors_headers,
                &body,
            )
            .await?;
        }
        "/api/launchers/resolve" => {
            match handle_launchers_resolve_payload(&req_body).await {
                Ok(payload) => {
                    proxy::send_simple_response(
                        &mut stream,
                        "200 OK",
                        "application/json; charset=utf-8",
                        &cors_headers,
                        payload.to_string().as_bytes(),
                    )
                    .await?;
                }
                Err(_) => {
                    proxy::send_simple_response(
                        &mut stream,
                        "400 Bad Request",
                        "application/json; charset=utf-8",
                        &cors_headers,
                        br#"{"success":false,"error":"Invalid JSON"}"#,
                    )
                    .await?;
                }
            }
        }
        "/api/youtube/types" => {
            let body = run_blocking_api(|| {
                let types: Vec<serde_json::Value> = crate::api::youtube::get_youtube_content_types()
                    .into_iter()
                    .map(|t| serde_json::json!({"id": t.id, "label": t.label}))
                    .collect();
                let mut wl: Vec<String> = crate::youtube::whitelist_exemptions().into_keys().collect();
                wl.sort();
                serde_json::json!({"success": true, "types": types, "whitelistTypes": wl}).to_string()
            })
            .await?;
            proxy::send_simple_response(
                &mut stream,
                "200 OK",
                "application/json; charset=utf-8",
                &cors_headers,
                body.as_bytes(),
            )
            .await?;
        }
        "/api/youtube/classify" => {
            let payload = crate::youtube::handle_classify_payload(&req_body).await;
            proxy::send_simple_response(
                &mut stream,
                "200 OK",
                "application/json; charset=utf-8",
                &cors_headers,
                payload.to_string().as_bytes(),
            )
            .await?;
        }
        "/api/launchers/tags" => {
            let payload = handle_launchers_tags_payload_for_lang(query.get("lang").map(String::as_str)).await;
            proxy::send_simple_response(
                &mut stream,
                "200 OK",
                "application/json; charset=utf-8",
                &cors_headers,
                payload.to_string().as_bytes(),
            )
            .await?;
        }
        "/api/launchers/autocomplete" => {
            let kind = query.get("kind").map(String::as_str).unwrap_or("tag");
            let q = query.get("q").map(String::as_str).unwrap_or("");
            let req_lang = query.get("lang").map(String::as_str);
            let payload = handle_launchers_autocomplete_payload(kind, q, req_lang).await;
            proxy::send_simple_response(
                &mut stream,
                "200 OK",
                "application/json; charset=utf-8",
                &cors_headers,
                payload.to_string().as_bytes(),
            )
            .await?;
        }
        "/api/events" => {
            write_sse_stream_with_origin(&mut stream, allowed_origin).await?;
            let _ = stream.shutdown().await;
            return Ok(());
        }
        "/api/pill/toggle" => {
            // Global shortcut (Alt+Shift+C) → `chronos_proxy --toggle-pill`.
            let body = run_blocking_api(|| {
                match crate::desktop_pill::toggle_visibility() {
                    Ok(shown) => {
                        notify_state_changed();
                        serde_json::json!({ "success": true, "shown": shown })
                    }
                    Err(e) => serde_json::json!({ "success": false, "message": e }),
                }
                .to_string()
            })
            .await?;
            proxy::send_simple_response(&mut stream, "200 OK", "application/json; charset=utf-8", &cors_headers, body.as_bytes())
                .await?;
        }
        "/api/pill/settings" => {
            let is_post = req.method_or_status.eq_ignore_ascii_case("POST");
            let (status, body) = run_blocking_api(move || {
                match handle_pill_settings_payload(is_post, &req_body) {
                    Ok(payload) => ("200 OK", payload.to_string().into_bytes()),
                    Err(()) => ("400 Bad Request", br#"{"success":false,"error":"Invalid JSON"}"#.to_vec()),
                }
            })
            .await?;
            proxy::send_simple_response(
                &mut stream,
                status,
                "application/json; charset=utf-8",
                &cors_headers,
                &body,
            )
            .await?;
        }
        "/api/pill/app-visible" => {
            if !req.method_or_status.eq_ignore_ascii_case("POST") {
                proxy::send_simple_response(
                    &mut stream,
                    "405 Method Not Allowed",
                    "application/json; charset=utf-8",
                    &cors_headers,
                    br#"{"success":false,"error":"Method Not Allowed"}"#,
                )
                .await?;
            } else {
                match handle_pill_app_visible_payload(&req_body) {
                    Ok(payload) => {
                        proxy::send_simple_response(
                            &mut stream,
                            "200 OK",
                            "application/json; charset=utf-8",
                            &cors_headers,
                            payload.to_string().as_bytes(),
                        )
                        .await?;
                    }
                    Err(()) => {
                        proxy::send_simple_response(
                            &mut stream,
                            "400 Bad Request",
                            "application/json; charset=utf-8",
                            &cors_headers,
                            br#"{"success":false,"error":"Invalid JSON"}"#,
                        )
                        .await?;
                    }
                }
            }
        }
        "/api/nudge" => {
            let body = run_blocking_api(move || {
                let rev = notify_state_changed();
                serde_json::json!({
                    "success": true,
                    "stateRevision": rev,
                    "timestamp": now_ms,
                })
                .to_string()
            })
            .await?;
            proxy::send_simple_response(
                &mut stream,
                "200 OK",
                "application/json; charset=utf-8",
                &cors_headers,
                body.as_bytes(),
            )
            .await?;
        }
        "/api/ext/diag" => {
            // Extension diagnostics (image AI): printed to the daemon journal.
            let msg = query.get("msg").map(String::as_str).unwrap_or("");
            let reporter = query.get("reporter").map(String::as_str).unwrap_or("");
            eprintln!("chronos ext diag [{reporter}]: {}", msg.chars().take(600).collect::<String>());
            proxy::send_simple_response(
                &mut stream,
                "200 OK",
                "application/json; charset=utf-8",
                &cors_headers,
                br#"{"ok":true}"#,
            )
            .await?;
        }
        "/api/debug/nav-timeline" if is_dev => {
            if !req.method_or_status.eq_ignore_ascii_case("POST") {
                proxy::send_simple_response(
                    &mut stream,
                    "405 Method Not Allowed",
                    "application/json; charset=utf-8",
                    &cors_headers,
                    br#"{"success":false,"error":"Method Not Allowed"}"#,
                )
                .await?;
            } else {
                match handle_nav_timeline_payload(&req_body, now_ms) {
                    Ok(written) => {
                        let body = serde_json::json!({ "ok": true, "written": written }).to_string();
                        proxy::send_simple_response(
                            &mut stream,
                            "200 OK",
                            "application/json; charset=utf-8",
                            &cors_headers,
                            body.as_bytes(),
                        )
                        .await?;
                    }
                    Err(msg) => {
                        let body = serde_json::json!({ "success": false, "error": msg }).to_string();
                        proxy::send_simple_response(
                            &mut stream,
                            "400 Bad Request",
                            "application/json; charset=utf-8",
                            &cors_headers,
                            body.as_bytes(),
                        )
                        .await?;
                    }
                }
            }
        }
        "/api/adult/log" => {
            // Extension-side +18 blocks (Reddit/X filters) are logged here.
            run_blocking_api(move || {
                let url_param = query.get("url").map(String::as_str).unwrap_or("");
                if !url_param.is_empty() {
                    let kind = query.get("kind").map(String::as_str).unwrap_or("");
                    crate::adult::log_social_attempt(url_param, kind);
                }
            })
            .await?;
            proxy::send_simple_response(
                &mut stream,
                "200 OK",
                "application/json; charset=utf-8",
                &cors_headers,
                br#"{"ok":true}"#,
            )
            .await?;
        }
        "/api/check" => {
            let entity_param = query.get("entity").map(String::as_str).unwrap_or("");
            let url_param = query.get("url").map(String::as_str).unwrap_or("");
            let domain_param = query.get("domain").map(String::as_str).unwrap_or("");
            let title_param = query.get("title").map(String::as_str).unwrap_or("");
            let target = if !url_param.is_empty() { url_param } else { domain_param };
            let focused_param = query.get("focused").map(String::as_str).unwrap_or("1");
            // A página /blocked consulta o site bloqueado (para voltar quando liberar): não é aba ativa.
            let from_block_page = query.get("from").map(String::as_str) == Some("blockpage");
            if entity_param == "filter_guard" {
                // FG-9: desktop (Linux/Windows) never enforces FILTER-GUARD; if an old
                // /blocked?entity=filter_guard tab is still open, let its 5s poll unblock it.
                let body = serde_json::json!({
                    "blocked": false,
                    "entityId": "filter_guard",
                    "reason": "",
                })
                .to_string();
                proxy::send_simple_response(
                    &mut stream,
                    "200 OK",
                    "application/json; charset=utf-8",
                    &cors_headers,
                    body.as_bytes(),
                )
                .await?;
            } else if crate::self_guard::is_chronos_web_url(target)
                || crate::self_guard::is_chronos_target(target)
            {
                proxy::send_simple_response(
                    &mut stream,
                    "200 OK",
                    "application/json; charset=utf-8",
                    &cors_headers,
                    br#"{"blocked":false,"matched":false}"#,
                )
                .await?;
            } else {
                let body = execute_api_check_with_warm(
                    target,
                    title_param,
                    url_param,
                    !url_param.is_empty() && focused_param != "0" && !from_block_page,
                    |t| async move { crate::youtube::warm_classification(&t).await },
                )
                .await?;
                proxy::send_simple_response(
                    &mut stream,
                    "200 OK",
                    "application/json; charset=utf-8",
                    &cors_headers,
                    body.as_bytes(),
                )
                .await?;
            }
        }
        "/api/breath/start" => {
            let body = run_blocking_api(move || {
                let mut entity_id = query.get("entityId").cloned().unwrap_or_default();
                if entity_id.is_empty() {
                    if let Ok(serde_json::Value::Object(map)) = serde_json::from_slice(&req_body) {
                        if let Some(id) = map.get("entityId").and_then(|v| v.as_str()) {
                            entity_id = id.to_string();
                        }
                    }
                }
                match crate::screen_guard::start_breath(&entity_id) {
                    Ok(()) => serde_json::json!({ "success": true }),
                    Err(e) => serde_json::json!({ "success": false, "message": e }),
                }
                .to_string()
            })
            .await?;
            proxy::send_simple_response(
                &mut stream,
                "200 OK",
                "application/json; charset=utf-8",
                &cors_headers,
                body.as_bytes(),
            )
            .await?;
        }
        "/api/breath/complete" => {
            let body = run_blocking_api(move || {
                let mut entity_id = query.get("entityId").cloned().unwrap_or_default();
                let mut entity = query.get("entity").cloned().unwrap_or_default();
                if let Ok(serde_json::Value::Object(map)) = serde_json::from_slice(&req_body) {
                    if entity_id.is_empty() {
                        if let Some(id) = map.get("entityId").and_then(|v| v.as_str()) {
                            entity_id = id.to_string();
                        }
                    }
                    if entity.is_empty() {
                        if let Some(ent) = map.get("entity").and_then(|v| v.as_str()) {
                            entity = ent.to_string();
                        }
                    }
                }
                match crate::screen_guard::complete_breath(
                    &entity_id,
                    (!entity.is_empty()).then_some(entity.as_str()),
                ) {
                    Ok(until) => serde_json::json!({ "success": true, "graceUntil": until }),
                    Err(e) => serde_json::json!({ "success": false, "message": e }),
                }
                .to_string()
            })
            .await?;
            proxy::send_simple_response(
                &mut stream,
                "200 OK",
                "application/json; charset=utf-8",
                &cors_headers,
                body.as_bytes(),
            )
            .await?;
        }
        "/api/breath/give-up" => {
            let body = run_blocking_api(move || {
                let mut entity_id = query.get("entityId").cloned().unwrap_or_default();
                let mut entity = query.get("entity").cloned().unwrap_or_default();
                if let Ok(serde_json::Value::Object(map)) = serde_json::from_slice(&req_body) {
                    if entity_id.is_empty() {
                        if let Some(id) = map.get("entityId").and_then(|v| v.as_str()) {
                            entity_id = id.to_string();
                        }
                    }
                    if entity.is_empty() {
                        if let Some(ent) = map.get("entity").and_then(|v| v.as_str()) {
                            entity = ent.to_string();
                        }
                    }
                }
                match crate::screen_guard::give_up_breath(
                    &entity_id,
                    (!entity.is_empty()).then_some(entity.as_str()),
                    "",
                ) {
                    Ok(()) => serde_json::json!({ "success": true }),
                    Err(e) => serde_json::json!({ "success": false, "message": e }),
                }
                .to_string()
            })
            .await?;
            proxy::send_simple_response(
                &mut stream,
                "200 OK",
                "application/json; charset=utf-8",
                &cors_headers,
                body.as_bytes(),
            )
            .await?;
        }
        "/api/attempt" => {
            let body = run_blocking_api(move || {
                let mut entity_id = query.get("entityId").cloned().unwrap_or_default();
                let mut entity = query.get("entity").cloned().unwrap_or_default();
                let mut kind = query.get("kind").cloned().unwrap_or_else(|| "blocked".to_string());
                if let Ok(serde_json::Value::Object(map)) = serde_json::from_slice(&req_body) {
                    if entity_id.is_empty() {
                        if let Some(id) = map.get("entityId").and_then(|v| v.as_str()) {
                            entity_id = id.to_string();
                        }
                    }
                    if entity.is_empty() {
                        if let Some(ent) = map.get("entity").and_then(|v| v.as_str()) {
                            entity = ent.to_string();
                        }
                    }
                    if let Some(k) = map.get("kind").and_then(|v| v.as_str()) {
                        kind = k.to_string();
                    }
                }
                let recorded = crate::attempts::record_attempt(
                    if entity.is_empty() { &entity_id } else { &entity },
                    &entity_id,
                    &kind,
                );
                serde_json::json!({ "success": true, "recorded": recorded }).to_string()
            })
            .await?;
            proxy::send_simple_response(
                &mut stream,
                "200 OK",
                "application/json; charset=utf-8",
                &cors_headers,
                body.as_bytes(),
            )
            .await?;
        }
        "/api/emergency-token" => {
            if !req.method_or_status.eq_ignore_ascii_case("POST") {
                proxy::send_simple_response(
                    &mut stream,
                    "405 Method Not Allowed",
                    "application/json; charset=utf-8",
                    &cors_headers,
                    br#"{"success":false,"error":"Method Not Allowed"}"#,
                )
                .await?;
            } else {
                let (status, body) = run_blocking_api(move || {
                    let mut entity_id = query.get("entityId").cloned().unwrap_or_default();
                    if entity_id.is_empty() {
                        if let Ok(serde_json::Value::Object(map)) = serde_json::from_slice(&req_body) {
                            if let Some(id) = map.get("entityId").and_then(|v| v.as_str()) {
                                entity_id = id.to_string();
                            }
                        }
                    }
                    if entity_id.is_empty() {
                        (
                            "400 Bad Request",
                            br#"{"success":false,"message":"entityId is required"}"#.to_vec(),
                        )
                    } else {
                        let res = engine::use_emergency_token(&entity_id);
                        if res.success {
                            notify_state_changed();
                        }
                        let body = serde_json::json!({
                            "success": res.success,
                            "message": res.message,
                        })
                        .to_string();
                        ("200 OK", body.into_bytes())
                    }
                })
                .await?;
                proxy::send_simple_response(
                    &mut stream,
                    status,
                    "application/json; charset=utf-8",
                    &cors_headers,
                    &body,
                )
                .await?;
            }
        }
        "/api/tab_closed" => {
            clear_focused_browser_tab();
            let body = serde_json::json!({ "success": true, "timestamp": now_ms }).to_string();
            proxy::send_simple_response(
                &mut stream,
                "200 OK",
                "application/json; charset=utf-8",
                &cors_headers,
                body.as_bytes(),
            )
            .await?;
        }
        "/proxy.pac" => {
            let pac = run_blocking_api(|| {
                render_proxy_pac(
                    crate::profile::proxy_port(),
                    crate::engine::get_anti_cheat_state().is_active,
                )
            })
            .await?;
            proxy::send_simple_response(
                &mut stream,
                "200 OK",
                "application/x-ns-proxy-autoconfig; charset=utf-8",
                &[],
                pac.as_bytes(),
            )
            .await?;
        }
        "/neutral" => {
            let html = render_neutral_html();
            proxy::send_simple_response(
                &mut stream,
                "200 OK",
                "text/html; charset=utf-8",
                &[],
                html.as_bytes(),
            )
            .await?;
        }
        "/breath" | "/breath.html" => {
            let html = run_blocking_api(move || {
                let entity = query
                    .get("entity")
                    .or_else(|| query.get("entityId"))
                    .map(String::as_str)
                    .unwrap_or("")
                    .trim();
                let name_param = query
                    .get("name")
                    .or_else(|| query.get("rule"))
                    .map(String::as_str)
                    .unwrap_or("")
                    .trim();
                let secs_param = query
                    .get("secs")
                    .map(String::as_str)
                    .unwrap_or("")
                    .trim();
                let orig_url = query.get("url").map(String::as_str).unwrap_or("").trim();
                let sites = engine::get_all_site_rules_status();
                let matched = if !entity.is_empty() {
                    sites.iter().find(|s| s.entity_id.eq_ignore_ascii_case(entity))
                } else {
                    None
                };
                let canonical_entity = matched.map(|m| m.entity_id.as_str()).unwrap_or(entity);
                let display_name = if !name_param.is_empty() {
                    name_param
                } else if let Some(m) = matched.filter(|m| !m.display_name.trim().is_empty()) {
                    m.display_name.as_str()
                } else {
                    canonical_entity
                };
                let secs = matched
                    .filter(|m| m.breath_seconds > 0)
                    .map(|m| m.breath_seconds)
                    .unwrap_or_else(|| secs_param.parse::<i64>().unwrap_or(5));
                render_breath_html(canonical_entity, display_name, secs, orig_url)
            })
            .await?;
            proxy::send_simple_response(
                &mut stream,
                "200 OK",
                "text/html; charset=utf-8",
                &[("Cache-Control", "no-store")],
                html.as_bytes(),
            )
            .await?;
        }
        "/" | "/blocked" | "/blocked.html" => {
            let html = run_blocking_api(move || {
                let entity = query.get("entity").or_else(|| query.get("entityId")).map(String::as_str).unwrap_or("");
                let service_param = query.get("service").map(String::as_str).unwrap_or("").trim();
                let site_param = query.get("site").map(String::as_str).unwrap_or("").trim();
                let rule_param = query.get("rule").or_else(|| query.get("name")).map(String::as_str).unwrap_or("").trim();
                let orig_url = query.get("url").map(String::as_str).unwrap_or("");
                let custom_reason = query.get("reason").map(String::as_str).filter(|s| !s.trim().is_empty());
                let is_filter_guard = entity == "filter_guard"
                    || custom_reason.is_some_and(|r| r.eq_ignore_ascii_case(crate::filter_guard::REASON_FILTER_UNSUPPORTED));
                let is_focus_param = custom_reason.is_some_and(|r| r.eq_ignore_ascii_case("focus"));
                let is_launcher_param =
                    entity == "launcher_filter" || (custom_reason.is_some() && !is_filter_guard && !is_focus_param);
                let url_host = extract_host_from_url_str(orig_url);
                let sites = engine::get_all_site_rules_status();
                let current = if is_filter_guard || entity == "launcher_filter" {
                    None
                } else if !entity.is_empty() {
                    sites.iter().find(|s| s.entity_id.eq_ignore_ascii_case(entity))
                } else if !site_param.is_empty() {
                    proxy::find_matching_rule(site_param, "", &sites)
                } else if !url_host.is_empty() {
                    proxy::find_matching_rule(&url_host, "", &sites)
                } else {
                    None
                };
                let guard_service = if is_filter_guard {
                    crate::filter_guard::FilterService::from_id(service_param)
                        .or_else(|| crate::filter_guard::service_for_host(site_param))
                        .or_else(|| crate::filter_guard::service_for_host(orig_url))
                } else {
                    None
                };
                let rule_display = current
                    .map(|r| r.display_name.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| (!rule_param.is_empty()).then_some(rule_param));
                let site_target = if let Some(svc) = guard_service {
                    svc.display_name().to_string()
                } else if !site_param.is_empty() {
                    site_param.to_string()
                } else if !url_host.is_empty() {
                    url_host
                } else if let Some(r) = rule_display {
                    r.to_string()
                } else if !entity.is_empty() && entity != "launcher_filter" && entity != "filter_guard" {
                    entity.to_string()
                } else {
                    "Jogo / Conteúdo Filtrado".to_string()
                };
                let active_id = if is_filter_guard {
                    "filter_guard"
                } else {
                    current
                        .map(|r| r.entity_id.as_str())
                        .unwrap_or_else(|| if !entity.is_empty() { entity } else { "youtube" })
                };
                let quota_text = if is_filter_guard {
                    "Filtro sem suporte neste navegador".to_string()
                } else if is_launcher_param {
                    "Filtro de Conteúdo (Steam API / Launchers)".to_string()
                } else {
                    current
                        .map(|r| format_minutes(r.daily_quota_seconds))
                        .unwrap_or_else(|| "Limite diário".to_string())
                };
                let tokens = current.map(|r| r.emergency_tokens_remaining).unwrap_or(2);
                let attempts_today = if let Some(rule) = current {
                    let attempt_entity = if !site_param.is_empty() {
                        site_param
                    } else if !orig_url.is_empty() {
                        orig_url
                    } else {
                        rule.entity_id.as_str()
                    };
                    let _ = crate::attempts::record_attempt(
                        attempt_entity,
                        &rule.entity_id,
                        crate::attempts::ATTEMPT_KIND_BLOCKED,
                    );
                    crate::attempts::attempts_today_for_rule(&rule.entity_id)
                } else {
                    0
                };
                let is_completely_blocked = !is_filter_guard
                    && !is_launcher_param
                    && entity != "adult_filter"
                    && current.is_some_and(|r| engine::is_rule_completely_blocked(&r.entity_id));
                let is_guardian_managed = !is_filter_guard
                    && !is_launcher_param
                    && entity != "adult_filter"
                    && current.is_some_and(|r| engine::is_rule_guardian_managed(&r.entity_id));
                let now = crate::trusted_time::now_secs();
                let pomo = crate::pomodoro::current_at(now);
                let is_focus_block = is_focus_param
                    || (!is_filter_guard
                        && !is_launcher_param
                        && entity != "adult_filter"
                        && !is_completely_blocked
                        && pomo.phase == crate::pomodoro::Phase::Focus
                        && current.map_or(true, |r| {
                            engine::site_rule_block_reason(&r.entity_id, now) == "pomodoro"
                        }));
                let focus_end_hhmm = if is_focus_block
                    && pomo.phase == crate::pomodoro::Phase::Focus
                    && pomo.phase_ends_utc > 0
                {
                    format_local_hhmm(pomo.phase_ends_utc)
                } else {
                    None
                };
                render_blocked_html_with_focus(
                    &site_target,
                    active_id,
                    orig_url,
                    &quota_text,
                    tokens,
                    custom_reason,
                    false,
                    attempts_today,
                    is_completely_blocked,
                    is_guardian_managed,
                    rule_display,
                    is_focus_block,
                    focus_end_hhmm.as_deref(),
                )
            })
            .await?;
            proxy::send_simple_response(
                &mut stream,
                "200 OK",
                "text/html; charset=utf-8",
                &[],
                html.as_bytes(),
            )
            .await?;
        }
        _ => {
            proxy::send_simple_response(
                &mut stream,
                "404 Not Found",
                "text/plain; charset=utf-8",
                &[],
                b"404 - Rota nao encontrada no Chronos Server",
            )
            .await?;
        }
    }
    let _ = stream.shutdown().await;
    Ok(())
}

#[cfg(any(target_os = "linux", test))]
fn sanitize_timeline_field(raw: &str) -> String {
    raw.replace(['\r', '\n'], " ")
}

#[cfg(any(target_os = "linux", test))]
fn format_nav_timeline_value(val: &serde_json::Value) -> String {
    match val {
        serde_json::Value::String(s) => sanitize_timeline_field(s),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        serde_json::Value::Null => String::new(),
        other => sanitize_timeline_field(&other.to_string()),
    }
}

#[cfg(any(target_os = "linux", test))]
fn format_nav_timeline_line(entry: &serde_json::Value, fallback_ms: i64) -> String {
    let ts_ms = entry
        .get("ts")
        .and_then(|v| v.as_i64())
        .unwrap_or(fallback_ms);
    let Some(obj) = entry.as_object() else {
        return format!("ts={ts_ms} {}", format_nav_timeline_value(entry));
    };
    let mut parts = vec![format!("ts={ts_ms}")];
    if let Some(nav_id) = obj.get("navId").filter(|v| !v.is_null()) {
        let s = format_nav_timeline_value(nav_id);
        if !s.is_empty() {
            parts.push(format!("nav={s}"));
        }
    }
    if let Some(dt_ms) = obj.get("dtMs").filter(|v| !v.is_null()) {
        parts.push(format!("dt=+{}ms", format_nav_timeline_value(dt_ms)));
    }
    if let Some(tab_id) = obj.get("tabId").filter(|v| !v.is_null()) {
        parts.push(format!("tab={}", format_nav_timeline_value(tab_id)));
    }
    if let Some(event) = obj.get("event").filter(|v| !v.is_null()) {
        let s = format_nav_timeline_value(event);
        if !s.is_empty() {
            parts.push(format!("event={s}"));
        }
    }
    for (k, v) in obj {
        if matches!(k.as_str(), "ts" | "navId" | "dtMs" | "tabId" | "event") || v.is_null() {
            continue;
        }
        parts.push(format!(
            "{}={}",
            sanitize_timeline_field(k),
            format_nav_timeline_value(v)
        ));
    }
    parts.join(" ")
}

#[cfg(any(target_os = "linux", test))]
fn append_nav_timeline_lines_to(path: &std::path::Path, lines: &[String]) {
    use std::io::Write;
    if lines.is_empty() {
        return;
    }
    let _guard = NAV_TIMELINE_LOCK.lock();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut payload = lines.join("\n");
    payload.push('\n');
    let bytes = payload.as_bytes();
    if let Ok(meta) = std::fs::metadata(path) {
        if meta.len() >= NAV_TIMELINE_MAX_BYTES
            || meta.len().saturating_add(bytes.len() as u64) > NAV_TIMELINE_MAX_BYTES
        {
            let mut rotated_os = path.as_os_str().to_os_string();
            rotated_os.push(".1");
            let rotated = std::path::PathBuf::from(rotated_os);
            let _ = std::fs::remove_file(&rotated);
            let _ = std::fs::rename(path, &rotated);
        }
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(bytes);
    }
}

#[cfg(any(target_os = "linux", test))]
fn handle_nav_timeline_payload(body: &[u8], now_ms: i64) -> Result<usize, &'static str> {
    let decoded: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| "Invalid JSON")?;
    let owned_vec: Vec<serde_json::Value>;
    let events: &[serde_json::Value] = match &decoded {
        serde_json::Value::Object(map) => match map.get("events") {
            Some(serde_json::Value::Array(arr)) => arr.as_slice(),
            Some(_) => return Err("Invalid events payload"),
            None => {
                owned_vec = vec![decoded.clone()];
                &owned_vec
            }
        },
        serde_json::Value::Array(arr) => arr.as_slice(),
        _ => return Err("Invalid events payload"),
    };
    let lines: Vec<String> = events
        .iter()
        .map(|entry| format_nav_timeline_line(entry, now_ms))
        .collect();
    let log_path = crate::profile::data_dir().join("nav_timeline.log");
    append_nav_timeline_lines_to(&log_path, &lines);
    Ok(lines.len())
}

#[cfg(any(target_os = "linux", test))]
fn handle_pill_settings_payload(is_post: bool, body: &[u8]) -> Result<serde_json::Value, ()> {
    if is_post {
        let Ok(serde_json::Value::Object(obj)) = serde_json::from_slice::<serde_json::Value>(body) else {
            return Err(());
        };
        let mut changed = false;
        if let Some(val) = obj
            .get("autoHideFullscreen")
            .or_else(|| obj.get("auto_hide_fullscreen"))
            .and_then(|v| v.as_bool())
        {
            if let Err(e) = crate::desktop_pill::set_auto_hide_fullscreen(val) {
                return Ok(serde_json::json!({
                    "success": false,
                    "message": e,
                    "autoHideFullscreen": crate::desktop_pill::auto_hide_fullscreen(),
                    "hideWhenAppOpen": crate::desktop_pill::hide_when_app_open(),
                }));
            }
            changed = true;
        }
        if let Some(val) = obj
            .get("hideWhenAppOpen")
            .or_else(|| obj.get("hide_when_app_open"))
            .and_then(|v| v.as_bool())
        {
            if let Err(e) = crate::desktop_pill::set_hide_when_app_open(val) {
                return Ok(serde_json::json!({
                    "success": false,
                    "message": e,
                    "autoHideFullscreen": crate::desktop_pill::auto_hide_fullscreen(),
                    "hideWhenAppOpen": crate::desktop_pill::hide_when_app_open(),
                }));
            }
            changed = true;
        }
        if changed {
            notify_state_changed();
        }
    }
    Ok(serde_json::json!({
        "success": true,
        "autoHideFullscreen": crate::desktop_pill::auto_hide_fullscreen(),
        "hideWhenAppOpen": crate::desktop_pill::hide_when_app_open(),
    }))
}

#[cfg(any(target_os = "linux", test))]
fn handle_pill_app_visible_payload(body: &[u8]) -> Result<serde_json::Value, ()> {
    let Ok(serde_json::Value::Object(obj)) = serde_json::from_slice::<serde_json::Value>(body) else {
        return Err(());
    };
    let Some(visible) = obj.get("visible").and_then(|v| v.as_bool()) else {
        return Err(());
    };
    crate::desktop_pill::set_app_visible(visible);
    Ok(serde_json::json!({
        "success": true,
        "visible": visible,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_active_tab_merge_keeps_audible_and_whitelist_per_item() {
        // /api/status: focused + audible
        let a = merge_active_tab_report(None, Some(("https://www.youtube.com/watch?v=EduVid12345", "Aula")), Some(("https://www.youtube.com/watch?v=EduVid12345", "Aula")), 1000, "extension", "chrome");
        // /api/check from another (focused) tab must not wipe the audible tab
        let b = merge_active_tab_report(Some(a.clone()), Some(("https://docs.google.com/x", "Doc")), None, 2000, "extension", "");
        assert_eq!(b["url"], "https://docs.google.com/x");
        assert_eq!(b["timestamp_ms"], 2000);
        assert_eq!(b["audible_url"], "https://www.youtube.com/watch?v=EduVid12345");
        assert_eq!(b["audible_timestamp_ms"], 1000, "audible keeps its own timestamp");
        // /api/status with the browser unfocused: keeps the focused part, refreshes audible
        // Another browser (Chromium) with nothing playing must not erase Chrome's audio
        let other = merge_active_tab_report(Some(b.clone()), None, Some(("", "")), 2500, "extension", "chromium");
        assert_eq!(other["audible_url"], "https://www.youtube.com/watch?v=EduVid12345");
        assert_eq!(other["audible_reporter"], "chrome");
        // The same browser stopping playback clears it
        let c = merge_active_tab_report(Some(other), None, Some(("", "")), 3000, "extension", "chrome");
        assert_eq!(c["url"], "https://docs.google.com/x");
        assert_eq!(c["audible_url"], "");
        // Our own pages are never recorded
        let d = merge_active_tab_report(None, Some(("http://127.0.0.1:4545/blocked", "x")), None, 1, "extension", "");
        assert_eq!(d["url"], "");

        // Whitelisting one item of a group must not exempt the whole group
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_wl_item_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        db::set_primary_language("pt-BR").unwrap();
        crate::engine::save_rule(
            "group_study",
            "Estudo",
            60,
            "SELF_CONTROL",
            "GROUP",
            r#"{"apps":[{"name":"LibreOffice","exec":"libreoffice"}],"sites":["youtube.com"]}"#,
            None,
            None,
        )
        .unwrap();
        db::get_conn()
            .lock()
            .execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc) VALUES ('u1','group_study','d',?1,?2)",
                (now_millis() / 1000 - 120, now_millis() / 1000 - 30),
            )
            .unwrap();
        db::save_whitelist_group("wl", "WL", r#"{"apps":[{"name":"LibreOffice","exec":"libreoffice"}],"sites":[]}"#).unwrap();
        let st = crate::engine::get_all_site_rules_status();
        let study = st.iter().find(|s| s.entity_id == "group_study").expect("rule status");
        assert!(study.is_blocked, "quota used up: YouTube in the group stays blocked even with LibreOffice whitelisted");
        #[cfg(target_os = "linux")]
        assert!(crate::proxy::find_blocked_rule("https://www.youtube.com/watch?v=x", &st).is_some());
        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn test_extension_auto_update_toggle_and_request_nonce() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_ext_update_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        db::set_primary_language("pt-BR").unwrap();

        assert!(extension_auto_update_enabled(), "on by default");
        let s0 = extension_update_status_json();
        assert_eq!(s0["autoUpdate"], true);
        let nonce0 = s0["requestNonce"].as_str().unwrap_or("").to_string();

        set_extension_auto_update(false);
        assert_eq!(extension_update_status_json()["autoUpdate"], false);
        request_extension_update_now();
        let nonce1 = extension_update_status_json()["requestNonce"].as_str().unwrap().to_string();
        assert_ne!(nonce0, nonce1, "'Atualizar agora' must change the nonce seen by extensions");
        assert!(build_status_payload().get("extensionUpdate").is_some());

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn test_crx_manifest_version_reader_stored_and_deflated() {
        use std::io::Write;
        fn zip_with(name: &str, data: &[u8], deflate: bool) -> Vec<u8> {
            let payload = if deflate {
                let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                enc.write_all(data).unwrap();
                enc.finish().unwrap()
            } else {
                data.to_vec()
            };
            let mut z = vec![0x50, 0x4b, 0x03, 0x04, 20, 0, 0, 0];
            z.extend_from_slice(&(if deflate { 8u16 } else { 0u16 }).to_le_bytes());
            z.extend_from_slice(&[0; 8]); // time, date, crc (unchecked)
            z.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            z.extend_from_slice(&(data.len() as u32).to_le_bytes());
            z.extend_from_slice(&(name.len() as u16).to_le_bytes());
            z.extend_from_slice(&0u16.to_le_bytes());
            z.extend_from_slice(name.as_bytes());
            z.extend_from_slice(&payload);
            z
        }
        let dir = std::env::temp_dir().join(format!("chronos_crx_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (i, deflate) in [false, true].into_iter().enumerate() {
            let mut crx = b"Cr24".to_vec();
            crx.extend_from_slice(&3u32.to_le_bytes());
            crx.extend_from_slice(&4u32.to_le_bytes());
            crx.extend_from_slice(b"HDR!");
            crx.extend(zip_with("README.md", b"x", false));
            crx.extend(zip_with("manifest.json", br#"{"manifest_version":3,"version":"1.1.48"}"#, deflate));
            let path = dir.join(format!("t{i}.crx"));
            std::fs::write(&path, &crx).unwrap();
            assert_eq!(crx_manifest_version(&path).as_deref(), Some("1.1.48"));
        }
        std::fs::write(dir.join("bad.crx"), b"PK\x03\x04not a crx").unwrap();
        assert!(crx_manifest_version(&dir.join("bad.crx")).is_none());
        assert!(version_sort_key("1.1.48") > version_sort_key("1.1.9"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn test_split_and_percent_decode() {
        let (path, q) = split_path_and_query("/api/check?url=https%3A%2F%2Fyoutube.com%2Fshorts%2Fabc&title=Test+Video");
        assert_eq!(path, "/api/check");
        assert_eq!(q.get("url").map(String::as_str), Some("https://youtube.com/shorts/abc"));
        assert_eq!(q.get("title").map(String::as_str), Some("Test Video"));
    }

    #[test]
    fn test_parse_group_pattern_details_and_autocomplete_and_sse() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_local_api_test_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        crate::db::init_db(&db_file).expect("init temp db");

        let (sites, apps, kw) = parse_group_pattern_details(
            r#"{"apps":[{"name":"Youtube","exec":"youtube"}],"sites":["youtube.com","reddit.com"],"keywords":["shorts"]}"#,
        );
        assert_eq!(sites, vec!["youtube.com", "reddit.com"]);
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0]["name"].as_str(), Some("Youtube"));
        assert_eq!(kw, vec!["shorts"]);

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let ac = handle_launchers_autocomplete_payload("tag", "acao", Some("pt-BR")).await;
            assert_eq!(ac["success"], true);
            assert_eq!(ac["primaryLanguage"], "pt-BR");
            let first = ac["results"].as_array().and_then(|a| a.first()).expect("Action result");
            assert_eq!(first["canonicalEn"], "Action");
            assert_eq!(first["displayName"], "Ação");

            let (mut server_end, mut client_end) = tokio::io::duplex(8192);
            let sse_task = tokio::spawn(async move {
                let _ = write_sse_stream(&mut server_end).await;
            });

            let mut buf = vec![0u8; 4096];
            use tokio::io::AsyncReadExt;
            let n1 = tokio::time::timeout(Duration::from_secs(2), client_end.read(&mut buf))
                .await
                .expect("sse init timeout")
                .expect("sse read");
            let text1 = String::from_utf8_lossy(&buf[..n1]);
            assert!(text1.contains("text/event-stream"));
            assert!(text1.contains("event: chronos_update"));
            assert!(text1.contains("tagDisplayMap"));

            let _ = notify_state_changed();
            let mut n2_buf = vec![0u8; 4096];
            let n2 = tokio::time::timeout(Duration::from_secs(2), client_end.read(&mut n2_buf))
                .await
                .expect("sse nudge timeout")
                .expect("sse read 2");
            let text2 = String::from_utf8_lossy(&n2_buf[..n2]);
            assert!(text2.contains("event: chronos_update"));

            drop(client_end);
            let _ = tokio::time::timeout(Duration::from_secs(2), sse_task).await;
        });

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn test_anti_cheat_enable_and_disable_unlocks_steam_filters_and_sse() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_ac_toggle_test_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        crate::db::init_db(&db_file).expect("init temp db");

        let mut filters = db::FocusFilters::default();
        filters.launcher_filter_enabled = true;
        filters.launcher_blocked_tags = vec!["NSFW".to_string()];
        filters.launcher_blocked_names = vec!["Counter-Strike 2".to_string()];
        db::set_focus_filters(&filters);

        engine::enable_anti_cheat("CHALLENGE", None).expect("enable anti-cheat");
        let active_env = build_focus_filters_envelope(&db::get_focus_filters());
        assert_eq!(active_env["antiCheatActive"], true);
        assert_eq!(active_env["antiCheatMode"], "CHALLENGE");

        // Attempting to disable Steam/launcher filter while Anti-Burla is active must fail
        let disable_attempt = serde_json::json!({
            "launcherFilterEnabled": false,
            "launcherBlockedTags": [],
            "launcherBlockedNames": [],
        });
        let (ok_locked, ac_locked, _, _) =
            apply_focus_filters_update(disable_attempt.as_object().unwrap());
        assert!(!ok_locked);
        assert!(ac_locked);

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let (mut server_end, mut client_end) = tokio::io::duplex(8192);
            let sse_task = tokio::spawn(async move {
                let _ = write_sse_stream(&mut server_end).await;
            });

            use tokio::io::AsyncReadExt;
            let mut buf = vec![0u8; 4096];
            let n1 = tokio::time::timeout(Duration::from_secs(2), client_end.read(&mut buf))
                .await
                .expect("sse init timeout")
                .expect("sse init read");
            let text1 = String::from_utf8_lossy(&buf[..n1]);
            assert!(text1.contains("\"antiCheatActive\":true"), "got: {text1}");

            engine::disable_anti_cheat(&engine::current_challenge_text())
                .expect("disable anti-cheat");
            let _ = notify_state_changed();

            let mut n2_buf = vec![0u8; 4096];
            let n2 = tokio::time::timeout(Duration::from_secs(2), client_end.read(&mut n2_buf))
                .await
                .expect("sse update timeout")
                .expect("sse update read");
            let text2 = String::from_utf8_lossy(&n2_buf[..n2]);
            assert!(text2.contains("event: chronos_update"), "got: {text2}");
            assert!(text2.contains("\"antiCheatActive\":false"), "got: {text2}");
            assert!(text2.contains("\"antiCheatMode\":\"OFF\""), "got: {text2}");

            drop(client_end);
            let _ = tokio::time::timeout(Duration::from_secs(2), sse_task).await;
        });

        let post_env = build_focus_filters_envelope(&db::get_focus_filters());
        assert_eq!(post_env["antiCheatActive"], false);
        assert_eq!(post_env["antiCheatMode"], "OFF");

        let (ok_unlocked, ac_after, _, updated) =
            apply_focus_filters_update(disable_attempt.as_object().unwrap());
        assert!(ok_unlocked);
        assert!(!ac_after);
        assert!(!updated.launcher_filter_enabled);
        assert!(updated.launcher_blocked_tags.is_empty());
        assert!(updated.launcher_blocked_names.is_empty());

        // Debug disable also unlocks Nuke mode immediately
        let mut re_filters = db::FocusFilters::default();
        re_filters.launcher_filter_enabled = true;
        re_filters.launcher_blocked_tags = vec!["RPG".to_string()];
        db::set_focus_filters(&re_filters);
        engine::enable_anti_cheat("NUKE", Some(600)).expect("enable nuke");
        assert_eq!(build_focus_filters_envelope(&db::get_focus_filters())["antiCheatActive"], true);
        engine::debug_disable_anti_cheat().expect("debug disable");
        let after_debug = build_focus_filters_envelope(&db::get_focus_filters());
        assert_eq!(after_debug["antiCheatActive"], false);
        assert_eq!(after_debug["antiCheatMode"], "OFF");

        let _ = std::fs::remove_file(db_file);
    }

    #[cfg(target_os = "linux")] // handle_launchers_resolve_payload só existe no Linux (API local L)
    #[test]
    fn test_launchers_resolve_dom_learned_search_query_and_source_labels() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_local_api_resolve_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        db::set_primary_language("pt-BR").unwrap();

        let mut filters = db::FocusFilters::default();
        filters.launcher_filter_enabled = true;
        filters.launcher_blocked_tags = vec!["Roguelike".to_string()];
        filters.launcher_blocked_names = vec!["Forbidden".to_string()];
        db::set_focus_filters(&filters);

        // Seed an external GOG cached title (no Steam appId) to test cache resolution + label
        steam_api::save_cached_metadata(
            &format!("title:{}", steam_api::normalize_match_text("Cached GOG Roguelike")),
            &steam_api::GameMetadata {
                app_id: None,
                title: "Cached GOG Roguelike".to_string(),
                tags: vec!["Roguelike".to_string()],
                genres: vec!["Indie".to_string()],
                categories: Vec::new(),
                source: "gog".to_string(),
            },
        );

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            // 1. Single-game page learns DOM tags into SQLite, search query resolves, cached GOG resolves with "GOG"
            let payload = serde_json::json!({
                "items": [
                    {
                        "id": "page-1",
                        "title": "Itch Secret Game",
                        "url": "https://indie.itch.io/itch-secret-game",
                        "siteTags": ["Roguelike"],
                        "isSingleGamePage": true
                    },
                    {
                        "id": "cached-gog",
                        "title": "Cached GOG Roguelike",
                        "url": "https://www.gog.com/en/game/cached_gog_roguelike",
                        "siteTags": []
                    },
                    {
                        "id": "search-1",
                        "title": "",
                        "url": "https://store.epicgames.com/en-US/browse?q=Forbidden",
                        "siteTags": []
                    }
                ]
            })
            .to_string();

            let resp_json = handle_launchers_resolve_payload(payload.as_bytes()).await.unwrap();
            assert_eq!(resp_json["success"], true);
            let res = resp_json["results"].as_array().unwrap();
            assert_eq!(res.len(), 3);
            assert_eq!(res[0]["blocked"], true);
            assert_eq!(res[1]["blocked"], true);
            assert!(res[1]["reason"].as_str().unwrap().contains("(GOG)"));
            assert_eq!(res[2]["blocked"], true);

            // 2. Subsequent search card with empty siteTags must match learned DOM tags from SQLite
            let card_payload = serde_json::json!({
                "items": [
                    {
                        "id": "card-1",
                        "title": "Itch Secret Game",
                        "url": "https://itch.io/games",
                        "siteTags": []
                    }
                ]
            })
            .to_string();
            let card_json = handle_launchers_resolve_payload(card_payload.as_bytes()).await.unwrap();
            let card_res = &card_json["results"].as_array().unwrap()[0];
            assert_eq!(card_res["blocked"], true);
            assert!(card_res["reason"].as_str().unwrap().contains("(Página)"));
        });

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn pill_settings_endpoint_reads_and_persists_auto_hide_fullscreen() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_local_api_pill_settings_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).unwrap();

        let initial = handle_pill_settings_payload(false, b"").unwrap();
        assert_eq!(initial["success"], true);
        assert_eq!(initial["autoHideFullscreen"], true);
        assert_eq!(initial["hideWhenAppOpen"], false);

        let off = handle_pill_settings_payload(true, br#"{"autoHideFullscreen":false}"#).unwrap();
        assert_eq!(off["success"], true);
        assert_eq!(off["autoHideFullscreen"], false);
        assert_eq!(off["hideWhenAppOpen"], false);
        assert!(!crate::desktop_pill::auto_hide_fullscreen());

        let on = handle_pill_settings_payload(true, br#"{"auto_hide_fullscreen":true}"#).unwrap();
        assert_eq!(on["success"], true);
        assert_eq!(on["autoHideFullscreen"], true);
        assert!(crate::desktop_pill::auto_hide_fullscreen());

        let app_on = handle_pill_settings_payload(true, br#"{"hideWhenAppOpen":true}"#).unwrap();
        assert_eq!(app_on["success"], true);
        assert_eq!(app_on["hideWhenAppOpen"], true);
        assert!(crate::desktop_pill::hide_when_app_open());

        let app_off = handle_pill_settings_payload(true, br#"{"hide_when_app_open":false}"#).unwrap();
        assert_eq!(app_off["success"], true);
        assert_eq!(app_off["hideWhenAppOpen"], false);
        assert!(!crate::desktop_pill::hide_when_app_open());

        assert!(handle_pill_settings_payload(true, b"not-json").is_err());

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn pill_app_visible_endpoint_updates_heartbeat_and_validates_json() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::desktop_pill::set_app_visible(false);

        let vis = handle_pill_app_visible_payload(br#"{"visible":true}"#).unwrap();
        assert_eq!(vis["success"], true);
        assert_eq!(vis["visible"], true);
        assert!(crate::desktop_pill::app_visible_until().is_some());

        let hid = handle_pill_app_visible_payload(br#"{"visible":false}"#).unwrap();
        assert_eq!(hid["success"], true);
        assert_eq!(hid["visible"], false);
        assert_eq!(crate::desktop_pill::app_visible_until(), None);

        assert!(handle_pill_app_visible_payload(br#"{}"#).is_err());
        assert!(handle_pill_app_visible_payload(br#"{"visible":"yes"}"#).is_err());
        assert!(handle_pill_app_visible_payload(b"not-json").is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn full_block_page_omits_daily_quota_and_token_button() {
        let html = render_blocked_html_pt(
            "YouTube",
            "yt",
            "https://youtube.com",
            "3h",
            2,
            None,
            false,
            1,
            true,
            false,
            None,
        );
        assert!(!html.contains("3h"), "bloqueio total não deve mostrar cota antiga 3h");
        assert!(!html.contains("id=\"btn-token\""), "bloqueio total não deve oferecer botão de token");
        assert!(html.contains("bloqueio total"), "deve explicar que está em bloqueio total");

        let quota_html = render_blocked_html_pt(
            "YouTube",
            "yt",
            "https://youtube.com",
            "3h",
            2,
            None,
            false,
            1,
            false,
            false,
            None,
        );
        assert!(quota_html.contains("3h"));
        assert!(quota_html.contains("id=\"btn-token\""));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn block_page_has_back_button_that_skips_the_blocked_site() {
        let html = render_blocked_html_pt(
            "example.com",
            "parental_win",
            "https://example.com",
            "1h",
            0,
            None,
            false,
            0,
            false,
            false,
            Some("Parental Win"),
        );
        assert!(html.contains("id=\"btn-back\""));
        assert!(html.contains("history.go(-steps)"));
        assert!(html.contains("addEventListener('pagehide'"));
        assert!(html.contains("<title>Site Indisponível - Chronos</title>"));
        assert!(!html.contains("about:blank"), "EXT-W5: nunca mandar a aba para about:blank");
        assert!(html.contains(r#"O site <span class="site-target">example.com</span>"#));
        assert!(!html.contains(r#"O site <span class="site-target">Parental Win</span>"#));
        assert!(html.contains("Regra ativa:"));
        assert!(html.contains("Parental Win"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn fg4_guard_block_page_handles_back_history_and_no_prior_history() {
        let html = render_blocked_html_pt(
            "YouTube",
            "filter_guard",
            "https://youtube.com",
            "Filtro sem suporte neste navegador",
            0,
            Some("filter_unsupported"),
            false,
            0,
            false,
            false,
            None,
        );
        assert!(html.contains("id=\"btn-back\""));
        assert!(html.contains("history.go(-steps)"));
        assert!(html.contains("const isFilterGuard = true;"));
        assert!(
            html.contains("/neutral") && html.contains("location.replace("),
            "FG-4: quando não há página anterior ([youtube.com -> /blocked]), deve sair para /neutral (ou fechar aba) sem laço"
        );
        assert!(!html.contains("about:blank"), "EXT-W5: nunca mandar a aba para about:blank");
        assert!(html.contains("/api/check?from=blockpage&entity=filter_guard"));

        let neutral = render_neutral_html();
        assert!(neutral.contains("Aba Segura - Chronos"));
        assert!(!neutral.contains("about:blank"));
        assert!(!neutral.contains("youtube.com"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn fg4_normal_rule_block_page_regression_preserves_current_behavior() {
        let html = render_blocked_html_pt(
            "example.com",
            "parental_win",
            "https://example.com",
            "1h",
            0,
            None,
            false,
            0,
            false,
            false,
            Some("Parental Win"),
        );
        assert!(html.contains("const isFilterGuard = false;"));
        assert!(html.contains("id=\"btn-back\""));
        assert!(html.contains("history.go(-steps)"));
        assert!(html.contains("addEventListener('pagehide'"));
        assert!(html.contains("<title>Site Indisponível - Chronos</title>"));
        assert!(html.contains("/api/check?from=blockpage&url="));
        assert!(!html.contains("about:blank"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn fg5_guard_block_page_desktop_omits_navegador_focado() {
        let html = render_blocked_html_pt(
            "YouTube",
            "filter_guard",
            "https://youtube.com",
            "Filtro sem suporte neste navegador",
            0,
            Some("filter_unsupported"),
            false,
            0,
            false,
            false,
            None,
        );
        assert!(
            !html.contains("Navegador focado"),
            "FG-5: página da guarda no desktop não deve citar 'Navegador focado'"
        );
        assert!(html.contains("extensão do Chronos"));
        assert!(html.contains("Chrome, Edge, Firefox"));

        let android_html = render_blocked_html_pt_for_platform(
            "YouTube",
            "filter_guard",
            "https://youtube.com",
            "Filtro sem suporte neste navegador",
            0,
            Some("filter_unsupported"),
            false,
            0,
            false,
            false,
            None,
            true,
        );
        assert!(
            android_html.contains("Navegador focado"),
            "FG-5: página da guarda no Android deve manter 'Navegador focado'"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn fg7_desktop_blocked_and_neutral_pages_omit_navegador_focado_and_android_keeps_it() {
        for service in ["YouTube", "Instagram", "TikTok", "Reddit", "X", "LinkedIn"] {
            let desktop_html = render_blocked_html_pt_for_platform(
                service,
                "filter_guard",
                "https://example.com",
                "Filtro sem suporte neste navegador",
                0,
                Some(crate::filter_guard::REASON_FILTER_UNSUPPORTED),
                false,
                0,
                false,
                false,
                None,
                false,
            );
            let localized = crate::i18n::localize_html(&desktop_html);
            for variant in [&desktop_html, &localized] {
                let lower = variant.to_lowercase();
                assert!(
                    !lower.contains("navegador focado") && !lower.contains("focused browser"),
                    "FG-7: desktop /blocked para {service} não deve citar 'Navegador focado'"
                );
            }
            assert!(desktop_html.contains("extensão do Chronos"));
            assert!(desktop_html.contains("Chrome, Edge, Firefox"));

            let android_html = render_blocked_html_pt_for_platform(
                service,
                "filter_guard",
                "https://example.com",
                "Filtro sem suporte neste navegador",
                0,
                Some(crate::filter_guard::REASON_FILTER_UNSUPPORTED),
                false,
                0,
                false,
                false,
                None,
                true,
            );
            assert!(
                android_html.contains("Navegador focado"),
                "FG-7: Android /blocked para {service} deve manter 'Navegador focado' (regressão)"
            );
        }

        let normal_html = render_blocked_html_pt_for_platform(
            "example.com",
            "parental_win",
            "https://example.com",
            "1h",
            0,
            None,
            false,
            0,
            false,
            false,
            Some("Parental Win"),
            false,
        );
        assert!(!normal_html.to_lowercase().contains("navegador focado"));

        let launcher_html = render_launcher_blocked_html(
            "Steam",
            "Detox",
            "https://store.steampowered.com",
            false,
        );
        assert!(!launcher_html.to_lowercase().contains("navegador focado"));

        let neutral_html = render_neutral_html();
        assert!(!neutral_html.to_lowercase().contains("navegador focado"));
    }

    #[test]
    fn json_for_script_escapes_dangerous_chars_and_roundtrips() {
        let cases = [
            "</script><script>alert(1)</script>",
            "<!--comment-->",
            "line\u{2028}sep\u{2029}para",
            "a&amp;b&c",
            "https://example.com/watch?v=123&list=abc#top",
        ];
        for input in cases {
            let escaped = json_for_script(input);
            assert!(!escaped.contains('<'), "raw '<' in {escaped}");
            assert!(!escaped.contains('>'), "raw '>' in {escaped}");
            assert!(!escaped.contains('&'), "raw '&' in {escaped}");
            assert!(!escaped.contains('\u{2028}'), "raw U+2028 in {escaped}");
            assert!(!escaped.contains('\u{2029}'), "raw U+2029 in {escaped}");
            let parsed: String = serde_json::from_str(&escaped).expect("valid JSON string");
            assert_eq!(parsed, input);
        }
        assert_eq!(json_for_script("</script>"), r#""\u003c/script\u003e""#);
        assert_eq!(json_for_script("<!--"), r#""\u003c!--""#);
        assert_eq!(json_for_script("\u{2028}"), r#""\u2028""#);
        assert_eq!(json_for_script("&amp;"), r#""\u0026amp;""#);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn blocked_page_escapes_script_injection_in_url_entity_and_name() {
        let html = render_blocked_html_pt(
            "<!--name-->&amp;\u{2028}",
            "</script><script>alert(2)</script>",
            "https://evil.local/?q=</script><script>alert(1)</script>&x=1\u{2029}",
            "1h",
            1,
            None,
            false,
            0,
            false,
            false,
            None,
        );
        assert!(!html.contains("</script><script>"));
        assert!(!html.contains("<!--name-->"));
        let script_start = html.find("<script>").expect("script tag");
        let script_end = html[script_start..].find("</script>").expect("closing script") + script_start;
        let script_block = &html[script_start..script_end];
        assert!(!script_block.contains('\u{2028}'));
        assert!(!script_block.contains('\u{2029}'));
        assert!(html.contains(r#"\u003c/script\u003e\u003cscript\u003ealert(1)\u003c/script\u003e"#));
        assert!(html.contains(r#"\u003c!--name--\u003e\u0026amp;\u2028"#));
    }

    #[test]
    fn record_extension_report_refreshes_in_memory_freshness_across_heartbeats() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("chronos_ext_rep_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let prev = std::env::var_os("CHRONOS_DATA_DIR");
        std::env::set_var("CHRONOS_DATA_DIR", &dir);

        record_extension_report("edge", "1.1.200");
        let reps = extension_reports();
        let edge = reps.iter().find(|(b, _, _)| b == "edge").expect("edge report present");
        assert_eq!(edge.1, "1.1.200");
        assert!(edge.2 >= 0 && edge.2 < 5_000);

        if let Some(p) = prev {
            std::env::set_var("CHRONOS_DATA_DIR", p);
        } else {
            std::env::remove_var("CHRONOS_DATA_DIR");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn record_extension_internal_tab_tracks_flips_and_expires_after_10s() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        internal_tab_cache().lock().clear();

        let t0 = 1_700_000_000_000i64;
        assert!(record_extension_internal_tab_at("edge", "rep1", true, t0));
        // Duplicate true does not flip
        assert!(!record_extension_internal_tab_at("edge", "rep1", true, t0 + 1_500));

        let reps_fresh = internal_tab_reports_at(t0 + 5_000);
        assert!(reps_fresh.iter().any(|(b, flag, age)| b == "edge" && *flag && *age == 3_500));

        // Explicit false flips back
        assert!(record_extension_internal_tab_at("edge", "rep1", false, t0 + 6_000));
        assert!(!record_extension_internal_tab_at("edge", "rep1", false, t0 + 7_000));

        // Stale > 10s report is aged out and next true flips cleanly
        assert!(record_extension_internal_tab_at("firefox", "rep2", true, t0 + 8_000));
        let reps_stale = internal_tab_reports_at(t0 + 19_000);
        assert!(reps_stale
            .iter()
            .any(|(b, flag, age)| b == "firefox" && *flag && *age > INTERNAL_TAB_MAX_AGE_MS));
        assert!(record_extension_internal_tab_at("firefox", "rep2", true, t0 + 19_000));
        internal_tab_cache().lock().clear();
    }

    #[test]
    fn gray_w1_record_via_windows_bridge_stores_validates_and_expires_at_exact_10s() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        internal_tab_cache().lock().clear();

        // 1. Caminho do W (FRB `api::simple::record_extension_internal_tab`) registra em `internal_tab_reports()`
        crate::api::simple::record_extension_internal_tab(
            "Edge".to_string(),
            "rep_win_1".to_string(),
            true,
        );
        let reps = internal_tab_reports();
        assert!(
            reps.iter().any(|(b, flag, age)| b == "edge" && *flag && *age <= INTERNAL_TAB_MAX_AGE_MS),
            "expected edge internal tab report via FRB bridge, got {reps:?}"
        );

        // 2. Entradas inválidas (browser/reporter vazio ou > 24 chars) devem ser ignoradas
        internal_tab_cache().lock().clear();
        crate::api::simple::record_extension_internal_tab("".to_string(), "rep1".to_string(), true);
        crate::api::simple::record_extension_internal_tab("b".repeat(25), "rep1".to_string(), true);
        crate::api::simple::record_extension_internal_tab("edge".to_string(), "".to_string(), true);
        crate::api::simple::record_extension_internal_tab("edge".to_string(), "r".repeat(25), true);
        assert!(
            internal_tab_reports().is_empty(),
            "invalid browser/reporter must be ignored, got {:?}",
            internal_tab_reports()
        );

        // 3. Limite exato de 10 s: 10_000 ms ainda ativo, 10_001 ms descartado
        let t0 = 1_700_000_000_000i64;
        assert!(record_extension_internal_tab_at("edge", "rep_ttl", true, t0));
        assert!(has_fresh_internal_tab_report_at(t0 + 10_000));
        assert!(!has_fresh_internal_tab_report_at(t0 + 10_001));
        internal_tab_cache().lock().clear();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn sec1_origin_and_cors_enforced_across_all_api_routes_and_preflight() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_sec1_origin_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        db::set_primary_language("pt-BR").unwrap();
        crate::engine::save_rule(
            "yt_sec1",
            "YouTube",
            1800,
            "SELF_CONTROL",
            "SITE",
            "youtube.com",
            None,
            None,
        )
        .unwrap();

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};

            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let server_task = tokio::spawn(async move {
                loop {
                    let Ok((stream, _)) = listener.accept().await else {
                        break;
                    };
                    tokio::spawn(async move {
                        let _ = handle_api_connection_on_port(stream, port).await;
                    });
                }
            });

            async fn send_raw(
                port: u16,
                method: &str,
                path: &str,
                origin: Option<&str>,
                body: Option<&str>,
                read_headers_only: bool,
            ) -> (u16, String, String) {
                let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
                let mut req = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
                if let Some(o) = origin {
                    req.push_str(&format!("Origin: {o}\r\n"));
                }
                if let Some(b) = body {
                    req.push_str(&format!(
                        "Content-Type: application/json\r\nContent-Length: {}\r\n",
                        b.len()
                    ));
                }
                req.push_str("\r\n");
                if let Some(b) = body {
                    req.push_str(b);
                }
                stream.write_all(req.as_bytes()).await.unwrap();
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                loop {
                    let n = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buf))
                        .await
                        .expect("http read timeout")
                        .unwrap();
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                    if read_headers_only && raw.windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
                let text = String::from_utf8_lossy(&raw).into_owned();
                let (head, resp_body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
                let status = head
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .and_then(|s| s.parse::<u16>().ok())
                    .unwrap_or(0);
                (status, head.to_string(), resp_body.to_string())
            }

            fn header_value(head: &str, name: &str) -> Option<String> {
                let needle = format!("{}:", name.to_ascii_lowercase());
                for line in head.lines().skip(1) {
                    let lower = line.to_ascii_lowercase();
                    if lower.starts_with(&needle) {
                        return Some(line[needle.len()..].trim().to_string());
                    }
                }
                None
            }

            let own_origin = format!("http://127.0.0.1:{port}");
            let chrome_origin = "chrome-extension://jmbcpjljbgjabggbblfajojeahficjgi";
            let firefox_origin = "moz-extension://x";

            let routes: Vec<(&str, &str, Option<&str>, bool)> = vec![
                ("POST", "/api/emergency-token?entityId=yt_sec1", Some(r#"{"entityId":"yt_sec1"}"#), false),
                ("POST", "/api/breath/start", Some(r#"{"entityId":"yt_sec1"}"#), false),
                ("POST", "/api/breath/complete", Some(r#"{"entityId":"yt_sec1","entity":"youtube.com"}"#), false),
                ("POST", "/api/breath/give-up", Some(r#"{"entityId":"yt_sec1","entity":"youtube.com"}"#), false),
                ("POST", "/api/attempt", Some(r#"{"entityId":"yt_sec1","entity":"youtube.com","kind":"blocked"}"#), false),
                ("GET", "/api/tab_closed", None, false),
                ("POST", "/api/pill/settings", Some(r#"{"autoHideFullscreen":true}"#), false),
                ("POST", "/api/pill/app-visible", Some(r#"{"visible":true}"#), false),
                ("POST", "/api/pill/toggle", None, false),
                ("POST", "/api/adult/log?url=https%3A%2F%2Freddit.com%2Fr%2Fnsfw&kind=reddit", Some(r#"{"url":"https://reddit.com/r/nsfw","kind":"reddit"}"#), false),
                ("POST", "/api/nudge", None, false),
                ("GET", "/api/ext/diag?reporter=test&msg=ok", None, false),
                ("POST", "/api/focus-filters", Some(r#"{}"#), false),
                ("POST", "/api/language", Some(r#"{"primaryLanguage":"pt-BR"}"#), false),
                ("GET", "/api/check?url=https%3A%2F%2Fyoutube.com", None, false),
                ("GET", "/api/status", None, false),
                ("GET", "/api/events", None, true),
                ("GET", "/api/focus-filters", None, false),
                ("GET", "/api/youtube/types", None, false),
                ("POST", "/api/youtube/classify", Some(r#"{"items":[]}"#), false),
                ("GET", "/api/launchers/tags", None, false),
                ("GET", "/api/launchers/autocomplete?kind=tag&q=acao", None, false),
                ("POST", "/api/launchers/resolve", Some(r#"{"items":[]}"#), false),
            ];

            for (method, path, body, sse) in &routes {
                // Disallowed origins -> 403 and NO Access-Control-Allow-Origin
                for bad in [
                    "https://evil.example",
                    "null",
                    "http://127.0.0.1:9999",
                    "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                    "chrome-extension://cpcdmnfkdoafiocpgeiilpgiehlonpmf",
                ] {
                    let (status, head, _) = send_raw(port, method, path, Some(bad), *body, *sse).await;
                    assert_eq!(status, 403, "{method} {path} with bad Origin {bad} must return 403, got {status}");
                    assert!(
                        header_value(&head, "access-control-allow-origin").is_none(),
                        "{method} {path} with bad Origin {bad} must not return Allow-Origin"
                    );
                }

                // Absent Origin -> 403 on CA-1 breath/token routes; 200 (without Allow-Origin: *) elsewhere
                let (route_path, _) = split_path_and_query(path);
                let (status_no, head_no, _) = send_raw(port, method, path, None, *body, *sse).await;
                let expected_no = if route_requires_origin(route_path) { 403 } else { 200 };
                assert_eq!(
                    status_no, expected_no,
                    "{method} {path} without Origin must return {expected_no}, got {status_no}"
                );
                assert!(
                    header_value(&head_no, "access-control-allow-origin").is_none(),
                    "{method} {path} without Origin must not emit Allow-Origin"
                );

                // Allowed origins -> 200 and exact echoed Access-Control-Allow-Origin
                for good in [chrome_origin, firefox_origin, own_origin.as_str()] {
                    let (status_ok, head_ok, _) = send_raw(port, method, path, Some(good), *body, *sse).await;
                    assert_eq!(status_ok, 200, "{method} {path} with Origin {good} must succeed, got {status_ok}");
                    assert_eq!(
                        header_value(&head_ok, "access-control-allow-origin").as_deref(),
                        Some(good),
                        "{method} {path} must echo allowed Origin {good}"
                    );
                    assert_ne!(
                        header_value(&head_ok, "access-control-allow-origin").as_deref(),
                        Some("*")
                    );
                }
            }

            // Preflight OPTIONS checks
            for path in ["/api/emergency-token", "/api/breath/complete", "/api/check"] {
                for bad in ["https://evil.example", "null"] {
                    let (status, head, _) = send_raw(port, "OPTIONS", path, Some(bad), None, false).await;
                    assert_eq!(status, 403, "OPTIONS {path} with bad Origin {bad} must be 403");
                    assert!(header_value(&head, "access-control-allow-origin").is_none());
                }
                for good in [chrome_origin, firefox_origin, own_origin.as_str()] {
                    let (status, head, _) = send_raw(port, "OPTIONS", path, Some(good), None, false).await;
                    assert_eq!(status, 204, "OPTIONS {path} with good Origin {good} must be 204");
                    assert_eq!(header_value(&head, "access-control-allow-origin").as_deref(), Some(good));
                }
            }

            server_task.abort();
        });

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn sec1_rodada2_origin_accepts_fixed_and_registered_ids_and_rejects_unknown_edge_id() {
        assert!(validate_origin_with_registered(
            "chrome-extension://jmbcpjljbgjabggbblfajojeahficjgi",
            4545,
            &[],
        ));
        assert!(!validate_origin_with_registered(
            "chrome-extension://cpcdmnfkdoafiocpgeiilpgiehlonpmf",
            4545,
            &[],
        ));
        assert!(validate_origin_with_registered(
            "moz-extension://9a8b7c6d-1234-5678-9abc-def012345678",
            4545,
            &[],
        ));
        let registered = vec!["bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_string()];
        assert!(validate_origin_with_registered(
            "chrome-extension://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            4545,
            &registered,
        ));
        assert!(!validate_origin_with_registered(
            "chrome-extension://cpcdmnfkdoafiocpgeiilpgiehlonpmf",
            4545,
            &registered,
        ));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn parent_token_local_api_and_blocked_html_refuse_guardian_managed_rule() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_parent_token_api_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        db::set_primary_language("pt-BR").unwrap();

        {
            let conn = db::get_conn().lock();
            conn.execute(
                "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('app_mode', 'PARENTAL', 1)
                 ON CONFLICT(key) DO UPDATE SET value = 'PARENTAL'",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('device_role', 'CHILD', 1)
                 ON CONFLICT(key) DO UPDATE SET value = 'CHILD'",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, updated_at_utc, target_type, pattern, guardian_managed, origin_device_id)
                 VALUES ('yt_parent', 'YouTube Pai', 1800, 0, 'PARENTAL', 100, 'SITE', 'youtube.com', 1, 'DEV-PAI')",
                [],
            )
            .unwrap();
        }
        crate::engine::save_rule(
            "ig_own",
            "Instagram",
            1800,
            "SELF_CONTROL",
            "SITE",
            "instagram.com",
            None,
            None,
        )
        .unwrap();

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};

            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let server_task = tokio::spawn(async move {
                loop {
                    let Ok((stream, _)) = listener.accept().await else {
                        break;
                    };
                    tokio::spawn(async move {
                        let _ = handle_api_connection_on_port(stream, port).await;
                    });
                }
            });

            async fn send_req(
                port: u16,
                method: &str,
                path: &str,
                origin: Option<&str>,
                body: Option<&str>,
            ) -> (u16, String) {
                let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
                let mut req = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
                if let Some(orig) = origin {
                    req.push_str(&format!("Origin: {orig}\r\n"));
                }
                if let Some(b) = body {
                    req.push_str(&format!(
                        "Content-Type: application/json\r\nContent-Length: {}\r\n",
                        b.len()
                    ));
                }
                req.push_str("\r\n");
                if let Some(b) = body {
                    req.push_str(b);
                }
                stream.write_all(req.as_bytes()).await.unwrap();
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                loop {
                    let n = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buf))
                        .await
                        .expect("http read timeout")
                        .unwrap();
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                }
                let text = String::from_utf8_lossy(&raw).into_owned();
                let (head, resp_body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
                let status = head
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .and_then(|s| s.parse::<u16>().ok())
                    .unwrap_or(0);
                (status, resp_body.to_string())
            }

            let own_origin = format!("http://127.0.0.1:{port}");

            // 1. /api/emergency-token refuses guardian-managed rule
            let (st_api, body_api) = send_req(
                port,
                "POST",
                "/api/emergency-token?entityId=yt_parent",
                Some(&own_origin),
                Some(r#"{"entityId":"yt_parent"}"#),
            )
            .await;
            assert_eq!(st_api, 200);
            let json_api: serde_json::Value = serde_json::from_str(&body_api).unwrap();
            assert_eq!(json_api["success"], false);
            assert_eq!(
                json_api["message"],
                "Regras do responsável não aceitam token de emergência."
            );
            assert_eq!(db::get_database_stats().unwrap().emergency_tokens, 2);

            // 2. /blocked for guardian-managed rule hides btn-token and shows message
            let (st_html, html_parent) = send_req(
                port,
                "GET",
                "/blocked?entity=yt_parent&url=https%3A%2F%2Fyoutube.com",
                None,
                None,
            )
            .await;
            assert_eq!(st_html, 200);
            assert!(
                !html_parent.contains("id=\"btn-token\""),
                "guardian-managed /blocked must hide emergency token button"
            );
            assert!(
                html_parent.contains("Regras do responsável não aceitam token de emergência."),
                "guardian-managed /blocked must show refusal message"
            );

            // 3. /blocked for own rule still shows btn-token (regression)
            let (st_own_html, html_own) = send_req(
                port,
                "GET",
                "/blocked?entity=ig_own&url=https%3A%2F%2Finstagram.com",
                None,
                None,
            )
            .await;
            assert_eq!(st_own_html, 200);
            assert!(html_own.contains("id=\"btn-token\""));

            // 4. /api/emergency-token accepts own rule (regression)
            let (st_own_api, body_own_api) = send_req(
                port,
                "POST",
                "/api/emergency-token?entityId=ig_own",
                Some(&own_origin),
                Some(r#"{"entityId":"ig_own"}"#),
            )
            .await;
            assert_eq!(st_own_api, 200);
            let json_own: serde_json::Value = serde_json::from_str(&body_own_api).unwrap();
            assert_eq!(json_own["success"], true);
            assert_eq!(db::get_database_stats().unwrap().emergency_tokens, 1);

            server_task.abort();
        });

        let _ = std::fs::remove_file(db_file);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn bp_lat_r2_nav_timeline_route_origin_and_release_404() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("chronos_nav_tl_rust_{}_{}", std::process::id(), nanos));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        crate::profile::set_app_data_dir(dir.to_str().unwrap());

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};

            let dev_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));

            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let dev_flag_srv = dev_flag.clone();
            let server_task = tokio::spawn(async move {
                loop {
                    let Ok((stream, _)) = listener.accept().await else {
                        break;
                    };
                    let flag = dev_flag_srv.clone();
                    tokio::spawn(async move {
                        let is_dev = flag.load(Ordering::SeqCst);
                        let _ = handle_api_connection_on_port_with_profile(stream, port, is_dev).await;
                    });
                }
            });

            async fn send_req(
                port: u16,
                method: &str,
                path: &str,
                origin: Option<&str>,
                body: Option<&str>,
            ) -> (u16, Option<String>, String) {
                let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
                let mut req = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
                if let Some(o) = origin {
                    req.push_str(&format!("Origin: {o}\r\n"));
                }
                if let Some(b) = body {
                    req.push_str(&format!(
                        "Content-Type: application/json\r\nContent-Length: {}\r\n",
                        b.len()
                    ));
                }
                req.push_str("\r\n");
                if let Some(b) = body {
                    req.push_str(b);
                }
                stream.write_all(req.as_bytes()).await.unwrap();
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                loop {
                    let n = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buf))
                        .await
                        .expect("http read timeout")
                        .unwrap();
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                }
                let text = String::from_utf8_lossy(&raw).into_owned();
                let (head, resp_body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
                let status = head
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .and_then(|s| s.parse::<u16>().ok())
                    .unwrap_or(0);
                let allow_origin = head.lines().skip(1).find_map(|line| {
                    let lower = line.to_ascii_lowercase();
                    lower
                        .strip_prefix("access-control-allow-origin:")
                        .map(|_| line.split_once(':').unwrap().1.trim().to_string())
                });
                (status, allow_origin, resp_body.to_string())
            }

            let chrome_origin = "chrome-extension://jmbcpjljbgjabggbblfajojeahficjgi";
            let firefox_origin = "moz-extension://chronos-test-id";

            // Release: rota responde 404
            dev_flag.store(false, Ordering::SeqCst);
            let (st_rel, _, _) = send_req(
                port,
                "POST",
                "/api/debug/nav-timeline",
                Some(chrome_origin),
                Some(r#"{"events":[{"event":"onBeforeNavigate","url":"https://example.com","dtMs":0}]}"#),
            )
            .await;
            assert_eq!(st_rel, 404, "release deve responder 404 em /api/debug/nav-timeline");
            assert!(!dir.join("nav_timeline.log").exists());

            // Dev: origem de página web é recusada (403)
            dev_flag.store(true, Ordering::SeqCst);
            for bad in [
                "https://evil.example",
                "http://example.com",
                "null",
                "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            ] {
                let (st_bad, allow, _) = send_req(
                    port,
                    "POST",
                    "/api/debug/nav-timeline",
                    Some(bad),
                    Some(r#"{"events":[]}"#),
                )
                .await;
                assert_eq!(st_bad, 403, "origem inválida {bad} deve dar 403");
                assert!(allow.is_none());
            }

            // Dev: GET não permitido (405)
            let (st_get, _, _) = send_req(port, "GET", "/api/debug/nav-timeline", Some(chrome_origin), None).await;
            assert_eq!(st_get, 405);

            // Dev: extensão Chrome e Firefox aceitas (200) e grava nav_timeline.log
            let (st_ok, allow_ok, _) = send_req(
                port,
                "POST",
                "/api/debug/nav-timeline",
                Some(chrome_origin),
                Some(r#"{"events":[{"navId":"42-1","t0":1733260000000,"dtMs":0,"tabId":42,"url":"https://example.com/a","event":"onBeforeNavigate"},{"navId":"42-1","t0":1733260000000,"dtMs":15,"tabId":42,"url":"https://example.com/a","event":"redirectToBlockPage","path":"onBeforeNavigate:verdict:rule"}]}"#),
            )
            .await;
            assert_eq!(st_ok, 200);
            assert_eq!(allow_ok.as_deref(), Some(chrome_origin));

            let (st_ff, allow_ff, _) = send_req(
                port,
                "POST",
                "/api/debug/nav-timeline",
                Some(firefox_origin),
                Some(r#"{"events":[{"navId":"43-1","t0":1733260001000,"dtMs":0,"tabId":43,"url":"https://reddit.com/","event":"onBeforeNavigate"}]}"#),
            )
            .await;
            assert_eq!(st_ff, 200);
            assert_eq!(allow_ff.as_deref(), Some(firefox_origin));

            let content = std::fs::read_to_string(dir.join("nav_timeline.log")).expect("nav_timeline.log deve existir");
            assert!(content.contains("onBeforeNavigate"));
            assert!(content.contains("redirectToBlockPage"));
            assert!(content.contains("https://example.com/a"));
            assert!(content.contains("https://reddit.com/"));

            server_task.abort();
        });

        crate::profile::clear_app_data_dir_for_test();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn bp_lat_r2_nav_timeline_log_rotates_at_256kb() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("chronos_nav_tl_rot_{}_{}", std::process::id(), nanos));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        crate::profile::set_app_data_dir(dir.to_str().unwrap());

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};

            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let server_task = tokio::spawn(async move {
                loop {
                    let Ok((stream, _)) = listener.accept().await else {
                        break;
                    };
                    tokio::spawn(async move {
                        let _ = handle_api_connection_on_port_with_profile(stream, port, true).await;
                    });
                }
            });

            let padding = "x".repeat(180);
            for batch in 0..26usize {
                let events: Vec<serde_json::Value> = (0..50usize)
                    .map(|i| {
                        let seq = batch * 50 + i;
                        serde_json::json!({
                            "navId": format!("rot-{seq}"),
                            "t0": 1733260000000i64 + seq as i64,
                            "dtMs": 12,
                            "tabId": 7,
                            "url": format!("https://example.com/item/{seq}/{padding}"),
                            "event": "chronosFetch_attempt",
                            "port": 5545,
                            "ok": true,
                        })
                    })
                    .collect();
                let body = serde_json::json!({ "events": events }).to_string();
                let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
                let req = format!(
                    "POST /api/debug/nav-timeline HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: chrome-extension://jmbcpjljbgjabggbblfajojeahficjgi\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(req.as_bytes()).await.unwrap();
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                loop {
                    let n = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buf))
                        .await
                        .unwrap()
                        .unwrap();
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                }
                let text = String::from_utf8_lossy(&raw);
                assert!(text.starts_with("HTTP/1.1 200 OK"), "esperado 200 OK, obtido: {text}");
            }

            server_task.abort();
        });

        let log_path = dir.join("nav_timeline.log");
        let rotated_path = dir.join("nav_timeline.log.1");
        assert!(rotated_path.exists(), "esperado nav_timeline.log.1 após passar de 256 KB");
        assert!(log_path.exists());
        let active_len = std::fs::metadata(&log_path).unwrap().len();
        let rotated_len = std::fs::metadata(&rotated_path).unwrap().len();
        const MAX_BYTES: u64 = 256 * 1024;
        assert!(rotated_len > 0 && rotated_len <= MAX_BYTES);
        assert!(active_len <= MAX_BYTES);
        let content = std::fs::read_to_string(&log_path).unwrap();
        assert!(content.contains("rot-1299"));

        crate::profile::clear_app_data_dir_for_test();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn bp_focus_api_check_and_blocked_page() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let db_file = std::env::temp_dir().join(format!("chronos_bp_focus_{nanos}.db"));
        assert!(db::init_db(db_file.to_str().unwrap()).is_ok());
        db::set_primary_language("pt-BR").unwrap();

        struct RuntimeClockReset;
        impl Drop for RuntimeClockReset {
            fn drop(&mut self) {
                crate::trusted_time::clear_runtime_offset();
            }
        }
        // Fixa o relógio base ao meio-dia UTC (longe da meia-noite em UTC, BRT e JST)
        // para que (now - 6600) pertença ao mesmo dia local que `now`.
        const FIXED_NOON_UTC: i64 = 1_797_336_000; // 2026-12-15 12:00:00 UTC
        let dev_off = crate::trusted_time::dev_time_offset_secs();
        crate::trusted_time::set_runtime_offset(
            FIXED_NOON_UTC - crate::trusted_time::system_now_secs() - dev_off,
        );
        let _clock_guard = RuntimeClockReset;

        let now = crate::trusted_time::now_secs();
        crate::engine::save_rule(
            "reddit",
            "Reddit",
            6600,
            "SELF_CONTROL",
            "SITE",
            "reddit.com",
            None,
            None,
        )
        .unwrap();
        let pomo = crate::pomodoro::start(
            crate::pomodoro::PomodoroConfig {
                focus_secs: 1500,
                break_secs: 300,
                cycles: 1,
            },
            now,
        )
        .unwrap();

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};

            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let server_task = tokio::spawn(async move {
                loop {
                    let Ok((stream, _)) = listener.accept().await else {
                        break;
                    };
                    tokio::spawn(async move {
                        let _ = handle_api_connection_on_port(stream, port).await;
                    });
                }
            });

            async fn get_path(port: u16, path: &str) -> (u16, String) {
                let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
                let req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
                stream.write_all(req.as_bytes()).await.unwrap();
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                loop {
                    let n = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buf))
                        .await
                        .expect("http read timeout")
                        .unwrap();
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                }
                let text = String::from_utf8_lossy(&raw).into_owned();
                let (head, resp_body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
                let status = head
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .and_then(|s| s.parse::<u16>().ok())
                    .unwrap_or(0);
                (status, resp_body.to_string())
            }

            // 1. /api/check com foco ativo -> blockReason:"focus" e focusEndsAt
            let (st_chk, body_chk) = get_path(port, "/api/check?url=https%3A%2F%2Fwww.reddit.com%2F").await;
            assert_eq!(st_chk, 200);
            let json_chk: serde_json::Value = serde_json::from_str(&body_chk).unwrap();
            assert_eq!(json_chk["blocked"], true);
            assert_eq!(json_chk["blockReason"], "focus");
            assert_eq!(json_chk["focusEndsAt"], pomo.phase_ends_utc);

            // 2. /blocked com reason=focus e sem reason (foco ativo ao montar) -> selo, texto, hora do fim, sem token
            for path in [
                "/blocked?entity=reddit&site=reddit.com&reason=focus&url=https%3A%2F%2Fwww.reddit.com%2F",
                "/blocked?entity=reddit&site=reddit.com&url=https%3A%2F%2Fwww.reddit.com%2F",
            ] {
                let (st, html) = get_path(port, path).await;
                assert_eq!(st, 200);
                assert!(html.contains("Modo Foco (Pomodoro)"), "{path}");
                assert!(html.contains("fica bloqueado até o fim do foco"), "{path}");
                assert!(html.contains("(fim do foco)"), "{path}");
                assert!(!html.contains("id=\"btn-token\""), "{path}");
                assert!(!html.contains("Amanhã à meia-noite"), "{path}");
                assert!(html.contains("/api/check?from=blockpage&url="), "{path}");
                let en_html = crate::i18n::localize_html_in(&html, "en-US");
                assert!(en_html.contains("Focus Mode (Pomodoro)"), "{path}");
                assert!(en_html.contains("is blocked until focus ends."), "{path}");
                assert!(en_html.contains("(end of focus)"), "{path}");
            }

            // 3. Foco termina -> /api/check?from=blockpage libera (BP-8)
            crate::pomodoro::stop().unwrap();
            let (st_after, body_after) =
                get_path(port, "/api/check?from=blockpage&url=https%3A%2F%2Fwww.reddit.com%2F").await;
            assert_eq!(st_after, 200);
            let json_after: serde_json::Value = serde_json::from_str(&body_after).unwrap();
            assert_eq!(json_after["blocked"], false);

            // 4. Sem foco e cota esgotada -> sem blockReason:"focus", /blocked volta ao texto de cota + token
            crate::engine::record_usage_interval("reddit.com", now - 6600, now);
            let (st_q, body_q) = get_path(port, "/api/check?url=https%3A%2F%2Fwww.reddit.com%2F").await;
            assert_eq!(st_q, 200);
            let json_q: serde_json::Value = serde_json::from_str(&body_q).unwrap();
            assert_eq!(json_q["blocked"], true);
            assert!(json_q.get("blockReason").is_none());
            assert!(json_q.get("focusEndsAt").is_none());

            let (st_q_html, html_q) =
                get_path(port, "/blocked?entity=reddit&site=reddit.com&url=https%3A%2F%2Fwww.reddit.com%2F").await;
            assert_eq!(st_q_html, 200);
            assert!(html_q.contains("Limite de Tempo Esgotado"));
            assert!(html_q.contains("Amanhã à meia-noite"));
            assert!(html_q.contains("id=\"btn-token\""));

            server_task.abort();
        });

        let _ = std::fs::remove_file(db_file);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn tz_lock_e3b2_4_local_api_hhmm_follows_locked_tz() {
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

        db::init_db(":memory:").unwrap();
        db::set_config(crate::locked_tz::CONFIG_KEY, "America/Sao_Paulo").unwrap();
        crate::locked_tz::set_cache_for_test(
            jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap(),
        );

        // 2026-07-17 22:15 SP (-03:00) = 2026-07-18 01:15 UTC = 2026-07-18 02:15 Lisbon
        let ts = jiff::civil::date(2026, 7, 18)
            .at(1, 15, 0, 0)
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .unwrap()
            .timestamp()
            .as_second();
        assert_eq!(format_local_hhmm(ts).as_deref(), Some("22:15"));
    }

    #[cfg(target_os = "linux")] // servidor HTTP local_api (TcpListener + handle_api_connection_on_port) só existe no Linux
    #[test]
    fn self_block_api_check_and_blocked_page_never_block_chronos_pages() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_self_block_local_api_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");

        // Regra antiga SITE 127.0.0.1 + bloqueio total + +18 ativo
        {
            let conn = db::get_conn().lock();
            conn.execute(
                "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, updated_at_utc, target_type, pattern)
                 VALUES ('local_rule', 'Local', 0, 1, 'SELF_CONTROL', 1000, 'SITE', '127.0.0.1,localhost:5545')",
                [],
            ).unwrap();
        }
        let mut af = crate::adult::settings();
        af.enabled = true;
        let _ = crate::adult::save_settings(af, false);

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};

            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let server_task = tokio::spawn(async move {
                loop {
                    let Ok((stream, _)) = listener.accept().await else {
                        break;
                    };
                    tokio::spawn(async move {
                        let _ = handle_api_connection_on_port(stream, port).await;
                    });
                }
            });

            async fn get_path(port: u16, path: &str) -> (u16, String) {
                let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
                let req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
                stream.write_all(req.as_bytes()).await.unwrap();
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                loop {
                    let n = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buf))
                        .await
                        .expect("http read timeout")
                        .unwrap();
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                }
                let text = String::from_utf8_lossy(&raw).into_owned();
                let (head, resp_body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
                let status = head
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .and_then(|s| s.parse::<u16>().ok())
                    .unwrap_or(0);
                (status, resp_body.to_string())
            }

            for url in [
                "http://127.0.0.1:5545/blocked",
                "http://localhost:5545/",
                "http://127.0.0.1:4545/blocked.html",
                "chrome-extension://abcdefghijklmnop/breath.html",
                "moz-extension://1234-5678/popup.html",
            ] {
                let path = format!("/api/check?url={}", crate::steam_api::url_encode(url));
                let (st, body) = get_path(port, &path).await;
                assert_eq!(st, 200, "{url}");
                let v: serde_json::Value = serde_json::from_str(&body).unwrap();
                assert_eq!(v["blocked"], serde_json::json!(false), "{url} nunca pode retornar blocked:true ({body})");
            }

            let (st_blk, body_blk) = get_path(port, "/blocked?entity=local_rule&site=example.com").await;
            assert_eq!(st_blk, 200, "GET /blocked deve responder 200 sem redirecionar em laço");
            assert!(body_blk.contains("<html") && body_blk.contains("Chronos"), "/blocked deve renderizar HTML normal");

            server_task.abort();
        });

        let _ = std::fs::remove_file(&db_file);
    }

    #[cfg(target_os = "linux")] // servidor HTTP local_api (TcpListener + handle_api_connection_on_port) só existe no Linux
    #[test]
    fn uninstall_home_l_2c_proxy_pac_respects_anti_cheat_and_keeps_localhost_direct() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_pac_2c_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        let _ = crate::engine::debug_disable_anti_cheat();

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};

            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let server_task = tokio::spawn(async move {
                loop {
                    let Ok((stream, _)) = listener.accept().await else {
                        break;
                    };
                    tokio::spawn(async move {
                        let _ = handle_api_connection_on_port(stream, port).await;
                    });
                }
            });

            async fn get_pac(port: u16) -> String {
                let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
                let req = format!("GET /proxy.pac HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
                stream.write_all(req.as_bytes()).await.unwrap();
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                loop {
                    let n = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buf))
                        .await
                        .expect("http read timeout")
                        .unwrap();
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&buf[..n]);
                }
                let text = String::from_utf8_lossy(&raw).into_owned();
                text.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default()
            }

            // 1. AB OFF -> ; DIRECT present, localhost/127.* DIRECT
            let pac_off = get_pac(port).await;
            assert!(pac_off.contains("; DIRECT"), "AB off deve ter fallback DIRECT: {pac_off}");
            assert!(pac_off.contains(r#"return "DIRECT";"#));
            assert!(pac_off.contains(r#"shExpMatch(host, "127.*")"#));
            assert!(pac_off.contains(r#"host === "localhost""#));

            // 2. AB ON -> PROXY 127.0.0.1:<port> WITHOUT ; DIRECT, localhost/127.* still DIRECT
            crate::engine::enable_anti_cheat("CHALLENGE", None).expect("enable ab");
            let pac_on = get_pac(port).await;
            assert!(
                pac_on.contains(&format!(r#"return "PROXY 127.0.0.1:{}";"#, crate::profile::proxy_port())),
                "AB on deve retornar proxy sem fallback: {pac_on}"
            );
            assert!(!pac_on.contains("; DIRECT"), "AB on nao pode conter '; DIRECT': {pac_on}");
            assert!(pac_on.contains(r#"return "DIRECT";"#));
            assert!(pac_on.contains(r#"shExpMatch(host, "127.*")"#));
            assert!(pac_on.contains(r#"host === "localhost""#));
            assert!(pac_on.contains(r#"host === "::1""#));

            // 3. AB OFF again -> ; DIRECT restored
            crate::engine::debug_disable_anti_cheat().expect("disable ab");
            let pac_back = get_pac(port).await;
            assert!(pac_back.contains("; DIRECT"), "AB off deve restaurar '; DIRECT': {pac_back}");

            server_task.abort();
        });

        #[cfg(target_os = "linux")]
        {
            let tmp_home = std::env::temp_dir().join(format!("chronos_2c_home_pac_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&tmp_home);
            let ca_dir = tmp_home.join(".local/share/chronos/ca");
            std::fs::create_dir_all(&ca_dir).unwrap();
            sync_user_pac_files_in_home(&tmp_home, 4546, true);
            let p1 = std::fs::read_to_string(tmp_home.join(".local/share/chronos/proxy.pac")).unwrap();
            let p2 = std::fs::read_to_string(ca_dir.join("proxy.pac")).unwrap();
            assert!(p1.contains(r#"return "PROXY 127.0.0.1:4546";"#));
            assert!(!p1.contains("; DIRECT"));
            assert_eq!(p1, p2);
            sync_user_pac_files_in_home(&tmp_home, 4546, false);
            let p3 = std::fs::read_to_string(tmp_home.join(".local/share/chronos/proxy.pac")).unwrap();
            assert!(p3.contains(r#"return "PROXY 127.0.0.1:4546; DIRECT";"#));
            let _ = std::fs::remove_dir_all(&tmp_home);
        }

        let _ = std::fs::remove_file(&db_file);
    }

    #[test]
    fn uninstall_home_l_2c_ab_change_sync_does_not_invoke_pkexec() {
        let src = include_str!("local_api.rs");
        let start = src
            .find("pub fn sync_linux_pac_and_guard_on_ab_change(")
            .expect("sync_linux_pac_and_guard_on_ab_change must exist");
        let tail = &src[start..];
        let end = tail[1..]
            .find("\npub fn ")
            .map(|i| i + 1)
            .expect("closing boundary after sync_linux_pac_and_guard_on_ab_change");
        let fn_body = &tail[..end];

        assert!(
            !fn_body.contains("pkexec"),
            "sync_linux_pac_and_guard_on_ab_change must NOT invoke pkexec: {fn_body}"
        );
        assert!(
            !fn_body.contains("Command::new"),
            "sync_linux_pac_and_guard_on_ab_change must NOT spawn commands: {fn_body}"
        );
        assert!(
            fn_body.contains("sync_user_pac_files_in_home"),
            "sync_linux_pac_and_guard_on_ab_change must still update user PAC files: {fn_body}"
        );
    }

    #[test]
    fn breath_page_html_escapes_script_and_blocks_javascript_scheme() {
        let xss_html = render_breath_html(
            "ent_xss",
            "</script><script>alert(1)</script>",
            10,
            "javascript:alert(1)",
        );
        assert_eq!(xss_html.matches("</script>").count(), 1, "raw </script> injection must be escaped");
        assert!(xss_html.contains("&lt;/script&gt;&lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(xss_html.contains("\\u003c/script\\u003e\\u003cscript\\u003ealert(1)\\u003c/script\\u003e"));
        assert!(!xss_html.contains("javascript:alert(1)"), "dangerous URL scheme must be stripped");
        assert!(xss_html.contains("/^https?:\\/\\//i.test(targetUrl)"));
        assert!(xss_html.contains("about:blank"));
        assert!(xss_html.contains("/api/breath/start"));
        assert!(xss_html.contains("/api/breath/complete"));
        assert!(xss_html.contains("/api/breath/give-up"));

        let ok_html = render_breath_html(
            "ent_ok",
            "Site",
            10,
            "https://example.com/watch?v=1&t=2",
        );
        assert!(ok_html.contains("https://example.com/watch?v=1\\u0026t=2"));

        assert!(route_requires_origin("/api/breath/start"));
        assert!(route_requires_origin("/api/breath/complete"));
        assert!(route_requires_origin("/api/breath/give-up"));
        assert!(route_requires_origin("/api/emergency-token"));
        assert!(route_requires_origin("/api/token/use"));
        assert!(!route_requires_origin("/api/check"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn api_check_records_focused_tab_before_slow_warm_classification() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_api_check_order_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");

        let tab_path = crate::detector::WindowInfo::active_tab_file_path();
        let prev_tab = std::fs::read_to_string(&tab_path).ok();
        let _ = std::fs::remove_file(&tab_path);

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let final_url = rt.block_on(async {
            let warm_started = std::sync::Arc::new(tokio::sync::Notify::new());
            let allow_warm_finish = std::sync::Arc::new(tokio::sync::Notify::new());
            let ws = warm_started.clone();
            let awf = allow_warm_finish.clone();

            let task_a = tokio::spawn(async move {
                execute_api_check_with_warm(
                    "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
                    "YouTube Slow",
                    "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
                    true,
                    move |_| async move {
                        ws.notify_one();
                        awf.notified().await;
                    },
                )
                .await
                .unwrap();
            });

            warm_started.notified().await;

            execute_api_check_with_warm(
                "https://example.org/docs",
                "Docs",
                "https://example.org/docs",
                true,
                |_| async {},
            )
            .await
            .unwrap();

            allow_warm_finish.notify_one();
            task_a.await.unwrap();

            read_active_tab_file()
                .and_then(|v| v.get("url").and_then(|u| u.as_str()).map(str::to_string))
                .unwrap_or_default()
        });

        match prev_tab {
            Some(content) => {
                let _ = std::fs::write(&tab_path, content);
            }
            None => {
                let _ = std::fs::remove_file(&tab_path);
            }
        }
        let _ = std::fs::remove_file(&db_file);

        assert_eq!(
            final_url,
            "https://example.org/docs",
            "slow YouTube warm_classification must not overwrite the newer focused tab"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn find_chromium_extension_crx_missing_returns_none_and_manifest_none() {
        let missing = [
            std::env::temp_dir().join(format!("chronos_missing_1_{}.crx", std::process::id())),
            std::env::temp_dir().join(format!("chronos_missing_2_{}.crx", std::process::id())),
        ];
        assert!(find_chromium_extension_crx_in(&missing).is_none());
        assert!(chromium_extension_update_manifest_from(&missing).is_none());
    }

    /// Vários pedidos do navegador chegam juntos (status + check): o arquivo da aba ativa nunca pode aparecer
    /// vazio/cortado, nem um pedido de aba em foco apagar o áudio relatado por outro.
    #[cfg(target_os = "linux")]
    #[test]
    fn active_tab_file_survives_concurrent_reports() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let path = crate::detector::WindowInfo::active_tab_file_path();
        record_active_browser_tab("https://a.example/", "A", "https://music.example/", "M", "chrome");
        let bad = std::sync::atomic::AtomicUsize::new(0);
        let done = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|s| {
            let reader = s.spawn(|| {
                while !done.load(std::sync::atomic::Ordering::SeqCst) {
                    let audible = read_active_tab_file()
                        .and_then(|v| v["audible_url"].as_str().map(str::to_string));
                    if audible.as_deref() != Some("https://music.example/") {
                        bad.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    }
                }
            });
            let writers: Vec<_> = (0..4)
                .map(|t| {
                    s.spawn(move || {
                        for i in 0..400 {
                            record_focused_browser_tab(&format!("https://s{t}.example/{i}"), "S", "extension");
                        }
                    })
                })
                .collect();
            for w in writers {
                w.join().unwrap();
            }
            done.store(true, std::sync::atomic::Ordering::SeqCst);
            reader.join().unwrap();
        });
        let _ = std::fs::remove_file(&path);
        assert_eq!(bad.load(std::sync::atomic::Ordering::SeqCst), 0, "leituras com a aba perdida ou cortada");
    }

    /// Fora do dia ativo a regra não vale: a extensão não pode mandar a aba para o respiro.
    #[test]
    fn status_does_not_ask_breath_on_inactive_day() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::init_db(":memory:").unwrap();
        let _ = crate::locked_tz::locked_tz();
        let dow = crate::locked_tz::local_time_info_at(crate::trusted_time::now_secs()).dow;
        let iso = |d: i32| if d == 0 { 7 } else { d };
        // Dias a 3 e 4 de distância: vale mesmo se o teste atravessar a meia-noite.
        let off = format!(r#"{{"days":[{},{}]}}"#, iso((dow + 3) % 7), iso((dow + 4) % 7));
        engine::save_rule("r_off", "Off", 1800, "SELF_CONTROL", "SITE", "off.example", None, Some(&off)).unwrap();
        engine::save_rule("r_on", "On", 1800, "SELF_CONTROL", "SITE", "on.example", None, None).unwrap();
        for id in ["r_off", "r_on"] {
            engine::set_rule_breath_seconds(id, 10).unwrap();
        }
        let st = build_status_payload();
        let asks = |id: &str| {
            st["sites"].as_array().unwrap().iter().find(|s| s["entityId"] == id).unwrap()["requiresBreath"].clone()
        };
        assert_eq!(asks("r_off"), false);
        assert_eq!(asks("r_on"), true);
    }
}
