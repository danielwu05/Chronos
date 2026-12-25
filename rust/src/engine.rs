use crate::attempts::{is_sqlite_busy, BusyTimeoutGuard};
use crate::db;
use crate::detector::ActivityDetector;
use parking_lot::Mutex;
use std::sync::OnceLock;

static DETECTOR: OnceLock<Mutex<ActivityDetector>> = OnceLock::new();

fn get_detector() -> &'static Mutex<ActivityDetector> {
    DETECTOR.get_or_init(|| Mutex::new(ActivityDetector::new()))
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ActiveSessionItem {
    pub entity_id: String,
    pub display_name: String,
    pub remaining_seconds: i64,
    pub daily_quota_seconds: i64,
    pub consumed_seconds: i64,
    pub is_blocked: bool,
    pub target_type: String,
    pub detected_activity_label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_target_name: Option<String>,
    pub notify_mode: String,
    pub notify_interval_mins: i64,
    pub notify_remaining_mins: Vec<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

#[derive(Clone, Debug)]
pub struct TickState {
    pub entity_id: String,
    pub display_name: String,
    pub remaining_seconds: i64,
    pub daily_quota_seconds: i64,
    pub consumed_seconds: i64,
    pub is_active_now: bool,
    pub is_background_playback: bool,
    pub is_blocked: bool,
    pub detected_activity_label: String,
    pub detected_target_name: Option<String>,
    pub ratchet_locked_until_utc: Option<i64>,
    pub emergency_tokens_remaining: i64,
    pub leisure_locked_until_utc: i64,
    pub target_type: String,
    pub is_weekend: bool,
    pub weekend_quota_seconds: Option<i64>,
    pub active_sessions_json: String,
}

#[derive(Clone, Debug)]
pub struct RuleItem {
    pub entity_id: String,
    pub display_name: String,
    pub daily_quota_seconds: i64,
    pub is_blocked_completely: bool,
    pub mode: String,
    pub ratchet_locked_until_utc: Option<i64>,
    pub updated_at_utc: i64,
    pub target_type: String, // "APP", "SITE", "KEYWORD", "GROUP"
    pub pattern: String,
    pub weekend_quota_seconds: Option<i64>,
    pub schedule_json: Option<String>,
    /// Why the user created the rule (shown when blocked). Optional.
    pub reason: Option<String>,
    /// Material icon name. Optional.
    pub icon: Option<String>,
    /// Optional breath countdown in seconds before opening (0, 5, 10, 20, 30).
    pub breath_seconds: i64,
}

#[derive(Clone, Debug)]
pub struct SiteStatusItem {
    pub entity_id: String,
    pub display_name: String,
    pub target_type: String,
    pub pattern: String,
    pub daily_quota_seconds: i64,
    pub consumed_seconds: i64,
    pub remaining_seconds: i64,
    pub is_blocked: bool,
    pub emergency_tokens_remaining: i64,
    pub is_weekend: bool,
    pub weekend_quota_seconds: Option<i64>,
    pub breath_seconds: i64,
    pub is_active_day: bool,
    pub is_whitelisted: bool,
}

/// Unified foreground evaluation result shared between Linux and Android.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForegroundDecision {
    pub identity: String,
    pub is_blocked: bool,
    pub is_whitelisted: bool,
    pub matched_entity_id: Option<String>,
    pub display_name: Option<String>,
    /// Block reason code (`"forced"`, `"penalty"`, `"window"`, `"leisure"`, `"pomodoro"`, `"quota"`),
    /// or `""` when not blocked.
    pub reason: String,
    pub custom_reason: Option<String>,
    pub seconds_until_unlock: Option<i64>,
    pub remaining_seconds: i64,
    pub daily_quota_seconds: i64,
    pub consumed_seconds: i64,
    pub breath_seconds: i64,
    pub requires_breath: bool,
    pub breath_grace_until_utc: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct QuarantineItem {
    pub request_id: String,
    pub app_identifier: String,
    pub display_name: String,
    pub platform: String,
    pub status: String,
    pub requested_at_utc: i64,
}

#[derive(Clone, Debug)]
pub struct InstalledAppItem {
    pub id: String,
    pub name: String,
    pub exec: String,
    pub icon_name: String,
    pub icon_path: String,
}

/// Resolve o caminho real do ícone (.png ou .svg) nos diretórios padrão do Linux
pub fn resolve_icon_path(icon_name: &str) -> String {
    if icon_name.is_empty() {
        return String::new();
    }
    let p = std::path::Path::new(icon_name);
    if p.is_absolute() && p.exists() {
        return icon_name.to_string();
    }

    let sizes = ["48x48", "64x64", "128x128", "256x256", "32x32", "scalable"];
    let extensions = [".png", ".svg", ""];

    // 1. /usr/share/icons/hicolor/{size}/apps/{icon}
    for size in &sizes {
        for ext in &extensions {
            let candidate = format!("/usr/share/icons/hicolor/{}/apps/{}{}", size, icon_name, ext);
            if std::path::Path::new(&candidate).exists() {
                return candidate;
            }
        }
    }

    // 2. /usr/share/pixmaps/{icon}
    for ext in &extensions {
        let candidate = format!("/usr/share/pixmaps/{}{}", icon_name, ext);
        if std::path::Path::new(&candidate).exists() {
            return candidate;
        }
    }

    // 3. ~/.local/share/icons
    if let Ok(home) = std::env::var("HOME") {
        for size in &sizes {
            for ext in &extensions {
                let candidate = format!("{}/.local/share/icons/hicolor/{}/apps/{}{}", home, size, icon_name, ext);
                if std::path::Path::new(&candidate).exists() {
                    return candidate;
                }
            }
        }
    }

    String::new()
}

fn map_xdg_categories_to_tags(categories_raw: &str) -> String {
    let mut tags = Vec::new();
    for cat in categories_raw.split(';').map(|c| c.trim().to_lowercase()).filter(|c| !c.is_empty()) {
        let mapped = match cat.as_str() {
            "game" | "actiongame" | "adventuregame" | "arcade" | "boardgame" | "cardgame" | "emulator" | "roleplaying" | "simulation" | "sportsgame" | "strategygame" => Some("Jogos"),
            "webbrowser" => Some("Navegadores"),
            "instantmessaging" | "chat" | "ircclient" | "email" | "telephony" | "videoconference" => Some("Comunicação"),
            "network" | "filetransfer" | "p2p" | "remoteaccess" => Some("Internet"),
            "audiovideo" | "audio" | "video" | "music" | "player" | "recorder" | "tv" => Some("Mídia"),
            "development" | "ide" | "debugger" | "revisioncontrol" | "webdevelopment" => Some("Desenvolvimento"),
            "office" | "wordprocessor" | "spreadsheet" | "presentation" | "viewer" | "publishing" => Some("Escritório"),
            "graphics" | "2dgraphics" | "3dgraphics" | "photography" | "vectorgraphics" | "rastergraphics" => Some("Gráficos"),
            "education" | "science" | "math" => Some("Educação"),
            "system" | "settings" | "desktopsettings" | "hardwaresettings" | "monitor" | "security" => Some("Sistema"),
            "utility" | "accessories" | "archiving" | "filetools" | "texteditor" | "terminalemulator" => Some("Utilitários"),
            _ => None,
        };
        if let Some(tag) = mapped {
            if !tags.contains(&tag) {
                tags.push(tag);
            }
        }
    }
    if tags.is_empty() {
        tags.push("Outros");
    }
    tags.join(",")
}

/// Parses a single `.desktop` file's contents into an [`InstalledAppItem`].
pub fn parse_desktop_app_entry(content: &str) -> Option<InstalledAppItem> {
    let mut name: Option<String> = None;
    let mut exec: Option<String> = None;
    let mut icon: Option<String> = None;
    let mut startup_wm_class: Option<String> = None;
    let mut categories = String::new();
    let mut no_display = false;
    let mut is_app = false;
    let mut in_main_section = true;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_main_section = line.eq_ignore_ascii_case("[Desktop Entry]");
            continue;
        }
        if !in_main_section {
            continue;
        }
        if line.starts_with("Type=") && line[5..].trim().eq_ignore_ascii_case("Application") {
            is_app = true;
        } else if (line.starts_with("NoDisplay=") && line[10..].trim().eq_ignore_ascii_case("true"))
            || (line.starts_with("Hidden=") && line[7..].trim().eq_ignore_ascii_case("true"))
        {
            no_display = true;
        } else if line.starts_with("Name=") && name.is_none() {
            name = Some(line[5..].trim().to_string());
        } else if line.starts_with("Exec=") && exec.is_none() {
            exec = normalize_desktop_exec(line[5..].trim());
        } else if line.starts_with("Icon=") && icon.is_none() {
            icon = Some(line[5..].trim().to_string());
        } else if line.starts_with("StartupWMClass=") && startup_wm_class.is_none() {
            startup_wm_class = Some(line[15..].trim().to_string());
        } else if line.starts_with("Categories=") && categories.is_empty() {
            categories = line[11..].trim().to_string();
        }
    }

    if no_display || !is_app {
        return None;
    }

    let n = name?;
    let e = crate::detector::resolve_desktop_webapp_exec(exec?, startup_wm_class.as_deref());
    let id = e.to_lowercase();
    let raw_icon_name = icon.unwrap_or_default();
    let icon_path = resolve_icon_path(&raw_icon_name);
    let tags_str = map_xdg_categories_to_tags(&categories);
    Some(InstalledAppItem {
        id,
        name: n,
        exec: e,
        // Armazena as tags extraídas do .desktop em icon_name para uso direto no filtro da UI
        icon_name: tags_str,
        icon_path,
    })
}

pub fn list_installed_desktop_apps_in_dirs(search_dirs: &[std::path::PathBuf]) -> Vec<InstalledAppItem> {
    let mut apps = Vec::new();
    let mut seen = std::collections::HashSet::new();

    for dir in search_dirs {
        let entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            Err(_) => continue,
        };

        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("desktop") {
                continue;
            }

            if let Ok(content) = std::fs::read_to_string(&path) {
                if let Some(item) = parse_desktop_app_entry(&content) {
                    if crate::self_guard::is_chronos_app_target(&item.name)
                        || crate::self_guard::is_chronos_app_target(&item.exec)
                    {
                        continue;
                    }
                    let unique_key = format!("{}:::{}", item.name.to_lowercase(), item.exec.to_lowercase());
                    if seen.insert(unique_key) {
                        apps.push(item);
                    }
                }
            }
        }
    }

    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    apps
}

/// Varre o sistema em busca de aplicativos instalados (Linux `.desktop` ou Windows Start Menu/Registro/WindowsApps).
pub fn list_installed_apps_report() -> Result<Vec<InstalledAppItem>, String> {
    let raw: Result<Vec<InstalledAppItem>, String> = {
        #[cfg(target_os = "windows")]
        {
            crate::platform::windows::list_installed_windows_apps()
        }
        #[cfg(target_os = "linux")]
        {
            Ok(list_installed_desktop_apps_linux())
        }
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        {
            Ok(Vec::new())
        }
    };
    raw.map(|list| {
        list.into_iter()
            .filter(|item| {
                !crate::self_guard::is_chronos_app_target(&item.name)
                    && !crate::self_guard::is_chronos_app_target(&item.exec)
            })
            .collect()
    })
}

#[cfg(target_os = "linux")]
fn list_installed_desktop_apps_linux() -> Vec<InstalledAppItem> {
    let mut search_dirs = vec![
        std::path::PathBuf::from("/usr/share/applications"),
        std::path::PathBuf::from("/usr/local/share/applications"),
        std::path::PathBuf::from("/var/lib/flatpak/exports/share/applications"),
    ];
    if let Ok(home) = std::env::var("HOME") {
        search_dirs.push(std::path::PathBuf::from(&home).join(".local/share/applications"));
        search_dirs.push(std::path::PathBuf::from(&home).join(".local/share/flatpak/exports/share/applications"));
    }

    list_installed_desktop_apps_in_dirs(&search_dirs)
}

/// Varre o sistema (Linux XDG ou Windows) em busca de aplicativos instalados.
pub fn list_installed_desktop_apps() -> Vec<InstalledAppItem> {
    list_installed_apps_report().unwrap_or_default()
}

/// Extrai e armazena em cache sob demanda o ícone PNG de um aplicativo instalado.
pub fn resolve_installed_app_icon(exec: &str) -> String {
    #[cfg(target_os = "windows")]
    {
        return crate::platform::windows::resolve_windows_app_icon(exec);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = exec;
        String::new()
    }
}

fn parse_hhmm_to_mins(time_val: &str) -> Option<i32> {
    let mut parts = time_val.trim().split(':');
    let h: i32 = parts.next()?.parse().ok()?;
    let m: i32 = parts.next()?.parse().ok()?;
    Some(h * 60 + m)
}

struct ParsedScheduleWindow {
    days: Vec<i64>,
    tw_enabled: bool,
    start_mins: i32,
    end_mins: i32,
    block_inside: bool,
}

impl ParsedScheduleWindow {
    fn is_day_active(&self, sqlite_dow: i32) -> bool {
        if self.days.is_empty() {
            return true;
        }
        let iso_day = if sqlite_dow == 0 { 7 } else { sqlite_dow } as i64;
        self.days.contains(&iso_day)
    }

    /// Madrugada (antes do fim) de uma janela que atravessa a meia-noite.
    fn in_overnight_tail(&self, cur_h: i32, cur_m: i32) -> bool {
        self.tw_enabled && self.start_mins > self.end_mins && cur_h * 60 + cur_m < self.end_mins
    }

    fn is_blocked_at(&self, cur_h: i32, cur_m: i32) -> bool {
        if !self.tw_enabled {
            return false;
        }
        let cur_mins = cur_h * 60 + cur_m;
        let inside = if self.start_mins <= self.end_mins {
            cur_mins >= self.start_mins && cur_mins < self.end_mins
        } else {
            cur_mins >= self.start_mins || cur_mins < self.end_mins
        };
        if self.block_inside {
            inside
        } else {
            !inside
        }
    }
}

fn parse_schedule_window(schedule_json: Option<&str>) -> Option<ParsedScheduleWindow> {
    let sched_str = schedule_json?.trim();
    if sched_str.is_empty() {
        return None;
    }
    let parsed: serde_json::Value = serde_json::from_str(sched_str).ok()?;
    let days = parsed
        .get("days")
        .and_then(|d| d.as_array())
        .map(|arr| arr.iter().filter_map(|v| v.as_i64()).collect())
        .unwrap_or_default();

    let tw_enabled = parsed
        .get("time_window_enabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let start_str = parsed
        .get("time_window_start")
        .and_then(|v| v.as_str())
        .unwrap_or("08:00");
    let end_str = parsed
        .get("time_window_end")
        .and_then(|v| v.as_str())
        .unwrap_or("18:00");
    let mode = parsed
        .get("time_window_mode")
        .and_then(|v| v.as_str())
        .unwrap_or("BLOCK_INSIDE");

    let start_mins = parse_hhmm_to_mins(start_str).unwrap_or(8 * 60);
    let end_mins = parse_hhmm_to_mins(end_str).unwrap_or(18 * 60);
    Some(ParsedScheduleWindow {
        days,
        // SCHED-EDGE (6): início = fim (dado antigo) = janela desligada; nunca bloquear o dia inteiro.
        tw_enabled: tw_enabled && start_mins != end_mins,
        start_mins,
        end_mins,
        block_inside: mode == "BLOCK_INSIDE",
    })
}

/// SCHED-EDGE (b): janela ligada com início = fim é recusada ao salvar.
pub fn schedule_window_validation_error(schedule_json: Option<&str>) -> Option<String> {
    let sched_str = schedule_json?.trim();
    if sched_str.is_empty() {
        return None;
    }
    let parsed: serde_json::Value = serde_json::from_str(sched_str).ok()?;
    if !parsed.get("time_window_enabled").and_then(|v| v.as_bool()).unwrap_or(false) {
        return None;
    }
    let start = parsed.get("time_window_start").and_then(|v| v.as_str()).and_then(parse_hhmm_to_mins);
    let end = parsed.get("time_window_end").and_then(|v| v.as_str()).and_then(parse_hhmm_to_mins);
    match (start, end) {
        (Some(a), Some(b)) if a == b => Some("A janela de horário precisa ter início diferente do fim.".to_string()),
        _ => None,
    }
}

/// Avalia se a regra está bloqueada por janela de horário ou fora dos dias permitidos.
pub fn evaluate_schedule_window(schedule_json: Option<&str>, cur_h: i32, cur_m: i32, sqlite_dow: i32) -> (bool, bool) {
    let Some(win) = parse_schedule_window(schedule_json) else {
        return (true, false);
    };

    // SCHED-EDGE (a): na madrugada de uma janela que atravessa a meia-noite (ex. sex 22–02), o dia que vale é o
    // ANTERIOR (o dia em que a janela começou).
    if win.in_overnight_tail(cur_h, cur_m) {
        let prev_dow = (sqlite_dow + 6).rem_euclid(7);
        if win.is_day_active(prev_dow) {
            return (true, win.is_blocked_at(cur_h, cur_m));
        }
        if !win.is_day_active(sqlite_dow) {
            return (false, false);
        }
        // Hoje vale, mas esta madrugada não pertence a nenhuma janela ativa → "fora da janela".
        return (true, !win.block_inside);
    }

    if !win.is_day_active(sqlite_dow) {
        // Se hoje não está nos dias ativos da regra, não bloqueia por janela nem aplica a regra hoje
        return (false, false);
    }

    (true, win.is_blocked_at(cur_h, cur_m))
}

/// Computes seconds until a schedule-window block ends, or `None` if not currently blocked by window.
pub fn seconds_until_schedule_unlock(
    schedule_json: Option<&str>,
    cur_h: i32,
    cur_m: i32,
    cur_s: i32,
    sqlite_dow: i32,
) -> Option<i64> {
    let win = parse_schedule_window(schedule_json)?;
    if !evaluate_schedule_window(schedule_json, cur_h, cur_m, sqlite_dow).1 {
        return None;
    }

    let target_mins = if win.block_inside {
        win.end_mins
    } else {
        win.start_mins
    };
    let cur_secs = (cur_h * 3600 + cur_m * 60 + cur_s).clamp(0, 86399);
    let target_secs = target_mins * 60;

    if target_secs > cur_secs {
        Some((target_secs - cur_secs) as i64)
    } else {
        let secs_to_midnight = (86400 - cur_secs).max(1);
        let tomorrow_dow = (sqlite_dow + 1).rem_euclid(7);
        // SCHED-EDGE: a janela noturna de hoje continua na madrugada de amanhã mesmo sem amanhã marcado.
        let overnight_continues = win.block_inside && win.start_mins > win.end_mins;
        if !overnight_continues && !win.is_day_active(tomorrow_dow) {
            Some(secs_to_midnight as i64)
        } else {
            Some((secs_to_midnight + target_secs).max(1) as i64)
        }
    }
}

pub fn parse_notification_settings(schedule_json: Option<&str>) -> (String, i64, Vec<i64>) {
    let default_remaining = vec![15, 5, 1];
    let sched_str = match schedule_json {
        Some(s) if !s.trim().is_empty() => s.trim(),
        _ => return ("both".to_string(), 15, default_remaining),
    };

    let parsed: serde_json::Value = match serde_json::from_str(sched_str) {
        Ok(v) => v,
        Err(_) => return ("both".to_string(), 15, default_remaining),
    };

    let mode = parsed
        .get("notify_mode")
        .and_then(|v| v.as_str())
        .unwrap_or("both")
        .to_string();
    let interval = parsed
        .get("notify_interval_mins")
        .and_then(|v| v.as_i64())
        .unwrap_or(15)
        .max(1);
    let mut rem_list = Vec::new();
    if let Some(arr) = parsed.get("notify_remaining_mins").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(n) = item.as_i64() {
                rem_list.push(n);
            }
        }
    }
    if rem_list.is_empty() {
        rem_list = default_remaining;
    }

    (mode, interval, rem_list)
}

fn clean_site_or_keyword_item(raw: &str) -> String {
    let mut s = raw.trim().to_lowercase();
    for prefix in ["https://", "http://", "webapp://"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.to_string();
            break;
        }
    }
    while let Some(rest) = s.strip_prefix("www.") {
        s = rest.to_string();
    }
    s.trim_end_matches('/').to_string()
}

pub fn is_site_domain_pattern(raw: &str) -> bool {
    let clean = clean_site_or_keyword_item(raw);
    if clean.is_empty() || clean.chars().any(char::is_whitespace) {
        return false;
    }
    let host_part = clean.split(['/', '?', '#']).next().unwrap_or("");
    let host_no_auth = host_part.rsplit_once('@').map(|(_, h)| h).unwrap_or(host_part);
    let host = host_no_auth.split(':').next().unwrap_or("").trim_end_matches('.');
    host.contains('.') && !host.starts_with('.') && !host.ends_with('.')
}

fn extract_url_host_loose(url_lower: &str) -> Option<String> {
    let trimmed = url_lower.trim();
    if trimmed.is_empty() {
        return None;
    }
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .or_else(|| trimmed.strip_prefix("webapp://"))
        .unwrap_or(trimmed);
    let host_port = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_no_auth = host_port
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(host_port);
    let host_no_port = if host_no_auth.starts_with('[') {
        host_no_auth
            .split(']')
            .next()
            .unwrap_or(host_no_auth)
            .trim_start_matches('[')
    } else {
        host_no_auth.split(':').next().unwrap_or("")
    };
    let mut host = host_no_port;
    while let Some(h) = host.strip_prefix("www.") {
        host = h;
    }
    let host = host.trim_end_matches('.');
    (!host.is_empty()).then(|| host.to_string())
}

fn url_matches_site_path(url_lower: &str, clean_pattern: &str) -> bool {
    let Some((target_host_port, raw_target_path)) = clean_pattern.split_once('/') else {
        return false;
    };
    let target_no_auth = target_host_port
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(target_host_port);
    let mut target_host = target_no_auth.split(':').next().unwrap_or(target_no_auth);
    while let Some(h) = target_host.strip_prefix("www.") {
        target_host = h;
    }
    let target_host = target_host.trim_end_matches('.');
    let Some(url_host) = extract_url_host_loose(url_lower) else {
        return false;
    };
    if !crate::detector::host_matches_domain(&url_host, target_host) {
        return false;
    }
    let clean_target_path = raw_target_path
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim_matches('/');
    if clean_target_path.is_empty() {
        return true;
    }
    let trimmed = url_lower.trim();
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .or_else(|| trimmed.strip_prefix("webapp://"))
        .unwrap_or(trimmed);
    let before_query = rest.split(['?', '#']).next().unwrap_or(rest);
    let url_path = before_query
        .split_once('/')
        .map(|(_, p)| p.trim_matches('/'))
        .unwrap_or("");
    url_path == clean_target_path || url_path.starts_with(&format!("{clean_target_path}/"))
}

fn strip_more_pages_suffix(s: &str) -> Option<&str> {
    for (prefix, suffixes) in [
        (" and ", [" more pages", " more page"].as_slice()),
        (
            " e mais ",
            [" páginas", " página", " paginas", " pagina"].as_slice(),
        ),
    ] {
        for suf in suffixes {
            if let Some(without_suf) = s.strip_suffix(suf) {
                if let Some((head, digits)) = without_suf.rsplit_once(prefix) {
                    if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
                        return Some(head.trim_end_matches(',').trim());
                    }
                }
            }
        }
    }
    None
}

fn strip_known_profile_suffix(s: &str) -> Option<&str> {
    const PROFILE_SEPS: &[&str] = &[" - ", " — ", " – "];
    const EXACT_PROFILES: &[&str] = &[
        "personal",
        "pessoal",
        "work",
        "trabalho",
        "school",
        "escola",
        "guest",
        "convidado",
        "kids",
        "crianças",
        "criancas",
        "default",
        "padrão",
        "padrao",
        "inprivate",
        "incognito",
    ];
    const NUMBERED_PREFIXES: &[&str] = &["profile ", "perfil ", "person ", "pessoa "];

    for sep in PROFILE_SEPS {
        if let Some((head, tail)) = s.rsplit_once(sep) {
            if head.trim().is_empty() {
                continue;
            }
            let t = tail.trim();
            if EXACT_PROFILES.contains(&t) {
                return Some(head.trim());
            }
            for np in NUMBERED_PREFIXES {
                if let Some(num) = t.strip_prefix(np) {
                    if !num.is_empty() && num.chars().all(|c| c.is_ascii_digit()) {
                        return Some(head.trim());
                    }
                }
            }
        }
    }
    None
}

fn looks_like_custom_profile_suffix(tail: &str, preserve_site_names: &[String]) -> bool {
    let t = tail.trim();
    if t.is_empty() || t.chars().count() > 32 || t.split_whitespace().count() > 3 {
        return false;
    }
    if t.contains(['/', '\\', '?', '=', ':', '|', '@'])
        || t.contains(".com")
        || t.contains(".org")
        || t.contains(".net")
        || t.contains(".io")
        || t.contains(".br")
    {
        return false;
    }
    if preserve_site_names.iter().any(|n| n == t) {
        return false;
    }
    const NON_PROFILE_TAILS: &[&str] = &[
        "pesquisa google",
        "google search",
        "google",
        "bing",
        "search",
        "pesquisar",
        "duckduckgo",
        "yahoo",
        "yahoo search",
        "ecosia",
        "yandex",
        "baidu",
        "startpage",
        "kagi",
        "brave search",
        "qwant",
        "wikipedia",
        "wikipédia",
        "fandom",
        "mdn",
        "stack overflow",
        "docs",
        "documentation",
        "youtube",
        "youtube music",
        "youtube kids",
        "reddit",
        "twitch",
        "instagram",
        "tiktok",
        "netflix",
        "facebook",
        "discord",
        "linkedin",
        "spotify",
        "prime video",
        "disney+",
        "max",
        "hbo max",
        "pinterest",
        "threads",
        "bluesky",
        "whatsapp",
        "telegram",
        "kick",
        "github",
        "9gag",
        "twitter",
        "x",
        "google docs",
        "google drive",
        "google sheets",
        "google slides",
        "notion",
        "figma",
        "gmail",
        "outlook",
    ];
    !NON_PROFILE_TAILS.contains(&t)
}

/// Normalizes a browser window or history title before any matching:
/// removes zero-width/invisible formatting characters and collapses repeated whitespace.
pub(crate) fn normalize_browser_title(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| {
            !matches!(
                *c,
                '\u{200b}'
                    | '\u{200c}'
                    | '\u{200d}'
                    | '\u{2060}'
                    | '\u{feff}'
                    | '\u{200e}'
                    | '\u{200f}'
            )
        })
        .collect();
    cleaned
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

pub fn strip_browser_title_suffix(title_lower: &str) -> String {
    strip_browser_title_suffix_preserving(title_lower, &[])
}

fn strip_browser_title_suffix_preserving(title_lower: &str, preserve_site_names: &[String]) -> String {
    let mut s = normalize_browser_title(title_lower);

    const PRIVATE_SUFFIXES: &[&str] = &[
        " (incognito)",
        " [inprivate]",
        " (inprivate)",
        " — private browsing",
        " - private browsing",
        " (private browsing)",
        " - navegação anônima",
        " — navegação privativa",
        " - inprivate",
    ];
    const CHROMIUM_BROWSER_SUFFIXES: &[&str] = &[
        " - google chrome",
        " — google chrome",
        " - chrome",
        " — chrome",
        " - chromium",
        " — chromium",
        " - microsoft edge",
        " — microsoft edge",
        " - microsoft\u{2026} edge",
        " — microsoft\u{2026} edge",
        " - edge",
        " — edge",
        " - brave",
        " — brave",
        " - opera gx",
        " — opera gx",
        " - opera",
        " — opera",
        " - vivaldi",
        " — vivaldi",
        " - thorium",
        " — thorium",
    ];
    const OTHER_BROWSER_SUFFIXES: &[&str] = &[
        " — mozilla firefox",
        " - mozilla firefox",
        " — firefox",
        " - firefox",
        " — zen browser",
        " - zen browser",
        " — zen",
        " - zen",
        " — librewolf",
        " - librewolf",
        " — waterfox",
        " - waterfox",
        " — floorp",
        " - floorp",
    ];

    let mut stripped_chromium_browser = false;
    loop {
        let before = s.len();
        for suf in PRIVATE_SUFFIXES {
            if let Some(head) = s.strip_suffix(suf) {
                s = head.trim().to_string();
            }
        }
        for suf in CHROMIUM_BROWSER_SUFFIXES {
            if let Some(head) = s.strip_suffix(suf) {
                s = head.trim().to_string();
                stripped_chromium_browser = true;
            }
        }
        for suf in OTHER_BROWSER_SUFFIXES {
            if let Some(head) = s.strip_suffix(suf) {
                s = head.trim().to_string();
            }
        }
        if s.len() == before {
            break;
        }
    }

    let mut stripped_custom_profile = false;
    loop {
        if let Some(head) = strip_more_pages_suffix(&s) {
            s = head.to_string();
            continue;
        }
        if stripped_chromium_browser {
            if let Some(head) = strip_known_profile_suffix(&s) {
                s = head.to_string();
                stripped_custom_profile = true;
                continue;
            }
            if !stripped_custom_profile {
                let mut matched_custom = None;
                for sep in [" - ", " — ", " – "] {
                    if let Some((head, tail)) = s.rsplit_once(sep) {
                        let head_t = head.trim();
                        if !head_t.is_empty()
                            && (strip_more_pages_suffix(head_t).is_some()
                                || looks_like_custom_profile_suffix(tail, preserve_site_names))
                        {
                            matched_custom = Some(head_t.to_string());
                            break;
                        }
                    }
                }
                if let Some(head) = matched_custom {
                    s = head;
                    stripped_custom_profile = true;
                    continue;
                }
            }
        }
        break;
    }
    s
}

fn strip_leading_notification_badge(title_lower: &str) -> &str {
    let trimmed = title_lower.trim();
    if let Some(rest) = trimmed.strip_prefix('(') {
        if let Some((digits, after)) = rest.split_once(')') {
            let d = digits.trim().trim_end_matches('+');
            if !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()) {
                return after.trim_start();
            }
        }
    }
    trimmed
}

fn known_site_title_names(host: &str) -> Vec<String> {
    let h = host.trim().trim_start_matches("www.").trim_end_matches('.');
    let mut names: Vec<String> = Vec::new();
    let mut push = |s: &str| {
        if !s.is_empty() && !names.iter().any(|existing| existing == s) {
            names.push(s.to_string());
        }
    };

    push(h);
    let known: &[&str] = match h {
        "youtube.com" | "youtu.be" | "m.youtube.com" => &["youtube", "youtube music", "youtube kids"],
        "music.youtube.com" => &["youtube music"],
        "x.com" | "twitter.com" => &["x", "twitter"],
        "reddit.com" | "old.reddit.com" => &["reddit"],
        "instagram.com" => &["instagram"],
        "tiktok.com" => &["tiktok"],
        "twitch.tv" => &["twitch"],
        "netflix.com" => &["netflix"],
        "facebook.com" => &["facebook"],
        "discord.com" => &["discord"],
        "linkedin.com" => &["linkedin"],
        "spotify.com" | "open.spotify.com" => &["spotify"],
        "primevideo.com" => &["prime video"],
        "disneyplus.com" => &["disney+"],
        "hbomax.com" | "max.com" => &["max", "hbo max"],
        "pinterest.com" => &["pinterest"],
        "threads.net" => &["threads"],
        "bsky.app" => &["bluesky"],
        "whatsapp.com" | "web.whatsapp.com" => &["whatsapp"],
        "telegram.org" | "web.telegram.org" => &["telegram"],
        "kick.com" => &["kick"],
        "github.com" => &["github"],
        "9gag.com" => &["9gag"],
        _ => &[],
    };
    for name in known {
        push(name);
    }

    let labels: Vec<&str> = h.split('.').collect();
    if let Some(first) = labels.first() {
        let generic_sub = matches!(
            *first,
            "www" | "web" | "app" | "m" | "mobile" | "old" | "music" | "open" | "live" | "play" | "watch" | "docs" | "mail"
        );
        let candidate = if generic_sub && labels.len() >= 3 {
            labels[1]
        } else {
            *first
        };
        if candidate.chars().count() >= 3 {
            push(candidate);
        }
    }
    names
}

/// Strict fallback site matcher for browser window titles when no extension URL is available.
/// Matches only exact site titles (optionally with `(N)` unread badge) or strict site suffixes
/// like `" - YouTube"` / `" | Twitch"` / `" / X"`, never loose substrings like `"youtube - Pesquisa Google"`.
pub fn matches_site_title_strict(pattern_item: &str, win_lower: &str) -> bool {
    let clean = clean_site_or_keyword_item(pattern_item);
    if clean.is_empty() || clean.contains('/') || win_lower.trim().is_empty() {
        return false;
    }
    let host = clean.split(':').next().unwrap_or(&clean);
    let site_names = known_site_title_names(host);
    let page_title = strip_browser_title_suffix_preserving(&win_lower.to_lowercase(), &site_names);
    if page_title.is_empty() {
        return false;
    }
    let page_no_badge = strip_leading_notification_badge(&page_title);

    const SEPARATORS: &[&str] = &[" - ", " — ", " – ", " | ", " · ", " • ", " / "];
    for name in &site_names {
        if page_title == *name || page_no_badge == *name {
            return true;
        }
        if SEPARATORS
            .iter()
            .any(|sep| page_title.ends_with(&format!("{sep}{name}")))
        {
            return true;
        }
    }
    false
}

/// VISIBLE-COUNT: contexto (título da janela, URL, título da aba) de uma janela de navegador
/// visível na tela que NÃO é a do foco. Só gasta cota; o bloqueio ativo continua só no foco.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct VisibleBrowserCtx {
    pub win_lower: String,
    pub url_lower: String,
    pub title_lower: String,
}

/// Janelas de navegador visíveis, tirando a do foco e as do Chronos; `ctx_of` descobre URL/título
/// da aba (o mesmo caminho do foco: extensão/histórico casado pelo título).
pub(crate) fn visible_unfocused_browser_ctxs(
    active: &crate::detector::ActiveWindowDetails,
    visible: &[crate::detector::WindowInfo],
    ctx_of: &mut dyn FnMut(&crate::detector::ActiveWindowDetails) -> (String, String),
) -> Vec<VisibleBrowserCtx> {
    let mut out: Vec<VisibleBrowserCtx> = Vec::new();
    for w in visible {
        if !w.is_browser()
            || crate::self_guard::is_chronos_window(&w.class, &w.initial_class)
            || crate::self_guard::is_chronos_block_page_title(&w.title)
        {
            continue;
        }
        // A janela do foco já passa pela lógica completa (URL da extensão, bloqueio, respiro).
        let is_focus = active.is_browser
            && w.title == active.title
            && (active.pid == 0 || w.pid == 0 || w.pid == active.pid);
        if is_focus {
            continue;
        }
        let details = crate::detector::ActiveWindowDetails {
            class: w.class.clone(),
            initial_class: w.initial_class.clone(),
            title: w.title.clone(),
            pid: w.pid,
            is_browser: true,
        };
        let (url_lower, title_lower) = ctx_of(&details);
        let ctx = VisibleBrowserCtx {
            win_lower: w.title.to_lowercase(),
            url_lower: url_lower.to_lowercase(),
            title_lower: title_lower.to_lowercase(),
        };
        if !out.contains(&ctx) {
            out.push(ctx);
        }
    }
    out
}

/// VISIBLE-COUNT: validade do contexto (URL/título) de uma janela sem foco, por título.
pub(crate) const VISIBLE_CTX_TTL_MS: i64 = 30_000;

pub(crate) fn cached_title_ctx(
    cache: &mut std::collections::HashMap<String, (i64, String, String)>,
    title: &str,
    now_ms: i64,
    fetch: &mut dyn FnMut(&str) -> (String, String),
) -> (String, String) {
    cache.retain(|_, (ts, _, _)| (now_ms - *ts).abs() < VISIBLE_CTX_TTL_MS);
    if let Some((_, url, t)) = cache.get(title) {
        return (url.clone(), t.clone());
    }
    let (url, t) = fetch(title);
    cache.insert(title.to_string(), (now_ms, url.clone(), t.clone()));
    (url, t)
}

/// Primeiro item (site/palavra) da regra aberto numa janela visível sem foco.
pub(crate) fn first_item_in_visible_ctxs<'a>(
    items: &'a [String],
    ctxs: &[VisibleBrowserCtx],
) -> Option<&'a String> {
    items.iter().find(|item| {
        ctxs.iter()
            .any(|c| matches_site_or_keyword(item, &c.win_lower, &c.url_lower, &c.title_lower))
    })
}

pub fn matches_site_or_keyword(
    pattern_item: &str,
    win_lower: &str,
    browser_url_lower: &str,
    browser_title_lower: &str,
) -> bool {
    let clean = clean_site_or_keyword_item(pattern_item);
    if clean.is_empty()
        || crate::self_guard::is_chronos_target(&clean)
        || crate::self_guard::is_chronos_target(pattern_item)
        || crate::self_guard::is_chronos_web_url(browser_url_lower)
        || crate::self_guard::is_chronos_block_page_title(browser_title_lower)
        || crate::self_guard::is_chronos_block_page_title(win_lower)
    {
        return false;
    }
    let url_l = browser_url_lower.to_lowercase();
    let title_l = browser_title_lower.to_lowercase();
    let win_l = win_lower.to_lowercase();

    if is_site_domain_pattern(&clean) {
        // When the browser extension (or proxy/history) reports a URL, that URL is authoritative:
        // never fall back to window/tab title so searches (e.g. google.com?q=youtube) do not match.
        if !url_l.trim().is_empty() {
            let before_q = clean.split(['?', '#']).next().unwrap_or(&clean);
            if !before_q.contains('/') {
                let target_no_auth = before_q.rsplit_once('@').map(|(_, h)| h).unwrap_or(before_q);
                let mut target_host = target_no_auth.split(':').next().unwrap_or(target_no_auth);
                while let Some(h) = target_host.strip_prefix("www.") {
                    target_host = h;
                }
                let target_host = target_host.trim_end_matches('.');
                if let Some(url_host) = extract_url_host_loose(&url_l) {
                    return crate::detector::host_matches_domain(&url_host, target_host);
                }
                return false;
            }
            return url_matches_site_path(&url_l, &clean);
        }

        // Strict window-title fallback when no extension URL is available.
        if !title_l.is_empty() && matches_site_title_strict(&clean, &title_l) {
            return true;
        }
        if !win_l.is_empty() && matches_site_title_strict(&clean, &win_l) {
            return true;
        }
        return false;
    }

    // Keyword (non-domain): substring check across active URL, tab title, and window title.
    if !url_l.is_empty() && url_l.contains(&clean) {
        return true;
    }
    if !title_l.is_empty() && title_l.contains(&clean) {
        return true;
    }
    if !win_l.is_empty() && win_l.contains(&clean) {
        return true;
    }

    false
}

/// Known web domains associated with native/desktop app names (for GROUP/whitelist rules).
/// App names/execs themselves NEVER match browser URLs — only these explicit domains do.
pub fn known_domains_for_app(app_lower: &str) -> &'static [&'static str] {
    let clean = app_lower.trim().to_ascii_lowercase();
    if clean.is_empty() {
        return &[];
    }
    let base = crate::detector::extract_binary_basename(&clean);
    let base_no_exe = base.strip_suffix(".exe").unwrap_or(&base);
    if clean.contains("youtube") {
        &["youtube.com", "youtu.be"]
    } else if clean.contains("instagram") {
        &["instagram.com"]
    } else if clean.contains("tiktok") {
        &["tiktok.com"]
    } else if clean.contains("reddit") {
        &["reddit.com", "old.reddit.com"]
    } else if clean == "x" || base_no_exe == "x" || clean.contains("twitter") {
        &["x.com", "twitter.com"]
    } else if clean.contains("linkedin") {
        &["linkedin.com"]
    } else if clean.contains("twitch") {
        &["twitch.tv"]
    } else if clean.contains("netflix") {
        &["netflix.com"]
    } else if clean.contains("facebook") {
        &["facebook.com"]
    } else if clean.contains("discord") {
        &["discord.com"]
    } else if clean.contains("spotify") {
        &["open.spotify.com"]
    } else {
        &[]
    }
}

/// Extracts web-matchable patterns (sites, keywords, and `known_domains_for_app` for apps)
/// from a JSON or CSV pattern/whitelist string. App names/execs themselves are NEVER included.
pub fn extract_web_patterns_from_items(
    raw: &str,
    fallback_id: &str,
    target_type: &str,
) -> Vec<String> {
    let ttype = target_type.trim().to_ascii_uppercase();
    if ttype != "SITE"
        && ttype != "KEYWORD"
        && ttype != "SITE_GROUP"
        && ttype != "GROUP"
        && !ttype.is_empty()
    {
        return Vec::new();
    }

    let trimmed = raw.trim();
    let mut patterns = Vec::new();

    if trimmed.starts_with('{') {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) {
            if let Some(site_list) = v.get("sites").and_then(|s| s.as_array()) {
                for item in site_list {
                    let s = item
                        .as_str()
                        .or_else(|| {
                            item.as_object()
                                .and_then(|o| o.get("domain").or_else(|| o.get("url")).or_else(|| o.get("name")))
                                .and_then(|val| val.as_str())
                        })
                        .map(str::trim)
                        .unwrap_or("");
                    if !s.is_empty() {
                        patterns.push(s.to_lowercase());
                    }
                }
            }
            if let Some(kw_list) = v.get("keywords").and_then(|k| k.as_array()) {
                for item in kw_list {
                    if let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        patterns.push(s.to_lowercase());
                    }
                }
            }
            if let Some(app_list) = v.get("apps").and_then(|a| a.as_array()) {
                for item in app_list {
                    let mut candidates: Vec<&str> = Vec::new();
                    if let Some(s) = item.as_str() {
                        candidates.push(s);
                    } else if let Some(obj) = item.as_object() {
                        if let Some(n) = obj.get("name").and_then(|v| v.as_str()) {
                            candidates.push(n);
                        }
                        if let Some(e) = obj.get("exec").and_then(|v| v.as_str()) {
                            candidates.push(e);
                        }
                    }
                    for raw_app in candidates {
                        for d in known_domains_for_app(raw_app) {
                            patterns.push((*d).to_string());
                        }
                    }
                }
            }
        }
    } else if ttype == "SITE" || ttype == "KEYWORD" || ttype == "SITE_GROUP" {
        for part in trimmed.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            patterns.push(part.to_lowercase());
        }
    } else {
        for part in trimmed.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if is_site_domain_pattern(part) {
                patterns.push(part.to_lowercase());
            } else {
                for d in known_domains_for_app(part) {
                    patterns.push((*d).to_string());
                }
            }
        }
    }

    if patterns.is_empty()
        && !fallback_id.trim().is_empty()
        && (ttype == "SITE" || ttype == "KEYWORD" || ttype == "SITE_GROUP")
    {
        patterns.push(fallback_id.trim().to_lowercase());
    }

    patterns.sort();
    patterns.dedup();
    crate::self_guard::without_chronos(patterns)
}

/// Single authoritative matcher for web URLs/titles against extracted web patterns.
/// Domain patterns match ONLY against `target`'s host (and path prefix if specified), NEVER title/query.
/// Keyword patterns match by case-insensitive substring on `target` or `title`.
pub fn match_web_patterns_against_target(patterns: &[String], target: &str, title: &str) -> bool {
    let target_l = target.trim().to_lowercase();
    let title_l = title.trim().to_lowercase();
    if target_l.is_empty() && title_l.is_empty() {
        return false;
    }
    for pat in patterns {
        if is_site_domain_pattern(pat) {
            if target_l.is_empty() {
                continue;
            }
            if matches_site_or_keyword(pat, "", &target_l, "") {
                return true;
            }
        } else if matches_site_or_keyword(pat, "", &target_l, &title_l) {
            return true;
        }
    }
    false
}

pub fn whitelist_items_match_target(items: &str, target: &str, title: &str) -> bool {
    let patterns = extract_web_patterns_from_items(items, "", "GROUP");
    match_web_patterns_against_target(&patterns, target, title)
}

pub fn rule_matches_web_target(
    entity_id: &str,
    target_type: &str,
    pattern: &str,
    target: &str,
    title: &str,
) -> bool {
    let patterns = extract_web_patterns_from_items(pattern, entity_id, target_type);
    match_web_patterns_against_target(&patterns, target, title)
}

pub fn is_whitelisted_target(target: &str, title: &str) -> bool {
    if crate::db::try_get_conn().is_some() {
        if let Some(yt) = crate::youtube::parse_youtube_url(target) {
            if crate::youtube::exempt_type_for(&yt).is_some() {
                return true;
            }
        }
        for wg in crate::db::get_all_whitelist_groups() {
            if whitelist_items_match_target(&wg.items, target, title) {
                return true;
            }
        }
        return false;
    }
    if let Some(snap) = crate::rules_snapshot::loaded_rules_snapshot() {
        return crate::rules_snapshot::is_target_whitelisted_in_snapshot(&snap, target, title);
    }
    false
}

pub fn find_matching_rule<'a>(
    target: &str,
    title: &str,
    site_rules: &'a [SiteStatusItem],
) -> Option<&'a SiteStatusItem> {
    let mut matching = site_rules
        .iter()
        .filter(|rule| {
            rule.is_active_day
                && !rule.is_whitelisted
                && rule_matches_web_target(
                    &rule.entity_id,
                    &rule.target_type,
                    &rule.pattern,
                    target,
                    title,
                )
        })
        .peekable();
    let first = matching.next()?;
    if first.is_blocked || matching.peek().is_none() {
        return Some(first);
    }
    let now = crate::trusted_time::now_secs();
    // `min_by_key` devolve a primeira em caso de empate.
    std::iter::once(first).chain(matching).min_by_key(|rule| {
        let pending_breath = !rule.is_blocked
            && rule.breath_seconds > 0
            && crate::attempts::breath_grace_until_at(&rule.entity_id, now).is_none();
        rule_strictness_key(rule.is_blocked, pending_breath, rule.remaining_seconds)
    })
}

/// Várias regras no mesmo alvo: vale a bloqueada; sem bloqueada, a que pede respiro; senão, a de menor
/// tempo restante. Regra parada (0 s e não bloqueada) só vale sozinha.
/// O servidor Dart (`_findMatchedSiteRule`, `web_block_server.dart`) usa a mesma ordem.
fn rule_strictness_key(is_blocked: bool, pending_breath: bool, remaining_seconds: i64) -> (u8, i64) {
    let rank = match (is_blocked, pending_breath) {
        (true, _) => 0,
        _ if remaining_seconds <= 0 => 3,
        (_, true) => 1,
        _ => 2,
    };
    (rank, remaining_seconds)
}

pub fn find_blocked_rule<'a>(
    full_url: &str,
    site_rules: &'a [SiteStatusItem],
) -> Option<&'a SiteStatusItem> {
    if is_whitelisted_target(full_url, "") {
        return None;
    }
    site_rules.iter().find(|rule| {
        rule.is_active_day
            && !rule.is_whitelisted
            && rule.is_blocked
            && rule_matches_web_target(&rule.entity_id, &rule.target_type, &rule.pattern, full_url, "")
    })
}

/// Extracts the exact site/keyword patterns the engine uses when matching a browser window title
/// without extension context (`update_usage_for_tick` / `check_entity_usage_and_enforcement`).
pub(crate) fn site_patterns_for_rule(
    entity_id: &str,
    target_type: &str,
    pattern: &str,
) -> Vec<String> {
    let raw = match target_type {
        "GROUP" => parse_group_pattern_with_keywords(pattern).1,
        "SITE_GROUP" | "KEYWORD" | "SITE" => {
            if pattern.is_empty() {
                vec![entity_id.to_string()]
            } else if pattern.trim().starts_with('{') {
                parse_group_pattern(pattern).1
            } else {
                pattern
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            }
        }
        _ => Vec::new(),
    };
    crate::self_guard::without_chronos(raw)
}

fn browser_context_matches_pending_breath_in_rules(
    win_lower: &str,
    browser_url_lower: &str,
    browser_title_lower: &str,
    ctx: &EvalEnvContext,
    rules_iter: impl Iterator<
        Item = (
            String,
            i64,
            bool,
            String,
            String,
            Option<i64>,
            Option<String>,
            i64,
            i64,
        ),
    >,
    resolve_quota: &dyn Fn(&str, i64, Option<i64>, &EvalEnvContext) -> i64,
    has_breath_grace: &dyn Fn(&str) -> bool,
) -> bool {
    if !browser_url_lower.is_empty()
        && ctx
            .wl_groups
            .iter()
            .any(|wg| whitelist_items_match_target(&wg.items, browser_url_lower, browser_title_lower))
    {
        return false;
    }
    for (
        entity_id,
        daily_quota_raw,
        forced_blocked,
        target_type,
        pattern,
        weekend_quota,
        schedule_json,
        consumed,
        breath_seconds,
    ) in rules_iter
    {
        if breath_seconds <= 0 {
            continue;
        }
        let items = site_patterns_for_rule(&entity_id, &target_type, &pattern);
        if items.is_empty() {
            continue;
        }
        let matched = items.iter().any(|item| {
            matches_site_or_keyword(item, win_lower, browser_url_lower, browser_title_lower)
                && !db::is_item_in_whitelist_groups(&ctx.wl_groups, item)
        });
        if !matched {
            continue;
        }
        let daily_quota = resolve_quota(&entity_id, daily_quota_raw, weekend_quota, ctx);
        let outcome = evaluate_rule_block_resolved(
            &entity_id,
            daily_quota,
            forced_blocked,
            schedule_json.as_deref(),
            consumed,
            false,
            ctx,
        );
        if outcome.is_active_day
            && !outcome.is_whitelisted
            && !outcome.is_blocked
            && !has_breath_grace(&entity_id)
        {
            return true;
        }
    }
    false
}

fn is_browser_title_hint(win_lower: &str) -> bool {
    win_lower.contains("chrom")
        || win_lower.contains("firefox")
        || win_lower.contains("brave")
        || win_lower.contains("edge")
        || win_lower.contains("opera")
        || win_lower.contains("vivaldi")
        || win_lower.contains("zen")
        || win_lower.contains("waterfox")
        || win_lower.contains("librewolf")
}

fn resolve_pending_breath_browser_context(
    window_title: &str,
    active_details: &crate::detector::ActiveWindowDetails,
    get_context: &dyn Fn(&crate::detector::ActiveWindowDetails) -> (String, String),
) -> (String, String) {
    if active_details.is_browser
        && (window_title.trim().is_empty()
            || normalize_browser_title(&active_details.title) == normalize_browser_title(window_title))
    {
        return get_context(active_details);
    }
    let win_lower = window_title.trim().to_lowercase();
    if is_browser_title_hint(&win_lower) {
        let details = crate::detector::ActiveWindowDetails {
            title: win_lower,
            is_browser: true,
            ..Default::default()
        };
        return get_context(&details);
    }
    (String::new(), String::new())
}

/// Evaluates on `conn` whether the active browser context (`browser_url_lower` / `browser_title_lower`,
/// falling back to `window_title` when no URL is available) matches an active site rule with pending breath.
pub fn browser_context_has_pending_breath_on_conn(
    conn: &rusqlite::Connection,
    window_title: &str,
    browser_url_lower: &str,
    browser_title_lower: &str,
    now: i64,
) -> bool {
    let win_lower = window_title.trim().to_lowercase();
    let url_lower = browser_url_lower.trim().to_lowercase();
    let tab_title_lower = browser_title_lower.trim().to_lowercase();
    if (win_lower.is_empty() && url_lower.is_empty() && tab_title_lower.is_empty())
        || is_chronos_block_page_title(&win_lower)
        || crate::filter_guard::is_chronos_block_page_url(&url_lower)
    {
        return false;
    }
    let pre = EvalEnvPre::from_conn_isolated(conn, now);
    let ctx = EvalEnvContext::from_conn(conn, now, pre);
    let rules_data = collect_site_rules_data(conn, ctx.day_start, ctx.day_end);
    browser_context_matches_pending_breath_in_rules(
        &win_lower,
        &url_lower,
        &tab_title_lower,
        &ctx,
        rules_data.into_iter().map(
            |(eid, _name, daily, blocked, ttype, pat, wq, sched, consumed, breath)| {
                (eid, daily, blocked, ttype, pat, wq, sched, consumed, breath)
            },
        ),
        &|eid, raw, wq, c| resolve_effective_daily_quota_with_ctx_on_conn(conn, eid, raw, wq, c),
        &|eid| crate::attempts::breath_grace_until_on_conn(conn, eid, now).is_some(),
    )
}

/// Evaluates on `conn` whether `window_title` (from a browser without extension) matches an active
/// site rule with pending breath (`requires_breath` and no future `breath_grace`).
pub fn window_title_has_pending_breath_on_conn(
    conn: &rusqlite::Connection,
    window_title: &str,
    now: i64,
) -> bool {
    browser_context_has_pending_breath_on_conn(conn, window_title, "", "", now)
}

#[cfg(test)]
pub(crate) fn window_title_has_pending_breath_with_on_conn(
    conn: &rusqlite::Connection,
    active_details: &crate::detector::ActiveWindowDetails,
    now: i64,
    get_context: &dyn Fn(&crate::detector::ActiveWindowDetails) -> (String, String),
) -> bool {
    let (browser_url_lower, browser_title_lower) =
        resolve_pending_breath_browser_context(&active_details.title, active_details, get_context);
    browser_context_has_pending_breath_on_conn(
        conn,
        &active_details.title,
        &browser_url_lower,
        &browser_title_lower,
        now,
    )
}

/// Evaluates whether the active browser (URL resolved via the same native context source as
/// counting, falling back to `window_title` when no URL is available) matches an active site rule
/// with pending breath.
pub fn window_title_has_pending_breath(window_title: &str) -> bool {
    let active_details = crate::detector::ActivityDetector::get_active_window_details();
    let (raw_url, raw_tab_title) = resolve_pending_breath_browser_context(
        window_title,
        &active_details,
        &crate::detector::ActivityDetector::get_active_browser_context,
    );
    let win_lower = window_title.trim().to_lowercase();
    let url_lower = raw_url.trim().to_lowercase();
    let tab_title_lower = raw_tab_title.trim().to_lowercase();
    if (win_lower.is_empty() && url_lower.is_empty() && tab_title_lower.is_empty())
        || is_chronos_block_page_title(&win_lower)
        || crate::filter_guard::is_chronos_block_page_url(&url_lower)
    {
        return false;
    }
    let now = crate::trusted_time::now_secs();
    let Some(conn_mutex) = db::try_get_conn() else {
        let Some(snap) = crate::rules_snapshot::loaded_rules_snapshot() else {
            return false;
        };
        let ctx = crate::rules_snapshot::build_eval_context(&snap, now);
        if !url_lower.is_empty()
            && ctx
                .wl_groups
                .iter()
                .any(|wg| whitelist_items_match_target(&wg.items, &url_lower, &tab_title_lower))
        {
            return false;
        }
        let statuses = crate::rules_snapshot::snapshot_site_rules_status(&snap, now);
        return statuses.into_iter().any(|s| {
            if s.breath_seconds <= 0 || s.is_blocked {
                return false;
            }
            let items = site_patterns_for_rule(&s.entity_id, &s.target_type, &s.pattern);
            let matched = items.iter().any(|item| {
                matches_site_or_keyword(item, &win_lower, &url_lower, &tab_title_lower)
                    && !db::is_item_in_whitelist_groups(&ctx.wl_groups, item)
            });
            if !matched {
                return false;
            }
            let (is_active_day, _) = evaluate_schedule_window(
                snap.rules
                    .iter()
                    .find(|r| r.entity_id == s.entity_id)
                    .and_then(|r| r.schedule_json.as_deref()),
                ctx.cur_h,
                ctx.cur_m,
                ctx.day_of_week,
            );
            is_active_day && !db::is_item_in_whitelist_groups(&ctx.wl_groups, &s.entity_id)
        });
    };

    let pre = EvalEnvPre::load(now);
    let conn = conn_mutex.lock();
    let ctx = EvalEnvContext::from_conn(&conn, now, pre);
    let rules_data = collect_site_rules_data(&conn, ctx.day_start, ctx.day_end);
    browser_context_matches_pending_breath_in_rules(
        &win_lower,
        &url_lower,
        &tab_title_lower,
        &ctx,
        rules_data.into_iter().map(
            |(eid, _name, daily, blocked, ttype, pat, wq, sched, consumed, breath)| {
                (eid, daily, blocked, ttype, pat, wq, sched, consumed, breath)
            },
        ),
        &|eid, raw, wq, c| resolve_effective_daily_quota_with_ctx_on_conn(&conn, eid, raw, wq, c),
        &|eid| crate::attempts::breath_grace_until_on_conn(&conn, eid, now).is_some(),
    )
}

pub fn normalize_desktop_exec(raw_exec: &str) -> Option<String> {
    let cmd = raw_exec.trim();
    if cmd.is_empty() {
        return None;
    }

    // Preserva URIs específicos de jogos em launchers (ex: steam steam://rungameid/730)
    let lower = cmd.to_lowercase();
    for scheme in [
        "steam://rungameid/",
        "heroic://launch/",
        "lutris:rungame/",
        "lutris:rungameid/",
    ] {
        if let Some(pos) = lower.find(scheme) {
            let slice = &cmd[pos..];
            let token = slice
                .split_whitespace()
                .next()
                .unwrap_or(slice)
                .trim_matches('"')
                .trim_matches('\'');
            if !token.is_empty() {
                return Some(token.to_string());
            }
        }
    }

    // Suporte a `steam -applaunch <appid>`
    let tokens: Vec<&str> = cmd.split_whitespace().collect();
    for w in tokens.windows(2) {
        if w[0].eq_ignore_ascii_case("-applaunch") {
            let id_clean = w[1].trim_matches('"').trim_matches('\'');
            if id_clean.chars().all(|c| c.is_ascii_digit()) && !id_clean.is_empty() {
                return Some(format!("steam://rungameid/{id_clean}"));
            }
        }
    }

    // Web apps (`omarchy-launch-webapp <url>`, browser `--app=<url>`, `--app-id=...`, `firefoxpwa`)
    // must be identified by their URL / WMClass, never by the browser/wrapper binary.
    if let Some(webapp) = crate::detector::extract_webapp_from_exec_cmd(cmd) {
        return Some(webapp);
    }

    // Suporte a `flatpak run com.app.Id ...`
    if tokens.len() >= 3
        && std::path::Path::new(tokens[0].trim_matches('"'))
            .file_name()
            .and_then(|f| f.to_str())
            .map(|b| b.eq_ignore_ascii_case("flatpak"))
            .unwrap_or(false)
        && tokens[1] == "run"
    {
        return Some(tokens[2].trim_matches('"').to_string());
    }

    let is_wrapper_token = |raw: &str| -> bool {
        let clean = raw.trim_matches('"').trim_matches('\'');
        let base = clean
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(clean)
            .to_lowercase();
        matches!(base.as_str(), "env" | "chronos-launcher-env")
    };
    let first = tokens
        .iter()
        .copied()
        .find(|t| !t.starts_with('%') && !t.contains('=') && !is_wrapper_token(t))
        .unwrap_or(cmd)
        .trim_matches('"')
        .trim_matches('\'');
    let clean = std::path::Path::new(first)
        .file_name()
        .and_then(|f| f.to_str())
        .unwrap_or(first);
    if clean.is_empty() {
        None
    } else {
        Some(clean.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppTarget {
    pub name: String,
    pub exec: String,
}

impl AppTarget {
    pub fn extract_steam_app_id(&self) -> Option<i64> {
        let lower = self.exec.trim().to_lowercase();
        if let Some(rest) = lower.strip_prefix("steam://rungameid/") {
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(id) = digits.parse::<i64>() {
                if id > 0 {
                    return Some(id);
                }
            }
        }
        if let Some(pos) = lower.find("steam_app_") {
            let rest = &lower[pos + "steam_app_".len()..];
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(id) = digits.parse::<i64>() {
                if id > 0 {
                    return Some(id);
                }
            }
        }
        let tokens: Vec<&str> = lower.split_whitespace().collect();
        for w in tokens.windows(2) {
            if w[0] == "-applaunch" {
                if let Ok(id) = w[1].parse::<i64>() {
                    if id > 0 {
                        return Some(id);
                    }
                }
            }
        }
        None
    }

    pub fn is_launcher(&self) -> bool {
        let e = self.exec.trim().to_lowercase();
        let base = crate::detector::extract_binary_basename(&e);
        e.starts_with("steam://")
            || e.starts_with("heroic://")
            || e.starts_with("lutris:")
            || matches!(
                e.as_str(),
                "steam" | "steamwebhelper" | "heroic" | "lutris" | "wine" | "wine64" | "proton" | "bottles"
            )
            || matches!(
                base.as_str(),
                "steam" | "steamwebhelper" | "heroic" | "lutris" | "wine" | "wine64" | "proton" | "bottles"
            )
    }

    /// Verdadeiro quando o alvo representa um JOGO executado dentro de um launcher
    /// (ex: `{name: "Counter-Strike 2", exec: "steam"}` ou `exec: "steam://rungameid/730"`),
    /// e NÃO o próprio aplicativo launcher adicionado explicitamente (ex: `{name: "Steam", exec: "steam"}`).
    pub fn is_launcher_hosted_game(&self) -> bool {
        if !self.is_launcher() {
            return false;
        }
        if self.extract_steam_app_id().is_some() {
            return true;
        }
        let e = self.exec.trim().to_lowercase();
        if e.starts_with("steam://") || e.starts_with("heroic://") || e.starts_with("lutris:") {
            return true;
        }
        let n = self.name.trim();
        !n.is_empty() && !crate::detector::is_generic_launcher_token(n)
    }

    pub fn is_webapp(&self) -> bool {
        crate::detector::parse_webapp_identity(&self.exec).is_some()
    }
}

pub(crate) fn app_matches_browser_host(app: &AppTarget, host: &str) -> bool {
    if host.is_empty() {
        return false;
    }
    let name_lower = app.name.trim().to_lowercase();
    let exec_lower = app.exec.trim().to_lowercase();
    if let Some(webapp) = crate::detector::parse_webapp_identity(&app.exec) {
        if let Some(ref wh) = webapp.host {
            if crate::detector::host_matches_domain(host, wh) {
                return true;
            }
            return crate::proxy::known_domains_for_app(wh)
                .iter()
                .any(|d| crate::detector::host_matches_domain(host, d));
        }
        if webapp.wm_class.is_some() {
            return false;
        }
        return crate::proxy::known_domains_for_app(&name_lower)
            .iter()
            .any(|d| crate::detector::host_matches_domain(host, d));
    }
    let mut domains: Vec<&str> = crate::proxy::known_domains_for_app(&name_lower).to_vec();
    domains.extend_from_slice(crate::proxy::known_domains_for_app(&exec_lower));
    domains
        .iter()
        .any(|d| crate::detector::host_matches_domain(host, d))
}

pub fn evaluate_app_target_activity(
    app: &AppTarget,
    active_details: &crate::detector::ActiveWindowDetails,
    win_lower: &str,
    all_windows_info: &[crate::detector::WindowInfo],
) -> Option<String> {
    let tab_host = if !app.is_launcher() && active_details.is_browser {
        crate::detector::WindowInfo::active_browser_tab_host()
    } else {
        None
    };
    evaluate_app_target_activity_with_host(
        app,
        active_details,
        win_lower,
        all_windows_info,
        tab_host.as_deref(),
        &mut |exec| get_detector().lock().is_process_running(exec),
    )
}

pub(crate) fn evaluate_app_target_activity_with_host(
    app: &AppTarget,
    active_details: &crate::detector::ActiveWindowDetails,
    win_lower: &str,
    all_windows_info: &[crate::detector::WindowInfo],
    active_browser_host: Option<&str>,
    is_proc_running: &mut dyn FnMut(&str) -> bool,
) -> Option<String> {
    if crate::self_guard::is_chronos_app_target(&app.exec)
        || crate::self_guard::is_chronos_app_target(&app.name)
        || crate::self_guard::is_chronos_window(&active_details.class, &active_details.initial_class)
        || crate::self_guard::is_chronos_block_page_title(&active_details.title)
    {
        return None;
    }
    if app.is_launcher_hosted_game() {
        let steam_app_id = app.extract_steam_app_id();
        let active_win = active_details.as_window_info();
        if active_win.matches_game_window(&app.name, steam_app_id) {
            return Some(format!("Jogo '{}' em foco", app.name));
        }
        if all_windows_info
            .iter()
            .any(|w| w.matches_game_window(&app.name, steam_app_id))
        {
            return Some(format!("Jogo '{}' com janela aberta", app.name));
        }
        if let Some(appid) = steam_app_id {
            if get_detector().lock().is_steam_appid_running(appid) {
                return Some(format!("Jogo '{}' em execução (AppID {})", app.name, appid));
            }
        }
        return None;
    }

    let name_lower = app.name.to_lowercase();
    let exec_lower = app.exec.to_lowercase();
    let base_exec = crate::detector::extract_binary_basename(&exec_lower);
    let is_launcher = app.is_launcher();
    let is_webapp = app.is_webapp();

    let is_focused = if is_webapp {
        crate::detector::WindowInfo {
            title: String::new(),
            ..active_details.as_window_info()
        }
        .matches_app(&app.name, &app.exec)
    } else {
        (!active_details.class.is_empty()
            && (active_details.class == name_lower
                || active_details.class == exec_lower
                || (!base_exec.is_empty() && active_details.class == base_exec)))
            || (!active_details.initial_class.is_empty()
                && (active_details.initial_class == name_lower
                    || active_details.initial_class == exec_lower
                    || (!base_exec.is_empty() && active_details.initial_class == base_exec)))
            || (!win_lower.is_empty()
                && !active_details.is_browser
                && (win_lower == name_lower || win_lower.starts_with(&format!("{name_lower} - "))))
    };

    // App used as a site in the focused browser tab (youtube.com for "YouTube", ...).
    let in_browser_tab = !is_launcher
        && active_details.is_browser
        && active_browser_host.is_some_and(|h| app_matches_browser_host(app, h));

    let has_window = all_windows_info
        .iter()
        .any(|w| w.matches_app(&app.name, &app.exec));
    let proc_target = if app.exec.trim().is_empty() {
        app.name.as_str()
    } else {
        app.exec.as_str()
    };
    let is_running_bg = if !is_launcher && !is_webapp {
        is_proc_running(proc_target)
    } else {
        false
    };

    if is_focused {
        Some(format!("App '{}' em foco", app.name))
    } else if in_browser_tab {
        Some(format!("App '{}' no navegador", app.name))
    } else if has_window {
        Some(format!("App '{}' com janela aberta", app.name))
    } else if is_running_bg {
        Some(format!("App '{}' em 2º plano", app.name))
    } else {
        None
    }
}

fn enforce_app_target_block(
    entity_id: &str,
    app: &AppTarget,
    wl_groups: &[db::WhitelistGroupItem],
    reason: &str,
    windows: &[crate::detector::WindowInfo],
) {
    if crate::self_guard::is_chronos_app_target(&app.exec)
        || crate::self_guard::is_chronos_app_target(&app.name)
    {
        return;
    }
    if db::is_item_in_whitelist_groups(wl_groups, &app.name)
        || db::is_item_in_whitelist_groups(wl_groups, &app.exec)
    {
        return;
    }

    let is_webapp = app.is_webapp();
    // Block screen (like the +18 cover) only when the app was really open.
    let has_matching_window = if is_webapp {
        windows.iter().any(|w| {
            !crate::self_guard::is_chronos_window(&w.class, &w.initial_class)
                && !crate::self_guard::is_chronos_block_page_title(&w.title)
                && w.matches_app(&app.name, &app.exec)
        })
    } else {
        windows.iter().any(|w| {
            crate::detector::classify_window_for_app_block(w, &app.name, &app.exec).is_some()
        })
    };
    let was_open = (!app.is_launcher()
        && !is_webapp
        && get_detector().lock().is_process_running(&app.exec))
        || has_matching_window;
    if was_open {
        let attempt_entity = if app.exec.trim().is_empty() {
            app.name.as_str()
        } else {
            app.exec.as_str()
        };
        let _ = crate::attempts::record_attempt(
            attempt_entity,
            entity_id,
            crate::attempts::ATTEMPT_KIND_BLOCKED,
        );
        crate::screen_guard::publish_app_block(&app.name, reason, entity_id);
    }

    let _close_dbg = enter_close_debug(reason, "engine::enforce_app_target_block");
    let aw = crate::platform::current().active_window();
    close_app_target_with(
        app,
        reason,
        "engine::enforce_app_target_block",
        windows,
        aw,
        &mut |exec| {
            tick_debug_record_close_action(
                "kill_processes",
                exec,
                reason,
                "engine::enforce_app_target_block",
            );
            get_detector().lock().kill_processes(exec);
        },
        &mut |pid| {
            tick_debug_record_close_action(
                "kill_pid_tree",
                &pid.to_string(),
                reason,
                "engine::enforce_app_target_block",
            );
            get_detector().lock().kill_pid_tree(pid);
        },
        &mut |app_id, game_name| {
            tick_debug_record_close_action(
                "kill_steam_appid_processes",
                game_name,
                reason,
                "engine::enforce_app_target_block",
            );
            get_detector()
                .lock()
                .kill_steam_appid_processes(app_id.unwrap_or(0), game_name);
            ActivityDetector::close_game_window_only(game_name, app_id);
        },
    );
}

fn close_matched_app_windows(
    app: &AppTarget,
    reason: &str,
    caller: &str,
    windows: &[crate::detector::WindowInfo],
    aw: &dyn crate::platform::ActiveWindow,
    mut kill_pid_tree: Option<&mut dyn FnMut(u32)>,
) {
    let mut seen_pids = std::collections::HashSet::new();
    for w in windows {
        let Some(match_kind) =
            crate::detector::classify_window_for_app_block(w, &app.name, &app.exec)
        else {
            continue;
        };
        if !w.address.is_empty() {
            let _ = close_window_by_address_logged(aw, &w.address, reason, caller);
        } else if match_kind == crate::detector::AppWindowCloseMatch::DirectProcessOrClass
            && w.pid > 1
        {
            let _ = close_window_by_pid_logged(aw, w.pid, reason, caller);
        } else if !w.title.trim().is_empty() {
            let _ = close_window_by_title_logged(aw, w.title.trim(), reason, caller);
        }

        if match_kind == crate::detector::AppWindowCloseMatch::DirectProcessOrClass
            && w.pid > 1
            && seen_pids.insert(w.pid)
        {
            if let Some(ref mut kill_fn) = kill_pid_tree {
                kill_fn(w.pid);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn close_app_target_with(
    app: &AppTarget,
    reason: &str,
    caller: &str,
    windows: &[crate::detector::WindowInfo],
    aw: &dyn crate::platform::ActiveWindow,
    kill_exec: &mut dyn FnMut(&str),
    kill_pid_tree: &mut dyn FnMut(u32),
    kill_steam_game: &mut dyn FnMut(Option<i64>, &str),
) {
    if crate::self_guard::is_chronos_app_target(&app.exec)
        || crate::self_guard::is_chronos_app_target(&app.name)
    {
        return;
    }
    if app.name.trim().is_empty() && app.exec.trim().is_empty() {
        return;
    }
    if app.is_launcher_hosted_game() {
        let app_id = app.extract_steam_app_id();
        kill_steam_game(app_id, &app.name);
    } else if app.is_launcher() {
        close_matched_app_windows(app, reason, caller, windows, aw, None);
    } else if app.is_webapp() {
        for w in windows.iter().filter(|w| {
            !crate::self_guard::is_chronos_window(&w.class, &w.initial_class)
                && !crate::self_guard::is_chronos_block_page_title(&w.title)
                && w.matches_app(&app.name, &app.exec)
        }) {
            if !w.address.is_empty() {
                let _ = close_window_by_address_logged(aw, &w.address, reason, caller);
            } else if !w.title.trim().is_empty() {
                let _ = close_window_by_title_logged(aw, w.title.trim(), reason, caller);
            }
        }
    } else {
        if !app.exec.trim().is_empty() {
            kill_exec(&app.exec);
        }
        close_matched_app_windows(app, reason, caller, windows, aw, Some(kill_pid_tree));
    }
}

pub(crate) const EXTENSION_CONNECTED_MAX_AGE_MS: i64 = 60_000;

/// Canonical browser key (`edge`, `chrome`, `chromium`, `brave`, `opera`, `vivaldi`, `firefox`)
/// matching what the browser extensions report in `/api/status?browser=...`.
pub(crate) fn browser_family_for_window(
    active: &crate::detector::ActiveWindowDetails,
) -> Option<&'static str> {
    let c = active.class.trim().to_ascii_lowercase();
    let ic = active.initial_class.trim().to_ascii_lowercase();
    let t = normalize_browser_title(&active.title);
    let has = |needle: &str| c.contains(needle) || ic.contains(needle);
    if has("edge")
        || t.contains("microsoft edge")
        || t.contains("microsoft\u{2026} edge")
    {
        Some("edge")
    } else if has("brave") {
        Some("brave")
    } else if has("opera") {
        Some("opera")
    } else if has("vivaldi") {
        Some("vivaldi")
    } else if has("firefox")
        || has("waterfox")
        || has("librewolf")
        || has("zen")
        || t.contains("mozilla firefox")
    {
        Some("firefox")
    } else if has("google-chrome")
        || has("google chrome")
        || c == "chrome"
        || ic == "chrome"
        || t.contains("google chrome")
    {
        Some("chrome")
    } else if has("chromium") || has("chrom") || t.contains("chromium") {
        Some("chromium")
    } else {
        None
    }
}

pub(crate) fn extension_connection_detail(
    active: &crate::detector::ActiveWindowDetails,
    reports: &[(String, String, i64)],
) -> (bool, String) {
    let Some(family) = browser_family_for_window(active) else {
        return (false, "family=none".to_string());
    };
    if let Some((browser, ver, age_ms)) = reports.iter().find(|(browser, _ver, age_ms)| {
        let b = browser.trim().to_ascii_lowercase();
        b == family && *age_ms >= -5_000 && *age_ms <= EXTENSION_CONNECTED_MAX_AGE_MS
    }) {
        return (true, format!("{browser}@{ver}:{age_ms}ms"));
    }
    if let Some((browser, ver, age_ms)) = reports
        .iter()
        .find(|(browser, _, _)| browser.trim().to_ascii_lowercase() == family)
    {
        return (
            false,
            format!("family={family},stale={browser}@{ver}:{age_ms}ms"),
        );
    }
    (false, format!("family={family},none(n={})", reports.len()))
}

pub(crate) fn extension_connected_for_window_with(
    active: &crate::detector::ActiveWindowDetails,
    reports: &[(String, String, i64)],
) -> bool {
    extension_connection_detail(active, reports).0
}

fn extension_connected_for_window(active: &crate::detector::ActiveWindowDetails) -> bool {
    let reports = crate::local_api::extension_reports();
    extension_connected_for_window_with(active, &reports)
}

pub(crate) fn extension_is_handling_site(
    site_item: &str,
    tab_json: Option<&serde_json::Value>,
    now_ms: i64,
) -> bool {
    let Some(v) = tab_json else {
        return false;
    };
    let ts = v.get("timestamp_ms").and_then(|t| t.as_i64()).unwrap_or(0);
    if (now_ms - ts).abs() > 2000 {
        return false;
    }
    let url = v.get("url").and_then(|u| u.as_str()).unwrap_or("").trim().to_lowercase();
    if url.is_empty() {
        return false;
    }
    let title = v.get("title").and_then(|t| t.as_str()).unwrap_or("").trim().to_lowercase();
    matches_site_or_keyword(site_item, "", &url, &title)
}

#[cfg(test)]
pub(crate) fn should_run_native_site_block_with(
    active: &crate::detector::ActiveWindowDetails,
    site_item: &str,
    reports: &[(String, String, i64)],
    tab_json: Option<&serde_json::Value>,
    now_ms: i64,
    wl_groups: &[db::WhitelistGroupItem],
) -> bool {
    !extension_connected_for_window_with(active, reports)
        && !extension_is_handling_site(site_item, tab_json, now_ms)
        && !db::is_item_in_whitelist_groups(wl_groups, site_item)
}

fn extension_is_handling_site_now(site_item: &str) -> bool {
    let Ok(raw) = std::fs::read_to_string(crate::detector::WindowInfo::active_tab_file_path()) else {
        return false;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return false;
    };
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    extension_is_handling_site(site_item, Some(&v), now_ms)
}

/// ADULT-W-REL-2: decisão pura para o filtro +18 no motor nativo (sem extensão).
pub(crate) fn native_adult_decision_with(
    host: &str,
    title: &str,
    filter_enabled: bool,
    extension_connected: bool,
    on_block_page: bool,
    check: &dyn Fn(&str, &str) -> Option<crate::adult::AdultHit>,
) -> Option<crate::adult::AdultHit> {
    if !filter_enabled || extension_connected || on_block_page {
        return None;
    }
    check(host, title)
}

pub fn native_adult_decision(
    host: &str,
    title: &str,
    filter_enabled: bool,
    extension_connected: bool,
    on_block_page: bool,
) -> Option<crate::adult::AdultHit> {
    native_adult_decision_with(
        host,
        title,
        filter_enabled,
        extension_connected,
        on_block_page,
        &crate::adult::check,
    )
}

const ADULT_NATIVE_LOG_MAX_BYTES: u64 = 200 * 1024;

struct AdultNativeDiagLog {
    last_path: Option<std::path::PathBuf>,
    last_native_payload: Option<String>,
    last_rules_payload: Option<String>,
    max_bytes: u64,
}

static ADULT_NATIVE_LOG: parking_lot::Mutex<AdultNativeDiagLog> =
    parking_lot::Mutex::new(AdultNativeDiagLog {
        last_path: None,
        last_native_payload: None,
        last_rules_payload: None,
        max_bytes: ADULT_NATIVE_LOG_MAX_BYTES,
    });

/// Normalizes self-mutating counters inside `ext_report="..."` (such as
/// `stale=edge@1.3.0.6:141573151ms` or `edge@1.3.0.6:120ms`) so log deduplication
/// treats repeated ticks for the same tab and decision as identical.
pub(crate) fn adult_native_log_dedup_key(payload: &str) -> String {
    const MARKER: &str = "ext_report=\"";
    let Some(start) = payload.find(MARKER) else {
        return payload.to_string();
    };
    let val_start = start + MARKER.len();
    let Some(rel_end) = payload[val_start..].find('"') else {
        return payload.to_string();
    };
    let val_end = val_start + rel_end;
    let ext_val = &payload[val_start..val_end];

    let mut normalized_ext = String::with_capacity(ext_val.len());
    let bytes = ext_val.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b':' {
            let mut j = i + 1;
            if j < bytes.len() && bytes[j] == b'-' {
                j += 1;
            }
            let digit_start = j;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j > digit_start
                && bytes[j..].starts_with(b"ms")
                && (j + 2 == bytes.len() || bytes[j + 2] == b',')
            {
                normalized_ext.push_str(":*ms");
                i = j + 2;
                continue;
            }
        }
        if let Some(ch) = ext_val[i..].chars().next() {
            normalized_ext.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    let mut out = String::with_capacity(payload.len());
    out.push_str(&payload[..val_start]);
    out.push_str(&normalized_ext);
    out.push_str(&payload[val_end..]);
    out
}

impl AdultNativeDiagLog {
    fn append_at(
        &mut self,
        path: &std::path::Path,
        bucket: &str,
        timestamp: &str,
        payload: &str,
    ) -> bool {
        use std::io::Write;
        let dedup_key = adult_native_log_dedup_key(payload);
        let same_path = self.last_path.as_deref() == Some(path);
        let last_for_bucket = if bucket == "rules" {
            &mut self.last_rules_payload
        } else {
            &mut self.last_native_payload
        };
        if same_path && last_for_bucket.as_deref() == Some(dedup_key.as_str()) {
            return false;
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let line = format!("{timestamp} {payload}\n");
        let line_len = line.len() as u64;
        if let Ok(meta) = std::fs::metadata(path) {
            if meta.len() >= self.max_bytes
                || meta.len().saturating_add(line_len) > self.max_bytes
            {
                let mut rotated_os = path.as_os_str().to_os_string();
                rotated_os.push(".1");
                let rotated = std::path::PathBuf::from(rotated_os);
                let _ = std::fs::remove_file(&rotated);
                let _ = std::fs::rename(path, &rotated);
            }
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = f.write_all(line.as_bytes());
        }
        if !same_path {
            self.last_native_payload = None;
            self.last_rules_payload = None;
            self.last_path = Some(path.to_path_buf());
        }
        if bucket == "rules" {
            self.last_rules_payload = Some(dedup_key);
        } else {
            self.last_native_payload = Some(dedup_key);
        }
        true
    }
}

fn sanitize_adult_native_log_field(raw: &str) -> String {
    raw.chars()
        .map(|c| match c {
            '\r' | '\n' | '\t' => ' ',
            '"' => '\'',
            _ => c,
        })
        .collect::<String>()
        .trim()
        .to_string()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn format_adult_native_log_payload(
    path_kind: &str,
    window_title: &str,
    browser_url_lower: &str,
    adult_enabled: bool,
    ext_connected: bool,
    ext_report_source: &str,
    on_block_page: bool,
    adult_check_result: Option<&crate::adult::AdultHit>,
    enforce_called: bool,
    browser_addr: Option<&str>,
    nav_result: Option<bool>,
) -> String {
    let check_str = match adult_check_result {
        Some(hit) => format!(
            "hit({}:{})",
            hit.method,
            sanitize_adult_native_log_field(&hit.detail)
        ),
        None => "none".to_string(),
    };
    let addr_str = browser_addr
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .map(sanitize_adult_native_log_field)
        .unwrap_or_else(|| "none".to_string());
    let nav_str = match nav_result {
        Some(true) => "true",
        Some(false) => "false",
        None => "none",
    };
    format!(
        "path={} title=\"{}\" url=\"{}\" adult_enabled={} ext_connected={} ext_report=\"{}\" on_block_page={} adult_check={} enforce_called={} browser_addr=\"{}\" nav_ok={}",
        sanitize_adult_native_log_field(path_kind),
        sanitize_adult_native_log_field(window_title),
        sanitize_adult_native_log_field(browser_url_lower),
        adult_enabled,
        ext_connected,
        sanitize_adult_native_log_field(ext_report_source),
        on_block_page,
        check_str,
        enforce_called,
        addr_str,
        nav_str,
    )
}

fn adult_native_log_path() -> std::path::PathBuf {
    crate::profile::data_dir().join("adult_native.log")
}

fn record_adult_native_diag_log(bucket: &str, payload: &str) {
    let path = adult_native_log_path();
    let ts = crate::grayscale::format_diag_timestamp();
    ADULT_NATIVE_LOG
        .lock()
        .append_at(&path, bucket, &ts, payload);
}

#[cfg(test)]
pub(crate) fn reset_adult_native_log_for_test() {
    let mut guard = ADULT_NATIVE_LOG.lock();
    guard.last_path = None;
    guard.last_native_payload = None;
    guard.last_rules_payload = None;
    guard.max_bytes = ADULT_NATIVE_LOG_MAX_BYTES;
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn enforce_native_adult_for_browser_with(
    active_details: &crate::detector::ActiveWindowDetails,
    browser_url_lower: &str,
    browser_title_lower: &str,
    filter_enabled: bool,
    ext_reports: &[(String, String, i64)],
    check: &dyn Fn(&str, &str) -> Option<crate::adult::AdultHit>,
    resolve_browser_addr: &dyn Fn(&crate::detector::ActiveWindowDetails) -> Option<String>,
    navigate_tab: &dyn Fn(&str, &str) -> bool,
    close_tab: &dyn Fn(&str) -> bool,
    minimize_window: &dyn Fn(&str),
    publish_block: &dyn Fn(&str, &str, &str),
) -> bool {
    if !active_details.is_browser
        || crate::self_guard::is_chronos_window(&active_details.class, &active_details.initial_class)
        || crate::self_guard::is_chronos_web_url(browser_url_lower)
    {
        if crate::self_guard::is_chronos_web_url(browser_url_lower)
            || is_chronos_block_page_title(&active_details.title)
        {
            note_block_page_seen(std::time::Instant::now());
        }
        return false;
    }
    let on_block_page = is_chronos_block_page_title(&active_details.title)
        || crate::filter_guard::is_chronos_block_page_url(browser_url_lower);
    if on_block_page {
        note_block_page_seen(std::time::Instant::now());
    }
    let (ext_connected, ext_source) = extension_connection_detail(active_details, ext_reports);
    let check_hit = check(browser_url_lower, browser_title_lower);
    let decision = native_adult_decision_with(
        browser_url_lower,
        browser_title_lower,
        filter_enabled,
        ext_connected,
        on_block_page,
        &|_, _| check_hit.clone(),
    );
    let Some(hit) = decision else {
        let payload = format_adult_native_log_payload(
            "adult_native",
            &active_details.title,
            browser_url_lower,
            filter_enabled,
            ext_connected,
            &ext_source,
            on_block_page,
            check_hit.as_ref(),
            false,
            None,
            None,
        );
        record_adult_native_diag_log("native", &payload);
        return false;
    };
    let browser_addr = resolve_browser_addr(active_details);
    let reason = crate::adult::blocked_reason(&hit);
    let adult_reason = format!("+18:{reason}");
    let _close_dbg = enter_close_debug(&adult_reason, "engine::enforce_adult_native_block_with");
    let nav_result = enforce_site_target_block_with(
        "adult_filter",
        &hit.detail,
        "adult",
        browser_addr.as_deref(),
        navigate_tab,
        close_tab,
        minimize_window,
        publish_block,
    );
    let payload = format_adult_native_log_payload(
        "adult_native",
        &active_details.title,
        browser_url_lower,
        filter_enabled,
        ext_connected,
        &ext_source,
        on_block_page,
        check_hit.as_ref(),
        true,
        browser_addr.as_deref(),
        nav_result,
    );
    record_adult_native_diag_log("native", &payload);
    true
}

/// Título de janela de uma página de bloqueio do Chronos ("Site Indisponível - Chronos - … Edge").
pub fn is_chronos_block_page_title(window_title: &str) -> bool {
    let t = window_title.to_lowercase();
    let page = strip_browser_title_suffix(&t);
    page.ends_with("- chronos") || t.contains(" - chronos - ") || t.ends_with(" - chronos")
}

/// URL da página de bloqueio do servidor local deste perfil (BLOCK-PAGE).
/// `url` aponta para o site (a página volta sozinha para ele quando a regra liberar).
pub fn blocked_page_url(entity_id: &str, site: &str) -> String {
    let site = site.trim();
    let mut url = format!(
        "http://127.0.0.1:{}/blocked?entity={}&site={}",
        crate::profile::api_port(),
        crate::steam_api::url_encode(entity_id),
        crate::steam_api::url_encode(site),
    );
    let looks_like_host = site.contains('.') && !site.contains(char::is_whitespace) && !site.contains('/');
    if looks_like_host {
        url.push_str("&url=");
        url.push_str(&crate::steam_api::url_encode(&format!("https://{site}")));
    }
    // A aba passou pelo site antes da página: o "Voltar" da página pula os dois.
    url.push_str("&via=nav");
    url
}

/// Mesma tentativa (site + regra) dentro desta janela conta uma vez só (BLOCK-PAGE: voltar
/// para o site e ser levado de novo à página de bloqueio não é tentativa nova).
const SITE_ATTEMPT_DEDUPE: std::time::Duration = std::time::Duration::from_secs(10);

static LAST_BLOCK_PAGE_SEEN: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

/// O motor viu a aba do navegador numa página de bloqueio do Chronos agora.
pub(crate) fn note_block_page_seen(now: std::time::Instant) {
    *LAST_BLOCK_PAGE_SEEN.lock().unwrap_or_else(|e| e.into_inner()) = Some(now);
}

/// Voltar da página de bloqueio cai de novo no site (histórico): não é tentativa nova.
fn returning_from_block_page(now: std::time::Instant) -> bool {
    LAST_BLOCK_PAGE_SEEN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_some_and(|at| now.saturating_duration_since(at) < std::time::Duration::from_secs(5))
}

fn should_record_site_attempt(site: &str, entity_id: &str, now: std::time::Instant) -> bool {
    static LAST: std::sync::Mutex<Option<(String, std::time::Instant)>> = std::sync::Mutex::new(None);
    let key = format!("{entity_id}\u{0}{}", site.to_ascii_lowercase());
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((k, at)) = last.as_ref() {
        if *k == key && now.saturating_duration_since(*at) < SITE_ATTEMPT_DEDUPE {
            return false;
        }
    }
    *last = Some((key, now));
    true
}

/// Site bloqueado no navegador SEM extensão (BLOCK-PAGE): a própria aba vai para a página
/// `/blocked` do servidor local. Só se isso não for possível: fecha a aba (ou minimiza) e
/// publica a tela de bloqueio do app como último recurso.
pub(crate) fn enforce_site_target_block_with(
    entity_id: &str,
    site_item: &str,
    reason: &str,
    browser_window_address: Option<&str>,
    navigate_tab: &dyn Fn(&str, &str) -> bool,
    close_tab: &dyn Fn(&str) -> bool,
    minimize_window: &dyn Fn(&str),
    publish_block: &dyn Fn(&str, &str, &str),
) -> Option<bool> {
    let clean_site = site_item.trim();
    if clean_site.is_empty() || crate::self_guard::is_chronos_target(clean_site) {
        return None;
    }
    let now = std::time::Instant::now();
    if !returning_from_block_page(now) && should_record_site_attempt(clean_site, entity_id, now) {
        let _ = crate::attempts::record_attempt(
            clean_site,
            entity_id,
            crate::attempts::ATTEMPT_KIND_BLOCKED,
        );
    }
    let mut nav_ok = None;
    if let Some(addr) = browser_window_address.map(str::trim).filter(|a| !a.is_empty()) {
        let ok = navigate_tab(addr, &blocked_page_url(entity_id, clean_site));
        nav_ok = Some(ok);
        if ok {
            return nav_ok;
        }
        if !close_tab(addr) {
            minimize_window(addr);
        }
    }
    publish_block(clean_site, reason, entity_id);
    nav_ok
}

pub fn parse_group_pattern_rich(pattern: &str) -> (Vec<AppTarget>, Vec<String>) {
    let pattern_trimmed = pattern.trim();
    if pattern_trimmed.starts_with('{') {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(pattern_trimmed) {
            let mut apps = Vec::new();
            let mut sites = Vec::new();
            if let Some(app_list) = v.get("apps").and_then(|a| a.as_array()) {
                for item in app_list {
                    if let Some(s) = item.as_str() {
                        let t = s.trim();
                        if !t.is_empty() && !crate::self_guard::is_chronos_app_target(t) {
                            apps.push(AppTarget {
                                name: t.to_string(),
                                exec: t.to_string(),
                            });
                        }
                    } else if let Some(obj) = item.as_object() {
                        let name = obj.get("name").and_then(|n| n.as_str()).unwrap_or("").trim();
                        let exec = obj.get("exec").and_then(|e| e.as_str()).unwrap_or("").trim();
                        if !name.is_empty() || !exec.is_empty() {
                            if !crate::self_guard::is_chronos_app_target(name)
                                && !crate::self_guard::is_chronos_app_target(exec)
                            {
                                apps.push(AppTarget {
                                    name: if !name.is_empty() { name.to_string() } else { exec.to_string() },
                                    exec: if !exec.is_empty() { exec.to_string() } else { name.to_string() },
                                });
                            }
                        }
                    }
                }
            }
            if let Some(site_list) = v.get("sites").and_then(|s| s.as_array()) {
                for item in site_list {
                    if let Some(s) = item.as_str() {
                        let t = s.trim();
                        if !t.is_empty() && !crate::self_guard::is_chronos_target(t) {
                            sites.push(t.to_string());
                        }
                    }
                }
            }
            return (apps, sites);
        }
    }
    // Fallback: CSV pattern
    let mut apps = Vec::new();
    let mut sites = Vec::new();
    for item in pattern.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if crate::self_guard::is_chronos_target(item) {
            continue;
        }
        if item.contains('.') && !item.ends_with(".exe") && !item.ends_with(".bin") {
            sites.push(item.to_string());
        } else {
            apps.push(AppTarget {
                name: item.to_string(),
                exec: item.to_string(),
            });
        }
    }
    (apps, sites)
}

pub fn parse_group_pattern(pattern: &str) -> (Vec<String>, Vec<String>) {
    let (rich_apps, sites) = parse_group_pattern_rich(pattern);
    let apps = rich_apps.into_iter().map(|a| a.name).collect();
    (apps, sites)
}

/// Parses a `GROUP` pattern into `(apps, sites_and_keywords)`, merging `sites` and
/// `keywords` (case-insensitively deduplicated, ignoring Chronos self-targets).
pub(crate) fn parse_group_pattern_with_keywords(pattern: &str) -> (Vec<AppTarget>, Vec<String>) {
    let (apps, mut sites) = parse_group_pattern_rich(pattern);
    let (_, _, keywords) = crate::local_api::parse_group_pattern_details(pattern);
    for kw in keywords {
        if !crate::self_guard::is_chronos_target(&kw)
            && !sites.iter().any(|x| x.eq_ignore_ascii_case(&kw))
        {
            sites.push(kw);
        }
    }
    (apps, sites)
}

/// Which of `patterns` the playing media (tab title/url label) belongs to.
fn media_matched_pattern(media_title: Option<&str>, patterns: &[String]) -> Vec<String> {
    let t = media_title.unwrap_or("").to_lowercase();
    if t.is_empty() {
        return Vec::new();
    }
    patterns
        .iter()
        .find(|p| {
            let clean = p.trim().trim_start_matches("www.").to_lowercase();
            let root = clean.split('.').next().unwrap_or("");
            (!clean.is_empty() && t.contains(&clean)) || (root.len() >= 3 && t.contains(root))
        })
        .cloned()
        .into_iter()
        .collect()
}

/// Tamper penalty (set by the root vault): every session stays blocked until local midnight.
pub fn penalty_active(now: i64) -> bool {
    db::try_get_conn().is_some()
        && db::get_config("penalty_until")
            .and_then(|v| v.parse::<i64>().ok())
            .is_some_and(|until| until > now)
}

/// Reaction to tampering chosen by the user: "restore" (default) or "restore_penalty".
pub fn tamper_reaction() -> String {
    db::get_config("tamper_reaction").unwrap_or_else(|| "restore".to_string())
}

/// Changing to the lighter reaction is refused while anti-cheat is active.
pub fn set_tamper_reaction(reaction: &str) -> Result<(), String> {
    if reaction != "restore" && reaction != "restore_penalty" {
        return Err("Reação inválida.".to_string());
    }
    if reaction == "restore" && tamper_reaction() == "restore_penalty" && get_anti_cheat_state().is_active {
        return Err("Anti-Burla ativo: a penalidade por burla não pode ser desligada agora.".to_string());
    }
    db::set_config("tamper_reaction", reaction)
        .map(|_| {
            let _ = db::bump_state_revision();
        })
        .map_err(|e| e.to_string())
}

const EMERGENCY_LOCK_START_KEY: &str = "emergency_leisure_lock_start_utc";
const EMERGENCY_DAILY_BONUSES_KEY: &str = "emergency_daily_bonuses";

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, Default)]
pub(crate) struct EmergencyDailyBonus {
    date: String,
    bonus_seconds: i64,
}

fn load_emergency_daily_bonuses() -> std::collections::BTreeMap<String, EmergencyDailyBonus> {
    db::get_config(EMERGENCY_DAILY_BONUSES_KEY)
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub(crate) struct EvalEnvPre {
    pub(crate) penalty_until: i64,
    pub(crate) leisure_locked_start: i64,
    pub(crate) emergency_bonuses: std::collections::BTreeMap<String, EmergencyDailyBonus>,
    pub(crate) pomodoro_status: crate::pomodoro::PomodoroStatus,
    pub(crate) wl_groups: Vec<db::WhitelistGroupItem>,
    pub(crate) device_id: String,
}

impl EvalEnvPre {
    pub(crate) fn load(now: i64) -> Self {
        if db::try_get_conn().is_none() {
            return Self {
                penalty_until: 0,
                leisure_locked_start: 0,
                emergency_bonuses: std::collections::BTreeMap::new(),
                pomodoro_status: crate::pomodoro::PomodoroStatus {
                    phase: crate::pomodoro::Phase::Off,
                    cycle: 0,
                    total_cycles: 0,
                    remaining_secs: 0,
                    phase_ends_utc: 0,
                },
                wl_groups: Vec::new(),
                device_id: "DEV-0001".to_string(),
            };
        }
        let _ = crate::locked_tz::locked_tz();
        let penalty_until = db::get_config("penalty_until")
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0);
        let leisure_locked_start = db::get_config(EMERGENCY_LOCK_START_KEY)
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0);
        let emergency_bonuses = load_emergency_daily_bonuses();
        let pomodoro_status = crate::pomodoro::current_at(now);
        let wl_groups = db::get_all_whitelist_groups();
        let device_id = db::get_config("device_id")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s != "local_device")
            .unwrap_or_else(|| "DEV-0001".to_string());
        Self {
            penalty_until,
            leisure_locked_start,
            emergency_bonuses,
            pomodoro_status,
            wl_groups,
            device_id,
        }
    }

    /// Same data as [`Self::load`], read only from `conn` (Windows Guard, or callers already holding the lock).
    pub(crate) fn from_conn_isolated(conn: &rusqlite::Connection, now: i64) -> Self {
        let penalty_until = conn
            .query_row("SELECT value FROM app_config WHERE key = 'penalty_until'", [], |r| r.get::<_, String>(0))
            .ok()
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0);
        let leisure_locked_start = conn
            .query_row(
                "SELECT value FROM app_config WHERE key = ?1",
                [EMERGENCY_LOCK_START_KEY],
                |r| r.get::<_, String>(0),
            )
            .ok()
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0);
        let device_id = crate::sync::merge::local_device_id_from_conn(conn);
        Self {
            penalty_until,
            leisure_locked_start,
            emergency_bonuses: db::get_config_on_conn(conn, EMERGENCY_DAILY_BONUSES_KEY)
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or_default(),
            pomodoro_status: crate::pomodoro::current_at_on_conn(conn, now),
            wl_groups: db::get_all_whitelist_groups_on_conn(conn),
            device_id,
        }
    }
}

fn consumed_for_rule_on_conn(
    conn: &rusqlite::Connection,
    entity_id: &str,
    day_start: i64,
    day_end: i64,
) -> i64 {
    let persisted = if let Ok(v) =
        crate::sync::merge::consumed_seconds_for_entity(conn, entity_id, day_start, day_end)
    {
        v
    } else {
        conn.query_row(
            "SELECT COALESCE(SUM(ended_at_utc - started_at_utc), 0) FROM usage_intervals
             WHERE entity_id = ?1 AND started_at_utc >= ?2 AND started_at_utc < ?3",
            (entity_id, day_start, day_end),
            |row| row.get(0),
        )
        .unwrap_or(0)
    };
    persisted.saturating_add(pending_usage_seconds(entity_id, day_start))
}

pub(crate) struct EvalEnvContext {
    pub(crate) now: i64,
    pub(crate) day_start: i64,
    pub(crate) day_end: i64,
    pub(crate) today_date: String,
    pub(crate) day_of_week: i32,
    pub(crate) cur_h: i32,
    pub(crate) cur_m: i32,
    pub(crate) cur_s: i32,
    pub(crate) is_weekend: bool,
    pub(crate) penalty_until: i64,
    pub(crate) emergency_tokens: i64,
    pub(crate) leisure_locked_start: i64,
    pub(crate) leisure_locked_until: i64,
    pub(crate) emergency_bonuses: std::collections::BTreeMap<String, EmergencyDailyBonus>,
    pub(crate) pomodoro_status: crate::pomodoro::PomodoroStatus,
    pub(crate) wl_groups: Vec<db::WhitelistGroupItem>,
    /// Tetos da reserva de tempo entre aparelhos (S3): só apertam a cota, nunca liberam.
    pub(crate) reserve_caps: std::collections::BTreeMap<String, i64>,
}

impl EvalEnvContext {
    pub(crate) fn from_conn(conn: &rusqlite::Connection, now: i64, pre: EvalEnvPre) -> Self {
        let lt = crate::locked_tz::local_time_info_for_conn(conn, now);
        let (day_start, day_end, today_date) = (lt.day_start, lt.day_end, lt.today_date);
        let (dow, h, m, s) = (lt.dow, lt.cur_h, lt.cur_m, lt.cur_s);

        {
            // Na virada do mês isto grava, e o `/api/check` passa por aqui: ocupado → fica para a próxima leitura.
            let _bt = BusyTimeoutGuard::new(conn, MONTH_RESET_BUSY_WAIT_MS);
            let _ = db::ensure_monthly_token_reset_on_conn(conn, now);
        }
        let (emergency_tokens, leisure_locked_until): (i64, i64) = conn
            .query_row(
                "SELECT remaining_tokens, leisure_locked_until_utc FROM emergency_tokens WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap_or((2, 0));

        let is_weekend = dow == 0 || dow == 6;
        Self {
            now,
            day_start,
            day_end,
            today_date,
            day_of_week: dow,
            cur_h: h,
            cur_m: m,
            cur_s: s,
            is_weekend,
            penalty_until: pre.penalty_until,
            emergency_tokens,
            leisure_locked_start: pre.leisure_locked_start,
            leisure_locked_until,
            emergency_bonuses: pre.emergency_bonuses,
            pomodoro_status: pre.pomodoro_status,
            wl_groups: pre.wl_groups,
            reserve_caps: crate::sync::reserve::effective_reserve_caps(
                conn,
                &crate::sync::merge::local_device_id_from_conn(conn),
                day_start,
                day_end,
                now,
            ),
        }
    }
}

pub(crate) struct RuleEvalOutcome {
    pub(crate) daily_quota_seconds: i64,
    pub(crate) remaining_seconds: i64,
    pub(crate) is_active_day: bool,
    pub(crate) is_blocked_by_window: bool,
    pub(crate) is_whitelisted: bool,
    pub(crate) is_blocked: bool,
    pub(crate) reason: &'static str,
    pub(crate) seconds_until_unlock: Option<i64>,
}

pub(crate) fn resolve_effective_daily_quota(
    entity_id: &str,
    daily_quota_raw: i64,
    weekend_quota: Option<i64>,
    is_weekend: bool,
) -> i64 {
    let base_quota = if is_weekend && weekend_quota.unwrap_or(0) > 0 {
        weekend_quota.unwrap()
    } else {
        daily_quota_raw
    };
    let (daily_quota, _) = crate::holidays::apply_holiday_quota(entity_id, base_quota);
    daily_quota
}

/// Cota efetiva de hoje (fim de semana/feriado, sem bônus nem teto de reserva) de cada regra com
/// cota > 0, para recalcular os tetos da reserva de tempo (S3). Pega a trava do banco só para ler
/// as regras e a solta antes de consultar feriados (que pegam a trava de novo).
pub fn reserve_base_quotas(now: i64) -> std::collections::BTreeMap<String, i64> {
    let rows: Vec<(String, i64, Option<i64>, i64)> = {
        let Some(mutex) = db::try_get_conn() else {
            return Default::default();
        };
        let _ = crate::locked_tz::locked_tz();
        let conn = mutex.lock();
        let is_weekend = i64::from(crate::locked_tz::local_time_info_for_conn(&conn, now).is_weekend);
        let mut stmt = match conn.prepare(
            "SELECT entity_id, daily_quota_seconds, weekend_quota_seconds FROM rules
             WHERE COALESCE(is_blocked_completely, 0) = 0",
        ) {
            Ok(s) => s,
            Err(_) => return Default::default(),
        };
        let mapped = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, Option<i64>>(2)?, is_weekend))
        });
        let items: Vec<(String, i64, Option<i64>, i64)> = match mapped {
            Ok(it) => it.filter_map(Result::ok).collect(),
            Err(_) => return Default::default(),
        };
        items
            .into_iter()
            .filter(|(id, _, _, _)| crate::sync::merge::is_rule_active_on_local_device(&conn, id))
            .collect()
    };
    rows.into_iter()
        .map(|(id, daily, weekend, wk)| {
            let q = resolve_effective_daily_quota(&id, daily, weekend, wk == 1);
            (id, q)
        })
        .filter(|(_, q)| *q > 0)
        .collect()
}

/// Igual a [`resolve_effective_daily_quota_with_ctx`], mas para quem JÁ segura a trava do banco: os feriados são
/// lidos em `conn` (a versão sem `_on_conn` pega a trava de novo → deadlock, F-6 W 15/12).
fn resolve_effective_daily_quota_with_ctx_on_conn(
    conn: &rusqlite::Connection,
    entity_id: &str,
    daily_quota_raw: i64,
    weekend_quota: Option<i64>,
    ctx: &EvalEnvContext,
) -> i64 {
    let raw = if ctx.is_weekend && weekend_quota.unwrap_or(0) > 0 {
        weekend_quota.unwrap()
    } else {
        daily_quota_raw
    };
    let (base, _) = crate::holidays::apply_holiday_quota_on_conn(conn, entity_id, raw, &ctx.today_date);
    let base = crate::sync::reserve::apply_reserve_cap(base, ctx.reserve_caps.get(entity_id).copied());
    let bonus = ctx
        .emergency_bonuses
        .get(entity_id)
        .filter(|b| b.date == ctx.today_date && b.bonus_seconds > 0)
        .map_or(0, |b| b.bonus_seconds);
    base + bonus
}

fn resolve_effective_daily_quota_with_ctx(
    entity_id: &str,
    daily_quota_raw: i64,
    weekend_quota: Option<i64>,
    ctx: &EvalEnvContext,
) -> i64 {
    let base = resolve_effective_daily_quota(entity_id, daily_quota_raw, weekend_quota, ctx.is_weekend);
    // Reserva de tempo: sem sincronizar, este aparelho só gasta a própria parte da cota
    // compartilhada. O bônus do token de emergência usado AQUI continua valendo por cima.
    let base = crate::sync::reserve::apply_reserve_cap(base, ctx.reserve_caps.get(entity_id).copied());
    let bonus = ctx
        .emergency_bonuses
        .get(entity_id)
        .filter(|b| b.date == ctx.today_date && b.bonus_seconds > 0)
        .map_or(0, |b| b.bonus_seconds);
    base + bonus
}

/// Pure shared rule-blocking evaluation used by Linux (`tick_entity`, `get_all_site_rules_status`)
/// and Android (`evaluate_foreground`, `record_usage_interval`).
pub(crate) fn evaluate_rule_block_resolved(
    entity_id: &str,
    daily_quota: i64,
    forced_blocked: bool,
    schedule_json: Option<&str>,
    consumed_seconds: i64,
    item_whitelisted: bool,
    ctx: &EvalEnvContext,
) -> RuleEvalOutcome {
    let (is_active_day, is_blocked_by_window) =
        evaluate_schedule_window(schedule_json, ctx.cur_h, ctx.cur_m, ctx.day_of_week);
    let is_whitelisted =
        item_whitelisted || db::is_item_in_whitelist_groups(&ctx.wl_groups, entity_id);
    let remaining_seconds = if is_whitelisted {
        daily_quota
    } else {
        (daily_quota - consumed_seconds).max(0)
    };

    if is_whitelisted || !is_active_day {
        return RuleEvalOutcome {
            daily_quota_seconds: daily_quota,
            remaining_seconds,
            is_active_day,
            is_blocked_by_window,
            is_whitelisted,
            is_blocked: false,
            reason: "",
            seconds_until_unlock: None,
        };
    }

    let penalty = ctx.penalty_until > ctx.now;
    let is_leisure_locked =
        ctx.leisure_locked_until > ctx.now && ctx.now >= ctx.leisure_locked_start;
    let is_pomodoro_focus = ctx.pomodoro_status.phase == crate::pomodoro::Phase::Focus;
    let quota_exhausted = consumed_seconds >= daily_quota || remaining_seconds == 0;

    let (is_blocked, reason, seconds_until_unlock) = if forced_blocked {
        (true, "forced", None)
    } else if penalty {
        (true, "penalty", Some((ctx.penalty_until - ctx.now).max(1)))
    } else if is_blocked_by_window {
        (
            true,
            "window",
            seconds_until_schedule_unlock(
                schedule_json,
                ctx.cur_h,
                ctx.cur_m,
                ctx.cur_s,
                ctx.day_of_week,
            ),
        )
    } else if is_leisure_locked {
        (true, "leisure", Some((ctx.leisure_locked_until - ctx.now).max(1)))
    } else if is_pomodoro_focus {
        let rem = ctx.pomodoro_status.remaining_secs;
        (true, "pomodoro", if rem > 0 { Some(rem) } else { None })
    } else if quota_exhausted {
        (true, "quota", Some((ctx.day_end - ctx.now).max(1)))
    } else {
        (false, "", None)
    };

    RuleEvalOutcome {
        daily_quota_seconds: daily_quota,
        remaining_seconds,
        is_active_day,
        is_blocked_by_window,
        is_whitelisted,
        is_blocked,
        reason,
        seconds_until_unlock,
    }
}

const TICK_DEBUG_MAX_LINES: usize = 5000;

#[derive(Default, serde::Serialize)]
struct TickDebugFg {
    app: String,
    title: String,
    is_browser: bool,
    url: String,
    tab_title: String,
}

#[derive(Default, serde::Serialize)]
struct TickDebugEntityTrace {
    entity_id: String,
    should_count: bool,
    reason: Option<String>,
    max_ended: Option<i64>,
    usage_action: String,
    consumed: i64,
}

#[derive(serde::Serialize)]
struct TickDebugLine {
    sys: i64,
    trusted: i64,
    offset: i64,
    mode: &'static str,
    fg: TickDebugFg,
    matched_rules: Vec<String>,
    entity_id: Option<String>,
    should_count: Option<bool>,
    reason: Option<String>,
    max_ended: Option<i64>,
    usage_action: Option<String>,
    consumed: Option<i64>,
    entities: Vec<TickDebugEntityTrace>,
}

struct TickDebugState {
    in_auto: bool,
    mode: &'static str,
    sys: i64,
    trusted: i64,
    offset: i64,
    fg: TickDebugFg,
    matched_rules: Vec<String>,
    entities: Vec<TickDebugEntityTrace>,
    current_max_ended: Option<i64>,
    current_usage_action: Option<String>,
    current_consumed: Option<i64>,
}

thread_local! {
    static TICK_DEBUG_CTX: std::cell::RefCell<Option<TickDebugState>> = const { std::cell::RefCell::new(None) };
    static CLOSE_DEBUG_CTX: std::cell::RefCell<Vec<(String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[derive(serde::Serialize)]
struct TickDebugCloseLine<'a> {
    sys: i64,
    trusted: i64,
    action: &'a str,
    target: &'a str,
    reason: &'a str,
    caller: &'a str,
}

pub(crate) struct CloseDebugGuard {
    pushed: bool,
}

impl Drop for CloseDebugGuard {
    fn drop(&mut self) {
        if self.pushed {
            CLOSE_DEBUG_CTX.with(|cell| {
                let _ = cell.borrow_mut().pop();
            });
        }
    }
}

pub(crate) fn enter_close_debug(reason: &str, caller: &str) -> CloseDebugGuard {
    if tick_debug_log_path().is_none() {
        return CloseDebugGuard { pushed: false };
    }
    CLOSE_DEBUG_CTX.with(|cell| {
        cell.borrow_mut()
            .push((reason.to_string(), caller.to_string()));
    });
    CloseDebugGuard { pushed: true }
}

pub(crate) fn has_close_debug_ctx() -> bool {
    CLOSE_DEBUG_CTX.with(|cell| !cell.borrow().is_empty())
}

pub(crate) fn current_close_debug_context(
    fallback_reason: &str,
    fallback_caller: &str,
) -> (String, String) {
    CLOSE_DEBUG_CTX.with(|cell| {
        cell.borrow()
            .last()
            .cloned()
            .unwrap_or_else(|| (fallback_reason.to_string(), fallback_caller.to_string()))
    })
}

pub(crate) fn tick_debug_record_close_action(
    action: &str,
    target: &str,
    reason: &str,
    caller: &str,
) {
    let Some(path) = tick_debug_log_path() else {
        return;
    };
    let line = TickDebugCloseLine {
        sys: crate::trusted_time::system_now_secs(),
        trusted: crate::trusted_time::now_secs(),
        action,
        target,
        reason,
        caller,
    };
    if let Ok(json) = serde_json::to_string(&line) {
        append_tick_debug_line(&path, &json);
    }
}

pub(crate) fn tick_debug_record_close_with_ctx(
    action: &str,
    target: &str,
    fallback_reason: &str,
    fallback_caller: &str,
) {
    if tick_debug_log_path().is_none() {
        return;
    }
    let (reason, caller) = current_close_debug_context(fallback_reason, fallback_caller);
    tick_debug_record_close_action(action, target, &reason, &caller);
}

pub(crate) fn tick_debug_record_close_if_unguarded(
    action: &str,
    target: &str,
    fallback_reason: &str,
    fallback_caller: &str,
) {
    if !has_close_debug_ctx() {
        tick_debug_record_close_action(action, target, fallback_reason, fallback_caller);
    }
}

pub(crate) fn close_window_by_address_logged(
    aw: &dyn crate::platform::ActiveWindow,
    address: &str,
    reason: &str,
    caller: &str,
) -> Result<(), String> {
    let _guard = enter_close_debug(reason, caller);
    tick_debug_record_close_action("close_window_by_address", address, reason, caller);
    aw.close_window_by_address(address)
}

pub(crate) fn close_active_tab_by_address_logged(
    aw: &dyn crate::platform::ActiveWindow,
    address: &str,
    reason: &str,
    caller: &str,
) -> Result<bool, String> {
    let _guard = enter_close_debug(reason, caller);
    tick_debug_record_close_action("close_active_tab_by_address", address, reason, caller);
    aw.close_active_tab_by_address(address)
}

pub(crate) fn close_window_by_pid_logged(
    aw: &dyn crate::platform::ActiveWindow,
    pid: u32,
    reason: &str,
    caller: &str,
) -> Result<(), String> {
    let _guard = enter_close_debug(reason, caller);
    let pid_str = pid.to_string();
    tick_debug_record_close_action("close_window_by_pid", &pid_str, reason, caller);
    aw.close_window_by_pid(pid)
}

pub(crate) fn close_window_by_class_pattern_logged(
    aw: &dyn crate::platform::ActiveWindow,
    class_pattern: &str,
    reason: &str,
    caller: &str,
) -> Result<(), String> {
    let _guard = enter_close_debug(reason, caller);
    tick_debug_record_close_action("close_window_by_class_pattern", class_pattern, reason, caller);
    aw.close_window_by_class_pattern(class_pattern)
}

pub(crate) fn close_window_by_title_logged(
    aw: &dyn crate::platform::ActiveWindow,
    title: &str,
    reason: &str,
    caller: &str,
) -> Result<(), String> {
    let _guard = enter_close_debug(reason, caller);
    tick_debug_record_close_action("close_window_by_title", title, reason, caller);
    aw.close_window_by_title(title)
}

pub(crate) fn terminate_pid_logged(
    pi: &dyn crate::platform::ProcessInfo,
    pid: u32,
    reason: &str,
    caller: &str,
) -> Result<(), String> {
    let _guard = enter_close_debug(reason, caller);
    let pid_str = pid.to_string();
    tick_debug_record_close_action("terminate_pid", &pid_str, reason, caller);
    pi.terminate_pid(pid)
}

pub(crate) fn terminate_by_pattern_logged(
    pi: &dyn crate::platform::ProcessInfo,
    pattern: &str,
    reason: &str,
    caller: &str,
) -> Result<(), String> {
    let _guard = enter_close_debug(reason, caller);
    tick_debug_record_close_action("terminate_by_pattern", pattern, reason, caller);
    pi.terminate_by_pattern(pattern)
}

fn tick_debug_log_path() -> Option<std::path::PathBuf> {
    if !cfg!(any(target_os = "linux", target_os = "windows")) {
        return None;
    }
    let dir = crate::profile::data_dir();
    if dir.join("tick_debug.on").exists() {
        Some(dir.join("tick_debug.log"))
    } else {
        None
    }
}

fn append_tick_debug_line(path: &std::path::Path, line: &str) {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{line}");
    }
    if let Ok(content) = std::fs::read_to_string(path) {
        let lines: Vec<&str> = content.lines().collect();
        if lines.len() > TICK_DEBUG_MAX_LINES {
            let trimmed = lines[lines.len() - TICK_DEBUG_MAX_LINES..].join("\n") + "\n";
            let _ = std::fs::write(path, trimmed);
        }
    }
}

struct TickDebugGuard {
    active: bool,
}

impl TickDebugGuard {
    fn enter_auto(
        active_details: &crate::detector::ActiveWindowDetails,
        browser_url_lower: &str,
        browser_title_lower: &str,
    ) -> Self {
        if tick_debug_log_path().is_none() {
            return Self { active: false };
        }
        let state = TickDebugState {
            in_auto: true,
            mode: "auto",
            sys: crate::trusted_time::system_now_secs(),
            trusted: crate::trusted_time::now_secs(),
            offset: crate::trusted_time::offset_secs(),
            fg: TickDebugFg {
                app: active_details.class.clone(),
                title: active_details.title.clone(),
                is_browser: active_details.is_browser,
                url: browser_url_lower.to_string(),
                tab_title: browser_title_lower.to_string(),
            },
            matched_rules: Vec::new(),
            entities: Vec::new(),
            current_max_ended: None,
            current_usage_action: None,
            current_consumed: None,
        };
        TICK_DEBUG_CTX.with(|cell| {
            *cell.borrow_mut() = Some(state);
        });
        Self { active: true }
    }

    fn enter_entity() -> Self {
        let already_in_auto = TICK_DEBUG_CTX.with(|cell| cell.borrow().is_some());
        if already_in_auto || tick_debug_log_path().is_none() {
            return Self { active: false };
        }
        let state = TickDebugState {
            in_auto: false,
            mode: "entity",
            sys: crate::trusted_time::system_now_secs(),
            trusted: crate::trusted_time::now_secs(),
            offset: crate::trusted_time::offset_secs(),
            fg: TickDebugFg::default(),
            matched_rules: Vec::new(),
            entities: Vec::new(),
            current_max_ended: None,
            current_usage_action: None,
            current_consumed: None,
        };
        TICK_DEBUG_CTX.with(|cell| {
            *cell.borrow_mut() = Some(state);
        });
        Self { active: true }
    }
}

impl Drop for TickDebugGuard {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        let Some(state) = TICK_DEBUG_CTX.with(|cell| cell.borrow_mut().take()) else {
            return;
        };
        let Some(path) = tick_debug_log_path() else {
            return;
        };
        let primary = state.entities.first();
        let line = TickDebugLine {
            sys: state.sys,
            trusted: state.trusted,
            offset: state.offset,
            mode: state.mode,
            fg: state.fg,
            matched_rules: state.matched_rules,
            entity_id: primary.map(|e| e.entity_id.clone()),
            should_count: Some(primary.map(|e| e.should_count).unwrap_or(false)),
            reason: primary
                .map(|e| e.reason.clone())
                .unwrap_or_else(|| Some("no_rules".to_string())),
            max_ended: primary.and_then(|e| e.max_ended),
            usage_action: Some(
                primary
                    .map(|e| e.usage_action.clone())
                    .unwrap_or_else(|| "skipped:no_rules".to_string()),
            ),
            consumed: Some(primary.map(|e| e.consumed).unwrap_or(0)),
            entities: state.entities,
        };
        if let Ok(json) = serde_json::to_string(&line) {
            append_tick_debug_line(&path, &json);
        }
    }
}

fn tick_debug_record_usage(max_ended: Option<i64>, usage_action: &str, consumed: i64) {
    TICK_DEBUG_CTX.with(|cell| {
        if let Some(state) = cell.borrow_mut().as_mut() {
            state.current_max_ended = max_ended;
            state.current_usage_action = Some(usage_action.to_string());
            state.current_consumed = Some(consumed);
        }
    });
}

pub fn tick_entity(entity_id: &str) -> Option<TickState> {
    let active_details = ActivityDetector::get_active_window_details();
    let (browser_url_lower, browser_title_lower) =
        ActivityDetector::get_active_browser_context(&active_details);
    let all_windows_info = ActivityDetector::get_all_windows_info();
    // VISIBLE-COUNT: navegadores visíveis sem foco só gastam cota (o bloqueio ativo fica no foco).
    let visible_ctxs = ActivityDetector::visible_unfocused_browser_ctxs(&active_details);
    tick_entity_with(
        entity_id,
        crate::trusted_time::now_secs(),
        &active_details,
        &browser_url_lower,
        &browser_title_lower,
        &all_windows_info,
        &visible_ctxs,
        &|pats| ActivityDetector::is_media_playing_for_patterns(pats),
        &|pat| ActivityDetector::is_media_playing_in_background(pat),
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn tick_entity_with(
    entity_id: &str,
    now: i64,
    active_details: &crate::detector::ActiveWindowDetails,
    browser_url_lower: &str,
    browser_title_lower: &str,
    all_windows_info: &[crate::detector::WindowInfo],
    visible_ctxs: &[VisibleBrowserCtx],
    media_for_patterns: &dyn Fn(&[String]) -> (bool, Option<String>),
    media_in_bg: &dyn Fn(&str) -> (bool, Option<String>),
) -> Option<TickState> {
    let _tick_debug_guard = TickDebugGuard::enter_entity();
    let has_db = db::try_get_conn().is_some();

    let (
        display_name,
        daily_quota,
        forced_blocked,
        ratchet_locked_until,
        target_type,
        pattern,
        weekend_quota,
        schedule_json,
        breath_seconds,
        ctx,
    ) = if has_db {
        let _ = crate::locked_tz::check_and_handle_system_tz_change(now);
        let pre = EvalEnvPre::load(now);
        let (
            name,
            daily_raw,
            blocked,
            ratchet,
            ttype,
            pat,
            w_quota,
            sched,
            breath_secs,
            ctx,
        ) = {
            let conn = db::get_conn().lock();

            let breath_expr = breath_col_expr(&conn, false);
            let sql = format!(
                "SELECT display_name, daily_quota_seconds, is_blocked_completely, ratchet_locked_until_utc, COALESCE(target_type, 'APP'), COALESCE(pattern, ''), weekend_quota_seconds, schedule_json, {breath_expr} FROM rules WHERE entity_id = ?1"
            );
            let mut stmt = conn.prepare(&sql).ok()?;

            let (name, daily_raw, blocked, ratchet, ttype, pat, w_quota, sched, breath_secs) = stmt
                .query_row([entity_id], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i32>(2)?,
                        row.get::<_, Option<i64>>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, Option<i64>>(6)?,
                        row.get::<_, Option<String>>(7)?,
                        row.get::<_, i64>(8)?,
                    ))
                })
                .ok()?;

            if !crate::sync::merge::is_rule_active_on_local_device(&conn, entity_id) {
                return None;
            }
            let ctx = EvalEnvContext::from_conn(&conn, now, pre);
            (name, daily_raw, blocked == 1, ratchet, ttype, pat, w_quota, sched, breath_secs, ctx)
        };
        // Holiday > weekend > weekday (outside the DB lock: reads app_config).
        let daily_quota =
            resolve_effective_daily_quota_with_ctx(entity_id, daily_raw, w_quota, &ctx);
        (
            name,
            daily_quota,
            blocked,
            ratchet,
            ttype,
            pat,
            w_quota,
            sched,
            breath_secs,
            ctx,
        )
    } else {
        let snap = crate::rules_snapshot::loaded_rules_snapshot()?;
        let rule = snap.rules.iter().find(|r| r.entity_id == entity_id)?.clone();
        let ctx = crate::rules_snapshot::build_eval_context(&snap, now);
        let daily_quota = crate::rules_snapshot::degraded_effective_quota(&snap, &rule, now);
        (
            rule.display_name,
            daily_quota,
            rule.is_blocked_completely,
            rule.ratchet_locked_until_utc,
            rule.target_type,
            rule.pattern,
            rule.weekend_quota_seconds,
            rule.schedule_json,
            rule.breath_seconds,
            ctx,
        )
    };

    let (is_active_day, _) =
        evaluate_schedule_window(schedule_json.as_deref(), ctx.cur_h, ctx.cur_m, ctx.day_of_week);

    // 2. Detecção com base no Tipo de Alvo (APP, SITE, KEYWORD, GROUP)
    let win_lower = active_details.title.to_lowercase();

    let mut is_active = false;
    let mut is_bg_media = false;
    // Where the activity came from: foreground (focused/open window, focused browser tab)
    // vs media. `matched_items` are the app/site identifiers that made the rule active,
    // used for per-item whitelisting.
    let mut via_foreground = false;
    let mut matched_items: Vec<String> = Vec::new();
    let mut matched_site: Option<String> = None;
    let mut matched_target_name: Option<String> = None;
    let mut activity_label = "Nenhuma atividade detectada".to_string();

    if is_active_day {
        match target_type.as_str() {
            "GROUP" => {
                // Sessão / Grupo Unificado (Apps e Sites/Palavras combinados)
                let (apps, sites) = parse_group_pattern_with_keywords(&pattern);
                for app in &apps {
                    if let Some(label) =
                        evaluate_app_target_activity(app, active_details, &win_lower, all_windows_info)
                    {
                        is_active = true;
                        via_foreground = true;
                        matched_items.push(app.name.clone());
                        matched_items.push(app.exec.clone());
                        matched_target_name = Some(if app.name.trim().is_empty() {
                            app.exec.clone()
                        } else {
                            app.name.clone()
                        });
                        activity_label = label;
                        break;
                    }
                }
                if !is_active {
                    let app_names: Vec<String> = apps.iter().map(|a| a.name.clone()).collect();
                    let (has_app_media, app_media_title) = media_for_patterns(&app_names);
                    if has_app_media {
                        is_active = true;
                        is_bg_media = true;
                        let t = app_media_title.clone().unwrap_or_default().to_lowercase();
                        if let Some(a) = apps.iter().find(|a| !a.name.is_empty() && t.contains(&a.name.to_lowercase())) {
                            matched_items.push(a.name.clone());
                            matched_items.push(a.exec.clone());
                            matched_target_name = Some(a.name.clone());
                        } else {
                            matched_target_name = app_media_title
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string)
                                .or_else(|| Some(display_name.clone()));
                        }
                        activity_label = format!("Sessão '{}' em reprodução: {}", display_name, app_media_title.unwrap_or_default());
                    }
                }
                if !is_active {
                    for d in &sites {
                        if matches_site_or_keyword(d, &win_lower, browser_url_lower, browser_title_lower) {
                            is_active = true;
                            via_foreground = true;
                            matched_items.push(d.clone());
                            matched_site = Some(d.clone());
                            matched_target_name = Some(d.clone());
                            activity_label = format!("Sessão '{}' ativa via web/palavra '{}'", display_name, d);
                            break;
                        }
                    }
                }
                if !is_active {
                    if let Some(d) = first_item_in_visible_ctxs(&sites, visible_ctxs) {
                        is_active = true;
                        matched_items.push(d.clone());
                        matched_target_name = Some(d.clone());
                        activity_label = format!("Sessão '{}' visível na tela via '{}'", display_name, d);
                    }
                }
                if !is_active && !sites.is_empty() {
                    let (has_media, media_title) = media_for_patterns(&sites);
                    if has_media {
                        is_active = true;
                        is_bg_media = true;
                        let matched_media = media_matched_pattern(media_title.as_deref(), &sites);
                        matched_target_name = matched_media
                            .first()
                            .cloned()
                            .or_else(|| {
                                media_title
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_string)
                            });
                        matched_items.extend(matched_media);
                        activity_label = format!("Sessão '{}' em reprodução: {}", display_name, media_title.unwrap_or_default());
                    }
                }
            }
            "SITE_GROUP" | "KEYWORD" | "SITE" => {
                let raw_items: Vec<String> = if pattern.is_empty() {
                    vec![entity_id.to_string()]
                } else if pattern.trim().starts_with('{') {
                    parse_group_pattern(&pattern).1
                } else {
                    pattern
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect()
                };
                let items = crate::self_guard::without_chronos(raw_items);
                for item in &items {
                    if matches_site_or_keyword(item, &win_lower, browser_url_lower, browser_title_lower) {
                        is_active = true;
                        via_foreground = true;
                        matched_items.push(item.clone());
                        matched_site = Some(item.clone());
                        matched_target_name = Some(item.clone());
                        activity_label = format!("'{}' ativo via '{}'", display_name, item);
                        break;
                    }
                }
                if !is_active {
                    if let Some(item) = first_item_in_visible_ctxs(&items, visible_ctxs) {
                        is_active = true;
                        matched_items.push(item.clone());
                        matched_target_name = Some(item.clone());
                        activity_label = format!("'{}' visível na tela via '{}'", display_name, item);
                    }
                }
                if !is_active && !items.is_empty() {
                    let (has_media, media_title) = media_for_patterns(&items);
                    if has_media {
                        is_active = true;
                        is_bg_media = true;
                        let matched_media = media_matched_pattern(media_title.as_deref(), &items);
                        matched_target_name = matched_media
                            .first()
                            .cloned()
                            .or_else(|| {
                                media_title
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_string)
                            });
                        matched_items.extend(matched_media);
                        activity_label = format!("'{}' em reprodução: {}", display_name, media_title.unwrap_or_default());
                    }
                }
            }
            _ => {
                // Modo "APP": janela em foco, janela aberta ou processo em segundo plano
                let proc_target = if pattern.is_empty() { entity_id } else { &pattern };
                if !crate::self_guard::is_chronos_target(proc_target) {
                    let app = AppTarget {
                        name: display_name.clone(),
                        exec: proc_target.to_string(),
                    };
                    if let Some(label) =
                        evaluate_app_target_activity(&app, active_details, &win_lower, all_windows_info)
                    {
                        is_active = true;
                        via_foreground = true;
                        matched_items.push(display_name.clone());
                        matched_items.push(proc_target.to_string());
                        matched_target_name = Some(display_name.clone());
                        activity_label = label;
                    } else {
                        let (has_media, media_title) =
                            media_in_bg(proc_target);
                        if has_media {
                            is_active = true;
                            is_bg_media = true;
                            matched_items.push(display_name.clone());
                            matched_items.push(proc_target.to_string());
                            matched_target_name = Some(display_name.clone());
                            activity_label = format!(
                                "Tocando em 2º plano: {}",
                                media_title.unwrap_or_default()
                            );
                        }
                    }
                }
            }
        }
    } else {
        activity_label = "Regra inativa no dia de hoje".to_string();
    }

    // Whitelist applies to the item that is actually in use (or the whole rule when the
    // rule itself is whitelisted): whitelisted activity is neither counted nor blocked,
    // while the rule's other items keep counting.
    let item_whitelisted = matched_items
        .iter()
        .any(|m| !m.trim().is_empty() && db::is_item_in_whitelist_groups(&ctx.wl_groups, m));
    let is_whitelisted =
        item_whitelisted || db::is_item_in_whitelist_groups(&ctx.wl_groups, entity_id);

    // YouTube content-type whitelist: watching an exempt type (under its daily cap)
    // keeps the entity "active" but does not consume its quota.
    let yt_exempt_type = if is_active && !is_whitelisted {
        let yt_related = crate::youtube::rule_is_youtube_related(entity_id, &display_name, &pattern);
        crate::youtube::current_exemption(
            yt_related,
            active_details.is_browser,
            via_foreground && active_details.is_browser,
        )
    } else {
        None
    };
    if let Some(t) = &yt_exempt_type {
        crate::youtube::record_exempt_second(t);
        activity_label = format!("{} • Isento: {}", activity_label, crate::youtube::type_label(t));
    }

    // 3. Atualização de consumo (SQLite quando disponível, ou contador em memória no modo degradado)
    let mut needs_breath_prompt = false;
    let dbg_should_count;
    let mut dbg_reason: Option<String> = None;
    let (consumed_seconds, should_notify_sync) = if has_db {
        let conn = db::get_conn().lock();
        let initial_consumed = consumed_for_rule_on_conn(&conn, entity_id, ctx.day_start, ctx.day_end);

        let before = evaluate_rule_block_resolved(
            entity_id,
            daily_quota,
            forced_blocked,
            schedule_json.as_deref(),
            initial_consumed,
            item_whitelisted,
            &ctx,
        );
        drop(conn);
        if is_active
            && via_foreground
            && !active_details.is_browser
            && !before.is_blocked
            && !is_whitelisted
            && yt_exempt_type.is_none()
            && breath_seconds > 0
            && !crate::attempts::has_active_breath_grace_at(entity_id, now)
        {
            needs_breath_prompt = true;
        }
        let conn = db::get_conn().lock();
        let should_count = is_active && !before.is_blocked && yt_exempt_type.is_none() && !needs_breath_prompt;
        dbg_should_count = should_count;
        if !should_count {
            dbg_reason = Some(if !is_active_day {
                "outside_schedule_day".to_string()
            } else if !is_active {
                "no_activity".to_string()
            } else if is_whitelisted {
                "whitelist".to_string()
            } else if before.is_blocked {
                format!("blocked:{}", before.reason)
            } else if yt_exempt_type.is_some() {
                "yt_exempt".to_string()
            } else if needs_breath_prompt {
                "breath_prompt".to_string()
            } else {
                "unknown".to_string()
            });
        }
        let updated = update_usage_for_tick(&conn, entity_id, now, should_count)?;
        let recorded_new = should_count && updated > initial_consumed;
        (updated, should_notify_usage_sync(now, recorded_new))
    } else {
        let initial_consumed = crate::rules_snapshot::read_degraded_consumed(entity_id, now);
        let before = evaluate_rule_block_resolved(
            entity_id,
            daily_quota,
            forced_blocked,
            schedule_json.as_deref(),
            initial_consumed,
            item_whitelisted,
            &ctx,
        );
        let should_count = is_active && !before.is_blocked && yt_exempt_type.is_none();
        dbg_should_count = should_count;
        if !should_count {
            dbg_reason = Some(if !is_active_day {
                "outside_schedule_day".to_string()
            } else if !is_active {
                "no_activity".to_string()
            } else if is_whitelisted {
                "whitelist".to_string()
            } else if before.is_blocked {
                format!("blocked:{}", before.reason)
            } else if yt_exempt_type.is_some() {
                "yt_exempt".to_string()
            } else {
                "unknown".to_string()
            });
        }
        let updated = if should_count {
            let last_nc = LAST_NONCOUNTED.lock().get(entity_id).copied();
            let u = crate::rules_snapshot::record_degraded_tick_usage(entity_id, now, last_nc);
            tick_debug_record_usage(None, "degraded:recorded", u);
            u
        } else {
            LAST_NONCOUNTED.lock().insert(entity_id.to_string(), now);
            tick_debug_record_usage(None, "degraded:skipped", initial_consumed);
            initial_consumed
        };
        (updated, false)
    };
    TICK_DEBUG_CTX.with(|cell| {
        if let Some(state) = cell.borrow_mut().as_mut() {
            if !state.in_auto {
                state.fg = TickDebugFg {
                    app: active_details.class.clone(),
                    title: active_details.title.clone(),
                    is_browser: active_details.is_browser,
                    url: browser_url_lower.to_string(),
                    tab_title: browser_title_lower.to_string(),
                };
                if is_active {
                    state.matched_rules.push(entity_id.to_string());
                }
            }
            let max_ended = state.current_max_ended.take();
            let usage_action = state
                .current_usage_action
                .take()
                .unwrap_or_else(|| "unknown".to_string());
            let consumed = state.current_consumed.take().unwrap_or(consumed_seconds);
            state.entities.push(TickDebugEntityTrace {
                entity_id: entity_id.to_string(),
                should_count: dbg_should_count,
                reason: dbg_reason,
                max_ended,
                usage_action,
                consumed,
            });
        }
    });
    if should_notify_sync {
        crate::sync::service::notify_local_change();
    }

    if needs_breath_prompt {
        let addr = all_windows_info
            .iter()
            .find(|w| active_details.pid > 0 && w.pid == active_details.pid)
            .map(|w| w.address.as_str())
            .unwrap_or("");
        crate::screen_guard::publish_breath_alert(
            entity_id,
            &display_name,
            breath_seconds,
            addr,
        );
    }

    let outcome = evaluate_rule_block_resolved(
        entity_id,
        daily_quota,
        forced_blocked,
        schedule_json.as_deref(),
        consumed_seconds,
        item_whitelisted,
        &ctx,
    );

    if outcome.is_blocked_by_window && outcome.is_blocked {
        activity_label = format!("{} • Bloqueado por Janela de Horário", activity_label);
    }

    // 4. Ações ativas de bloqueio quando esgotado ou dentro da janela bloqueada
    if outcome.is_blocked && is_active && !outcome.is_whitelisted && yt_exempt_type.is_none() {
        let block_reason = outcome.reason;
        let windows = ActivityDetector::get_all_windows_info();
        if is_bg_media || target_type == "GROUP" || target_type == "SITE_GROUP" || target_type == "SITE" || target_type == "KEYWORD" {
            ActivityDetector::pause_background_media(entity_id);
        }
        if target_type == "GROUP" {
            let (apps, _) = parse_group_pattern_rich(&pattern);
            for app in apps {
                enforce_app_target_block(entity_id, &app, &ctx.wl_groups, block_reason, &windows);
            }
        } else if target_type == "APP" && entity_id != "youtube" {
            let proc_target = if pattern.is_empty() { entity_id } else { &pattern };
            let app = AppTarget {
                name: display_name.clone(),
                exec: proc_target.to_string(),
            };
            enforce_app_target_block(entity_id, &app, &ctx.wl_groups, block_reason, &windows);
        }

        // BLOCK-PAGE: a aba já está na página do Chronos (o histórico/sessão do navegador ainda
        // aponta para o site): não agir de novo — reescrever a barra recarregaria a página.
        let on_block_page = active_details.is_browser && is_chronos_block_page_title(&active_details.title);
        if on_block_page {
            note_block_page_seen(std::time::Instant::now());
        }
        if via_foreground && active_details.is_browser && !on_block_page {
            if let Some(site_item) = matched_site.as_deref() {
                if !extension_connected_for_window(&active_details)
                    && !extension_is_handling_site_now(site_item)
                    && !db::is_item_in_whitelist_groups(&ctx.wl_groups, site_item)
                {
                    let focused_addr = crate::platform::current()
                        .active_window()
                        .focused_window()
                        .ok()
                        .flatten()
                        .filter(|w| {
                            !w.address.trim().is_empty()
                                && (active_details.pid == 0 || w.pid == active_details.pid)
                        })
                        .map(|w| w.address);
                    let fallback_addr = windows
                        .iter()
                        .find(|w| active_details.pid > 0 && w.pid == active_details.pid && w.is_browser())
                        .map(|w| w.address.as_str());
                    let browser_addr = focused_addr.as_deref().or(fallback_addr);
                    let _close_dbg = enter_close_debug(block_reason, "engine::tick_entity");
                    let nav_result = enforce_site_target_block_with(
                        entity_id,
                        site_item,
                        block_reason,
                        browser_addr,
                        &|addr, url| {
                            crate::platform::current()
                                .active_window()
                                .navigate_active_tab_by_address(addr, url)
                                .unwrap_or(false)
                        },
                        &|addr| {
                            close_active_tab_by_address_logged(
                                crate::platform::current().active_window(),
                                addr,
                                block_reason,
                                "engine::tick_entity",
                            )
                            .unwrap_or(false)
                        },
                        &|addr| {
                            let _ = crate::platform::current()
                                .active_window()
                                .minimize_window_by_address(addr);
                        },
                        &|site, reason, rule_id| {
                            crate::screen_guard::publish_site_block(site, reason, rule_id);
                        },
                    );
                    let ext_reports = crate::local_api::extension_reports();
                    let (ext_connected, ext_source) =
                        extension_connection_detail(&active_details, &ext_reports);
                    let adult_enabled = crate::adult::settings().enabled;
                    let check_hit = crate::adult::check(&browser_url_lower, &browser_title_lower);
                    let path_kind = format!("rules:{entity_id}:{site_item}");
                    let payload = format_adult_native_log_payload(
                        &path_kind,
                        &active_details.title,
                        &browser_url_lower,
                        adult_enabled,
                        ext_connected,
                        &ext_source,
                        on_block_page,
                        check_hit.as_ref(),
                        true,
                        browser_addr,
                        nav_result,
                    );
                    record_adult_native_diag_log("rules", &payload);
                }
            }
        }
    }

    Some(TickState {
        entity_id: entity_id.to_string(),
        display_name,
        remaining_seconds: outcome.remaining_seconds,
        daily_quota_seconds: outcome.daily_quota_seconds,
        consumed_seconds,
        is_active_now: is_active,
        is_background_playback: is_bg_media,
        is_blocked: yt_exempt_type.is_none() && outcome.is_blocked,
        detected_activity_label: activity_label,
        detected_target_name: matched_target_name,
        ratchet_locked_until_utc: ratchet_locked_until,
        emergency_tokens_remaining: ctx.emergency_tokens,
        leisure_locked_until_utc: ctx.leisure_locked_until,
        target_type,
        is_weekend: ctx.is_weekend,
        weekend_quota_seconds: weekend_quota,
        active_sessions_json: "[]".to_string(),
    })
}

#[derive(Clone)]
pub struct QuotaUpdateResult {
    pub success: bool,
    pub message: String,
}

pub fn update_quota_ratchet(entity_id: &str, new_quota_seconds: i64) -> QuotaUpdateResult {
    let now = crate::trusted_time::now_secs();

    let (current_quota, locked_until, is_blocked) = {
        let conn = db::get_conn().lock();
        let row: Option<(i64, Option<i64>, i32)> = conn
            .query_row(
                "SELECT daily_quota_seconds, ratchet_locked_until_utc, is_blocked_completely FROM rules WHERE entity_id = ?1",
                [entity_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .ok();

        match row {
            Some(data) => data,
            None => {
                return QuotaUpdateResult {
                    success: false,
                    message: "Regra não encontrada.".to_string(),
                }
            }
        }
    };

    let is_locked = locked_until.unwrap_or(0) > now;
    let effective_current = if is_blocked == 1 { 0 } else { current_quota };
    let is_increasing = new_quota_seconds > effective_current
        && !(is_blocked == 1 && new_quota_seconds == current_quota);

    if get_anti_cheat_state().is_active && is_increasing {
        return QuotaUpdateResult {
            success: false,
            message: "Modo Anti-Burla está ativo! Aumentos de cota são estritamente proibidos até a desativação do Anti-Burla.".to_string(),
        };
    }

    if is_locked && is_increasing {
        let remaining_lock_hours = ((locked_until.unwrap_or(0) - now) / 3600).max(1);
        return QuotaUpdateResult {
            success: false,
            message: format!(
                "Catraca ativa! Proibido aumentar a cota pelas próximas {}h. Você só pode reduzir.",
                remaining_lock_hours
            ),
        };
    }

    let conn = db::get_conn().lock();
    let _ = conn.execute(
        "UPDATE rules SET daily_quota_seconds = ?1, updated_at_utc = ?2 WHERE entity_id = ?3",
        (new_quota_seconds, now, entity_id),
    );
    if new_quota_seconds != current_quota {
        let _ = crate::sync::reserve::recalculate_reserve_caps_on_conn(&conn, Some(entity_id), now);
    }
    drop(conn);
    db::bump_state_revision();

    QuotaUpdateResult {
        success: true,
        message: format!("Cota atualizada para {} segundos.", new_quota_seconds),
    }
}

pub fn activate_ratchet_lock(entity_id: &str, duration_hours: i64) -> bool {
    let conn = db::get_conn().lock();
    let now = crate::trusted_time::now_secs();

    let unlock_at = now + (duration_hours * 3600);

    let ok = conn.execute(
        "UPDATE rules SET ratchet_locked_until_utc = MAX(COALESCE(ratchet_locked_until_utc, 0), ?1) WHERE entity_id = ?2",
        (unlock_at, entity_id),
    )
    .is_ok();
    drop(conn);
    if ok {
        db::bump_state_revision();
    }
    ok
}

pub fn use_emergency_token(entity_id: &str) -> QuotaUpdateResult {
    if db::try_get_conn().is_none() {
        return QuotaUpdateResult {
            success: false,
            message: "Tokens de emergência indisponíveis no modo degradado (banco de dados danificado).".to_string(),
        };
    }
    let _ = crate::locked_tz::locked_tz();
    // Banco ocupado: espera SEM segurar a conexão (o `/api/check` precisa dela); só há sucesso com commit.
    let deadline = std::time::Instant::now() + crate::attempts::USER_WRITE_WAIT;
    let result = loop {
        {
            let conn = db::get_conn().lock();
            let _bt = BusyTimeoutGuard::new(&conn, 0);
            let begun =
                rusqlite::Transaction::new_unchecked(&conn, rusqlite::TransactionBehavior::Immediate);
            match begun {
                Ok(tx) => break use_emergency_token_on_tx(tx, entity_id, crate::trusted_time::now_secs()),
                Err(e) if !is_sqlite_busy(&e) => {
                    return QuotaUpdateResult {
                        success: false,
                        message: format!("Erro ao iniciar transação de token: {e}"),
                    };
                }
                Err(_) => {}
            }
        }
        if std::time::Instant::now() >= deadline {
            return QuotaUpdateResult {
                success: false,
                message: crate::attempts::DB_BUSY_MESSAGE.to_string(),
            };
        }
        std::thread::sleep(crate::attempts::BUSY_RETRY_SLEEP);
    };
    if result.success {
        db::bump_state_revision();
    }
    result
}

fn use_emergency_token_on_tx(tx: rusqlite::Transaction<'_>, entity_id: &str, now: i64) -> QuotaUpdateResult {
    let rule: Option<(i64, i32, Option<i64>)> = tx
        .query_row(
            "SELECT daily_quota_seconds, is_blocked_completely, weekend_quota_seconds FROM rules WHERE entity_id = ?1",
            [entity_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok();
    let Some((daily_raw, is_blocked, weekend_quota)) = rule else {
        return QuotaUpdateResult {
            success: false,
            message: "Regra não encontrada.".to_string(),
        };
    };

    if crate::sync::merge::is_rule_guardian_managed(&tx, entity_id) {
        return QuotaUpdateResult {
            success: false,
            message: "Regras do responsável não aceitam token de emergência.".to_string(),
        };
    }

    if is_blocked == 1 {
        return QuotaUpdateResult {
            success: false,
            message: "Esta regra está em bloqueio total e não pode usar token de emergência.".to_string(),
        };
    }

    let _ = db::ensure_monthly_token_reset_on_conn(&tx, now);
    let (tokens, leisure_locked_until): (i64, i64) = tx
        .query_row(
            "SELECT remaining_tokens, leisure_locked_until_utc FROM emergency_tokens WHERE id = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap_or((0, 0));

    if tokens <= 0 {
        return QuotaUpdateResult {
            success: false,
            message: "Você não possui mais Tokens de Emergência neste mês!".to_string(),
        };
    }

    let leisure_locked_start = db::get_config_on_conn(&tx, EMERGENCY_LOCK_START_KEY)
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(0);

    if leisure_locked_until > now && now >= leisure_locked_start {
        return QuotaUpdateResult {
            success: false,
            message: "Trava de lazer obrigatória ativa! Aguarde o término da penalidade.".to_string(),
        };
    }

    if leisure_locked_until > now && now < leisure_locked_start {
        return QuotaUpdateResult {
            success: false,
            message: "Já existe uma hora extra de emergência ativa.".to_string(),
        };
    }

    let lt = crate::locked_tz::local_time_info_for_conn(&tx, now);
    let (day_start, day_end, today_date, dow) = (lt.day_start, lt.day_end, lt.today_date, lt.dow);
    let consumed_today = consumed_for_rule_on_conn(&tx, entity_id, day_start, day_end);

    let is_weekend = dow == 0 || dow == 6;
    let raw_base = if is_weekend && weekend_quota.unwrap_or(0) > 0 {
        weekend_quota.unwrap()
    } else {
        daily_raw
    };
    let (base_quota, _) =
        crate::holidays::apply_holiday_quota_on_conn(&tx, entity_id, raw_base, &today_date);

    let mut bonuses: std::collections::BTreeMap<String, EmergencyDailyBonus> =
        db::get_config_on_conn(&tx, EMERGENCY_DAILY_BONUSES_KEY)
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
    let existing_bonus = bonuses
        .get(entity_id)
        .filter(|b| b.date == today_date && b.bonus_seconds > 0)
        .map_or(0, |b| b.bonus_seconds);
    let new_bonus = (consumed_today - base_quota).max(existing_bonus) + 3600;
    let penalty_start = (now + 3600).min(day_end);
    let penalty_until = penalty_start + 86400;

    bonuses.retain(|_, b| b.date == today_date && b.bonus_seconds > 0);
    bonuses.insert(
        entity_id.to_string(),
        EmergencyDailyBonus {
            date: today_date,
            bonus_seconds: new_bonus,
        },
    );

    let updated = tx
        .execute(
            "UPDATE emergency_tokens
             SET remaining_tokens = remaining_tokens - 1, leisure_locked_until_utc = ?1
             WHERE id = 1 AND remaining_tokens > 0 AND leisure_locked_until_utc <= ?2",
            (penalty_until, now),
        )
        .unwrap_or(0);
    if updated != 1 {
        return QuotaUpdateResult {
            success: false,
            message: "Não foi possível consumir o token de emergência (sem saldo ou trava ativa).".to_string(),
        };
    }

    if let Err(e) = db::set_config_on_conn(&tx, EMERGENCY_LOCK_START_KEY, &penalty_start.to_string()) {
        return QuotaUpdateResult {
            success: false,
            message: format!("Erro ao gravar trava do token: {e}"),
        };
    }
    if let Ok(json) = serde_json::to_string(&bonuses) {
        if let Err(e) = db::set_config_on_conn(&tx, EMERGENCY_DAILY_BONUSES_KEY, &json) {
            return QuotaUpdateResult {
                success: false,
                message: format!("Erro ao gravar bônus do token: {e}"),
            };
        }
    }
    if let Err(e) = tx.commit() {
        return QuotaUpdateResult {
            success: false,
            message: format!("Erro ao confirmar uso do token: {e}"),
        };
    }

    QuotaUpdateResult {
        success: true,
        message: format!(
            "Token consumido! +1h liberada. Penalidade: Modo Lazer travado por 24h. Restam {} token(s).",
            tokens - 1
        ),
    }
}

fn breath_col_expr(conn: &rusqlite::Connection, qualified: bool) -> &'static str {
    if crate::db::rules_has_column(conn, "breath_seconds") {
        if qualified {
            "COALESCE(r.breath_seconds, 0)"
        } else {
            "COALESCE(breath_seconds, 0)"
        }
    } else {
        "0"
    }
}

pub fn get_all_rules_on_conn(conn: &rusqlite::Connection) -> Vec<RuleItem> {
    let breath_expr = breath_col_expr(conn, false);
    let sql = format!(
        "SELECT entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, ratchet_locked_until_utc, updated_at_utc, COALESCE(target_type, 'APP'), COALESCE(pattern, ''), weekend_quota_seconds, schedule_json, reason, icon, {breath_expr} FROM rules ORDER BY display_name ASC"
    );
    let mut stmt = match conn.prepare(&sql) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };

    let rows = stmt.query_map([], |row| {
        Ok(RuleItem {
            entity_id: row.get(0)?,
            display_name: row.get(1)?,
            daily_quota_seconds: row.get(2)?,
            is_blocked_completely: row.get::<_, i32>(3)? == 1,
            mode: row.get(4)?,
            ratchet_locked_until_utc: row.get(5)?,
            updated_at_utc: row.get(6)?,
            target_type: row.get(7)?,
            pattern: row.get(8)?,
            weekend_quota_seconds: row.get(9)?,
            schedule_json: row.get(10)?,
            reason: row.get(11)?,
            icon: row.get(12)?,
            breath_seconds: row.get(13)?,
        })
    });

    match rows {
        Ok(mapped) => mapped
            .filter_map(Result::ok)
            .filter(|r| crate::sync::merge::is_rule_active_on_local_device(conn, &r.entity_id))
            .collect(),
        Err(_) => Vec::new(),
    }
}

pub fn get_all_rules() -> Vec<RuleItem> {
    let Some(mutex) = db::try_get_conn() else {
        return Vec::new();
    };
    let conn = mutex.lock();
    get_all_rules_on_conn(&conn)
}

fn collect_site_rules_data(
    conn: &rusqlite::Connection,
    day_start: i64,
    day_end: i64,
) -> Vec<(String, String, i64, bool, String, String, Option<i64>, Option<String>, i64, i64)> {
    let breath_expr = breath_col_expr(conn, true);
    let sql = format!(
        "SELECT r.entity_id, r.display_name, r.daily_quota_seconds, r.is_blocked_completely,
                COALESCE(r.target_type, 'APP'), COALESCE(r.pattern, ''), r.weekend_quota_seconds, r.schedule_json,
                {breath_expr}
         FROM rules r ORDER BY r.display_name ASC"
    );
    let mut stmt = match conn.prepare(&sql) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };

    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, i32>(3)? == 1,
            row.get::<_, String>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, Option<i64>>(6)?,
            row.get::<_, Option<String>>(7)?,
            row.get::<_, i64>(8)?,
        ))
    });

    let Ok(mapped) = rows else {
        return Vec::new();
    };
    mapped
        .filter_map(Result::ok)
        .filter(|(eid, ..)| crate::sync::merge::is_rule_active_on_local_device(conn, eid))
        .map(|(eid, name, daily, blocked, ttype, pat, wq, sched, breath)| {
            let consumed = consumed_for_rule_on_conn(conn, &eid, day_start, day_end);
            (eid, name, daily, blocked, ttype, pat, wq, sched, consumed, breath)
        })
        .collect()
}

pub fn get_all_site_rules_status_on_conn(conn: &rusqlite::Connection, now: i64) -> Vec<SiteStatusItem> {
    let pre = EvalEnvPre::from_conn_isolated(conn, now);
    let ctx = EvalEnvContext::from_conn(conn, now, pre);
    let rules_data = collect_site_rules_data(conn, ctx.day_start, ctx.day_end);
    let mut list = Vec::new();
    for (entity_id, display_name, daily_quota_raw, forced_blocked, target_type, pattern, weekend_quota, schedule_json, consumed, breath_seconds) in rules_data {
        let daily_quota =
            resolve_effective_daily_quota_with_ctx_on_conn(conn, &entity_id, daily_quota_raw, weekend_quota, &ctx);
        let outcome = evaluate_rule_block_resolved(
            &entity_id,
            daily_quota,
            forced_blocked,
            schedule_json.as_deref(),
            consumed,
            false,
            &ctx,
        );
        list.push(SiteStatusItem {
            entity_id,
            display_name,
            target_type,
            pattern,
            daily_quota_seconds: outcome.daily_quota_seconds,
            consumed_seconds: consumed,
            remaining_seconds: outcome.remaining_seconds,
            is_blocked: outcome.is_blocked,
            emergency_tokens_remaining: ctx.emergency_tokens,
            is_weekend: ctx.is_weekend,
            weekend_quota_seconds: weekend_quota,
            breath_seconds,
            is_active_day: outcome.is_active_day,
            is_whitelisted: outcome.is_whitelisted,
        });
    }
    list
}

pub fn get_all_site_rules_status() -> Vec<SiteStatusItem> {
    let now = crate::trusted_time::now_secs();
    let Some(conn_mutex) = db::try_get_conn() else {
        return crate::rules_snapshot::loaded_rules_snapshot()
            .map(|snap| crate::rules_snapshot::snapshot_site_rules_status(&snap, now))
            .unwrap_or_default();
    };
    let pre = EvalEnvPre::load(now);

    // 1. Carrega todas as regras e métricas em um único lock rápido e libera o banco imediatamente
    let (ctx, rules_data) = {
        let conn = conn_mutex.lock();
        let ctx = EvalEnvContext::from_conn(&conn, now, pre);
        let items = collect_site_rules_data(&conn, ctx.day_start, ctx.day_end);
        (ctx, items)
    };

    let mut list = Vec::new();
    for (entity_id, display_name, daily_quota_raw, forced_blocked, target_type, pattern, weekend_quota, schedule_json, consumed, breath_seconds) in rules_data {
        // Only a whitelisted rule as a whole is exempt here; whitelisted individual
        // sites/apps are allowed per URL (`proxy::is_whitelisted_target`) and per
        // activity (`tick_entity`), so the rest of the group still blocks.
        let daily_quota =
            resolve_effective_daily_quota_with_ctx(&entity_id, daily_quota_raw, weekend_quota, &ctx);
        let outcome = evaluate_rule_block_resolved(
            &entity_id,
            daily_quota,
            forced_blocked,
            schedule_json.as_deref(),
            consumed,
            false,
            &ctx,
        );

        list.push(SiteStatusItem {
            entity_id,
            display_name,
            target_type,
            pattern,
            daily_quota_seconds: outcome.daily_quota_seconds,
            consumed_seconds: consumed,
            remaining_seconds: outcome.remaining_seconds,
            is_blocked: outcome.is_blocked,
            emergency_tokens_remaining: ctx.emergency_tokens,
            is_weekend: ctx.is_weekend,
            weekend_quota_seconds: weekend_quota,
            breath_seconds,
            is_active_day: outcome.is_active_day,
            is_whitelisted: outcome.is_whitelisted,
        });
    }
    list
}

/// Normalizes a site/domain pattern (URL or bare host) to a bare lowercase host without `www.`.
/// Returns `None` for non-domain keywords, path-specific URLs (e.g. `youtube.com/shorts`), or invalid hosts.
pub fn normalize_site_pattern_host(raw: &str) -> Option<String> {
    let mut s = raw.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    for prefix in ["https://", "http://", "webapp://"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.to_string();
            break;
        }
    }
    let without_trailing_slash = s.trim_end_matches('/');
    if without_trailing_slash.contains(['/', '?', '#']) {
        return None;
    }
    let without_auth = without_trailing_slash
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(without_trailing_slash);
    let host = without_auth
        .split(':')
        .next()
        .unwrap_or("")
        .trim_start_matches("www.")
        .trim_end_matches('.');
    if host.is_empty()
        || !host.contains('.')
        || host.contains([' ', '\\'])
        || host.starts_with('.')
        || host == "localhost"
        || host.parse::<std::net::IpAddr>().is_ok()
    {
        return None;
    }
    Some(host.to_string())
}

/// Extracts normalized hostnames targeted by a `SITE`, `SITE_GROUP`, or `GROUP` rule.
pub fn extract_site_hosts_from_rule(
    entity_id: &str,
    target_type: &str,
    pattern: &str,
) -> Vec<String> {
    let ttype = target_type.trim().to_ascii_uppercase();
    let mut raw_sites: Vec<String> = Vec::new();
    match ttype.as_str() {
        "SITE" | "SITE_GROUP" => {
            let trimmed = pattern.trim();
            if trimmed.is_empty() {
                raw_sites.push(entity_id.to_string());
            } else if trimmed.starts_with('{') {
                let (_, sites) = parse_group_pattern_rich(trimmed);
                raw_sites.extend(sites);
            } else {
                raw_sites.extend(
                    trimmed
                        .split([',', '\n', '\r'])
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                );
            }
            if raw_sites.is_empty() {
                raw_sites.push(entity_id.to_string());
            }
        }
        "GROUP" => {
            let (_, sites) = parse_group_pattern_rich(pattern);
            raw_sites.extend(sites);
        }
        _ => {}
    }
    let mut out = Vec::new();
    for raw in raw_sites {
        if crate::self_guard::is_chronos_target(&raw) {
            continue;
        }
        if let Some(host) = normalize_site_pattern_host(&raw) {
            if !crate::self_guard::is_chronos_target(&host) && !out.contains(&host) {
                out.push(host);
            }
        }
    }
    out
}

fn identity_matches_site_rule(
    entity_id: &str,
    target_type: &str,
    pattern: &str,
    needle: &str,
) -> bool {
    let Some(needle_host) = normalize_site_pattern_host(needle) else {
        return false;
    };
    extract_site_hosts_from_rule(entity_id, target_type, pattern)
        .iter()
        .any(|domain| crate::detector::host_matches_domain(&needle_host, domain))
}

pub(crate) fn rule_matches_foreground_identity(
    entity_id: &str,
    target_type: &str,
    pattern: &str,
    identity: &str,
) -> bool {
    let needle = identity.trim();
    if needle.is_empty() || crate::self_guard::is_chronos_target(needle) {
        return false;
    }
    let ttype = target_type.trim().to_ascii_uppercase();
    match ttype.as_str() {
        "APP" => {
            let trimmed = pattern.trim();
            if trimmed.is_empty() {
                !crate::self_guard::is_chronos_target(entity_id)
                    && entity_id.trim().eq_ignore_ascii_case(needle)
            } else if trimmed.starts_with('{') {
                let (apps, _) = parse_group_pattern_rich(trimmed);
                if apps.is_empty() {
                    false
                } else {
                    apps.iter().any(|a| {
                        a.exec.trim().eq_ignore_ascii_case(needle)
                            || a.name.trim().eq_ignore_ascii_case(needle)
                    })
                }
            } else {
                trimmed
                    .split([',', '\n', '\r'])
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !crate::self_guard::is_chronos_target(s))
                    .any(|s| s.eq_ignore_ascii_case(needle))
            }
        }
        "SITE" | "SITE_GROUP" => identity_matches_site_rule(entity_id, &ttype, pattern, needle),
        "GROUP" => {
            let (apps, _) = parse_group_pattern_rich(pattern);
            let app_match = apps.iter().any(|a| {
                a.exec.trim().eq_ignore_ascii_case(needle)
                    || a.name.trim().eq_ignore_ascii_case(needle)
            });
            app_match || identity_matches_site_rule(entity_id, &ttype, pattern, needle)
        }
        _ => false,
    }
}

struct LoadedRuleRow {
    entity_id: String,
    display_name: String,
    daily_quota_raw: i64,
    forced_blocked: bool,
    target_type: String,
    pattern: String,
    weekend_quota: Option<i64>,
    schedule_json: Option<String>,
    reason: Option<String>,
    consumed: i64,
    breath_seconds: i64,
}

fn load_matching_foreground_rules(
    conn: &rusqlite::Connection,
    identity: &str,
    day_start: i64,
    day_end: i64,
) -> Vec<LoadedRuleRow> {
    let breath_expr = breath_col_expr(conn, true);
    let sql = format!(
        "SELECT r.entity_id, r.display_name, r.daily_quota_seconds, r.is_blocked_completely,
                COALESCE(r.target_type, 'APP'), COALESCE(r.pattern, ''), r.weekend_quota_seconds,
                r.schedule_json, r.reason,
                {breath_expr}
         FROM rules r ORDER BY r.display_name ASC"
    );
    let mut stmt = match conn.prepare(&sql) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };

    let rows = stmt.query_map([], |row| {
        Ok(LoadedRuleRow {
            entity_id: row.get(0)?,
            display_name: row.get(1)?,
            daily_quota_raw: row.get(2)?,
            forced_blocked: row.get::<_, i32>(3)? == 1,
            target_type: row.get(4)?,
            pattern: row.get(5)?,
            weekend_quota: row.get(6)?,
            schedule_json: row.get(7)?,
            reason: row.get(8)?,
            consumed: 0,
            breath_seconds: row.get(9)?,
        })
    });

    let Ok(mapped) = rows else {
        return Vec::new();
    };
    mapped
        .filter_map(Result::ok)
        .filter(|r| {
            crate::sync::merge::is_rule_active_on_local_device(conn, &r.entity_id)
                && rule_matches_foreground_identity(&r.entity_id, &r.target_type, &r.pattern, identity)
        })
        .map(|mut r| {
            r.consumed = consumed_for_rule_on_conn(conn, &r.entity_id, day_start, day_end);
            r
        })
        .collect()
}

pub fn evaluate_foreground_on_conn(
    conn: &rusqlite::Connection,
    identity: &str,
    now: i64,
) -> ForegroundDecision {
    let clean_id = identity.trim();
    let empty_decision = ForegroundDecision {
        identity: clean_id.to_string(),
        is_blocked: false,
        is_whitelisted: false,
        matched_entity_id: None,
        display_name: None,
        reason: String::new(),
        custom_reason: None,
        seconds_until_unlock: None,
        remaining_seconds: 0,
        daily_quota_seconds: 0,
        consumed_seconds: 0,
        breath_seconds: 0,
        requires_breath: false,
        breath_grace_until_utc: None,
    };
    if clean_id.is_empty() || crate::self_guard::is_chronos_target(clean_id) {
        return empty_decision;
    }
    let pre = EvalEnvPre::from_conn_isolated(conn, now);
    let ctx = EvalEnvContext::from_conn(conn, now, pre);
    let matching = load_matching_foreground_rules(conn, clean_id, ctx.day_start, ctx.day_end);
    if matching.is_empty() {
        return empty_decision;
    }
    let mut best_allowed: Option<ForegroundDecision> = None;
    for rule in matching {
        let daily_quota =
            resolve_effective_daily_quota_with_ctx_on_conn(conn, &rule.entity_id, rule.daily_quota_raw, rule.weekend_quota, &ctx);
        let outcome = evaluate_rule_block_resolved(
            &rule.entity_id,
            daily_quota,
            rule.forced_blocked,
            rule.schedule_json.as_deref(),
            rule.consumed,
            false,
            &ctx,
        );
        let display = if rule.display_name.trim().is_empty() {
            clean_id.to_string()
        } else {
            rule.display_name.trim().to_string()
        };
        if outcome.is_blocked {
            return ForegroundDecision {
                identity: clean_id.to_string(),
                is_blocked: true,
                is_whitelisted: false,
                matched_entity_id: Some(rule.entity_id),
                display_name: Some(display),
                reason: outcome.reason.to_string(),
                custom_reason: rule.reason,
                seconds_until_unlock: outcome.seconds_until_unlock,
                remaining_seconds: 0,
                daily_quota_seconds: outcome.daily_quota_seconds,
                consumed_seconds: rule.consumed,
                breath_seconds: rule.breath_seconds,
                requires_breath: false,
                breath_grace_until_utc: None,
            };
        }
        if outcome.is_active_day {
            let candidate = ForegroundDecision {
                identity: clean_id.to_string(),
                is_blocked: false,
                is_whitelisted: false,
                matched_entity_id: Some(rule.entity_id),
                display_name: Some(display),
                reason: String::new(),
                custom_reason: rule.reason,
                seconds_until_unlock: None,
                remaining_seconds: outcome.remaining_seconds,
                daily_quota_seconds: outcome.daily_quota_seconds,
                consumed_seconds: rule.consumed,
                breath_seconds: rule.breath_seconds,
                requires_breath: false,
                breath_grace_until_utc: None,
            };
            let replace = match &best_allowed {
                None => true,
                Some(prev) => candidate.remaining_seconds < prev.remaining_seconds,
            };
            if replace {
                best_allowed = Some(candidate);
            }
        }
    }
    best_allowed.unwrap_or(empty_decision)
}

/// Evaluates whether `identity` (e.g. an Android package name) is blocked or allowed at `now`
/// using the exact same rule evaluation logic as the Linux engine/daemon.
pub fn evaluate_foreground(identity: &str, now: i64) -> ForegroundDecision {
    let clean_id = identity.trim();
    let empty_decision = ForegroundDecision {
        identity: clean_id.to_string(),
        is_blocked: false,
        is_whitelisted: false,
        matched_entity_id: None,
        display_name: None,
        reason: String::new(),
        custom_reason: None,
        seconds_until_unlock: None,
        remaining_seconds: 0,
        daily_quota_seconds: 0,
        consumed_seconds: 0,
        breath_seconds: 0,
        requires_breath: false,
        breath_grace_until_utc: None,
    };
    if clean_id.is_empty() || crate::self_guard::is_chronos_target(clean_id) {
        return empty_decision;
    }
    if db::try_get_conn().is_none() {
        return crate::rules_snapshot::loaded_rules_snapshot()
            .map(|snap| crate::rules_snapshot::evaluate_from_snapshot(&snap, clean_id, now))
            .unwrap_or(empty_decision);
    }

    let pre = EvalEnvPre::load(now);
    if db::is_item_in_whitelist_groups(&pre.wl_groups, clean_id) {
        return ForegroundDecision {
            is_whitelisted: true,
            ..empty_decision
        };
    }

    let (ctx, matching) = {
        let conn = db::get_conn().lock();
        let ctx = EvalEnvContext::from_conn(&conn, now, pre);
        let matching = load_matching_foreground_rules(&conn, clean_id, ctx.day_start, ctx.day_end);
        (ctx, matching)
    };

    if matching.is_empty() {
        return empty_decision;
    }

    let mut any_non_whitelisted = false;
    let mut best_allowed: Option<ForegroundDecision> = None;

    for rule in matching {
        let daily_quota = resolve_effective_daily_quota_with_ctx(
            &rule.entity_id,
            rule.daily_quota_raw,
            rule.weekend_quota,
            &ctx,
        );
        let outcome = evaluate_rule_block_resolved(
            &rule.entity_id,
            daily_quota,
            rule.forced_blocked,
            rule.schedule_json.as_deref(),
            rule.consumed,
            false,
            &ctx,
        );
        if outcome.is_whitelisted {
            continue;
        }
        any_non_whitelisted = true;

        let display = if rule.display_name.trim().is_empty() {
            clean_id.to_string()
        } else {
            rule.display_name.trim().to_string()
        };
        let custom_reason = rule
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        if outcome.is_blocked {
            return ForegroundDecision {
                identity: clean_id.to_string(),
                is_blocked: true,
                is_whitelisted: false,
                matched_entity_id: Some(rule.entity_id),
                display_name: Some(display),
                reason: outcome.reason.to_string(),
                custom_reason,
                seconds_until_unlock: outcome.seconds_until_unlock,
                remaining_seconds: 0,
                daily_quota_seconds: outcome.daily_quota_seconds,
                consumed_seconds: rule.consumed,
                breath_seconds: rule.breath_seconds,
                requires_breath: false,
                breath_grace_until_utc: None,
            };
        }

        if outcome.is_active_day {
            let grace_until = crate::attempts::breath_grace_until_at(&rule.entity_id, now);
            let requires_breath = rule.breath_seconds > 0 && grace_until.is_none();
            let candidate = ForegroundDecision {
                identity: clean_id.to_string(),
                is_blocked: false,
                is_whitelisted: false,
                matched_entity_id: Some(rule.entity_id),
                display_name: Some(display),
                reason: String::new(),
                custom_reason,
                seconds_until_unlock: None,
                remaining_seconds: outcome.remaining_seconds,
                daily_quota_seconds: outcome.daily_quota_seconds,
                consumed_seconds: rule.consumed,
                breath_seconds: rule.breath_seconds,
                requires_breath,
                breath_grace_until_utc: grace_until,
            };
            let key = |d: &ForegroundDecision| rule_strictness_key(false, d.requires_breath, d.remaining_seconds);
            if best_allowed.as_ref().map_or(true, |prev| key(&candidate) < key(prev)) {
                best_allowed = Some(candidate);
            }
        }
    }

    if !any_non_whitelisted {
        return ForegroundDecision {
            is_whitelisted: true,
            ..empty_decision
        };
    }

    best_allowed.unwrap_or(empty_decision)
}

/// Persists an active usage interval `[start, end)` (unix seconds) into `usage_intervals`
/// with the current `device_id` for all matching active, unblocked, non-whitelisted rules.
/// Splitting across local day boundaries and clamping to `MAX(ended_at_utc)` prevents double-counting.
pub fn record_usage_interval(identity: &str, start: i64, end: i64) -> bool {
    let clean_id = identity.trim();
    if clean_id.is_empty()
        || end <= start
        || crate::self_guard::is_chronos_target(clean_id)
    {
        return false;
    }
    if db::try_get_conn().is_none() {
        return crate::rules_snapshot::loaded_rules_snapshot().is_some_and(|snap| {
            crate::rules_snapshot::record_degraded_usage_interval(&snap, clean_id, start, end)
        });
    }

    let mut recorded_any = flush_pending_usage();
    let mut cursor = start;
    while cursor < end {
        let (day_start, day_end) = {
            let conn = db::get_conn().lock();
            let (s, e, _) = db::local_day_bounds_and_date(&conn, cursor);
            (s, e)
        };
        let chunk_end = end.min(day_end);
        let eval_ts = if chunk_end == day_end {
            (chunk_end - 1).max(cursor)
        } else {
            chunk_end
        };

        let pre = EvalEnvPre::load(eval_ts);
        if db::is_item_in_whitelist_groups(&pre.wl_groups, clean_id) {
            cursor = chunk_end;
            continue;
        }
        let device_id = pre.device_id.clone();

        let (ctx, matching) = {
            let conn = db::get_conn().lock();
            let ctx = EvalEnvContext::from_conn(&conn, eval_ts, pre);
            let matching = load_matching_foreground_rules(&conn, clean_id, day_start, day_end);
            (ctx, matching)
        };

        let mut eligible: Vec<String> = Vec::new();
        for rule in matching {
            let daily_quota = resolve_effective_daily_quota_with_ctx(
                &rule.entity_id,
                rule.daily_quota_raw,
                rule.weekend_quota,
                &ctx,
            );
            let outcome = evaluate_rule_block_resolved(
                &rule.entity_id,
                daily_quota,
                rule.forced_blocked,
                rule.schedule_json.as_deref(),
                rule.consumed,
                false,
                &ctx,
            );
            if !outcome.is_whitelisted && outcome.is_active_day && !outcome.is_blocked {
                eligible.push(rule.entity_id);
            } else {
                LAST_NONCOUNTED.lock().insert(rule.entity_id, eval_ts);
            }
        }

        if !eligible.is_empty() {
            let conn = db::get_conn().lock();
            for entity_id in eligible {
                let max_ended: Option<i64> = conn
                    .query_row(
                        "SELECT MAX(ended_at_utc) FROM usage_intervals
                         WHERE entity_id = ?1 AND device_id = ?4 AND ended_at_utc > ?2 AND started_at_utc < ?3
                           AND started_at_utc <= ?5",
                        (&entity_id, day_start, day_end, &device_id, chunk_end),
                        |row| row.get(0),
                    )
                    .ok()
                    .flatten();
                let pending_ended = pending_usage_max_ended(&entity_id, day_start, chunk_end);
                let max_ended = max_ended.max(pending_ended);

                if max_ended.is_some_and(|ended| ended >= chunk_end) {
                    continue;
                }
                let eff_start = cursor.max(max_ended.unwrap_or(cursor));
                if chunk_end <= eff_start {
                    continue;
                }
                if pending_ended.is_some() {
                    // A fila ainda não foi gravada: entra atrás dela, senão o mesmo trecho contaria 2x.
                    add_pending_usage(&entity_id, day_start, eff_start, chunk_end);
                    continue;
                }

                let active: Option<(String, i64)> = conn
                    .query_row(
                        "SELECT interval_id, ended_at_utc FROM usage_intervals
                         WHERE entity_id = ?1 AND device_id = ?2 AND started_at_utc >= ?3 AND started_at_utc < ?4
                           AND started_at_utc <= ?6 AND ended_at_utc = ?5
                         ORDER BY ended_at_utc DESC LIMIT 1",
                        (&entity_id, &device_id, day_start, day_end, eff_start, chunk_end),
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .ok();
                let last_nc = LAST_NONCOUNTED.lock().get(&entity_id).copied();
                let can_extend = active.as_ref().is_some_and(|(_, ended)| {
                    *ended == eff_start && !matches!(last_nc, Some(nc) if nc >= *ended && nc <= chunk_end)
                });

                if can_extend {
                    if let Some((interval_id, _)) = active {
                        if exec_usage_write(
                            &conn,
                            "UPDATE usage_intervals SET ended_at_utc = ?1, synced = 0 WHERE interval_id = ?2",
                            (chunk_end, &interval_id),
                        )
                        .is_ok()
                        {
                            recorded_any = true;
                        } else {
                            add_pending_usage(&entity_id, day_start, eff_start, chunk_end);
                        }
                    }
                } else {
                    let interval_id = format!("{}_{}_{}", entity_id, device_id, eff_start);
                    match exec_usage_write(
                        &conn,
                        "INSERT OR IGNORE INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                         VALUES (?1, ?2, ?3, ?4, ?5, 0)",
                        (&interval_id, &entity_id, &device_id, eff_start, chunk_end),
                    ) {
                        Ok(changed) => {
                            if changed > 0 {
                                recorded_any = true;
                            }
                        }
                        Err(_) => {
                            add_pending_usage(&entity_id, day_start, eff_start, chunk_end);
                        }
                    }
                }
            }
        }

        cursor = chunk_end;
    }

    // SYNC-2b: como o tick do desktop, avisa a sincronização (no máx. 1×/60 s) para o uso do
    // Android subir na próxima rodada em vez de esperar os 5 min.
    if should_notify_usage_sync(end, recorded_any) {
        crate::sync::service::notify_local_change();
    }

    recorded_any
}

struct RuleTargets {
    apps: std::collections::BTreeSet<String>,
    sites_and_keywords: std::collections::BTreeSet<String>,
}

fn extract_rule_targets(entity_id: &str, target_type: &str, pattern: &str) -> RuleTargets {
    let mut apps = std::collections::BTreeSet::new();
    let mut sites_and_keywords = std::collections::BTreeSet::new();
    let ttype = target_type.trim().to_ascii_uppercase();
    let trimmed = pattern.trim();

    if ttype == "GROUP" || ((ttype == "SITE_GROUP" || ttype == "SITE" || ttype == "KEYWORD") && trimmed.starts_with('{')) {
        let (rich_apps, sites) = parse_group_pattern_rich(trimmed);
        for app in rich_apps {
            let key = if !app.exec.trim().is_empty() {
                app.exec.trim().to_ascii_lowercase()
            } else {
                app.name.trim().to_ascii_lowercase()
            };
            if !key.is_empty() {
                apps.insert(key);
            }
        }
        for s in sites {
            let clean = s.trim().to_ascii_lowercase();
            if !clean.is_empty() {
                sites_and_keywords.insert(clean);
            }
        }
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) {
            if let Some(kw_list) = v.get("keywords").and_then(|k| k.as_array()) {
                for item in kw_list {
                    if let Some(s) = item.as_str() {
                        let clean = s.trim().to_ascii_lowercase();
                        if !clean.is_empty() {
                            sites_and_keywords.insert(clean);
                        }
                    }
                }
            }
        }
    } else if ttype == "SITE_GROUP" || ttype == "KEYWORD" || ttype == "SITE" {
        if trimmed.is_empty() {
            let clean = entity_id.trim().to_ascii_lowercase();
            if !clean.is_empty() {
                sites_and_keywords.insert(clean);
            }
        } else {
            for s in trimmed.split(',') {
                let clean = s.trim().to_ascii_lowercase();
                if !clean.is_empty() {
                    sites_and_keywords.insert(clean);
                }
            }
        }
    } else {
        let proc_target = if trimmed.is_empty() { entity_id.trim() } else { trimmed };
        let clean = proc_target.to_ascii_lowercase();
        if !clean.is_empty() {
            apps.insert(clean);
        }
    }

    RuleTargets {
        apps,
        sites_and_keywords,
    }
}

#[derive(Clone, Copy)]
enum RuleLockKind {
    AntiCheat,
    Ratchet,
}

fn check_schedule_ratchet_not_loosened(
    prev_schedule: Option<&str>,
    next_schedule: Option<&str>,
    lock_kind: RuleLockKind,
) -> Result<(), String> {
    let prev_w = parse_schedule_window(prev_schedule);
    let next_nonempty = next_schedule.map(str::trim).is_some_and(|s| !s.is_empty());
    let next_w = parse_schedule_window(next_schedule);
    let window_msg = match lock_kind {
        RuleLockKind::AntiCheat => "Modo Anti-Burla está ativo! Proibido afrouxar a janela de horário até a desativação do Anti-Burla.",
        RuleLockKind::Ratchet => "Catraca ativa! Proibido afrouxar a janela de horário enquanto a catraca estiver trancada.",
    };
    let days_msg = match lock_kind {
        RuleLockKind::AntiCheat => "Modo Anti-Burla está ativo! Proibido remover dias ativos até a desativação do Anti-Burla.",
        RuleLockKind::Ratchet => "Catraca ativa! Proibido remover dias ativos enquanto a catraca estiver trancada.",
    };
    if prev_w.is_some() && next_nonempty && next_w.is_none() {
        return Err(window_msg.to_string());
    }

    for sqlite_dow in 0..7 {
        let prev_active = prev_w.as_ref().map_or(true, |w| w.is_day_active(sqlite_dow));
        let next_active = next_w.as_ref().map_or(true, |w| w.is_day_active(sqlite_dow));
        if prev_active && !next_active {
            return Err(days_msg.to_string());
        }
        if prev_active && next_active {
            for m in 0..1440 {
                let prev_blk = prev_w.as_ref().map_or(false, |w| w.is_blocked_at(m / 60, m % 60));
                let next_blk = next_w.as_ref().map_or(false, |w| w.is_blocked_at(m / 60, m % 60));
                if prev_blk && !next_blk {
                    return Err(window_msg.to_string());
                }
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn check_rule_not_loosened(
    entity_id: &str,
    prev_daily: i64,
    prev_blocked: i32,
    prev_mode: &str,
    prev_target_type: &str,
    prev_pattern: &str,
    prev_weekend: Option<i64>,
    prev_sched: Option<&str>,
    daily_quota_seconds: i64,
    mode: &str,
    target_type: &str,
    pattern: &str,
    weekend_quota_seconds: Option<i64>,
    schedule_json: Option<&str>,
    lock_kind: RuleLockKind,
) -> Result<(), String> {
    let loosen_msg = match lock_kind {
        RuleLockKind::AntiCheat => "Modo Anti-Burla está ativo! Proibido afrouxar esta regra até a desativação do Anti-Burla.",
        RuleLockKind::Ratchet => "Catraca ativa! Proibido afrouxar esta regra enquanto a catraca estiver trancada.",
    };
    if prev_mode != mode {
        return Err(loosen_msg.to_string());
    }
    if prev_blocked == 1 {
        if daily_quota_seconds > prev_daily {
            return Err(loosen_msg.to_string());
        }
        if weekend_quota_seconds.unwrap_or(0) > 0 && weekend_quota_seconds != prev_weekend {
            let msg = match lock_kind {
                RuleLockKind::AntiCheat => "Modo Anti-Burla está ativo! Proibido liberar tempo nos fins de semana para uma regra com bloqueio total.",
                RuleLockKind::Ratchet => "Catraca ativa! Proibido liberar tempo nos fins de semana para uma regra com bloqueio total.",
            };
            return Err(msg.to_string());
        }
    } else {
        if daily_quota_seconds < 0 || daily_quota_seconds > prev_daily {
            let msg = match lock_kind {
                RuleLockKind::AntiCheat => "Modo Anti-Burla está ativo! Aumentos de cota são estritamente proibidos até a desativação do Anti-Burla.",
                RuleLockKind::Ratchet => "Catraca ativa! Proibido aumentar a cota enquanto a catraca estiver trancada.",
            };
            return Err(msg.to_string());
        }
        let eff_prev_w = prev_weekend.filter(|&w| w > 0).unwrap_or(prev_daily);
        let eff_next_w = weekend_quota_seconds
            .filter(|&w| w > 0)
            .unwrap_or(daily_quota_seconds);
        if eff_next_w > eff_prev_w {
            let msg = match lock_kind {
                RuleLockKind::AntiCheat => "Modo Anti-Burla está ativo! Proibido aumentar o tempo de fim de semana até a desativação do Anti-Burla.",
                RuleLockKind::Ratchet => "Catraca ativa! Proibido aumentar o tempo de fim de semana enquanto a catraca estiver trancada.",
            };
            return Err(msg.to_string());
        }
    }

    check_schedule_ratchet_not_loosened(prev_sched, schedule_json, lock_kind)?;

    let target_type_ok = prev_target_type == target_type || target_type == "GROUP";
    if !target_type_ok {
        return Err(loosen_msg.to_string());
    }
    let prev_targets = extract_rule_targets(entity_id, prev_target_type, prev_pattern);
    let next_targets = extract_rule_targets(entity_id, target_type, pattern);
    let lost_app = prev_targets
        .apps
        .iter()
        .any(|a| !next_targets.apps.contains(a));
    let lost_site = prev_targets
        .sites_and_keywords
        .iter()
        .any(|s| !next_targets.sites_and_keywords.contains(s));
    if lost_app || lost_site {
        let msg = match lock_kind {
            RuleLockKind::AntiCheat => "Modo Anti-Burla está ativo! Proibido remover apps ou sites até a desativação do Anti-Burla.",
            RuleLockKind::Ratchet => "Catraca ativa! Proibido remover apps ou sites de uma regra trancada.",
        };
        return Err(msg.to_string());
    }
    Ok(())
}

pub fn save_rule(
    entity_id: &str,
    display_name: &str,
    daily_quota_seconds: i64,
    mode: &str,
    target_type: &str,
    pattern: &str,
    weekend_quota_seconds: Option<i64>,
    schedule_json: Option<&str>,
) -> Result<(), String> {
    save_rule_scoped(
        entity_id,
        display_name,
        daily_quota_seconds,
        mode,
        target_type,
        pattern,
        weekend_quota_seconds,
        schedule_json,
        None,
    )
}

/// MULTI M3-3: como `save_rule`, com o escopo inicial dos filhos (ver `save_rule_on_conn_scoped`).
pub fn save_rule_scoped(
    entity_id: &str,
    display_name: &str,
    daily_quota_seconds: i64,
    mode: &str,
    target_type: &str,
    pattern: &str,
    weekend_quota_seconds: Option<i64>,
    schedule_json: Option<&str>,
    child_scope: Option<&[String]>,
) -> Result<(), String> {
    if display_name.trim().is_empty() {
        return Err("Informe um nome para a regra.".to_string());
    }
    if daily_quota_seconds > 86_400 || weekend_quota_seconds.is_some_and(|w| w > 86_400) {
        return Err("A cota diária não pode ultrapassar 24 horas (86400 s).".to_string());
    }
    if pattern.trim().is_empty() {
        return Err("Informe pelo menos um alvo válido.".to_string());
    }
    if crate::self_guard::rule_targets_chronos(entity_id, target_type, pattern) {
        return Err("O Chronos não pode bloquear a si mesmo.".to_string());
    }
    let now = crate::trusted_time::now_secs();
    let anti_cheat_active = get_anti_cheat_state().is_active;

    let existing_rule: Option<(
        i64,
        i32,
        String,
        String,
        String,
        Option<i64>,
        Option<String>,
        Option<i64>,
    )> = {
        let conn = db::get_conn().lock();
        conn.query_row(
            "SELECT daily_quota_seconds, is_blocked_completely, COALESCE(mode, ''), COALESCE(target_type, ''), COALESCE(pattern, ''), weekend_quota_seconds, schedule_json, ratchet_locked_until_utc
             FROM rules WHERE entity_id = ?1",
            [entity_id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ))
            },
        )
        .ok()
    };

    if let Some((
        prev_daily,
        prev_blocked,
        prev_mode,
        prev_target_type,
        prev_pattern,
        prev_weekend,
        prev_sched,
        ratchet_until,
    )) = &existing_rule
    {
        let ratchet_locked = ratchet_until.unwrap_or(0) > now;
        if anti_cheat_active || ratchet_locked {
            let lock_kind = if anti_cheat_active {
                RuleLockKind::AntiCheat
            } else {
                RuleLockKind::Ratchet
            };
            check_rule_not_loosened(
                entity_id,
                *prev_daily,
                *prev_blocked,
                prev_mode,
                prev_target_type,
                prev_pattern,
                *prev_weekend,
                prev_sched.as_deref(),
                daily_quota_seconds,
                mode,
                target_type,
                pattern,
                weekend_quota_seconds,
                schedule_json,
                lock_kind,
            )?;
        }
    }

    // YouTube stage 3: refuse changes that create a conflict (whitelist x block, ...).
    {
        let before = crate::conflicts::load_current();
        let mut after = before.clone();
        after.rules.retain(|r| r.id != entity_id);
        after.rules.push(crate::conflicts::RuleIn {
            id: entity_id.to_string(),
            name: display_name.to_string(),
            target_type: target_type.to_string(),
            pattern: pattern.to_string(),
            schedule_json: schedule_json.map(str::to_string),
        });
        crate::conflicts::check_new(&before, &after)?;
    }

    let conn = db::get_conn().lock();
    let now = crate::trusted_time::now_secs();
    save_rule_on_conn_scoped(
        &conn,
        entity_id,
        display_name,
        daily_quota_seconds,
        mode,
        target_type,
        pattern,
        weekend_quota_seconds,
        schedule_json,
        now,
        child_scope,
    )?;
    drop(conn);
    db::bump_state_revision();

    Ok(())
}

pub fn save_rule_on_conn(
    conn: &rusqlite::Connection,
    entity_id: &str,
    display_name: &str,
    daily_quota_seconds: i64,
    mode: &str,
    target_type: &str,
    pattern: &str,
    weekend_quota_seconds: Option<i64>,
    schedule_json: Option<&str>,
    now: i64,
) -> Result<(), String> {
    save_rule_on_conn_scoped(
        conn,
        entity_id,
        display_name,
        daily_quota_seconds,
        mode,
        target_type,
        pattern,
        weekend_quota_seconds,
        schedule_json,
        now,
        None,
    )
}

/// MULTI M3-3: `child_scope` = aparelhos (de uma pessoa) em que uma regra parental NOVA passa a valer,
/// além do responsável. `None` = todos os filhos (comportamento antigo). Regra existente mantém o escopo.
pub fn save_rule_on_conn_scoped(
    conn: &rusqlite::Connection,
    entity_id: &str,
    display_name: &str,
    daily_quota_seconds: i64,
    mode: &str,
    target_type: &str,
    pattern: &str,
    weekend_quota_seconds: Option<i64>,
    schedule_json: Option<&str>,
    now: i64,
    child_scope: Option<&[String]>,
) -> Result<(), String> {
    let trimmed_name = display_name.trim();
    if trimmed_name.is_empty() {
        return Err("Informe um nome para a regra.".to_string());
    }
    if daily_quota_seconds > 86_400 || weekend_quota_seconds.is_some_and(|w| w > 86_400) {
        return Err("A cota diária não pode ultrapassar 24 horas (86400 s).".to_string());
    }
    let norm_name = trimmed_name.to_lowercase();
    let mut name_stmt = conn
        .prepare("SELECT COALESCE(display_name, '') FROM rules WHERE entity_id != ?1")
        .map_err(|e| e.to_string())?;
    let dup_exists = name_stmt
        .query_map([entity_id], |r| r.get::<_, String>(0))
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .any(|existing_name| existing_name.trim().to_lowercase() == norm_name);
    if dup_exists {
        return Err(format!("Já existe outra regra com o nome \"{trimmed_name}\"."));
    }

    let prev_quotas: Option<(i64, Option<i64>)> = conn
        .query_row(
            "SELECT daily_quota_seconds, weekend_quota_seconds FROM rules WHERE entity_id = ?1",
            [entity_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    let local_id = crate::sync::merge::local_device_id_from_conn(conn);
    let mut initial_scope = vec![local_id.clone()];
    if mode.eq_ignore_ascii_case("PARENTAL")
        && crate::sync::merge::local_app_mode(conn).eq_ignore_ascii_case("PARENTAL")
        && crate::sync::merge::local_device_role(conn).eq_ignore_ascii_case("PARENT")
    {
        if let Ok(peers) = crate::sync::merge::list_paired_devices(conn) {
            for p in peers {
                let in_person = child_scope.is_none_or(|ids| ids.iter().any(|id| id == &p.device_id));
                if !p.revoked && p.role.eq_ignore_ascii_case("CHILD") && in_person {
                    initial_scope.push(p.device_id);
                }
            }
        }
    }
    let initial_scope = crate::sync::merge::sanitize_device_scope(&initial_scope);
    let initial_scope_json =
        serde_json::to_string(&initial_scope).map_err(|e| e.to_string())?;

    if crate::db::rules_has_column(conn, "device_scope_json") {
        // Se já existe regra com device_scope sem este aparelho (ex.: havia sido removido antes),
        // salvar localmente recoloca este aparelho na lista.
        let prev_scope: Option<String> = conn
            .query_row(
                "SELECT device_scope_json FROM rules WHERE entity_id = ?1",
                [entity_id],
                |r| r.get(0),
            )
            .ok()
            .flatten();
        let merged_existing_scope = prev_scope
            .as_deref()
            .and_then(|s| crate::sync::merge::parse_device_scope_json(Some(s)))
            .map(|mut list| {
                if !list.iter().any(|d| d == &local_id) {
                    list.push(local_id.clone());
                }
                serde_json::to_string(&crate::sync::merge::sanitize_device_scope(&list)).ok()
            })
            .flatten();

        conn.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, target_type, pattern, weekend_quota_seconds, schedule_json, updated_at_utc, device_scope_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(entity_id) DO UPDATE SET
                display_name = excluded.display_name,
                daily_quota_seconds = excluded.daily_quota_seconds,
                mode = excluded.mode,
                target_type = excluded.target_type,
                pattern = excluded.pattern,
                weekend_quota_seconds = excluded.weekend_quota_seconds,
                schedule_json = excluded.schedule_json,
                updated_at_utc = excluded.updated_at_utc,
                device_scope_json = COALESCE(?11, rules.device_scope_json, excluded.device_scope_json)",
            rusqlite::params![
                entity_id,
                display_name,
                daily_quota_seconds,
                mode,
                target_type,
                pattern,
                weekend_quota_seconds,
                schedule_json,
                now,
                initial_scope_json,
                merged_existing_scope,
            ],
        )
        .map_err(|e| e.to_string())?;
    } else {
        conn.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, target_type, pattern, weekend_quota_seconds, schedule_json, updated_at_utc)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(entity_id) DO UPDATE SET
                display_name = excluded.display_name,
                daily_quota_seconds = excluded.daily_quota_seconds,
                mode = excluded.mode,
                target_type = excluded.target_type,
                pattern = excluded.pattern,
                weekend_quota_seconds = excluded.weekend_quota_seconds,
                schedule_json = excluded.schedule_json,
                updated_at_utc = excluded.updated_at_utc",
            rusqlite::params![entity_id, display_name, daily_quota_seconds, mode, target_type, pattern, weekend_quota_seconds, schedule_json, now],
        )
        .map_err(|e| e.to_string())?;
    }
    let quota_changed = match prev_quotas {
        None => true,
        Some((pq, pw)) => pq != daily_quota_seconds || pw != weekend_quota_seconds,
    };
    if quota_changed {
        let _ = crate::sync::reserve::recalculate_reserve_caps_on_conn(conn, Some(entity_id), now);
    }
    Ok(())
}

/// Equal as JSON when both parse (key order / spacing ignored), else as trimmed text.
pub(crate) fn same_json_text(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim(), b.trim());
    if a == b {
        return true;
    }
    match (serde_json::from_str::<serde_json::Value>(a), serde_json::from_str::<serde_json::Value>(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

pub fn rule_display_name(entity_id: &str) -> Option<String> {
    let conn = db::get_conn().lock();
    conn.query_row(
        "SELECT display_name FROM rules WHERE entity_id = ?1",
        [entity_id],
        |row| row.get::<_, String>(0),
    )
    .ok()
    .map(|s| s.trim().to_string())
    .filter(|s| !s.is_empty())
}

pub fn is_rule_completely_blocked(entity_id: &str) -> bool {
    let conn = db::get_conn().lock();
    conn.query_row(
        "SELECT COALESCE(is_blocked_completely, 0) FROM rules WHERE entity_id = ?1",
        [entity_id],
        |row| row.get::<_, i64>(0),
    )
    .unwrap_or(0)
        != 0
}

/// Active block reason code (`"forced"`, `"penalty"`, `"window"`, `"leisure"`, `"pomodoro"`,
/// `"quota"`, or `""`) for `entity_id` at `now`.
pub fn site_rule_block_reason(entity_id: &str, now: i64) -> &'static str {
    if entity_id.is_empty() {
        return "";
    }
    if db::try_get_conn().is_none() {
        return crate::rules_snapshot::loaded_rules_snapshot()
            .map(|snap| crate::rules_snapshot::snapshot_site_rule_block_reason(&snap, entity_id, now))
            .unwrap_or("");
    }
    let pre = EvalEnvPre::load(now);
    let (ctx, daily_quota_raw, forced_i, weekend_quota, schedule_json, consumed) = {
        let conn = db::get_conn().lock();
        let ctx = EvalEnvContext::from_conn(&conn, now, pre);
        let row: Option<(i64, i64, Option<i64>, Option<String>)> = conn
            .query_row(
                "SELECT daily_quota_seconds, is_blocked_completely, weekend_quota_seconds, schedule_json
                 FROM rules WHERE entity_id = ?1",
                [entity_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .ok();
        let Some((daily_quota_raw, forced_i, weekend_quota, schedule_json)) = row else {
            return "";
        };
        let consumed = consumed_for_rule_on_conn(&conn, entity_id, ctx.day_start, ctx.day_end);
        (ctx, daily_quota_raw, forced_i, weekend_quota, schedule_json, consumed)
    };
    let daily_quota = resolve_effective_daily_quota_with_ctx(
        entity_id,
        daily_quota_raw,
        weekend_quota,
        &ctx,
    );
    evaluate_rule_block_resolved(
        entity_id,
        daily_quota,
        forced_i != 0,
        schedule_json.as_deref(),
        consumed,
        false,
        &ctx,
    )
    .reason
}

pub fn is_rule_guardian_managed(entity_id: &str) -> bool {
    let conn = db::get_conn().lock();
    crate::sync::merge::is_rule_guardian_managed(&conn, entity_id)
}

fn is_rule_ratchet_locked(entity_id: &str) -> bool {
    let now = crate::trusted_time::now_secs();
    let conn = db::get_conn().lock();
    conn.query_row(
        "SELECT ratchet_locked_until_utc FROM rules WHERE entity_id = ?1",
        [entity_id],
        |r| r.get::<_, Option<i64>>(0),
    )
    .ok()
    .flatten()
    .is_some_and(|until| until > now)
}

pub fn delete_rule(entity_id: &str) -> Result<(), String> {
    if get_anti_cheat_state().is_active {
        return Err("Modo Anti-Burla está ativo! Regras de bloqueio não podem ser removidas.".to_string());
    }
    if is_rule_ratchet_locked(entity_id) {
        return Err("Catraca ativa! Regras trancadas não podem ser removidas.".to_string());
    }

    db::delete_rule_with_trash(entity_id)?;
    let now = crate::trusted_time::now_secs();
    let conn = db::get_conn().lock();
    let _ = crate::sync::reserve::recalculate_reserve_caps_on_conn(&conn, Some(entity_id), now);
    Ok(())
}

pub fn restore_deleted_rule(entity_id: &str) -> Result<(), String> {
    db::restore_deleted(db::TRASH_KIND_RULE, entity_id)?;
    let now = crate::trusted_time::now_secs();
    let conn = db::get_conn().lock();
    let _ = crate::sync::reserve::recalculate_reserve_caps_on_conn(&conn, Some(entity_id), now);
    Ok(())
}

pub fn restore_deleted_whitelist_group(group_id: &str) -> Result<(), String> {
    db::restore_deleted(db::TRASH_KIND_WHITELIST_GROUP, group_id)
}

pub fn toggle_entity_block(entity_id: &str, blocked: bool) -> Result<(), String> {
    if !blocked && get_anti_cheat_state().is_active {
        return Err("Modo Anti-Burla está ativo! O desbloqueio total é estritamente proibido até o Anti-Burla ser destravado.".to_string());
    }
    if !blocked && is_rule_ratchet_locked(entity_id) {
        return Err("Catraca ativa! Proibido desativar bloqueio total enquanto a catraca estiver trancada.".to_string());
    }

    let now = crate::trusted_time::now_secs();
    let conn = db::get_conn().lock();
    let prev_blocked: Option<i64> = conn
        .query_row(
            "SELECT COALESCE(is_blocked_completely, 0) FROM rules WHERE entity_id = ?1",
            [entity_id],
            |r| r.get(0),
        )
        .ok();
    let val = if blocked { 1 } else { 0 };
    conn.execute(
        "UPDATE rules SET is_blocked_completely = ?1 WHERE entity_id = ?2",
        (val, entity_id),
    )
    .map_err(|e| e.to_string())?;
    if prev_blocked != Some(val) {
        let _ = crate::sync::reserve::recalculate_reserve_caps_on_conn(&conn, Some(entity_id), now);
    }
    drop(conn);
    db::bump_state_revision();
    Ok(())
}

pub fn get_quarantine_items() -> Vec<QuarantineItem> {
    let conn = db::get_conn().lock();
    let mut stmt = match conn.prepare("SELECT request_id, app_identifier, display_name, platform, status, requested_at_utc FROM install_quarantine ORDER BY CASE status WHEN 'QUARANTINED' THEN 0 ELSE 1 END, requested_at_utc DESC") {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };

    let rows = stmt.query_map([], |row| {
        Ok(QuarantineItem {
            request_id: row.get(0)?,
            app_identifier: row.get(1)?,
            display_name: row.get(2)?,
            platform: row.get(3)?,
            status: row.get(4)?,
            requested_at_utc: row.get(5)?,
        })
    });

    match rows {
        Ok(mapped) => mapped.filter_map(Result::ok).collect(),
        Err(_) => Vec::new(),
    }
}

pub fn review_quarantine(request_id: &str, approved: bool) -> Result<(), String> {
    let conn = db::get_conn().lock();
    let status = if approved { "APPROVED" } else { "REJECTED" };
    conn.execute(
        "UPDATE install_quarantine SET status = ?1 WHERE request_id = ?2",
        (status, request_id),
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn scan_system_untrusted_processes() -> Vec<QuarantineItem> {
    let mut detector = get_detector().lock();
    let untrusted_processes = detector.find_untrusted_processes();
    drop(detector);

    let conn = db::get_conn().lock();
    let now = crate::trusted_time::now_secs();
    dedupe_quarantine(&conn);
    let known: std::collections::HashSet<String> = quarantine_rows(&conn).into_iter().map(|(_, key, _)| key).collect();

    for (name, key) in untrusted_processes {
        // A program already reviewed (or waiting) is never listed again.
        if known.contains(&key) {
            continue;
        }
        let req_id = format!("quar_{:016x}", fnv1a(&key));
        let _ = conn.execute(
            "INSERT OR IGNORE INTO install_quarantine (request_id, app_identifier, display_name, platform, status, requested_at_utc)
             VALUES (?1, ?2, ?3, 'linux', 'QUARANTINED', ?4)",
            (&req_id, &key, &name, now),
        );
    }

    drop(conn);
    get_quarantine_items()
}

fn fnv1a(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

/// (request_id, normalized key, status) of every quarantine row.
fn quarantine_rows(conn: &rusqlite::Connection) -> Vec<(String, String, String)> {
    let Ok(mut stmt) = conn.prepare("SELECT request_id, app_identifier, status FROM install_quarantine") else {
        return Vec::new();
    };
    stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))
        .map(|rows| {
            rows.filter_map(Result::ok)
                .map(|(id, path, st)| (id, crate::detector::quarantine_key(&path), st))
                .collect()
        })
        .unwrap_or_default()
}

/// Old scans stored one row per scan: keep one row per program (the reviewed one wins).
fn dedupe_quarantine(conn: &rusqlite::Connection) {
    let mut rows = quarantine_rows(conn);
    // Reviewed rows first, so they are the ones kept.
    rows.sort_by_key(|(_, _, st)| if st == "QUARANTINED" { 1 } else { 0 });
    let mut seen = std::collections::HashSet::new();
    for (id, key, _) in rows {
        if !seen.insert(key) {
            let _ = conn.execute("DELETE FROM install_quarantine WHERE request_id = ?1", [&id]);
        }
    }
}

/// Rejected programs (parental quarantine) are closed whenever they start.
pub fn enforce_rejected_quarantine() {
    let keys: std::collections::HashSet<String> = {
        let Some(conn_m) = db::try_get_conn() else {
            return;
        };
        let conn = conn_m.lock();
        quarantine_rows(&conn)
            .into_iter()
            .filter(|(_, _, st)| st == "REJECTED")
            .map(|(_, key, _)| key)
            .collect()
    };
    if keys.is_empty() {
        return;
    }
    for name in get_detector().lock().kill_by_quarantine_keys(&keys) {
        eprintln!("chronos quarantine: closed rejected program {name}");
    }
}

// ------------------ DETECÇÃO AUTOMÁTICA & ANTI-CHEAT ------------------

/// Last second each entity was active but not counted (see [`should_extend_interval`]).
static LAST_NONCOUNTED: std::sync::LazyLock<Mutex<std::collections::HashMap<String, i64>>> =
    std::sync::LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));

/// Usage spans `[start, end)` that could not be persisted (e.g., SQLITE_FULL), keyed by
/// `(entity_id, day_start)`. Kept merged/disjoint so quota checks and `/api/status` count them.
static PENDING_USAGE: std::sync::LazyLock<
    Mutex<std::collections::HashMap<(String, i64), Vec<(i64, i64)>>>,
> = std::sync::LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));

pub(crate) const RESERVE_FILE_NAME: &str = "chronos.reserve";
pub(crate) const RESERVE_FILE_SIZE: u64 = 1_048_576;
const RESERVE_RECREATE_COOLDOWN_SECS: i64 = 60;
const RESERVE_TS_UNSET: i64 = i64::MIN;
const DISK_FREE_CHECK_INTERVAL_SECS: i64 = 30;
const DISK_FREE_LOW_THRESHOLD_BYTES: u64 = RESERVE_FILE_SIZE;
const DISK_FREE_RECOVER_THRESHOLD_BYTES: u64 = RESERVE_FILE_SIZE * 2;

static DISK_FULL_EPISODE_LOGGED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static DISK_FULL_LOW_SPACE_ACTIVE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static DISK_FULL_NOTICE_PENDING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static LAST_RESERVE_RECREATE_TS: std::sync::atomic::AtomicI64 =
    std::sync::atomic::AtomicI64::new(RESERVE_TS_UNSET);
static LAST_DISK_FREE_CHECK_TS: std::sync::atomic::AtomicI64 =
    std::sync::atomic::AtomicI64::new(RESERVE_TS_UNSET);
static RESERVE_TMP_SEQ: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

#[cfg(test)]
static FORCE_USAGE_WRITE_FAIL: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
static FORCE_USAGE_WRITE_FAIL_ONCE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
const DISK_FREE_BYTES_UNSET: i64 = -1;

#[cfg(test)]
const DISK_FREE_BYTES_ERROR: i64 = -2;

#[cfg(test)]
static FORCE_DISK_FREE_BYTES: std::sync::atomic::AtomicI64 =
    std::sync::atomic::AtomicI64::new(DISK_FREE_BYTES_UNSET);

pub(crate) fn reset_disk_full_episode_state() {
    DISK_FULL_EPISODE_LOGGED.store(false, std::sync::atomic::Ordering::SeqCst);
    DISK_FULL_LOW_SPACE_ACTIVE.store(false, std::sync::atomic::Ordering::SeqCst);
    DISK_FULL_NOTICE_PENDING.store(false, std::sync::atomic::Ordering::SeqCst);
    LAST_RESERVE_RECREATE_TS.store(RESERVE_TS_UNSET, std::sync::atomic::Ordering::SeqCst);
    LAST_DISK_FREE_CHECK_TS.store(RESERVE_TS_UNSET, std::sync::atomic::Ordering::SeqCst);
}

pub(crate) fn take_disk_full_notice() -> bool {
    DISK_FULL_NOTICE_PENDING.swap(false, std::sync::atomic::Ordering::SeqCst)
}

pub(crate) fn reserve_file_path_for(db_path: &std::path::Path) -> std::path::PathBuf {
    match db_path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.join(RESERVE_FILE_NAME),
        _ => std::path::PathBuf::from(RESERVE_FILE_NAME),
    }
}

fn is_valid_reserve_file(reserve_path: &std::path::Path) -> bool {
    std::fs::metadata(reserve_path)
        .is_ok_and(|meta| meta.is_file() && meta.len() == RESERVE_FILE_SIZE)
}

fn ensure_reserve_file_path(reserve_path: &std::path::Path) -> std::io::Result<bool> {
    if let Ok(meta) = std::fs::metadata(reserve_path) {
        if meta.is_file() && meta.len() == RESERVE_FILE_SIZE {
            return Ok(false);
        }
        if meta.is_file() {
            let _ = std::fs::remove_file(reserve_path);
        } else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "chronos.reserve exists and is not a regular file",
            ));
        }
    }

    let seq = RESERVE_TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp_name = format!("{RESERVE_FILE_NAME}.tmp.{}.{seq}", std::process::id());
    let tmp_path = reserve_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.join(&tmp_name))
        .unwrap_or_else(|| std::path::PathBuf::from(&tmp_name));

    let write_res = (|| -> std::io::Result<()> {
        use std::io::{Seek, SeekFrom, Write};
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp_path)?;
        file.set_len(RESERVE_FILE_SIZE)?;
        file.seek(SeekFrom::Start(0))?;
        let zeros = [0u8; 64 * 1024];
        let mut remaining = RESERVE_FILE_SIZE as usize;
        while remaining > 0 {
            let chunk = remaining.min(zeros.len());
            file.write_all(&zeros[..chunk])?;
            remaining -= chunk;
        }
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp_path, reserve_path)?;
        Ok(())
    })();

    if write_res.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }
    write_res.map(|()| true)
}

pub(crate) fn ensure_reserve_file_for(db_path: &std::path::Path) -> std::io::Result<bool> {
    let reserve_path = reserve_file_path_for(db_path);
    ensure_reserve_file_path(&reserve_path)
}

fn maybe_recreate_reserve_file(reserve_path: &std::path::Path) {
    if is_valid_reserve_file(reserve_path) {
        return;
    }
    let now = crate::trusted_time::now_secs();
    let last = LAST_RESERVE_RECREATE_TS.load(std::sync::atomic::Ordering::SeqCst);
    if last != RESERVE_TS_UNSET && now >= last && now - last < RESERVE_RECREATE_COOLDOWN_SECS {
        return;
    }
    if LAST_RESERVE_RECREATE_TS
        .compare_exchange(
            last,
            now,
            std::sync::atomic::Ordering::SeqCst,
            std::sync::atomic::Ordering::SeqCst,
        )
        .is_err()
    {
        return;
    }
    match ensure_reserve_file_path(reserve_path) {
        Ok(_) => {
            if !DISK_FULL_LOW_SPACE_ACTIVE.load(std::sync::atomic::Ordering::SeqCst) {
                DISK_FULL_EPISODE_LOGGED.store(false, std::sync::atomic::Ordering::SeqCst);
            }
        }
        Err(e) => {
            eprintln!(
                "[disk_full] falha ao recriar reserva {:?}: {e}",
                reserve_path
            );
        }
    }
}

fn mark_disk_full_episode(conn: &rusqlite::Connection, reason: &str) {
    if !DISK_FULL_EPISODE_LOGGED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        eprintln!("[disk_full] {reason}");
        if crate::locked_tz::is_tz_change_protected_on_conn(conn) {
            crate::log_tamper_platform(
                "disk_full",
                "Disco cheio: o Chronos guarda o uso em memória e continua contando",
            );
        }
        DISK_FULL_NOTICE_PENDING.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

fn query_disk_free_bytes_for_db(db_path: &std::path::Path) -> Result<u64, String> {
    #[cfg(test)]
    {
        let forced = FORCE_DISK_FREE_BYTES.load(std::sync::atomic::Ordering::SeqCst);
        if forced == DISK_FREE_BYTES_ERROR {
            return Err("erro simulado ao consultar espaço livre (teste)".to_string());
        }
        if forced >= 0 {
            return Ok(forced as u64);
        }
    }
    crate::platform::volume_free_bytes(db_path)
}

fn check_disk_free_space_at(conn: &rusqlite::Connection, now: i64) {
    let Some(db_path) = db::db_file_path() else {
        return;
    };
    let last = LAST_DISK_FREE_CHECK_TS.load(std::sync::atomic::Ordering::SeqCst);
    if last != RESERVE_TS_UNSET && now >= last && now - last < DISK_FREE_CHECK_INTERVAL_SECS {
        return;
    }
    if LAST_DISK_FREE_CHECK_TS
        .compare_exchange(
            last,
            now,
            std::sync::atomic::Ordering::SeqCst,
            std::sync::atomic::Ordering::SeqCst,
        )
        .is_err()
    {
        return;
    }

    let Ok(free_bytes) = query_disk_free_bytes_for_db(&db_path) else {
        return;
    };

    if free_bytes < DISK_FREE_LOW_THRESHOLD_BYTES {
        DISK_FULL_LOW_SPACE_ACTIVE.store(true, std::sync::atomic::Ordering::SeqCst);
        mark_disk_full_episode(
            conn,
            &format!("espaço livre baixo no volume do banco ({free_bytes} B)"),
        );
    } else if free_bytes >= DISK_FREE_RECOVER_THRESHOLD_BYTES {
        if DISK_FULL_LOW_SPACE_ACTIVE.swap(false, std::sync::atomic::Ordering::SeqCst) {
            DISK_FULL_EPISODE_LOGGED.store(false, std::sync::atomic::Ordering::SeqCst);
        }
    }
}

fn is_disk_full_error(err: &rusqlite::Error) -> bool {
    matches!(
        err,
        rusqlite::Error::SqliteFailure(ffi_err, _)
            if ffi_err.code == rusqlite::ErrorCode::DiskFull
                || ffi_err.extended_code == rusqlite::ffi::SQLITE_FULL
    )
}

fn try_exec_usage_write_once(
    conn: &rusqlite::Connection,
    sql: &str,
    params: impl rusqlite::Params,
) -> rusqlite::Result<usize> {
    #[cfg(test)]
    if FORCE_USAGE_WRITE_FAIL.load(std::sync::atomic::Ordering::SeqCst)
        || FORCE_USAGE_WRITE_FAIL_ONCE.swap(false, std::sync::atomic::Ordering::SeqCst)
    {
        return Err(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error {
                code: rusqlite::ErrorCode::DiskFull,
                extended_code: rusqlite::ffi::SQLITE_FULL,
            },
            Some("database or disk is full (test)".to_string()),
        ));
    }
    let _bt = BusyTimeoutGuard::new(conn, usage_busy_wait_ms());
    let result = conn.execute(sql, params);
    if result.as_ref().is_err_and(is_sqlite_busy) {
        *LAST_USAGE_BUSY.lock() = Some(std::time::Instant::now());
    }
    result
}

/// Uso que não gravou fica em `PENDING_USAGE` e vai no tick seguinte: não vale segurar a conexão por ele.
const USAGE_BUSY_WAIT_MS: u64 = 50;
/// Uma espera por tick, não uma por regra.
const USAGE_BUSY_COOLDOWN: std::time::Duration = std::time::Duration::from_millis(700);
const MONTH_RESET_BUSY_WAIT_MS: u64 = 20;
static LAST_USAGE_BUSY: Mutex<Option<std::time::Instant>> = Mutex::new(None);

fn usage_busy_wait_ms() -> u64 {
    let recently_busy = LAST_USAGE_BUSY.lock().is_some_and(|t| t.elapsed() < USAGE_BUSY_COOLDOWN);
    if recently_busy { 0 } else { USAGE_BUSY_WAIT_MS }
}

fn exec_usage_write(
    conn: &rusqlite::Connection,
    sql: &str,
    params: impl rusqlite::Params + Clone,
) -> rusqlite::Result<usize> {
    let reserve_path = db::db_file_path().map(|p| reserve_file_path_for(&p));
    match try_exec_usage_write_once(conn, sql, params.clone()) {
        Ok(changed) => {
            if let Some(ref path) = reserve_path {
                maybe_recreate_reserve_file(path);
            }
            Ok(changed)
        }
        Err(err) => {
            if !is_disk_full_error(&err) {
                return Err(err);
            }
            let Some(ref path) = reserve_path else {
                return Err(err);
            };
            let removed_reserve = std::fs::remove_file(path).is_ok();
            let reason = format!(
                "falha de escrita ({err}); reserva {}",
                if removed_reserve {
                    "removida para nova tentativa"
                } else {
                    "ja ausente"
                }
            );
            mark_disk_full_episode(conn, &reason);
            if removed_reserve {
                LAST_RESERVE_RECREATE_TS.store(
                    crate::trusted_time::now_secs(),
                    std::sync::atomic::Ordering::SeqCst,
                );
                return try_exec_usage_write_once(conn, sql, params);
            }
            Err(err)
        }
    }
}

fn add_pending_usage(entity_id: &str, day_start: i64, start: i64, end: i64) {
    if end <= start {
        return;
    }
    let mut map = PENDING_USAGE.lock();
    let spans = map.entry((entity_id.to_string(), day_start)).or_default();
    spans.push((start, end));
    *spans = crate::sync::merge::merge_intervals(spans);
}

fn pending_usage_seconds(entity_id: &str, day_start: i64) -> i64 {
    let map = PENDING_USAGE.lock();
    if map.is_empty() {
        return 0;
    }
    map.get(&(entity_id.to_string(), day_start))
        .map(|spans| {
            spans
                .iter()
                .map(|(s, e)| (e - s).max(0))
                .fold(0i64, |acc, d| acc.saturating_add(d))
        })
        .unwrap_or(0)
}

fn pending_usage_max_ended(entity_id: &str, day_start: i64, now: i64) -> Option<i64> {
    let map = PENDING_USAGE.lock();
    map.get(&(entity_id.to_string(), day_start)).and_then(|spans| {
        spans
            .iter()
            .filter(|(s, _)| *s <= now)
            .map(|(_, e)| *e)
            .max()
    })
}

fn remove_pending_span(entity_id: &str, day_start: i64, span: (i64, i64)) {
    let mut map = PENDING_USAGE.lock();
    let key = (entity_id.to_string(), day_start);
    if let Some(spans) = map.get_mut(&key) {
        spans.retain(|&x| x != span);
        if spans.is_empty() {
            map.remove(&key);
        }
    }
}

/// Attempts to persist any in-memory pending usage spans into `usage_intervals` using `conn`.
fn flush_pending_usage_on_conn(conn: &rusqlite::Connection) -> bool {
    let entries: Vec<((String, i64), Vec<(i64, i64)>)> = {
        let map = PENDING_USAGE.lock();
        if map.is_empty() {
            return false;
        }
        map.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    };
    let device_id = crate::sync::merge::local_device_id_from_conn(conn);
    let mut flushed_any = false;
    for ((entity_id, day_start), spans) in entries {
        for (s, e) in spans {
            if e <= s {
                remove_pending_span(&entity_id, day_start, (s, e));
                continue;
            }
            let interval_id = format!("{}_{}_{}", entity_id, device_id, s);
            match exec_usage_write(
                conn,
                "INSERT OR IGNORE INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                 VALUES (?1, ?2, ?3, ?4, ?5, 0)",
                (&interval_id, &entity_id, &device_id, s, e),
            ) {
                Ok(changed) => {
                    if changed > 0 {
                        flushed_any = true;
                    }
                    remove_pending_span(&entity_id, day_start, (s, e));
                }
                Err(err) if is_sqlite_busy(&err) => return flushed_any,
                Err(_) => {}
            }
        }
    }
    flushed_any
}

/// Attempts to persist any in-memory pending usage spans into `usage_intervals`.
pub(crate) fn flush_pending_usage() -> bool {
    if PENDING_USAGE.lock().is_empty() {
        return false;
    }
    let conn = db::get_conn().lock();
    flush_pending_usage_on_conn(&conn)
}

/// A counted tick extends the latest usage interval only when it ended at most 3 s ago
/// (tick jitter) and no uncounted (exempt/whitelisted) second happened since then;
/// otherwise a new interval starts, so exempt gaps are never charged.
pub(crate) fn should_extend_interval(last_ended: i64, now: i64, last_noncounted: Option<i64>) -> bool {
    last_ended >= now - 3 && !matches!(last_noncounted, Some(nc) if nc >= last_ended && nc <= now)
}

static LAST_USAGE_SYNC_NOTIFY_UTC: std::sync::atomic::AtomicI64 =
    std::sync::atomic::AtomicI64::new(0);
static HAS_UNNOTIFIED_USAGE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
const USAGE_SYNC_NOTIFY_INTERVAL_SECS: i64 = 60;

fn should_notify_usage_sync(now: i64, recorded_new_usage: bool) -> bool {
    use std::sync::atomic::Ordering;
    if recorded_new_usage {
        HAS_UNNOTIFIED_USAGE.store(true, Ordering::SeqCst);
        let last = LAST_USAGE_SYNC_NOTIFY_UTC.load(Ordering::SeqCst);
        if last == 0 || now < last || now - last >= USAGE_SYNC_NOTIFY_INTERVAL_SECS {
            LAST_USAGE_SYNC_NOTIFY_UTC.store(now, Ordering::SeqCst);
            HAS_UNNOTIFIED_USAGE.store(false, Ordering::SeqCst);
            return true;
        }
        return false;
    }
    let last = LAST_USAGE_SYNC_NOTIFY_UTC.load(Ordering::SeqCst);
    if (now < last || now - last >= 5) && HAS_UNNOTIFIED_USAGE.swap(false, Ordering::SeqCst) {
        LAST_USAGE_SYNC_NOTIFY_UTC.store(now, Ordering::SeqCst);
        return true;
    }
    false
}

/// Applies one tick of usage accounting for `entity_id` at unix second `now`, returning
/// the authoritative total consumed seconds for the UTC day in `usage_intervals`.
///
/// Guarantees:
/// - At most 1 second is charged per distinct wall-clock second `now` (idempotent on
///   same-second restarts or duplicate calls, never double-counting or advancing ahead of DB).
/// - Non-counted ticks (including inactive ticks) record `LAST_NONCOUNTED` so brief
///   pauses are never bridged and charged upon return.
/// - Returned `consumed` always equals the actual SQLite `SUM`, avoiding stale-sum
///   reads that previously caused the UI countdown to drop by 2 on the following tick.
pub(crate) fn update_usage_for_tick(
    conn: &rusqlite::Connection,
    entity_id: &str,
    now: i64,
    should_count: bool,
) -> Option<i64> {
    check_disk_free_space_at(conn, now);
    flush_pending_usage_on_conn(conn);
    let (day_start, day_end, _) = db::local_day_bounds_and_date(conn, now);
    let local_id = crate::sync::merge::local_device_id_from_conn(conn);
    {
        let _bt = BusyTimeoutGuard::new(conn, usage_busy_wait_ms());
        let _ = crate::sync::merge::migrate_today_local_device_intervals(conn, &local_id, now);
    }
    let consumed = consumed_for_rule_on_conn(conn, entity_id, day_start, day_end);

    if !should_count {
        LAST_NONCOUNTED.lock().insert(entity_id.to_string(), now);
        tick_debug_record_usage(None, "skipped:should_count_false", consumed);
        return Some(consumed);
    }

    let max_ended: Option<i64> = conn
        .query_row(
            "SELECT MAX(ended_at_utc) FROM usage_intervals
             WHERE entity_id = ?1 AND device_id IN ('local_device', ?2)
               AND started_at_utc <= ?3",
            rusqlite::params![entity_id, &local_id, now],
            |row| row.get(0),
        )
        .ok()
        .flatten();
    let pending_ended = pending_usage_max_ended(entity_id, day_start, now);
    let effective_max_ended = match (max_ended, pending_ended) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (Some(a), None) | (None, Some(a)) => Some(a),
        (None, None) => None,
    };
    if effective_max_ended.is_some_and(|ended| ended >= now) {
        tick_debug_record_usage(effective_max_ended, "skipped:max_ended>=now", consumed);
        return Some(consumed);
    }
    if pending_ended.is_some() {
        // A fila ainda não foi gravada: este segundo entra atrás dela (gravar direto contaria 2x o que está
        // na fila) e emenda atrasos de até 3 s, como `should_extend_interval` faz com o banco livre.
        let last_nc = LAST_NONCOUNTED.lock().get(entity_id).copied();
        let started_at = effective_max_ended
            .filter(|ended| should_extend_interval(*ended, now, last_nc))
            .unwrap_or(now - 1)
            .max(day_start);
        add_pending_usage(entity_id, day_start, started_at, now);
        let updated_consumed = consumed_for_rule_on_conn(conn, entity_id, day_start, day_end);
        tick_debug_record_usage(effective_max_ended, "pending", updated_consumed);
        return Some(updated_consumed);
    }

    let mut active_stmt = match conn.prepare(
        "SELECT interval_id, ended_at_utc FROM usage_intervals
             WHERE entity_id = ?1 AND device_id IN ('local_device', ?2)
               AND started_at_utc >= ?3 AND started_at_utc < ?4
               AND started_at_utc <= ?6 AND ended_at_utc >= ?5
             ORDER BY ended_at_utc DESC LIMIT 1",
    ) {
        Ok(s) => s,
        Err(_) => {
            tick_debug_record_usage(effective_max_ended, "skipped:prepare_err", consumed);
            return None;
        }
    };

    let active: Option<(String, i64)> = active_stmt
        .query_row(
            rusqlite::params![entity_id, &local_id, day_start, day_end, now - 3, now],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .ok();
    let last_nc = LAST_NONCOUNTED.lock().get(entity_id).copied();
    let active_match = active.filter(|(_, ended)| should_extend_interval(*ended, now, last_nc));

    let action = if let Some((id, ended)) = active_match {
        if exec_usage_write(
            conn,
            "UPDATE usage_intervals SET ended_at_utc = ?1, device_id = ?2, synced = 0 WHERE interval_id = ?3",
            (now, &local_id, &id),
        )
        .is_ok()
        {
            "extended"
        } else {
            add_pending_usage(entity_id, day_start, ended, now);
            "pending"
        }
    } else {
        let started_at = (now - 1).max(day_start);
        let interval_id = format!("{}_{}_{}", entity_id, local_id, started_at);
        if exec_usage_write(
            conn,
            "INSERT OR IGNORE INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
             VALUES (?1, ?2, ?3, ?4, ?5, 0)",
            (&interval_id, entity_id, &local_id, started_at, now),
        )
        .is_ok()
        {
            "inserted"
        } else {
            add_pending_usage(entity_id, day_start, started_at, now);
            "pending"
        }
    };

    let updated_consumed = consumed_for_rule_on_conn(conn, entity_id, day_start, day_end);
    tick_debug_record_usage(effective_max_ended, action, updated_consumed);
    Some(updated_consumed)
}

/// True when the entity's usage was extended within the last 2 seconds (time is running).
pub fn is_entity_counting(entity_id: &str) -> bool {
    let now = crate::trusted_time::now_secs();
    let Some(conn) = db::try_get_conn() else {
        return crate::rules_snapshot::is_degraded_entity_counting(entity_id, now);
    };
    let waiting_in_memory = PENDING_USAGE.lock().iter().any(|((id, _), spans)| {
        id == entity_id && spans.iter().any(|&(s, e)| s <= now + 5 && e >= now - 2)
    });
    if waiting_in_memory {
        return true;
    }
    let conn = conn.lock();
    conn.query_row(
        "SELECT COALESCE(MAX(ended_at_utc), 0) FROM usage_intervals
         WHERE entity_id = ?1 AND started_at_utc <= ?2",
        rusqlite::params![entity_id, now + 5],
        |r| r.get::<_, i64>(0),
    )
    .map(|last| last >= now - 2)
    .unwrap_or(false)
}

static LAST_ACTIVE_ENTITY: parking_lot::Mutex<Option<String>> = parking_lot::Mutex::new(None);

pub const STAYFOCUSD_CHALLENGE_TEXT: &str =
    "Eu reconheço plenamente que alterar meus limites agora é uma tentativa de ceder à procrastinação. Meus objetivos a longo prazo dependem da minha disciplina e consistência diária. Eu escolho manter o foco e cumprir minhas metas acima de qualquer distração passageira.";

/// Built-in challenge texts (one is drawn each time the challenge mode is activated).
pub const BUILTIN_CHALLENGE_TEXTS: [&str; 4] = [
    STAYFOCUSD_CHALLENGE_TEXT,
    "Eu sei que a vontade de liberar agora vai passar em poucos minutos. Cada vez que eu resisto, fica mais fácil resistir de novo. Eu prefiro o orgulho de ter cumprido o meu plano do que o alívio rápido de uma distração que eu mesmo decidi evitar.",
    "Os limites que eu configurei foram escolhidos com a cabeça fria, pensando no meu futuro. Desfazer esses limites num momento de impulso seria trair a pessoa que eu quero ser. Eu vou respirar fundo, voltar para a minha tarefa e terminar o que comecei.",
    "Tempo é o recurso mais valioso que eu tenho e não volta. Se eu liberar agora, vou trocar horas de progresso por alguns minutos de distração. Eu reconheço esse impulso, aceito que ele existe e mesmo assim escolho manter o meu compromisso com o foco.",
];
pub const MIN_CUSTOM_CHALLENGE_LEN: usize = 120;
const CUSTOM_CHALLENGES_KEY: &str = "anti_cheat_custom_texts";
const CURRENT_CHALLENGE_KEY: &str = "anti_cheat_current_text";

const STRENGTH_CHECK_KEY: &str = "challenge_strength_check";

/// Optional check that refuses custom challenge texts that are too easy to type (on by
/// default).
pub fn challenge_strength_check_enabled() -> bool {
    db::get_config(STRENGTH_CHECK_KEY).map_or(true, |v| v != "0")
}

pub fn set_challenge_strength_check(enabled: bool) -> Result<(), String> {
    if get_anti_cheat_state().is_active {
        return Err("Anti-Burla ativo: os textos do desafio não podem ser alterados agora.".to_string());
    }
    db::set_config(STRENGTH_CHECK_KEY, if enabled { "1" } else { "0" }).map_err(|e| e.to_string())
}

/// Why a challenge text is too easy to type (empty = fine). Messages are Portuguese
/// sources translated by `i18n::tr_msg`.
pub fn challenge_text_issues(text: &str) -> Vec<String> {
    let t = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut issues = Vec::new();
    let chars = t.chars().count();
    if chars < MIN_CUSTOM_CHALLENGE_LEN {
        issues.push(format!("Curto demais: {chars} de {MIN_CUSTOM_CHALLENGE_LEN} caracteres."));
    }
    let lower = t.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if words.len() < 20 {
        issues.push("Poucas palavras: escreva frases (pelo menos 20 palavras).".to_string());
    }
    if words.len() >= 10 {
        let unique: std::collections::HashSet<&&str> = words.iter().collect();
        if (unique.len() as f32) < words.len() as f32 * 0.5 {
            issues.push("Muitas palavras repetidas.".to_string());
        }
        let mut counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        for w in &words {
            *counts.entry(w).or_default() += 1;
        }
        if counts.values().any(|&c| c * 4 > words.len() && c > 3) {
            issues.push("Uma palavra se repete demais.".to_string());
        }
    }
    let letters: std::collections::HashSet<char> = lower.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() < 12 {
        issues.push("Poucas letras diferentes.".to_string());
    }
    // "aaaaa", "!!!!!"
    let mut run = 1;
    let mut prev = None;
    let mut long_run = false;
    for c in lower.chars().filter(|c| !c.is_whitespace()) {
        if Some(c) == prev {
            run += 1;
            long_run |= run >= 4;
        } else {
            run = 1;
        }
        prev = Some(c);
    }
    if long_run {
        issues.push("Letras repetidas em sequência.".to_string());
    }
    // A short block copied over and over ("abc abc abc ...").
    let compact: Vec<char> = lower.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.len() >= 12 {
        let n = compact.len();
        let mut pi = vec![0usize; n];
        for i in 1..n {
            let mut k = pi[i - 1];
            while k > 0 && compact[i] != compact[k] {
                k = pi[k - 1];
            }
            if compact[i] == compact[k] {
                k += 1;
            }
            pi[i] = k;
        }
        if pi[n - 1] * 3 >= n * 2 {
            issues.push("O texto é um mesmo trecho repetido.".to_string());
        }
    }
    let squeezed: String = compact.iter().collect();
    if ["qwert", "asdfg", "zxcvb", "12345", "abcdef", "poiuy", "lkjhg"].iter().any(|p| squeezed.contains(p)) {
        issues.push("Sequência de teclado (qwerty, asdf, 12345…).".to_string());
    }
    issues
}

pub fn custom_challenge_texts() -> Vec<String> {
    db::get_config(CUSTOM_CHALLENGES_KEY)
        .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
        .unwrap_or_default()
}

/// Saves the user's own challenge texts (each at least [`MIN_CUSTOM_CHALLENGE_LEN`]
/// characters). Refused while anti-cheat is active.
pub fn set_custom_challenge_texts(texts: Vec<String>) -> Result<(), String> {
    if get_anti_cheat_state().is_active {
        return Err("Anti-Burla ativo: os textos do desafio não podem ser alterados agora.".to_string());
    }
    let mut clean: Vec<String> = Vec::new();
    for t in texts {
        let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
        if t.is_empty() {
            continue;
        }
        if t.chars().count() < MIN_CUSTOM_CHALLENGE_LEN {
            return Err(format!(
                "Cada texto precisa ter pelo menos {MIN_CUSTOM_CHALLENGE_LEN} caracteres (\"{}…\" é curto demais).",
                t.chars().take(30).collect::<String>()
            ));
        }
        if challenge_strength_check_enabled() {
            if let Some(first) = challenge_text_issues(&t).into_iter().next() {
                return Err(format!(
                    "Texto fácil demais (\"{}…\"): {first}",
                    t.chars().take(30).collect::<String>()
                ));
            }
        }
        if !clean.contains(&t) {
            clean.push(t);
        }
    }
    db::set_config(CUSTOM_CHALLENGES_KEY, &serde_json::to_string(&clean).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}

/// Text the user must type to leave challenge mode (drawn at activation).
pub fn current_challenge_text() -> String {
    db::get_config(CURRENT_CHALLENGE_KEY)
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| STAYFOCUSD_CHALLENGE_TEXT.to_string())
}

/// The user's own texts replace the built-in ones; without them, the built-ins are used
/// (`custom` = JSON list stored in app_config).
pub fn challenge_pool(custom_json: &str) -> Vec<String> {
    let custom: Vec<String> = serde_json::from_str::<Vec<String>>(custom_json)
        .unwrap_or_default()
        .into_iter()
        .filter(|t| t.chars().count() >= MIN_CUSTOM_CHALLENGE_LEN)
        .collect();
    if custom.is_empty() {
        BUILTIN_CHALLENGE_TEXTS.iter().map(|t| t.to_string()).collect()
    } else {
        custom
    }
}

fn draw_challenge_text_except(current: &str) -> String {
    let pool = challenge_pool(&db::get_config(CUSTOM_CHALLENGES_KEY).unwrap_or_default());
    let candidates: Vec<&String> = pool.iter().filter(|t| t.trim() != current.trim()).collect();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as usize)
        .unwrap_or(0);
    if candidates.is_empty() {
        return pool[nanos % pool.len()].clone();
    }
    candidates[nanos % candidates.len()].clone()
}

fn draw_challenge_text() -> String {
    draw_challenge_text_except("")
}

/// Draws a different challenge text (called whenever the challenge dialog is closed).
pub fn redraw_challenge_text() -> Result<(), String> {
    let state = get_anti_cheat_state();
    if !state.is_active || state.mode != "CHALLENGE" {
        return Ok(());
    }
    let next = draw_challenge_text_except(&state.challenge_text);
    db::set_config(CURRENT_CHALLENGE_KEY, &next).map_err(|e| e.to_string())?;
    let _ = db::bump_state_revision();
    Ok(())
}

#[derive(Clone, Debug)]
pub struct AntiCheatStateItem {
    pub is_active: bool,
    pub mode: String, // "OFF", "CHALLENGE", "NUKE"
    pub nuke_remaining_seconds: i64,
    pub challenge_text: String,
}

pub fn get_anti_cheat_state() -> AntiCheatStateItem {
    let now = crate::trusted_time::now_secs();
    if db::try_get_conn().is_none() {
        return crate::rules_snapshot::loaded_rules_snapshot()
            .map(|snap| crate::rules_snapshot::snapshot_anti_cheat_state(&snap, now))
            .unwrap_or_else(|| AntiCheatStateItem {
                is_active: false,
                mode: "OFF".to_string(),
                nuke_remaining_seconds: 0,
                challenge_text: STAYFOCUSD_CHALLENGE_TEXT.to_string(),
            });
    }
    let mode = db::get_config("anti_cheat_mode").unwrap_or_else(|| "OFF".to_string());
    let nuke_until = db::get_config("anti_cheat_nuke_until_utc").and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);

    let is_active = if mode == "NUKE" {
        now < nuke_until
    } else {
        mode == "CHALLENGE"
    };

    let remaining = if mode == "NUKE" && now < nuke_until {
        nuke_until - now
    } else {
        0
    };

    AntiCheatStateItem {
        is_active,
        mode: if is_active { mode } else { "OFF".to_string() },
        nuke_remaining_seconds: remaining,
        challenge_text: current_challenge_text(),
    }
}

pub fn enable_anti_cheat(mode: &str, nuke_seconds: Option<i64>) -> Result<(), String> {
    let now = crate::trusted_time::now_secs();
    if mode == "NUKE" {
        let duration = nuke_seconds.unwrap_or(3600 * 4); // Default 4h
        let until = now + duration;
        db::set_config("anti_cheat_mode", "NUKE").map_err(|e| e.to_string())?;
        db::set_config("anti_cheat_nuke_until_utc", &until.to_string()).map_err(|e| e.to_string())?;
    } else {
        db::set_config(CURRENT_CHALLENGE_KEY, &draw_challenge_text()).map_err(|e| e.to_string())?;
        db::set_config("anti_cheat_mode", "CHALLENGE").map_err(|e| e.to_string())?;
        db::set_config("anti_cheat_nuke_until_utc", "0").map_err(|e| e.to_string())?;
    }
    crate::adult::relock_guest_mode();
    enforce_anti_cheat_watchdog();
    let _ = db::bump_state_revision();
    crate::local_api::sync_linux_pac_and_guard_on_ab_change(true);
    #[cfg(target_os = "windows")]
    if !crate::profile::is_dev() {
        let _ = crate::platform::windows::guard::guard_status();
    }
    Ok(())
}

pub fn disable_anti_cheat(verification_token: &str) -> Result<(), String> {
    let state = get_anti_cheat_state();
    if !state.is_active {
        return Ok(());
    }

    if state.mode == "NUKE" {
        return Err(format!(
            "Modo Nuke Ativo! O bloqueio permanecerá até o fim do cronômetro. Restam {} segundos.",
            state.nuke_remaining_seconds
        ));
    }

    if is_parental_child_device() {
        return Err("Modo parental: só a senha do responsável desliga o Anti-Burla deste aparelho.".to_string());
    }

    let expected = current_challenge_text();
    let clean_received = verification_token.trim();
    // The challenge is shown in the app language: any version of the text is accepted.
    if !crate::i18n::variants(&expected).iter().any(|v| v.trim() == clean_received) {
        return Err("Texto do desafio incorreto. O desafio exige digitação com 100% de precisão sem erros.".to_string());
    }

    // With the root vault installed, only the vault can turn anti-cheat off (editing the
    // database alone is reverted), so it verifies the challenge text too.
    if crate::vault::read_published_state().is_some() {
        unlock_through_vault(clean_received)?;
    }
    db::set_config("anti_cheat_mode", "OFF").map_err(|e| e.to_string())?;
    db::set_config("anti_cheat_nuke_until_utc", "0").map_err(|e| e.to_string())?;
    let _ = db::bump_state_revision();
    crate::local_api::sync_linux_pac_and_guard_on_ab_change(false);
    #[cfg(target_os = "windows")]
    if !crate::profile::is_dev() {
        let _ = crate::platform::windows::guard::guard_ab_released(Some(clean_received));
    }
    Ok(())
}

/// PGJ-2: o aparelho é de um filho no controle parental (o Anti-Burla dele é do responsável).
pub fn is_parental_child_device() -> bool {
    db::get_config("app_mode").is_some_and(|m| m.eq_ignore_ascii_case("PARENTAL"))
        && db::get_config("device_role").is_some_and(|r| r.eq_ignore_ascii_case("CHILD"))
}

/// PGJ-2: desliga o Anti-Burla de um filho no controle parental com a senha do responsável (mesmo limite de
/// tentativas do resto do app). Nuke ativo continua até o fim; fora do controle parental vale só o desafio.
pub fn disable_anti_cheat_with_guardian(password: &str) -> Result<(), String> {
    let state = get_anti_cheat_state();
    if !state.is_active {
        return Ok(());
    }
    if state.mode == "NUKE" {
        return Err(format!(
            "Modo Nuke Ativo! O bloqueio permanecerá até o fim do cronômetro. Restam {} segundos.",
            state.nuke_remaining_seconds
        ));
    }
    if !is_parental_child_device() {
        return Err("A senha do responsável só vale em aparelho de filho no controle parental.".to_string());
    }
    if password.trim().is_empty() {
        return Err("Digite a senha do responsável.".to_string());
    }
    let now = crate::trusted_time::now_secs();
    let check = {
        let conn = db::get_conn().lock();
        crate::sync::auth::check_guardian_password_rate_limited(&conn, password, now)
    };
    match check {
        crate::sync::auth::GuardianPasswordCheck::Valid => {}
        crate::sync::auth::GuardianPasswordCheck::RateLimited { remaining_secs, .. } => {
            return Err(crate::sync::auth::guardian_password_rate_limit_message(remaining_secs));
        }
        crate::sync::auth::GuardianPasswordCheck::Invalid { .. } => {
            let _ = crate::vault::log_tamper_to(
                &crate::profile::data_dir().join("tamper.log"),
                now,
                "unlock_failed",
                "Senha do responsável incorreta ao desligar o Anti-Burla",
            );
            return Err("Senha do responsável incorreta.".to_string());
        }
    }
    if crate::vault::read_published_state().is_some() {
        vault_command("unlock-guardian", password)?;
    }
    db::set_config("anti_cheat_mode", "OFF").map_err(|e| e.to_string())?;
    db::set_config("anti_cheat_nuke_until_utc", "0").map_err(|e| e.to_string())?;
    let _ = db::bump_state_revision();
    crate::local_api::sync_linux_pac_and_guard_on_ab_change(false);
    #[cfg(target_os = "windows")]
    if !crate::profile::is_dev() {
        let _ = crate::platform::windows::guard::guard_ab_released_by_guardian(password);
    }
    Ok(())
}

/// PGJ-2: regra do Guard W para aceitar `AbReleased` (estado em cache `active_mode`: None = inativo).
pub fn guard_ab_release_auth(
    active_mode: Option<&str>,
    parental_child: bool,
    expected_text: &str,
    typed: Option<&str>,
    guardian_ok: Option<bool>,
) -> Result<(), &'static str> {
    match active_mode {
        None => Ok(()),
        Some("NUKE") => Err("liberação recusada: Modo Nuke ainda está ativo"),
        Some(_) if parental_child => match guardian_ok {
            Some(true) => Ok(()),
            Some(false) => Err("liberação recusada: senha do responsável incorreta"),
            None => Err("liberação recusada: modo parental exige a senha do responsável"),
        },
        Some(_) => {
            if guardian_ok.is_some() {
                return Err("liberação recusada: senha do responsável só vale em aparelho de filho");
            }
            let clean = typed.unwrap_or("").trim();
            let ok = !clean.is_empty()
                && crate::i18n::variants(expected_text).iter().any(|v| v.trim() == clean);
            if ok { Ok(()) } else { Err("liberação recusada: texto do desafio incorreto") }
        }
    }
}

pub const VAULT_BINARY: &str = "/usr/local/lib/chronos/chronos_vault";

fn unlock_through_vault(text: &str) -> Result<(), String> {
    vault_command("unlock", text)
}

fn vault_command(cmd: &str, text: &str) -> Result<(), String> {
    use std::io::Write;
    if !std::path::Path::new(VAULT_BINARY).exists() {
        return Ok(());
    }
    let db_path = db::get_conn().lock().path().map(str::to_string).unwrap_or_default();
    let user = crate::vault::current_user();
    let mut child = std::process::Command::new("pkexec")
        .args([VAULT_BINARY, cmd, "--user", &user, "--db", &db_path])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("Falha ao falar com o cofre do Chronos: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() { "O cofre do Chronos recusou o desbloqueio.".to_string() } else { err })
    }
}

pub fn debug_disable_anti_cheat() -> Result<(), String> {
    db::set_config("anti_cheat_mode", "OFF").map_err(|e| e.to_string())?;
    db::set_config("anti_cheat_nuke_until_utc", "0").map_err(|e| e.to_string())?;
    let _ = db::bump_state_revision();
    Ok(())
}

pub fn enforce_anti_cheat_watchdog() {
    if db::try_get_conn().is_none() {
        return;
    }
    if db::get_config("anti_cheat_mode").as_deref() == Some("NUKE") {
        let now = crate::trusted_time::now_secs();
        let nuke_until = db::get_config("anti_cheat_nuke_until_utc")
            .and_then(|s| s.trim().parse::<i64>().ok())
            .unwrap_or(0);
        if now >= nuke_until {
            let _ = db::set_config("anti_cheat_mode", "OFF");
            let _ = db::set_config("anti_cheat_nuke_until_utc", "0");
            let _ = db::bump_state_revision();
            crate::local_api::sync_linux_pac_and_guard_on_ab_change(false);
            #[cfg(target_os = "windows")]
            if !crate::profile::is_dev() {
                let _ = crate::platform::windows::guard::guard_ab_released(None);
            }
            return;
        }
    }

    let state = get_anti_cheat_state();
    if !state.is_active {
        return;
    }

    if let Ok(home) = std::env::var("HOME") {
        let config_root = std::path::PathBuf::from(&home).join(".config");
        if let Ok(entries) = std::fs::read_dir(config_root) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.join("Default/Preferences").exists() {
                    let dir_path = p.join("External Extensions");
                    let _ = std::fs::create_dir_all(&dir_path);
                }
            }
        }
    }
}

/// Reapplies Anti-Burla state to local `chronos.db` when the Windows guard service reports
/// an active cached mode that is missing or downgraded in `chronos.db`.
pub fn reapply_anti_cheat_from_guard_payload(
    anti_cheat_active: bool,
    mode: Option<&str>,
    nuke_until_utc: Option<i64>,
    reapply_required: bool,
    now_utc: i64,
) -> Result<bool, String> {
    if !anti_cheat_active || !reapply_required {
        return Ok(false);
    }
    let normalized = mode.unwrap_or("CHALLENGE").trim().to_ascii_uppercase();
    if normalized == "NUKE" {
        let Some(until) = nuke_until_utc.filter(|&u| u > now_utc) else {
            return Ok(false);
        };
        db::set_config("anti_cheat_mode", "NUKE").map_err(|e| e.to_string())?;
        db::set_config("anti_cheat_nuke_until_utc", &until.to_string())
            .map_err(|e| e.to_string())?;
    } else {
        if db::get_config(CURRENT_CHALLENGE_KEY)
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
        {
            db::set_config(CURRENT_CHALLENGE_KEY, &draw_challenge_text())
                .map_err(|e| e.to_string())?;
        }
        db::set_config("anti_cheat_mode", "CHALLENGE").map_err(|e| e.to_string())?;
        db::set_config("anti_cheat_nuke_until_utc", "0").map_err(|e| e.to_string())?;
    }
    crate::adult::relock_guest_mode();
    enforce_anti_cheat_watchdog();
    let _ = db::bump_state_revision();
    Ok(true)
}

/// Queries the Windows guard service over the named pipe and reapplies Anti-Burla into
/// `chronos.db` if the guard cache says Anti-Burla is active while `chronos.db` was reset/edited.
pub fn sync_anti_cheat_with_windows_guard() -> bool {
    #[cfg(target_os = "windows")]
    {
        if crate::profile::is_dev() || db::try_get_conn().is_none() {
            return false;
        }
        let Ok(status) = crate::platform::windows::guard::guard_status() else {
            return false;
        };
        let now_utc = crate::trusted_time::system_now_secs();
        matches!(
            reapply_anti_cheat_from_guard_payload(
                status.anti_cheat_active,
                status.anti_cheat_mode.as_deref(),
                status.anti_cheat_nuke_until_utc,
                status.anti_cheat_reapply_required,
                now_utc,
            ),
            Ok(true)
        )
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

fn resolve_browser_window_address_live(active_details: &crate::detector::ActiveWindowDetails) -> Option<String> {
    let focused_addr = crate::platform::current()
        .active_window()
        .focused_window()
        .ok()
        .flatten()
        .filter(|w| {
            !w.address.trim().is_empty()
                && (active_details.pid == 0 || w.pid == active_details.pid)
        })
        .map(|w| w.address);
    if focused_addr.is_some() {
        return focused_addr;
    }
    ActivityDetector::get_all_windows_info()
        .into_iter()
        .find(|w| active_details.pid > 0 && w.pid == active_details.pid && w.is_browser())
        .map(|w| w.address)
}

pub fn tick_auto() -> Option<TickState> {
    enforce_anti_cheat_watchdog();
    let _ = crate::launchers::detect_and_enforce_launcher_filters();
    crate::filter_guard::enforce_desktop_tick();
    let now_for_hooks = crate::trusted_time::now_secs();
    crate::dnd::sync_focus_dnd(crate::pomodoro::is_focus_active(now_for_hooks));

    let adult_enabled = crate::adult::settings().enabled;
    let active_details = ActivityDetector::get_active_window_details();
    let (browser_url_lower, browser_title_lower) = if active_details.is_browser {
        ActivityDetector::get_active_browser_context(&active_details)
    } else {
        (String::new(), String::new())
    };
    let ext_reports = crate::local_api::extension_reports();

    tick_auto_with(
        &active_details,
        &browser_url_lower,
        &browser_title_lower,
        adult_enabled,
        &ext_reports,
        &crate::adult::check,
        &resolve_browser_window_address_live,
        &|addr, url| {
            crate::platform::current()
                .active_window()
                .navigate_active_tab_by_address(addr, url)
                .unwrap_or(false)
        },
        &|addr| {
            let (reason, caller) =
                current_close_debug_context("regra_ou_+18", "engine::tick_auto");
            close_active_tab_by_address_logged(
                crate::platform::current().active_window(),
                addr,
                &reason,
                &caller,
            )
            .unwrap_or(false)
        },
        &|addr| {
            let _ = crate::platform::current()
                .active_window()
                .minimize_window_by_address(addr);
        },
        &|site, reason, rule_id| {
            crate::screen_guard::publish_site_block(site, reason, rule_id);
        },
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn tick_auto_with(
    active_details: &crate::detector::ActiveWindowDetails,
    browser_url_lower: &str,
    browser_title_lower: &str,
    adult_enabled: bool,
    ext_reports: &[(String, String, i64)],
    adult_check: &dyn Fn(&str, &str) -> Option<crate::adult::AdultHit>,
    resolve_browser_addr: &dyn Fn(&crate::detector::ActiveWindowDetails) -> Option<String>,
    navigate_tab: &dyn Fn(&str, &str) -> bool,
    close_tab: &dyn Fn(&str) -> bool,
    minimize_window: &dyn Fn(&str),
    publish_block: &dyn Fn(&str, &str, &str),
) -> Option<TickState> {
    let all_windows_info = ActivityDetector::get_all_windows_info();
    // VISIBLE-COUNT: navegadores visíveis sem foco também gastam a cota dos sites.
    let visible_ctxs = ActivityDetector::visible_unfocused_browser_ctxs(active_details);
    tick_auto_with_env(
        crate::trusted_time::now_secs(),
        active_details,
        browser_url_lower,
        browser_title_lower,
        &all_windows_info,
        &visible_ctxs,
        adult_enabled,
        ext_reports,
        adult_check,
        resolve_browser_addr,
        navigate_tab,
        close_tab,
        minimize_window,
        publish_block,
        &|pats| ActivityDetector::is_media_playing_for_patterns(pats),
        &|pat| ActivityDetector::is_media_playing_in_background(pat),
        &|eid| tick_entity(eid),
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn tick_auto_with_env(
    now: i64,
    active_details: &crate::detector::ActiveWindowDetails,
    browser_url_lower: &str,
    browser_title_lower: &str,
    all_windows_info: &[crate::detector::WindowInfo],
    visible_ctxs: &[VisibleBrowserCtx],
    adult_enabled: bool,
    ext_reports: &[(String, String, i64)],
    adult_check: &dyn Fn(&str, &str) -> Option<crate::adult::AdultHit>,
    resolve_browser_addr: &dyn Fn(&crate::detector::ActiveWindowDetails) -> Option<String>,
    navigate_tab: &dyn Fn(&str, &str) -> bool,
    close_tab: &dyn Fn(&str) -> bool,
    minimize_window: &dyn Fn(&str),
    publish_block: &dyn Fn(&str, &str, &str),
    media_for_patterns: &dyn Fn(&[String]) -> (bool, Option<String>),
    media_in_bg: &dyn Fn(&str) -> (bool, Option<String>),
    tick_entity_fn: &dyn Fn(&str) -> Option<TickState>,
) -> Option<TickState> {
    let _tick_debug_guard = TickDebugGuard::enter_auto(active_details, browser_url_lower, browser_title_lower);
    let (all_rules, day_of_week, cur_h, cur_m, has_db) = if let Some(conn_mutex) = db::try_get_conn() {
        let _ = crate::locked_tz::locked_tz();
        let _ = crate::locked_tz::check_and_handle_system_tz_change(now);
        let conn = conn_mutex.lock();
        check_disk_free_space_at(&conn, now);
        let lt = crate::locked_tz::local_time_info_for_conn(&conn, now);
        let (dow, h, m) = (lt.dow, lt.cur_h, lt.cur_m);

        let mut stmt = match conn.prepare("SELECT entity_id, display_name, COALESCE(target_type, 'APP'), COALESCE(pattern, ''), schedule_json, icon FROM rules ORDER BY display_name ASC") {
            Ok(s) => s,
            Err(_) => {
                return Some(TickState {
                    entity_id: "idle".to_string(),
                    display_name: "Detecção Automática".to_string(),
                    remaining_seconds: 0,
                    daily_quota_seconds: 0,
                    consumed_seconds: 0,
                    is_active_now: false,
                    is_background_playback: false,
                    is_blocked: false,
                    detected_activity_label: "Aguardando cadastro de regras".to_string(),
                    detected_target_name: None,
                    ratchet_locked_until_utc: None,
                    emergency_tokens_remaining: 2,
                    leisure_locked_until_utc: 0,
                    target_type: "NONE".to_string(),
                    is_weekend: false,
                    weekend_quota_seconds: None,
                    active_sessions_json: "[]".to_string(),
                });
            }
        };
        let rows = match stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<String>>(5)?,
            ))
        }) {
            Ok(mapped) => mapped
                .filter_map(Result::ok)
                .filter(|(eid, ..)| crate::sync::merge::is_rule_active_on_local_device(&conn, eid))
                .collect::<Vec<_>>(),
            Err(_) => Vec::new(),
        };
        (rows, dow, h, m, true)
    } else if let Some(snap) = crate::rules_snapshot::loaded_rules_snapshot() {
        let lt = crate::rules_snapshot::local_time_info(now);
        let rows = snap
            .rules
            .into_iter()
            .map(|r| (r.entity_id, r.display_name, r.target_type, r.pattern, r.schedule_json, r.icon))
            .collect::<Vec<_>>();
        (rows, lt.dow, lt.cur_h, lt.cur_m, false)
    } else {
        return None;
    };

    // ADULT-W-REL-2: roda ANTES do retorno cedo de `all_rules.is_empty()`, pois o filtro +18
    // vale mesmo sem nenhuma regra cadastrada no banco.
    enforce_native_adult_for_browser_with(
        active_details,
        browser_url_lower,
        browser_title_lower,
        adult_enabled,
        ext_reports,
        adult_check,
        resolve_browser_addr,
        navigate_tab,
        close_tab,
        minimize_window,
        publish_block,
    );

    if all_rules.is_empty() {
        return Some(TickState {
            entity_id: "idle".to_string(),
            display_name: "Detecção Automática".to_string(),
            remaining_seconds: 0,
            daily_quota_seconds: 0,
            consumed_seconds: 0,
            is_active_now: false,
            is_background_playback: false,
            is_blocked: false,
            detected_activity_label: "Nenhuma regra de bloqueio criada".to_string(),
            detected_target_name: None,
            ratchet_locked_until_utc: None,
            emergency_tokens_remaining: if has_db { 2 } else { 0 },
            leisure_locked_until_utc: 0,
            target_type: "NONE".to_string(),
            is_weekend: false,
            weekend_quota_seconds: None,
            active_sessions_json: "[]".to_string(),
        });
    }

    let win_lower = active_details.title.to_lowercase();

    let mut active_entities: Vec<(String, Option<String>, Option<String>)> = Vec::new();

    // 1. Varre todas as regras cadastradas procurando quais sessões/grupos estão ativos agora
    for (entity_id, display_name, target_type, pattern, sched_opt, icon_opt) in &all_rules {
        let (is_active_day, _is_blocked_by_window) =
            evaluate_schedule_window(sched_opt.as_deref(), cur_h, cur_m, day_of_week);
        if !is_active_day {
            continue;
        }

        let mut is_active = false;
        match target_type.as_str() {
            "GROUP" => {
                let (apps, sites) = parse_group_pattern_with_keywords(pattern);
                for app in &apps {
                    if evaluate_app_target_activity(app, active_details, &win_lower, all_windows_info).is_some() {
                        is_active = true;
                        break;
                    }
                }
                if !is_active {
                    let app_names: Vec<String> = apps.iter().map(|a| a.name.clone()).collect();
                    let (has_app_media, _) = media_for_patterns(&app_names);
                    if has_app_media {
                        is_active = true;
                    }
                }
                if !is_active {
                    for d in &sites {
                        if matches_site_or_keyword(d, &win_lower, browser_url_lower, browser_title_lower) {
                            is_active = true;
                            break;
                        }
                    }
                }
                if !is_active && first_item_in_visible_ctxs(&sites, visible_ctxs).is_some() {
                    is_active = true;
                }
                if !is_active && !sites.is_empty() {
                    let (has_media, _) = media_for_patterns(&sites);
                    if has_media {
                        is_active = true;
                    }
                }
            }
            "SITE_GROUP" | "KEYWORD" | "SITE" => {
                let raw_items: Vec<String> = if pattern.is_empty() {
                    vec![entity_id.to_string()]
                } else if pattern.trim().starts_with('{') {
                    parse_group_pattern(&pattern).1
                } else {
                    pattern
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect()
                };
                let items = crate::self_guard::without_chronos(raw_items);
                for item in &items {
                    if matches_site_or_keyword(item, &win_lower, browser_url_lower, browser_title_lower) {
                        is_active = true;
                        break;
                    }
                }
                if !is_active && first_item_in_visible_ctxs(&items, visible_ctxs).is_some() {
                    is_active = true;
                }
                if !is_active && !items.is_empty() {
                    let (has_media, _) = media_for_patterns(&items);
                    if has_media {
                        is_active = true;
                    }
                }
            }
            _ => {
                let target = if pattern.is_empty() { entity_id.as_str() } else { pattern.as_str() };
                if !crate::self_guard::is_chronos_target(target) {
                    let app = AppTarget {
                        name: display_name.clone(),
                        exec: target.to_string(),
                    };
                    if evaluate_app_target_activity(&app, active_details, &win_lower, all_windows_info).is_some()
                        || media_in_bg(&target.to_lowercase()).0
                    {
                        is_active = true;
                    }
                }
            }
        }

        if is_active {
            active_entities.push((entity_id.clone(), sched_opt.clone(), icon_opt.clone()));
        }
    }

    TICK_DEBUG_CTX.with(|cell| {
        if let Some(state) = cell.borrow_mut().as_mut() {
            state.matched_rules = active_entities.iter().map(|(eid, _, _)| eid.clone()).collect();
        }
    });

    // Mark inactive rules as non-counted for this second so switching between rules
    // for 1-2 s does not let `should_extend_interval` bridge and charge the idle gap.
    {
        let mut nc = LAST_NONCOUNTED.lock();
        for (eid, _, _, _, _, _) in &all_rules {
            if !active_entities.iter().any(|(a, _, _)| a == eid) {
                nc.insert(eid.clone(), now);
            }
        }
    }

    if !active_entities.is_empty() {
        let mut active_ticks: Vec<TickState> = Vec::new();
        let mut session_items: Vec<ActiveSessionItem> = Vec::new();

        for (eid, sched_opt, icon_opt) in &active_entities {
            let te = tick_entity_fn(eid);
            if let Some(t) = te {
                let (notify_mode, notify_interval_mins, notify_remaining_mins) =
                    parse_notification_settings(sched_opt.as_deref());
                session_items.push(ActiveSessionItem {
                    entity_id: t.entity_id.clone(),
                    display_name: t.display_name.clone(),
                    remaining_seconds: t.remaining_seconds,
                    daily_quota_seconds: t.daily_quota_seconds,
                    consumed_seconds: t.consumed_seconds,
                    is_blocked: t.is_blocked,
                    target_type: t.target_type.clone(),
                    detected_activity_label: t.detected_activity_label.clone(),
                    detected_target_name: t.detected_target_name.clone(),
                    notify_mode,
                    notify_interval_mins,
                    notify_remaining_mins,
                    icon: icon_opt.clone(),
                });
                active_ticks.push(t);
            }
        }

        if !active_ticks.is_empty() {
            let _ = crate::reminders::evaluate_active_rules_at(now);
            *LAST_ACTIVE_ENTITY.lock() = Some(active_entities[0].0.clone());
            let mut primary = active_ticks[0].clone();
            primary.active_sessions_json = serde_json::to_string(&session_items).unwrap_or_else(|_| "[]".to_string());
            return Some(primary);
        }
    }

    // Se nenhuma distração ativa agora, exibe a última utilizada ou a primeira regra cadastrada
    let fallback = {
        let last = LAST_ACTIVE_ENTITY.lock();
        last.clone().unwrap_or_else(|| all_rules[0].0.clone())
    };

    if let Some(mut tick) = tick_entity_fn(&fallback) {
        tick.is_active_now = false;
        tick.active_sessions_json = "[]".to_string();
        return Some(tick);
    }

    if let Some(mut tick) = tick_entity_fn(&all_rules[0].0) {
        tick.is_active_now = false;
        tick.active_sessions_json = "[]".to_string();
        return Some(tick);
    }

    Some(TickState {
        entity_id: "idle".to_string(),
        display_name: "Detecção Automática".to_string(),
        remaining_seconds: 0,
        daily_quota_seconds: 0,
        consumed_seconds: 0,
        is_active_now: false,
        is_background_playback: false,
        is_blocked: false,
        detected_activity_label: "Nenhuma distração ativa no momento".to_string(),
        detected_target_name: None,
        ratchet_locked_until_utc: None,
        emergency_tokens_remaining: if has_db { 2 } else { 0 },
        leisure_locked_until_utc: 0,
        target_type: "NONE".to_string(),
        is_weekend: false,
        weekend_quota_seconds: None,
        active_sessions_json: "[]".to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detector::{ActiveWindowDetails, WindowInfo};

    /// PGJ-2 (Guard W): regra pura de liberação do estado em cache do guard.
    #[test]
    fn pgj2_guard_release_auth_rule() {
        let exp = "texto";
        // sem Anti-Burla ativo: libera
        assert!(guard_ab_release_auth(None, true, exp, None, None).is_ok());
        // Nuke ativo: nunca
        assert!(guard_ab_release_auth(Some("NUKE"), false, exp, Some("texto"), None).is_err());
        assert!(guard_ab_release_auth(Some("NUKE"), true, exp, None, Some(true)).is_err());
        // filho parental: só senha do responsável conferida
        assert!(guard_ab_release_auth(Some("CHALLENGE"), true, exp, Some("texto"), None).is_err());
        assert!(guard_ab_release_auth(Some("CHALLENGE"), true, exp, None, Some(false)).is_err());
        assert!(guard_ab_release_auth(Some("CHALLENGE"), true, exp, None, Some(true)).is_ok());
        // fora do parental: desafio; senha não serve
        assert!(guard_ab_release_auth(Some("CHALLENGE"), false, exp, Some(" texto "), None).is_ok());
        assert!(guard_ab_release_auth(Some("CHALLENGE"), false, exp, Some("x"), None).is_err());
        assert!(guard_ab_release_auth(Some("CHALLENGE"), false, exp, None, Some(true)).is_err());
        assert!(guard_ab_release_auth(Some("CHALLENGE"), false, exp, Some(""), None).is_err());
    }

    /// PGJ-2: filho no controle parental não desliga o Anti-Burla pelo desafio; só com a senha do responsável.
    #[test]
    fn pgj2_parental_child_disables_ab_only_with_guardian_password() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_pgj2_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        let now = crate::trusted_time::now_secs();
        {
            let conn = db::get_conn().lock();
            let hash = crate::sync::auth::hash_guardian_password("senha-do-pai").unwrap();
            crate::sync::auth::store_guardian_password_hash(&conn, &hash, now).unwrap();
        }
        db::set_config("app_mode", "PARENTAL").unwrap();
        db::set_config("device_role", "CHILD").unwrap();
        db::set_config("anti_cheat_mode", "CHALLENGE").unwrap();
        let text = current_challenge_text();
        assert!(disable_anti_cheat(&text).is_err(), "desafio do filho recusado");
        assert!(get_anti_cheat_state().is_active);
        assert!(disable_anti_cheat_with_guardian("errada").is_err());
        assert!(disable_anti_cheat_with_guardian("").is_err());
        assert!(get_anti_cheat_state().is_active);
        disable_anti_cheat_with_guardian("senha-do-pai").expect("senha do responsável desliga");
        assert!(!get_anti_cheat_state().is_active);

        // Nuke: nem a senha do responsável encerra antes da hora.
        db::set_config("anti_cheat_mode", "NUKE").unwrap();
        db::set_config("anti_cheat_nuke_until_utc", &(now + 3600).to_string()).unwrap();
        assert!(disable_anti_cheat_with_guardian("senha-do-pai").is_err());
        assert!(get_anti_cheat_state().is_active);

        // Fora do controle parental: o desafio vale e a senha não.
        db::set_config("app_mode", "SELF_CONTROL").unwrap();
        db::set_config("device_role", "").unwrap();
        db::set_config("anti_cheat_mode", "CHALLENGE").unwrap();
        db::set_config("anti_cheat_nuke_until_utc", "0").unwrap();
        assert!(disable_anti_cheat_with_guardian("senha-do-pai").is_err());
        disable_anti_cheat(&current_challenge_text()).expect("desafio desliga fora do parental");
        let _ = std::fs::remove_file(&db_file);
    }

    #[test]
    fn challenge_text_pool_custom_texts_and_anti_cheat_lock() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_challenge_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");

        assert!(set_custom_challenge_texts(vec!["curto".into()]).is_err(), "too short");
        // Strength check (on by default) refuses easy texts.
        assert!(set_custom_challenge_texts(vec!["x".repeat(MIN_CUSTOM_CHALLENGE_LEN)]).is_err(), "easy text refused");
        assert!(!challenge_text_issues(&"abc def ".repeat(30)).is_empty());
        assert!(!challenge_text_issues(&format!("{} asdfgh", BUILTIN_CHALLENGE_TEXTS[1])).is_empty());
        for t in BUILTIN_CHALLENGE_TEXTS {
            assert!(challenge_text_issues(t).is_empty(), "built-in text passes: {:?}", challenge_text_issues(t));
        }
        set_challenge_strength_check(false).unwrap();
        let mine = "x".repeat(MIN_CUSTOM_CHALLENGE_LEN);
        set_custom_challenge_texts(vec![mine.clone(), "  ".into(), mine.clone()]).unwrap();
        assert_eq!(custom_challenge_texts(), vec![mine.clone()]);

        // Custom texts replace the built-in ones.
        let mine2 = "y".repeat(MIN_CUSTOM_CHALLENGE_LEN);
        set_custom_challenge_texts(vec![mine.clone(), mine2.clone()]).unwrap();
        assert_eq!(challenge_pool(&serde_json::to_string(&[&mine, &mine2]).unwrap()), vec![mine.clone(), mine2.clone()]);
        assert_eq!(challenge_pool("[]").len(), BUILTIN_CHALLENGE_TEXTS.len(), "no custom texts: built-ins");

        enable_anti_cheat("CHALLENGE", None).unwrap();
        let first = current_challenge_text();
        assert!(first == mine || first == mine2, "only custom texts are drawn");
        redraw_challenge_text().unwrap();
        assert_ne!(current_challenge_text(), first, "closing the challenge draws another text");
        let drawn = current_challenge_text();
        assert!(drawn == mine || drawn == mine2);
        assert_eq!(get_anti_cheat_state().challenge_text, drawn);
        assert!(set_custom_challenge_texts(vec![]).is_err(), "locked while active");

        // Anti-cheat: existing rule can be renamed or tightened, never loosened.
        let pat = r#"{"apps":[{"name":"A","exec":"a"}],"sites":[]}"#;
        save_rule("g1", "Grupo", 600, "QUOTA", "GROUP", pat, None, None).unwrap(); // new rule ok
        save_rule("g1", "Novo nome", 600, "QUOTA", "GROUP", r#"{"sites":[],"apps":[{"exec":"a","name":"A"}]}"#, None, None)
            .expect("rename (same pattern, other key order)");
        save_rule("g1", "Novo nome", 300, "QUOTA", "GROUP", pat, None, None)
            .expect("tightening quota allowed under anti-cheat");
        assert!(save_rule("g1", "Novo nome", 600, "QUOTA", "GROUP", pat, None, None).is_err(), "raising quota locked");
        assert!(save_rule("g1", "Novo nome", 300, "QUOTA", "GROUP", r#"{"apps":[],"sites":[]}"#, None, None).is_err(), "removing items locked");
        assert!(save_rule("g1", "Novo nome", 300, "QUOTA", "GROUP", pat, None, Some(r#"{"days":[1,2,3,4,5]}"#)).is_err(), "removing days locked");
        assert!(disable_anti_cheat("errado").is_err());
        disable_anti_cheat(&drawn).unwrap();
        assert!(!get_anti_cheat_state().is_active);

        // Reapply from guard payload restores CHALLENGE (and preserves/draws challenge text) and unexpired NUKE.
        assert!(reapply_anti_cheat_from_guard_payload(true, Some("CHALLENGE"), None, true, 1_000).unwrap());
        assert!(get_anti_cheat_state().is_active);
        assert_eq!(get_anti_cheat_state().mode, "CHALLENGE");
        assert!(!current_challenge_text().trim().is_empty());

        let future_nuke = crate::trusted_time::now_secs() + 3600;
        assert!(reapply_anti_cheat_from_guard_payload(true, Some("NUKE"), Some(future_nuke), true, 1_000).unwrap());
        assert!(get_anti_cheat_state().is_active);
        assert_eq!(get_anti_cheat_state().mode, "NUKE");

        // Expired NUKE in DB is cleaned up to OFF on watchdog tick.
        db::set_config("anti_cheat_nuke_until_utc", "1").unwrap();
        enforce_anti_cheat_watchdog();
        assert!(!get_anti_cheat_state().is_active);
        assert_eq!(db::get_config("anti_cheat_mode").as_deref(), Some("OFF"));

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn exempt_gap_is_not_bridged_by_next_counted_tick() {
        // counted until 100, next counted at 101: extend
        assert!(should_extend_interval(100, 101, None));
        // jitter: one skipped second still extends
        assert!(should_extend_interval(100, 102, None));
        // exempt at 101, counted again at 102: new interval (101 not charged)
        assert!(!should_extend_interval(100, 102, Some(101)));
        // old exempt second before the interval end does not matter
        assert!(should_extend_interval(100, 101, Some(90)));
        // stale interval
        assert!(!should_extend_interval(100, 105, None));
    }

    #[test]
    fn normalize_desktop_exec_preserves_steam_game_uri() {
        assert_eq!(
            normalize_desktop_exec("steam steam://rungameid/730"),
            Some("steam://rungameid/730".to_string())
        );
        assert_eq!(
            normalize_desktop_exec("steam -applaunch 1245620 %U"),
            Some("steam://rungameid/1245620".to_string())
        );
        assert_eq!(
            normalize_desktop_exec("/usr/bin/steam %U"),
            Some("steam".to_string())
        );
        assert_eq!(
            normalize_desktop_exec(
                "/home/dwu/.local/share/chronos/bin/chronos-launcher-env /usr/bin/steam %U"
            ),
            Some("steam".to_string())
        );
        assert_eq!(
            normalize_desktop_exec("env LUTRIS_SKIP_INIT=1 lutris lutris:rungameid/42"),
            Some("lutris:rungameid/42".to_string())
        );
    }

    #[test]
    fn launcher_hosted_game_does_not_match_steam_client_window() {
        let game = AppTarget {
            name: "Counter-Strike 2".to_string(),
            exec: "steam".to_string(),
        };
        assert!(game.is_launcher());
        assert!(game.is_launcher_hosted_game());

        let steam_launcher = AppTarget {
            name: "Steam".to_string(),
            exec: "steam".to_string(),
        };
        assert!(steam_launcher.is_launcher());
        assert!(!steam_launcher.is_launcher_hosted_game());

        let active_steam = ActiveWindowDetails {
            class: "steam".to_string(),
            initial_class: "steam".to_string(),
            title: "Steam".to_string(),
            pid: 1000,
            is_browser: false,
        };
        let steam_win = WindowInfo {
            address: "0x1".to_string(),
            class: "steam".to_string(),
            initial_class: "steam".to_string(),
            title: "Steam".to_string(),
            pid: 1000,
        };

        // Abrir apenas a Steam NÃO deve contar tempo nem disparar atividade para jogo Steam!
        assert_eq!(
            evaluate_app_target_activity(&game, &active_steam, "steam", &[steam_win.clone()]),
            None
        );

        // Quando a própria Steam foi adicionada explicitamente ao grupo, ela DEVE ser detectada.
        assert!(
            evaluate_app_target_activity(&steam_launcher, &active_steam, "steam", &[steam_win])
                .is_some()
        );

        // Quando a janela real do jogo abre (`steam_app_730`), o jogo É detectado.
        let cs_game = AppTarget {
            name: "Counter-Strike 2".to_string(),
            exec: "steam://rungameid/730".to_string(),
        };
        let cs_win = WindowInfo {
            address: "0x2".to_string(),
            class: "steam_app_730".to_string(),
            initial_class: "steam_app_730".to_string(),
            title: "Counter-Strike 2".to_string(),
            pid: 2000,
        };
        assert!(
            evaluate_app_target_activity(&cs_game, &active_steam, "steam", &[cs_win]).is_some()
        );
    }

    #[test]
    fn undo_delete_rule_restores_rule_and_usage_intervals() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_undo_rule_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");

        let sched = r#"{"days":[1,2,3]}"#;
        save_rule("r_undo", "YouTube", 1800, "SELF_CONTROL", "SITE", "youtube.com", Some(3600), Some(sched)).unwrap();
        assert!(activate_ratchet_lock("r_undo", 12));

        let now = crate::trusted_time::now_secs();
        {
            let conn = db::get_conn().lock();
            conn.execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                 VALUES ('iv1', 'r_undo', 'dev1', ?1, ?2, 0)",
                (now - 500, now - 200),
            ).unwrap();
            conn.execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                 VALUES ('iv2', 'r_undo', 'dev1', ?1, ?2, 1)",
                (now - 150, now - 30),
            ).unwrap();
        }

        let sum_usage = || -> i64 {
            let conn = db::get_conn().lock();
            conn.query_row(
                "SELECT COALESCE(SUM(ended_at_utc - started_at_utc), 0) FROM usage_intervals WHERE entity_id = 'r_undo'",
                [],
                |r| r.get(0),
            ).unwrap()
        };
        assert_eq!(sum_usage(), 420);

        let before = get_all_rules().into_iter().find(|r| r.entity_id == "r_undo").unwrap();
        assert!(delete_rule("r_undo").is_err(), "ratchet-locked rule cannot be deleted via delete_rule");
        db::delete_rule_with_trash("r_undo").unwrap();
        assert!(get_all_rules().iter().all(|r| r.entity_id != "r_undo"));
        assert_eq!(sum_usage(), 0);

        restore_deleted_rule("r_undo").unwrap();
        let after = get_all_rules().into_iter().find(|r| r.entity_id == "r_undo").unwrap();
        assert_eq!(after.display_name, before.display_name);
        assert_eq!(after.daily_quota_seconds, 1800);
        assert_eq!(after.weekend_quota_seconds, Some(3600));
        assert_eq!(after.schedule_json.as_deref(), Some(sched));
        assert_eq!(after.ratchet_locked_until_utc, before.ratchet_locked_until_utc);
        assert_eq!(sum_usage(), 420);

        // Consumed trash entry cannot be restored twice
        assert!(restore_deleted_rule("r_undo").is_err());

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn undo_delete_fails_after_10_seconds() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_undo_exp_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");

        save_rule("r_exp", "Expired", 600, "SELF_CONTROL", "APP", "discord", None, None).unwrap();
        delete_rule("r_exp").unwrap();

        {
            let conn = db::get_conn().lock();
            conn.execute(
                "UPDATE deleted_trash SET deleted_at_utc = deleted_at_utc - 11 WHERE kind = 'rule' AND id = 'r_exp'",
                [],
            ).unwrap();
        }

        assert!(restore_deleted_rule("r_exp").is_err());
        assert!(get_all_rules().iter().all(|r| r.entity_id != "r_exp"));

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn undo_delete_refuses_when_id_recreated() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_undo_dup_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");

        save_rule("r_dup", "Original", 1800, "SELF_CONTROL", "SITE", "reddit.com", None, None).unwrap();
        delete_rule("r_dup").unwrap();

        save_rule("r_dup", "Recreated", 900, "SELF_CONTROL", "SITE", "x.com", None, None).unwrap();
        assert!(restore_deleted_rule("r_dup").is_err());

        let current = get_all_rules().into_iter().find(|r| r.entity_id == "r_dup").unwrap();
        assert_eq!(current.display_name, "Recreated");
        assert_eq!(current.daily_quota_seconds, 900);
        assert_eq!(current.pattern, "x.com");

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn undo_delete_whitelist_group_round_trip_cleanup_and_anticheat() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_undo_wl_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");

        let items = r#"{"apps":[{"name":"Obsidian","exec":"obsidian"}],"sites":["docs.rs"]}"#;
        db::save_whitelist_group("wl_undo", "Estudos", items).unwrap();
        let before = db::get_all_whitelist_groups().into_iter().find(|g| g.group_id == "wl_undo").unwrap();

        db::delete_whitelist_group("wl_undo").unwrap();
        assert!(db::get_all_whitelist_groups().iter().all(|g| g.group_id != "wl_undo"));

        restore_deleted_whitelist_group("wl_undo").unwrap();
        let after = db::get_all_whitelist_groups().into_iter().find(|g| g.group_id == "wl_undo").unwrap();
        assert_eq!(after.display_name, before.display_name);
        assert_eq!(after.items, before.items);
        assert_eq!(after.created_at_utc, before.created_at_utc);

        // Stale trash (> 1 h) is cleaned up on the next deletion
        let now = crate::trusted_time::now_secs();
        {
            let conn = db::get_conn().lock();
            conn.execute(
                "INSERT INTO deleted_trash (kind, id, payload_json, deleted_at_utc) VALUES ('rule', 'stale_id', '{}', ?1)",
                [now - 3601],
            ).unwrap();
        }
        db::save_whitelist_group("wl_other", "Temp", "a.com").unwrap();
        db::delete_whitelist_group("wl_other").unwrap();
        {
            let conn = db::get_conn().lock();
            let stale_exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM deleted_trash WHERE id = 'stale_id')",
                [],
                |r| r.get(0),
            ).unwrap();
            assert!(!stale_exists, "stale trash entry older than 1h should be purged on next delete");
        }

        // Anti-Burla: delete_rule is refused, restore_deleted_rule is still allowed
        save_rule("r_ac", "Focus Target", 600, "SELF_CONTROL", "SITE", "twitch.tv", None, None).unwrap();
        delete_rule("r_ac").unwrap();
        enable_anti_cheat("CHALLENGE", None).unwrap();
        assert!(delete_rule("r_ac").is_err());
        restore_deleted_rule("r_ac").unwrap();
        assert!(get_all_rules().iter().any(|r| r.entity_id == "r_ac"));
        assert!(delete_rule("r_ac").is_err(), "cannot delete rule while anti-cheat is active");
        debug_disable_anti_cheat().unwrap();

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn usage_tick_sum_equals_n_seconds_and_ignores_same_second_duplicate_calls() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_usage_tick_dup_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");

        save_rule("r_tick", "YouTube", 60, "SELF_CONTROL", "SITE", "youtube.com", None, None).unwrap();
        LAST_NONCOUNTED.lock().remove("r_tick");

        let base = 86_400 * 20_000 + 100; // cleanly inside a UTC day
        let conn = db::get_conn().lock();
        let mut displayed_remaining = Vec::new();
        for sec in 0..10 {
            let now = base + sec;
            let c1 = update_usage_for_tick(&conn, "r_tick", now, true).unwrap();
            // Duplicate call in the same second (e.g. stream restart or concurrent check)
            let c2 = update_usage_for_tick(&conn, "r_tick", now, true).unwrap();
            assert_eq!(c1, sec + 1, "at sec {sec}, first tick must yield {}", sec + 1);
            assert_eq!(c2, c1, "duplicate tick in same second {now} must not increment consumed");
            displayed_remaining.push(60 - c1);
        }

        let db_sum: i64 = conn
            .query_row(
                "SELECT COALESCE(SUM(ended_at_utc - started_at_utc), 0) FROM usage_intervals WHERE entity_id = 'r_tick'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(db_sum, 10, "10 simulated seconds must sum to exactly 10 in usage_intervals");
        assert_eq!(
            displayed_remaining,
            (50..=59).rev().collect::<Vec<i64>>(),
            "displayed remaining time must decrease strictly 1/s"
        );

        drop(conn);
        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn usage_tick_does_not_bridge_inactive_second_or_desync_after_jitter() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_usage_tick_gap_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");

        save_rule("r_gap", "Discord", 60, "SELF_CONTROL", "APP", "discord", None, None).unwrap();
        LAST_NONCOUNTED.lock().remove("r_gap");

        let base = 86_400 * 20_000 + 500;
        let conn = db::get_conn().lock();

        // Active at t=0, inactive at t=1, active at t=2: t=1 must NOT be charged.
        assert_eq!(update_usage_for_tick(&conn, "r_gap", base, true), Some(1));
        assert_eq!(update_usage_for_tick(&conn, "r_gap", base + 1, false), Some(1));
        assert_eq!(update_usage_for_tick(&conn, "r_gap", base + 2, true), Some(2));

        // Unobserved 1s loop jitter (t=2 -> t=4, then t=5): returned consumed must stay
        // exact with DB (2 -> 4 -> 5) instead of returning 3 then jumping by 2 to 5.
        assert_eq!(update_usage_for_tick(&conn, "r_gap", base + 4, true), Some(4));
        assert_eq!(update_usage_for_tick(&conn, "r_gap", base + 5, true), Some(5));

        let db_sum: i64 = conn
            .query_row(
                "SELECT COALESCE(SUM(ended_at_utc - started_at_utc), 0) FROM usage_intervals WHERE entity_id = 'r_gap'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(db_sum, 5);

        drop(conn);
        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn sync1_desktop_tick_records_real_device_id_and_enters_outbox() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_sync1_tick_id_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        db::set_config("device_id", "DEV-WIN-42").unwrap();

        save_rule("focus_grp", "Sessão de Foco", 3600, "SELF_CONTROL", "SITE", "neverssl.com", None, None).unwrap();
        LAST_NONCOUNTED.lock().remove("focus_grp");

        let base = 86_400 * 20_000 + 1000;
        let conn = db::get_conn().lock();
        assert_eq!(update_usage_for_tick(&conn, "focus_grp", base, true), Some(1));
        assert_eq!(update_usage_for_tick(&conn, "focus_grp", base + 1, true), Some(2));

        let (dev_id, synced): (String, i64) = conn
            .query_row(
                "SELECT device_id, synced FROM usage_intervals WHERE entity_id = 'focus_grp'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(dev_id, "DEV-WIN-42", "tick do desktop deve gravar o device_id real, não 'local_device'");
        assert_eq!(synced, 0);

        let keys = crate::sync::keys::DeviceKeys::generate().unwrap();
        let emitted = crate::sync::merge::capture_local_outbox(&conn, &keys, "DEV-WIN-42", base + 2).unwrap();
        assert_eq!(emitted, 2, "regra + intervalo do desktop devem entrar no outbox/diário local");

        let outbox_end: i64 = conn
            .query_row(
                "SELECT last_exported_ended_at_utc FROM sync_outbox_intervals",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(outbox_end, base + 1);

        drop(conn);
        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn sync1_desktop_tick_without_configured_device_id_does_not_break() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_sync1_no_dev_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");

        // Simula estado anterior ao onboarding: sem device_id configurado ao criar regra/tick.
        {
            let conn = db::get_conn().lock();
            conn.execute("DELETE FROM app_config WHERE key = 'device_id'", []).unwrap();
        }
        save_rule("r_nodev", "Site", 600, "SELF_CONTROL", "SITE", "example.com", None, None).unwrap();
        LAST_NONCOUNTED.lock().remove("r_nodev");

        let base = 86_400 * 20_000 + 2000;
        let conn = db::get_conn().lock();
        assert_eq!(update_usage_for_tick(&conn, "r_nodev", base, true), Some(1));

        conn.execute(
            "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('device_id', '', 0)
             ON CONFLICT(key) DO UPDATE SET value = ''",
            [],
        )
        .unwrap();
        assert_eq!(update_usage_for_tick(&conn, "r_nodev", base + 1, true), Some(2));

        let dev_id: String = conn
            .query_row(
                "SELECT device_id FROM usage_intervals WHERE entity_id = 'r_nodev'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(!dev_id.trim().is_empty());
        assert_ne!(dev_id, "local_device");

        drop(conn);
        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn clock_back_repro_freezes_recording_and_leaks_future_intervals() {
        struct ClockGuard;
        impl Drop for ClockGuard {
            fn drop(&mut self) {
                crate::trusted_time::clear_runtime_offset();
            }
        }

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _clock_guard = ClockGuard;
        crate::trusted_time::clear_runtime_offset();

        let db_file = std::env::temp_dir()
            .join(format!("chronos_clock_back_repro_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");

        save_rule(
            "r_clock_back",
            "Notas QA",
            3600,
            "SELF_CONTROL",
            "APP",
            "notepad",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("r_clock_back");

        let sys_now = crate::trusted_time::system_now_secs();
        let anchor_d0 = {
            let conn = db::get_conn().lock();
            let (ds, _, _) = db::local_day_bounds_and_date(&conn, sys_now);
            ds + 12 * 3600
        };

        // 1. Dia D: grava 10 s com relógio falso em anchor_d0.
        crate::trusted_time::set_runtime_offset(anchor_d0 - crate::trusted_time::system_now_secs());
        {
            let conn = db::get_conn().lock();
            for i in 0..10 {
                let c = update_usage_for_tick(&conn, "r_clock_back", anchor_d0 + i, true).unwrap();
                assert_eq!(c, i + 1);
            }
        }

        // 2. Avança relógio +2 dias (D+2) e grava 20 s.
        let anchor_d2 = anchor_d0 + 2 * 86_400;
        crate::trusted_time::set_runtime_offset(anchor_d2 - crate::trusted_time::system_now_secs());
        {
            let conn = db::get_conn().lock();
            for i in 0..20 {
                let c = update_usage_for_tick(&conn, "r_clock_back", anchor_d2 + i, true).unwrap();
                assert_eq!(c, i + 1);
            }
        }

        // 3. Volta relógio ao dia D (anchor_d0 + 100) e tenta gravar mais 5 s.
        let back_ts = anchor_d0 + 100;
        crate::trusted_time::set_runtime_offset(back_ts - crate::trusted_time::system_now_secs());
        let mut after_back = 0;
        {
            let conn = db::get_conn().lock();
            for i in 0..5 {
                after_back = update_usage_for_tick(&conn, "r_clock_back", back_ts + i, true).unwrap();
            }
        }
        crate::trusted_time::set_runtime_offset((back_ts + 4) - crate::trusted_time::system_now_secs());

        let _ = std::fs::remove_file(db_file);
        drop(_clock_guard);
        drop(_lock);
        assert_eq!(
            after_back, 15,
            "sintoma 1 (gravação travada após voltar relógio): esperado 15s, obtido {after_back}s"
        );
    }

    #[test]
    fn clock_back_leaks_future_intervals_into_top_7d_e2() {
        struct ClockGuard;
        impl Drop for ClockGuard {
            fn drop(&mut self) {
                crate::trusted_time::clear_runtime_offset();
            }
        }

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _clock_guard = ClockGuard;
        crate::trusted_time::clear_runtime_offset();

        let db_file = std::env::temp_dir()
            .join(format!("chronos_clock_back_e2_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");

        save_rule(
            "r_clock_back_e2",
            "Notas QA E2",
            3600,
            "SELF_CONTROL",
            "APP",
            "notepad",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("r_clock_back_e2");

        let sys_now = crate::trusted_time::system_now_secs();
        let anchor_d0 = {
            let conn = db::get_conn().lock();
            let (ds, _, _) = db::local_day_bounds_and_date(&conn, sys_now);
            ds + 12 * 3600
        };

        crate::trusted_time::set_runtime_offset(anchor_d0 - crate::trusted_time::system_now_secs());
        {
            let conn = db::get_conn().lock();
            for i in 0..10 {
                let c = update_usage_for_tick(&conn, "r_clock_back_e2", anchor_d0 + i, true).unwrap();
                assert_eq!(c, i + 1);
            }
        }

        let anchor_d2 = anchor_d0 + 2 * 86_400;
        crate::trusted_time::set_runtime_offset(anchor_d2 - crate::trusted_time::system_now_secs());
        {
            let conn = db::get_conn().lock();
            for i in 0..20 {
                let c = update_usage_for_tick(&conn, "r_clock_back_e2", anchor_d2 + i, true).unwrap();
                assert_eq!(c, i + 1);
            }
        }

        let back_ts = anchor_d0 + 100;
        crate::trusted_time::set_runtime_offset(back_ts - crate::trusted_time::system_now_secs());
        let mut after_back = 0;
        {
            let conn = db::get_conn().lock();
            for i in 0..5 {
                after_back = update_usage_for_tick(&conn, "r_clock_back_e2", back_ts + i, true).unwrap();
            }
        }
        crate::trusted_time::set_runtime_offset((back_ts + 4) - crate::trusted_time::system_now_secs());

        let summary = db::get_analytics_summary().unwrap();
        let top_7d = summary
            .top_entities_7d
            .iter()
            .find(|e| e.entity_id == "r_clock_back_e2")
            .map(|e| e.consumed_seconds)
            .unwrap_or(0);
        let site_today = get_all_site_rules_status()
            .into_iter()
            .find(|s| s.entity_id == "r_clock_back_e2")
            .map(|s| s.consumed_seconds)
            .unwrap_or(-1);

        let _ = std::fs::remove_file(db_file);
        drop(_clock_guard);
        drop(_lock);
        assert_eq!(
            top_7d, after_back,
            "sintoma 2 (intervalos futuros D+2 somados em get_analytics_summary.top_entities_7d): top_7d={top_7d}s vs site_today={site_today}s"
        );
    }

    #[test]
    fn clock_back_desktop_same_day_resumes_recording() {
        struct ClockGuard;
        impl Drop for ClockGuard {
            fn drop(&mut self) {
                crate::trusted_time::clear_runtime_offset();
            }
        }

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _clock_guard = ClockGuard;
        crate::trusted_time::clear_runtime_offset();

        let db_file = std::env::temp_dir()
            .join(format!("chronos_clock_back_same_day_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");

        save_rule(
            "r_cb_same_day",
            "Notas QA",
            3600,
            "SELF_CONTROL",
            "APP",
            "notepad",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("r_cb_same_day");

        let sys_now = crate::trusted_time::system_now_secs();
        let (ds, de, anchor_12h) = {
            let conn = db::get_conn().lock();
            let (ds, de, _) = db::local_day_bounds_and_date(&conn, sys_now);
            (ds, de, ds + 12 * 3600)
        };

        // 12:00: grava 10 s
        crate::trusted_time::set_runtime_offset(anchor_12h - crate::trusted_time::system_now_secs());
        {
            let conn = db::get_conn().lock();
            for i in 0..10 {
                let c = update_usage_for_tick(&conn, "r_cb_same_day", anchor_12h + i, true).unwrap();
                assert_eq!(c, i + 1);
            }
        }

        // 13:00: adianta e grava 5 s
        let anchor_13h = anchor_12h + 3600;
        crate::trusted_time::set_runtime_offset(anchor_13h - crate::trusted_time::system_now_secs());
        {
            let conn = db::get_conn().lock();
            for i in 0..5 {
                let c = update_usage_for_tick(&conn, "r_cb_same_day", anchor_13h + i, true).unwrap();
                assert_eq!(c, 10 + i + 1);
            }
        }

        // 12:00:20: volta no mesmo dia e grava 5 s -> total = 20 s
        let back_ts = anchor_12h + 20;
        crate::trusted_time::set_runtime_offset(back_ts - crate::trusted_time::system_now_secs());
        let mut after_back = 0;
        let consumed_day = {
            let conn = db::get_conn().lock();
            for i in 0..5 {
                after_back = update_usage_for_tick(&conn, "r_cb_same_day", back_ts + i, true).unwrap();
            }
            consumed_for_rule_on_conn(&conn, "r_cb_same_day", ds, de)
        };

        let _ = std::fs::remove_file(db_file);
        drop(_clock_guard);
        drop(_lock);
        assert_eq!(after_back, 20);
        assert_eq!(consumed_day, 20);
    }

    #[test]
    fn desktop_tick_same_second_idempotent_and_contiguous_extends_single_row() {
        struct ClockGuard;
        impl Drop for ClockGuard {
            fn drop(&mut self) {
                crate::trusted_time::clear_runtime_offset();
            }
        }

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _clock_guard = ClockGuard;
        crate::trusted_time::clear_runtime_offset();

        let db_file = std::env::temp_dir()
            .join(format!("chronos_tick_idemp_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");

        save_rule(
            "r_tick_idemp",
            "Idemp",
            3600,
            "SELF_CONTROL",
            "APP",
            "notepad",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("r_tick_idemp");

        let sys_now = crate::trusted_time::system_now_secs();
        let t0 = {
            let conn = db::get_conn().lock();
            let (ds, _, _) = db::local_day_bounds_and_date(&conn, sys_now);
            ds + 12 * 3600
        };
        crate::trusted_time::set_runtime_offset(t0 - crate::trusted_time::system_now_secs());

        let (c1, c2, c3, c4, row_count) = {
            let conn = db::get_conn().lock();
            let c1 = update_usage_for_tick(&conn, "r_tick_idemp", t0, true).unwrap();
            let c2 = update_usage_for_tick(&conn, "r_tick_idemp", t0, true).unwrap();
            let c3 = update_usage_for_tick(&conn, "r_tick_idemp", t0 + 1, true).unwrap();
            let c4 = update_usage_for_tick(&conn, "r_tick_idemp", t0 + 2, true).unwrap();
            let rows: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM usage_intervals WHERE entity_id = 'r_tick_idemp'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            (c1, c2, c3, c4, rows)
        };

        let _ = std::fs::remove_file(db_file);
        drop(_clock_guard);
        drop(_lock);
        assert_eq!(c1, 1);
        assert_eq!(c2, 1);
        assert_eq!(c3, 2);
        assert_eq!(c4, 3);
        assert_eq!(row_count, 1);
    }

    #[test]
    fn clock_back_desktop_midnight_future_interval_does_not_freeze_today() {
        struct ClockGuard;
        impl Drop for ClockGuard {
            fn drop(&mut self) {
                crate::trusted_time::clear_runtime_offset();
            }
        }

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _clock_guard = ClockGuard;
        crate::trusted_time::clear_runtime_offset();

        let db_file = std::env::temp_dir()
            .join(format!("chronos_clock_back_midnight_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");

        save_rule(
            "r_cb_midnight",
            "Meia-noite",
            3600,
            "SELF_CONTROL",
            "APP",
            "notepad",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("r_cb_midnight");

        let sys_now = crate::trusted_time::system_now_secs();
        let (ds, de) = {
            let conn = db::get_conn().lock();
            let (ds, de, _) = db::local_day_bounds_and_date(&conn, sys_now);
            (ds, de)
        };

        // Dia seguinte 00:00:05..00:00:10 (started_at_utc = de + 5)
        let next_day_ts = de + 6;
        crate::trusted_time::set_runtime_offset(next_day_ts - crate::trusted_time::system_now_secs());
        {
            let conn = db::get_conn().lock();
            for i in 0..5 {
                let c = update_usage_for_tick(&conn, "r_cb_midnight", next_day_ts + i, true).unwrap();
                assert_eq!(c, i + 1);
            }
        }

        // Volta para hoje às 23:59:50 e grava 5 s
        let today_late = de - 10;
        crate::trusted_time::set_runtime_offset(today_late - crate::trusted_time::system_now_secs());
        let consumed_today = {
            let conn = db::get_conn().lock();
            let mut last = 0;
            for i in 0..5 {
                last = update_usage_for_tick(&conn, "r_cb_midnight", today_late + i, true).unwrap();
            }
            assert_eq!(last, consumed_for_rule_on_conn(&conn, "r_cb_midnight", ds, de));
            last
        };

        let _ = std::fs::remove_file(db_file);
        drop(_clock_guard);
        drop(_lock);
        assert_eq!(consumed_today, 5);
    }

    #[test]
    fn clock_back_android_same_day_resumes_recording() {
        struct ClockGuard;
        impl Drop for ClockGuard {
            fn drop(&mut self) {
                crate::trusted_time::clear_runtime_offset();
            }
        }

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _clock_guard = ClockGuard;
        crate::trusted_time::clear_runtime_offset();

        let db_file = std::env::temp_dir()
            .join(format!("chronos_clock_back_android_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        db::set_config("device_id", "DEV-ANDROID-CB").unwrap();

        save_rule(
            "r_cb_android",
            "YouTube",
            3600,
            "SELF_CONTROL",
            "APP",
            "com.google.android.youtube",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("r_cb_android");

        let sys_now = crate::trusted_time::system_now_secs();
        let (ds, de, base) = {
            let conn = db::get_conn().lock();
            let (ds, de, _) = db::local_day_bounds_and_date(&conn, sys_now);
            (ds, de, ds + 12 * 3600)
        };

        // 12:00..12:00:10 (10 s)
        assert!(record_usage_interval("com.google.android.youtube", base, base + 10));
        // Adianta para 13:00..13:00:05 (5 s)
        assert!(record_usage_interval("com.google.android.youtube", base + 3600, base + 3605));
        // Volta para 12:00:20..12:00:25 (5 s)
        assert!(record_usage_interval("com.google.android.youtube", base + 20, base + 25));

        let consumed_day = {
            let conn = db::get_conn().lock();
            consumed_for_rule_on_conn(&conn, "r_cb_android", ds, de)
        };

        let _ = std::fs::remove_file(db_file);
        drop(_clock_guard);
        drop(_lock);
        assert_eq!(consumed_day, 20);
    }

    #[test]
    fn w_clock_mini3_future_interval_does_not_freeze_tick_or_leak_or_double_count() {
        struct ClockGuard;
        impl Drop for ClockGuard {
            fn drop(&mut self) {
                crate::trusted_time::clear_runtime_offset();
            }
        }

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _clock_guard = ClockGuard;
        crate::trusted_time::clear_runtime_offset();

        let db_file = std::env::temp_dir()
            .join(format!("chronos_w_clock_mini3_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");

        save_rule(
            "r_w_clock_m3",
            "Lembrete QA",
            150,
            "SELF_CONTROL",
            "SITE",
            "archive.org",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("r_w_clock_m3");

        let sys_now = crate::trusted_time::system_now_secs();
        let (ds0, de0, anchor_d0) = {
            let conn = db::get_conn().lock();
            let (ds, de, _) = db::local_day_bounds_and_date(&conn, sys_now);
            (ds, de, ds + 12 * 3600)
        };

        // (1) Tick 40 s no dia D
        crate::trusted_time::set_runtime_offset(anchor_d0 - crate::trusted_time::system_now_secs());
        {
            let conn = db::get_conn().lock();
            for i in 0..40 {
                let c = update_usage_for_tick(&conn, "r_w_clock_m3", anchor_d0 + i, true).unwrap();
                assert_eq!(c, i + 1);
            }
        }

        // Inserir intervalo futuro [agora+86401, agora+86403] (simulando tick na janela <= 10s com relógio +1 dia)
        let agora = anchor_d0 + 40;
        let future_start = agora + 86_401;
        let future_end = agora + 86_403;
        {
            let conn = db::get_conn().lock();
            let local_id = crate::sync::merge::local_device_id_from_conn(&conn);
            conn.execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                 VALUES (?1, 'r_w_clock_m3', ?2, ?3, ?4, 0)",
                (format!("r_w_clock_m3_{local_id}_{future_start}"), &local_id, future_start, future_end),
            )
            .unwrap();
        }

        // (1) Mais 20 ticks hoje -> consumo = 60
        let mut after_20 = 0;
        {
            let conn = db::get_conn().lock();
            for i in 0..20 {
                after_20 = update_usage_for_tick(&conn, "r_w_clock_m3", agora + i, true).unwrap();
            }
        }
        assert_eq!(after_20, 60, "(1) ticks após intervalo futuro devem continuar contando até 60s");

        // (2) O intervalo futuro não entra no consumo de hoje
        let consumed_today = {
            let conn = db::get_conn().lock();
            consumed_for_rule_on_conn(&conn, "r_w_clock_m3", ds0, de0)
        };
        assert_eq!(consumed_today, 60, "(2) intervalo futuro não deve entrar no consumo de hoje");
        crate::trusted_time::set_runtime_offset((agora + 19) - crate::trusted_time::system_now_secs());
        let tick_today = tick_entity("r_w_clock_m3").unwrap();
        assert_eq!(tick_today.consumed_seconds, 60, "(2) tick_entity hoje não deve incluir intervalo futuro");
        assert!(
            is_entity_counting("r_w_clock_m3"),
            "com tick recente no presente, is_entity_counting() deve ser true"
        );
        let status_today = get_all_site_rules_status()
            .into_iter()
            .find(|s| s.entity_id == "r_w_clock_m3")
            .unwrap();
        assert_eq!(status_today.consumed_seconds, 60);

        // Quando ocioso no dia D (10s sem tick), intervalo futuro não pode falsamente marcar counting = true
        crate::trusted_time::set_runtime_offset((agora + 30) - crate::trusted_time::system_now_secs());
        assert!(
            !is_entity_counting("r_w_clock_m3"),
            "intervalo futuro não deve manter is_entity_counting() = true"
        );

        // (3) Quando o dia seguinte chega de verdade (relógio avança 1 dia), consumo não duplica com intervalo antigo
        let anchor_d1 = anchor_d0 + 86_400;
        let (ds1, de1) = {
            let conn = db::get_conn().lock();
            let (ds, de, _) = db::local_day_bounds_and_date(&conn, anchor_d1);
            (ds, de)
        };
        crate::trusted_time::set_runtime_offset(anchor_d1 - crate::trusted_time::system_now_secs());
        {
            let conn = db::get_conn().lock();
            // Ticks atravessando [future_start, future_end] = [anchor_d1 + 41, anchor_d1 + 43]
            for i in 38..48 {
                let _ = update_usage_for_tick(&conn, "r_w_clock_m3", anchor_d1 + i, true).unwrap();
            }
        }
        let consumed_d1 = {
            let conn = db::get_conn().lock();
            consumed_for_rule_on_conn(&conn, "r_w_clock_m3", ds1, de1)
        };
        // Intervalo futuro tinha 2s [41,43] + ticks em 38..48: não pode passar de 10s (nem duplicar os 2s)
        assert!(
            consumed_d1 <= 10 && consumed_d1 >= 9,
            "(3) consumo no dia D+1 não deve duplicar intervalo antigo (esperado 9..=10, obtido {consumed_d1})"
        );

        let _ = std::fs::remove_file(db_file);
        drop(_clock_guard);
        drop(_lock);
    }

    #[test]
    fn sync1_migrates_today_local_device_intervals_once_idempotently_without_double_count() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_sync1_migrate_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        db::set_config("device_id", "DEV-WIN-MIG").unwrap();

        save_rule("r_mig", "Foco", 3600, "SELF_CONTROL", "SITE", "neverssl.com", None, None).unwrap();
        LAST_NONCOUNTED.lock().remove("r_mig");

        let now = 86_400 * 20_000 + 5000;
        let conn = db::get_conn().lock();
        let (day_start, _, _) = db::local_day_bounds_and_date(&conn, now);

        // Intervalo antigo de ONTEM (não deve ser migrado para hoje) e de HOJE (deve ser migrado).
        conn.execute(
            "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
             VALUES ('r_mig_yday', 'r_mig', 'local_device', ?1, ?2, 0)",
            (day_start - 200, day_start - 100),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
             VALUES ('r_mig_today', 'r_mig', 'local_device', ?1, ?2, 0)",
            (now - 60, now - 1),
        )
        .unwrap();

        // Tick seguinte estende o intervalo migrado sem duplicar nem contar em dobro.
        let consumed = update_usage_for_tick(&conn, "r_mig", now, true).unwrap();
        assert_eq!(consumed, 60, "59s antigos + 1s do tick = 60s exatos, sem contar em dobro");

        let today_rows: Vec<(String, String, i64, i64)> = {
            let mut st = conn
                .prepare(
                    "SELECT interval_id, device_id, started_at_utc, ended_at_utc
                     FROM usage_intervals WHERE entity_id = 'r_mig' AND started_at_utc >= ?1",
                )
                .unwrap();
            st.query_map([day_start], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        assert_eq!(today_rows.len(), 1, "não deve duplicar linhas ao migrar/estender: {today_rows:?}");
        assert_eq!(today_rows[0].1, "DEV-WIN-MIG");
        assert_eq!(today_rows[0].3 - today_rows[0].2, 60);

        // Ontem permanece untouched.
        let yday_dev: String = conn
            .query_row(
                "SELECT device_id FROM usage_intervals WHERE interval_id = 'r_mig_yday'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(yday_dev, "local_device");

        // Outbox envia uma única vez e segunda passagem é idempotente.
        let keys = crate::sync::keys::DeviceKeys::generate().unwrap();
        let emitted_1 = crate::sync::merge::capture_local_outbox(&conn, &keys, "DEV-WIN-MIG", now + 1).unwrap();
        assert_eq!(emitted_1, 2); // RuleUpsert + UsageInterval
        let emitted_2 = crate::sync::merge::capture_local_outbox(&conn, &keys, "DEV-WIN-MIG", now + 2).unwrap();
        assert_eq!(emitted_2, 0, "segunda rodada não deve reemitir o intervalo já migrado");

        let sum_today: i64 = conn
            .query_row(
                "SELECT COALESCE(SUM(ended_at_utc - started_at_utc), 0)
                 FROM usage_intervals WHERE entity_id = 'r_mig' AND started_at_utc >= ?1",
                [day_start],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(sum_today, 60);

        drop(conn);
        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn sync1_ongoing_interval_extension_is_reexported_not_only_insert() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_sync1_extend_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        db::set_config("device_id", "DEV-WIN-EXT").unwrap();

        save_rule("r_ext", "Foco", 3600, "SELF_CONTROL", "SITE", "neverssl.com", None, None).unwrap();
        LAST_NONCOUNTED.lock().remove("r_ext");

        let base = 86_400 * 20_000 + 8000;
        let conn = db::get_conn().lock();
        let keys = crate::sync::keys::DeviceKeys::generate().unwrap();

        // 1) INSERT inicial (1s) + captura no outbox
        assert_eq!(update_usage_for_tick(&conn, "r_ext", base, true), Some(1));
        let emitted_1 = crate::sync::merge::capture_local_outbox(&conn, &keys, "DEV-WIN-EXT", base).unwrap();
        assert_eq!(emitted_1, 2); // RuleUpsert + UsageInterval

        // 2) Extensão do mesmo intervalo em andamento (UPDATE de ended_at_utc)
        assert_eq!(update_usage_for_tick(&conn, "r_ext", base + 1, true), Some(2));
        assert_eq!(update_usage_for_tick(&conn, "r_ext", base + 2, true), Some(3));

        let synced_before: i64 = conn
            .query_row(
                "SELECT synced FROM usage_intervals WHERE entity_id = 'r_ext'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(synced_before, 0, "extensão local deve marcar synced = 0 até novo envio");

        let emitted_2 = crate::sync::merge::capture_local_outbox(&conn, &keys, "DEV-WIN-EXT", base + 2).unwrap();
        assert_eq!(emitted_2, 1, "extensão de ended_at deve ser reenviada no próximo lote");

        let (head_seq, _) = crate::sync::merge::local_journal_head(&conn).unwrap();
        assert_eq!(head_seq, 3);
        let batch = crate::sync::merge::export_local_batch(&conn, "DEV-WIN-EXT", 3, 1).unwrap().unwrap();
        assert_eq!(batch.entries.len(), 1);
        match &batch.entries[0].payload {
            crate::sync::journal::JournalPayload::UsageInterval { started_at_utc, ended_at_utc, .. } => {
                assert_eq!(*started_at_utc, base - 1);
                assert_eq!(*ended_at_utc, base + 2);
            }
            other => panic!("esperado UsageInterval, veio {other:?}"),
        }

        drop(conn);
        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn test_rule_icon_save_read_and_anti_cheat() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_rule_icon_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");

        save_rule("r_icon", "Jogos", 3600, "SELF_CONTROL", "APP", "steam", None, None).unwrap();
        let rules = get_all_rules();
        let rule = rules.iter().find(|r| r.entity_id == "r_icon").unwrap();
        assert_eq!(rule.icon, None, "default icon must be None");

        // Save icon
        assert!(set_rule_icon("r_icon", Some("sports_esports")).is_ok());
        let rules = get_all_rules();
        let rule = rules.iter().find(|r| r.entity_id == "r_icon").unwrap();
        assert_eq!(rule.icon.as_deref(), Some("sports_esports"));

        // Anti-Burla permits changing icon (never loosens anything)
        enable_anti_cheat("CHALLENGE", None).unwrap();
        assert!(set_rule_icon("r_icon", Some("school")).is_ok());
        let rules = get_all_rules();
        let rule = rules.iter().find(|r| r.entity_id == "r_icon").unwrap();
        assert_eq!(rule.icon.as_deref(), Some("school"));

        // Clear icon
        assert!(set_rule_icon("r_icon", None).is_ok());
        let rules = get_all_rules();
        let rule = rules.iter().find(|r| r.entity_id == "r_icon").unwrap();
        assert_eq!(rule.icon, None);

        debug_disable_anti_cheat().unwrap();
        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn fake_desktop_webapp_entry_uses_url_and_wmclass_and_ignores_unrelated_browser() {
        let dir = std::env::temp_dir().join(format!("chronos_fake_desktop_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        std::fs::write(
            dir.join("Discord.desktop"),
            "[Desktop Entry]\nVersion=1.0\nName=Discord\nExec=omarchy-launch-webapp https://discord.com/channels/@me\nStartupWMClass=chrome-discord.com__channels_@me-Default\nType=Application\nCategories=Network;InstantMessaging;\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("Canvas.desktop"),
            "[Desktop Entry]\nName=Canvas\nExec=/usr/bin/chromium --app=https://puc-campinas.instructure.com/\nType=Application\nCategories=Education;\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("HEY.desktop"),
            "[Desktop Entry]\nName=HEY\nExec=omarchy-webapp-handler-hey %u\nStartupWMClass=chrome-app.hey.com__-Default\nType=Application\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("Chromium.desktop"),
            "[Desktop Entry]\nName=Chromium\nExec=/usr/bin/chromium %U\nStartupWMClass=chromium\nType=Application\n",
        )
        .unwrap();

        let apps = list_installed_desktop_apps_in_dirs(&[dir.clone()]);
        let find = |name: &str| apps.iter().find(|a| a.name == name).expect(name);
        let discord = find("Discord");
        let canvas = find("Canvas");
        let hey = find("HEY");
        let chromium = find("Chromium");

        assert_eq!(discord.exec, "webapp://discord.com/channels/@me");
        assert_eq!(canvas.exec, "webapp://puc-campinas.instructure.com");
        assert_eq!(hey.exec, "webapp://app.hey.com");
        assert_eq!(chromium.exec, "chromium");

        let discord_target = AppTarget {
            name: discord.name.clone(),
            exec: discord.exec.clone(),
        };
        assert!(discord_target.is_webapp());

        // Fake processes/windows WITHOUT Discord open: browsers + terminal mentioning "discord".
        let mut proc_runner = |exec: &str| {
            matches!(exec.to_lowercase().as_str(), "chromium" | "google-chrome" | "omarchy-launch-webapp")
        };
        let active_chrome = ActiveWindowDetails {
            class: "google-chrome".into(),
            initial_class: "google-chrome".into(),
            title: "Google - Google Chrome".into(),
            pid: 100,
            is_browser: true,
        };
        let unrelated_windows = vec![
            WindowInfo {
                address: "0x1".into(),
                class: "google-chrome".into(),
                initial_class: "google-chrome".into(),
                title: "Google - Google Chrome".into(),
                pid: 100,
            },
            WindowInfo {
                address: "0x2".into(),
                class: "chromium".into(),
                initial_class: "chromium".into(),
                title: "New Tab - Chromium".into(),
                pid: 101,
            },
            WindowInfo {
                address: "0x3".into(),
                class: "foot".into(),
                initial_class: "foot".into(),
                title: "discord - nvim".into(),
                pid: 102,
            },
        ];

        assert_eq!(
            evaluate_app_target_activity_with_host(
                &discord_target,
                &active_chrome,
                "google - google chrome",
                &unrelated_windows,
                Some("google.com"),
                &mut proc_runner,
            ),
            None,
            "unrelated browser/terminal must NOT trigger Discord web app detection"
        );

        // Even legacy targets saved before this fix must not trigger on unrelated browser processes.
        for legacy_exec in ["omarchy-launch-webapp", "/usr/bin/chromium --app=https://discord.com/channels/@me"] {
            let legacy = AppTarget {
                name: "Discord".into(),
                exec: legacy_exec.into(),
            };
            assert_eq!(
                evaluate_app_target_activity_with_host(
                    &legacy,
                    &active_chrome,
                    "google - google chrome",
                    &unrelated_windows,
                    Some("google.com"),
                    &mut proc_runner,
                ),
                None,
                "legacy exec {legacy_exec} must not match unrelated browser"
            );
        }

        // Focused Discord tab in regular browser -> detected in browser.
        assert_eq!(
            evaluate_app_target_activity_with_host(
                &discord_target,
                &active_chrome,
                "discord - google chrome",
                &unrelated_windows,
                Some("discord.com"),
                &mut proc_runner,
            ),
            Some("App 'Discord' no navegador".to_string())
        );

        // Open (unfocused) Discord PWA window -> detected via StartupWMClass.
        let pwa_win = WindowInfo {
            address: "0x4".into(),
            class: "chrome-discord.com__channels_@me-Default".into(),
            initial_class: "chrome-discord.com__channels_@me-Default".into(),
            title: "Discord".into(),
            pid: 103,
        };
        assert_eq!(
            evaluate_app_target_activity_with_host(
                &discord_target,
                &active_chrome,
                "google - google chrome",
                &[unrelated_windows[0].clone(), pwa_win.clone()],
                Some("google.com"),
                &mut proc_runner,
            ),
            Some("App 'Discord' com janela aberta".to_string())
        );

        // Focused Discord PWA window -> detected in focus.
        let active_pwa = ActiveWindowDetails {
            class: "chrome-discord.com__channels_@me-Default".into(),
            initial_class: "chrome-discord.com__channels_@me-Default".into(),
            title: "Discord".into(),
            pid: 103,
            is_browser: true,
        };
        assert_eq!(
            evaluate_app_target_activity_with_host(
                &discord_target,
                &active_pwa,
                "discord",
                &[pwa_win],
                None,
                &mut proc_runner,
            ),
            Some("App 'Discord' em foco".to_string())
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn evaluate_foreground_covers_all_linux_decision_cases() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_eval_fg_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");

        let base = 86_400 * 20_000 + 43_200; // deterministic timestamp inside a UTC day
        let (dow, cur_h, cur_m, cur_s) = {
            let conn = db::get_conn().lock();
            conn.query_row(
                "SELECT CAST(chronos_localtime_fmt('%w', ?1) AS INTEGER),
                        CAST(chronos_localtime_fmt('%H', ?1) AS INTEGER),
                        CAST(chronos_localtime_fmt('%M', ?1) AS INTEGER),
                        CAST(chronos_localtime_fmt('%S', ?1) AS INTEGER)",
                [base],
                |r| Ok((r.get::<_, i32>(0)?, r.get::<_, i32>(1)?, r.get::<_, i32>(2)?, r.get::<_, i32>(3)?)),
            )
            .unwrap()
        };
        let iso_today = if dow == 0 { 7 } else { dow };
        let iso_other = if iso_today == 7 { 1 } else { iso_today + 1 };

        // 1. Unmatched package is allowed
        let d_unknown = evaluate_foreground("com.android.settings", base);
        assert!(!d_unknown.is_blocked);
        assert!(!d_unknown.is_whitelisted);
        assert_eq!(d_unknown.matched_entity_id, None);

        // 2. GROUP rule with quota + custom reason
        save_rule(
            "social",
            "Redes Sociais",
            120,
            "SELF_CONTROL",
            "GROUP",
            r#"{"apps":[{"name":"Instagram","exec":"com.instagram.android"}],"sites":["instagram.com"]}"#,
            None,
            None,
        )
        .unwrap();
        set_rule_reason("social", "Estudar para a prova").unwrap();

        let d_allowed = evaluate_foreground("com.instagram.android", base);
        assert!(!d_allowed.is_blocked);
        assert_eq!(d_allowed.matched_entity_id.as_deref(), Some("social"));
        assert_eq!(d_allowed.display_name.as_deref(), Some("Redes Sociais"));
        assert_eq!(d_allowed.remaining_seconds, 120);
        assert_eq!(d_allowed.daily_quota_seconds, 120);

        // Site-only rule matches normalized host & subdomains, but never an Android app package name
        save_rule("yt_web", "YouTube Web", 60, "SELF_CONTROL", "SITE", "youtube.com", None, None).unwrap();
        let d_pkg = evaluate_foreground("com.google.android.youtube", base);
        assert!(!d_pkg.is_blocked);
        assert_eq!(d_pkg.matched_entity_id, None);

        let d_site = evaluate_foreground("youtube.com", base);
        assert!(!d_site.is_blocked);
        assert_eq!(d_site.matched_entity_id.as_deref(), Some("yt_web"));
        assert_eq!(d_site.remaining_seconds, 60);

        let d_sub = evaluate_foreground("m.youtube.com", base);
        assert_eq!(d_sub.matched_entity_id.as_deref(), Some("yt_web"));

        let d_group_site = evaluate_foreground("instagram.com", base);
        assert_eq!(d_group_site.matched_entity_id.as_deref(), Some("social"));

        // 3. Whitelist exempts package even when rule is forced blocked
        toggle_entity_block("social", true).unwrap();
        let d_forced = evaluate_foreground("com.instagram.android", base);
        assert!(d_forced.is_blocked);
        assert_eq!(d_forced.reason, "forced");
        assert_eq!(d_forced.seconds_until_unlock, None);
        assert_eq!(d_forced.custom_reason.as_deref(), Some("Estudar para a prova"));

        db::save_whitelist_group(
            "wl_test",
            "Trabalho",
            r#"{"apps":["com.instagram.android"],"sites":[]}"#,
        )
        .unwrap();
        let d_wl = evaluate_foreground("com.instagram.android", base);
        assert!(!d_wl.is_blocked);
        assert!(d_wl.is_whitelisted);
        db::delete_whitelist_group("wl_test").unwrap();
        toggle_entity_block("social", false).unwrap();

        // 4. Tamper penalty blocks with exact remaining seconds
        db::set_config("penalty_until", &(base + 900).to_string()).unwrap();
        let d_penalty = evaluate_foreground("com.instagram.android", base);
        assert!(d_penalty.is_blocked);
        assert_eq!(d_penalty.reason, "penalty");
        assert_eq!(d_penalty.seconds_until_unlock, Some(900));
        db::set_config("penalty_until", "0").unwrap();

        // 5. Schedule window (BLOCK_INSIDE covering current hour) + inactive day exemption
        let start_h = cur_h;
        let end_h = (cur_h + 2) % 24;
        let sched_active = format!(
            r#"{{"days":[1,2,3,4,5,6,7],"time_window_enabled":true,"time_window_start":"{:02}:00","time_window_end":"{:02}:00","time_window_mode":"BLOCK_INSIDE"}}"#,
            start_h, end_h
        );
        save_rule(
            "sched_app",
            "Jogos",
            600,
            "SELF_CONTROL",
            "APP",
            "com.supercell.clashroyale",
            None,
            Some(&sched_active),
        )
        .unwrap();
        let d_win = evaluate_foreground("com.supercell.clashroyale", base);
        assert!(d_win.is_blocked);
        assert_eq!(d_win.reason, "window");
        let expected_secs = ((2 * 3600) - (cur_m * 60 + cur_s)) as i64;
        assert_eq!(d_win.seconds_until_unlock, Some(expected_secs));

        // Inactive day: neither blocks nor counts even if forced
        let sched_inactive = format!(
            r#"{{"days":[{}],"time_window_enabled":true,"time_window_start":"00:00","time_window_end":"23:59","time_window_mode":"BLOCK_INSIDE"}}"#,
            iso_other
        );
        save_rule(
            "sched_app",
            "Jogos",
            600,
            "SELF_CONTROL",
            "APP",
            "com.supercell.clashroyale",
            None,
            Some(&sched_inactive),
        )
        .unwrap();
        toggle_entity_block("sched_app", true).unwrap();
        let d_inactive = evaluate_foreground("com.supercell.clashroyale", base);
        assert!(!d_inactive.is_blocked);
        assert_eq!(d_inactive.matched_entity_id, None);
        toggle_entity_block("sched_app", false).unwrap();
        save_rule(
            "sched_app",
            "Jogos",
            600,
            "SELF_CONTROL",
            "APP",
            "com.supercell.clashroyale",
            None,
            None,
        )
        .unwrap();

        // 6. Leisure lock (emergency token penalty)
        {
            let conn = db::get_conn().lock();
            conn.execute(
                "UPDATE emergency_tokens SET leisure_locked_until_utc = ?1 WHERE id = 1",
                [base + 1800],
            )
            .unwrap();
        }
        let d_leisure = evaluate_foreground("com.instagram.android", base);
        assert!(d_leisure.is_blocked);
        assert_eq!(d_leisure.reason, "leisure");
        assert_eq!(d_leisure.seconds_until_unlock, Some(1800));
        {
            let conn = db::get_conn().lock();
            conn.execute(
                "UPDATE emergency_tokens SET leisure_locked_until_utc = 0 WHERE id = 1",
                [],
            )
            .unwrap();
        }

        // 7. Pomodoro FOCUS blocks; BREAK releases
        let pomo_cfg = crate::pomodoro::PomodoroConfig {
            focus_secs: 1500,
            break_secs: 300,
            cycles: 2,
        };
        crate::pomodoro::start(pomo_cfg, base - 100).unwrap();
        let d_pomo_focus = evaluate_foreground("com.instagram.android", base);
        assert!(d_pomo_focus.is_blocked);
        assert_eq!(d_pomo_focus.reason, "pomodoro");
        assert_eq!(d_pomo_focus.seconds_until_unlock, Some(1400));

        // During BREAK (1500..1800s after start), rule is allowed again
        let d_pomo_break = evaluate_foreground("com.instagram.android", base - 100 + 1600);
        assert!(!d_pomo_break.is_blocked);
        crate::pomodoro::stop().unwrap();

        // 8. Multiple matching rules: smallest remaining quota when allowed, or first blocked rule
        {
            let conn = db::get_conn().lock();
            conn.execute(
                "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, target_type, pattern, updated_at_utc)
                 VALUES ('social_tight', 'Redes Restrito', 30, 'SELF_CONTROL', 'APP', 'com.instagram.android', ?1)",
                [base],
            )
            .unwrap();
        }
        let d_multi_allowed = evaluate_foreground("com.instagram.android", base);
        assert!(!d_multi_allowed.is_blocked);
        assert_eq!(d_multi_allowed.matched_entity_id.as_deref(), Some("social_tight"));
        assert_eq!(d_multi_allowed.remaining_seconds, 30);

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn s3_reserve_cap_tightens_quota_only_for_its_day_and_never_raises_it() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_reserve_cap_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        save_rule("yt_cap", "YouTube", 600, "SELF_CONTROL", "APP", "com.google.android.youtube", None, None)
            .unwrap();
        LAST_NONCOUNTED.lock().remove("yt_cap");
        let base = 86_400 * 20_000 + 1000;
        let day_start = {
            let conn = db::get_conn().lock();
            db::local_day_bounds_and_date(&conn, base).0
        };
        let set_caps = |caps: &str| {
            db::set_config(crate::sync::reserve::RESERVE_CAPS_KEY, caps).unwrap();
        };

        // Teto de hoje = 120 s (de uma cota de 600 s): sem sincronizar, só a minha parte.
        set_caps(&format!(r#"{{"day_start_utc":{day_start},"caps":{{"yt_cap":120}}}}"#));
        assert!(record_usage_interval("com.google.android.youtube", base, base + 100));
        let d = evaluate_foreground("com.google.android.youtube", base + 100);
        assert!(!d.is_blocked);
        assert_eq!(d.remaining_seconds, 20);
        assert!(record_usage_interval("com.google.android.youtube", base + 100, base + 120));
        let d = evaluate_foreground("com.google.android.youtube", base + 120);
        assert!(d.is_blocked, "teto da reserva atingido");
        assert_eq!(d.reason, "quota");

        // Teto maior que a cota nunca libera tempo: vale a cota (600 s).
        set_caps(&format!(r#"{{"day_start_utc":{day_start},"caps":{{"yt_cap":99999}}}}"#));
        let d = evaluate_foreground("com.google.android.youtube", base + 120);
        assert!(!d.is_blocked);
        assert_eq!(d.remaining_seconds, 480);

        // Teto de outro dia é ignorado.
        set_caps(&format!(r#"{{"day_start_utc":{},"caps":{{"yt_cap":60}}}}"#, day_start - 86_400));
        let d = evaluate_foreground("com.google.android.youtube", base + 120);
        assert_eq!(d.remaining_seconds, 480);

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn record_usage_interval_persists_with_device_id_and_triggers_quota_block() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_record_usage_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        db::set_config("device_id", "DEV-ANDROID-42").unwrap();

        save_rule(
            "yt_app",
            "YouTube",
            5,
            "SELF_CONTROL",
            "APP",
            "com.google.android.youtube",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("yt_app");

        let base = 86_400 * 20_000 + 1000;

        // Charge 3 seconds -> allowed with 2 remaining
        assert!(record_usage_interval("com.google.android.youtube", base, base + 3));
        // Duplicate/overlapping interval must not double-count
        assert!(!record_usage_interval("com.google.android.youtube", base, base + 3));

        let d1 = evaluate_foreground("com.google.android.youtube", base + 3);
        assert!(!d1.is_blocked);
        assert_eq!(d1.consumed_seconds, 3);
        assert_eq!(d1.remaining_seconds, 2);

        // Charge 2 more seconds -> reaches 5s quota -> immediately blocked
        assert!(record_usage_interval("com.google.android.youtube", base + 3, base + 4));
        assert!(record_usage_interval("com.google.android.youtube", base + 4, base + 5));

        let d2 = evaluate_foreground("com.google.android.youtube", base + 5);
        assert!(d2.is_blocked);
        assert_eq!(d2.reason, "quota");
        assert_eq!(d2.consumed_seconds, 5);
        assert_eq!(d2.remaining_seconds, 0);
        let expected_unlock = {
            let conn = db::get_conn().lock();
            let (_, day_end, _) = db::local_day_bounds_and_date(&conn, base + 5);
            (day_end - (base + 5)).max(1)
        };
        assert_eq!(d2.seconds_until_unlock, Some(expected_unlock));

        // Once blocked, further record_usage_interval calls are refused
        assert!(!record_usage_interval("com.google.android.youtube", base + 5, base + 6));

        // Verify SQLite row has the configured device_id and exact sum = 5
        let (sum, dev_id): (i64, String) = {
            let conn = db::get_conn().lock();
            conn.query_row(
                "SELECT COALESCE(SUM(ended_at_utc - started_at_utc), 0), MIN(device_id)
                 FROM usage_intervals WHERE entity_id = 'yt_app'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
        };
        assert_eq!(sum, 5);
        assert_eq!(dev_id, "DEV-ANDROID-42");

        // Consistency check: Linux daemon status (`get_all_site_rules_status`) uses the same rule evaluator
        let now_real = crate::trusted_time::now_secs();
        let fg_now = evaluate_foreground("com.google.android.youtube", now_real);
        let statuses = get_all_site_rules_status();
        let st = statuses.iter().find(|s| s.entity_id == "yt_app").unwrap();
        assert_eq!(st.is_blocked, fg_now.is_blocked);
        assert_eq!(st.remaining_seconds, fg_now.remaining_seconds);

        // Site identity (`reddit.com` / `old.reddit.com`) shares the same `record_usage_interval` & quota blocker
        save_rule(
            "reddit_web",
            "Reddit",
            4,
            "SELF_CONTROL",
            "SITE",
            "reddit.com",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("reddit_web");
        assert!(record_usage_interval("old.reddit.com", base, base + 4));
        let d_reddit = evaluate_foreground("reddit.com", base + 4);
        assert!(d_reddit.is_blocked);
        assert_eq!(d_reddit.reason, "quota");
        assert_eq!(d_reddit.consumed_seconds, 4);

        let _ = std::fs::remove_file(db_file);
    }

    #[cfg(unix)]
    #[test]
    fn record_usage_interval_splits_at_local_midnight_in_minus_3h_tz() {
        extern "C" {
            fn tzset();
        }
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev_tz = std::env::var_os("TZ");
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
        let _tz_guard = TzGuard(prev_tz);
        // POSIX "BRT3" = 3 hours west of UTC (-03:00).
        std::env::set_var("TZ", "BRT3");
        unsafe {
            tzset();
        }

        let db_file = std::env::temp_dir()
            .join(format!("chronos_record_usage_local_mid_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        db::set_config("device_id", "DEV-LOCAL-MID").unwrap();

        save_rule(
            "yt_local_mid",
            "YouTube",
            3600,
            "SELF_CONTROL",
            "APP",
            "com.google.android.youtube",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("yt_local_mid");

        // 2026-11-26 23:50:00 -03:00 == 2026-11-27 02:50:00 UTC
        // 2026-11-27 00:00:00 -03:00 == 2026-11-27 03:00:00 UTC (local midnight!)
        // 2026-11-27 00:10:00 -03:00 == 2026-11-27 03:10:00 UTC
        let day_utc_27 = crate::holidays::to_days(2026, 11, 27) * 86400;
        let start = day_utc_27 + 2 * 3600 + 50 * 60;
        let local_midnight = day_utc_27 + 3 * 3600;
        let end = day_utc_27 + 3 * 3600 + 10 * 60;

        assert!(record_usage_interval("com.google.android.youtube", start, end));

        let rows: Vec<(i64, i64, String)> = {
            let conn = db::get_conn().lock();
            let mut stmt = conn
                .prepare(
                    "SELECT started_at_utc, ended_at_utc, chronos_localdate(started_at_utc)
                     FROM usage_intervals
                     WHERE entity_id = 'yt_local_mid'
                     ORDER BY started_at_utc ASC",
                )
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .map(|r| r.unwrap())
                .collect()
        };

        assert_eq!(rows.len(), 2, "23:50->00:10 local must split into 2 rows");
        assert_eq!(rows[0], (start, local_midnight, "2026-11-26".to_string()));
        assert_eq!(rows[1], (local_midnight, end, "2026-11-27".to_string()));
        assert_eq!(crate::holidays::local_date_from_secs(rows[0].0), (2026, 11, 26));
        assert_eq!(crate::holidays::local_date_from_secs(rows[1].0), (2026, 11, 27));

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn sync2a_android_continuous_120s_extends_single_interval() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_sync2a_120s_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        db::set_config("device_id", "DEV-ANDROID-SYNC2A").unwrap();

        save_rule(
            "yt_sync2a_120",
            "YouTube",
            3600,
            "SELF_CONTROL",
            "APP",
            "com.google.android.youtube",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("yt_sync2a_120");

        let base = 86_400 * 20_000 + 1000;
        for i in 0..60 {
            assert!(record_usage_interval("com.google.android.youtube", base + i, base + i + 1));
        }
        // Contiguous 5s tick (e.g., WebView/emulator timer stall [prev, now]) must extend, not split.
        assert!(record_usage_interval("com.google.android.youtube", base + 60, base + 65));
        for i in 65..120 {
            assert!(record_usage_interval("com.google.android.youtube", base + i, base + i + 1));
        }

        let rows: Vec<(String, String, i64, i64)> = {
            let conn = db::get_conn().lock();
            let mut stmt = conn
                .prepare(
                    "SELECT interval_id, device_id, started_at_utc, ended_at_utc
                     FROM usage_intervals
                     WHERE entity_id = 'yt_sync2a_120'
                     ORDER BY started_at_utc ASC",
                )
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .unwrap()
                .map(|r| r.unwrap())
                .collect()
        };
        assert_eq!(rows.len(), 1, "120s contínuos devem virar 1 único intervalo, veio {:?}", rows);
        assert_eq!(rows[0].1, "DEV-ANDROID-SYNC2A");
        assert_eq!(rows[0].2, base);
        assert_eq!(rows[0].3, base + 120);
        let d = evaluate_foreground("com.google.android.youtube", base + 120);
        assert_eq!(d.consumed_seconds, 120);

        // Sem device_id configurado (string vazia antes do onboarding), normaliza para DEV-0001 e estende em 1 intervalo.
        {
            let conn = db::get_conn().lock();
            conn.execute(
                "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('device_id', '', 0)
                 ON CONFLICT(key) DO UPDATE SET value = ''",
                [],
            )
            .unwrap();
        }
        save_rule(
            "yt_sync2a_nodev",
            "TikTok",
            3600,
            "SELF_CONTROL",
            "APP",
            "com.zhiliaoapp.musically",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("yt_sync2a_nodev");
        for i in 0..5 {
            assert!(record_usage_interval("com.zhiliaoapp.musically", base + i, base + i + 1));
        }
        let nodev_rows: Vec<(String, i64, i64)> = {
            let conn = db::get_conn().lock();
            let mut stmt = conn
                .prepare("SELECT device_id, started_at_utc, ended_at_utc FROM usage_intervals WHERE entity_id = 'yt_sync2a_nodev'")
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .map(|r| r.unwrap())
                .collect()
        };
        assert_eq!(nodev_rows, vec![("DEV-0001".to_string(), base, base + 5)]);

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn sync2a_android_pause_starts_new_interval_without_charging_gap() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_sync2a_pause_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        db::set_config("device_id", "DEV-ANDROID-PAUSE").unwrap();

        save_rule(
            "yt_sync2a_pause",
            "YouTube",
            3600,
            "SELF_CONTROL",
            "APP",
            "com.google.android.youtube",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("yt_sync2a_pause");

        let base = 86_400 * 20_000 + 2000;
        for i in 0..30 {
            assert!(record_usage_interval("com.google.android.youtube", base + i, base + i + 1));
        }
        // Pausa de 2s ([base+30, base+32)): não deve cobrar o hiato e deve abrir novo intervalo.
        assert!(record_usage_interval("com.google.android.youtube", base + 32, base + 33));
        // Pausa > 3s (5s de pausa: [base+33, base+38)): deve abrir 3º intervalo.
        for i in 38..68 {
            assert!(record_usage_interval("com.google.android.youtube", base + i, base + i + 1));
        }

        let rows: Vec<(i64, i64)> = {
            let conn = db::get_conn().lock();
            let mut stmt = conn
                .prepare(
                    "SELECT started_at_utc, ended_at_utc
                     FROM usage_intervals
                     WHERE entity_id = 'yt_sync2a_pause'
                     ORDER BY started_at_utc ASC",
                )
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .map(|r| r.unwrap())
                .collect()
        };
        assert_eq!(rows.len(), 3, "pausas devem separar intervalos: {:?}", rows);
        assert_eq!(rows[0], (base, base + 30));
        assert_eq!(rows[1], (base + 32, base + 33));
        assert_eq!(rows[2], (base + 38, base + 68));
        let d = evaluate_foreground("com.google.android.youtube", base + 68);
        assert_eq!(d.consumed_seconds, 61, "pausas não podem ser somadas no consumo");

        let _ = std::fs::remove_file(db_file);
    }

    #[cfg(unix)]
    #[test]
    fn sync2a_android_local_midnight_cuts_ongoing_interval() {
        extern "C" {
            fn tzset();
        }
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev_tz = std::env::var_os("TZ");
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
        let _tz_guard = TzGuard(prev_tz);
        std::env::set_var("TZ", "BRT3");
        unsafe {
            tzset();
        }

        let db_file = std::env::temp_dir()
            .join(format!("chronos_sync2a_mid_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        db::set_config("device_id", "DEV-ANDROID-MID").unwrap();

        save_rule(
            "yt_sync2a_mid",
            "YouTube",
            3600,
            "SELF_CONTROL",
            "APP",
            "com.google.android.youtube",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("yt_sync2a_mid");

        let day_utc_27 = crate::holidays::to_days(2026, 11, 27) * 86400;
        let local_midnight = day_utc_27 + 3 * 3600;
        // 10 ticks de 1s antes da meia-noite e 10 ticks de 1s depois (uso contínuo).
        for offset in -10..10 {
            let s = local_midnight + offset;
            assert!(record_usage_interval("com.google.android.youtube", s, s + 1));
        }

        let rows: Vec<(i64, i64, String)> = {
            let conn = db::get_conn().lock();
            let mut stmt = conn
                .prepare(
                    "SELECT started_at_utc, ended_at_utc, chronos_localdate(started_at_utc)
                     FROM usage_intervals
                     WHERE entity_id = 'yt_sync2a_mid'
                     ORDER BY started_at_utc ASC",
                )
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .map(|r| r.unwrap())
                .collect()
        };
        assert_eq!(rows.len(), 2, "meia-noite local deve cortar o intervalo contínuo em 2");
        assert_eq!(rows[0], (local_midnight - 10, local_midnight, "2026-11-26".to_string()));
        assert_eq!(rows[1], (local_midnight, local_midnight + 10, "2026-11-27".to_string()));

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn site_matching_without_extension_is_strict_and_url_wins_with_extension() {
        // Sem extensão: pesquisa por "youtube" NÃO pode casar com site youtube.com.
        assert!(!matches_site_or_keyword(
            "youtube.com",
            "youtube - pesquisa google",
            "",
            ""
        ));
        assert!(!matches_site_or_keyword(
            "youtube.com",
            "youtube - pesquisa google - google chrome",
            "",
            ""
        ));
        assert!(!matches_site_or_keyword(
            "youtube.com",
            "o que é o youtube? - wikipedia - mozilla firefox",
            "",
            ""
        ));
        assert!(!matches_site_or_keyword(
            "youtube.com",
            "youtube.com - pesquisa google - google chrome",
            "",
            ""
        ));

        // Sem extensão: sufixo estrito / título exato do site CASA.
        assert!(matches_site_or_keyword(
            "youtube.com",
            "vídeo x - youtube",
            "",
            ""
        ));
        assert!(matches_site_or_keyword(
            "youtube.com",
            "vídeo x - youtube - google chrome",
            "",
            ""
        ));
        assert!(matches_site_or_keyword(
            "youtube.com",
            "vídeo x - youtube — mozilla firefox",
            "",
            ""
        ));
        assert!(matches_site_or_keyword(
            "youtube.com",
            "(2) youtube - microsoft\u{200b} edge",
            "",
            ""
        ));
        assert!(matches_site_or_keyword(
            "youtube.com",
            "youtube",
            "",
            ""
        ));
        assert!(matches_site_or_keyword(
            "x.com",
            "home / x - google chrome",
            "",
            ""
        ));
        assert!(!matches_site_or_keyword(
            "x.com",
            "index - mozilla firefox",
            "",
            ""
        ));
        assert!(!matches_site_or_keyword(
            "reddit.com",
            "reddit - google search - brave",
            "",
            ""
        ));
        assert!(matches_site_or_keyword(
            "reddit.com",
            "r/rust - reddit - brave",
            "",
            ""
        ));

        // Com extensão: a URL da extensão manda (mesmo se título tiver "- YouTube").
        assert!(!matches_site_or_keyword(
            "youtube.com",
            "vídeo x - youtube - google chrome",
            "https://www.google.com/search?q=youtube",
            "vídeo x - youtube"
        ));
        assert!(matches_site_or_keyword(
            "youtube.com",
            "google chrome",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            ""
        ));

        // Regra KEYWORD continua casando substring no título/URL.
        assert!(matches_site_or_keyword(
            "youtube",
            "youtube - pesquisa google - google chrome",
            "",
            ""
        ));

        // W-13: sufixos de perfil e "and N more pages" / "e mais N páginas" no Edge/Chrome
        // (incluindo o caractere invisível U+200B em "Microsoft\u{200b} Edge").
        assert_eq!(
            strip_browser_title_suffix("YouTube and 2 more pages - Profile 1 - Microsoft\u{200b} Edge"),
            "youtube"
        );
        assert_eq!(
            strip_browser_title_suffix("YouTube e mais 2 páginas - Perfil 1 - Microsoft\u{200b} Edge"),
            "youtube"
        );
        assert_eq!(
            strip_browser_title_suffix("YouTube and 1 more page - Personal - Microsoft Edge"),
            "youtube"
        );
        assert_eq!(
            strip_browser_title_suffix("YouTube - Work - Microsoft Edge"),
            "youtube"
        );
        assert_eq!(
            strip_browser_title_suffix("YouTube - Daniel - Google Chrome"),
            "youtube"
        );
        assert_eq!(
            strip_browser_title_suffix("YouTube and 3 more pages - Daniel - Microsoft\u{200b} Edge"),
            "youtube"
        );
        assert_eq!(
            strip_browser_title_suffix("Me at the zoo - YouTube - Profile 1 - Microsoft\u{200b} Edge"),
            "me at the zoo - youtube"
        );
        assert_eq!(
            strip_browser_title_suffix("Me at the zoo - YouTube and 2 more pages - Work - Microsoft Edge"),
            "me at the zoo - youtube"
        );
        assert!(matches_site_or_keyword(
            "youtube.com",
            "YouTube and 2 more pages - Profile 1 - Microsoft\u{200b} Edge",
            "",
            ""
        ));
        assert!(matches_site_or_keyword(
            "youtube.com",
            "YouTube e mais 2 páginas - Personal - Microsoft\u{200b} Edge",
            "",
            ""
        ));
        assert!(matches_site_or_keyword(
            "youtube.com",
            "YouTube - Work - Microsoft Edge",
            "",
            ""
        ));
        assert!(matches_site_or_keyword(
            "youtube.com",
            "YouTube - Meu Perfil - Google Chrome",
            "",
            ""
        ));
        assert!(!matches_site_or_keyword(
            "youtube.com",
            "youtube - Pesquisa Google - Profile 1 - Microsoft\u{200b} Edge",
            "",
            ""
        ));
        assert!(!matches_site_or_keyword(
            "youtube.com",
            "youtube - Pesquisa Google - Daniel - Google Chrome",
            "",
            ""
        ));
    }

    #[test]
    fn windows_app_background_semantics_match_linux_focus_window_and_process() {
        let discord = AppTarget {
            name: "Discord".to_string(),
            exec: r"C:\Users\Alice\AppData\Local\Discord\Discord.exe".to_string(),
        };
        let notepad_focused = ActiveWindowDetails {
            class: "notepad".to_string(),
            initial_class: "notepad".to_string(),
            title: "Sem título - Bloco de Notas".to_string(),
            pid: 100,
            is_browser: false,
        };

        // 1. App em foco por classe normalizada sem .exe
        let discord_focused = ActiveWindowDetails {
            class: "discord".to_string(),
            initial_class: "discord".to_string(),
            title: "#geral - Discord".to_string(),
            pid: 200,
            is_browser: false,
        };
        assert_eq!(
            evaluate_app_target_activity_with_host(
                &discord,
                &discord_focused,
                "#geral - discord",
                &[],
                None,
                &mut |_| false,
            ),
            Some("App 'Discord' em foco".to_string())
        );

        // 2. Janela aberta em segundo plano
        let bg_win = WindowInfo {
            address: "0x200".to_string(),
            class: "discord".to_string(),
            initial_class: "discord".to_string(),
            title: "Discord".to_string(),
            pid: 200,
        };
        assert_eq!(
            evaluate_app_target_activity_with_host(
                &discord,
                &notepad_focused,
                "sem título - bloco de notas",
                &[bg_win],
                None,
                &mut |_| false,
            ),
            Some("App 'Discord' com janela aberta".to_string())
        );

        // 3. Minimizado na bandeja (sem janela visível), processo vivo em 2º plano
        assert_eq!(
            evaluate_app_target_activity_with_host(
                &discord,
                &notepad_focused,
                "sem título - bloco de notas",
                &[],
                None,
                &mut |exec| exec == discord.exec,
            ),
            Some("App 'Discord' em 2º plano".to_string())
        );
    }
}


/// Sets the optional "why" of a rule. Never loosens anything, so it is allowed under Anti-Burla.
pub fn set_rule_reason(entity_id: &str, reason: &str) -> Result<(), String> {
    let trimmed = reason.trim();
    let value: Option<&str> = if trimmed.is_empty() { None } else { Some(trimmed) };
    let conn = db::get_conn().lock();
    let n = conn
        .execute("UPDATE rules SET reason = ?1 WHERE entity_id = ?2", rusqlite::params![value, entity_id])
        .map_err(|e| e.to_string())?;
    drop(conn);
    if n == 0 {
        return Err("Regra não encontrada.".to_string());
    }
    db::bump_state_revision();
    Ok(())
}

/// Sets the optional Material icon name of a rule. Never loosens anything, so it is allowed under Anti-Burla.
pub fn set_rule_icon(entity_id: &str, icon: Option<&str>) -> Result<(), String> {
    let clean = icon.map(str::trim).filter(|s| !s.is_empty());
    let conn = db::get_conn().lock();
    let n = conn
        .execute("UPDATE rules SET icon = ?1 WHERE entity_id = ?2", rusqlite::params![clean, entity_id])
        .map_err(|e| e.to_string())?;
    drop(conn);
    if n == 0 {
        return Err("Regra não encontrada.".to_string());
    }
    db::bump_state_revision();
    Ok(())
}

pub const GLOBAL_BREATH_SECONDS_KEY: &str = "global_breath_seconds";

/// Returns the global breath countdown default (0, 5, 10, 20, or 30 seconds).
pub fn get_global_breath_seconds() -> i64 {
    let raw = db::try_get_conn()
        .and_then(|_| db::get_config(GLOBAL_BREATH_SECONDS_KEY))
        .and_then(|v| v.trim().parse::<i64>().ok())
        .unwrap_or(0);
    crate::attempts::normalize_breath_seconds(raw)
}

/// Sets `breath_seconds` for a single rule.
/// Turning off or reducing `breath_seconds` loosens the rule and is refused while Anti-Burla is active;
/// turning on or increasing is always allowed.
pub fn set_rule_breath_seconds(entity_id: &str, breath_seconds: i64) -> Result<(), String> {
    let next = crate::attempts::normalize_breath_seconds(breath_seconds);
    let current: i64 = {
        let conn = db::get_conn().lock();
        conn.query_row(
            "SELECT COALESCE(breath_seconds, 0) FROM rules WHERE entity_id = ?1",
            [entity_id],
            |r| r.get(0),
        )
        .map_err(|_| "Regra não encontrada.".to_string())?
    };

    if get_anti_cheat_state().is_active && next < current {
        return Err("Modo Anti-Burla ativo! Reduzir ou desligar o respiro antes de abrir é proibido até o Anti-Burla ser desativado.".to_string());
    }

    let now = crate::trusted_time::now_secs();
    {
        let conn = db::get_conn().lock();
        conn.execute(
            "UPDATE rules SET breath_seconds = ?1, updated_at_utc = ?2 WHERE entity_id = ?3",
            rusqlite::params![next, now, entity_id],
        )
        .map_err(|e| e.to_string())?;
    }
    db::bump_state_revision();
    Ok(())
}

/// Sets the global breath countdown and applies it to all rules.
/// Under Anti-Burla, refused if it would reduce the global default or any existing rule's `breath_seconds`.
pub fn apply_global_breath_seconds(breath_seconds: i64) -> Result<(), String> {
    let next = crate::attempts::normalize_breath_seconds(breath_seconds);
    let current_global = get_global_breath_seconds();
    if get_anti_cheat_state().is_active {
        if next < current_global {
            return Err("Modo Anti-Burla ativo! Reduzir ou desligar o respiro antes de abrir é proibido até o Anti-Burla ser desativado.".to_string());
        }
        let max_rule_breath: i64 = {
            let conn = db::get_conn().lock();
            conn.query_row(
                "SELECT COALESCE(MAX(COALESCE(breath_seconds, 0)), 0) FROM rules",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0)
        };
        if next < max_rule_breath {
            return Err("Modo Anti-Burla ativo! Aplicar um respiro menor que o de uma regra existente é proibido.".to_string());
        }
    }

    let now = crate::trusted_time::now_secs();
    db::set_config(GLOBAL_BREATH_SECONDS_KEY, &next.to_string()).map_err(|e| e.to_string())?;
    {
        let conn = db::get_conn().lock();
        conn.execute(
            "UPDATE rules SET breath_seconds = ?1, updated_at_utc = ?2",
            rusqlite::params![next, now],
        )
        .map_err(|e| e.to_string())?;
    }
    db::bump_state_revision();
    Ok(())
}

/// Closes desktop windows/processes for `entity_id` (and optional `address`) when user gives up in breath screen.
pub fn close_breath_target(entity_id: &str, address: &str) {
    let _close_dbg = enter_close_debug("respiro_desistiu", "engine::close_breath_target");
    let clean_addr = address.trim();
    if !clean_addr.is_empty() {
        let _ = close_window_by_address_logged(
            crate::platform::current().active_window(),
            clean_addr,
            "respiro_desistiu",
            "engine::close_breath_target",
        );
    }
    let Some(conn_mutex) = db::try_get_conn() else {
        return;
    };
    let rule_info: Option<(String, String, String)> = {
        let conn = conn_mutex.lock();
        conn.query_row(
            "SELECT display_name, COALESCE(target_type, 'APP'), COALESCE(pattern, '') FROM rules WHERE entity_id = ?1",
            [entity_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok()
    };
    let Some((display_name, target_type, pattern)) = rule_info else {
        return;
    };
    let windows = ActivityDetector::get_all_windows_info();
    let aw = crate::platform::current().active_window();
    let close_app = |app: &AppTarget| {
        close_app_target_with(
            app,
            "respiro_desistiu",
            "engine::close_breath_target",
            &windows,
            aw,
            &mut |exec| {
                tick_debug_record_close_action(
                    "kill_processes",
                    exec,
                    "respiro_desistiu",
                    "engine::close_breath_target",
                );
                get_detector().lock().kill_processes(exec);
            },
            &mut |pid| {
                tick_debug_record_close_action(
                    "kill_pid_tree",
                    &pid.to_string(),
                    "respiro_desistiu",
                    "engine::close_breath_target",
                );
                get_detector().lock().kill_pid_tree(pid);
            },
            &mut |app_id, game_name| {
                tick_debug_record_close_action(
                    "kill_steam_appid_processes",
                    game_name,
                    "respiro_desistiu",
                    "engine::close_breath_target",
                );
                get_detector()
                    .lock()
                    .kill_steam_appid_processes(app_id.unwrap_or(0), game_name);
                ActivityDetector::close_game_window_only(game_name, app_id);
            },
        );
    };
    if target_type == "GROUP" {
        let (apps, _) = parse_group_pattern_rich(&pattern);
        for app in apps {
            close_app(&app);
        }
    } else if target_type == "APP" {
        let proc_target = if pattern.is_empty() { entity_id } else { &pattern };
        close_app(&AppTarget { name: display_name, exec: proc_target.to_string() });
    }
}

#[cfg(test)]
mod breath_tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn init_temp_db(tag: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let db_file = std::env::temp_dir().join(format!("chronos_breath_{tag}_{nanos}.db"));
        let _ = std::fs::remove_file(&db_file);
        db::init_db(db_file.to_str().unwrap()).unwrap();
        db_file
    }

    #[test]
    fn breath_anti_cheat_allows_increase_and_blocks_decrease() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("ac");

        save_rule("r1", "Discord", 1800, "SELF_CONTROL", "APP", "discord", None, None).unwrap();
        save_rule("r2", "Steam", 1800, "SELF_CONTROL", "APP", "steam", None, None).unwrap();
        set_rule_breath_seconds("r1", 10).unwrap();
        assert_eq!(get_all_rules().iter().find(|r| r.entity_id == "r1").unwrap().breath_seconds, 10);

        enable_anti_cheat("CHALLENGE", None).unwrap();

        // Increasing or turning on breath is free under Anti-Burla.
        set_rule_breath_seconds("r1", 20).expect("increase breath allowed");
        set_rule_breath_seconds("r2", 5).expect("turning on breath allowed");

        // Decreasing or turning off breath is loosening -> refused under Anti-Burla.
        assert!(set_rule_breath_seconds("r1", 10).is_err());
        assert!(set_rule_breath_seconds("r1", 0).is_err());

        // Global apply: increasing >= max(rules) allowed; decreasing below any rule refused.
        assert!(apply_global_breath_seconds(10).is_err());
        apply_global_breath_seconds(30).expect("global increase allowed");
        assert_eq!(get_global_breath_seconds(), 30);
        assert!(apply_global_breath_seconds(20).is_err());
        assert!(apply_global_breath_seconds(0).is_err());

        // Foreground evaluation respects breath_seconds and 10-min grace window.
        let t0 = 1_750_040_000;
        let d1 = evaluate_foreground("discord", t0);
        assert!(!d1.is_blocked);
        assert_eq!(d1.breath_seconds, 30);
        assert!(d1.requires_breath);

        crate::attempts::grant_breath_grace_at("r1", t0).unwrap();
        let d2 = evaluate_foreground("discord", t0 + 300);
        assert!(!d2.requires_breath);
        assert_eq!(d2.breath_grace_until_utc, Some(t0 + 600));
        let d3 = evaluate_foreground("discord", t0 + 600);
        assert!(d3.requires_breath);

        let _ = debug_disable_anti_cheat();
        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn site_block_fallback_records_attempt_minimizes_browser_and_publishes_block_without_extension() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("site_fallback");

        let now_ms = 1_750_000_000_000i64;
        assert!(!extension_is_handling_site("example.com", None, now_ms));
        let fresh_matching = serde_json::json!({
            "url": "https://example.com/",
            "title": "Example Domain",
            "timestamp_ms": now_ms - 500,
        });
        assert!(extension_is_handling_site("example.com", Some(&fresh_matching), now_ms));
        let stale_matching = serde_json::json!({
            "url": "https://example.com/",
            "title": "Example Domain",
            "timestamp_ms": now_ms - 5000,
        });
        assert!(!extension_is_handling_site("example.com", Some(&stale_matching), now_ms));

        let closed_tabs = std::cell::RefCell::new(Vec::<String>::new());
        let minimized = std::cell::RefCell::new(Vec::<String>::new());
        let published = std::cell::RefCell::new(Vec::<(String, String, String)>::new());
        enforce_site_target_block_with(
            "qa_site",
            "example.com",
            "forced",
            Some("0x1234"),
            &|_, _| false,
            &|addr| {
                closed_tabs.borrow_mut().push(addr.to_string());
                true
            },
            &|addr| minimized.borrow_mut().push(addr.to_string()),
            &|site, reason, rule| {
                published
                    .borrow_mut()
                    .push((site.to_string(), reason.to_string(), rule.to_string()))
            },
        );

        assert_eq!(*closed_tabs.borrow(), vec!["0x1234".to_string()]);
        assert!(minimized.borrow().is_empty(), "closing tab succeeds -> never minimize browser in loop");
        assert_eq!(
            *published.borrow(),
            vec![("example.com".to_string(), "forced".to_string(), "qa_site".to_string())]
        );
        assert_eq!(crate::attempts::attempts_today_for_rule("qa_site"), 1);

        // ADULT-OVERLAY-REASON: caminho nativo +18 com navigate_tab falhando publica reason "adult"
        let adult_published = std::cell::RefCell::new(Vec::<(String, String, String)>::new());
        let active = crate::detector::ActiveWindowDetails {
            class: "msedge".to_string(),
            title: "sexogsamfunn.no".to_string(),
            is_browser: true,
            ..Default::default()
        };
        let blocked = enforce_native_adult_for_browser_with(
            &active,
            "https://sexogsamfunn.no/",
            "sexogsamfunn.no",
            true,
            &[],
            &|_url, _title| {
                Some(crate::adult::AdultHit {
                    method: "domain",
                    detail: "sexogsamfunn.no".to_string(),
                })
            },
            &|_| Some("0x1234".to_string()),
            &|_, _| false,
            &|_| true,
            &|_| {},
            &|site, reason, rule| {
                adult_published
                    .borrow_mut()
                    .push((site.to_string(), reason.to_string(), rule.to_string()))
            },
        );
        assert!(blocked);
        assert_eq!(
            *adult_published.borrow(),
            vec![(
                "sexogsamfunn.no".to_string(),
                "adult".to_string(),
                "adult_filter".to_string()
            )]
        );

        // BLOCK-PAGE: navegar a aba para /blocked dispensa fechar aba e tela de bloqueio; e a
        // mesma tentativa em menos de 10 s não conta de novo.
        let navigated = std::cell::RefCell::new(Vec::<(String, String)>::new());
        let published_nav = std::cell::RefCell::new(0usize);
        for _ in 0..2 {
            enforce_site_target_block_with(
                "qa_nav",
                "example.org",
                "forced",
                Some("0x9999"),
                &|addr, url| {
                    navigated.borrow_mut().push((addr.to_string(), url.to_string()));
                    true
                },
                &|_| panic!("não deve fechar a aba quando a navegação funciona"),
                &|_| panic!("não deve minimizar"),
                &|_, _, _| *published_nav.borrow_mut() += 1,
            );
        }
        assert_eq!(navigated.borrow().len(), 2);
        let url = &navigated.borrow()[0].1;
        assert!(
            url.starts_with(&format!("http://127.0.0.1:{}/blocked?entity=qa_nav&site=example.org", crate::profile::api_port())),
            "{url}"
        );
        assert!(url.ends_with("&url=https%3A%2F%2Fexample.org&via=nav"), "{url}");
        assert_eq!(*published_nav.borrow(), 0);
        assert_eq!(crate::attempts::attempts_today_for_rule("qa_nav"), 1);
        assert!(!blocked_page_url("x", "Jogo Qualquer").contains("&url="));
        assert!(is_chronos_block_page_title("Site Indisponível - Chronos - Profile 1 - Microsoft\u{200b} Edge"));
        assert!(is_chronos_block_page_title("Conteúdo Adulto Bloqueado - Chronos — Mozilla Firefox"));
        assert!(!is_chronos_block_page_title("Example Domain - Profile 1 - Microsoft Edge"));
        // Voltar da página para o site logo em seguida não conta tentativa.
        note_block_page_seen(std::time::Instant::now());
        enforce_site_target_block_with("qa_nav", "example.org", "forced", Some("0x9"), &|_, _| true, &|_| true, &|_| {}, &|_, _, _| {});
        assert_eq!(crate::attempts::attempts_today_for_rule("qa_nav"), 1);
        *LAST_BLOCK_PAGE_SEEN.lock().unwrap() = None;

        // When closing the tab is unsupported/unavailable, falls back to minimizing the window.
        let minimized_fallback = std::cell::RefCell::new(Vec::<String>::new());
        enforce_site_target_block_with(
            "qa_site",
            "example.com",
            "forced",
            Some("0x5678"),
            &|_, _| false,
            &|_| false,
            &|addr| minimized_fallback.borrow_mut().push(addr.to_string()),
            &|_, _, _| {},
        );
        assert_eq!(*minimized_fallback.borrow(), vec!["0x5678".to_string()]);

        // EXT-W5: com extensão conectada naquele navegador, o caminho nativo NÃO age na aba;
        // em outro navegador sem extensão (ou relatório vencido > 60 s), continua agindo.
        let edge_win = crate::detector::ActiveWindowDetails {
            class: "msedge".into(),
            initial_class: "msedge".into(),
            title: "Example Domain - Profile 1 - Microsoft Edge".into(),
            pid: 100,
            is_browser: true,
        };
        let chrome_win = crate::detector::ActiveWindowDetails {
            class: "chrome".into(),
            initial_class: "chrome".into(),
            title: "Example Domain - Google Chrome".into(),
            pid: 200,
            is_browser: true,
        };
        let fx_win = crate::detector::ActiveWindowDetails {
            class: "firefox".into(),
            initial_class: "firefox".into(),
            title: "Example Domain — Mozilla Firefox".into(),
            pid: 300,
            is_browser: true,
        };
        let edge_connected = vec![("edge".to_string(), "1.1.200".to_string(), 1_500)];
        assert!(
            !should_run_native_site_block_with(&edge_win, "example.com", &edge_connected, None, now_ms, &[]),
            "Edge com extensão conectada não deve acionar UIA/native block"
        );
        assert!(
            should_run_native_site_block_with(&chrome_win, "example.com", &edge_connected, None, now_ms, &[]),
            "Chrome sem extensão deve manter caminho nativo mesmo com Edge conectado"
        );
        assert!(
            should_run_native_site_block_with(&fx_win, "example.com", &edge_connected, None, now_ms, &[]),
            "Firefox sem extensão deve manter caminho nativo"
        );
        let stale_edge = vec![("edge".to_string(), "1.1.200".to_string(), 75_000)];
        assert!(
            should_run_native_site_block_with(&edge_win, "example.com", &stale_edge, None, now_ms, &[]),
            "Edge com relatório expirado (> 60 s) deve voltar ao caminho nativo"
        );
        let fx_connected = vec![("firefox".to_string(), "1.1.200".to_string(), 5_000)];
        assert!(
            !should_run_native_site_block_with(&fx_win, "example.com", &fx_connected, None, now_ms, &[]),
            "Firefox com extensão conectada não deve acionar caminho nativo"
        );

        let _ = std::fs::remove_file(db_file);
    }

    #[cfg(unix)]
    struct Core1TzAndClockGuard {
        prev_tz: Option<std::ffi::OsString>,
    }

    #[cfg(unix)]
    impl Core1TzAndClockGuard {
        fn set(tz: &str, now_secs: i64) -> Self {
            extern "C" {
                fn tzset();
            }
            let prev_tz = std::env::var_os("TZ");
            std::env::set_var("TZ", tz);
            unsafe {
                tzset();
            }
            let sys_now = crate::trusted_time::system_now_secs();
            crate::trusted_time::set_runtime_offset(now_secs - sys_now);
            Self { prev_tz }
        }

        fn move_to(now_secs: i64) {
            let sys_now = crate::trusted_time::system_now_secs();
            crate::trusted_time::set_runtime_offset(now_secs - sys_now);
        }
    }

    #[cfg(unix)]
    impl Drop for Core1TzAndClockGuard {
        fn drop(&mut self) {
            extern "C" {
                fn tzset();
            }
            crate::trusted_time::clear_runtime_offset();
            match &self.prev_tz {
                Some(v) => std::env::set_var("TZ", v),
                None => std::env::remove_var("TZ"),
            }
            unsafe {
                tzset();
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn x1_local_midnight_for_quotas_unlock_metrics_and_streak_in_utc_minus_3_and_plus_9() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("x1_local_midnight");
        db::set_config("device_id", "DEV-X1").unwrap();

        save_rule(
            "yt_x1",
            "YouTube",
            600,
            "SELF_CONTROL",
            "APP",
            "com.google.android.youtube",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("yt_x1");

        // --- 1) UTC-3 ("BRT3") ---
        // 2026-11-26 22:38:00 -03:00 == 2026-11-27 01:38:00 UTC (already Nov 27 in UTC!)
        // Local midnight of 2026-11-27 00:00:00 -03:00 == 2026-11-27 03:00:00 UTC.
        let day_utc_27 = crate::holidays::to_days(2026, 11, 27) * 86400;
        let brt_2050 = day_utc_27 - 10 * 60; // 20:50 -03:00 == 23:50 UTC Nov 26
        let brt_2110 = day_utc_27 + 10 * 60; // 21:10 -03:00 == 00:10 UTC Nov 27
        let brt_2238 = day_utc_27 + 3600 + 38 * 60; // 22:38 -03:00 == 01:38 UTC Nov 27
        let brt_next_0005 = day_utc_27 + 3 * 3600 + 5 * 60; // 00:05 -03:00 Nov 27
        let _guard = Core1TzAndClockGuard::set("BRT3", brt_2238);

        // 300s at 20:50 -03:00 and 300s at 21:10 -03:00 belong to the SAME local day (Nov 26 -03:00).
        assert!(record_usage_interval("com.google.android.youtube", brt_2050, brt_2050 + 300));
        assert!(record_usage_interval("com.google.android.youtube", brt_2110, brt_2110 + 300));

        let fg_brt = evaluate_foreground("com.google.android.youtube", brt_2238);
        assert!(fg_brt.is_blocked);
        assert_eq!(fg_brt.reason, "quota");
        assert_eq!(fg_brt.consumed_seconds, 600);
        // Must unlock at 00:00 -03:00 (1h 22min = 4920s), NOT 21:00 tomorrow (22h 22min).
        assert_eq!(fg_brt.seconds_until_unlock, Some(4920));

        let statuses_brt = get_all_site_rules_status();
        let st_brt = statuses_brt.iter().find(|s| s.entity_id == "yt_x1").unwrap();
        assert_eq!(st_brt.consumed_seconds, 600);
        assert!(st_brt.is_blocked);

        let analytics_brt = db::get_analytics_summary().unwrap();
        assert_eq!(analytics_brt.total_consumed_today_seconds, 600);

        // After local midnight (00:05 -03:00), daily quota resets to 0!
        Core1TzAndClockGuard::move_to(brt_next_0005);
        let fg_brt_next = evaluate_foreground("com.google.android.youtube", brt_next_0005);
        assert!(!fg_brt_next.is_blocked);
        assert_eq!(fg_brt_next.consumed_seconds, 0);
        assert_eq!(fg_brt_next.remaining_seconds, 600);
        let analytics_brt_next = db::get_analytics_summary().unwrap();
        assert_eq!(analytics_brt_next.total_consumed_today_seconds, 0);
        assert!(crate::streak::get_streak().current >= 1);

        drop(_guard);

        // --- 2) UTC+9 ("JST-9") ---
        save_rule(
            "yt_jst",
            "YouTube JST",
            600,
            "SELF_CONTROL",
            "APP",
            "com.example.jst.video",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("yt_jst");

        // 2026-11-28 01:00:00 +09:00 == 2026-11-27 16:00:00 UTC (still Nov 27 in UTC!).
        // Local midnight today: 2026-11-28 00:00:00 +09:00 == 2026-11-27 15:00:00 UTC.
        // Next local midnight:  2026-11-29 00:00:00 +09:00 == 2026-11-28 15:00:00 UTC.
        let day_utc_27_start = crate::holidays::to_days(2026, 11, 27) * 86400;
        let jst_yesterday_2350 = day_utc_27_start + 14 * 3600 + 50 * 60; // 23:50 +09:00 Nov 27
        let jst_today_0010 = day_utc_27_start + 15 * 3600 + 10 * 60;     // 00:10 +09:00 Nov 28
        let jst_today_0100 = day_utc_27_start + 16 * 3600;               // 01:00 +09:00 Nov 28
        let _guard_jst = Core1TzAndClockGuard::set("JST-9", jst_today_0100);

        // 200s yesterday (23:50 +09:00) must NOT count toward today; 600s at 00:10 +09:00 exhausts quota today.
        assert!(record_usage_interval("com.example.jst.video", jst_yesterday_2350, jst_yesterday_2350 + 200));
        assert!(record_usage_interval("com.example.jst.video", jst_today_0010, jst_today_0010 + 600));

        let fg_jst = evaluate_foreground("com.example.jst.video", jst_today_0100);
        assert!(fg_jst.is_blocked);
        assert_eq!(fg_jst.reason, "quota");
        assert_eq!(fg_jst.consumed_seconds, 600);
        // Must unlock at 00:00 +09:00 tomorrow (23h = 82800s), NOT 00:00 UTC (8h).
        assert_eq!(fg_jst.seconds_until_unlock, Some(23 * 3600));

        let statuses_jst = get_all_site_rules_status();
        let st_jst = statuses_jst.iter().find(|s| s.entity_id == "yt_jst").unwrap();
        assert_eq!(st_jst.consumed_seconds, 600);
        assert!(st_jst.is_blocked);

        let analytics_jst = db::get_analytics_summary().unwrap();
        assert_eq!(analytics_jst.total_consumed_today_seconds, 600);
        assert!(crate::streak::get_streak().current >= 1);

        drop(_guard_jst);
        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn a17_ratchet_and_anticheat_refuse_every_loosening_path_and_allow_tightening() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("a17_ratchet");

        // 1) Full-block rule locked by ratchet: enabling weekend/holiday quota, unlocking, or deleting must fail.
        save_rule(
            "full_locked",
            "Bloqueio Total",
            3600,
            "SELF_CONTROL",
            "APP",
            "com.example.game",
            None,
            None,
        )
        .unwrap();
        toggle_entity_block("full_locked", true).unwrap();
        assert!(activate_ratchet_lock("full_locked", 24));

        assert!(
            save_rule(
                "full_locked",
                "Bloqueio Total",
                3600,
                "SELF_CONTROL",
                "APP",
                "com.example.game",
                Some(10800),
                None,
            )
            .is_err(),
            "enabling weekend quota on locked full-block rule must be refused"
        );
        assert!(
            crate::holidays::set_holiday_quota("full_locked", Some(14400), false).is_err(),
            "enabling holiday quota on locked full-block rule must be refused"
        );
        assert!(
            toggle_entity_block("full_locked", false).is_err(),
            "disabling full block on locked rule must be refused"
        );
        assert!(
            delete_rule("full_locked").is_err(),
            "deleting locked rule must be refused"
        );
        assert!(
            !update_quota_ratchet("full_locked", 7200).success,
            "raising daily quota on locked full-block rule must be refused"
        );

        // 2) Quota rule locked by ratchet: check every tightening/loosening path.
        let sched_all = r#"{"days":[1,2,3,4,5,6,7],"time_window_enabled":true,"time_window_start":"08:00","time_window_end":"18:00","time_window_mode":"BLOCK_INSIDE"}"#;
        save_rule(
            "quota_locked",
            "Redes",
            1800,
            "SELF_CONTROL",
            "GROUP",
            r#"{"apps":[{"name":"Instagram","exec":"com.instagram.android"}],"sites":["tiktok.com"]}"#,
            None,
            Some(sched_all),
        )
        .unwrap();
        assert!(activate_ratchet_lock("quota_locked", 24));

        // Daily quota increase refused
        assert!(save_rule(
            "quota_locked",
            "Redes",
            3600,
            "SELF_CONTROL",
            "GROUP",
            r#"{"apps":[{"name":"Instagram","exec":"com.instagram.android"}],"sites":["tiktok.com"]}"#,
            None,
            Some(sched_all),
        )
        .is_err());

        // Weekend quota > daily refused; < daily allowed; then removing weekend quota (falling back to 1800 > 900) refused
        assert!(save_rule(
            "quota_locked",
            "Redes",
            1800,
            "SELF_CONTROL",
            "GROUP",
            r#"{"apps":[{"name":"Instagram","exec":"com.instagram.android"}],"sites":["tiktok.com"]}"#,
            Some(3600),
            Some(sched_all),
        )
        .is_err());
        save_rule(
            "quota_locked",
            "Redes",
            1800,
            "SELF_CONTROL",
            "GROUP",
            r#"{"apps":[{"name":"Instagram","exec":"com.instagram.android"}],"sites":["tiktok.com"]}"#,
            Some(900),
            Some(sched_all),
        )
        .unwrap();
        assert!(save_rule(
            "quota_locked",
            "Redes",
            1800,
            "SELF_CONTROL",
            "GROUP",
            r#"{"apps":[{"name":"Instagram","exec":"com.instagram.android"}],"sites":["tiktok.com"]}"#,
            None,
            Some(sched_all),
        )
        .is_err());

        // Holiday quota > min(daily, weekend)=900 refused; <= 900 allowed; raising or clearing refused
        assert!(crate::holidays::set_holiday_quota("quota_locked", Some(1800), false).is_err());
        crate::holidays::set_holiday_quota("quota_locked", Some(600), false).unwrap();
        assert!(crate::holidays::set_holiday_quota("quota_locked", Some(900), false).is_err());
        assert!(crate::holidays::set_holiday_quota("quota_locked", None, false).is_err());

        // Removing active days refused
        let sched_weekdays = r#"{"days":[1,2,3,4,5],"time_window_enabled":true,"time_window_start":"08:00","time_window_end":"18:00","time_window_mode":"BLOCK_INSIDE"}"#;
        assert!(save_rule(
            "quota_locked",
            "Redes",
            1800,
            "SELF_CONTROL",
            "GROUP",
            r#"{"apps":[{"name":"Instagram","exec":"com.instagram.android"}],"sites":["tiktok.com"]}"#,
            Some(900),
            Some(sched_weekdays),
        )
        .is_err());

        // Shrinking or disabling time window refused; expanding block window allowed
        let sched_shrunk = r#"{"days":[1,2,3,4,5,6,7],"time_window_enabled":true,"time_window_start":"09:00","time_window_end":"17:00","time_window_mode":"BLOCK_INSIDE"}"#;
        let sched_tw_off = r#"{"days":[1,2,3,4,5,6,7],"time_window_enabled":false}"#;
        let sched_expanded = r#"{"days":[1,2,3,4,5,6,7],"time_window_enabled":true,"time_window_start":"07:00","time_window_end":"19:00","time_window_mode":"BLOCK_INSIDE"}"#;
        assert!(save_rule(
            "quota_locked",
            "Redes",
            1800,
            "SELF_CONTROL",
            "GROUP",
            r#"{"apps":[{"name":"Instagram","exec":"com.instagram.android"}],"sites":["tiktok.com"]}"#,
            Some(900),
            Some(sched_shrunk),
        )
        .is_err());
        assert!(save_rule(
            "quota_locked",
            "Redes",
            1800,
            "SELF_CONTROL",
            "GROUP",
            r#"{"apps":[{"name":"Instagram","exec":"com.instagram.android"}],"sites":["tiktok.com"]}"#,
            Some(900),
            Some(sched_tw_off),
        )
        .is_err());
        save_rule(
            "quota_locked",
            "Redes",
            1800,
            "SELF_CONTROL",
            "GROUP",
            r#"{"apps":[{"name":"Instagram","exec":"com.instagram.android"}],"sites":["tiktok.com"]}"#,
            Some(900),
            Some(sched_expanded),
        )
        .unwrap();

        // Removing an app or site refused; adding an app & lowering daily quota allowed
        assert!(save_rule(
            "quota_locked",
            "Redes",
            1800,
            "SELF_CONTROL",
            "GROUP",
            r#"{"apps":[],"sites":["tiktok.com"]}"#,
            Some(900),
            Some(sched_expanded),
        )
        .is_err());
        assert!(save_rule(
            "quota_locked",
            "Redes",
            1800,
            "SELF_CONTROL",
            "GROUP",
            r#"{"apps":[{"name":"Instagram","exec":"com.instagram.android"}],"sites":[]}"#,
            Some(900),
            Some(sched_expanded),
        )
        .is_err());
        save_rule(
            "quota_locked",
            "Redes",
            1200,
            "SELF_CONTROL",
            "GROUP",
            r#"{"apps":[{"name":"Instagram","exec":"com.instagram.android"},{"name":"Reddit","exec":"com.reddit.frontpage"}],"sites":["tiktok.com","x.com"]}"#,
            Some(900),
            Some(sched_expanded),
        )
        .unwrap();

        // 3) Anti-Burla (CHALLENGE) also refuses holiday quota on full-block & above-baseline rules
        enable_anti_cheat("CHALLENGE", None).unwrap();
        assert!(crate::holidays::set_holiday_quota("full_locked", Some(3600), true).is_err());
        assert!(crate::holidays::set_holiday_quota("quota_locked", Some(900), true).is_err());
        assert!(toggle_entity_block("full_locked", false).is_err());
        assert!(delete_rule("quota_locked").is_err());
        let _ = debug_disable_anti_cheat();

        let _ = std::fs::remove_file(db_file);
    }

    #[cfg(unix)]
    #[test]
    fn a18_emergency_token_unlocks_for_1h_today_only_and_starts_24h_leisure_lock_after() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("a18_emergency_token");
        db::set_config("device_id", "DEV-A18").unwrap();

        // Day 1 10:00 -03:00 == 13:00 UTC
        let day1_10am = crate::holidays::to_days(2026, 11, 26) * 86400 + 13 * 3600;
        let _guard = Core1TzAndClockGuard::set("BRT3", day1_10am);

        save_rule(
            "yt_tok",
            "YouTube",
            1800,
            "SELF_CONTROL",
            "APP",
            "com.google.android.youtube",
            None,
            None,
        )
        .unwrap();
        save_rule(
            "ig_tok",
            "Instagram",
            1800,
            "SELF_CONTROL",
            "APP",
            "com.instagram.android",
            None,
            None,
        )
        .unwrap();
        assert!(activate_ratchet_lock("yt_tok", 72));
        LAST_NONCOUNTED.lock().remove("yt_tok");

        // Exhaust YouTube's 1800s quota before 10:00
        assert!(record_usage_interval("com.google.android.youtube", day1_10am - 1800, day1_10am));
        let blocked_before = evaluate_foreground("com.google.android.youtube", day1_10am);
        assert!(blocked_before.is_blocked);
        assert_eq!(blocked_before.reason, "quota");

        // Consume emergency token at 10:00
        let res = use_emergency_token("yt_tok");
        assert!(res.success, "token use must succeed: {}", res.message);
        assert_eq!(db::get_database_stats().unwrap().emergency_tokens, 1);

        // Rule's stored daily_quota_seconds must NEVER be mutated (no permanent ratchet bypass!)
        let stored_quota = get_all_rules()
            .into_iter()
            .find(|r| r.entity_id == "yt_tok")
            .unwrap()
            .daily_quota_seconds;
        assert_eq!(stored_quota, 1800, "daily_quota_seconds must remain 1800 permanently");

        // During the extra hour (10:01): YouTube is UNBLOCKED with ~1h remaining!
        Core1TzAndClockGuard::move_to(day1_10am + 60);
        let during_extra = evaluate_foreground("com.google.android.youtube", day1_10am + 60);
        assert!(!during_extra.is_blocked, "YouTube must be unblocked during emergency hour");
        assert_eq!(during_extra.remaining_seconds, 3600);
        assert_eq!(during_extra.daily_quota_seconds, 5400);

        // Second token cannot be consumed while an extra hour is already active
        assert!(!use_emergency_token("yt_tok").success);

        // Use 30 minutes of the extra hour -> still unblocked with 30 minutes left
        assert!(record_usage_interval(
            "com.google.android.youtube",
            day1_10am + 60,
            day1_10am + 1860
        ));
        let mid_extra = evaluate_foreground("com.google.android.youtube", day1_10am + 1860);
        assert!(!mid_extra.is_blocked);
        assert_eq!(mid_extra.remaining_seconds, 1800);

        // At 11:00 (+3600s, right after extra hour): 24h mandatory leisure lock starts!
        let lock_start = day1_10am + 3600;
        Core1TzAndClockGuard::move_to(lock_start);
        let after_hour_yt = evaluate_foreground("com.google.android.youtube", lock_start);
        assert!(after_hour_yt.is_blocked);
        assert_eq!(after_hour_yt.reason, "leisure");
        assert_eq!(after_hour_yt.seconds_until_unlock, Some(86400));

        let after_hour_ig = evaluate_foreground("com.instagram.android", lock_start);
        assert!(after_hour_ig.is_blocked);
        assert_eq!(after_hour_ig.reason, "leisure");
        assert_eq!(after_hour_ig.seconds_until_unlock, Some(86400));

        // Cannot spend 2nd token while leisure penalty is active
        assert!(!use_emergency_token("yt_tok").success);

        // After 24h penalty finishes (Day 2 11:01 -03:00): leisure lock is over AND quota is back to 1800!
        let day2_after_penalty = lock_start + 86400 + 60;
        Core1TzAndClockGuard::move_to(day2_after_penalty);
        let next_day_yt = evaluate_foreground("com.google.android.youtube", day2_after_penalty);
        assert!(!next_day_yt.is_blocked);
        assert_eq!(next_day_yt.daily_quota_seconds, 1800, "extra hour must only apply on the day it was used");
        assert_eq!(next_day_yt.remaining_seconds, 1800);

        drop(_guard);
        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn match1_strict_domain_path_idn_and_foreground_whitelist() {
        let _guard = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_match1_engine_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");

        // Edge cases in matches_site_or_keyword
        assert!(matches_site_or_keyword("youtube.com/shorts", "", "https://www.youtube.com/shorts/abc", ""));
        assert!(!matches_site_or_keyword("youtube.com/shorts", "", "https://www.youtube.com/watch?v=123", ""));
        assert!(!matches_site_or_keyword("youtube.com/shorts", "", "https://www.youtube.com/watch?next=/shorts", ""));
        assert!(!matches_site_or_keyword("youtube.com/shorts", "", "https://www.youtube.com/shorts_other", ""));
        assert!(matches_site_or_keyword("HTTPS://WWW.GITHUB.COM.", "", "https://gist.github.com:8443/a", ""));
        assert!(!matches_site_or_keyword("github.com", "", "https://github.com.evil.io/", ""));
        assert!(matches_site_or_keyword("reddit.com", "", "http://google.com@reddit.com/r/rust", ""));
        assert!(!matches_site_or_keyword("google.com", "", "http://google.com@reddit.com/r/rust", ""));
        assert!(matches_site_or_keyword("münchen.de", "", "https://xn--mnchen-3ya.de/info", ""));
        assert!(matches_site_or_keyword("xn--mnchen-3ya.de", "", "https://MÜNCHEN.de/info", ""));

        // Foreground / Android whitelist must NOT do substring matching
        save_rule("x_site", "X", 0, "SELF_CONTROL", "SITE", "x.com", None, None).unwrap();
        toggle_entity_block("x_site", true).unwrap();
        save_rule("nf_site", "Netflix", 0, "SELF_CONTROL", "SITE", "netflix.com", None, None).unwrap();
        toggle_entity_block("nf_site", true).unwrap();
        save_rule("ex_site", "MyExample", 0, "SELF_CONTROL", "SITE", "myexample.org", None, None).unwrap();
        toggle_entity_block("ex_site", true).unwrap();
        save_rule("gh_evil", "Evil", 0, "SELF_CONTROL", "SITE", "github.com.evil.io", None, None).unwrap();
        toggle_entity_block("gh_evil", true).unwrap();
        save_rule("lc_site", "LeetCode", 0, "SELF_CONTROL", "SITE", "leetcode.com", None, None).unwrap();
        toggle_entity_block("lc_site", true).unwrap();

        db::save_whitelist_group(
            "wl_m1",
            "WL",
            r#"{"apps":[{"name":"Code","exec":"code"}],"sites":["github.com","x.com","example.org"]}"#,
        )
        .unwrap();

        let now = crate::trusted_time::now_secs();
        assert!(!evaluate_foreground("netflix.com", now).is_whitelisted);
        assert!(evaluate_foreground("netflix.com", now).is_blocked);
        assert!(!evaluate_foreground("myexample.org", now).is_whitelisted);
        assert!(evaluate_foreground("myexample.org", now).is_blocked);
        assert!(!evaluate_foreground("github.com.evil.io", now).is_whitelisted);
        assert!(evaluate_foreground("github.com.evil.io", now).is_blocked);
        assert!(!evaluate_foreground("leetcode.com", now).is_whitelisted);
        assert!(evaluate_foreground("leetcode.com", now).is_blocked);
        assert!(evaluate_foreground("gist.github.com", now).is_whitelisted);

        drop(_guard);
        let _ = std::fs::remove_file(db_file);
    }

    #[cfg(unix)]
    #[test]
    fn parent_token_refuses_guardian_managed_rule_preserves_own_and_unpaired_and_missing() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("parent_token_engine");
        db::set_config("device_id", "DEV-FILHO").unwrap();
        db::set_config("app_mode", "PARENTAL").unwrap();
        db::set_config("device_role", "CHILD").unwrap();

        let day1_10am = crate::holidays::to_days(2026, 11, 26) * 86400 + 13 * 3600;
        let _guard = Core1TzAndClockGuard::set("BRT3", day1_10am);

        {
            let conn = db::get_conn().lock();
            conn.execute(
                "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, updated_at_utc, target_type, pattern, guardian_managed, origin_device_id)
                 VALUES ('yt_parent', 'YouTube Pai', 1800, 0, 'PARENTAL', ?1, 'SITE', 'youtube.com', 1, 'DEV-PAI')",
                [day1_10am],
            )
            .unwrap();
        }
        save_rule(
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

        // Exhaust quota on both rules
        assert!(record_usage_interval("youtube.com", day1_10am - 1800, day1_10am));
        assert!(record_usage_interval("instagram.com", day1_10am - 1800, day1_10am));
        assert!(evaluate_foreground("youtube.com", day1_10am).is_blocked);
        assert!(evaluate_foreground("instagram.com", day1_10am).is_blocked);

        // 1. Guardian-managed rule refuses token without consuming token or changing quota
        let res_parent = use_emergency_token("yt_parent");
        assert!(!res_parent.success, "guardian-managed rule must refuse emergency token");
        assert_eq!(
            res_parent.message,
            "Regras do responsável não aceitam token de emergência."
        );
        assert_eq!(db::get_database_stats().unwrap().emergency_tokens, 2);
        let yt_eval = evaluate_foreground("youtube.com", day1_10am);
        assert!(yt_eval.is_blocked);
        assert_eq!(yt_eval.daily_quota_seconds, 1800);

        // 2. Nonexistent rule ID fails without consuming tokens
        let res_missing = use_emergency_token("nao_existe_123");
        assert!(!res_missing.success);
        assert_eq!(db::get_database_stats().unwrap().emergency_tokens, 2);

        // 3. Copied rule from PARENT onto CHILD remains guardian-managed and refuses token
        {
            let keys_parent = crate::sync::keys::DeviceKeys::generate().unwrap();
            let keys_child = crate::sync::keys::DeviceKeys::generate().unwrap();
            let conn = db::get_conn().lock();
            crate::sync::merge::register_paired_device(
                &conn,
                "DEV-PAI",
                "PC Pai",
                "PARENT",
                &keys_parent.public_keys(),
                day1_10am,
            )
            .unwrap();
            let copied_snap = crate::sync::journal::RuleSnapshot {
                entity_id: "copied_parent".to_string(),
                display_name: "Reddit Pai".to_string(),
                daily_quota_seconds: 1800,
                is_blocked_completely: false,
                mode: "PARENTAL".to_string(),
                ratchet_locked_until_utc: None,
                updated_at_utc: day1_10am,
                target_type: "SITE".to_string(),
                pattern: Some("reddit.com".to_string()),
                weekend_quota_seconds: None,
                schedule_json: None,
                reason: None,
                icon: None,
                device_scope: Some(vec!["DEV-PAI".to_string()]),
                scope_seen: Default::default(),
            };
            conn.execute(
                "INSERT INTO sync_remote_rules (source_device_id, entity_id, rule_json, updated_at_utc, deleted)
                 VALUES ('DEV-PAI', 'copied_parent', ?1, ?2, 0)",
                rusqlite::params![serde_json::to_string(&copied_snap).unwrap(), day1_10am],
            )
            .unwrap();
            crate::sync::merge::copy_rule_to_device(
                &conn,
                &keys_child,
                "DEV-PAI",
                "copied_parent",
                "DEV-FILHO",
                day1_10am + 1,
            )
            .unwrap();
            assert!(
                crate::sync::merge::is_rule_guardian_managed(&conn, "copied_parent"),
                "copied rule from guardian must be guardian_managed"
            );
        }
        let res_copied = use_emergency_token("copied_parent");
        assert!(!res_copied.success);
        assert_eq!(
            res_copied.message,
            "Regras do responsável não aceitam token de emergência."
        );
        assert_eq!(db::get_database_stats().unwrap().emergency_tokens, 2);

        // 4. Own rule regression: succeeds, consumes token, grants +1h
        let res_own = use_emergency_token("ig_own");
        assert!(res_own.success, "own rule must accept token: {}", res_own.message);
        assert_eq!(db::get_database_stats().unwrap().emergency_tokens, 1);
        let ig_during = evaluate_foreground("instagram.com", day1_10am + 60);
        assert!(!ig_during.is_blocked);
        assert_eq!(ig_during.daily_quota_seconds, 5400);

        // 5. After leaving parental mode (guardian removed via reset_onboarding_conn), rule becomes own rule
        let day3_10am = day1_10am + 2 * 86400;
        Core1TzAndClockGuard::move_to(day3_10am);
        {
            let conn = db::get_conn().lock();
            db::reset_onboarding_conn(&conn).unwrap();
            assert!(!crate::sync::merge::is_rule_guardian_managed(&conn, "yt_parent"));
        }
        assert!(record_usage_interval("youtube.com", day3_10am - 1800, day3_10am));
        let res_after_unpair = use_emergency_token("yt_parent");
        assert!(
            res_after_unpair.success,
            "after leaving parental mode, former guardian rule becomes own rule: {}",
            res_after_unpair.message
        );
        assert_eq!(db::get_database_stats().unwrap().emergency_tokens, 0);

        drop(_guard);
        let _ = std::fs::remove_file(db_file);
    }

    // ---- ADULT-W-REL-2: filtro +18 nativo no motor (Windows/Linux sem extensão) ----

    fn adult_w_rel2_test_settings(allowlist: Vec<String>) -> crate::adult::AdultFilterSettings {
        crate::adult::AdultFilterSettings {
            enabled: true,
            use_domain_list: true,
            allowlist,
            ..Default::default()
        }
    }

    #[test]
    fn adult_w_rel2_1_downloaded_list_host_blocks() {
        let set = crate::adult::parse_domain_list("0.0.0.0 sexogsamfunn.no\n");
        let s = adult_w_rel2_test_settings(vec![]);
        let hit = native_adult_decision_with(
            "https://sexogsamfunn.no/artikkel",
            "",
            s.enabled,
            false,
            false,
            &|u, t| crate::adult::check_with(&s, u, t, &set),
        );
        assert_eq!(
            hit,
            Some(crate::adult::AdultHit {
                method: "lista",
                detail: "sexogsamfunn.no".to_string(),
            })
        );
    }

    #[test]
    fn adult_w_rel2_2_seed_domain_blocks() {
        let empty = std::collections::HashSet::new();
        let s = adult_w_rel2_test_settings(vec![]);
        let hit = native_adult_decision_with(
            "https://pornhub.com/",
            "Pornhub",
            s.enabled,
            false,
            false,
            &|u, t| crate::adult::check_with(&s, u, t, &empty),
        );
        assert_eq!(
            hit,
            Some(crate::adult::AdultHit {
                method: "lista",
                detail: "pornhub.com".to_string(),
            })
        );
    }

    #[test]
    fn adult_w_rel2_3_subdomains_www_and_m_block() {
        let set = crate::adult::parse_domain_list("0.0.0.0 sexogsamfunn.no\n");
        let s = adult_w_rel2_test_settings(vec![]);
        for url in [
            "https://www.pornhub.com/video",
            "https://m.pornhub.com/video",
            "https://www.sexogsamfunn.no/",
            "https://m.sexogsamfunn.no/",
        ] {
            let hit = native_adult_decision_with(
                url,
                "",
                s.enabled,
                false,
                false,
                &|u, t| crate::adult::check_with(&s, u, t, &set),
            );
            assert!(hit.is_some(), "subdomínio deve bloquear: {url}");
        }
    }

    #[test]
    fn adult_w_rel2_4_filter_disabled_returns_none() {
        let set = crate::adult::parse_domain_list("0.0.0.0 sexogsamfunn.no\n");
        let s = adult_w_rel2_test_settings(vec![]);
        assert!(native_adult_decision_with(
            "https://pornhub.com/",
            "",
            false,
            false,
            false,
            &|u, t| crate::adult::check_with(&s, u, t, &set),
        )
        .is_none());
    }

    #[test]
    fn adult_w_rel2_5_allowlisted_host_returns_none() {
        let set = crate::adult::parse_domain_list("0.0.0.0 sexogsamfunn.no\n");
        let s = adult_w_rel2_test_settings(vec!["sexogsamfunn.no".to_string()]);
        assert!(native_adult_decision_with(
            "https://www.sexogsamfunn.no/page",
            "",
            s.enabled,
            false,
            false,
            &|u, t| crate::adult::check_with(&s, u, t, &set),
        )
        .is_none());
    }

    #[test]
    fn adult_w_rel2_6_extension_connected_returns_none() {
        let empty = std::collections::HashSet::new();
        let s = adult_w_rel2_test_settings(vec![]);
        assert!(native_adult_decision_with(
            "https://pornhub.com/",
            "",
            s.enabled,
            true,
            false,
            &|u, t| crate::adult::check_with(&s, u, t, &empty),
        )
        .is_none());
    }

    #[test]
    fn adult_w_rel2_7_already_on_blocked_page_returns_none() {
        let empty = std::collections::HashSet::new();
        let s = adult_w_rel2_test_settings(vec![]);
        assert!(native_adult_decision_with(
            "https://pornhub.com/",
            "Conteúdo Adulto Bloqueado - Chronos",
            s.enabled,
            false,
            true,
            &|u, t| crate::adult::check_with(&s, u, t, &empty),
        )
        .is_none());
    }

    #[test]
    fn adult_w_rel2_8_title_term_on_neutral_host_follows_adult_check() {
        let empty = std::collections::HashSet::new();
        let s = adult_w_rel2_test_settings(vec![]);
        let expected = crate::adult::check_with(
            &s,
            "https://pt.wikipedia.org/wiki/Sexualidade",
            "porn sex adult +18",
            &empty,
        );
        let got = native_adult_decision_with(
            "https://pt.wikipedia.org/wiki/Sexualidade",
            "porn sex adult +18",
            s.enabled,
            false,
            false,
            &|u, t| crate::adult::check_with(&s, u, t, &empty),
        );
        assert_eq!(got, expected);
        assert!(got.is_none(), "adult::check não inventa bloqueio por título em host neutro");
    }

    #[test]
    fn adult_w_rel2_9_empty_and_invalid_urls_return_none_without_panic() {
        let empty = std::collections::HashSet::new();
        let s = adult_w_rel2_test_settings(vec![]);
        for raw in ["", "   ", "://invalid", "about:blank", "chrome://settings", "http://127.0.0.1:5545/blocked"] {
            assert!(
                native_adult_decision_with(raw, "pornhub", s.enabled, false, false, &|u, t| {
                    crate::adult::check_with(&s, u, t, &empty)
                })
                .is_none(),
                "{raw:?}"
            );
        }
    }

    #[test]
    fn adult_w_rel2_10_tick_auto_without_any_rules_redirects_adult_host_to_blocked() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        *LAST_BLOCK_PAGE_SEEN.lock().unwrap() = None;
        let db_file = init_temp_db("adult_w_rel2_10");
        crate::adult::save_settings(
            crate::adult::AdultFilterSettings {
                enabled: true,
                use_domain_list: true,
                log_attempts: false,
                ..Default::default()
            },
            false,
        )
        .unwrap();

        assert!(
            native_adult_decision("https://pornhub.com/", "", true, false, false).is_some(),
            "native_adult_decision deve bloquear via adult::check com filtro ligado"
        );

        let edge_win = crate::detector::ActiveWindowDetails {
            class: "msedge".into(),
            initial_class: "msedge".into(),
            title: "Pornhub - Microsoft Edge".into(),
            pid: 4242,
            is_browser: true,
        };
        let navigated = std::cell::RefCell::new(Vec::<(String, String)>::new());
        let tick = tick_auto_with(
            &edge_win,
            "https://www.pornhub.com/video",
            "pornhub",
            true,
            &[],
            &crate::adult::check,
            &|_| Some("0xEDGE".to_string()),
            &|addr, url| {
                navigated.borrow_mut().push((addr.to_string(), url.to_string()));
                true
            },
            &|_| panic!("não deve fechar aba quando navegação funciona"),
            &|_| panic!("não deve minimizar"),
            &|_, _, _| panic!("não deve publicar tela cheia quando navegação funciona"),
        );

        assert!(tick.is_some());
        assert_eq!(navigated.borrow().len(), 1, "tick_auto sem regras no banco deve bloquear host +18");
        let (addr, url) = &navigated.borrow()[0];
        assert_eq!(addr, "0xEDGE");
        assert!(url.contains("/blocked?entity=adult_filter&site=pornhub.com"), "{url}");

        // Segundo tick com aba já na /blocked não redireciona nem grava tentativa repetida.
        let blocked_win = crate::detector::ActiveWindowDetails {
            title: "Conteúdo Adulto Bloqueado - Chronos - Profile 1 - Microsoft Edge".into(),
            ..edge_win.clone()
        };
        tick_auto_with(
            &blocked_win,
            "https://www.pornhub.com/video",
            "conteúdo adulto bloqueado - chronos",
            true,
            &[],
            &crate::adult::check,
            &|_| Some("0xEDGE".to_string()),
            &|addr, url| {
                navigated.borrow_mut().push((addr.to_string(), url.to_string()));
                true
            },
            &|_| false,
            &|_| {},
            &|_, _, _| {},
        );
        assert_eq!(navigated.borrow().len(), 1, "já na /blocked não deve redirecionar de novo");

        let usage_rows: i64 = {
            let conn = db::get_conn().lock();
            conn.query_row("SELECT COUNT(*) FROM usage_intervals", [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(usage_rows, 0, "filtro +18 não registra uso de regra");
        assert_eq!(crate::attempts::attempts_today_for_rule("adult_filter"), 1);

        *LAST_BLOCK_PAGE_SEEN.lock().unwrap() = None;
        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn adult_w_rel2_r2_format_log_payload_includes_all_fields_and_sanitizes_newlines() {
        let hit = crate::adult::AdultHit {
            method: "lista",
            detail: "sexogsamfunn.no".to_string(),
        };
        let line = format_adult_native_log_payload(
            "adult_native",
            "Sex og samfunn\nFRIHET FRA SKAM - Microsoft Edge",
            "https://sexogsamfunn.no/",
            true,
            false,
            "family=edge,none(n=0)",
            false,
            Some(&hit),
            true,
            Some("0xEDGE"),
            Some(true),
        );
        assert!(!line.contains('\n') && !line.contains('\r'));
        assert!(line.contains("path=adult_native"));
        assert!(line.contains("title=\"Sex og samfunn FRIHET FRA SKAM - Microsoft Edge\""));
        assert!(line.contains("url=\"https://sexogsamfunn.no/\""));
        assert!(line.contains("adult_enabled=true"));
        assert!(line.contains("ext_connected=false"));
        assert!(line.contains("ext_report=\"family=edge,none(n=0)\""));
        assert!(line.contains("on_block_page=false"));
        assert!(line.contains("adult_check=hit(lista:sexogsamfunn.no)"));
        assert!(line.contains("enforce_called=true"));
        assert!(line.contains("browser_addr=\"0xEDGE\""));
        assert!(line.contains("nav_ok=true"));

        let rules_line = format_adult_native_log_payload(
            "rules:rule_1:example.com",
            "Example Domain - Microsoft Edge",
            "https://example.com/",
            true,
            true,
            "edge@1.2.3:120ms",
            false,
            None,
            true,
            None,
            None,
        );
        assert!(rules_line.contains("path=rules:rule_1:example.com"));
        assert!(rules_line.contains("ext_connected=true"));
        assert!(rules_line.contains("ext_report=\"edge@1.2.3:120ms\""));
        assert!(rules_line.contains("adult_check=none"));
        assert!(rules_line.contains("browser_addr=\"none\""));
        assert!(rules_line.contains("nav_ok=none"));
    }

    #[test]
    fn adult_w_rel2_r2_log_deduplicates_identical_lines_and_rotates_at_200kb() {
        let dir = std::env::temp_dir().join(format!(
            "chronos_adult_native_log_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let log_path = dir.join("adult_native.log");
        let rotated_path = dir.join("adult_native.log.1");
        let mut logger = AdultNativeDiagLog {
            last_path: None,
            last_native_payload: None,
            last_rules_payload: None,
            max_bytes: ADULT_NATIVE_LOG_MAX_BYTES,
        };

        assert!(logger.append_at(&log_path, "native", "2026-12-06T14:20:00Z", "payload-a"));
        assert!(!logger.append_at(&log_path, "native", "2026-12-06T14:20:05Z", "payload-a"));
        assert!(logger.append_at(&log_path, "rules", "2026-12-06T14:20:05Z", "rules-a"));
        assert!(!logger.append_at(&log_path, "native", "2026-12-06T14:20:10Z", "payload-a"));
        assert!(!logger.append_at(&log_path, "rules", "2026-12-06T14:20:10Z", "rules-a"));
        assert!(logger.append_at(&log_path, "native", "2026-12-06T14:20:15Z", "payload-b"));

        let content = std::fs::read_to_string(&log_path).unwrap();
        assert_eq!(content.lines().count(), 3);

        // Exceed 200 KB -> rotates to adult_native.log.1
        for i in 0..1050 {
            let big = format!("payload-{i:04}-{}", "x".repeat(220));
            assert!(logger.append_at(&log_path, "native", "2026-12-06T14:21:00Z", &big));
        }
        assert!(rotated_path.exists(), "expected adult_native.log.1 after exceeding 200 KB");
        let current_len = std::fs::metadata(&log_path).unwrap().len();
        assert!(
            current_len <= ADULT_NATIVE_LOG_MAX_BYTES,
            "current log size {current_len} exceeded 200 KB"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn adult_w_rel2_r3_6_log_dedup_ignores_stale_counter_in_ext_report() {
        let dir = std::env::temp_dir().join(format!(
            "chronos_adult_native_log_r3_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let log_path = dir.join("adult_native.log");
        let mut logger = AdultNativeDiagLog {
            last_path: None,
            last_native_payload: None,
            last_rules_payload: None,
            max_bytes: ADULT_NATIVE_LOG_MAX_BYTES,
        };

        let hit = crate::adult::AdultHit {
            method: "lista",
            detail: "sexogsamfunn.no".to_string(),
        };
        let p1 = format_adult_native_log_payload(
            "adult_native",
            "Sex og samfunn - Profile 2 - Microsoft Edge",
            "https://sexogsamfunn.no/",
            true,
            false,
            "family=edge,stale=edge@1.3.0.6:141573151ms",
            false,
            Some(&hit),
            true,
            Some("0xEDGE"),
            Some(true),
        );
        let p2 = format_adult_native_log_payload(
            "adult_native",
            "Sex og samfunn - Profile 2 - Microsoft Edge",
            "https://sexogsamfunn.no/",
            true,
            false,
            "family=edge,stale=edge@1.3.0.6:141578151ms",
            false,
            Some(&hit),
            true,
            Some("0xEDGE"),
            Some(true),
        );

        assert!(logger.append_at(&log_path, "native", "2026-12-06T14:46:00Z", &p1));
        assert!(
            !logger.append_at(&log_path, "native", "2026-12-06T14:46:05Z", &p2),
            "mudança apenas em stale=...ms não deve gravar segunda linha"
        );
        let content = std::fs::read_to_string(&log_path).unwrap();
        assert_eq!(content.lines().count(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn w_clock_mini4_tick_debug_log_respects_trigger_and_writes_json_lines() {
        struct Cleanup {
            dir: std::path::PathBuf,
            db_file: String,
        }
        impl Drop for Cleanup {
            fn drop(&mut self) {
                crate::profile::clear_app_data_dir_for_test();
                crate::trusted_time::clear_runtime_offset();
                let _ = std::fs::remove_dir_all(&self.dir);
                let _ = std::fs::remove_file(&self.db_file);
            }
        }

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp_dir = std::env::temp_dir().join(format!("chronos_w_clock_m4_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let db_file = std::env::temp_dir()
            .join(format!("chronos_w_clock_m4_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        let _cleanup = Cleanup {
            dir: tmp_dir.clone(),
            db_file: db_file.clone(),
        };

        crate::profile::set_app_data_dir(tmp_dir.to_str().unwrap());
        db::init_db(&db_file).expect("init temp db");
        save_rule(
            "r_w_clock_m4",
            "Archive QA",
            150,
            "SELF_CONTROL",
            "SITE",
            "archive.org",
            None,
            None,
        )
        .unwrap();

        let active_details = crate::detector::ActiveWindowDetails {
            class: "msedge.exe".to_string(),
            initial_class: "msedge.exe".to_string(),
            title: "Internet Archive - Microsoft Edge".to_string(),
            pid: 1234,
            is_browser: true,
        };
        let noop_adult = |_: &str, _: &str| None;
        let noop_addr = |_: &crate::detector::ActiveWindowDetails| None;
        let noop_nav = |_: &str, _: &str| false;
        let noop_close = |_: &str| false;
        let noop_min = |_: &str| {};
        let noop_pub = |_: &str, _: &str, _: &str| {};

        let log_path = tmp_dir.join("tick_debug.log");
        let trigger_path = tmp_dir.join("tick_debug.on");

        // 1. Sem gatilho: 2 ticks nao devem criar tick_debug.log
        let _ = tick_auto_with(
            &active_details,
            "https://archive.org/",
            "internet archive",
            false,
            &[],
            &noop_adult,
            &noop_addr,
            &noop_nav,
            &noop_close,
            &noop_min,
            &noop_pub,
        );
        let _ = tick_entity("r_w_clock_m4");
        assert!(!log_path.exists(), "sem tick_debug.on o arquivo nao deve ser criado");

        // 2. Com gatilho: 2 ticks devem gravar 2 linhas JSON validas com os campos esperados
        std::fs::write(&trigger_path, b"1").unwrap();
        let _ = tick_auto_with(
            &active_details,
            "https://archive.org/",
            "internet archive",
            false,
            &[],
            &noop_adult,
            &noop_addr,
            &noop_nav,
            &noop_close,
            &noop_min,
            &noop_pub,
        );
        let _ = tick_entity("r_w_clock_m4");

        assert!(log_path.exists(), "com tick_debug.on o arquivo deve ser criado");
        let content = std::fs::read_to_string(&log_path).unwrap();
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(lines.len(), 2, "esperava 2 linhas JSON, obtido: {:?}", lines);

        for line in lines {
            let v: serde_json::Value = serde_json::from_str(line).expect("linha deve ser JSON valido");
            assert!(v.get("sys").and_then(|x| x.as_i64()).is_some(), "falta sys: {line}");
            assert!(v.get("trusted").and_then(|x| x.as_i64()).is_some(), "falta trusted: {line}");
            assert!(v.get("offset").and_then(|x| x.as_i64()).is_some(), "falta offset: {line}");
            assert!(v.get("fg").and_then(|x| x.as_object()).is_some(), "falta fg: {line}");
            assert!(v.get("matched_rules").and_then(|x| x.as_array()).is_some(), "falta matched_rules: {line}");
            assert!(v.get("should_count").and_then(|x| x.as_bool()).is_some(), "falta should_count: {line}");
            assert!(v.get("reason").is_some(), "falta reason: {line}");
            assert!(v.get("max_ended").is_some(), "falta max_ended: {line}");
            assert!(v.get("usage_action").and_then(|x| x.as_str()).is_some(), "falta usage_action: {line}");
            assert!(v.get("consumed").and_then(|x| x.as_i64()).is_some(), "falta consumed: {line}");
        }

        // 3. Limite de 5000 linhas: garante corte das antigas
        assert_eq!(TICK_DEBUG_MAX_LINES, 5000);
    }

    #[test]
    fn w_clock_mini5_close_action_logs_json_with_fake_window_system() {
        struct FakeWindowSystem {
            closed_addresses: parking_lot::Mutex<Vec<String>>,
        }
        impl crate::platform::ActiveWindow for FakeWindowSystem {
            fn is_supported(&self) -> bool { true }
            fn focused_window(&self) -> Result<Option<crate::platform::WindowRecord>, String> { Ok(None) }
            fn all_windows(&self) -> Result<Vec<crate::platform::WindowRecord>, String> { Ok(Vec::new()) }
            fn close_window_by_address(&self, address: &str) -> Result<(), String> {
                self.closed_addresses.lock().push(address.to_string());
                Ok(())
            }
            fn close_window_by_pid(&self, _pid: u32) -> Result<(), String> { Ok(()) }
            fn close_window_by_class_pattern(&self, _class_pattern: &str) -> Result<(), String> { Ok(()) }
            fn close_window_by_title(&self, _title: &str) -> Result<(), String> { Ok(()) }
            fn is_screen_locked(&self) -> Result<bool, String> { Ok(false) }
        }
        struct Cleanup {
            dir: std::path::PathBuf,
        }
        impl Drop for Cleanup {
            fn drop(&mut self) {
                crate::profile::clear_app_data_dir_for_test();
                let _ = std::fs::remove_dir_all(&self.dir);
            }
        }

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp_dir = std::env::temp_dir().join(format!("chronos_w_clock_m5_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let _cleanup = Cleanup { dir: tmp_dir.clone() };
        crate::profile::set_app_data_dir(tmp_dir.to_str().unwrap());

        let log_path = tmp_dir.join("tick_debug.log");
        let trigger_path = tmp_dir.join("tick_debug.on");
        std::fs::write(&trigger_path, b"1").unwrap();

        let fake_ws = FakeWindowSystem {
            closed_addresses: parking_lot::Mutex::new(Vec::new()),
        };
        close_window_by_address_logged(&fake_ws, "0x1234", "navegador_sem_extensao", "browser_guard::close_browser_family")
            .expect("close_window_by_address_logged");

        assert_eq!(*fake_ws.closed_addresses.lock(), vec!["0x1234".to_string()]);
        assert!(log_path.exists(), "tick_debug.log deve existir com tick_debug.on");
        let content = std::fs::read_to_string(&log_path).unwrap();
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(lines.len(), 1, "esperava 1 linha JSON, obtido: {:?}", lines);
        let v: serde_json::Value = serde_json::from_str(lines[0]).expect("JSON valido");
        assert!(v.get("sys").and_then(|x| x.as_i64()).is_some());
        assert!(v.get("trusted").and_then(|x| x.as_i64()).is_some());
        assert_eq!(v.get("action").and_then(|x| x.as_str()), Some("close_window_by_address"));
        assert_eq!(v.get("target").and_then(|x| x.as_str()), Some("0x1234"));
        assert_eq!(v.get("reason").and_then(|x| x.as_str()), Some("navegador_sem_extensao"));
        assert_eq!(v.get("caller").and_then(|x| x.as_str()), Some("browser_guard::close_browser_family"));
    }

    #[cfg(unix)]
    struct E3aTzGuard(Option<std::ffi::OsString>);
    #[cfg(unix)]
    impl E3aTzGuard {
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
    #[cfg(unix)]
    impl Drop for E3aTzGuard {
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

    fn e3a_utc_ts(y: i16, m: i8, d: i8, h: i8, min: i8, s: i8) -> i64 {
        jiff::civil::date(y, m, d)
            .at(h, min, s, 0)
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .unwrap()
            .timestamp()
            .as_second()
    }

    #[cfg(unix)]
    #[test]
    fn tz_lock_e3a_1_day_bounds_and_quota_follow_locked_tz() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _tz_guard = E3aTzGuard::set("Europe/Lisbon");

        let db_file = std::env::temp_dir()
            .join(format!("chronos_e3a_1_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        db::set_config(crate::locked_tz::CONFIG_KEY, "America/Sao_Paulo").unwrap();
        crate::locked_tz::set_cache_for_test(
            jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap(),
        );

        save_rule(
            "r_e3a_1",
            "App E3a 1",
            600,
            "SELF_CONTROL",
            "APP",
            "com.example.e3a1",
            None,
            None,
        )
        .unwrap();

        // 2026-12-07 20:00 SP = 2026-12-07 23:00 UTC
        let used_start = e3a_utc_ts(2026, 12, 7, 23, 0, 0);
        assert!(record_usage_interval("com.example.e3a1", used_start, used_start + 120));

        // 2026-12-07 21:30 SP = 2026-12-08 00:30 UTC (already 2026-12-08 in Lisbon!)
        let now_2130_sp = e3a_utc_ts(2026, 12, 8, 0, 30, 0);
        let (day_start, day_end, today_date) = {
            let conn = db::get_conn().lock();
            db::local_day_bounds_and_date(&conn, now_2130_sp)
        };
        assert_eq!(today_date, "2026-12-07");
        assert_eq!(day_start, e3a_utc_ts(2026, 12, 7, 3, 0, 0));
        assert_eq!(day_end, e3a_utc_ts(2026, 12, 8, 3, 0, 0));

        let decision = evaluate_foreground("com.example.e3a1", now_2130_sp);
        assert_eq!(decision.consumed_seconds, 120);
        assert_eq!(decision.remaining_seconds, 480);

        let _ = std::fs::remove_file(&db_file);
    }

    #[cfg(unix)]
    #[test]
    fn tz_lock_e3a_2_schedule_window_follows_locked_tz() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _tz_guard = E3aTzGuard::set("Europe/Lisbon");

        let db_file = std::env::temp_dir()
            .join(format!("chronos_e3a_2_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        db::set_config(crate::locked_tz::CONFIG_KEY, "America/Sao_Paulo").unwrap();
        crate::locked_tz::set_cache_for_test(
            jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap(),
        );

        let sched = r#"{"days":[1,2,3,4,5],"time_window_enabled":true,"time_window_start":"09:00","time_window_end":"18:00","time_window_mode":"ALLOW_INSIDE"}"#;
        save_rule(
            "r_e3a_2",
            "App E3a 2",
            600,
            "SELF_CONTROL",
            "APP",
            "com.example.e3a2",
            None,
            Some(sched),
        )
        .unwrap();

        // Monday 2026-07-13 08:30 SP (-03:00) = 11:30 UTC = 12:30 Lisbon (+01:00 WEST)
        let mon_0830_sp = e3a_utc_ts(2026, 7, 13, 11, 30, 0);
        let d = evaluate_foreground("com.example.e3a2", mon_0830_sp);
        assert!(d.is_blocked, "08:30 SP is outside 09:00-18:00 window (even though 12:30 Lisbon is inside)");
        assert_eq!(d.reason, "window");

        let lt = crate::rules_snapshot::local_time_info(mon_0830_sp);
        assert_eq!((lt.cur_h, lt.cur_m, lt.dow), (8, 30, 1));

        // tick_auto_with also uses locked_tz for schedule window
        let sys_now = crate::trusted_time::system_now_secs();
        crate::trusted_time::set_runtime_offset(mon_0830_sp - sys_now);
        let active_details = crate::detector::ActiveWindowDetails {
            class: "com.example.e3a2".to_string(),
            initial_class: "com.example.e3a2".to_string(),
            title: "App E3a 2".to_string(),
            pid: 999,
            is_browser: false,
        };
        let noop_adult = |_: &str, _: &str| None;
        let noop_addr = |_: &crate::detector::ActiveWindowDetails| None;
        let noop_nav = |_: &str, _: &str| false;
        let noop_close = |_: &str| false;
        let noop_min = |_: &str| {};
        let noop_pub = |_: &str, _: &str, _: &str| {};
        let tick = tick_auto_with(
            &active_details,
            "",
            "",
            false,
            &[],
            &noop_adult,
            &noop_addr,
            &noop_nav,
            &noop_close,
            &noop_min,
            &noop_pub,
        )
        .expect("tick_auto_with result");
        crate::trusted_time::clear_runtime_offset();
        assert_eq!(tick.entity_id, "r_e3a_2");
        assert!(tick.is_blocked, "tick_auto_with must block 08:30 SP outside 09:00-18:00");

        let _ = std::fs::remove_file(&db_file);
    }

    #[cfg(unix)]
    #[test]
    fn tz_lock_e3a_3_weekend_follows_locked_tz() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _tz_guard = E3aTzGuard::set("Europe/Lisbon");

        let db_file = std::env::temp_dir()
            .join(format!("chronos_e3a_3_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        db::set_config(crate::locked_tz::CONFIG_KEY, "America/Sao_Paulo").unwrap();
        crate::locked_tz::set_cache_for_test(
            jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap(),
        );

        save_rule(
            "r_e3a_3",
            "App E3a 3",
            120,
            "SELF_CONTROL",
            "APP",
            "com.example.e3a3",
            Some(3600),
            None,
        )
        .unwrap();

        // Friday 2026-07-17 22:00 SP (-03:00) = Saturday 2026-07-18 01:00 UTC = 02:00 Lisbon (+01:00)
        let fri_2200_sp = e3a_utc_ts(2026, 7, 18, 1, 0, 0);
        let d = evaluate_foreground("com.example.e3a3", fri_2200_sp);
        assert_eq!(d.daily_quota_seconds, 120, "Friday 22:00 SP is NOT weekend");

        let lt = crate::rules_snapshot::local_time_info(fri_2200_sp);
        assert!(!lt.is_weekend);
        assert_eq!(lt.dow, 5);

        let quotas = reserve_base_quotas(fri_2200_sp);
        assert_eq!(quotas.get("r_e3a_3").copied(), Some(120));

        // Also verify cold cache + locked DB_CONN still honors db tz_locked
        crate::locked_tz::invalidate_cache();
        let ctx = {
            let conn = db::get_conn().lock();
            let pre = EvalEnvPre::from_conn_isolated(&conn, fri_2200_sp);
            EvalEnvContext::from_conn(&conn, fri_2200_sp, pre)
        };
        assert!(!ctx.is_weekend);
        assert_eq!(ctx.day_of_week, 5);
        assert_eq!(ctx.today_date, "2026-07-17");

        let _ = std::fs::remove_file(&db_file);
    }

    fn setup_ab_harden_db(tag: &str) -> std::path::PathBuf {
        let db_file = std::env::temp_dir().join(format!(
            "chronos_ab_harden_{}_{}.db",
            tag,
            std::process::id()
        ));
        let _ = std::fs::remove_file(&db_file);
        db::init_db(db_file.to_str().unwrap()).expect("init temp db");
        db::set_primary_language("pt-BR").unwrap();
        db_file
    }

    #[test]
    fn ab_harden_1_quota_decrease_allowed_increase_refused() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = setup_ab_harden_db("t1");
        save_rule("r1", "Rede", 600, "SELF_CONTROL", "SITE", "example.com", None, None).unwrap();
        enable_anti_cheat("CHALLENGE", None).unwrap();

        save_rule("r1", "Rede", 300, "SELF_CONTROL", "SITE", "example.com", None, None)
            .expect("AB: lowering quota 10m -> 5m must succeed");
        let err = save_rule("r1", "Rede", 600, "SELF_CONTROL", "SITE", "example.com", None, None)
            .unwrap_err();
        assert!(err.contains("Anti-Burla"), "expected AB message, got: {err}");

        let _ = debug_disable_anti_cheat();
        let _ = std::fs::remove_file(&db_file);
    }

    #[test]
    fn ab_harden_2_add_site_allowed_remove_refused() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = setup_ab_harden_db("t2");
        let pat1 = r#"{"apps":[],"sites":["youtube.com"]}"#;
        let pat2 = r#"{"apps":[],"sites":["youtube.com","reddit.com"]}"#;
        let pat3 = r#"{"apps":[],"sites":["reddit.com"]}"#;
        save_rule("r2", "Sites", 600, "SELF_CONTROL", "GROUP", pat1, None, None).unwrap();
        enable_anti_cheat("CHALLENGE", None).unwrap();

        save_rule("r2", "Sites", 600, "SELF_CONTROL", "GROUP", pat2, None, None)
            .expect("AB: adding site must succeed");
        let err = save_rule("r2", "Sites", 600, "SELF_CONTROL", "GROUP", pat3, None, None)
            .unwrap_err();
        assert!(err.contains("Anti-Burla"), "expected AB message, got: {err}");

        let _ = debug_disable_anti_cheat();
        let _ = std::fs::remove_file(&db_file);
    }

    #[test]
    fn ab_harden_3_weekend_quota_decrease_allowed_clear_to_higher_daily_refused() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = setup_ab_harden_db("t3");
        save_rule("r3", "Fds", 3600, "SELF_CONTROL", "SITE", "example.com", Some(1800), None)
            .unwrap();
        enable_anti_cheat("CHALLENGE", None).unwrap();

        save_rule("r3", "Fds", 3600, "SELF_CONTROL", "SITE", "example.com", Some(1200), None)
            .expect("AB: lowering weekend quota 30m -> 20m must succeed");
        let err_none = save_rule("r3", "Fds", 3600, "SELF_CONTROL", "SITE", "example.com", None, None)
            .unwrap_err();
        assert!(err_none.contains("Anti-Burla"), "expected AB message, got: {err_none}");
        let err_zero = save_rule("r3", "Fds", 3600, "SELF_CONTROL", "SITE", "example.com", Some(0), None)
            .unwrap_err();
        assert!(err_zero.contains("Anti-Burla"), "expected AB message, got: {err_zero}");

        let _ = debug_disable_anti_cheat();
        let _ = std::fs::remove_file(&db_file);
    }

    #[test]
    fn ab_harden_4_schedule_window_expand_allowed_shrink_refused() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = setup_ab_harden_db("t4");
        let w_22_06 = r#"{"days":[1,2,3,4,5,6,7],"time_window_enabled":true,"time_window_start":"22:00","time_window_end":"06:00","time_window_mode":"BLOCK_INSIDE"}"#;
        let w_21_07 = r#"{"days":[1,2,3,4,5,6,7],"time_window_enabled":true,"time_window_start":"21:00","time_window_end":"07:00","time_window_mode":"BLOCK_INSIDE"}"#;
        let w_23_05 = r#"{"days":[1,2,3,4,5,6,7],"time_window_enabled":true,"time_window_start":"23:00","time_window_end":"05:00","time_window_mode":"BLOCK_INSIDE"}"#;
        save_rule("r4", "Janela", 600, "SELF_CONTROL", "SITE", "example.com", None, Some(w_22_06))
            .unwrap();
        enable_anti_cheat("CHALLENGE", None).unwrap();

        save_rule("r4", "Janela", 600, "SELF_CONTROL", "SITE", "example.com", None, Some(w_21_07))
            .expect("AB: expanding block window 22-06 -> 21-07 must succeed");
        let err = save_rule("r4", "Janela", 600, "SELF_CONTROL", "SITE", "example.com", None, Some(w_23_05))
            .unwrap_err();
        assert!(err.contains("Anti-Burla"), "expected AB message, got: {err}");

        let _ = debug_disable_anti_cheat();
        let _ = std::fs::remove_file(&db_file);
    }

    #[test]
    fn ab_harden_5_active_days_add_sat_allowed_remove_mon_refused() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = setup_ab_harden_db("t5");
        let no_sat = r#"{"days":[1,2,3,4,5,7],"time_window_enabled":false}"#;
        let all_days = r#"{"days":[1,2,3,4,5,6,7],"time_window_enabled":false}"#;
        let no_mon = r#"{"days":[2,3,4,5,6,7],"time_window_enabled":false}"#;
        save_rule("r5", "Dias", 600, "SELF_CONTROL", "SITE", "example.com", None, Some(no_sat))
            .unwrap();
        enable_anti_cheat("CHALLENGE", None).unwrap();

        save_rule("r5", "Dias", 600, "SELF_CONTROL", "SITE", "example.com", None, Some(all_days))
            .expect("AB: adding Saturday must succeed");
        let err = save_rule("r5", "Dias", 600, "SELF_CONTROL", "SITE", "example.com", None, Some(no_mon))
            .unwrap_err();
        assert!(err.contains("Anti-Burla"), "expected AB message, got: {err}");

        let _ = debug_disable_anti_cheat();
        let _ = std::fs::remove_file(&db_file);
    }

    #[test]
    fn ab_harden_6_anti_cheat_plus_ratchet_together() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = setup_ab_harden_db("t6");
        let pat1 = r#"{"apps":[],"sites":["youtube.com"]}"#;
        let pat2 = r#"{"apps":[],"sites":["youtube.com","tiktok.com"]}"#;
        let sched_base = r#"{"days":[1,2,3,4,5,7],"time_window_enabled":true,"time_window_start":"22:00","time_window_end":"06:00","time_window_mode":"BLOCK_INSIDE"}"#;
        let sched_tighter = r#"{"days":[1,2,3,4,5,6,7],"time_window_enabled":true,"time_window_start":"21:00","time_window_end":"07:00","time_window_mode":"BLOCK_INSIDE"}"#;
        let sched_looser = r#"{"days":[2,3,4,5,6,7],"time_window_enabled":true,"time_window_start":"23:00","time_window_end":"05:00","time_window_mode":"BLOCK_INSIDE"}"#;

        save_rule("r6", "Ambos", 3600, "SELF_CONTROL", "GROUP", pat1, Some(1800), Some(sched_base))
            .unwrap();
        assert!(activate_ratchet_lock("r6", 24));
        enable_anti_cheat("CHALLENGE", None).unwrap();

        // Tightening works with both AB + ratchet active
        save_rule("r6", "Ambos", 1800, "SELF_CONTROL", "GROUP", pat2, Some(1200), Some(sched_tighter))
            .expect("AB + ratchet: tightening must succeed");

        // Loosening fails with AB message
        let err_q = save_rule("r6", "Ambos", 2400, "SELF_CONTROL", "GROUP", pat2, Some(1200), Some(sched_tighter))
            .unwrap_err();
        assert!(err_q.contains("Anti-Burla"), "got: {err_q}");
        let err_s = save_rule("r6", "Ambos", 1800, "SELF_CONTROL", "GROUP", pat1, Some(1200), Some(sched_tighter))
            .unwrap_err();
        assert!(err_s.contains("Anti-Burla"), "got: {err_s}");
        let err_w = save_rule("r6", "Ambos", 1800, "SELF_CONTROL", "GROUP", pat2, None, Some(sched_tighter))
            .unwrap_err();
        assert!(err_w.contains("Anti-Burla"), "got: {err_w}");
        let err_sch = save_rule("r6", "Ambos", 1800, "SELF_CONTROL", "GROUP", pat2, Some(1200), Some(sched_looser))
            .unwrap_err();
        assert!(err_sch.contains("Anti-Burla"), "got: {err_sch}");
        let err_mode = save_rule("r6", "Ambos", 1800, "PARENTAL", "GROUP", pat2, Some(1200), Some(sched_tighter))
            .unwrap_err();
        assert!(err_mode.contains("Anti-Burla"), "got: {err_mode}");

        // Full block can be turned ON, cannot be turned OFF
        toggle_entity_block("r6", true).expect("AB + ratchet: enabling full block must succeed");
        let err_unblock = toggle_entity_block("r6", false).unwrap_err();
        assert!(err_unblock.contains("Anti-Burla"), "got: {err_unblock}");

        let _ = debug_disable_anti_cheat();
        let _ = std::fs::remove_file(&db_file);
    }

    #[test]
    fn ab_harden_7_without_anti_cheat_all_edits_allowed() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = setup_ab_harden_db("t7");
        let pat1 = r#"{"apps":[],"sites":["youtube.com","reddit.com"]}"#;
        let pat2 = r#"{"apps":[],"sites":["reddit.com"]}"#;
        let w1 = r#"{"days":[1,2,3,4,5,6,7],"time_window_enabled":true,"time_window_start":"21:00","time_window_end":"07:00","time_window_mode":"BLOCK_INSIDE"}"#;
        let w2 = r#"{"days":[2,3,4,5],"time_window_enabled":true,"time_window_start":"23:00","time_window_end":"05:00","time_window_mode":"BLOCK_INSIDE"}"#;

        save_rule("r7", "Livre", 600, "SELF_CONTROL", "GROUP", pat1, Some(1200), Some(w1))
            .unwrap();
        assert!(!get_anti_cheat_state().is_active);
        save_rule("r7", "Livre", 3600, "PARENTAL", "GROUP", pat2, None, Some(w2))
            .expect("without AB/ratchet, any edit is allowed");

        let _ = std::fs::remove_file(&db_file);
    }

    #[test]
    fn ab_harden_8_rename_with_anti_cheat_allowed() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = setup_ab_harden_db("t8");
        let pat = r#"{"apps":[{"name":"A","exec":"a"}],"sites":[]}"#;
        let pat_reordered = r#"{"sites":[],"apps":[{"exec":"a","name":"A"}]}"#;
        save_rule("r8", "Original", 600, "SELF_CONTROL", "GROUP", pat, None, None).unwrap();
        enable_anti_cheat("CHALLENGE", None).unwrap();

        save_rule("r8", "Renomeado", 600, "SELF_CONTROL", "GROUP", pat_reordered, None, None)
            .expect("AB: renaming must continue to succeed");

        let _ = debug_disable_anti_cheat();
        let _ = std::fs::remove_file(&db_file);
    }

    struct DiskFullTestGuard {
        db_dir: std::path::PathBuf,
        db_file: String,
    }

    impl Drop for DiskFullTestGuard {
        fn drop(&mut self) {
            FORCE_USAGE_WRITE_FAIL.store(false, std::sync::atomic::Ordering::SeqCst);
            FORCE_USAGE_WRITE_FAIL_ONCE.store(false, std::sync::atomic::Ordering::SeqCst);
            FORCE_DISK_FREE_BYTES.store(DISK_FREE_BYTES_UNSET, std::sync::atomic::Ordering::SeqCst);
            PENDING_USAGE.lock().clear();
            crate::trusted_time::set_runtime_offset(0);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&self.db_dir, std::fs::Permissions::from_mode(0o755));
            }
            let _ = std::fs::remove_dir_all(&self.db_dir);
        }
    }

    fn setup_disk_full_db(tag: &str) -> DiskFullTestGuard {
        let db_dir = std::env::temp_dir().join(format!(
            "chronos_disk_full_{}_{}",
            tag,
            std::process::id()
        ));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&db_dir, std::fs::Permissions::from_mode(0o755));
        }
        let _ = std::fs::remove_dir_all(&db_dir);
        std::fs::create_dir_all(&db_dir).expect("create temp db dir");
        let db_file = db_dir.join("chronos.db").to_string_lossy().to_string();
        db::init_db(&db_file).expect("init temp db");
        db::set_config("device_id", "DEV-DF-1").unwrap();
        FORCE_USAGE_WRITE_FAIL.store(false, std::sync::atomic::Ordering::SeqCst);
        FORCE_USAGE_WRITE_FAIL_ONCE.store(false, std::sync::atomic::Ordering::SeqCst);
        FORCE_DISK_FREE_BYTES.store(DISK_FREE_BYTES_UNSET, std::sync::atomic::Ordering::SeqCst);
        PENDING_USAGE.lock().clear();
        crate::trusted_time::set_runtime_offset(0);
        DiskFullTestGuard { db_dir, db_file }
    }

    #[test]
    fn disk_full_m1_1_failed_write_counts_and_blocks() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _guard = setup_disk_full_db("t1");
        save_rule(
            "r_df1",
            "App DF 1",
            300,
            "SELF_CONTROL",
            "APP",
            "com.df.app1",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("r_df1");

        let now = crate::trusted_time::now_secs();
        let day_start = {
            let conn = db::get_conn().lock();
            db::local_day_bounds_and_date(&conn, now).0
        };
        let base = day_start + 3600;

        assert!(record_usage_interval("com.df.app1", base, base + 240));
        let d_before = evaluate_foreground("com.df.app1", base + 240);
        assert!(!d_before.is_blocked);
        assert_eq!(d_before.consumed_seconds, 240);

        FORCE_USAGE_WRITE_FAIL.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = record_usage_interval("com.df.app1", base + 240, base + 360);

        let d_after = evaluate_foreground("com.df.app1", base + 360);
        assert_eq!(d_after.consumed_seconds, 360);
        assert!(d_after.is_blocked, "regra deve bloquear ao atingir cota com uso pendente");
        assert_eq!(d_after.reason, "quota");

        let status = get_all_site_rules_status();
        let st = status.iter().find(|s| s.entity_id == "r_df1").unwrap();
        assert_eq!(st.consumed_seconds, 360);
        assert!(st.is_blocked);
    }

    #[test]
    fn disk_full_m1_2_flushes_once_when_space_returns() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _guard = setup_disk_full_db("t2");
        save_rule(
            "r_df2",
            "App DF 2",
            600,
            "SELF_CONTROL",
            "APP",
            "com.df.app2",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("r_df2");

        let base = 86_400 * 20_000 + 36_000;
        assert!(record_usage_interval("com.df.app2", base, base + 240));

        FORCE_USAGE_WRITE_FAIL.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = record_usage_interval("com.df.app2", base + 240, base + 360);
        assert_eq!(evaluate_foreground("com.df.app2", base + 360).consumed_seconds, 360);

        // Gravação volta a funcionar: próximo record_usage_interval grava o pendente 1x
        FORCE_USAGE_WRITE_FAIL.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(record_usage_interval("com.df.app2", base + 240, base + 360));
        // Rodar de novo não duplica
        assert!(!record_usage_interval("com.df.app2", base + 240, base + 360));

        let db_sum: i64 = {
            let conn = db::get_conn().lock();
            conn.query_row(
                "SELECT COALESCE(SUM(ended_at_utc - started_at_utc), 0) FROM usage_intervals WHERE entity_id = 'r_df2'",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(db_sum, 360);
        assert!(PENDING_USAGE.lock().is_empty());
        assert_eq!(evaluate_foreground("com.df.app2", base + 360).consumed_seconds, 360);
    }

    #[test]
    fn disk_full_m1_3_yesterday_pending_does_not_count_today() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _guard = setup_disk_full_db("t3");
        save_rule(
            "r_df3",
            "App DF 3",
            300,
            "SELF_CONTROL",
            "APP",
            "com.df.app3",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("r_df3");

        let today = 86_400 * 20_000 + 43_200;
        let yesterday = today - 86_400;

        FORCE_USAGE_WRITE_FAIL.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = record_usage_interval("com.df.app3", yesterday, yesterday + 120);

        let d_today = evaluate_foreground("com.df.app3", today);
        assert_eq!(d_today.consumed_seconds, 0);
        assert!(!d_today.is_blocked);

        // Quando gravação volta, ontem é gravado em seu próprio dia e não soma em hoje
        FORCE_USAGE_WRITE_FAIL.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(record_usage_interval("com.df.app3", today, today + 30));

        let d_today_after = evaluate_foreground("com.df.app3", today + 30);
        assert_eq!(d_today_after.consumed_seconds, 30);
        let yest_sum: i64 = {
            let conn = db::get_conn().lock();
            let (ys, ye, _) = db::local_day_bounds_and_date(&conn, yesterday);
            consumed_for_rule_on_conn(&conn, "r_df3", ys, ye)
        };
        assert_eq!(yest_sum, 120);
    }

    #[test]
    fn disk_full_m1_4_contiguous_vs_gap_pending_rows() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _guard = setup_disk_full_db("t4");
        save_rule(
            "r_df4",
            "App DF 4",
            600,
            "SELF_CONTROL",
            "APP",
            "com.df.app4",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("r_df4");

        let base = 86_400 * 20_000 + 36_000;
        FORCE_USAGE_WRITE_FAIL.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = record_usage_interval("com.df.app4", base, base + 60);
        let _ = record_usage_interval("com.df.app4", base + 60, base + 120);
        let _ = record_usage_interval("com.df.app4", base + 200, base + 250);
        assert_eq!(evaluate_foreground("com.df.app4", base + 250).consumed_seconds, 170);

        FORCE_USAGE_WRITE_FAIL.store(false, std::sync::atomic::Ordering::SeqCst);
        // Outro identificador dispara o flush sem alterar r_df4
        let _ = record_usage_interval("com.df.other", base + 250, base + 260);

        let rows: Vec<(i64, i64)> = {
            let conn = db::get_conn().lock();
            let mut stmt = conn
                .prepare("SELECT started_at_utc, ended_at_utc FROM usage_intervals WHERE entity_id = 'r_df4' ORDER BY started_at_utc ASC")
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        assert_eq!(rows, vec![(base, base + 120), (base + 200, base + 250)]);
        assert!(PENDING_USAGE.lock().is_empty());
    }

    #[test]
    fn disk_full_m1b_1_failed_ticks_count_and_merge_contiguous() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _guard = setup_disk_full_db("b1");
        save_rule("r_df_b1", "App B1", 600, "SELF_CONTROL", "APP", "com.df.b1", None, None).unwrap();
        LAST_NONCOUNTED.lock().remove("r_df_b1");

        let conn = db::get_conn().lock();
        let base = 86_400 * 20_000 + 36_000;
        let day_start = db::local_day_bounds_and_date(&conn, base).0;

        FORCE_USAGE_WRITE_FAIL.store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(update_usage_for_tick(&conn, "r_df_b1", base, true), Some(1));
        assert_eq!(update_usage_for_tick(&conn, "r_df_b1", base + 1, true), Some(2));
        assert_eq!(update_usage_for_tick(&conn, "r_df_b1", base + 2, true), Some(3));

        let spans = PENDING_USAGE
            .lock()
            .get(&("r_df_b1".to_string(), day_start))
            .cloned()
            .unwrap_or_default();
        assert_eq!(spans, vec![(base - 1, base + 2)]);
    }

    #[test]
    fn disk_full_m1b_2_quota_5min_4min_db_2min_pending_blocks_tick_entity() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _guard = setup_disk_full_db("b2");
        save_rule("r_df_b2", "App B2", 300, "SELF_CONTROL", "APP", "com.df.b2", None, None).unwrap();
        LAST_NONCOUNTED.lock().remove("r_df_b2");

        let day_start = {
            let conn = db::get_conn().lock();
            db::local_day_bounds_and_date(&conn, 86_400 * 20_000 + 36_000).0
        };
        let base = day_start + 3600;
        {
            let conn = db::get_conn().lock();
            conn.execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                 VALUES (?1, 'r_df_b2', 'DEV-DF-1', ?2, ?3, 0)",
                (format!("r_df_b2_DEV-DF-1_{}", base), base, base + 240),
            )
            .unwrap();

            FORCE_USAGE_WRITE_FAIL.store(true, std::sync::atomic::Ordering::SeqCst);
            for sec in 1..=120 {
                let c = update_usage_for_tick(&conn, "r_df_b2", base + 240 + sec, true).unwrap();
                assert_eq!(c, 240 + sec);
            }
            let db_sum_before: i64 = conn
                .query_row(
                    "SELECT COALESCE(SUM(ended_at_utc - started_at_utc), 0) FROM usage_intervals WHERE entity_id = 'r_df_b2'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(db_sum_before, 240);
        }

        crate::trusted_time::set_runtime_offset((base + 360) - crate::trusted_time::system_now_secs());
        let state = tick_entity("r_df_b2").unwrap();
        assert_eq!(state.consumed_seconds, 360);
        assert!(state.is_blocked, "regra deve devolver bloqueada com 4 min no banco + 2 min pendentes");
    }

    #[test]
    fn disk_full_m1b_3_flushes_once_when_space_returns_and_dedups_same_now() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _guard = setup_disk_full_db("b3");
        save_rule("r_df_b3", "App B3", 600, "SELF_CONTROL", "APP", "com.df.b3", None, None).unwrap();
        LAST_NONCOUNTED.lock().remove("r_df_b3");

        let conn = db::get_conn().lock();
        let base = 86_400 * 20_000 + 36_000;

        FORCE_USAGE_WRITE_FAIL.store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(update_usage_for_tick(&conn, "r_df_b3", base + 1, true), Some(1));
        assert_eq!(update_usage_for_tick(&conn, "r_df_b3", base + 2, true), Some(2));
        assert_eq!(update_usage_for_tick(&conn, "r_df_b3", base + 3, true), Some(3));
        // Tick repetido no mesmo `now` enquanto ainda falha não pode somar 2x
        assert_eq!(update_usage_for_tick(&conn, "r_df_b3", base + 3, true), Some(3));
        let db_sum_failing: i64 = conn
            .query_row(
                "SELECT COALESCE(SUM(ended_at_utc - started_at_utc), 0) FROM usage_intervals WHERE entity_id = 'r_df_b3'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(db_sum_failing, 0);

        // Escrita volta: tick repetido no mesmo `base + 3` grava o pendente 1x sem duplicar
        FORCE_USAGE_WRITE_FAIL.store(false, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(update_usage_for_tick(&conn, "r_df_b3", base + 3, true), Some(3));
        assert!(PENDING_USAGE.lock().is_empty());

        // Próximo segundo grava 1s e tick repetido no mesmo `now` não duplica
        assert_eq!(update_usage_for_tick(&conn, "r_df_b3", base + 4, true), Some(4));
        assert_eq!(update_usage_for_tick(&conn, "r_df_b3", base + 4, true), Some(4));

        let rows: Vec<(i64, i64)> = {
            let mut stmt = conn
                .prepare("SELECT started_at_utc, ended_at_utc FROM usage_intervals WHERE entity_id = 'r_df_b3' ORDER BY started_at_utc ASC")
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        assert_eq!(rows, vec![(base, base + 4)]);
        let db_sum: i64 = conn
            .query_row(
                "SELECT COALESCE(SUM(ended_at_utc - started_at_utc), 0) FROM usage_intervals WHERE entity_id = 'r_df_b3'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(db_sum, 4);
    }

    #[test]
    fn disk_full_m2_1_init_db_creates_1mb_zero_reserve_file() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let guard = setup_disk_full_db("m2_1");
        let reserve_path = guard.db_dir.join("chronos.reserve");

        let meta = std::fs::metadata(&reserve_path)
            .expect("chronos.reserve deve existir ao abrir o banco");
        assert!(meta.is_file());
        assert_eq!(meta.len(), 1_048_576);
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert!(
                meta.blocks() * 512 >= 1_048_576,
                "reserva precisa ocupar blocos reais no disco (nao esparsa)"
            );
        }
        let bytes = std::fs::read(&reserve_path).expect("ler chronos.reserve");
        assert_eq!(bytes.len(), 1_048_576);
        assert!(bytes.iter().all(|&b| b == 0));
    }

    #[test]
    fn disk_full_m2_2_existing_reserve_is_not_recreated_or_modified() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let guard = setup_disk_full_db("m2_2");
        let reserve_path = guard.db_dir.join("chronos.reserve");
        assert!(reserve_path.exists(), "reserva inicial deve existir");

        {
            use std::io::{Seek, SeekFrom, Write};
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .open(&reserve_path)
                .expect("abrir reserva existente");
            f.seek(SeekFrom::Start(0)).unwrap();
            f.write_all(b"Z").unwrap();
            f.sync_all().unwrap();
        }
        #[cfg(unix)]
        let orig_ino = {
            use std::os::unix::fs::MetadataExt;
            std::fs::metadata(&reserve_path).unwrap().ino()
        };

        db::init_db(&guard.db_file).expect("reabrir banco existente");

        let meta = std::fs::metadata(&reserve_path).unwrap();
        assert_eq!(meta.len(), 1_048_576);
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(meta.ino(), orig_ino, "reserva existente nao pode ser recriada");
        }
        let mut first = [0u8; 1];
        {
            use std::io::Read;
            let mut f = std::fs::File::open(&reserve_path).unwrap();
            f.read_exact(&mut first).unwrap();
        }
        assert_eq!(&first, b"Z", "reserva existente nao pode ser sobrescrita");
    }

    #[test]
    fn disk_full_m2_3_first_failure_deletes_reserve_and_retries_write() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let guard = setup_disk_full_db("m2_3");
        let reserve_path = guard.db_dir.join("chronos.reserve");
        assert!(reserve_path.exists(), "reserva deve existir antes da falha");

        save_rule(
            "r_df_m2_3",
            "App M2 3",
            600,
            "SELF_CONTROL",
            "APP",
            "com.df.m2_3",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("r_df_m2_3");

        let base = 86_400 * 20_000 + 36_000;
        FORCE_USAGE_WRITE_FAIL_ONCE.store(true, std::sync::atomic::Ordering::SeqCst);

        assert!(
            record_usage_interval("com.df.m2_3", base, base + 60),
            "2a tentativa apos apagar a reserva deve gravar"
        );
        assert!(
            !reserve_path.exists(),
            "reserva deve ser apagada na 1a falha de escrita"
        );
        assert!(
            PENDING_USAGE.lock().is_empty(),
            "escrita que gravou na 2a tentativa nao deve deixar pendente"
        );
        let db_sum: i64 = {
            let conn = db::get_conn().lock();
            conn.query_row(
                "SELECT COALESCE(SUM(ended_at_utc - started_at_utc), 0) FROM usage_intervals WHERE entity_id = 'r_df_m2_3'",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(db_sum, 60);
    }

    #[test]
    fn disk_full_m2_4_both_attempts_fail_queues_pending_and_deletes_reserve() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let guard = setup_disk_full_db("m2_4");
        let reserve_path = guard.db_dir.join("chronos.reserve");
        assert!(reserve_path.exists(), "reserva deve existir antes da falha");

        save_rule(
            "r_df_m2_4",
            "App M2 4",
            600,
            "SELF_CONTROL",
            "APP",
            "com.df.m2_4",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("r_df_m2_4");

        let base = 86_400 * 20_000 + 36_000;
        FORCE_USAGE_WRITE_FAIL.store(true, std::sync::atomic::Ordering::SeqCst);

        assert!(!record_usage_interval("com.df.m2_4", base, base + 60));
        assert!(
            !reserve_path.exists(),
            "reserva deve ter sido apagada ao tentar recuperar"
        );
        assert!(!PENDING_USAGE.lock().is_empty(), "falha dupla deve ir para pendente");
        assert_eq!(evaluate_foreground("com.df.m2_4", base + 60).consumed_seconds, 60);

        let db_sum: i64 = {
            let conn = db::get_conn().lock();
            conn.query_row(
                "SELECT COALESCE(SUM(ended_at_utc - started_at_utc), 0) FROM usage_intervals WHERE entity_id = 'r_df_m2_4'",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(db_sum, 0);
    }

    #[test]
    fn disk_full_m2_5_recreates_reserve_after_write_succeeds_respecting_rate_limit() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let guard = setup_disk_full_db("m2_5");
        let reserve_path = guard.db_dir.join("chronos.reserve");
        assert!(reserve_path.exists(), "reserva inicial deve existir");

        save_rule(
            "r_df_m2_5",
            "App M2 5",
            600,
            "SELF_CONTROL",
            "APP",
            "com.df.m2_5",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("r_df_m2_5");

        let base = 86_400 * 20_000 + 36_000;
        FORCE_USAGE_WRITE_FAIL.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = record_usage_interval("com.df.m2_5", base, base + 30);
        assert!(!reserve_path.exists(), "reserva deve estar apagada apos falha");

        // Escrita volta, mas ainda dentro de 1 minuto (< 60s): nao recria ainda
        FORCE_USAGE_WRITE_FAIL.store(false, std::sync::atomic::Ordering::SeqCst);
        crate::trusted_time::set_runtime_offset(30);
        assert!(record_usage_interval("com.df.m2_5", base + 30, base + 60));
        assert!(
            !reserve_path.exists(),
            "nao deve recriar a reserva antes de 1 minuto"
        );

        // Passou >= 60s e escrita deu certo: recria a reserva com 1 MB
        crate::trusted_time::set_runtime_offset(61);
        assert!(record_usage_interval("com.df.m2_5", base + 60, base + 90));
        let meta = std::fs::metadata(&reserve_path)
            .expect("reserva deve ser recriada apos 1 minuto com escrita bem-sucedida");
        assert_eq!(meta.len(), 1_048_576);
    }

    #[test]
    fn disk_full_m2_6_readonly_dir_opens_without_panic() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let guard = setup_disk_full_db("m2_6");
        let reserve_path = guard.db_dir.join("chronos.reserve");
        let _ = std::fs::remove_file(&reserve_path);

        // Mantem -wal/-shm abertos para o SQLite reabrir o banco em pasta 0555 sem criar novos arquivos auxiliares
        let keep_wal = rusqlite::Connection::open(&guard.db_file).expect("open keep_wal");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&guard.db_dir, std::fs::Permissions::from_mode(0o555))
                .expect("chmod 0555 dir");
        }
        // No Windows chmod/set_readonly em pasta não impede criação de arquivos; criar um diretório em chronos.reserve bloqueia a criação do arquivo de reserva.
        #[cfg(not(unix))]
        std::fs::create_dir(&reserve_path).expect("create dir blocking reserve file");

        let res = db::init_db(&guard.db_file);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&guard.db_dir, std::fs::Permissions::from_mode(0o755));
        }
        drop(keep_wal);

        assert!(res.is_ok(), "app deve abrir mesmo sem conseguir criar reserva: {:?}", res);
        #[cfg(unix)]
        assert!(!reserve_path.exists());
        #[cfg(not(unix))]
        assert!(!reserve_path.is_file());
    }

    struct DiskFullVaultGuard {
        prev_vault: Option<std::ffi::OsString>,
        prev_prog_data: Option<std::ffi::OsString>,
        prev_dev: bool,
        dir: std::path::PathBuf,
    }
    impl Drop for DiskFullVaultGuard {
        fn drop(&mut self) {
            match &self.prev_vault {
                Some(v) => unsafe { std::env::set_var("CHRONOS_VAULT_DIR", v) },
                None => unsafe { std::env::remove_var("CHRONOS_VAULT_DIR") },
            }
            match &self.prev_prog_data {
                Some(v) => unsafe { std::env::set_var("CHRONOS_PROGRAM_DATA_DIR", v) },
                None => unsafe { std::env::remove_var("CHRONOS_PROGRAM_DATA_DIR") },
            }
            crate::profile::clear_app_data_dir_for_test();
            crate::profile::set_dev(self.prev_dev);
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn setup_disk_full_vault(tag: &str) -> DiskFullVaultGuard {
        let dir = std::env::temp_dir().join(format!(
            "chronos_disk_full_vault_{}_{}",
            tag,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp vault dir");
        let prev_dev = crate::profile::is_dev();
        let guard = DiskFullVaultGuard {
            prev_vault: std::env::var_os("CHRONOS_VAULT_DIR"),
            prev_prog_data: std::env::var_os("CHRONOS_PROGRAM_DATA_DIR"),
            prev_dev,
            dir: dir.clone(),
        };
        unsafe { std::env::set_var("CHRONOS_VAULT_DIR", &dir) };
        unsafe { std::env::set_var("CHRONOS_PROGRAM_DATA_DIR", &dir) };
        crate::profile::set_app_data_dir(&dir.to_string_lossy());
        crate::profile::set_dev(true);
        guard
    }

    #[test]
    fn disk_full_m3_1_ab_on_logs_tamper_and_sets_notice_once() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _vault = setup_disk_full_vault("m3_1");
        let _guard = setup_disk_full_db("m3_1");
        enable_anti_cheat("CHALLENGE", None).unwrap();
        assert!(crate::locked_tz::is_tz_change_protected());

        save_rule(
            "r_df_m3_1",
            "App M3 1",
            600,
            "SELF_CONTROL",
            "APP",
            "com.df.m3_1",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("r_df_m3_1");

        let base = 86_400 * 20_000 + 36_000;
        FORCE_USAGE_WRITE_FAIL.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = record_usage_interval("com.df.m3_1", base, base + 30);

        let user = crate::vault::current_user();
        let events = crate::vault::read_tamper_events(&user, 10);
        let df_events: Vec<_> = events.iter().filter(|e| e.kind == "disk_full").collect();
        assert_eq!(df_events.len(), 1, "esperava 1 linha disk_full, obteve {df_events:?}");
        assert_eq!(
            df_events[0].detail,
            "Disco cheio: o Chronos guarda o uso em memória e continua contando"
        );
        assert!(crate::api::simple::take_disk_full_notice());
        assert!(!crate::api::simple::take_disk_full_notice());
    }

    #[test]
    fn disk_full_m3_2_more_failures_in_same_episode_do_not_repeat() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _vault = setup_disk_full_vault("m3_2");
        let _guard = setup_disk_full_db("m3_2");
        enable_anti_cheat("CHALLENGE", None).unwrap();

        save_rule(
            "r_df_m3_2",
            "App M3 2",
            600,
            "SELF_CONTROL",
            "APP",
            "com.df.m3_2",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("r_df_m3_2");

        let base = 86_400 * 20_000 + 36_000;
        FORCE_USAGE_WRITE_FAIL.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = record_usage_interval("com.df.m3_2", base, base + 30);
        assert!(crate::api::simple::take_disk_full_notice());

        // Mais falhas no mesmo episodio nao devem repetir aviso nem tamper log
        let _ = record_usage_interval("com.df.m3_2", base + 30, base + 60);
        let _ = record_usage_interval("com.df.m3_2", base + 60, base + 90);

        assert!(!crate::api::simple::take_disk_full_notice());
        let user = crate::vault::current_user();
        let events = crate::vault::read_tamper_events(&user, 10);
        let df_events: Vec<_> = events.iter().filter(|e| e.kind == "disk_full").collect();
        assert_eq!(df_events.len(), 1, "esperava ainda 1 linha disk_full, obteve {df_events:?}");
    }

    #[test]
    fn disk_full_m3_3_write_recovers_and_fails_again_starts_new_episode() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _vault = setup_disk_full_vault("m3_3");
        let _guard = setup_disk_full_db("m3_3");
        enable_anti_cheat("CHALLENGE", None).unwrap();

        save_rule(
            "r_df_m3_3",
            "App M3 3",
            600,
            "SELF_CONTROL",
            "APP",
            "com.df.m3_3",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("r_df_m3_3");

        let base = 86_400 * 20_000 + 36_000;
        FORCE_USAGE_WRITE_FAIL.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = record_usage_interval("com.df.m3_3", base, base + 30);
        assert!(crate::api::simple::take_disk_full_notice());

        // Escrita volta e passa >= 60s para recriar reserva e encerrar episodio
        FORCE_USAGE_WRITE_FAIL.store(false, std::sync::atomic::Ordering::SeqCst);
        crate::trusted_time::set_runtime_offset(61);
        assert!(record_usage_interval("com.df.m3_3", base + 30, base + 60));

        // Falha de novo -> novo episodio
        FORCE_USAGE_WRITE_FAIL.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = record_usage_interval("com.df.m3_3", base + 60, base + 90);

        assert!(crate::api::simple::take_disk_full_notice());
        assert!(!crate::api::simple::take_disk_full_notice());
        let user = crate::vault::current_user();
        let events = crate::vault::read_tamper_events(&user, 10);
        let df_events: Vec<_> = events.iter().filter(|e| e.kind == "disk_full").collect();
        assert_eq!(df_events.len(), 2, "esperava 2 linhas disk_full, obteve {df_events:?}");
    }

    #[test]
    fn disk_full_m3_4_without_ab_or_parental_sets_notice_but_no_tamper_log() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _vault = setup_disk_full_vault("m3_4");
        let _guard = setup_disk_full_db("m3_4");
        assert!(!crate::locked_tz::is_tz_change_protected());

        save_rule(
            "r_df_m3_4",
            "App M3 4",
            600,
            "SELF_CONTROL",
            "APP",
            "com.df.m3_4",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("r_df_m3_4");

        let base = 86_400 * 20_000 + 36_000;
        FORCE_USAGE_WRITE_FAIL.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = record_usage_interval("com.df.m3_4", base, base + 30);

        assert!(crate::api::simple::take_disk_full_notice());
        assert!(!crate::api::simple::take_disk_full_notice());
        let user = crate::vault::current_user();
        let events = crate::vault::read_tamper_events(&user, 10);
        let df_events: Vec<_> = events.iter().filter(|e| e.kind == "disk_full").collect();
        assert_eq!(df_events.len(), 0, "sem AB/parental nao deve gravar burla: {df_events:?}");
    }

    #[test]
    fn disk_full_w_1_preallocated_wal_full_disk_without_sqlite_full_logs_and_notifies() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _vault = setup_disk_full_vault("w_1");
        let guard = setup_disk_full_db("w_1");
        enable_anti_cheat("CHALLENGE", None).unwrap();
        assert!(crate::locked_tz::is_tz_change_protected());

        save_rule(
            "r_df_w_warm",
            "Warmup",
            3600,
            "SELF_CONTROL",
            "APP",
            "com.df.warm",
            None,
            None,
        )
        .unwrap();
        save_rule(
            "r_df_w1",
            "Nuvem QA",
            1800,
            "SELF_CONTROL",
            "SITE",
            "example.org",
            None,
            None,
        )
        .unwrap();
        LAST_NONCOUNTED.lock().remove("r_df_w_warm");
        LAST_NONCOUNTED.lock().remove("r_df_w1");

        let base = 86_400 * 20_000 + 36_000;
        {
            let conn = db::get_conn().lock();
            // Aquece o WAL até o autocheckpoint (~1000 frames / ~4,2 MB) para que novas
            // atualizações sobrescrevam o arquivo -wal já alocado sem crescer no disco.
            for s in 1..=1010 {
                update_usage_for_tick(&conn, "r_df_w_warm", base + s, true).unwrap();
            }
            // Deixa r_df_w1 com intervalo ativo pré-existente (como Nuvem QA em 960 s).
            assert_eq!(
                update_usage_for_tick(&conn, "r_df_w1", base + 1011, true),
                Some(1)
            );
        }

        let wal_path = std::path::PathBuf::from(format!("{}-wal", guard.db_file));
        let db_len_before = std::fs::metadata(&guard.db_file).unwrap().len();
        let wal_len_before = std::fs::metadata(&wal_path).unwrap().len();
        assert!(
            wal_len_before > 1_000_000,
            "WAL deveria estar pré-alocado (>1 MB), obteve {wal_len_before}"
        );

        // Disco chega a 0 B livres (< RESERVE_FILE_SIZE), mas UPDATE no WAL reutiliza blocos.
        FORCE_DISK_FREE_BYTES.store(0, std::sync::atomic::Ordering::SeqCst);
        {
            let conn = db::get_conn().lock();
            for s in 1..=10 {
                let c = update_usage_for_tick(&conn, "r_df_w1", base + 1011 + s, true).unwrap();
                assert_eq!(c, 1 + s);
            }
        }
        let db_len_after = std::fs::metadata(&guard.db_file).unwrap().len();
        let wal_len_after = std::fs::metadata(&wal_path).unwrap().len();
        assert_eq!(db_len_after, db_len_before, "db não cresceu no disco");
        assert_eq!(wal_len_after, wal_len_before, "wal não cresceu no disco");

        let user = crate::vault::current_user();
        let events = crate::vault::read_tamper_events(&user, 10);
        let df_events: Vec<_> = events.iter().filter(|e| e.kind == "disk_full").collect();
        assert_eq!(
            df_events.len(),
            1,
            "esperava 1 linha disk_full no caminho desktop com 0 B livres, obteve {df_events:?}"
        );
        assert!(
            crate::api::simple::take_disk_full_notice(),
            "esperava aviso pendente de disco cheio no caminho desktop"
        );
    }

    #[test]
    fn disk_full_w_2_zero_free_logs_once_across_3_ticks() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _vault = setup_disk_full_vault("w_2");
        let _guard = setup_disk_full_db("w_2");
        enable_anti_cheat("CHALLENGE", None).unwrap();
        save_rule("r_df_w2", "App W2", 1800, "SELF_CONTROL", "APP", "com.df.w2", None, None).unwrap();
        LAST_NONCOUNTED.lock().remove("r_df_w2");

        let base = 86_400 * 20_000 + 36_000;
        FORCE_DISK_FREE_BYTES.store(0, std::sync::atomic::Ordering::SeqCst);
        {
            let conn = db::get_conn().lock();
            update_usage_for_tick(&conn, "r_df_w2", base, true).unwrap();
            update_usage_for_tick(&conn, "r_df_w2", base + 30, true).unwrap();
            update_usage_for_tick(&conn, "r_df_w2", base + 60, true).unwrap();
        }

        let user = crate::vault::current_user();
        let events = crate::vault::read_tamper_events(&user, 10);
        let df_events: Vec<_> = events.iter().filter(|e| e.kind == "disk_full").collect();
        assert_eq!(df_events.len(), 1, "esperava 1 linha disk_full em 3 ticks com 0 B, obteve {df_events:?}");
        assert!(crate::api::simple::take_disk_full_notice());
        assert!(!crate::api::simple::take_disk_full_notice());
    }

    #[test]
    fn disk_full_w_3_recovers_at_5mb_then_logs_new_episode() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _vault = setup_disk_full_vault("w_3");
        let _guard = setup_disk_full_db("w_3");
        enable_anti_cheat("CHALLENGE", None).unwrap();
        save_rule("r_df_w3", "App W3", 1800, "SELF_CONTROL", "APP", "com.df.w3", None, None).unwrap();
        LAST_NONCOUNTED.lock().remove("r_df_w3");

        let base = 86_400 * 20_000 + 36_000;
        FORCE_DISK_FREE_BYTES.store(0, std::sync::atomic::Ordering::SeqCst);
        {
            let conn = db::get_conn().lock();
            update_usage_for_tick(&conn, "r_df_w3", base, true).unwrap();
        }
        assert!(crate::api::simple::take_disk_full_notice());

        // Espaço volta a 5 MB (>= 2 MB) -> fecha episódio
        FORCE_DISK_FREE_BYTES.store(5 * 1024 * 1024, std::sync::atomic::Ordering::SeqCst);
        {
            let conn = db::get_conn().lock();
            update_usage_for_tick(&conn, "r_df_w3", base + 30, true).unwrap();
        }
        assert!(!crate::api::simple::take_disk_full_notice());

        // Volta a 0 B -> novo episódio pode logar de novo
        FORCE_DISK_FREE_BYTES.store(0, std::sync::atomic::Ordering::SeqCst);
        {
            let conn = db::get_conn().lock();
            update_usage_for_tick(&conn, "r_df_w3", base + 60, true).unwrap();
        }

        let user = crate::vault::current_user();
        let events = crate::vault::read_tamper_events(&user, 10);
        let df_events: Vec<_> = events.iter().filter(|e| e.kind == "disk_full").collect();
        assert_eq!(df_events.len(), 2, "esperava 2 linhas disk_full apos recuperar 5 MB, obteve {df_events:?}");
        assert!(crate::api::simple::take_disk_full_notice());
        assert!(!crate::api::simple::take_disk_full_notice());
    }

    #[test]
    fn disk_full_w_4_hysteresis_1_5mb_neither_opens_nor_closes() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _vault = setup_disk_full_vault("w_4");
        let _guard = setup_disk_full_db("w_4");
        enable_anti_cheat("CHALLENGE", None).unwrap();
        save_rule("r_df_w4", "App W4", 1800, "SELF_CONTROL", "APP", "com.df.w4", None, None).unwrap();
        LAST_NONCOUNTED.lock().remove("r_df_w4");

        let base = 86_400 * 20_000 + 36_000;
        let between_limits = 1_572_864; // 1,5 MB (entre 1 MB e 2 MB)

        // Fechado + 1,5 MB -> não abre
        FORCE_DISK_FREE_BYTES.store(between_limits, std::sync::atomic::Ordering::SeqCst);
        {
            let conn = db::get_conn().lock();
            update_usage_for_tick(&conn, "r_df_w4", base, true).unwrap();
        }
        let user = crate::vault::current_user();
        let events0 = crate::vault::read_tamper_events(&user, 10);
        assert_eq!(events0.iter().filter(|e| e.kind == "disk_full").count(), 0);
        assert!(!crate::api::simple::take_disk_full_notice());

        // Abre com 0 B
        FORCE_DISK_FREE_BYTES.store(0, std::sync::atomic::Ordering::SeqCst);
        {
            let conn = db::get_conn().lock();
            update_usage_for_tick(&conn, "r_df_w4", base + 30, true).unwrap();
        }
        assert!(crate::api::simple::take_disk_full_notice());

        // Sobe para 1,5 MB -> não fecha episódio
        FORCE_DISK_FREE_BYTES.store(between_limits, std::sync::atomic::Ordering::SeqCst);
        {
            let conn = db::get_conn().lock();
            update_usage_for_tick(&conn, "r_df_w4", base + 60, true).unwrap();
        }

        // Volta para 0 B -> ainda é o mesmo episódio (1 linha só)
        FORCE_DISK_FREE_BYTES.store(0, std::sync::atomic::Ordering::SeqCst);
        {
            let conn = db::get_conn().lock();
            update_usage_for_tick(&conn, "r_df_w4", base + 90, true).unwrap();
        }

        let events1 = crate::vault::read_tamper_events(&user, 10);
        let df_events: Vec<_> = events1.iter().filter(|e| e.kind == "disk_full").collect();
        assert_eq!(df_events.len(), 1, "1,5 MB nao deve fechar episodio, obteve {df_events:?}");
        assert!(!crate::api::simple::take_disk_full_notice());
    }

    #[test]
    fn disk_full_w_5_free_space_query_error_does_not_mark_or_close() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _vault = setup_disk_full_vault("w_5");
        let _guard = setup_disk_full_db("w_5");
        enable_anti_cheat("CHALLENGE", None).unwrap();
        save_rule("r_df_w5", "App W5", 1800, "SELF_CONTROL", "APP", "com.df.w5", None, None).unwrap();
        LAST_NONCOUNTED.lock().remove("r_df_w5");

        let base = 86_400 * 20_000 + 36_000;
        FORCE_DISK_FREE_BYTES.store(DISK_FREE_BYTES_ERROR, std::sync::atomic::Ordering::SeqCst);
        {
            let conn = db::get_conn().lock();
            update_usage_for_tick(&conn, "r_df_w5", base, true).unwrap();
        }
        let user = crate::vault::current_user();
        let events0 = crate::vault::read_tamper_events(&user, 10);
        assert_eq!(events0.iter().filter(|e| e.kind == "disk_full").count(), 0);
        assert!(!crate::api::simple::take_disk_full_notice());

        // Abre com 0 B, depois erro na consulta -> não fecha episódio
        FORCE_DISK_FREE_BYTES.store(0, std::sync::atomic::Ordering::SeqCst);
        {
            let conn = db::get_conn().lock();
            update_usage_for_tick(&conn, "r_df_w5", base + 30, true).unwrap();
        }
        assert!(crate::api::simple::take_disk_full_notice());

        FORCE_DISK_FREE_BYTES.store(DISK_FREE_BYTES_ERROR, std::sync::atomic::Ordering::SeqCst);
        {
            let conn = db::get_conn().lock();
            update_usage_for_tick(&conn, "r_df_w5", base + 60, true).unwrap();
        }
        FORCE_DISK_FREE_BYTES.store(0, std::sync::atomic::Ordering::SeqCst);
        {
            let conn = db::get_conn().lock();
            update_usage_for_tick(&conn, "r_df_w5", base + 90, true).unwrap();
        }

        let events1 = crate::vault::read_tamper_events(&user, 10);
        assert_eq!(events1.iter().filter(|e| e.kind == "disk_full").count(), 1);
        assert!(!crate::api::simple::take_disk_full_notice());
    }

    #[test]
    fn disk_full_w_6_check_rate_limited_to_30s() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _vault = setup_disk_full_vault("w_6");
        let _guard = setup_disk_full_db("w_6");
        enable_anti_cheat("CHALLENGE", None).unwrap();
        save_rule("r_df_w6", "App W6", 1800, "SELF_CONTROL", "APP", "com.df.w6", None, None).unwrap();
        LAST_NONCOUNTED.lock().remove("r_df_w6");

        let base = 86_400 * 20_000 + 36_000;
        FORCE_DISK_FREE_BYTES.store(5 * 1024 * 1024, std::sync::atomic::Ordering::SeqCst);
        {
            let conn = db::get_conn().lock();
            update_usage_for_tick(&conn, "r_df_w6", base, true).unwrap();
        }

        FORCE_DISK_FREE_BYTES.store(0, std::sync::atomic::Ordering::SeqCst);
        {
            let conn = db::get_conn().lock();
            update_usage_for_tick(&conn, "r_df_w6", base + 10, true).unwrap();
            update_usage_for_tick(&conn, "r_df_w6", base + 29, true).unwrap();
        }
        let user = crate::vault::current_user();
        let events0 = crate::vault::read_tamper_events(&user, 10);
        assert_eq!(events0.iter().filter(|e| e.kind == "disk_full").count(), 0);
        assert!(!crate::api::simple::take_disk_full_notice());

        {
            let conn = db::get_conn().lock();
            update_usage_for_tick(&conn, "r_df_w6", base + 30, true).unwrap();
        }
        let events1 = crate::vault::read_tamper_events(&user, 10);
        assert_eq!(events1.iter().filter(|e| e.kind == "disk_full").count(), 1);
        assert!(crate::api::simple::take_disk_full_notice());
    }

    #[test]
    fn w_breath_noext_uses_active_browser_url_not_only_window_title() {
        let base = std::env::temp_dir().join(format!("chronos_w_breath_noext_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let edge_default = base.join("Microsoft/Edge/User Data/Default");
        std::fs::create_dir_all(&edge_default).unwrap();
        let history_db = edge_default.join("History");
        {
            let hconn = rusqlite::Connection::open(&history_db).unwrap();
            hconn
                .execute_batch("CREATE TABLE urls (id INTEGER PRIMARY KEY, url TEXT, title TEXT, last_visit_time INTEGER);")
                .unwrap();
            for (url, title, ts) in [
                ("https://example.net/", "Example Domain", 300_i64),
                ("https://pt.wikipedia.org/wiki/Exemplo", "Exemplo – Wikipédia, a enciclopédia livre", 200_i64),
                ("https://www.google.com/search?q=example.net", "example.net - Pesquisa Google", 100_i64),
            ] {
                hconn
                    .execute(
                        "INSERT INTO urls (url, title, last_visit_time) VALUES (?1, ?2, ?3)",
                        rusqlite::params![url, title, ts],
                    )
                    .unwrap();
            }
        }
        let roots = crate::detector::BrowserSearchRoots {
            chromium_roots: vec![base.join("Microsoft/Edge/User Data")],
            firefox_roots: vec![],
        };

        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE config (key TEXT PRIMARY KEY, value TEXT);
             CREATE TABLE rules (
                 entity_id TEXT PRIMARY KEY,
                 display_name TEXT NOT NULL,
                 daily_quota_seconds INTEGER NOT NULL,
                 is_blocked_completely INTEGER NOT NULL DEFAULT 0,
                 mode TEXT NOT NULL DEFAULT 'PERSONAL',
                 updated_at_utc INTEGER NOT NULL DEFAULT 0,
                 target_type TEXT NOT NULL DEFAULT 'SITE',
                 pattern TEXT NOT NULL DEFAULT '',
                 weekend_quota_seconds INTEGER,
                 schedule_json TEXT,
                 reason TEXT,
                 icon TEXT,
                 breath_seconds INTEGER NOT NULL DEFAULT 0,
                 guardian_managed INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE usage_intervals (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 entity_id TEXT NOT NULL,
                 started_at_utc INTEGER NOT NULL,
                 ended_at_utc INTEGER NOT NULL
             );
             CREATE TABLE whitelist_groups (
                 entity_id TEXT PRIMARY KEY,
                 display_name TEXT NOT NULL DEFAULT '',
                 items TEXT NOT NULL DEFAULT ''
             );
             CREATE TABLE breath_grace (
                 entity_id TEXT PRIMARY KEY,
                 granted_until_utc INTEGER NOT NULL
             );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, target_type, pattern, breath_seconds)
             VALUES ('r_breath', 'Respiro QA', 600, 'SITE', 'example.net', 10),
                    ('r_wiki', 'Wikipedia', 600, 'SITE', 'wikipedia.org', 0)",
            [],
        )
        .unwrap();

        let now: i64 = 1_700_000_000;
        let get_ctx = |win: &crate::detector::ActiveWindowDetails| {
            crate::detector::ActivityDetector::get_active_browser_context_with_roots(win, &roots, None)
        };

        // 1. Edge sem extensão com título sem domínio ("Example Domain - Microsoft Edge") + URL ativa https://example.net/ -> deve detectar respiro pendente (fecha)
        let edge_example = crate::detector::ActiveWindowDetails {
            class: "msedge".into(),
            initial_class: "msedge".into(),
            title: "Example Domain - Microsoft Edge".into(),
            pid: 101,
            is_browser: true,
        };
        let (resolved_url, _) = get_ctx(&edge_example);
        assert_eq!(resolved_url, "https://example.net/");
        assert!(
            window_title_has_pending_breath_with_on_conn(&conn, &edge_example, now, &get_ctx),
            "Example Domain - Microsoft Edge com URL ativa https://example.net/ deve fechar"
        );

        // 2. Controle: Wikipedia (regra sem respiro) -> não fecha
        let edge_wiki = crate::detector::ActiveWindowDetails {
            class: "msedge".into(),
            initial_class: "msedge".into(),
            title: "Exemplo – Wikipédia, a enciclopédia livre - Microsoft Edge".into(),
            pid: 101,
            is_browser: true,
        };
        assert!(
            !window_title_has_pending_breath_with_on_conn(&conn, &edge_wiki, now, &get_ctx),
            "Wikipedia (sem respiro) não deve fechar"
        );

        // 3. Busca no Google com 'example.net' no título -> URL é google.com, não deve fechar
        let edge_search = crate::detector::ActiveWindowDetails {
            class: "msedge".into(),
            initial_class: "msedge".into(),
            title: "example.net - Pesquisa Google - Microsoft Edge".into(),
            pid: 101,
            is_browser: true,
        };
        assert!(
            !window_title_has_pending_breath_with_on_conn(&conn, &edge_search, now, &get_ctx),
            "Busca no Google mencionando example.net não deve fechar quando URL é google.com"
        );

        // 4. Fallback por título quando nenhuma URL está disponível no histórico/sessão
        let empty_ctx = |_: &crate::detector::ActiveWindowDetails| (String::new(), String::new());
        let edge_title_only = crate::detector::ActiveWindowDetails {
            class: "msedge".into(),
            initial_class: "msedge".into(),
            title: "Example Domain — example.net - Microsoft Edge".into(),
            pid: 101,
            is_browser: true,
        };
        assert!(
            window_title_has_pending_breath_with_on_conn(&conn, &edge_title_only, now, &empty_ctx),
            "Título contendo domínio deve servir como reserva quando URL não existe"
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn self_block_rules_refused_on_save_and_ignored_in_engine() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_self_block_engine_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");

        // 1. Criar regra mirando o Chronos deve falhar.
        for bad_app in [
            "chronos_app",
            "Chronos",
            "CHRONOS_APP.EXE",
            "/opt/chronos/chronos_app",
            r"C:\Program Files\Chronos\chronos_app.exe",
            "com.example.chronos_app",
            "com.example.chronos_app.dev",
            "io.github.danielwu05.chronos",
        ] {
            assert!(
                save_rule("r_bad", bad_app, 600, "SELF_CONTROL", "APP", bad_app, None, None).is_err(),
                "save_rule APP '{bad_app}' deveria ser recusado"
            );
        }
        for bad_site in [
            "127.0.0.1",
            "localhost:5545",
            "http://127.0.0.1:5545/blocked",
        ] {
            assert!(
                save_rule("r_bad_site", "Local", 600, "SELF_CONTROL", "SITE", bad_site, None, None).is_err(),
                "save_rule SITE '{bad_site}' deveria ser recusado"
            );
        }
        assert!(save_rule("r_empty", "Vazio", 600, "SELF_CONTROL", "APP", "   ", None, None).is_err());

        // 2. Casos parecidos (casamento exato, nunca substring) DEVEM poder ser bloqueados.
        for ok_app in ["chronostimer", "chronosphere.exe", "mychronos"] {
            save_rule(&format!("id_{ok_app}"), ok_app, 600, "SELF_CONTROL", "APP", ok_app, None, None)
                .expect("app parecido com chronos deve poder ser salvo");
        }
        assert!(evaluate_foreground("chronostimer", crate::trusted_time::now_secs()).matched_entity_id.is_some());

        // 3. Dado antigo no banco mirando o Chronos (com bloqueio total, +18 e trava de lazer ativos) NÃO bloqueia nem conta.
        {
            let conn = db::get_conn().lock();
            conn.execute(
                "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, updated_at_utc, target_type, pattern)
                 VALUES
                   ('old_app', 'Chronos', 0, 1, 'SELF_CONTROL', 1000, 'APP', 'chronos_app'),
                   ('old_dev', 'Chronos Dev', 0, 1, 'SELF_CONTROL', 1000, 'APP', 'com.example.chronos_app.dev'),
                   ('old_and', 'Chronos Android', 0, 1, 'SELF_CONTROL', 1000, 'APP', 'io.github.danielwu05.chronos'),
                   ('old_site', 'Localhost', 0, 1, 'SELF_CONTROL', 1000, 'SITE', '127.0.0.1,localhost:5545,http://127.0.0.1:5545/blocked'),
                   ('old_grp', 'Misto', 0, 1, 'SELF_CONTROL', 1000, 'GROUP', '{\"apps\":[{\"name\":\"Chronos\",\"exec\":\"chronos_app\"},{\"name\":\"Firefox\",\"exec\":\"firefox\"}],\"sites\":[\"127.0.0.1\",\"reddit.com\"]}')",
                [],
            )
            .unwrap();
        }
        let now = crate::trusted_time::now_secs();
        db::set_config("leisure_locked_until_utc", &(now + 3600).to_string()).unwrap();

        for target in [
            "chronos_app",
            "Chronos",
            "CHRONOS_APP.EXE",
            "com.example.chronos_app",
            "com.example.chronos_app.dev",
            "io.github.danielwu05.chronos",
            "127.0.0.1",
            "http://127.0.0.1:5545/blocked",
            "http://localhost:5545/",
        ] {
            let dec = evaluate_foreground(target, now);
            assert!(!dec.is_blocked, "evaluate_foreground('{target}') nunca pode bloquear");
            assert!(dec.matched_entity_id.is_none(), "evaluate_foreground('{target}') não deve casar regra");
            assert!(!record_usage_interval(target, now - 5, now), "record_usage_interval('{target}') não deve contar");
        }

        // Grupo misto: firefox e reddit.com bloqueiam; chronos_app e 127.0.0.1 não.
        assert!(evaluate_foreground("firefox", now).is_blocked);
        assert!(evaluate_foreground("reddit.com", now).is_blocked);
        let chronos_win = crate::detector::ActiveWindowDetails {
            class: "com.example.chronos_app.dev".into(),
            initial_class: "com.example.chronos_app.dev".into(),
            title: "Chronos".into(),
            pid: 99999,
            is_browser: false,
        };
        assert!(
            evaluate_app_target_activity_with_host(
                &AppTarget { name: "Chronos".into(), exec: "chronos_app".into() },
                &chronos_win,
                "chronos",
                &[],
                None,
                &mut |_| true,
            )
            .is_none(),
            "evaluate_app_target_activity nunca pode ativar para o próprio Chronos"
        );

        let dns = crate::api::android::get_dns_blocked_domains();
        assert!(!dns.iter().any(|d| d == "127.0.0.1" || d == "localhost"), "DNS não pode bloquear loopback: {dns:?}");
        assert!(dns.iter().any(|d| d == "reddit.com"), "reddit.com do grupo misto segue bloqueado: {dns:?}");

        // Seletor desktop exclui Chronos e mantém chronostimer / firefox.
        let dir = std::env::temp_dir().join(format!("chronos_desktop_self_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("chronos.desktop"),
            "[Desktop Entry]\nType=Application\nName=Chronos\nExec=/opt/chronos/chronos_app\n",
        ).unwrap();
        std::fs::write(
            dir.join("chronostimer.desktop"),
            "[Desktop Entry]\nType=Application\nName=Chronos Timer\nExec=chronostimer\n",
        ).unwrap();
        let listed = list_installed_desktop_apps_in_dirs(&[dir.clone()]);
        assert!(!listed.iter().any(|a| a.exec.contains("chronos_app")), "lista não deve conter chronos_app");
        assert!(listed.iter().any(|a| a.exec == "chronostimer"), "lista deve conter chronostimer");

        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_file(&db_file);
    }

    #[cfg(unix)]
    #[test]
    fn tokens_monthly_read_old_db_and_locked_tz_midnight() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("tokens_monthly_extra");

        // 2027-01-01 01:00:00Z = 2026-12-31 22:00:00 in America/Sao_Paulo (-03:00)
        let jan1_01z = crate::holidays::to_days(2027, 1, 1) * 86400 + 3600;
        let _guard = Core1TzAndClockGuard::set("UTC", jan1_01z);
        db::set_config(crate::locked_tz::CONFIG_KEY, "America/Sao_Paulo").unwrap();
        crate::locked_tz::refresh_cache_from_str("America/Sao_Paulo");

        // Old DB with last_reset_month = 0 and 0 tokens renews on first read in locked_tz (202612)
        {
            let conn = db::get_conn().lock();
            conn.execute(
                "UPDATE emergency_tokens SET remaining_tokens = 0, last_reset_month = 0, leisure_locked_until_utc = 0 WHERE id = 1",
                [],
            ).unwrap();
        }
        assert_eq!(db::get_database_stats().unwrap().emergency_tokens, 2);

        // Spend 1 token in December (America/Sao_Paulo is still 2026-12-31 22:00 even though OS TZ is UTC 2027-01-01)
        save_rule("tm_tz", "TM", 600, "SELF_CONTROL", "SITE", "tmtz.example", None, None).unwrap();
        assert!(use_emergency_token("tm_tz").success);
        assert_eq!(db::get_database_stats().unwrap().emergency_tokens, 1);

        // 2nd read in same locked month does NOT renew again
        assert_eq!(db::get_database_stats().unwrap().emergency_tokens, 1);

        // Cross midnight in locked_tz (2027-01-01 03:00:00Z = 2027-01-01 00:00:00 -03:00) -> renews to 2!
        Core1TzAndClockGuard::move_to(jan1_01z + 2 * 3600);
        assert_eq!(db::get_database_stats().unwrap().emergency_tokens, 2);

        drop(_guard);
        let _ = std::fs::remove_file(&db_file);
    }
}

#[cfg(test)]
mod sched_edge_tests {
    use super::*;
    // sqlite_dow: 0 = domingo … 4 = quinta, 5 = sexta, 6 = sábado. ISO em `days`: 4 = qui, 5 = sex, 6 = sáb.
    const FRI_ONLY: &str = r#"{"days":[5],"time_window_enabled":true,"time_window_start":"22:00","time_window_end":"02:00","time_window_mode":"BLOCK_INSIDE"}"#;
    const FRI_SAT: &str = r#"{"days":[5,6],"time_window_enabled":true,"time_window_start":"22:00","time_window_end":"02:00","time_window_mode":"BLOCK_INSIDE"}"#;

    #[test]
    fn sched_edge_1_fri_22_02_owns_saturday_dawn() {
        assert_eq!(evaluate_schedule_window(Some(FRI_ONLY), 1, 0, 6), (true, true), "sáb 01:00 = madrugada da janela de sexta");
        assert_eq!(evaluate_schedule_window(Some(FRI_ONLY), 3, 0, 6), (false, false), "sáb 03:00 livre (sábado não marcado)");
        assert_eq!(evaluate_schedule_window(Some(FRI_ONLY), 23, 0, 5), (true, true), "sex 23:00 bloqueado");
        assert_eq!(evaluate_schedule_window(Some(FRI_ONLY), 1, 0, 4).1, false, "qui 01:00 livre");
        assert_eq!(evaluate_schedule_window(Some(FRI_ONLY), 1, 0, 5), (true, false), "sex 01:00 = madrugada de quinta (não marcada)");
    }

    #[test]
    fn sched_edge_2_fri_sat_saturday_night_blocked() {
        assert_eq!(evaluate_schedule_window(Some(FRI_SAT), 23, 0, 6), (true, true));
        assert_eq!(evaluate_schedule_window(Some(FRI_SAT), 1, 30, 0), (true, true), "dom 01:30 = madrugada da janela de sábado");
    }

    #[test]
    fn sched_edge_3_normal_window_unchanged() {
        let s = r#"{"days":[1,2,3,4,5],"time_window_enabled":true,"time_window_start":"08:00","time_window_end":"17:00","time_window_mode":"BLOCK_INSIDE"}"#;
        assert_eq!(evaluate_schedule_window(Some(s), 9, 0, 1), (true, true));
        assert_eq!(evaluate_schedule_window(Some(s), 17, 0, 1), (true, false));
        assert_eq!(evaluate_schedule_window(Some(s), 9, 0, 6), (false, false), "sábado não marcado");
        let allow = r#"{"days":[5],"time_window_enabled":true,"time_window_start":"22:00","time_window_end":"02:00","time_window_mode":"ALLOW_INSIDE"}"#;
        assert_eq!(evaluate_schedule_window(Some(allow), 1, 0, 6), (true, false), "liberar 22-02: sáb 01:00 está dentro da janela de sexta");
        assert_eq!(evaluate_schedule_window(Some(allow), 12, 0, 5), (true, true), "sex 12:00 fora da janela → bloqueado");
    }

    #[test]
    fn sched_edge_4_seconds_until_unlock_on_saturday_dawn() {
        assert_eq!(seconds_until_schedule_unlock(Some(FRI_ONLY), 1, 0, 0, 6), Some(3600));
        // sex 23:00, sábado NÃO marcado: a janela de sexta vai até sáb 02:00 → 3 h.
        assert_eq!(seconds_until_schedule_unlock(Some(FRI_ONLY), 23, 0, 0, 5), Some(3 * 3600));
    }

    #[test]
    fn sched_edge_6_old_data_start_equals_end_is_window_off() {
        let block = r#"{"days":[],"time_window_enabled":true,"time_window_start":"08:00","time_window_end":"08:00","time_window_mode":"BLOCK_INSIDE"}"#;
        let allow = r#"{"days":[],"time_window_enabled":true,"time_window_start":"08:00","time_window_end":"08:00","time_window_mode":"ALLOW_INSIDE"}"#;
        assert_eq!(evaluate_schedule_window(Some(block), 8, 0, 1), (true, false));
        assert_eq!(evaluate_schedule_window(Some(allow), 12, 0, 1), (true, false), "início = fim não pode bloquear o dia todo");
        assert_eq!(schedule_window_validation_error(Some(block)).is_some(), true);
        assert!(schedule_window_validation_error(Some(FRI_ONLY)).is_none());
        assert!(schedule_window_validation_error(None).is_none());
    }
}

#[cfg(test)]
mod f6_w_breath_deadlock_tests {
    use super::*;

    /// F-6 W (15/12): com o banco global, a decisão do respiro segurava a trava e resolvia a cota com
    /// `apply_holiday_quota` (que pega a trava de novo) → a thread se travava e o app congelava no W.
    #[test]
    fn f6w_pending_breath_with_global_db_does_not_deadlock() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_f6w_deadlock_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        {
            let conn = db::get_conn().lock();
            conn.execute(
                "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, updated_at_utc, target_type, pattern, breath_seconds)
                 VALUES ('group_f6w', 'Respiro QA', 3600, 0, 'SELF_CONTROL', 1, 'GROUP', '{\"apps\":[],\"sites\":[\"example.net\"]}', 10)",
                [],
            )
            .unwrap();
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let r = window_title_has_pending_breath("example.net - Microsoft Edge");
            let _ = tx.send(r);
        });
        let got = rx.recv_timeout(std::time::Duration::from_secs(5));
        assert!(got.is_ok(), "window_title_has_pending_breath travou (deadlock na trava do banco)");
        assert!(got.unwrap(), "example.net com respiro pendente deve dar true");
        let _ = std::fs::remove_file(&db_file);
    }

    #[test]
    fn visible_notif_text_populates_detected_target_name() {
        use crate::detector::{ActiveWindowDetails, WindowInfo};
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_vnt_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        LAST_NONCOUNTED.lock().clear();
        *LAST_ACTIVE_ENTITY.lock() = None;
        {
            let conn = db::get_conn().lock();
            conn.execute(
                "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, updated_at_utc, target_type, pattern)
                 VALUES
                 ('g_wiki', 'Pessoal ''Pai''', 3600, 0, 'SELF_CONTROL', 1, 'GROUP', '{\"apps\":[{\"name\":\"Discord\",\"exec\":\"discord\"}],\"sites\":[\"wikipedia.org\",\"o''reilly.com\"]}')",
                [],
            )
            .unwrap();
        }
        let now = 1_700_000_000;
        let idle = ActiveWindowDetails {
            class: "code".into(),
            initial_class: "code".into(),
            title: "Editor".into(),
            pid: 100,
            is_browser: false,
        };
        let browser = ActiveWindowDetails {
            class: "chromium".into(),
            initial_class: "chromium".into(),
            title: "Wikipedia".into(),
            pid: 200,
            is_browser: true,
        };
        let discord_win = WindowInfo {
            class: "discord".into(),
            initial_class: "discord".into(),
            title: "Discord".into(),
            pid: 300,
            address: String::new(),
        };
        let vis_wiki = VisibleBrowserCtx {
            win_lower: "wikipedia - chromium".into(),
            url_lower: "https://pt.wikipedia.org/wiki/rust".into(),
            title_lower: "wikipedia".into(),
        };
        let no_media_pats = |_: &[String]| (false, None);
        let no_media_bg = |_: &str| (false, None);

        // 1. Janela visível sem foco (nome com aspas na sessão)
        let t_vis = tick_entity_with(
            "g_wiki", now, &idle, "", "", &[], &[vis_wiki],
            &no_media_pats, &no_media_bg,
        ).unwrap();
        assert_eq!(t_vis.detected_target_name.as_deref(), Some("wikipedia.org"));

        // 2. Foco em site (nome com aspas no site)
        let t_site = tick_entity_with(
            "g_wiki", now + 1, &browser, "https://o'reilly.com/book", "o'reilly", &[], &[],
            &no_media_pats, &no_media_bg,
        ).unwrap();
        assert_eq!(t_site.detected_target_name.as_deref(), Some("o'reilly.com"));

        // 3. Foco em app
        let t_app = tick_entity_with(
            "g_wiki", now + 2, &idle, "", "", &[discord_win], &[],
            &no_media_pats, &no_media_bg,
        ).unwrap();
        assert_eq!(t_app.detected_target_name.as_deref(), Some("Discord"));

        // 4. Mídia em reprodução
        let media_wiki = |_: &[String]| (true, Some("Wikipedia Podcast".to_string()));
        let t_media = tick_entity_with(
            "g_wiki", now + 3, &idle, "", "", &[], &[],
            &media_wiki, &no_media_bg,
        ).unwrap();
        assert_eq!(t_media.detected_target_name.as_deref(), Some("Wikipedia Podcast"));

        let _ = std::fs::remove_file(&db_file);
    }

    struct App1FakeWindowSystem {
        windows: Vec<crate::detector::WindowInfo>,
        closed_addresses: parking_lot::Mutex<Vec<String>>,
        closed_pids: parking_lot::Mutex<Vec<u32>>,
        killed_execs: parking_lot::Mutex<Vec<String>>,
        killed_pid_trees: parking_lot::Mutex<Vec<u32>>,
    }

    impl App1FakeWindowSystem {
        fn new(windows: Vec<crate::detector::WindowInfo>) -> Self {
            Self {
                windows,
                closed_addresses: parking_lot::Mutex::new(Vec::new()),
                closed_pids: parking_lot::Mutex::new(Vec::new()),
                killed_execs: parking_lot::Mutex::new(Vec::new()),
                killed_pid_trees: parking_lot::Mutex::new(Vec::new()),
            }
        }

        fn run_block(&self, app: &AppTarget) {
            close_app_target_with(
                app,
                "quota_exceeded",
                "test::app1",
                &self.windows,
                self,
                &mut |exec| self.killed_execs.lock().push(exec.to_string()),
                &mut |pid| self.killed_pid_trees.lock().push(pid),
                &mut |_, _| {},
            );
        }

        fn closed_addrs(&self) -> Vec<String> {
            self.closed_addresses.lock().clone()
        }

        fn closed_pids(&self) -> Vec<u32> {
            self.closed_pids.lock().clone()
        }

        fn killed_pids(&self) -> Vec<u32> {
            self.killed_pid_trees.lock().clone()
        }
    }

    impl crate::platform::ActiveWindow for App1FakeWindowSystem {
        fn is_supported(&self) -> bool { true }
        fn focused_window(&self) -> Result<Option<crate::platform::WindowRecord>, String> { Ok(None) }
        fn all_windows(&self) -> Result<Vec<crate::platform::WindowRecord>, String> {
            Ok(self.windows.iter().map(|w| crate::platform::WindowRecord {
                address: w.address.clone(),
                class: w.class.clone(),
                initial_class: w.initial_class.clone(),
                title: w.title.clone(),
                pid: w.pid,
                geometry: None,
                fullscreen: false,
                visibility: None,
            }).collect())
        }
        fn close_window_by_address(&self, address: &str) -> Result<(), String> {
            self.closed_addresses.lock().push(address.to_string());
            Ok(())
        }
        fn close_window_by_pid(&self, pid: u32) -> Result<(), String> {
            self.closed_pids.lock().push(pid);
            for w in &self.windows {
                if w.pid == pid && !w.address.is_empty() {
                    self.closed_addresses.lock().push(w.address.clone());
                }
            }
            Ok(())
        }
        fn close_window_by_class_pattern(&self, class_pattern: &str) -> Result<(), String> {
            for w in &self.windows {
                if crate::self_guard::is_chronos_window(&w.class, &w.initial_class)
                    || crate::self_guard::is_chronos_block_page_title(&w.title)
                {
                    continue;
                }
                if crate::platform::windows::windows_class_matches_close_pattern(
                    &w.class,
                    &w.initial_class,
                    class_pattern,
                ) {
                    self.closed_addresses.lock().push(w.address.clone());
                }
            }
            Ok(())
        }
        fn close_window_by_title(&self, title: &str) -> Result<(), String> {
            for w in &self.windows {
                if crate::self_guard::is_chronos_window(&w.class, &w.initial_class)
                    || crate::self_guard::is_chronos_block_page_title(&w.title)
                {
                    continue;
                }
                if crate::platform::windows::windows_title_matches_close_pattern(&w.title, title) {
                    self.closed_addresses.lock().push(w.address.clone());
                }
            }
            Ok(())
        }
        fn is_screen_locked(&self) -> Result<bool, String> { Ok(false) }
    }

    fn fake_win(address: &str, class: &str, title: &str, pid: u32) -> crate::detector::WindowInfo {
        crate::detector::WindowInfo {
            address: address.to_string(),
            class: class.to_string(),
            initial_class: class.to_string(),
            title: title.to_string(),
            pid,
        }
    }

    #[test]
    fn app1_1_microsoft_teams_does_not_close_edge() {
        let edge = fake_win("0xedge", "msedge", "x - Microsoft Edge", 101);
        let teams = fake_win("0xteams", "ms-teams", "Microsoft Teams", 102);
        let sys = App1FakeWindowSystem::new(vec![edge.clone(), teams.clone()]);
        sys.run_block(&AppTarget {
            name: "Microsoft Teams".into(),
            exec: "ms-teams.exe".into(),
        });
        assert!(!sys.closed_addrs().contains(&"0xedge".to_string()), "Edge nao pode fechar: {:?}", sys.closed_addrs());
        assert!(!sys.killed_pids().contains(&101));
        assert!(sys.closed_addrs().contains(&"0xteams".to_string()));

        // Mesmo sem exec ou com exec igual ao nome composto, nunca reduz para "microsoft" nem fecha Edge.
        for exec in ["Microsoft Teams", ""] {
            let sys2 = App1FakeWindowSystem::new(vec![edge.clone(), teams.clone()]);
            sys2.run_block(&AppTarget {
                name: "Microsoft Teams".into(),
                exec: exec.into(),
            });
            assert!(!sys2.closed_addrs().contains(&"0xedge".to_string()), "exec={exec:?}: {:?}", sys2.closed_addrs());
            assert!(!sys2.killed_pids().contains(&101));
        }
    }

    #[test]
    fn app1_2_discord_does_not_close_browser_tab_but_closes_discord() {
        let chrome = fake_win("0xchrome", "google-chrome", "Discord - Google Chrome", 201);
        let firefox = fake_win("0xff", "firefox", "Discord | Chat - Mozilla Firefox", 202);
        let edge = fake_win("0xedge", "msedge", "Discord", 203);
        let discord = fake_win("0xdisc", "discord", "Discord", 204);
        let sys = App1FakeWindowSystem::new(vec![chrome, firefox, edge, discord]);
        sys.run_block(&AppTarget {
            name: "Discord".into(),
            exec: "discord.exe".into(),
        });
        assert!(!sys.closed_addrs().contains(&"0xchrome".to_string()), "Chrome nao pode fechar: {:?}", sys.closed_addrs());
        assert!(!sys.closed_addrs().contains(&"0xff".to_string()), "Firefox nao pode fechar: {:?}", sys.closed_addrs());
        assert!(!sys.closed_addrs().contains(&"0xedge".to_string()), "Edge nao pode fechar: {:?}", sys.closed_addrs());
        assert!(sys.closed_addrs().contains(&"0xdisc".to_string()), "Discord deve fechar");
        assert!(sys.killed_pids().contains(&204));
    }

    #[test]
    fn app1_3_steam_launcher_does_not_close_chrome_or_explorer_but_closes_steam() {
        let chrome = fake_win("0xchrome", "google-chrome", "Steam Store - Chrome", 301);
        let explorer = fake_win("0xexp", "explorer", "Steam", 302);
        let steam = fake_win("0xsteam", "steam", "Steam", 303);
        let sys = App1FakeWindowSystem::new(vec![chrome, explorer, steam]);
        let app = AppTarget { name: "Steam".into(), exec: "steam".into() };
        assert!(app.is_launcher() && !app.is_launcher_hosted_game());
        sys.run_block(&app);
        assert!(!sys.closed_addrs().contains(&"0xchrome".to_string()), "Chrome nao pode fechar: {:?}", sys.closed_addrs());
        assert!(!sys.closed_addrs().contains(&"0xexp".to_string()), "Explorer nao pode fechar: {:?}", sys.closed_addrs());
        assert!(sys.closed_addrs().contains(&"0xsteam".to_string()), "Steam deve fechar");
    }

    #[test]
    fn app1_4_code_does_not_close_terminal_nvim() {
        let term = fake_win("0xterm", "alacritty", "code - nvim", 401);
        let wt = fake_win("0xwt", "windowsterminal", "code - nvim", 402);
        let vscode = fake_win("0xcode", "code", "main.rs - Visual Studio Code", 403);
        let sys = App1FakeWindowSystem::new(vec![term, wt, vscode]);
        sys.run_block(&AppTarget { name: "Code".into(), exec: "code".into() });
        assert!(!sys.closed_addrs().contains(&"0xterm".to_string()), "terminal nao pode fechar: {:?}", sys.closed_addrs());
        assert!(!sys.closed_addrs().contains(&"0xwt".to_string()), "Windows Terminal nao pode fechar: {:?}", sys.closed_addrs());
        assert!(sys.closed_addrs().contains(&"0xcode".to_string()), "VS Code deve fechar");
    }

    #[test]
    fn app1_5_common_single_word_name_does_not_close_word_document() {
        let word = fake_win("0xword", "winword", "Notas da aula - Word", 501);
        let writer = fake_win("0xlo", "libreoffice-writer", "Notas da aula", 502);
        let sys = App1FakeWindowSystem::new(vec![word, writer]);
        sys.run_block(&AppTarget { name: "Notas".into(), exec: "notas".into() });
        assert!(sys.closed_addrs().is_empty(), "nenhum documento deve fechar: {:?}", sys.closed_addrs());
        assert!(sys.killed_pids().is_empty());
    }

    #[test]
    fn app1_6_store_app_application_frame_host_closes_only_matching_window() {
        let calc_exact = fake_win("0xcalc1", "applicationframehost", "Calculadora", 600);
        let calc_dash = fake_win("0xcalc2", "ApplicationFrameHost.exe", "Científica - Calculadora", 600);
        let calc_endash = fake_win("0xcalc3", "applicationframehost", "Conversor \u{2013} Calculadora", 600);
        let other_uwp = fake_win("0xfotos", "applicationframehost", "Fotos", 600);
        let other_sub = fake_win("0xsub", "applicationframehost", "Calculadora Científica Avançada", 600);
        let sys = App1FakeWindowSystem::new(vec![calc_exact, calc_dash, calc_endash, other_uwp, other_sub]);
        sys.run_block(&AppTarget { name: "Calculadora".into(), exec: "calculadora".into() });
        let closed = sys.closed_addrs();
        assert!(closed.contains(&"0xcalc1".to_string()), "UWP exato deve fechar");
        assert!(closed.contains(&"0xcalc2".to_string()), "UWP sufixo - deve fechar");
        assert!(closed.contains(&"0xcalc3".to_string()), "UWP sufixo en-dash deve fechar");
        assert!(!closed.contains(&"0xfotos".to_string()), "outra UWP nao pode fechar");
        assert!(!closed.contains(&"0xsub".to_string()), "substring UWP nao pode fechar");
        assert!(!sys.killed_pids().contains(&600), "nunca matar ApplicationFrameHost");
        assert!(!sys.closed_pids().contains(&600), "nunca fechar ApplicationFrameHost por PID");
    }

    #[test]
    fn app1_7_empty_or_whitespace_name_exec_closes_nothing() {
        let w1 = fake_win("0x1", "", "", 701);
        let w2 = fake_win("0x2", "discord", "Discord", 702);
        let sys = App1FakeWindowSystem::new(vec![w1, w2]);
        sys.run_block(&AppTarget { name: "".into(), exec: "".into() });
        sys.run_block(&AppTarget { name: "   ".into(), exec: "   ".into() });
        assert!(sys.closed_addrs().is_empty());
        assert!(sys.closed_pids().is_empty());
        assert!(sys.killed_pids().is_empty());
    }

    #[test]
    fn app1_8_accents_and_case_insensitive_match() {
        let calc = fake_win("0x1", "calculadora", "CALCULADORA", 801);
        let uwp_calc = fake_win("0x2", "applicationframehost", "CALCULADORA", 802);
        let uwp_music = fake_win("0x3", "applicationframehost", "MÚSICA", 803);
        let app_music = fake_win("0x4", "MÚSICA", "Tocando", 804);

        let sys1 = App1FakeWindowSystem::new(vec![calc, uwp_calc]);
        sys1.run_block(&AppTarget { name: "Calculadora".into(), exec: "CALCULADORA".into() });
        assert!(sys1.closed_addrs().contains(&"0x1".to_string()));
        assert!(sys1.closed_addrs().contains(&"0x2".to_string()));
        assert!(!sys1.killed_pids().contains(&802));

        let sys2 = App1FakeWindowSystem::new(vec![uwp_music, app_music]);
        sys2.run_block(&AppTarget { name: "Música".into(), exec: "música".into() });
        assert!(sys2.closed_addrs().contains(&"0x3".to_string()));
        assert!(sys2.closed_addrs().contains(&"0x4".to_string()));
        assert!(!sys2.killed_pids().contains(&803));
    }

    #[test]
    fn app1_9_multiple_windows_and_child_process_all_close() {
        let main_w = fake_win("0x1", "discord", "Discord", 900);
        let popout_w = fake_win("0x2", "discord", "Popout", 900);
        let child_w = fake_win("0x3", "discord", "Voice", 901);
        let sys = App1FakeWindowSystem::new(vec![main_w, popout_w, child_w]);
        sys.run_block(&AppTarget { name: "Discord".into(), exec: "discord.exe".into() });
        assert_eq!(sys.closed_addrs(), vec!["0x1", "0x2", "0x3"]);
        assert_eq!(*sys.killed_execs.lock(), vec!["discord.exe"]);
        assert_eq!(sys.killed_pids(), vec![900, 901]);
    }

    #[test]
    fn app1_10_chronos_window_and_block_page_never_close() {
        let chronos = fake_win("0xchronos", "chronos_app", "Chronos", 1001);
        let block_edge = fake_win("0xblk1", "msedge", "Site Bloqueado - Chronos - Microsoft Edge", 1002);
        let block_afh = fake_win("0xblk2", "applicationframehost", "Bloqueado - Chronos", 1003);
        let block_safe = fake_win("0xblk3", "other", "Aba Segura - Chronos", 1004);
        let sys = App1FakeWindowSystem::new(vec![chronos, block_edge, block_afh, block_safe]);
        sys.run_block(&AppTarget { name: "Chronos".into(), exec: "chronos_app".into() });
        sys.run_block(&AppTarget { name: "Bloqueado - Chronos".into(), exec: "other".into() });
        assert!(sys.closed_addrs().is_empty());
        assert!(sys.killed_pids().is_empty());
    }

    #[test]
    fn app1_11_webapp_blocked_closes_only_its_window() {
        let pwa = fake_win("0xpwa", "chrome-discord.com__channels_@me-Default", "Discord", 1101);
        let chrome = fake_win("0xchr", "google-chrome", "Discord - Google Chrome", 1102);
        let yt_pwa = fake_win("0xyt", "chrome-youtube.com__-Default", "YouTube", 1103);
        let sys = App1FakeWindowSystem::new(vec![pwa, chrome, yt_pwa]);
        sys.run_block(&AppTarget {
            name: "Discord".into(),
            exec: "webapp://discord.com/channels/@me".into(),
        });
        assert_eq!(sys.closed_addrs(), vec!["0xpwa"]);
        assert!(sys.killed_pids().is_empty());
    }

    #[test]
    fn app1_12_empty_title_decides_only_by_process() {
        let disc_empty = fake_win("0xdisc", "discord", "", 1201);
        let note_empty = fake_win("0xnote", "notepad", "   ", 1202);
        let afh_empty = fake_win("0xafh", "applicationframehost", "", 1203);
        let sys = App1FakeWindowSystem::new(vec![disc_empty, note_empty, afh_empty]);
        sys.run_block(&AppTarget { name: "Discord".into(), exec: "discord.exe".into() });
        assert_eq!(sys.closed_addrs(), vec!["0xdisc"]);
        assert_eq!(sys.killed_pids(), vec![1201]);
    }

    #[test]
    fn app1_r2_1_gimp_matches_gimp_versioned_class() {
        let gimp = fake_win("0xgimp", "gimp-2.10", "GNU Image Manipulation Program", 2101);
        let sys = App1FakeWindowSystem::new(vec![gimp.clone()]);
        sys.run_block(&AppTarget { name: "GIMP".into(), exec: "gimp".into() });
        assert_eq!(sys.closed_addrs(), vec!["0xgimp"]);
        assert_eq!(sys.killed_pids(), vec![2101]);

        // Tambem vale quando apenas exec ou apenas nome bate com prefixo + separador (-, _, ., espaço).
        for (cls, name, exec) in [
            ("gimp-2.10", "Editor de Imagens", "gimp"),
            ("gimp_2.10", "GIMP", ""),
            ("gimp.2.10", "GIMP", ""),
        ] {
            let sys_sep = App1FakeWindowSystem::new(vec![fake_win("0xg", cls, "img", 2102)]);
            sys_sep.run_block(&AppTarget { name: name.into(), exec: exec.into() });
            assert_eq!(sys_sep.closed_addrs(), vec!["0xg"], "cls={cls}, name={name}, exec={exec}");
        }
    }

    #[test]
    fn app1_r2_2_libreoffice_matches_writer_class_with_soffice_process() {
        let writer = fake_win("0xlo", "libreoffice-writer", "Documento - LibreOffice Writer", 2201);
        let sys = App1FakeWindowSystem::new(vec![writer]);
        sys.run_block(&AppTarget { name: "LibreOffice".into(), exec: "soffice.bin".into() });
        assert_eq!(sys.closed_addrs(), vec!["0xlo"]);
        assert_eq!(sys.killed_pids(), vec![2201]);
    }

    #[test]
    fn app1_r2_3_minecraft_matches_versioned_space_class_with_java_process() {
        let mc = fake_win("0xmc", "Minecraft 1.20.4", "Minecraft 1.20.4", 2301);
        let sys = App1FakeWindowSystem::new(vec![mc]);
        sys.run_block(&AppTarget { name: "Minecraft".into(), exec: "java".into() });
        assert_eq!(sys.closed_addrs(), vec!["0xmc"]);
        assert_eq!(sys.killed_pids(), vec![2301]);
    }

    #[test]
    fn app1_r2_4_microsoft_teams_never_cuts_to_microsoft_for_edge_or_photos() {
        let edge = fake_win("0xedge", "msedge", "Microsoft Teams - Microsoft Edge", 2401);
        let photos = fake_win("0xphotos", "microsoft.photos", "Fotos", 2402);
        for exec in ["ms-teams.exe", "Microsoft Teams", ""] {
            let sys = App1FakeWindowSystem::new(vec![edge.clone(), photos.clone()]);
            sys.run_block(&AppTarget { name: "Microsoft Teams".into(), exec: exec.into() });
            assert!(sys.closed_addrs().is_empty(), "exec={exec:?}: {:?}", sys.closed_addrs());
            assert!(sys.killed_pids().is_empty());
        }
    }

    #[test]
    fn app1_r2_5_code_does_not_match_codeblocks_without_separator() {
        let cb = fake_win("0xcb", "codeblocks", "main.cpp - Code::Blocks", 2501);
        let sys = App1FakeWindowSystem::new(vec![cb]);
        sys.run_block(&AppTarget { name: "Code".into(), exec: "code".into() });
        assert!(sys.closed_addrs().is_empty());
        assert!(sys.killed_pids().is_empty());
    }

    #[test]
    fn app1_r2_6_steam_does_not_match_steam_app_or_steam_proton() {
        let game = fake_win("0xgame", "steam_app_440", "Team Fortress 2", 2601);
        let proton = fake_win("0xproton", "steam_proton", "Proton Game", 2602);
        let launcher = fake_win("0xsteam", "steam", "Steam", 2603);
        let sys = App1FakeWindowSystem::new(vec![game, proton, launcher]);
        sys.run_block(&AppTarget { name: "Steam".into(), exec: "steam".into() });
        assert_eq!(sys.closed_addrs(), vec!["0xsteam"]);
        assert!(sys.killed_pids().is_empty());
    }

    #[test]
    fn app1_r2_7_two_letter_target_does_not_match_with_separator() {
        let go_app = fake_win("0xgoapp", "go-app", "Go App", 2701);
        let sys = App1FakeWindowSystem::new(vec![go_app]);
        sys.run_block(&AppTarget { name: "go".into(), exec: "go".into() });
        assert!(sys.closed_addrs().is_empty());
        assert!(sys.killed_pids().is_empty());
    }

    #[test]
    fn app1_r2_8_empty_target_closes_nothing() {
        let w = fake_win("0x1", "gimp-2.10", "GIMP", 2801);
        let sys = App1FakeWindowSystem::new(vec![w]);
        sys.run_block(&AppTarget { name: "".into(), exec: "".into() });
        sys.run_block(&AppTarget { name: "   ".into(), exec: "   ".into() });
        assert!(sys.closed_addrs().is_empty());
        assert!(sys.killed_pids().is_empty());
    }
}

#[cfg(test)]
#[path = "engine_tests_visible_count.rs"]
mod tests_visible_count;

#[cfg(test)]
#[path = "engine_tests_group_kw.rs"]
mod tests_group_kw;

#[cfg(test)]
mod db_lock_usage_tests {
    use super::*;
    use crate::attempts::lock_probe::{assert_busy_timeout_restored, max_conn_wait_while};
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    const HOLD_MAX: Duration = Duration::from_millis(300);
    const NOON: i64 = 86_400 * 20_000 + 43_200;

    struct TempDb(std::path::PathBuf);
    impl Drop for TempDb {
        fn drop(&mut self) {
            FORCE_USAGE_WRITE_FAIL_ONCE.store(false, Ordering::SeqCst);
            PENDING_USAGE.lock().clear();
            crate::trusted_time::set_runtime_offset(0);
            let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
        }
    }

    fn temp_db(tag: &str) -> TempDb {
        let dir = std::env::temp_dir().join(format!("chronos_db_lock_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("chronos.db");
        PENDING_USAGE.lock().clear();
        db::init_db(file.to_str().unwrap()).unwrap();
        db::set_config("device_id", "DEV-LOCK").unwrap();
        let _ = crate::locked_tz::locked_tz();
        TempDb(file)
    }

    fn add_rule(id: &str, pattern: &str) {
        save_rule(id, id, 7200, "SELF_CONTROL", "APP", pattern, None, None).unwrap();
        LAST_NONCOUNTED.lock().remove(id);
    }

    fn lock_writes(d: &TempDb) -> rusqlite::Connection {
        let ext = rusqlite::Connection::open(&d.0).unwrap();
        ext.execute_batch("BEGIN IMMEDIATE; INSERT OR REPLACE INTO app_config (key, value, updated_at_utc) VALUES ('ext_lock', '1', 1);")
            .unwrap();
        ext
    }

    fn tick(id: &str, now: i64) -> i64 {
        update_usage_for_tick(&db::get_conn().lock(), id, now, true).unwrap()
    }

    /// Sem o arquivo de reserva a falha simulada não é repetida na hora: só a próxima gravação falha.
    fn fail_next_write(d: &TempDb) {
        let _ = std::fs::remove_file(reserve_file_path_for(&d.0));
        FORCE_USAGE_WRITE_FAIL_ONCE.store(true, Ordering::SeqCst);
    }

    /// (soma das linhas, segundos distintos cobertos): iguais = nada contado em dobro.
    fn persisted(id: &str) -> (i64, i64) {
        let conn = db::get_conn().lock();
        let mut st = conn
            .prepare("SELECT started_at_utc, ended_at_utc FROM usage_intervals WHERE entity_id = ?1")
            .unwrap();
        let rows: Vec<(i64, i64)> = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().flatten().collect();
        let secs: std::collections::BTreeSet<i64> = rows.iter().flat_map(|&(s, e)| s..e).collect();
        (rows.iter().map(|(s, e)| e - s).sum(), secs.len() as i64)
    }

    #[test]
    fn tick_with_locked_db_is_short_and_keeps_every_second_once() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let d = temp_db("tick");
        add_rule("r_t", "com.lock.t");
        for i in 0..3 {
            assert_eq!(tick("r_t", NOON + i), i + 1);
        }
        let ext = lock_writes(&d);
        for i in 3..8 {
            let (hold, c) = max_conn_wait_while(|| tick("r_t", NOON + i));
            eprintln!("[hold] tick={hold:?}");
            assert_eq!(c, i + 1, "a cota segue contando com o banco ocupado");
            assert!(hold < HOLD_MAX, "tick segurou o banco por {hold:?}");
        }
        assert_busy_timeout_restored();
        assert_eq!(persisted("r_t"), (3, 3));
        ext.execute_batch("ROLLBACK;").unwrap();
        assert_eq!(tick("r_t", NOON + 8), 9);
        assert_eq!(persisted("r_t"), (9, 9));
        assert!(PENDING_USAGE.lock().is_empty());
        assert_busy_timeout_restored();
    }

    /// Ticks atrasados (2–3 s) são emendados com o banco livre; com ele ocupado também têm de ser.
    #[test]
    fn late_ticks_while_locked_are_bridged_like_free_ticks() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let d = temp_db("late");
        add_rule("r_late", "com.lock.late");
        assert_eq!(tick("r_late", NOON), 1);
        let ext = lock_writes(&d);
        for t in [2, 4, 7, 9] {
            assert_eq!(tick("r_late", NOON + t), t + 1);
        }
        ext.execute_batch("ROLLBACK;").unwrap();
        assert_eq!(tick("r_late", NOON + 10), 11);
        assert_eq!(persisted("r_late"), (11, 11));
    }

    #[test]
    fn uncounted_second_while_locked_is_not_charged() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let d = temp_db("nc");
        add_rule("r_nc", "com.lock.nc");
        assert_eq!(tick("r_nc", NOON), 1);
        let ext = lock_writes(&d);
        assert_eq!(tick("r_nc", NOON + 1), 2);
        assert_eq!(update_usage_for_tick(&db::get_conn().lock(), "r_nc", NOON + 2, false), Some(2));
        assert_eq!(tick("r_nc", NOON + 4), 3, "só o segundo do tick; a pausa não é cobrada");
        ext.execute_batch("ROLLBACK;").unwrap();
        assert_eq!(tick("r_nc", NOON + 5), 4);
        assert_eq!(persisted("r_nc"), (4, 4));
    }

    /// O banco pode liberar entre a fila (falhou) e a gravação do tick (passou): não pode contar em dobro.
    #[test]
    fn lock_released_between_flush_and_tick_write_does_not_double_count() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let d = temp_db("race");
        add_rule("r_race", "com.lock.race");
        assert_eq!(tick("r_race", NOON), 1);
        let ext = lock_writes(&d);
        assert_eq!(tick("r_race", NOON + 1), 2);
        ext.execute_batch("ROLLBACK;").unwrap();
        fail_next_write(&d); // só a fila falha
        assert_eq!(tick("r_race", NOON + 2), 3);
        assert_eq!(tick("r_race", NOON + 3), 4);
        assert_eq!(persisted("r_race"), (4, 4));
    }

    #[test]
    fn interval_recording_with_locked_db_is_short_and_exact() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let d = temp_db("interval");
        add_rule("r_i", "com.lock.i");
        assert!(record_usage_interval("com.lock.i", NOON, NOON + 5));
        let ext = lock_writes(&d);
        for i in 0..3 {
            let (s, e) = (NOON + 5 + i, NOON + 6 + i);
            let (hold, _) = max_conn_wait_while(|| record_usage_interval("com.lock.i", s, e));
            eprintln!("[hold] record_usage_interval={hold:?}");
            assert!(hold < HOLD_MAX, "record_usage_interval segurou o banco por {hold:?}");
        }
        ext.execute_batch("ROLLBACK;").unwrap();
        // Mesmo trecho repetido no instante em que o banco libera (a fila falha, a gravação passa).
        fail_next_write(&d);
        let _ = record_usage_interval("com.lock.i", NOON + 6, NOON + 8);
        assert_eq!(evaluate_foreground("com.lock.i", NOON + 8).consumed_seconds, 8);
        assert!(record_usage_interval("com.lock.i", NOON + 8, NOON + 9));
        assert_eq!(persisted("r_i"), (9, 9));
        assert_busy_timeout_restored();
    }

    #[test]
    fn many_rules_ticking_while_locked_share_one_short_wait() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let d = temp_db("many");
        let ids: Vec<String> = (0..10).map(|i| format!("r_m{i}")).collect();
        for id in &ids {
            add_rule(id, &format!("com.lock.{id}"));
        }
        let ext = lock_writes(&d);
        for s in 0..2 {
            let t0 = Instant::now();
            for id in &ids {
                assert_eq!(tick(id, NOON + s), s + 1);
                assert!(t0.elapsed() < HOLD_MAX, "{id} no tick {s}: {:?}", t0.elapsed());
            }
            assert!(t0.elapsed() < HOLD_MAX, "10 regras levaram {:?} no tick {s}", t0.elapsed());
        }
        ext.execute_batch("ROLLBACK;").unwrap();
        for id in &ids {
            assert_eq!(tick(id, NOON + 2), 3);
            assert_eq!(persisted(id), (3, 3));
        }
    }

    #[test]
    fn pending_usage_survives_a_database_swap() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let a = temp_db("swap_a");
        add_rule("r_s", "com.lock.s");
        let _ext = lock_writes(&a);
        assert_eq!(tick("r_s", NOON), 1);
        assert_eq!(tick("r_s", NOON + 1), 2);
        let b_file = a.0.with_file_name("b.db");
        db::init_db(b_file.to_str().unwrap()).unwrap();
        db::set_config("device_id", "DEV-LOCK").unwrap();
        add_rule("r_s", "com.lock.s");
        assert_eq!(tick("r_s", NOON + 2), 3);
        assert_eq!(persisted("r_s"), (3, 3));
        assert_busy_timeout_restored();
    }

    #[test]
    fn entity_keeps_counting_state_while_usage_waits_in_memory() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let d = temp_db("counting");
        add_rule("r_c", "com.lock.c");
        let _ext = lock_writes(&d);
        assert!(!is_entity_counting("r_c"));
        assert_eq!(tick("r_c", crate::trusted_time::now_secs()), 1);
        assert!(is_entity_counting("r_c"));
    }

    #[test]
    fn check_path_with_pending_month_reset_does_not_hold_the_locked_db() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let d = temp_db("month");
        add_rule("r_mo", "com.lock.mo");
        db::get_conn()
            .lock()
            .execute("UPDATE emergency_tokens SET remaining_tokens = 0, last_reset_month = 1", [])
            .unwrap();
        let ext = lock_writes(&d);
        let t0 = Instant::now();
        let st = get_all_site_rules_status();
        eprintln!("[hold] status com virada de mês={:?}", t0.elapsed());
        assert_eq!(st.len(), 1);
        assert!(t0.elapsed() < HOLD_MAX, "leitura das regras levou {:?}", t0.elapsed());
        assert_busy_timeout_restored();
        ext.execute_batch("ROLLBACK;").unwrap();
        assert_eq!(get_all_site_rules_status()[0].emergency_tokens_remaining, 2);
    }

    #[test]
    fn emergency_token_with_locked_db_fails_clearly_without_spending_or_holding() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let d = temp_db("token");
        add_rule("r_tok", "com.lock.tok");
        let _ = get_all_site_rules_status(); // virada de mês já feita
        let ext = lock_writes(&d);
        let (hold, res) = max_conn_wait_while(|| use_emergency_token("r_tok"));
        eprintln!("[hold] use_emergency_token={hold:?} msg={}", res.message);
        assert!(!res.success);
        assert_eq!(res.message, crate::attempts::DB_BUSY_MESSAGE);
        assert!(hold < HOLD_MAX, "ficha segurou o banco por {hold:?}");
        assert_busy_timeout_restored();
        assert_eq!(get_all_site_rules_status()[0].emergency_tokens_remaining, 2);

        // Trava curta: a ficha espera (sem segurar a conexão) e é gasta uma vez só.
        std::thread::scope(|s| {
            let h = s.spawn(|| use_emergency_token("r_tok"));
            std::thread::sleep(Duration::from_millis(700));
            ext.execute_batch("ROLLBACK;").unwrap();
            let r = h.join().unwrap();
            assert!(r.success, "{}", r.message);
        });
        assert_eq!(get_all_site_rules_status()[0].emergency_tokens_remaining, 1);
        assert_busy_timeout_restored();
    }
}

#[cfg(test)]
mod several_rules_same_site_tests {
    use super::*;

    fn site(id: &str, remaining: i64, blocked: bool, breath: i64) -> SiteStatusItem {
        SiteStatusItem {
            entity_id: id.into(),
            display_name: id.into(),
            target_type: "SITE".into(),
            pattern: "dup.example".into(),
            daily_quota_seconds: 1800,
            consumed_seconds: 1800 - remaining,
            remaining_seconds: remaining,
            is_blocked: blocked,
            emergency_tokens_remaining: 0,
            is_weekend: false,
            weekend_quota_seconds: None,
            breath_seconds: breath,
            is_active_day: true,
            is_whitelisted: false,
        }
    }

    fn pick(rules: &[SiteStatusItem]) -> Option<&str> {
        find_matching_rule("https://dup.example/x", "", rules).map(|r| r.entity_id.as_str())
    }

    #[test]
    fn strictest_matching_rule_wins_in_any_order() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::init_db(":memory:").unwrap();
        let blocked = || site("blocked", 0, true, 0);
        let breath = || site("breath", 1500, false, 10);
        let short = || site("short", 60, false, 0);
        let long = || site("long", 1700, false, 0);
        assert_eq!(pick(&[long(), blocked()]), Some("blocked"));
        assert_eq!(pick(&[breath(), short(), blocked()]), Some("blocked"));
        assert_eq!(pick(&[short(), breath(), long()]), Some("breath"));
        assert_eq!(pick(&[long(), short()]), Some("short"));
        assert_eq!(pick(&[short(), long()]), Some("short"));
        // Empate: a primeira da lista.
        let tie = SiteStatusItem { entity_id: "tie".into(), ..short() };
        assert_eq!(pick(&[tie, short()]), Some("tie"));
        // Respiro já feito não pede mais: volta a valer o menor tempo.
        crate::attempts::grant_breath_grace("breath").unwrap();
        assert_eq!(pick(&[breath(), short()]), Some("short"));
        // Fora do dia ativo ou liberada pela lista branca não conta, mesmo "bloqueada".
        let off = SiteStatusItem { is_active_day: false, ..blocked() };
        let white = SiteStatusItem { is_whitelisted: true, ..blocked() };
        assert_eq!(pick(&[off, white, long()]), Some("long"));
        // Regra parada (0 s e não bloqueada) só vale sozinha, mesmo que peça respiro (igual ao Dart).
        for breath_secs in [0, 10] {
            let idle = || site("idle", 0, false, breath_secs);
            assert_eq!(pick(&[idle(), long()]), Some("long"));
            assert_eq!(pick(&[long(), idle()]), Some("long"));
            assert_eq!(pick(&[idle()]), Some("idle"));
        }
        assert_eq!(pick(&[]), None);
    }

    /// Android/Windows decidem por aqui: mesma ordem (bloqueada, respiro pendente, menor tempo).
    #[test]
    fn foreground_decision_asks_breath_even_when_another_rule_has_less_time() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::init_db(":memory:").unwrap();
        save_rule("a_short", "Curta", 600, "SELF_CONTROL", "APP", "com.dup.app", None, None).unwrap();
        // Salvar o repetido é recusado; ele chega por sincronização, regra do responsável ou dado antigo.
        save_rule("b_breath", "Respiro", 3600, "SELF_CONTROL", "APP", "com.other.app", None, None).unwrap();
        db::get_conn()
            .lock()
            .execute("UPDATE rules SET pattern = 'com.dup.app' WHERE entity_id = 'b_breath'", [])
            .unwrap();
        set_rule_breath_seconds("b_breath", 10).unwrap();
        let now = crate::trusted_time::now_secs();
        let d = evaluate_foreground("com.dup.app", now);
        assert_eq!((d.matched_entity_id.as_deref(), d.requires_breath), (Some("b_breath"), true));
        crate::attempts::grant_breath_grace("b_breath").unwrap();
        let d = evaluate_foreground("com.dup.app", now);
        assert_eq!((d.matched_entity_id.as_deref(), d.requires_breath), (Some("a_short"), false));
    }
}
