use std::collections::HashMap;
#[cfg(target_os = "linux")]
use std::process::Command;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
#[cfg(not(target_os = "android"))]
use sysinfo::{ProcessesToUpdate, System};

#[derive(Debug, Clone)]
struct CachedProfileHistory {
    browser_family: Option<&'static str>,
    profile_names: Vec<String>,
    mtime: SystemTime,
    entries: Vec<(String, String)>,
}

static LAST_YOUTUBE_SEEN_UTC: AtomicI64 = AtomicI64::new(0);
static WINDOW_INFO_CACHE: parking_lot::Mutex<Option<(i64, Vec<WindowInfo>)>> = parking_lot::Mutex::new(None);
/// VISIBLE-COUNT: janelas na tela (mesma leitura/cache de [`ActivityDetector::get_all_windows_info`]).
static VISIBLE_WINDOW_INFO_CACHE: parking_lot::Mutex<Vec<WindowInfo>> = parking_lot::Mutex::new(Vec::new());
/// VISIBLE-COUNT: contexto das janelas de navegador visíveis sem foco (cache de 750 ms: o tick
/// chama uma vez por regra ativa).
/// VISIBLE-COUNT: título da janela → (instante, URL, título da aba).
static VISIBLE_TITLE_CTX_CACHE: std::sync::LazyLock<
    parking_lot::Mutex<std::collections::HashMap<String, (i64, String, String)>>,
> = std::sync::LazyLock::new(|| parking_lot::Mutex::new(std::collections::HashMap::new()));
static VISIBLE_BROWSER_CTX_CACHE: parking_lot::Mutex<Option<(i64, String, Vec<crate::engine::VisibleBrowserCtx>)>> =
    parking_lot::Mutex::new(None);
static BROWSER_HISTORY_CACHE: parking_lot::Mutex<Option<(i64, Vec<CachedProfileHistory>)>> = parking_lot::Mutex::new(None);
static PLAYERCTL_CACHE: parking_lot::Mutex<Option<(i64, Vec<Vec<String>>)>> = parking_lot::Mutex::new(None);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebAppIdentity {
    /// Host extracted from URL or Chromium-style PWA WMClass (lowercased, without leading `www.`).
    pub host: Option<String>,
    /// Explicit StartupWMClass, `--class`, or `--app-id` (`crx_<id>`), lowercased.
    pub wm_class: Option<String>,
}

const PWA_WM_PREFIXES: &[&str] = &[
    "chrome-",
    "chromium-",
    "brave-",
    "msedge-",
    "vivaldi-",
    "opera-",
    "helium-",
];

const BROWSER_APP_EXECS: &[&str] = &[
    "chromium",
    "chromium-browser",
    "google-chrome",
    "google-chrome-stable",
    "google-chrome-beta",
    "google-chrome-unstable",
    "brave",
    "brave-browser",
    "microsoft-edge",
    "microsoft-edge-stable",
    "opera",
    "vivaldi",
    "vivaldi-stable",
    "helium",
    "com.google.chrome",
    "org.chromium.chromium",
    "com.brave.browser",
    "com.microsoft.edge",
];

fn normalize_host(raw: &str) -> Option<String> {
    let h = raw
        .trim()
        .to_lowercase()
        .trim_start_matches("www.")
        .trim_end_matches('.')
        .to_string();
    if h.is_empty()
        || !h.contains('.')
        || h.contains([' ', '/', '\\', '?', '#'])
        || h.starts_with('.')
    {
        return None;
    }
    Some(h)
}

pub fn extract_url_host(url: &str) -> Option<String> {
    let trimmed = url.trim();
    let lower = trimmed.to_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .or_else(|| lower.strip_prefix("webapp://"))?;
    let host_port = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host_port.split(':').next().unwrap_or("");
    normalize_host(host)
}

/// Extracts the host from a Chromium-style PWA `StartupWMClass` such as
/// `chrome-discord.com__channels_@me-Default` or `brave-web.whatsapp.com__-Default`.
pub fn extract_host_from_pwa_wm_class(wm_class: &str) -> Option<String> {
    let lower = wm_class.trim().to_lowercase();
    for prefix in PWA_WM_PREFIXES {
        if let Some(rest) = lower.strip_prefix(prefix) {
            if let Some((host_part, _)) = rest.split_once("__") {
                return normalize_host(host_part);
            }
            if let Some(host_part) = rest
                .strip_suffix("-default")
                .or_else(|| rest.rsplit_once("-profile_").map(|(h, _)| h))
            {
                return normalize_host(host_part);
            }
        }
    }
    None
}

pub fn is_pwa_wm_class(wm_class: &str) -> bool {
    let lower = wm_class.trim().to_lowercase();
    (lower.starts_with("crx_") && lower.len() > 4)
        || (lower.starts_with("ffpwa-") && lower.len() > 6)
        || extract_host_from_pwa_wm_class(&lower).is_some()
}

pub fn split_exec_tokens(cmd: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut chars = cmd.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == '\\' && q == '"' {
                    if let Some(next) = chars.next() {
                        cur.push(next);
                    }
                } else if c == q {
                    quote = None;
                } else {
                    cur.push(c);
                }
            }
            None => {
                if c == '"' || c == '\'' {
                    quote = Some(c);
                } else if c.is_whitespace() {
                    if !cur.is_empty() {
                        out.push(std::mem::take(&mut cur));
                    }
                } else {
                    cur.push(c);
                }
            }
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn format_webapp_url_target(url: &str, wm_class: Option<&str>) -> String {
    let trimmed = url.trim();
    let lower = trimmed.to_lowercase();
    let rest = if let Some(_r) = lower.strip_prefix("https://") {
        &trimmed["https://".len()..]
    } else if let Some(_r) = lower.strip_prefix("http://") {
        &trimmed["http://".len()..]
    } else {
        trimmed
    };
    let clean_rest = if let Some((h, path)) = rest.split_once('/') {
        if path.is_empty() {
            h.to_string()
        } else {
            rest.to_string()
        }
    } else {
        rest.to_string()
    };
    let base = format!("webapp://{clean_rest}");
    if let Some(cls) = wm_class.map(str::trim).filter(|c| !c.is_empty()) {
        let host = extract_url_host(url);
        let cls_host = extract_host_from_pwa_wm_class(cls);
        let redundant = host.is_some() && host == cls_host;
        if !redundant {
            return format!("{base}#wmclass={cls}");
        }
    }
    base
}

fn is_generic_browser_wm_class(cls_lower: &str) -> bool {
    matches!(
        cls_lower,
        "chromium"
            | "chromium-browser"
            | "google-chrome"
            | "brave-browser"
            | "brave"
            | "microsoft-edge"
            | "vivaldi-stable"
            | "opera"
            | "firefox"
            | "zen"
            | "waterfox"
            | "librewolf"
    )
}

/// Resolves a web app `Exec=` command line (Omarchy `omarchy-launch-webapp`, browser `--app=`,
/// `--app-id=`, `firefoxpwa`) into a canonical `webapp://...` or `webapp:...` target.
pub fn extract_webapp_from_exec_cmd(cmd: &str) -> Option<String> {
    let tokens = split_exec_tokens(cmd);
    if tokens.is_empty() {
        return None;
    }

    // Skip env / launcher wrappers to find the underlying command + args.
    let mut i = 0;
    while i < tokens.len() {
        let tok = &tokens[i];
        let base = std::path::Path::new(tok)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(tok)
            .to_lowercase();
        if base == "env" || base == "chronos-launcher-env" || base == "uwsm-app" || tok == "--" {
            i += 1;
            continue;
        }
        if tok.contains('=') && !tok.starts_with('-') {
            i += 1;
            continue;
        }
        break;
    }
    let rest = &tokens[i..];
    if rest.is_empty() {
        return None;
    }

    let first_base = std::path::Path::new(&rest[0])
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&rest[0])
        .to_lowercase();

    let mut class_opt: Option<&str> = None;
    let mut app_url: Option<&str> = None;
    let mut app_id: Option<&str> = None;

    let mut idx = 1;
    while idx < rest.len() {
        let arg = &rest[idx];
        let lower = arg.to_lowercase();
        if let Some(u) = lower.strip_prefix("--app=") {
            if !u.is_empty() {
                app_url = Some(&arg["--app=".len()..]);
            }
        } else if lower == "--app" {
            if let Some(next) = rest.get(idx + 1) {
                app_url = Some(next.as_str());
                idx += 1;
            }
        } else if let Some(id) = lower.strip_prefix("--app-id=") {
            if !id.is_empty() {
                app_id = Some(&arg["--app-id=".len()..]);
            }
        } else if lower == "--app-id" {
            if let Some(next) = rest.get(idx + 1) {
                app_id = Some(next.as_str());
                idx += 1;
            }
        } else if let Some(cls) = lower.strip_prefix("--class=") {
            if !cls.is_empty() {
                class_opt = Some(&arg["--class=".len()..]);
            }
        } else if lower == "--class" {
            if let Some(next) = rest.get(idx + 1) {
                class_opt = Some(next.as_str());
                idx += 1;
            }
        }
        idx += 1;
    }

    if first_base == "omarchy-launch-webapp" {
        let url = rest
            .iter()
            .skip(1)
            .find(|a| {
                let l = a.to_lowercase();
                l.starts_with("https://") || l.starts_with("http://")
            })
            .map(String::as_str);
        return Some(match url {
            Some(u) => format_webapp_url_target(u, class_opt),
            None => "omarchy-launch-webapp".to_string(),
        });
    }

    if first_base == "firefoxpwa" {
        if rest.len() >= 4 && rest[1].eq_ignore_ascii_case("site") && rest[2].eq_ignore_ascii_case("launch") {
            let id = rest[3].trim();
            if !id.is_empty() && !id.starts_with('%') {
                return Some(format!("webapp:wmclass=FFPWA-{id}"));
            }
        }
    }

    let is_browser_cmd = BROWSER_APP_EXECS.contains(&first_base.as_str())
        || (first_base == "flatpak"
            && rest.get(1).is_some_and(|s| s == "run")
            && rest
                .get(2)
                .is_some_and(|id| BROWSER_APP_EXECS.contains(&id.to_lowercase().as_str())));

    if is_browser_cmd || app_url.is_some() || app_id.is_some() {
        if let Some(u) = app_url {
            if u.to_lowercase().starts_with("http://") || u.to_lowercase().starts_with("https://") {
                return Some(format_webapp_url_target(u, class_opt));
            }
        }
        if let Some(id) = app_id {
            if let Some(cls) = class_opt.filter(|c| !is_generic_browser_wm_class(&c.to_lowercase())) {
                return Some(format!("webapp:wmclass={cls}"));
            }
            return Some(format!("webapp:wmclass=crx_{id}"));
        }
    }

    None
}

/// Combines an already-normalized `.desktop` `Exec=` with an optional `StartupWMClass=`.
pub fn resolve_desktop_webapp_exec(exec: String, startup_wm_class: Option<&str>) -> String {
    let wm_raw = startup_wm_class.map(str::trim).filter(|s| !s.is_empty());
    let Some(wm) = wm_raw else {
        return exec;
    };
    let wm_lower = wm.to_lowercase();
    if is_generic_browser_wm_class(&wm_lower) {
        return exec;
    }

    if let Some(rest) = exec.strip_prefix("webapp://") {
        if exec.contains("#wmclass=") {
            return exec;
        }
        let url_host = extract_url_host(&format!("webapp://{rest}"));
        let wm_host = extract_host_from_pwa_wm_class(&wm_lower);
        if url_host.is_some() && url_host == wm_host {
            return exec;
        }
        return format!("{exec}#wmclass={wm}");
    }
    if exec.starts_with("webapp:") {
        return exec;
    }

    if let Some(wm_host) = extract_host_from_pwa_wm_class(&wm_lower) {
        return format!("webapp://{wm_host}");
    }
    if is_pwa_wm_class(&wm_lower) {
        return format!("webapp:wmclass={wm}");
    }

    let exec_lower = exec.to_lowercase();
    if exec_lower == "omarchy-launch-webapp" || exec_lower.starts_with("omarchy-webapp-handler-") {
        return format!("webapp:wmclass={wm}");
    }

    exec
}

/// Parses a target string (normalized `webapp://...`, legacy `omarchy-launch-webapp ...`,
/// `chromium --app=...`, URL, or PWA `StartupWMClass`) into a [`WebAppIdentity`].
pub fn parse_webapp_identity(raw: &str) -> Option<WebAppIdentity> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_lowercase();

    if let Some(rest) = lower.strip_prefix("webapp://") {
        let (url_part, wm_part) = match rest.split_once("#wmclass=") {
            Some((u, w)) => (u, Some(w.trim().to_string()).filter(|s| !s.is_empty())),
            None => (rest, None),
        };
        let host = extract_url_host(&format!("webapp://{url_part}"))
            .or_else(|| wm_part.as_deref().and_then(extract_host_from_pwa_wm_class));
        return Some(WebAppIdentity {
            host,
            wm_class: wm_part,
        });
    }

    if let Some(rest) = lower.strip_prefix("webapp:") {
        let wm = rest.strip_prefix("wmclass=").unwrap_or(rest).trim();
        let wm_class = (!wm.is_empty()).then(|| wm.to_string());
        let host = wm_class.as_deref().and_then(extract_host_from_pwa_wm_class);
        return Some(WebAppIdentity { host, wm_class });
    }

    if lower.starts_with("https://") || lower.starts_with("http://") {
        return Some(WebAppIdentity {
            host: extract_url_host(&lower),
            wm_class: None,
        });
    }

    if !lower.contains(' ') && is_pwa_wm_class(&lower) {
        return Some(WebAppIdentity {
            host: extract_host_from_pwa_wm_class(&lower),
            wm_class: Some(lower),
        });
    }

    if lower == "omarchy-launch-webapp"
        || lower.starts_with("omarchy-webapp-handler-")
        || lower.contains("omarchy-launch-webapp")
        || lower.contains("--app=")
        || lower.contains("--app ")
        || lower.contains("--app-id=")
        || lower.contains("--app-id ")
    {
        if let Some(normalized) = extract_webapp_from_exec_cmd(trimmed) {
            if normalized != trimmed {
                return parse_webapp_identity(&normalized);
            }
        }
        if lower == "omarchy-launch-webapp" || lower.starts_with("omarchy-webapp-handler-") {
            return Some(WebAppIdentity {
                host: None,
                wm_class: None,
            });
        }
    }

    None
}

fn punycode_encode_label(label: &str) -> Option<String> {
    const BASE: u32 = 36;
    const TMIN: u32 = 1;
    const TMAX: u32 = 26;
    const SKEW: u32 = 38;
    const DAMP: u32 = 700;
    const INITIAL_BIAS: u32 = 72;
    const INITIAL_N: u32 = 128;

    fn adapt(mut delta: u32, num_points: u32, first_time: bool) -> u32 {
        delta = if first_time { delta / DAMP } else { delta >> 1 };
        delta += delta / num_points;
        let mut k = 0;
        while delta > ((BASE - TMIN) * TMAX) / 2 {
            delta /= BASE - TMIN;
            k += BASE;
        }
        k + (((BASE - TMIN + 1) * delta) / (delta + SKEW))
    }

    fn encode_digit(d: u32) -> char {
        if d < 26 {
            (b'a' + d as u8) as char
        } else {
            (b'0' + (d - 26) as u8) as char
        }
    }

    let chars: Vec<u32> = label.chars().map(|c| c as u32).collect();
    let mut out = String::from("xn--");
    let mut basic_len = 0u32;
    for &cp in &chars {
        if cp < INITIAL_N {
            out.push(char::from_u32(cp)?);
            basic_len += 1;
        }
    }
    let mut h = basic_len;
    let b = basic_len;
    if b > 0 {
        out.push('-');
    }

    let mut n = INITIAL_N;
    let mut delta: u32 = 0;
    let mut bias = INITIAL_BIAS;
    let total = chars.len() as u32;

    while h < total {
        let m = chars.iter().copied().filter(|&cp| cp >= n).min()?;
        delta = delta.checked_add((m - n).checked_mul(h + 1)?)?;
        n = m;

        for &cp in &chars {
            if cp < n {
                delta = delta.checked_add(1)?;
            } else if cp == n {
                let mut q = delta;
                let mut k = BASE;
                loop {
                    let t = if k <= bias {
                        TMIN
                    } else if k >= bias + TMAX {
                        TMAX
                    } else {
                        k - bias
                    };
                    if q < t {
                        break;
                    }
                    let base_minus_t = BASE - t;
                    out.push(encode_digit(t + ((q - t) % base_minus_t)));
                    q = (q - t) / base_minus_t;
                    k += BASE;
                }
                out.push(encode_digit(q));
                bias = adapt(delta, h + 1, h == b);
                delta = 0;
                h += 1;
            }
        }
        delta = delta.checked_add(1)?;
        n = n.checked_add(1)?;
    }

    Some(out)
}

/// Normalizes a domain to lowercase ASCII, punycode-encoding any non-ASCII IDN labels.
pub fn domain_to_ascii(domain: &str) -> String {
    let lower = domain.trim().to_lowercase();
    if lower.is_ascii() {
        return lower;
    }
    lower
        .split('.')
        .map(|label| {
            if label.is_ascii() {
                label.to_string()
            } else {
                punycode_encode_label(label).unwrap_or_else(|| label.to_string())
            }
        })
        .collect::<Vec<_>>()
        .join(".")
}

fn normalize_domain_for_match(raw: &str) -> String {
    let ascii = domain_to_ascii(raw);
    let mut s = ascii.trim();
    while let Some(rest) = s.strip_prefix("www.") {
        s = rest;
    }
    s.trim_end_matches('.').to_string()
}

pub fn host_matches_domain(host: &str, domain: &str) -> bool {
    let h = normalize_domain_for_match(host);
    let d = normalize_domain_for_match(domain);
    !h.is_empty() && !d.is_empty() && (h == d || h.ends_with(&format!(".{d}")))
}

impl WebAppIdentity {
    pub fn matches_window(&self, win: &WindowInfo, app_name: &str) -> bool {
        let c = win.class.trim().to_lowercase();
        let ic = win.initial_class.trim().to_lowercase();
        let name_l = app_name.trim().to_lowercase();

        for cls in [&c, &ic] {
            if cls.is_empty() {
                continue;
            }
            if let Some(wm) = &self.wm_class {
                if cls == wm {
                    return true;
                }
            }
            if let Some(expected_host) = &self.host {
                if let Some(win_host) = extract_host_from_pwa_wm_class(cls) {
                    if host_matches_domain(&win_host, expected_host) {
                        return true;
                    }
                }
            }
            // Legacy fallback when rule was saved with bare `omarchy-launch-webapp` (no URL/WMClass):
            // only match genuine PWA window classes, never a normal browser window.
            if self.host.is_none() && self.wm_class.is_none() && is_pwa_wm_class(cls) {
                if let Some(win_host) = extract_host_from_pwa_wm_class(cls) {
                    if crate::proxy::known_domains_for_app(&name_l)
                        .iter()
                        .any(|d| host_matches_domain(&win_host, d))
                    {
                        return true;
                    }
                    if name_l.chars().count() >= 3 && win_host.contains(&name_l) {
                        return true;
                    }
                }
            }
        }
        false
    }
}

fn extract_first_executable_token(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some(quote) = ['"', '\''].into_iter().find(|&q| trimmed.starts_with(q)) {
        if let Some(end_q) = trimmed[1..].find(quote) {
            return trimmed[1..1 + end_q].to_string();
        }
    }
    let lower = trimmed.to_lowercase();
    let mut search_from = 0usize;
    while let Some(rel) = lower[search_from..].find(".exe") {
        let end = search_from + rel + 4;
        let next_is_boundary = trimmed[end..]
            .chars()
            .next()
            .is_none_or(|c| c.is_whitespace());
        if next_is_boundary {
            return trimmed[..end].to_string();
        }
        search_from = search_from + rel + 4;
    }
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    if parts.len() >= 3 && parts[0] == "flatpak" && parts[1] == "run" {
        parts[2].rsplit('.').next().unwrap_or(parts[2]).to_string()
    } else {
        parts.first().copied().unwrap_or(trimmed).to_string()
    }
}

pub fn extract_binary_basename(exec_or_name: &str) -> String {
    let s = exec_or_name.trim();
    if s.is_empty() {
        return String::new();
    }
    let lower = s.to_lowercase();
    if lower.starts_with("steam://")
        || lower.starts_with("heroic://")
        || lower.starts_with("lutris:")
        || parse_webapp_identity(s).is_some()
    {
        return String::new();
    }
    let bin_part = extract_first_executable_token(s);
    let trimmed = bin_part.trim_matches(['"', '\'']).trim_end_matches(['/', '\\']);
    let base = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed).to_lowercase();
    base.strip_suffix(".exe").unwrap_or(&base).to_string()
}

/// A process is the app only when its name or executable basename IS the target binary
/// (text in arguments never matches: `grep youtube`, `nvim youtube.rs`, test runners…).
/// `comm` names are truncated to 15 chars by the kernel.
/// Also matches Windows `.exe` stems (e.g. `discord` matches `discord.exe` and `C:\...\Discord.exe`).
pub fn process_identity_matches(clean_target: &str, proc_name: &str, proc_exe: &str) -> bool {
    let target_l = clean_target.trim();
    if target_l.is_empty() {
        return false;
    }
    let target_stem = target_l.strip_suffix(".exe").unwrap_or(target_l);
    let proc_stem = proc_name.strip_suffix(".exe").unwrap_or(proc_name);
    let truncated: String = target_stem.chars().take(15).collect();
    let name_ok = proc_name == target_l
        || proc_stem == target_stem
        || (target_stem.chars().count() > 15 && proc_stem == truncated);
    let exe_base = proc_exe
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("");
    let exe_stem = exe_base.strip_suffix(".exe").unwrap_or(exe_base);
    name_ok || (!exe_base.is_empty() && (exe_base == target_l || exe_stem == target_stem))
}

/// Returns `true` when `raw` names a Chronos binary (`chronos`, `chronos_app`,
/// `chronos_proxy`, `chronos_vault`, `chronos_guard_win`, `chronos-guard`, ...).
pub fn is_chronos_binary_name(raw: &str) -> bool {
    crate::self_guard::is_chronos_app_target(raw)
}

/// Pure process metadata snapshot used for exact target matching and Chronos protection.
#[cfg(not(target_os = "android"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProcessCandidate {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub exe: String,
}

/// Collects PIDs that must never be terminated by app-blocking rules:
/// PID 0/1, `self_pid` and all its ancestors, plus every `chronos*` process
/// together with all of its ancestors and descendants.
#[cfg(not(target_os = "android"))]
pub(crate) fn collect_protected_pids(
    self_pid: u32,
    procs: &[ProcessCandidate],
) -> std::collections::HashSet<u32> {
    use std::collections::{HashMap, HashSet, VecDeque};

    let mut parent_of: HashMap<u32, u32> = HashMap::with_capacity(procs.len());
    let mut children_of: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut protected: HashSet<u32> = HashSet::new();
    protected.insert(0);
    protected.insert(1);
    if self_pid > 1 {
        protected.insert(self_pid);
    }

    for p in procs {
        if p.pid <= 1 {
            continue;
        }
        parent_of.insert(p.pid, p.ppid);
        if p.ppid > 1 {
            children_of.entry(p.ppid).or_default().push(p.pid);
        }
    }

    let add_ancestors = |start_pid: u32, out: &mut HashSet<u32>| {
        let mut cur = start_pid;
        let mut hops = 0usize;
        while cur > 1 && hops < 1024 {
            out.insert(cur);
            let Some(&ppid) = parent_of.get(&cur) else {
                break;
            };
            if ppid <= 1 || ppid == cur || out.contains(&ppid) {
                break;
            }
            cur = ppid;
            hops += 1;
        }
    };

    if self_pid > 1 {
        add_ancestors(self_pid, &mut protected);
    }

    let mut chronos_roots: VecDeque<u32> = VecDeque::new();
    for p in procs {
        if p.pid > 1 && (is_chronos_binary_name(&p.name) || is_chronos_binary_name(&p.exe)) {
            protected.insert(p.pid);
            add_ancestors(p.pid, &mut protected);
            chronos_roots.push_back(p.pid);
        }
    }

    while let Some(root) = chronos_roots.pop_front() {
        if let Some(children) = children_of.get(&root) {
            for &child in children {
                if protected.insert(child) {
                    chronos_roots.push_back(child);
                }
            }
        }
    }

    protected
}

/// Pure exact-executable kill planner (used by Linux fallback termination and tests).
#[cfg(all(not(target_os = "android"), any(target_os = "linux", test)))]
pub(crate) fn plan_exact_process_kills(
    procs: &[ProcessCandidate],
    self_pid: u32,
    target_name: &str,
) -> Vec<u32> {
    let clean_target = extract_binary_basename(target_name);
    if clean_target.is_empty() || is_chronos_binary_name(&clean_target) {
        return Vec::new();
    }
    let protected = collect_protected_pids(self_pid, procs);
    procs
        .iter()
        .filter(|p| {
            p.pid > 1
                && !protected.contains(&p.pid)
                && !is_chronos_binary_name(&p.name)
                && !is_chronos_binary_name(&p.exe)
                && process_identity_matches(
                    &clean_target,
                    &p.name.to_lowercase(),
                    &p.exe.to_lowercase(),
                )
        })
        .map(|p| p.pid)
        .collect()
}

/// Whether a process is the target app: `Some(true)` by its own name / executable,
/// `Some(false)` through a wrapper (interpreter command line, systemd scope, AppImage,
/// renamed copy; see [`crate::wrappers`]), `None` otherwise.
#[cfg(not(target_os = "android"))]
fn process_matches_target(
    process: &sysinfo::Process,
    clean_target: &str,
    raw_target: &str,
    protected_pids: &std::collections::HashSet<u32>,
) -> Option<bool> {
    let pid = process.pid().as_u32();
    let proc_name = process.name().to_string_lossy().to_lowercase();
    let proc_exe_raw = process
        .exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let proc_exe_l = proc_exe_raw.to_lowercase();
    if clean_target.is_empty()
        || is_chronos_binary_name(clean_target)
        || pid <= 1
        || protected_pids.contains(&pid)
        || is_chronos_binary_name(&proc_name)
        || is_chronos_binary_name(&proc_exe_l)
    {
        return None;
    }
    if process_identity_matches(clean_target, &proc_name, &proc_exe_l) {
        return Some(true);
    }
    let tokens = crate::wrappers::process_tokens(pid, process.start_time(), &proc_name, &proc_exe_raw);
    if crate::wrappers::tokens_match(raw_target, &tokens) || crate::wrappers::is_renamed_copy(raw_target, &proc_exe_raw) {
        return Some(false);
    }
    None
}

pub fn is_generic_launcher_token(token: &str) -> bool {
    matches!(
        token.trim().to_lowercase().as_str(),
        "steam"
            | "steam.exe"
            | "steam (runtime)"
            | "com.valvesoftware.steam"
            | "steamwebhelper"
            | "heroic"
            | "heroic games launcher"
            | "heroicgameslauncher"
            | "com.heroicgameslauncher.hgl"
            | "lutris"
            | "net.lutris.lutris"
            | "wine"
            | "wine64"
            | "proton"
            | "bottles"
    )
}

pub fn is_lutris_client_process(proc_name_lower: &str, cmd_joined_lower: &str) -> bool {
    matches!(proc_name_lower, "lutris" | "net.lutris.lutris")
        || ((proc_name_lower.starts_with("python") || proc_name_lower == "py")
            && (cmd_joined_lower.contains("/lutris")
                || cmd_joined_lower.contains(" -m lutris")
                || cmd_joined_lower.contains("net.lutris.lutris")))
}

pub fn read_process_environ_from_bytes(bytes: &[u8]) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for chunk in bytes.split(|&b| b == 0) {
        if chunk.is_empty() {
            continue;
        }
        let s = String::from_utf8_lossy(chunk);
        if let Some((k, v)) = s.split_once('=') {
            if !k.is_empty() {
                map.insert(k.to_string(), v.to_string());
            }
        }
    }
    map
}

pub fn read_process_environ_map(pid: u32) -> HashMap<String, String> {
    crate::platform::current()
        .process_info()
        .environ(pid)
        .unwrap_or_default()
}

fn parse_numeric_appid_token(raw: &str) -> Option<i64> {
    let lower = raw.trim().trim_matches(['"', '\'']).to_ascii_lowercase();
    let trimmed = lower
        .strip_prefix("umu-")
        .or_else(|| lower.strip_prefix("steam-"))
        .unwrap_or(&lower);
    if trimmed.is_empty() || !trimmed.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let id = trimmed.parse::<i64>().ok()?;
    // Steam Store App IDs fit comfortably below 2^31; higher values are Steam shortcut CRCs.
    (id > 0 && id < 2_000_000_000).then_some(id)
}

pub fn extract_steam_appid_from_env(env: &HashMap<String, String>) -> Option<i64> {
    for key in ["SteamAppId", "STEAM_APPID", "SteamGameId", "UMU_ID", "GAMEID"] {
        if let Some(val) = env.get(key) {
            if let Some(id) = parse_numeric_appid_token(val) {
                return Some(id);
            }
        }
    }
    None
}

fn is_ignored_wrapper_exec_token(base: &str) -> bool {
    is_generic_launcher_token(base)
        || matches!(
            base,
            "wine64-preloader"
                | "wine-preloader"
                | "wineserver"
                | "umu-run"
                | "reaper"
                | "pressure-vessel"
                | "bash"
                | "sh"
                | "env"
                | "python"
                | "python3"
                | "explorer.exe"
                | "services.exe"
                | "winedevice.exe"
                | "plugplay.exe"
                | "svchost.exe"
                | "rpcss.exe"
        )
}

/// Extracts `(basename, stem)` pairs from a game `exec_hint` (supports Unix and Windows paths).
pub fn extract_game_exec_candidates(exec_hint: &str) -> Vec<(String, String)> {
    let trimmed = exec_hint.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let lower = trimmed.to_lowercase();
    if lower.starts_with("steam://")
        || lower.starts_with("heroic://")
        || lower.starts_with("lutris:")
        || parse_webapp_identity(trimmed).is_some()
    {
        return Vec::new();
    }

    let mut raw_paths: Vec<String> = Vec::new();
    let trimmed_unquoted = trimmed.trim_matches(['"', '\'']);
    if trimmed_unquoted.contains('\\') || trimmed_unquoted.contains('/') || !trimmed_unquoted.contains(' ') {
        raw_paths.push(trimmed_unquoted.to_string());
    }
    for tok in trimmed.split_whitespace() {
        let clean = tok.trim_matches(['"', '\'']);
        if clean.starts_with('-') || clean.contains('=') {
            continue;
        }
        raw_paths.push(clean.to_string());
    }

    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for raw in raw_paths {
        let base = raw
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(&raw)
            .trim_matches(['"', '\''])
            .to_lowercase();
        if base.len() < 4 || is_ignored_wrapper_exec_token(&base) {
            continue;
        }
        let stem = base
            .strip_suffix(".exe")
            .or_else(|| base.strip_suffix(".x86_64"))
            .or_else(|| base.strip_suffix(".x86"))
            .or_else(|| base.strip_suffix(".bin"))
            .or_else(|| base.strip_suffix(".sh"))
            .or_else(|| base.strip_suffix(".appimage"))
            .unwrap_or(&base)
            .to_string();
        if seen.insert((base.clone(), stem.clone())) {
            out.push((base, stem));
        }
    }
    out
}

pub fn exec_matches_process(exec_hint: &str, proc_name: &str, proc_exe: &str, proc_cmd: &str) -> bool {
    let candidates = extract_game_exec_candidates(exec_hint);
    if candidates.is_empty() {
        return false;
    }
    let pname_l = proc_name.trim().to_lowercase();
    let proc_exe_norm = proc_exe.to_lowercase().replace('\\', "/");
    let proc_cmd_norm = proc_cmd.to_lowercase().replace('\\', "/");

    for (base, stem) in candidates {
        if pname_l == base || (!stem.is_empty() && stem.len() >= 4 && pname_l == stem) {
            return true;
        }
        // Linux `/proc/<pid>/comm` truncates process names to 15 bytes.
        if pname_l.len() >= 12 && (base.starts_with(&pname_l) || stem.starts_with(&pname_l)) {
            return true;
        }
        if proc_exe_norm.ends_with(&format!("/{base}"))
            || (!stem.is_empty() && stem.len() >= 4 && proc_exe_norm.ends_with(&format!("/{stem}")))
        {
            return true;
        }
        if proc_cmd_norm.split_whitespace().any(|tok| {
            let clean = tok.trim_matches(['"', '\'']);
            clean.rsplit('/').next() == Some(base.as_str())
        }) {
            return true;
        }
        if base.ends_with(".exe") && proc_cmd_norm.contains(&base) {
            return true;
        }
    }
    false
}

fn contains_id_token(haystack: &str, prefix: &str, app_id: i64) -> bool {
    if app_id <= 0 {
        return false;
    }
    let needle = format!("{prefix}{app_id}");
    let mut search_from = 0usize;
    while let Some(rel) = haystack[search_from..].find(&needle) {
        let end = search_from + rel + needle.len();
        let next_is_digit = haystack[end..]
            .chars()
            .next()
            .map(|c| c.is_ascii_digit())
            .unwrap_or(false);
        if !next_is_digit {
            return true;
        }
        search_from = search_from + rel + 1;
    }
    false
}

fn process_matches_steam_appid(
    proc_name: &str,
    proc_exe: &str,
    proc_cmd: &str,
    app_id: i64,
) -> bool {
    if app_id <= 0 {
        return false;
    }
    if is_lutris_client_process(proc_name, proc_cmd)
        || matches!(
            proc_name,
            "steam"
                | "steamwebhelper"
                | "steam-runtime"
                | "heroic"
                | "lutris"
                | "net.lutris.lutris"
                | "chronos_app"
                | "chronos_proxy"
                | "firefox"
                | "chrome"
                | "chromium"
                | "brave"
        )
    {
        return false;
    }
    contains_id_token(proc_cmd, "appid=", app_id)
        || contains_id_token(proc_cmd, "steam_app_", app_id)
        || contains_id_token(proc_name, "steam_app_", app_id)
        || contains_id_token(proc_exe, "steam_app_", app_id)
}

fn process_matches_steam_appid_with_env(
    proc_name: &str,
    proc_exe: &str,
    proc_cmd: &str,
    env: &HashMap<String, String>,
    app_id: i64,
) -> bool {
    if process_matches_steam_appid(proc_name, proc_exe, proc_cmd, app_id) {
        return true;
    }
    if app_id <= 0 || is_lutris_client_process(proc_name, proc_cmd) {
        return false;
    }
    extract_steam_appid_from_env(env) == Some(app_id)
}

fn normalize_game_match_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = true;
    for ch in input.trim().to_lowercase().chars() {
        if ch.is_alphanumeric() {
            out.push(ch);
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_string()
}

fn is_untrusted_location(path: &str) -> bool {
    let lower = path.to_lowercase();
    lower.starts_with("/tmp")
        || lower.starts_with("/dev/shm")
        || lower.contains("/downloads/")
        || lower.contains("/.cache/")
}

/// Stable identity of a program path: folder names that look random (AppImage mounts
/// `.mount_AbC123`, temp dirs, hashes) become `*`; the file name is kept.
pub fn quarantine_key(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').collect();
    let last = parts.len().saturating_sub(1);
    parts
        .iter()
        .enumerate()
        .map(|(i, seg)| {
            if i == last || seg.is_empty() {
                return seg.to_string();
            }
            let core = seg.trim_start_matches('.');
            let prefix_random = ["mount_", "tmp", "_MEI", "org.chromium."]
                .iter()
                .find_map(|p| core.strip_prefix(p))
                .is_some_and(|rest| rest.len() >= 4);
            let has_digit = core.chars().any(|c| c.is_ascii_digit());
            let has_alpha = core.chars().any(|c| c.is_ascii_alphabetic());
            let hexish = core.len() >= 8 && core.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
            let mixed = core.len() >= 6 && has_digit && has_alpha && !core.contains(['.', ' ']);
            if prefix_random || hexish || mixed {
                "*".to_string()
            } else {
                seg.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

#[derive(Clone, Debug, Default)]
pub struct WindowInfo {
    pub address: String,
    pub class: String,
    pub initial_class: String,
    pub title: String,
    pub pid: u32,
}

impl WindowInfo {
    pub fn matches_app(&self, app_name: &str, app_exec: &str) -> bool {
        if crate::self_guard::is_chronos_window(&self.class, &self.initial_class)
            || crate::self_guard::is_chronos_block_page_title(&self.title)
            || crate::self_guard::is_chronos_app_target(app_name)
            || crate::self_guard::is_chronos_app_target(app_exec)
        {
            return false;
        }
        if let Some(webapp) = parse_webapp_identity(app_exec) {
            return webapp.matches_window(self, app_name);
        }

        let n = app_name.trim().to_lowercase();
        let e = app_exec.trim().to_lowercase();
        let base_n = extract_binary_basename(&n);
        let base_e = extract_binary_basename(&e);
        let c = self.class.to_lowercase();
        let ic = self.initial_class.to_lowercase();
        let t = self.title.to_lowercase();
        let long_n = base_n.chars().count() >= 3;
        let long_e = base_e.chars().count() >= 3;

        if !c.is_empty() {
            if c == n || c == e || (!base_n.is_empty() && c == base_n) || (!base_e.is_empty() && c == base_e) {
                return true;
            }
            if (long_e && c.contains(&base_e)) || (long_n && c.contains(&base_n)) {
                return true;
            }
        }

        if !ic.is_empty() {
            if ic == n || ic == e || (!base_n.is_empty() && ic == base_n) || (!base_e.is_empty() && ic == base_e) {
                return true;
            }
            if (long_e && ic.contains(&base_e)) || (long_n && ic.contains(&base_n)) {
                return true;
            }
        }

        // Browser windows: the title is the page title ("youtube - Pesquisa Google"), so it
        // never identifies an app; browser tabs are matched by their domain instead
        // (engine::evaluate_app_target_activity).
        if !t.is_empty() && !self.is_browser() {
            if t == n || (long_n && t.contains(&base_n)) || (long_e && t.contains(&base_e)) {
                return true;
            }
            if !n.is_empty() && (t.starts_with(&format!("{} - ", n)) || t.ends_with(&format!(" - {}", n))) {
                return true;
            }
            if !base_n.is_empty() && (t.starts_with(&format!("{} - ", base_n)) || t.ends_with(&format!(" - {}", base_n))) {
                return true;
            }
        }
        false
    }

    pub fn active_tab_file_path() -> std::path::PathBuf {
        // Só nos testes de unidade: o caminho real é o do Chronos instalado do usuário. Sem variável de
        // ambiente de propósito: em produção, trocar o caminho seria uma burla.
        #[cfg(test)]
        {
            std::env::temp_dir().join(format!("chronos_active_tab_test_{}.json", std::process::id()))
        }
        #[cfg(all(not(test), target_os = "linux"))]
        {
            std::path::PathBuf::from("/tmp/chronos_active_tab.json")
        }
        #[cfg(all(not(test), not(target_os = "linux")))]
        {
            std::env::temp_dir().join("chronos_active_tab.json")
        }
    }

    /// Host of the focused browser tab reported by the extension (fresh only).
    pub fn active_browser_tab_host() -> Option<String> {
        let text = std::fs::read_to_string(Self::active_tab_file_path()).ok()?;
        let v: serde_json::Value = serde_json::from_str(&text).ok()?;
        let ts = v.get("timestamp_ms").and_then(|t| t.as_i64()).unwrap_or(0);
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_millis() as i64;
        if (now - ts).abs() > crate::youtube::ACTIVE_TAB_FRESH_MS {
            return None;
        }
        let url = v.get("url").and_then(|u| u.as_str())?.to_lowercase();
        let rest = url.split_once("://").map_or(url.as_str(), |(_, r)| r);
        let host = rest.split(['/', '?', '#', ':']).next().unwrap_or("").trim_start_matches("www.").to_string();
        (!host.is_empty()).then_some(host)
    }

    pub fn is_browser(&self) -> bool {
        let c = self.class.to_lowercase();
        let ic = self.initial_class.to_lowercase();
        let t = self.title.to_lowercase();
        is_browser_class(&c)
            || is_browser_class(&ic)
            || t.contains("google chrome")
            || t.contains("chromium")
            || t.contains("mozilla firefox")
            || t.contains("microsoft edge")
    }

    pub fn is_launcher_chrome(&self) -> bool {
        let c = self.class.trim().to_lowercase();
        let ic = self.initial_class.trim().to_lowercase();
        let t = self.title.trim().to_lowercase();
        let is_launcher_cls = matches!(
            c.as_str(),
            "steam" | "steamwebhelper" | "heroic" | "lutris" | "net.lutris.lutris" | "com.heroicgameslauncher.hgl"
        ) || matches!(
            ic.as_str(),
            "steam" | "steamwebhelper" | "heroic" | "lutris" | "net.lutris.lutris" | "com.heroicgameslauncher.hgl"
        );
        if !is_launcher_cls {
            return false;
        }
        t.is_empty()
            || matches!(
                t.as_str(),
                "steam"
                    | "sign in to steam"
                    | "iniciar sessão no steam"
                    | "friends list"
                    | "lista de amigos"
                    | "special offers"
                    | "ofertas especiais"
                    | "steam settings"
                    | "configurações"
                    | "screenshots"
                    | "capturas de tela"
                    | "players"
                    | "servers"
                    | "servidores"
                    | "heroic games launcher"
                    | "lutris"
                    | "bottles"
            )
            || t.starts_with("steam - ")
            || t.starts_with("friends")
            || t.starts_with("special offers")
    }

    /// Correspondência específica de janela para um JOGO hospedado por launcher.
    /// Rejeita explicitamente janelas do próprio cliente launcher (ex: Steam principal) e navegadores.
    pub fn matches_game_window(&self, game_name: &str, steam_app_id: Option<i64>) -> bool {
        if self.is_browser() || self.is_launcher_chrome() {
            return false;
        }
        let c = self.class.trim().to_lowercase();
        let ic = self.initial_class.trim().to_lowercase();

        if let Some(appid) = steam_app_id.filter(|id| *id > 0) {
            let expected = format!("steam_app_{appid}");
            if c == expected || ic == expected {
                return true;
            }
        }

        let norm_game = normalize_game_match_text(game_name);
        if norm_game.is_empty() || is_generic_launcher_token(&norm_game) {
            return false;
        }

        let compact_game: String = norm_game.chars().filter(|ch| !ch.is_whitespace()).collect();
        if !c.is_empty() && !is_generic_launcher_token(&c) {
            let norm_c = normalize_game_match_text(&c);
            let compact_c: String = norm_c.chars().filter(|ch| !ch.is_whitespace()).collect();
            if norm_c == norm_game || (!compact_game.is_empty() && compact_game.len() >= 4 && compact_c == compact_game) {
                return true;
            }
        }
        if !ic.is_empty() && !is_generic_launcher_token(&ic) {
            let norm_ic = normalize_game_match_text(&ic);
            let compact_ic: String = norm_ic.chars().filter(|ch| !ch.is_whitespace()).collect();
            if norm_ic == norm_game || (!compact_game.is_empty() && compact_game.len() >= 4 && compact_ic == compact_game) {
                return true;
            }
        }

        // Nunca casa apenas pelo título se a janela pertence diretamente ao launcher
        // (ex.: aba do Steam Client exibindo página de loja com título do jogo); para
        // janelas `steam_app_*` ou classes nativas/Wine/Proton/Gamescope, verifica o título.
        let is_launcher_cls = is_generic_launcher_token(&c) || is_generic_launcher_token(&ic);
        if is_launcher_cls {
            return false;
        }

        let norm_title = normalize_game_match_text(&self.title);
        if norm_title.is_empty() {
            return false;
        }
        if norm_title == norm_game
            || norm_title.starts_with(&format!("{norm_game} "))
            || norm_title.ends_with(&format!(" {norm_game}"))
            || (norm_game.len() >= 5 && norm_title.contains(&norm_game))
        {
            return true;
        }
        false
    }
}

fn is_zen_browser_class(raw_lower: &str) -> bool {
    let stem = raw_lower.trim().strip_suffix(".exe").unwrap_or(raw_lower.trim());
    matches!(
        stem,
        "zen"
            | "zen-bin"
            | "zen-browser"
            | "zen browser"
            | "app.zen_browser.zen"
            | "io.github.zen_browser.zen"
    ) || stem.ends_with(".zen")
}

pub(crate) fn is_browser_class(raw_lower: &str) -> bool {
    raw_lower.contains("chrom")
        || raw_lower.contains("firefox")
        || raw_lower.contains("brave")
        || raw_lower.contains("edge")
        || raw_lower.contains("opera")
        || raw_lower.contains("vivaldi")
        || is_zen_browser_class(raw_lower)
        || raw_lower.contains("waterfox")
        || raw_lower.contains("librewolf")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppWindowCloseMatch {
    /// Window belongs directly to the app's own process/class.
    /// Safe to close the window and terminate its PID tree.
    DirectProcessOrClass,
    /// Window is hosted by Windows `ApplicationFrameHost.exe` (Microsoft Store / UWP app)
    /// and matched by exact or suffixed title (`<name>` or `... - <name>` / `... – <name>`).
    /// Close ONLY that window; never kill `ApplicationFrameHost`.
    ApplicationFrameHostTitle,
}

pub fn is_application_frame_host_class(raw: &str) -> bool {
    let c = raw.trim().to_lowercase();
    let base = c.rsplit(['\\', '/']).next().unwrap_or(&c);
    let stem = base.strip_suffix(".exe").unwrap_or(base);
    stem == "applicationframehost"
}

pub fn is_application_frame_host_window(win: &WindowInfo) -> bool {
    is_application_frame_host_class(&win.class)
        || is_application_frame_host_class(&win.initial_class)
}

fn normalize_class_identity(raw: &str) -> String {
    let lower = raw.trim().to_lowercase();
    let base = lower.rsplit(['\\', '/']).next().unwrap_or(&lower);
    base.strip_suffix(".exe").unwrap_or(base).to_string()
}

/// Extracts the executable/class identity from `app_exec` without collapsing
/// multi-word display names (e.g. `"Microsoft Teams"` stays `"microsoft teams"`,
/// never `"microsoft"`).
pub fn extract_app_exec_identity(raw_exec: &str) -> String {
    let trimmed = raw_exec.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_lowercase();
    if lower.starts_with("steam://")
        || lower.starts_with("heroic://")
        || lower.starts_with("lutris:")
        || parse_webapp_identity(trimmed).is_some()
    {
        return String::new();
    }
    let has_quotes = trimmed.starts_with('"') || trimmed.starts_with('\'');
    let has_exe = lower.contains(".exe");
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    let has_path = parts
        .first()
        .is_some_and(|p| p.contains('/') || p.contains('\\'));
    let is_flatpak = parts.len() >= 3 && parts[0] == "flatpak" && parts[1] == "run";
    let has_flags = parts
        .iter()
        .skip(1)
        .any(|p| p.starts_with('-') || p.starts_with('%'));
    if has_quotes || has_exe || has_path || is_flatpak || has_flags || parts.len() <= 1 {
        extract_binary_basename(trimmed)
    } else {
        normalize_class_identity(trimmed)
    }
}

fn class_matches_target_id(win_cls: &str, target_id: &str) -> bool {
    if win_cls.is_empty() || target_id.is_empty() {
        return false;
    }
    if target_id == "steam" {
        if win_cls.starts_with("steam_app_") || win_cls.starts_with("steam_proton") {
            return false;
        }
        if win_cls == "steamwebhelper" {
            return true;
        }
    }
    if win_cls == target_id {
        return true;
    }
    if win_cls.split('.').count() >= 3 {
        if let Some(last) = win_cls.rsplit('.').next() {
            if !last.is_empty() && last != "desktop" && last != "app" && last == target_id {
                return true;
            }
        }
    }
    if target_id.chars().count() >= 3 {
        if let Some(rest) = win_cls.strip_prefix(target_id) {
            if rest
                .chars()
                .next()
                .is_some_and(|ch| matches!(ch, '-' | '_' | '.' | ' '))
            {
                return true;
            }
        }
    }
    false
}

fn uwp_title_matches_app_name(win_title: &str, app_name: &str) -> bool {
    let n = app_name.trim().to_lowercase();
    let t = win_title.trim().to_lowercase();
    if n.is_empty() || t.is_empty() {
        return false;
    }
    t == n
        || t.ends_with(&format!(" - {n}"))
        || t.ends_with(&format!(" \u{2013} {n}"))
        || t.ends_with(&format!(" \u{2014} {n}"))
}

/// Pure decision function: determines whether `win` belongs to the blocked app
/// (`app_name`, `app_exec`) when enforcing a block.
pub fn classify_window_for_app_block_with_self_pid(
    win: &WindowInfo,
    app_name: &str,
    app_exec: &str,
    self_pid: u32,
) -> Option<AppWindowCloseMatch> {
    if (self_pid > 0 && win.pid == self_pid)
        || crate::self_guard::is_chronos_window(&win.class, &win.initial_class)
        || crate::self_guard::is_chronos_block_page_title(&win.title)
        || crate::self_guard::is_chronos_app_target(app_name)
        || crate::self_guard::is_chronos_app_target(app_exec)
    {
        return None;
    }

    let name_trimmed = app_name.trim();
    let exec_trimmed = app_exec.trim();
    if name_trimmed.is_empty() && exec_trimmed.is_empty() {
        return None;
    }
    if parse_webapp_identity(exec_trimmed).is_some() {
        return None;
    }
    if win.is_browser() {
        return None;
    }

    if is_application_frame_host_window(win) {
        if uwp_title_matches_app_name(&win.title, name_trimmed) {
            return Some(AppWindowCloseMatch::ApplicationFrameHostTitle);
        }
        return None;
    }

    let c = normalize_class_identity(&win.class);
    let ic = normalize_class_identity(&win.initial_class);
    if c.is_empty() && ic.is_empty() {
        return None;
    }

    let name_id = if name_trimmed.is_empty() {
        String::new()
    } else {
        normalize_class_identity(name_trimmed)
    };
    let exec_id = extract_app_exec_identity(exec_trimmed);

    for cls in [&c, &ic] {
        if cls.is_empty() {
            continue;
        }
        if class_matches_target_id(cls, &exec_id) || class_matches_target_id(cls, &name_id) {
            return Some(AppWindowCloseMatch::DirectProcessOrClass);
        }
    }
    None
}

pub fn classify_window_for_app_block(
    win: &WindowInfo,
    app_name: &str,
    app_exec: &str,
) -> Option<AppWindowCloseMatch> {
    classify_window_for_app_block_with_self_pid(win, app_name, app_exec, std::process::id())
}

#[derive(Clone, Debug, Default)]
pub struct ActiveWindowDetails {
    pub class: String,
    pub initial_class: String,
    pub title: String,
    pub pid: u32,
    pub is_browser: bool,
}

impl ActiveWindowDetails {
    pub fn as_window_info(&self) -> WindowInfo {
        WindowInfo {
            address: String::new(),
            class: self.class.clone(),
            initial_class: self.initial_class.clone(),
            title: self.title.clone(),
            pid: self.pid,
        }
    }
}

pub struct ActivityDetector {
    #[cfg(not(target_os = "android"))]
    system: System,
    /// W-COUNT-SLOW (16/12): última enumeração de processos feita por `is_process_running`.
    #[cfg(not(target_os = "android"))]
    running_refreshed_at: Option<std::time::Instant>,
    /// Quantas enumerações `is_process_running` fez (para teste).
    #[cfg(not(target_os = "android"))]
    running_refresh_count: u64,
}

/// `is_process_running` reaproveita a lista de processos por este tempo (a varredura de regras pergunta por
/// vários apps no mesmo tick; enumerar todos os processos do Windows a cada pergunta custava ~150 ms cada).
#[cfg(not(target_os = "android"))]
pub(crate) const RUNNING_REFRESH_TTL: std::time::Duration = std::time::Duration::from_millis(750);

#[cfg(target_os = "android")]
impl ActivityDetector {
    /// On Android, foreground apps and usage come from AccessibilityService / UsageStats;
    /// probing `/proc` via `sysinfo` triggers SELinux denials (`avc: denied`) every tick.
    pub fn new() -> Self {
        Self {}
    }

    pub fn is_steam_appid_running(&mut self, _app_id: i64) -> bool {
        false
    }

    pub fn kill_steam_appid_processes(&mut self, _app_id: i64, _game_name: &str) -> usize {
        0
    }

    pub fn is_process_running(&mut self, _target_name: &str) -> bool {
        false
    }

    pub fn kill_pid_tree(&mut self, _root: u32) -> usize {
        0
    }

    pub fn kill_processes(&mut self, _target_name: &str) -> usize {
        0
    }

    pub fn find_untrusted_processes(&mut self) -> Vec<(String, String)> {
        Vec::new()
    }

    pub fn kill_by_quarantine_keys(&mut self, _keys: &std::collections::HashSet<String>) -> Vec<String> {
        Vec::new()
    }
}

#[cfg(not(target_os = "android"))]
impl ActivityDetector {
    pub fn new() -> Self {
        let mut system = System::new();
        system.refresh_processes(ProcessesToUpdate::All, true);
        Self { system, running_refreshed_at: None, running_refresh_count: 0 }
    }

    pub fn is_steam_appid_running(&mut self, app_id: i64) -> bool {
        if app_id <= 0 {
            return false;
        }
        self.system.refresh_processes(ProcessesToUpdate::All, true);
        self.system.processes().values().any(|process| {
            let proc_cmd = process
                .cmd()
                .iter()
                .map(|s| s.to_string_lossy().to_lowercase())
                .collect::<Vec<_>>()
                .join(" ");
            let proc_name = process.name().to_string_lossy().to_lowercase();
            let proc_exe = process
                .exe()
                .map(|p| p.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let env = read_process_environ_map(process.pid().as_u32());
            process_matches_steam_appid_with_env(&proc_name, &proc_exe, &proc_cmd, &env, app_id)
        })
    }

    pub fn kill_steam_appid_processes(&mut self, app_id: i64, game_name: &str) -> usize {
        self.system.refresh_processes(ProcessesToUpdate::All, true);
        let norm_game = normalize_game_match_text(game_name);
        let compact_game: String = norm_game.chars().filter(|ch| !ch.is_whitespace()).collect();
        let mut killed = 0;

        for process in self.system.processes().values() {
            let proc_name = process.name().to_string_lossy().to_lowercase();
            let proc_cmd = process
                .cmd()
                .iter()
                .map(|s| s.to_string_lossy().to_lowercase())
                .collect::<Vec<_>>()
                .join(" ");
            if is_lutris_client_process(&proc_name, &proc_cmd)
                || matches!(
                    proc_name.as_str(),
                    "steam"
                        | "steamwebhelper"
                        | "steam-runtime"
                        | "heroic"
                        | "lutris"
                        | "net.lutris.lutris"
                        | "chronos_app"
                        | "chronos_proxy"
                )
            {
                continue;
            }
            let proc_exe = process
                .exe()
                .map(|p| p.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let env = read_process_environ_map(process.pid().as_u32());

            let matches_id =
                process_matches_steam_appid_with_env(&proc_name, &proc_exe, &proc_cmd, &env, app_id);

            let matches_game = !compact_game.is_empty()
                && compact_game.len() >= 5
                && !is_generic_launcher_token(&proc_name)
                && (normalize_game_match_text(&proc_name).replace(' ', "") == compact_game
                    || proc_exe.contains(&compact_game));

            if matches_id || matches_game {
                if process.kill() {
                    killed += 1;
                }
            }
        }
        killed
    }

    fn collect_live_protected_pids(&self) -> std::collections::HashSet<u32> {
        let candidates: Vec<ProcessCandidate> = self
            .system
            .processes()
            .values()
            .map(|p| ProcessCandidate {
                pid: p.pid().as_u32(),
                ppid: p.parent().map(|pp| pp.as_u32()).unwrap_or(0),
                name: p.name().to_string_lossy().to_string(),
                exe: p.exe().map(|e| e.to_string_lossy().to_string()).unwrap_or_default(),
            })
            .collect();
        collect_protected_pids(std::process::id(), &candidates)
    }

    /// Enumeração para perguntas "está rodando?": no máximo uma por `RUNNING_REFRESH_TTL`.
    pub(crate) fn refresh_processes_for_running_check(&mut self, now: std::time::Instant) {
        let fresh = self
            .running_refreshed_at
            .is_some_and(|at| now.saturating_duration_since(at) < RUNNING_REFRESH_TTL);
        if fresh {
            return;
        }
        self.system.refresh_processes(ProcessesToUpdate::All, true);
        self.running_refreshed_at = Some(now);
        self.running_refresh_count += 1;
    }

    pub fn is_process_running(&mut self, target_name: &str) -> bool {
        self.refresh_processes_for_running_check(std::time::Instant::now());
        let clean_target = extract_app_exec_identity(target_name);
        if clean_target.is_empty() || is_chronos_binary_name(&clean_target) {
            return false;
        }
        let protected = self.collect_live_protected_pids();

        self.system
            .processes()
            .values()
            .any(|process| process_matches_target(process, &clean_target, target_name, &protected).is_some())
    }

    /// Kills a process and all its descendants (used for the window of a blocked app,
    /// whatever wrapper started it).
    pub fn kill_pid_tree(&mut self, root: u32) -> usize {
        if root <= 1 || root == std::process::id() {
            return 0;
        }
        self.system.refresh_processes(ProcessesToUpdate::All, true);
        let protected = self.collect_live_protected_pids();
        if protected.contains(&root) {
            return 0;
        }
        let procs = self.system.processes();
        let mut tree = vec![root];
        let mut i = 0;
        while i < tree.len() {
            let parent = tree[i];
            for (pid, p) in procs {
                let pid_u = pid.as_u32();
                if p.parent().map(|pp| pp.as_u32()) == Some(parent)
                    && !protected.contains(&pid_u)
                    && !tree.contains(&pid_u)
                {
                    tree.push(pid_u);
                }
            }
            i += 1;
        }
        tree.iter()
            .rev()
            .filter(|pid| !protected.contains(pid))
            .filter_map(|pid| procs.get(&sysinfo::Pid::from_u32(*pid)))
            .filter(|p| p.kill())
            .count()
    }

    pub fn kill_processes(&mut self, target_name: &str) -> usize {
        self.kill_processes_with_pi(target_name, crate::platform::current().process_info())
    }

    pub(crate) fn kill_processes_with_pi(
        &mut self,
        target_name: &str,
        pi: &dyn crate::platform::ProcessInfo,
    ) -> usize {
        let clean_target = extract_app_exec_identity(target_name);
        if clean_target.is_empty() || is_chronos_binary_name(&clean_target) {
            return 0;
        }
        self.system.refresh_processes(ProcessesToUpdate::All, true);
        let protected = self.collect_live_protected_pids();
        let (reason, caller) = crate::engine::current_close_debug_context(
            "detector_kill_processes",
            "detector::kill_processes",
        );
        let mut killed = 0;

        for process in self.system.processes().values() {
            let Some(by_name) = process_matches_target(process, &clean_target, target_name, &protected) else {
                continue;
            };
            if by_name {
                // Remember the real executable: renamed copies are recognized later.
                if let Some(exe) = process.exe() {
                    crate::wrappers::learn_blocked_executable(target_name, &exe.to_string_lossy());
                }
            }
            if process.kill() {
                crate::engine::tick_debug_record_close_action(
                    "process_kill",
                    &format!("{}:{}", process.pid().as_u32(), clean_target),
                    &reason,
                    &caller,
                );
                killed += 1;
            }
        }

        // Exact-executable fallback for stubborn binaries / subprocesses (never `pkill -f`).
        let _ = crate::engine::terminate_by_pattern_logged(pi, &clean_target, &reason, &caller);

        killed
    }

    /// (name, stable key) of running programs from temporary / download folders.
    /// The key is [`quarantine_key`]: random folder names are replaced by `*`, so an
    /// AppImage re-mounted at a new /tmp/.mount_XXXX keeps the same identity.
    pub fn find_untrusted_processes(&mut self) -> Vec<(String, String)> {
        self.system.refresh_processes(ProcessesToUpdate::All, true);
        let own_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf()));
        let mut list: Vec<(String, String)> = Vec::new();

        for process in self.system.processes().values() {
            let Some(exe_path) = process.exe() else { continue };
            if own_dir.as_ref().is_some_and(|d| exe_path.starts_with(d)) {
                continue; // Chronos itself (dev builds live under ~/Downloads)
            }
            let path_str = exe_path.to_string_lossy().to_string();
            if !is_untrusted_location(&path_str) {
                continue;
            }
            let name = process.name().to_string_lossy().to_string();
            if is_chronos_binary_name(&name) || is_chronos_binary_name(&path_str) {
                continue;
            }
            let key = quarantine_key(&path_str);
            if !list.iter().any(|(_, k)| k == &key) {
                list.push((name, key));
            }
        }
        list
    }

    /// Kills every process whose [`quarantine_key`] is in `keys`; returns their names.
    pub fn kill_by_quarantine_keys(&mut self, keys: &std::collections::HashSet<String>) -> Vec<String> {
        if keys.is_empty() {
            return Vec::new();
        }
        self.system.refresh_processes(ProcessesToUpdate::All, true);
        let mut killed = Vec::new();
        for process in self.system.processes().values() {
            let Some(exe) = process.exe() else { continue };
            let path = exe.to_string_lossy();
            let name = process.name().to_string_lossy();
            if is_chronos_binary_name(&name)
                || is_chronos_binary_name(&path)
                || !is_untrusted_location(&path)
                || !keys.contains(&quarantine_key(&path))
            {
                continue;
            }
            if process.kill() {
                killed.push(process.name().to_string_lossy().to_string());
            }
        }
        killed
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct BrowserSearchRoots {
    pub chromium_roots: Vec<std::path::PathBuf>,
    pub firefox_roots: Vec<std::path::PathBuf>,
}

impl ActivityDetector {
    pub fn get_active_window_details() -> ActiveWindowDetails {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;

        if let Ok(Some(win)) = crate::platform::current().active_window().focused_window() {
            let class = win.class.trim().to_lowercase();
            let initial_class = win.initial_class.trim().to_lowercase();
            let title = win.title.trim().to_string();
            let pid = win.pid;

            if !title.is_empty() && title.to_lowercase().contains("youtube") {
                LAST_YOUTUBE_SEEN_UTC.store(now, Ordering::Relaxed);
            }

            let is_browser = class.contains("chrom")
                || class.contains("firefox")
                || class.contains("brave")
                || class.contains("edge")
                || class.contains("opera")
                || class.contains("vivaldi")
                || class.contains("zen")
                || class.contains("waterfox")
                || class.contains("librewolf")
                || initial_class.contains("chrom")
                || initial_class.contains("firefox")
                || title.to_lowercase().contains("google chrome")
                || title.to_lowercase().contains("chromium");

            return ActiveWindowDetails {
                class,
                initial_class,
                title,
                pid,
                is_browser,
            };
        }

        ActiveWindowDetails::default()
    }

    pub fn get_active_window_title() -> Option<String> {
        let details = Self::get_active_window_details();
        if !details.title.is_empty() {
            Some(details.title)
        } else {
            None
        }
    }

    pub fn get_all_windows_info() -> Vec<WindowInfo> {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;

        {
            let cache = WINDOW_INFO_CACHE.lock();
            if let Some((ts, ref list)) = *cache {
                if (now_ms - ts).abs() <= 750 {
                    return list.clone();
                }
            }
        }

        let now = now_ms / 1000;
        let mut list = Vec::new();
        let mut visible_list = Vec::new();
        if let Ok(records) = crate::platform::current().active_window().all_windows() {
            let flags = crate::platform::visible_window_flags(&records);
            for (rec, is_visible) in records.into_iter().zip(flags) {
                let class = rec.class.trim().to_lowercase();
                let initial_class = rec.initial_class.trim().to_lowercase();
                let title = rec.title.trim().to_string();
                if !title.is_empty() && title.to_lowercase().contains("youtube") {
                    LAST_YOUTUBE_SEEN_UTC.store(now, Ordering::Relaxed);
                }
                if !class.is_empty() || !title.is_empty() || !rec.address.is_empty() {
                    let info = WindowInfo {
                        address: rec.address,
                        class,
                        initial_class,
                        title,
                        pid: rec.pid,
                    };
                    if is_visible {
                        visible_list.push(info.clone());
                    }
                    list.push(info);
                }
            }
        }

        *VISIBLE_WINDOW_INFO_CACHE.lock() = visible_list;
        *WINDOW_INFO_CACHE.lock() = Some((now_ms, list.clone()));
        list
    }

    /// VISIBLE-COUNT: janelas visíveis na tela (não minimizadas, no workspace da tela, não
    /// totalmente cobertas). Vazia quando o backend não sabe (só o foco conta).
    pub fn get_visible_windows_info() -> Vec<WindowInfo> {
        let _ = Self::get_all_windows_info();
        VISIBLE_WINDOW_INFO_CACHE.lock().clone()
    }

    /// VISIBLE-COUNT: URL/título das janelas de navegador visíveis que não são a do foco.
    pub fn visible_unfocused_browser_ctxs(active: &ActiveWindowDetails) -> Vec<crate::engine::VisibleBrowserCtx> {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;
        let key = format!("{}|{}", active.pid, active.title);
        if let Some((ts, k, list)) = VISIBLE_BROWSER_CTX_CACHE.lock().as_ref() {
            if (now_ms - ts).abs() <= 750 && *k == key {
                return list.clone();
            }
        }
        let visible = Self::get_visible_windows_info();
        if visible.is_empty() {
            *VISIBLE_BROWSER_CTX_CACHE.lock() = Some((now_ms, key, Vec::new()));
            return Vec::new();
        }
        // Sem o arquivo de aba ativa da extensão: ele descreve a aba do FOCO, não desta janela.
        // Histórico/sessões são caros (W: o tick ficava lento) → por título, com validade.
        let mut lazy: Option<(Vec<CachedProfileHistory>, BrowserSearchRoots)> = None;
        let mut title_cache = VISIBLE_TITLE_CTX_CACHE.lock();
        let list = crate::engine::visible_unfocused_browser_ctxs(active, &visible, &mut |d| {
            crate::engine::cached_title_ctx(&mut title_cache, &d.title, now_ms, &mut |_| {
                let (profiles, roots) = lazy.get_or_insert_with(|| {
                    (Self::query_browser_history_profiles_cached(), Self::system_browser_search_roots())
                });
                Self::get_active_browser_context_from_profiles(d, profiles, roots, None)
            })
        });
        drop(title_cache);
        *VISIBLE_BROWSER_CTX_CACHE.lock() = Some((now_ms, key, list.clone()));
        list
    }

    /// Obtém os títulos de todas as janelas abertas no gerenciador de janelas (com cache de 750ms para evitar spawning redundante de processos)
    pub fn get_all_window_titles_lower() -> Vec<String> {
        Self::get_all_windows_info()
            .into_iter()
            .map(|w| w.title.to_lowercase())
            .filter(|t| !t.is_empty())
            .collect()
    }

    fn browser_user_data_roots() -> Vec<std::path::PathBuf> {
        let mut browser_roots = Vec::new();
        if let Ok(home) = std::env::var("HOME") {
            let config_root = std::path::PathBuf::from(home).join(".config");
            if let Ok(entries) = std::fs::read_dir(&config_root) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_dir() {
                        if p.file_name().and_then(|n| n.to_str()) == Some("BraveSoftware") {
                            let brave = p.join("Brave-Browser");
                            if brave.is_dir() {
                                browser_roots.push(brave);
                            }
                        }
                        browser_roots.push(p);
                    }
                }
            }
        }
        #[cfg(target_os = "windows")]
        {
            if let Ok(local) = std::env::var("LOCALAPPDATA") {
                let base = std::path::PathBuf::from(local);
                for rel in [
                    r"Google\Chrome\User Data",
                    r"Google\Chrome Beta\User Data",
                    r"Microsoft\Edge\User Data",
                    r"BraveSoftware\Brave-Browser\User Data",
                    r"Chromium\User Data",
                    r"Vivaldi\User Data",
                ] {
                    let p = base.join(rel);
                    if p.is_dir() {
                        browser_roots.push(p);
                    }
                }
            }
            if let Ok(roaming) = std::env::var("APPDATA") {
                let p = std::path::PathBuf::from(roaming).join(r"Opera Software\Opera Stable");
                if p.is_dir() {
                    browser_roots.push(p);
                }
            }
        }
        browser_roots
    }

    fn firefox_profile_roots() -> Vec<std::path::PathBuf> {
        let mut roots = Vec::new();
        if let Ok(home) = std::env::var("HOME") {
            let h = std::path::PathBuf::from(home);
            for rel in [
                ".mozilla/firefox",
                ".var/app/org.mozilla.firefox/.mozilla/firefox",
                "snap/firefox/common/.mozilla/firefox",
                ".zen",
                ".librewolf",
            ] {
                let p = h.join(rel);
                if p.join("profiles.ini").is_file() {
                    roots.push(p);
                }
            }
        }
        #[cfg(target_os = "windows")]
        {
            if let Ok(roaming) = std::env::var("APPDATA") {
                let base = std::path::PathBuf::from(roaming);
                for rel in [r"Mozilla\Firefox", r"LibreWolf", r"zen"] {
                    let p = base.join(rel);
                    if p.join("profiles.ini").is_file() {
                        roots.push(p);
                    }
                }
            }
        }
        roots
    }

    fn system_browser_search_roots() -> BrowserSearchRoots {
        BrowserSearchRoots {
            chromium_roots: Self::browser_user_data_roots(),
            firefox_roots: Self::firefox_profile_roots(),
        }
    }

    pub(crate) fn sqlite_immutable_uri(path: &std::path::Path) -> String {
        let raw = path.to_string_lossy().replace('\\', "/");
        if raw.starts_with('/') {
            format!("file://{raw}?immutable=1")
        } else {
            format!("file:///{raw}?immutable=1")
        }
    }

    fn infer_browser_family_from_path(path: &std::path::Path) -> Option<&'static str> {
        let lower = path.to_string_lossy().to_ascii_lowercase();
        if lower.contains("edge") {
            Some("edge")
        } else if lower.contains("brave") {
            Some("brave")
        } else if lower.contains("opera") {
            Some("opera")
        } else if lower.contains("vivaldi") {
            Some("vivaldi")
        } else if lower.contains("chromium") {
            Some("chromium")
        } else if lower.contains("chrome") {
            Some("chrome")
        } else if lower.contains("firefox")
            || lower.contains("mozilla")
            || lower.contains("librewolf")
            || lower.contains(".zen")
            || lower.contains("\\zen")
        {
            Some("firefox")
        } else {
            None
        }
    }

    fn push_unique_profile_name(names: &mut Vec<String>, raw: &str) {
        let clean = crate::engine::normalize_browser_title(raw);
        if !clean.is_empty() && !names.iter().any(|existing| existing == &clean) {
            names.push(clean);
        }
    }

    fn chromium_local_state_names(user_data_root: &std::path::Path) -> HashMap<String, String> {
        let mut map = HashMap::new();
        let path = user_data_root.join("Local State");
        let Ok(meta) = path.metadata() else {
            return map;
        };
        if meta.len() > 1_048_576 {
            return map;
        }
        let Ok(raw) = std::fs::read_to_string(&path) else {
            return map;
        };
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
            return map;
        };
        if let Some(info_cache) = val
            .get("profile")
            .and_then(|p| p.get("info_cache"))
            .and_then(|c| c.as_object())
        {
            for (dir_name, entry) in info_cache {
                if let Some(name) = entry.get("name").and_then(|n| n.as_str()) {
                    let clean = name.trim().to_lowercase();
                    if !clean.is_empty() {
                        map.insert(dir_name.to_lowercase(), clean);
                    }
                }
            }
        }
        map
    }

    fn chromium_preferences_profile_name(profile_dir: &std::path::Path) -> Option<String> {
        let path = profile_dir.join("Preferences");
        let meta = path.metadata().ok()?;
        if meta.len() > 1_048_576 {
            return None;
        }
        let raw = std::fs::read_to_string(&path).ok()?;
        let val = serde_json::from_str::<serde_json::Value>(&raw).ok()?;
        let name = val
            .get("profile")
            .and_then(|p| p.get("name"))
            .and_then(|n| n.as_str())?
            .trim()
            .to_lowercase();
        if name.is_empty() {
            None
        } else {
            Some(name)
        }
    }

    fn parse_firefox_profiles_ini(
        root: &std::path::Path,
        content: &str,
    ) -> Vec<(Vec<String>, std::path::PathBuf)> {
        let mut profiles = Vec::new();
        let mut in_profile_section = false;
        let mut cur_name: Option<String> = None;
        let mut cur_path: Option<String> = None;
        let mut cur_relative = true;

        let flush = |profiles: &mut Vec<(Vec<String>, std::path::PathBuf)>,
                     in_section: bool,
                     name: &mut Option<String>,
                     path: &mut Option<String>,
                     is_rel: &mut bool| {
            if in_section {
                if let Some(raw_path) = path.take() {
                    let trimmed = raw_path.trim();
                    if !trimmed.is_empty() {
                        let resolved = if *is_rel {
                            let norm = trimmed.replace('\\', "/");
                            root.join(norm)
                        } else {
                            std::path::PathBuf::from(trimmed)
                        };
                        let mut names = Vec::new();
                        if let Some(n) = name.take() {
                            Self::push_unique_profile_name(&mut names, &n);
                        }
                        if let Some(dir_name) = resolved.file_name().and_then(|s| s.to_str()) {
                            Self::push_unique_profile_name(&mut names, dir_name);
                        }
                        profiles.push((names, resolved));
                    }
                }
            }
            *name = None;
            *path = None;
            *is_rel = true;
        };

        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                flush(
                    &mut profiles,
                    in_profile_section,
                    &mut cur_name,
                    &mut cur_path,
                    &mut cur_relative,
                );
                let sec_lower = line[1..line.len() - 1].trim().to_ascii_lowercase();
                in_profile_section = sec_lower.starts_with("profile");
                continue;
            }
            if !in_profile_section {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                let key = k.trim().to_ascii_lowercase();
                let val = v.trim();
                match key.as_str() {
                    "name" => cur_name = Some(val.to_string()),
                    "path" => cur_path = Some(val.to_string()),
                    "isrelative" => cur_relative = val != "0",
                    _ => {}
                }
            }
        }
        flush(
            &mut profiles,
            in_profile_section,
            &mut cur_name,
            &mut cur_path,
            &mut cur_relative,
        );
        profiles
    }

    fn discover_chromium_profile_dirs(
        chromium_roots: &[std::path::PathBuf],
    ) -> Vec<(Option<&'static str>, Vec<String>, std::path::PathBuf)> {
        let mut out = Vec::new();
        for root in chromium_roots {
            if !root.is_dir() {
                continue;
            }
            let family = Self::infer_browser_family_from_path(root);
            let local_names = Self::chromium_local_state_names(root);

            if root.join("History").is_file() || root.join("Sessions").is_dir() {
                let mut names = Vec::new();
                Self::push_unique_profile_name(&mut names, "default");
                if let Some(pref_name) = Self::chromium_preferences_profile_name(root) {
                    Self::push_unique_profile_name(&mut names, &pref_name);
                }
                out.push((family, names, root.clone()));
            }

            let Ok(entries) = std::fs::read_dir(root) else {
                continue;
            };
            for entry in entries.flatten() {
                let dir = entry.path();
                if !dir.is_dir() {
                    continue;
                }
                if !dir.join("History").is_file() && !dir.join("Sessions").is_dir() {
                    continue;
                }
                let mut names = Vec::new();
                if let Some(dir_name) = dir.file_name().and_then(|n| n.to_str()) {
                    if let Some(ls_name) = local_names.get(&dir_name.to_lowercase()) {
                        Self::push_unique_profile_name(&mut names, ls_name);
                    }
                    if let Some(pref_name) = Self::chromium_preferences_profile_name(&dir) {
                        Self::push_unique_profile_name(&mut names, &pref_name);
                    }
                    if names.is_empty() {
                        Self::push_unique_profile_name(&mut names, dir_name);
                    }
                } else if let Some(pref_name) = Self::chromium_preferences_profile_name(&dir) {
                    Self::push_unique_profile_name(&mut names, &pref_name);
                }
                out.push((family, names, dir));
            }
        }
        out
    }

    fn discover_firefox_profile_dirs(
        firefox_roots: &[std::path::PathBuf],
    ) -> Vec<(Option<&'static str>, Vec<String>, std::path::PathBuf)> {
        let mut out = Vec::new();
        for root in firefox_roots {
            let ini_path = root.join("profiles.ini");
            let Ok(content) = std::fs::read_to_string(&ini_path) else {
                continue;
            };
            for (names, profile_dir) in Self::parse_firefox_profiles_ini(root, &content) {
                if profile_dir.is_dir() {
                    out.push((Some("firefox"), names, profile_dir));
                }
            }
        }
        out
    }

    fn clean_title_for_profile_hint(title_lower: &str) -> String {
        crate::engine::normalize_browser_title(title_lower)
    }

    fn extract_window_profile_hint(title_lower: &str) -> Option<String> {
        let mut s = Self::clean_title_for_profile_hint(title_lower);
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
        const BROWSER_SUFFIXES: &[&str] = &[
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

        loop {
            let before = s.len();
            for suf in PRIVATE_SUFFIXES {
                if let Some(head) = s.strip_suffix(suf) {
                    s = head.trim().to_string();
                }
            }
            for suf in BROWSER_SUFFIXES {
                if let Some(head) = s.strip_suffix(suf) {
                    s = head.trim().to_string();
                }
            }
            if s.len() == before {
                break;
            }
        }

        let mut best: Option<(usize, &str)> = None;
        for sep in [" - ", " — ", " – "] {
            if let Some(idx) = s.rfind(sep) {
                let tail = s[idx + sep.len()..].trim();
                if !tail.is_empty() && best.map_or(true, |(b_idx, _)| idx > b_idx) {
                    best = Some((idx, tail));
                }
            }
        }
        best.map(|(_, tail)| tail.to_string())
    }

    fn profile_match_score(
        profile_names: &[String],
        clean_title_lower: &str,
        profile_hint: Option<&str>,
    ) -> u8 {
        if let Some(hint) = profile_hint {
            if profile_names.iter().any(|n| n == hint) {
                return 2;
            }
        }
        for name in profile_names {
            if name.chars().count() < 3 || name == "default" {
                continue;
            }
            if clean_title_lower.contains(&format!(" - {name} - "))
                || clean_title_lower.contains(&format!(" — {name} — "))
                || clean_title_lower.contains(&format!(" – {name} – "))
                || clean_title_lower.contains(&format!("({name})"))
                || clean_title_lower.contains(&format!("[{name}]"))
            {
                return 1;
            }
        }
        0
    }

    fn read_sqlite_history_rows(db_path: &std::path::Path, is_firefox: bool) -> Vec<(String, String)> {
        let uri = Self::sqlite_immutable_uri(db_path);
        let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
            | rusqlite::OpenFlags::SQLITE_OPEN_URI
            | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let Ok(conn) = rusqlite::Connection::open_with_flags(&uri, flags) else {
            return Vec::new();
        };
        let sql = if is_firefox {
            "SELECT LOWER(url), LOWER(COALESCE(title, '')) FROM moz_places WHERE url IS NOT NULL ORDER BY COALESCE(last_visit_date, 0) DESC LIMIT 50"
        } else {
            "SELECT LOWER(url), LOWER(COALESCE(title, '')) FROM urls WHERE url IS NOT NULL ORDER BY last_visit_time DESC LIMIT 50"
        };
        let Ok(mut stmt) = conn.prepare(sql) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0).unwrap_or_default(),
                r.get::<_, String>(1).unwrap_or_default(),
            ))
        }) else {
            return Vec::new();
        };
        rows.flatten().filter(|item| !item.0.is_empty()).collect()
    }

    fn query_browser_history_profiles_with_roots(
        roots: &BrowserSearchRoots,
    ) -> Vec<CachedProfileHistory> {
        let mut candidates: Vec<(Option<&'static str>, Vec<String>, std::path::PathBuf, bool, SystemTime)> =
            Vec::new();

        for (family, names, dir) in Self::discover_chromium_profile_dirs(&roots.chromium_roots) {
            let h_file = dir.join("History");
            if h_file.is_file() {
                if let Ok(meta) = h_file.metadata() {
                    let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
                    candidates.push((family, names, h_file, false, mtime));
                }
            }
        }
        for (family, names, dir) in Self::discover_firefox_profile_dirs(&roots.firefox_roots) {
            let places = dir.join("places.sqlite");
            if places.is_file() {
                if let Ok(meta) = places.metadata() {
                    let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
                    candidates.push((family, names, places, true, mtime));
                }
            }
        }

        candidates.sort_by(|a, b| b.4.cmp(&a.4));

        let mut out = Vec::new();
        for (browser_family, profile_names, db_path, is_firefox, mtime) in candidates {
            let entries = Self::read_sqlite_history_rows(&db_path, is_firefox);
            if !entries.is_empty() {
                out.push(CachedProfileHistory {
                    browser_family,
                    profile_names,
                    mtime,
                    entries,
                });
            }
        }
        out
    }

    fn query_browser_history_profiles_cached() -> Vec<CachedProfileHistory> {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;

        {
            let cache = BROWSER_HISTORY_CACHE.lock();
            if let Some((ts, ref items)) = *cache {
                if (now_ms - ts).abs() <= 2000 {
                    return items.clone();
                }
            }
        }

        let roots = Self::system_browser_search_roots();
        let profiles = Self::query_browser_history_profiles_with_roots(&roots);
        *BROWSER_HISTORY_CACHE.lock() = Some((now_ms, profiles.clone()));
        profiles
    }

    fn extract_non_ignored_host(url: &str) -> Option<&str> {
        const IGNORED_HOSTS: &[&str] = &[
            "gstatic.com",
            "googleapis.com",
            "accounts.google.com",
            "doubleclick.net",
            "googlesyndication.com",
            "google-analytics.com",
            "127.0.0.1",
            "localhost",
            "clients2.google.com",
            "ogs.google.com",
        ];
        let without_proto = url
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .trim_start_matches("www.");
        let host = without_proto.split('/').next().unwrap_or("");
        if host.is_empty() || IGNORED_HOSTS.iter().any(|ig| host.contains(ig)) {
            None
        } else {
            Some(host)
        }
    }

    fn get_active_browser_context_from_profiles(
        active_details: &ActiveWindowDetails,
        profiles: &[CachedProfileHistory],
        roots: &BrowserSearchRoots,
        active_tab_path: Option<&std::path::Path>,
    ) -> (String, String) {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;

        // Se a janela em foco NÃO for um navegador, não reporta aba ativa em primeiro plano!
        if !active_details.is_browser {
            return (String::new(), String::new());
        }

        // 1. Verifica arquivo em tempo real reportado pela extensão via WebBlockServer
        if let Some(tab_path) = active_tab_path {
            if let Ok(content) = std::fs::read_to_string(tab_path) {
                if let Ok(json) = serde_json::from_str::<serde_json::Value>(&content) {
                    let ts = json.get("timestamp_ms").and_then(|v| v.as_i64()).unwrap_or(0);
                    if (now_ms - ts).abs() <= crate::youtube::ACTIVE_TAB_FRESH_MS {
                        let url = json
                            .get("url")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .to_lowercase();
                        let title = json
                            .get("title")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .to_lowercase();
                        if !url.is_empty() {
                            return (url, title);
                        }
                    }
                }
            }
        }

        let active_window_lower = crate::engine::normalize_browser_title(&active_details.title);
        if active_window_lower.is_empty() {
            return (String::new(), String::new());
        }
        let stripped_page_title = crate::engine::strip_browser_title_suffix(&active_window_lower);
        let clean_title_lower = active_window_lower.clone();
        let profile_hint = Self::extract_window_profile_hint(&active_window_lower);
        let active_family = crate::engine::browser_family_for_window(active_details);

        // 2. Fallback: consulta as URLs recentes em TODOS os perfis (History / places.sqlite),
        // preferindo o perfil cujo nome aparece no título da janela e a família do navegador ativo.
        let mut ranked_indices: Vec<(u8, bool, SystemTime, usize)> = profiles
            .iter()
            .enumerate()
            .map(|(idx, prof)| {
                let score = Self::profile_match_score(
                    &prof.profile_names,
                    &clean_title_lower,
                    profile_hint.as_deref(),
                );
                let family_matches =
                    active_family.is_some() && prof.browser_family == active_family;
                (score, family_matches, prof.mtime, idx)
            })
            .collect();
        ranked_indices.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(b.2.cmp(&a.2)));

        for (_, _, _, idx) in ranked_indices {
            for (h_url, h_title) in &profiles[idx].entries {
                let Some(host) = Self::extract_non_ignored_host(h_url) else {
                    continue;
                };
                let h_title_norm = crate::engine::normalize_browser_title(h_title);
                let title_matches = !h_title_norm.is_empty()
                    && !stripped_page_title.is_empty()
                    && (stripped_page_title == h_title_norm
                        || stripped_page_title.starts_with(&format!("{h_title_norm} - "))
                        || stripped_page_title.starts_with(&format!("{h_title_norm} — "))
                        || (h_title_norm.chars().count() >= 12
                            && stripped_page_title.contains(h_title_norm.as_str())));
                let domain_matches =
                    crate::engine::matches_site_title_strict(host, &active_window_lower);
                if title_matches || domain_matches {
                    return (h_url.clone(), h_title.clone());
                }
            }
        }

        // 3. Fallback: lê os últimos bytes dos arquivos Session_* de todos os perfis (preferindo o perfil do título)
        if let Some(url) =
            Self::read_latest_matching_browser_session_url_with_roots(active_details, &roots.chromium_roots)
        {
            return (url, active_window_lower);
        }

        (String::new(), String::new())
    }

    #[cfg(test)]
    pub(crate) fn get_active_browser_context_with_roots(
        active_details: &ActiveWindowDetails,
        roots: &BrowserSearchRoots,
        active_tab_path: Option<&std::path::Path>,
    ) -> (String, String) {
        if !active_details.is_browser {
            return (String::new(), String::new());
        }
        let profiles = Self::query_browser_history_profiles_with_roots(roots);
        Self::get_active_browser_context_from_profiles(
            active_details,
            &profiles,
            roots,
            active_tab_path,
        )
    }

    /// Consulta de forma ultra-rápida (~2ms) e sem lock (immutable=1) com cache de 2000ms as últimas URLs e títulos do histórico
    pub fn query_recent_browser_history() -> Vec<(String, String)> {
        Self::query_browser_history_profiles_cached()
            .into_iter()
            .flat_map(|p| p.entries)
            .collect()
    }

    /// Obtém a URL e título da aba ativa do navegador via extensão (/tmp/chronos_active_tab.json),
    /// via banco History/places.sqlite (immutable=1) ou via leitura rápida da sessão ativa do navegador.
    pub fn get_active_browser_context(active_details: &ActiveWindowDetails) -> (String, String) {
        if !active_details.is_browser {
            return (String::new(), String::new());
        }
        let profiles = Self::query_browser_history_profiles_cached();
        let roots = Self::system_browser_search_roots();
        let tab_path = WindowInfo::active_tab_file_path();
        Self::get_active_browser_context_from_profiles(
            active_details,
            &profiles,
            &roots,
            Some(&tab_path),
        )
    }

    pub fn get_active_browser_context_str(active_window_lower: &str) -> (String, String) {
        let is_browser = active_window_lower.contains("chrom")
            || active_window_lower.contains("firefox")
            || active_window_lower.contains("brave")
            || active_window_lower.contains("edge")
            || active_window_lower.contains("opera");
        let details = ActiveWindowDetails {
            title: active_window_lower.to_string(),
            is_browser,
            ..Default::default()
        };
        Self::get_active_browser_context(&details)
    }

    pub fn has_active_audio_sink_for_browser_or(app_name: &str) -> bool {
        let Some(text) = Self::read_pactl_sink_inputs_lower() else {
            return false;
        };
        let app_lower = app_name.to_lowercase();
        for block in text.split("sink input #") {
            if block.contains("state: running") {
                if block.contains("chrome")
                    || block.contains("firefox")
                    || block.contains("brave")
                    || block.contains("chromium")
                    || block.contains("spotify")
                    || (!app_lower.is_empty() && block.contains(&app_lower))
                {
                    return true;
                }
            }
        }
        false
    }

    fn read_pactl_sink_inputs_lower() -> Option<String> {
        #[cfg(target_os = "linux")]
        {
            let output = Command::new("pactl").args(["list", "sink-inputs"]).output().ok()?;
            if !output.status.success() {
                return None;
            }
            Some(String::from_utf8_lossy(&output.stdout).to_lowercase())
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }

    fn read_latest_matching_browser_session_url_with_roots(
        active_details: &ActiveWindowDetails,
        chromium_roots: &[std::path::PathBuf],
    ) -> Option<String> {
        use std::io::{Read, Seek, SeekFrom};

        let active_window_lower = crate::engine::normalize_browser_title(&active_details.title);
        let clean_title_lower = active_window_lower.clone();
        let profile_hint = Self::extract_window_profile_hint(&active_window_lower);
        let active_family = crate::engine::browser_family_for_window(active_details);

        let mut session_files: Vec<(u8, bool, SystemTime, std::path::PathBuf)> = Vec::new();

        for (family, names, dir) in Self::discover_chromium_profile_dirs(chromium_roots) {
            let sess_dir = dir.join("Sessions");
            if !sess_dir.is_dir() {
                continue;
            }
            let score = Self::profile_match_score(
                &names,
                &clean_title_lower,
                profile_hint.as_deref(),
            );
            let family_matches = active_family.is_some() && family == active_family;
            if let Ok(s_entries) = std::fs::read_dir(&sess_dir) {
                for s_entry in s_entries.flatten() {
                    let sp = s_entry.path();
                    if let Some(fname) = sp.file_name().and_then(|f| f.to_str()) {
                        if fname.starts_with("Session_") {
                            if let Ok(meta) = sp.metadata() {
                                let modified = meta.modified().unwrap_or(UNIX_EPOCH);
                                session_files.push((score, family_matches, modified, sp));
                            }
                        }
                    }
                }
            }
        }

        session_files.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(b.2.cmp(&a.2)));

        for (_, _, _, session_path) in session_files.into_iter().take(16) {
            let Ok(mut file) = std::fs::File::open(&session_path) else {
                continue;
            };
            let Ok(meta) = file.metadata() else {
                continue;
            };
            let len = meta.len();
            let read_size = len.min(32768);
            let _ = file.seek(SeekFrom::End(-(read_size as i64)));
            let mut buf = Vec::with_capacity(read_size as usize);
            if file.read_to_end(&mut buf).is_err() {
                continue;
            }

            // Extrai sequências ASCII que começam com http:// ou https://
            let mut urls = Vec::new();
            let mut i = 0;
            while i + 8 < buf.len() {
                if &buf[i..i + 7] == b"http://" || &buf[i..i + 8] == b"https://" {
                    let start = i;
                    while i < buf.len() {
                        let b = buf[i];
                        if b.is_ascii_graphic()
                            && b != b'"'
                            && b != b'\''
                            && b != b'<'
                            && b != b'>'
                            && b != b'\\'
                            && b != b')'
                        {
                            i += 1;
                        } else {
                            break;
                        }
                    }
                    if let Ok(s) = std::str::from_utf8(&buf[start..i]) {
                        urls.push(s.to_lowercase());
                    }
                } else {
                    i += 1;
                }
            }

            // Percorre de trás para frente (URL mais recente primeiro)
            for u in urls.into_iter().rev() {
                let Some(host) = Self::extract_non_ignored_host(&u) else {
                    continue;
                };
                // Confirma que a janela em foco corresponde ao site aberto na sessão
                if crate::engine::matches_site_title_strict(host, &active_window_lower) {
                    return Some(u);
                }
            }
        }

        None
    }

    #[cfg(target_os = "linux")]
    fn fetch_playerctl_playing_lines() -> Vec<Vec<String>> {
        let output = match Command::new("playerctl")
            .args([
                "-a",
                "metadata",
                "--format",
                "{{status}}|||{{playerName}}|||{{title}}|||{{xesam:url}}|||{{mpris:artUrl}}",
            ])
            .output()
        {
            Ok(o) if o.status.success() => o,
            _ => return Vec::new(),
        };

        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut lines = Vec::new();
        for line in stdout.lines() {
            let parts: Vec<String> = line.split("|||").map(|s| s.to_string()).collect();
            if parts.is_empty() {
                continue;
            }
            if parts[0].trim().eq_ignore_ascii_case("playing") {
                lines.push(parts);
            }
        }
        lines
    }

    fn fetch_playing_media_lines() -> Vec<Vec<String>> {
        #[cfg(target_os = "linux")]
        {
            Self::fetch_playerctl_playing_lines()
        }
        #[cfg(target_os = "windows")]
        {
            crate::platform::windows::fetch_smtc_playing_lines()
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            Vec::new()
        }
    }

    fn extract_domain_root(host: &str) -> String {
        let labels: Vec<&str> = host.split('.').collect();
        let candidate = match labels.first().copied() {
            Some("www" | "open" | "web" | "m" | "mobile" | "old" | "music") if labels.len() >= 3 => {
                labels[1]
            }
            Some(first) => first,
            None => "",
        };
        if candidate.len() >= 3 {
            candidate.to_string()
        } else {
            String::new()
        }
    }

    fn media_pattern_keys(pat: &str) -> Vec<(String, String)> {
        if let Some(webapp) = parse_webapp_identity(pat) {
            let mut keys = Vec::new();
            if let Some(host) = webapp.host {
                let domain_root = Self::extract_domain_root(&host);
                keys.push((host, domain_root));
            }
            if let Some(wm) = webapp.wm_class {
                if wm.len() >= 3 {
                    keys.push((wm, String::new()));
                }
            }
            return keys;
        }
        let p_clean = pat
            .trim()
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .trim_start_matches("www.")
            .trim_end_matches('/')
            .to_lowercase();
        if p_clean.chars().count() < 3 {
            return Vec::new();
        }
        let domain_root = if p_clean.contains('.') && !p_clean.contains('/') {
            Self::extract_domain_root(&p_clean)
        } else {
            String::new()
        };
        vec![(p_clean, domain_root)]
    }

    pub(crate) fn match_media_with_snapshots(
        patterns: &[String],
        now_ms: i64,
        active_tab_json: Option<&str>,
        playing_lines: &[Vec<String>],
        all_windows: &[WindowInfo],
        history_entries: &[(String, String)],
        pactl_sink_inputs_lower: Option<&str>,
    ) -> (bool, Option<String>) {
        if patterns.is_empty() {
            return (false, None);
        }
        let now = now_ms / 1000;
        let parsed_tab = active_tab_json.and_then(|c| serde_json::from_str::<serde_json::Value>(c).ok());

        // 1. Verifica se a extensão web detectou uma aba emitindo áudio em segundo plano ou primeiro plano
        if let Some(ref json) = parsed_tab {
            let ts = json
                .get("audible_timestamp_ms")
                .or_else(|| json.get("timestamp_ms"))
                .and_then(|v| v.as_i64())
                .unwrap_or(0);
            if (now_ms - ts).abs() <= crate::youtube::AUDIBLE_TAB_FRESH_MS {
                let a_url = json.get("audible_url").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
                let a_title = json.get("audible_title").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
                if !a_url.is_empty() || !a_title.is_empty() {
                    for pat in patterns {
                        let is_domain_pat = crate::engine::is_site_domain_pattern(pat);
                        if is_domain_pat {
                            if crate::engine::matches_site_or_keyword(pat, "", &a_url, &a_title) {
                                let label = if !a_title.is_empty() { a_title } else { a_url };
                                return (true, Some(label));
                            }
                            continue;
                        }
                        for (p_clean, domain_root) in Self::media_pattern_keys(pat) {
                            let matches_url = !a_url.is_empty()
                                && (a_url.contains(&p_clean)
                                    || (!domain_root.is_empty() && a_url.contains(&domain_root)));
                            let matches_title = !a_title.is_empty()
                                && (a_title.contains(&p_clean)
                                    || (!domain_root.is_empty() && a_title.contains(&domain_root)));
                            if matches_url || matches_title {
                                if p_clean.contains("youtube") || domain_root == "youtube" {
                                    LAST_YOUTUBE_SEEN_UTC.store(now, Ordering::Relaxed);
                                }
                                let label = if !a_title.is_empty() { a_title } else { a_url };
                                return (true, Some(label));
                            }
                        }
                    }
                }
            }
        }

        // 2. Consulta instâncias do playerctl (MPRIS2 no Linux) / SMTC (Windows)
        if !playing_lines.is_empty() {
            let browser_window_titles: Vec<String> = all_windows
                .iter()
                .filter(|w| w.is_browser())
                .map(|w| w.title.to_lowercase())
                .filter(|t| !t.is_empty())
                .collect();

            let mut ext_audible_contexts = Vec::new();
            if let Some(ref json) = parsed_tab {
                let audible_ts = json.get("audible_timestamp_ms").and_then(|v| v.as_i64()).unwrap_or(0);
                let focus_ts = json.get("timestamp_ms").and_then(|v| v.as_i64()).unwrap_or(0);
                let has_explicit_audible = ["audible_url", "audible_title"].iter().any(|k| {
                    json.get(*k).and_then(|v| v.as_str()).is_some_and(|s| !s.trim().is_empty())
                });
                let keys: &[&str] = if has_explicit_audible && (now_ms - audible_ts).abs() <= crate::youtube::AUDIBLE_TAB_FRESH_MS {
                    &["audible_url", "audible_title"]
                } else if !has_explicit_audible && (now_ms - focus_ts).abs() <= crate::youtube::AUDIBLE_TAB_FRESH_MS {
                    &["url", "title"]
                } else {
                    &[]
                };
                for key in keys {
                    if let Some(val) = json.get(*key).and_then(|v| v.as_str()) {
                        let lower = val.trim().to_lowercase();
                        if !lower.is_empty() {
                            ext_audible_contexts.push(lower);
                        }
                    }
                }
            }

            for parts in playing_lines {
                let player_name = if parts.len() > 1 { parts[1].trim() } else { "" };
                let title = if parts.len() > 2 && !parts[2].trim().is_empty() {
                    parts[2].trim()
                } else {
                    "Mídia em Execução"
                };
                let url = if parts.len() > 3 { parts[3].trim().to_lowercase() } else { String::new() };
                let art_url = if parts.len() > 4 { parts[4].trim().to_lowercase() } else { String::new() };

                let title_lower = title.to_lowercase();
                let p_lower = player_name.to_lowercase();
                let is_browser = p_lower.contains("chrom")
                    || p_lower.contains("brave")
                    || p_lower.contains("firefox")
                    || p_lower.contains("edge")
                    || p_lower.contains("opera")
                    || p_lower.contains("vivaldi")
                    || p_lower.contains("zen")
                    || p_lower.contains("waterfox")
                    || p_lower.contains("librewolf");

                let mut candidate_texts = vec![
                    title_lower.clone(),
                    url.clone(),
                    art_url.clone(),
                    p_lower.clone(),
                ];
                let mut matched_browser_windows: Vec<String> = Vec::new();

                if title_lower.len() >= 3 && title_lower != "mídia em execução" {
                    let title_prefix: String = title_lower.chars().take(24).collect();
                    for win_t in &browser_window_titles {
                        if win_t.contains(&title_lower)
                            || (title_prefix.len() >= 6 && win_t.contains(&title_prefix))
                        {
                            matched_browser_windows.push(win_t.clone());
                        }
                    }
                    for (h_url, h_title) in history_entries {
                        if !h_title.is_empty()
                            && (h_title.contains(&title_lower)
                                || (h_title.len() >= 4 && title_lower.contains(h_title))
                                || (title_prefix.len() >= 6 && h_title.contains(&title_prefix)))
                        {
                            candidate_texts.push(h_url.clone());
                            candidate_texts.push(h_title.clone());
                        }
                    }
                }

                if is_browser {
                    for ext_ctx in &ext_audible_contexts {
                        candidate_texts.push(ext_ctx.clone());
                    }
                }

                for pat in patterns {
                    let is_domain_pat = crate::engine::is_site_domain_pattern(pat);
                    for (p_clean, domain_root) in Self::media_pattern_keys(pat) {
                        // A. Verifica nos contextos enriquecidos da faixa em reprodução
                        let matched_enriched = candidate_texts.iter().any(|ctx| {
                            if ctx.is_empty() {
                                return false;
                            }
                            if ctx.contains(&p_clean) {
                                return true;
                            }
                            if domain_root.len() >= 3 && ctx.contains(&domain_root) {
                                return true;
                            }
                            false
                        }) || matched_browser_windows.iter().any(|win_t| {
                            if is_domain_pat {
                                crate::engine::matches_site_title_strict(pat, win_t)
                            } else {
                                win_t.contains(&p_clean)
                                    || (domain_root.len() >= 3 && win_t.contains(&domain_root))
                            }
                        });

                        if matched_enriched {
                            if p_clean.contains("youtube") || domain_root == "youtube" {
                                LAST_YOUTUBE_SEEN_UTC.store(now, Ordering::Relaxed);
                            }
                            return (true, Some(title.to_string()));
                        }

                        // B. Se for um navegador tocando áudio e houver uma janela de NAVEGADOR aberta com o site bloqueado
                        if is_browser {
                            let window_has_site = browser_window_titles.iter().any(|win_t| {
                                if is_domain_pat {
                                    crate::engine::matches_site_title_strict(pat, win_t)
                                } else {
                                    win_t.contains(&p_clean)
                                        || (domain_root.len() >= 3 && win_t.contains(&domain_root))
                                }
                            });
                            if window_has_site {
                                return (true, Some(title.to_string()));
                            }

                            // C. Verificação de thumbnail/metadados reais do YouTube na faixa atual
                            if (p_clean.contains("youtube") || domain_root == "youtube")
                                && (art_url.contains("ytimg") || art_url.contains("googlevideo"))
                            {
                                LAST_YOUTUBE_SEEN_UTC.store(now, Ordering::Relaxed);
                                return (true, Some(title.to_string()));
                            }
                        }
                    }
                }
            }
        }

        // 3. Fallback PulseAudio / PipeWire: verifica se há áudio saindo ativamente de navegador (com janela de navegador correspondente) ou do próprio app
        if let Some(sink_text) = pactl_sink_inputs_lower {
            let browser_window_titles: Vec<String> = all_windows
                .iter()
                .filter(|w| w.is_browser())
                .map(|w| w.title.to_lowercase())
                .filter(|t| !t.is_empty())
                .collect();

            for block in sink_text.split("sink input #") {
                if !block.contains("state: running") {
                    continue;
                }
                let block_is_browser = block.contains("chrome")
                    || block.contains("firefox")
                    || block.contains("brave")
                    || block.contains("chromium");

                for pat in patterns {
                    for (p_clean, domain_root) in Self::media_pattern_keys(pat) {
                        if block.contains(&p_clean) {
                            return (true, Some(format!("Áudio em reprodução: {}", pat)));
                        }
                        if block_is_browser {
                            let matches_browser_win = browser_window_titles.iter().any(|w| {
                                w.contains(&p_clean)
                                    || (domain_root.len() >= 3 && w.contains(&domain_root))
                            });
                            if matches_browser_win {
                                return (true, Some(format!("Áudio em reprodução: {}", pat)));
                            }
                        }
                    }
                }
            }
        }

        (false, None)
    }

    pub fn is_media_playing_for_patterns(patterns: &[String]) -> (bool, Option<String>) {
        if patterns.is_empty() {
            return (false, None);
        }

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let now_ms = now * 1000;
        let active_tab_json = std::fs::read_to_string(WindowInfo::active_tab_file_path()).ok();

        // Short-circuit via extension audible tab before spawning playerctl/pactl/SMTC.
        let quick = Self::match_media_with_snapshots(
            patterns,
            now_ms,
            active_tab_json.as_deref(),
            &[],
            &[],
            &[],
            None,
        );
        if quick.0 {
            return quick;
        }

        let playing_lines: Vec<Vec<String>> = {
            let mut cache = PLAYERCTL_CACHE.lock();
            if let Some((ts, ref cached)) = *cache {
                if (now_ms - ts).abs() <= 750 {
                    cached.clone()
                } else {
                    let fresh = Self::fetch_playing_media_lines();
                    *cache = Some((now_ms, fresh.clone()));
                    fresh
                }
            } else {
                let fresh = Self::fetch_playing_media_lines();
                *cache = Some((now_ms, fresh.clone()));
                fresh
            }
        };

        let all_windows = if !playing_lines.is_empty() {
            Self::get_all_windows_info()
        } else {
            Vec::new()
        };
        let history_entries = if !playing_lines.is_empty() {
            Self::query_recent_browser_history()
        } else {
            Vec::new()
        };

        let mpris_hit = Self::match_media_with_snapshots(
            patterns,
            now_ms,
            active_tab_json.as_deref(),
            &playing_lines,
            &all_windows,
            &history_entries,
            None,
        );
        if mpris_hit.0 {
            return mpris_hit;
        }

        let pactl_text = Self::read_pactl_sink_inputs_lower();
        if pactl_text.is_some() {
            let windows_for_pactl = if all_windows.is_empty() {
                Self::get_all_windows_info()
            } else {
                all_windows
            };
            return Self::match_media_with_snapshots(
                patterns,
                now_ms,
                None,
                &[],
                &windows_for_pactl,
                &[],
                pactl_text.as_deref(),
            );
        }

        (false, None)
    }

    /// Fecha uma janela pelo título, classe ou endereço de forma limpa
    pub fn close_window_by_title(title: &str) {
        let aw = crate::platform::current().active_window();
        let all = Self::get_all_windows_info();
        Self::close_window_by_title_with(title, aw, &all);
    }

    pub(crate) fn close_window_by_title_with(
        title: &str,
        aw: &dyn crate::platform::ActiveWindow,
        windows: &[WindowInfo],
    ) {
        let t_clean = title.trim();
        if t_clean.is_empty()
            || crate::self_guard::is_chronos_app_target(t_clean)
            || crate::self_guard::is_chronos_block_page_title(t_clean)
        {
            return;
        }
        let target_lower = t_clean.to_lowercase();
        let (reason, caller) = crate::engine::current_close_debug_context(
            "fechar_janela_por_titulo",
            "detector::close_window_by_title",
        );

        let mut closed_any = false;
        for win in windows {
            if win.pid == std::process::id()
                || crate::self_guard::is_chronos_window(&win.class, &win.initial_class)
                || crate::self_guard::is_chronos_block_page_title(&win.title)
                || win.is_browser()
            {
                continue;
            }
            if win.title.trim().to_lowercase() == target_lower {
                if !win.address.is_empty() {
                    if crate::engine::close_window_by_address_logged(
                        aw,
                        &win.address,
                        &reason,
                        &caller,
                    )
                    .is_ok()
                    {
                        closed_any = true;
                    }
                } else if win.pid > 0 && !is_application_frame_host_window(win) {
                    if crate::engine::close_window_by_pid_logged(aw, win.pid, &reason, &caller)
                        .is_ok()
                    {
                        closed_any = true;
                    }
                }
            }
        }

        if !closed_any {
            let _ = crate::engine::close_window_by_title_logged(aw, t_clean, &reason, &caller);
        }
    }

    /// Otimizado para execução única: delega ao detector enriquecido por padrões
    pub fn is_media_playing_in_background(target: &str) -> (bool, Option<String>) {
        Self::is_media_playing_for_patterns(&[target.to_string()])
    }

    pub fn close_game_window_only(game_name: &str, steam_app_id: Option<i64>) {
        let aw = crate::platform::current().active_window();
        let (reason, caller) = crate::engine::current_close_debug_context(
            "fechar_janela_jogo",
            "detector::close_game_window_only",
        );
        for win in Self::get_all_windows_info() {
            if !win.matches_game_window(game_name, steam_app_id) {
                continue;
            }
            if !win.address.is_empty() {
                let _ = crate::engine::close_window_by_address_logged(
                    aw,
                    &win.address,
                    &reason,
                    &caller,
                );
            } else if win.pid > 0 {
                let _ = crate::engine::close_window_by_pid_logged(aw, win.pid, &reason, &caller);
            } else if !win.title.trim().is_empty() {
                let _ = crate::engine::close_window_by_title_logged(
                    aw,
                    win.title.trim(),
                    &reason,
                    &caller,
                );
            }
        }
    }

    pub fn pause_background_media(_target: &str) {
        #[cfg(target_os = "linux")]
        {
            let _ = Command::new("playerctl")
                .args(["-a", "pause"])
                .output();

            for p in &["chromium", "brave", "firefox", "chrome"] {
                let _ = Command::new("playerctl")
                    .args(["-p", p, "pause"])
                    .output();
            }
        }
        #[cfg(target_os = "windows")]
        {
            crate::platform::windows::pause_smtc_playing_sessions();
        }
    }
}

#[cfg(test)]
mod tests {
    // W-COUNT-SLOW: várias perguntas "está rodando?" no mesmo tick = 1 enumeração; depois do TTL enumera de novo.
    #[cfg(not(target_os = "android"))]
    #[test]
    fn wcs_running_check_refreshes_once_per_ttl() {
        use super::{ActivityDetector, RUNNING_REFRESH_TTL};
        let mut d = ActivityDetector::new();
        let t0 = std::time::Instant::now();
        d.refresh_processes_for_running_check(t0);
        d.refresh_processes_for_running_check(t0 + std::time::Duration::from_millis(10));
        d.refresh_processes_for_running_check(t0 + RUNNING_REFRESH_TTL - std::time::Duration::from_millis(1));
        assert_eq!(d.running_refresh_count, 1);
        d.refresh_processes_for_running_check(t0 + RUNNING_REFRESH_TTL);
        assert_eq!(d.running_refresh_count, 2);
        // relógio voltando (Instant não volta, mas a conta não pode estourar): pergunta "antes" da última = reaproveita
        d.refresh_processes_for_running_check(t0);
        assert_eq!(d.running_refresh_count, 2);
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn wcs_is_process_running_still_finds_new_process_after_ttl() {
        use super::ActivityDetector;
        let mut d = ActivityDetector::new();
        assert!(!d.is_process_running("chronos-wcs-nao-existe-xyz"));
        #[cfg(windows)]
        let (prog, args): (&str, &[&str]) = ("ping", &["-n", "6", "127.0.0.1"]);
        #[cfg(not(windows))]
        let (prog, args): (&str, &[&str]) = ("sleep", &["5"]);
        let mut child = std::process::Command::new(prog)
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(super::RUNNING_REFRESH_TTL + std::time::Duration::from_millis(50));
        let found = d.is_process_running(prog);
        let _ = child.kill();
        let _ = child.wait();
        assert!(found, "depois do TTL a lista é nova e acha o processo recém-aberto");
    }

    #[test]
    fn quarantine_key_is_stable_across_random_dirs() {
        use super::quarantine_key;
        assert_eq!(
            quarantine_key("/tmp/.mount_Obsid4xK9q/obsidian"),
            quarantine_key("/tmp/.mount_ObsidZZ7a1b/obsidian")
        );
        assert_eq!(quarantine_key("/tmp/tmpa8f3k2x9/run.bin"), quarantine_key("/tmp/tmpq0q0q0q0/run.bin"));
        assert_eq!(
            quarantine_key("/home/u/Downloads/game-v1.2/Game.x86_64"),
            "/home/u/Downloads/game-v1.2/Game.x86_64"
        );
        assert_ne!(quarantine_key("/tmp/a/one"), quarantine_key("/tmp/a/two"));
    }

    #[test]
    fn browser_titles_do_not_match_apps() {
        use super::WindowInfo;
        let w = |class: &str, title: &str| WindowInfo {
            class: class.into(),
            initial_class: class.into(),
            title: title.into(),
            ..Default::default()
        };
        assert!(!w("google-chrome", "youtube - Pesquisa Google").matches_app("Youtube", "youtube"));
        assert!(!w("firefox", "YouTube - Mozilla Firefox").matches_app("Youtube", "youtube"));
        assert!(w("chrome-youtube.com__-Default", "YouTube").matches_app("Youtube", "youtube"), "web-app by class");
        assert!(w("youtube-music", "Youtube Music").matches_app("Youtube Music", "youtube-music"));
        assert!(w("org.gnome.Nautilus", "youtube - Files").matches_app("Youtube", "youtube"), "non-browser titles still count");
    }

    #[test]
    fn process_identity_ignores_arguments() {
        use super::process_identity_matches as m;
        assert!(m("youtube", "youtube", "/usr/bin/youtube"));
        assert!(!m("youtube", "nvim", "/usr/bin/nvim"), "editing youtube.rs is not YouTube");
        assert!(!m("youtube", "node", "/usr/bin/node"));
        assert!(!m("steam", "steamwebhelper", "/home/u/.steam/steamwebhelper"));
        assert!(m("discord", "discord", "/opt/discord/discord"));
        assert!(m("heroicgameslauncher", "heroicgameslaun", "/opt/Heroic/heroic"));
        assert!(m("code", "electron", "/usr/bin/code"), "exe basename counts");
        assert!(!m("", "anything", "/x"));
    }

    use super::*;

    #[test]
    fn steam_client_window_does_not_match_steam_game() {
        let steam_client = WindowInfo {
            address: "0x1".to_string(),
            class: "steam".to_string(),
            initial_class: "steam".to_string(),
            title: "Steam".to_string(),
            pid: 1001,
        };
        assert!(!steam_client.matches_game_window("Counter-Strike 2", Some(730)));
        assert!(!steam_client.matches_game_window("Elden Ring", None));

        // Mesmo quando a aba da loja do cliente Steam exibe o título do jogo, class == "steam"
        // não deve contar tempo como se o jogo estivesse sendo jogado.
        let steam_store_page = WindowInfo {
            address: "0x2".to_string(),
            class: "steam".to_string(),
            initial_class: "steam".to_string(),
            title: "Counter-Strike 2 on Steam".to_string(),
            pid: 1001,
        };
        assert!(!steam_store_page.matches_game_window("Counter-Strike 2", Some(730)));

        // Já a janela real do jogo (`steam_app_730` ou binário próprio) DEVE dar match.
        let game_win = WindowInfo {
            address: "0x3".to_string(),
            class: "steam_app_730".to_string(),
            initial_class: "steam_app_730".to_string(),
            title: "Counter-Strike 2".to_string(),
            pid: 2002,
        };
        assert!(game_win.matches_game_window("Counter-Strike 2", Some(730)));

        let proton_win = WindowInfo {
            address: "0x4".to_string(),
            class: "eldenring.exe".to_string(),
            initial_class: "steam_app_1245620".to_string(),
            title: "ELDEN RING".to_string(),
            pid: 2003,
        };
        assert!(proton_win.matches_game_window("Elden Ring", Some(1245620)));
        assert!(proton_win.matches_game_window("Elden Ring", None));

        // Vídeo no navegador com o nome do jogo NÃO conta como jogo desktop aberto
        let browser_win = WindowInfo {
            address: "0x5".to_string(),
            class: "google-chrome".to_string(),
            initial_class: "google-chrome".to_string(),
            title: "Counter-Strike 2 - YouTube".to_string(),
            pid: 3001,
        };
        assert!(!browser_win.matches_game_window("Counter-Strike 2", Some(730)));
    }

    #[test]
    fn extract_basename_ignores_launcher_uris() {
        assert_eq!(extract_binary_basename("steam://rungameid/730"), "");
        assert_eq!(extract_binary_basename("heroic://launch/123"), "");
        assert_eq!(extract_binary_basename("/usr/bin/steam"), "steam");
    }

    #[test]
    fn appid_token_matching_respects_boundaries_and_ignores_webhelper() {
        assert!(is_generic_launcher_token("com.valvesoftware.Steam"));
        assert!(is_generic_launcher_token("steam.exe"));

        // Prefix collision protection: AppId=730 must NOT match 73
        assert!(!process_matches_steam_appid(
            "reaper",
            "/usr/bin/reaper",
            "reaper steamlaunch appid=730 -- game",
            73
        ));
        assert!(process_matches_steam_appid(
            "reaper",
            "/usr/bin/reaper",
            "reaper steamlaunch appid=730 -- game",
            730
        ));

        // steamwebhelper/browser carrying an AppId URL must NOT trigger running game detection
        assert!(!process_matches_steam_appid(
            "steamwebhelper",
            "/home/u/.local/share/Steam/ubuntu12_64/steamwebhelper",
            "steamwebhelper --url=https://store.steampowered.com/app/730 appid=730",
            730
        ));
        assert!(!process_matches_steam_appid(
            "steam",
            "/usr/bin/steam",
            "steam steam_app_730",
            730
        ));
    }

    #[test]
    fn lutris_env_and_windows_exec_matching() {
        let env = read_process_environ_from_bytes(
            b"WINEPREFIX=/home/u/Games/isaac-pfx\0UMU_ID=umu-250900\0LUTRIS_GAME_UUID=isaac-1\0",
        );
        assert_eq!(extract_steam_appid_from_env(&env), Some(250900));
        assert!(process_matches_steam_appid_with_env(
            "wine64-preloader",
            "/usr/bin/wine64-preloader",
            r"Z:\home\u\Games\Isaac\isaac-ng.exe",
            &env,
            250900
        ));
        assert!(!process_matches_steam_appid_with_env(
            "python3",
            "/usr/bin/python3",
            "/usr/bin/python3 /usr/bin/lutris",
            &env,
            250900
        ));

        let shortcut_env = read_process_environ_from_bytes(b"UMU_ID=umu-3000000123\0SteamAppId=0\0");
        assert_eq!(extract_steam_appid_from_env(&shortcut_env), None);

        assert!(is_lutris_client_process("lutris", "lutris"));
        assert!(is_lutris_client_process("net.lutris.lutris", "net.lutris.lutris"));
        assert!(is_lutris_client_process("python3", "/usr/bin/python3 /usr/bin/lutris"));
        assert!(!is_lutris_client_process("python3", "/usr/bin/python3 /usr/bin/umu-run"));

        assert!(exec_matches_process(
            r"C:\Games\Isaac\isaac-ng.exe",
            "isaac-ng.exe",
            "/usr/bin/wine64-preloader",
            r"C:\Games\Isaac\isaac-ng.exe --windowed"
        ));
        // 15-byte `/proc/<pid>/comm` truncation
        assert!(exec_matches_process(
            "/opt/games/TheBindingOfIsaacRebirth.x86_64",
            "thebindingofisa",
            "",
            ""
        ));
        assert!(!exec_matches_process("/usr/bin/wine64", "wine64", "/usr/bin/wine64", ""));
    }

    #[test]
    fn webapp_identity_parsing_and_window_matching() {
        assert_eq!(extract_binary_basename("webapp://discord.com/channels/@me"), "");
        assert_eq!(extract_binary_basename("omarchy-launch-webapp https://discord.com/channels/@me"), "");
        assert_eq!(extract_binary_basename("omarchy-launch-webapp"), "");
        assert_eq!(extract_binary_basename("/usr/bin/chromium --app=https://discord.com/channels/@me"), "");
        assert_eq!(extract_binary_basename("google-chrome --app-id=abc123"), "");
        assert_eq!(extract_binary_basename("chrome-discord.com__channels_@me-Default"), "");
        assert_eq!(extract_binary_basename("chromium"), "chromium");

        let parsed = parse_webapp_identity("webapp://discord.com/channels/@me").unwrap();
        assert_eq!(parsed.host.as_deref(), Some("discord.com"));
        assert_eq!(parsed.wm_class, None);

        let custom = parse_webapp_identity("webapp://custom.chat/#wmclass=WebApp-Discord123").unwrap();
        assert_eq!(custom.host.as_deref(), Some("custom.chat"));
        assert_eq!(custom.wm_class.as_deref(), Some("webapp-discord123"));

        let w = |class: &str, title: &str| WindowInfo {
            class: class.into(),
            initial_class: class.into(),
            title: title.into(),
            ..Default::default()
        };

        let webapp_exec = "webapp://discord.com/channels/@me";
        assert!(w("chrome-discord.com__channels_@me-Default", "Discord").matches_app("Discord", webapp_exec));
        assert!(w("brave-discord.com__channels_@me-Profile_1", "Discord").matches_app("Discord", webapp_exec));
        assert!(!w("chromium", "New Tab - Chromium").matches_app("Discord", webapp_exec));
        assert!(!w("google-chrome", "Discord - Google Chrome").matches_app("Discord", webapp_exec));
        assert!(!w("firefox", "Discord - Mozilla Firefox").matches_app("Discord", webapp_exec));
        assert!(!w("foot", "nvim discord.rs").matches_app("Discord", webapp_exec));
        assert!(!w("chrome-youtube.com__-Default", "YouTube").matches_app("Discord", webapp_exec));

        // Legacy un-normalized browser --app / omarchy-launch-webapp targets must also never match a plain browser.
        assert!(!w("chromium", "Google - Chromium").matches_app("Discord", "/usr/bin/chromium --app=https://discord.com/channels/@me"));
        assert!(!w("google-chrome", "Google - Google Chrome").matches_app("Discord", "omarchy-launch-webapp"));
        assert!(w("chrome-discord.com__channels_@me-Default", "Discord").matches_app("Discord", "omarchy-launch-webapp"));

        // Single-char app name ("X") must not substring-match unrelated window classes/titles.
        assert!(!w("firefox", "index - Mozilla Firefox").matches_app("X", "x"));
        assert!(!w("Alacritty", "tmux").matches_app("X", "x"));
    }

    #[test]
    fn media_without_discord_does_not_falsely_detect_discord() {
        let now_ms = 1_700_000_000_000i64;
        let tab_json = serde_json::json!({
            "timestamp_ms": now_ms,
            "url": "https://discord.com/channels/@me",
            "title": "Discord",
            "audible_timestamp_ms": now_ms,
            "audible_url": "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "audible_title": "Lofi Beats - YouTube"
        })
        .to_string();

        let playing = vec![
            vec![
                "Playing".to_string(),
                "chromium".to_string(),
                "Lofi Beats".to_string(),
                "".to_string(),
                "https://i.ytimg.com/vi/123/hqdefault.jpg".to_string(),
            ],
            vec![
                "Playing".to_string(),
                "spotify".to_string(),
                "Night Drive".to_string(),
                "".to_string(),
                "".to_string(),
            ],
        ];
        let windows = vec![
            WindowInfo {
                class: "chromium".into(),
                initial_class: "chromium".into(),
                title: "Lofi Beats - YouTube - Chromium".into(),
                pid: 100,
                ..Default::default()
            },
            WindowInfo {
                class: "foot".into(),
                initial_class: "foot".into(),
                title: "discord - nvim".into(),
                pid: 200,
                ..Default::default()
            },
        ];
        let pactl = "\
Sink Input #1
\tState: RUNNING
\tapplication.name = \"Chromium\"
Sink Input #2
\tState: RUNNING
\tapplication.name = \"Spotify\"
";
        let discord_patterns = vec![
            "Discord".to_string(),
            "webapp://discord.com/channels/@me".to_string(),
            "omarchy-launch-webapp".to_string(),
            "/usr/bin/chromium --app=https://discord.com/channels/@me".to_string(),
        ];

        assert_eq!(
            ActivityDetector::match_media_with_snapshots(
                &discord_patterns,
                now_ms,
                Some(&tab_json),
                &playing,
                &windows,
                &[],
                Some(pactl),
            ),
            (false, None),
            "YouTube/Spotify audio + terminal titled 'discord - nvim' must NOT falsely trigger Discord media"
        );

        // When Discord actually emits audio in the browser extension report, it IS detected.
        let discord_audible = serde_json::json!({
            "audible_timestamp_ms": now_ms,
            "audible_url": "https://discord.com/channels/@me",
            "audible_title": "Voice Connected - Discord"
        })
        .to_string();
        let hit = ActivityDetector::match_media_with_snapshots(
            &["webapp://discord.com/channels/@me".to_string()],
            now_ms,
            Some(&discord_audible),
            &[],
            &[],
            &[],
            None,
        );
        assert!(hit.0, "actual Discord audible tab should be detected: {hit:?}");
    }

    #[test]
    fn windows_exe_basename_and_process_identity_match_without_extension_mismatch() {
        assert_eq!(extract_binary_basename("Discord.exe"), "discord");
        assert_eq!(
            extract_binary_basename(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
            "chrome"
        );
        assert_eq!(
            extract_binary_basename(r#""C:\Program Files\VideoLAN\VLC\vlc.exe" --started-from-file"#),
            "vlc"
        );

        use super::process_identity_matches as m;
        assert!(m("discord", "discord.exe", r"c:\users\alice\appdata\local\discord\discord.exe"));
        assert!(m("discord.exe", "discord.exe", r"c:\users\alice\appdata\local\discord\discord.exe"));
        assert!(m("spotify", "spotify.exe", r"c:\users\alice\appdata\roaming\spotify\spotify.exe"));
        assert!(!m("discord", "notepad.exe", r"c:\windows\system32\notepad.exe"));
        assert!(!m("steam", "steamwebhelper.exe", r"c:\program files (x86)\steam\bin\cef\steamwebhelper.exe"));
    }

    #[test]
    fn smtc_media_sessions_feed_mpris_path_and_respect_strict_site_titles() {
        let now_ms = 1_700_000_000_000i64;
        let smtc_spotify = crate::platform::windows::smtc_session_to_playing_line(
            true,
            "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify",
            "Night Drive",
            "Artist",
            "",
        )
        .unwrap();
        let smtc_chrome = crate::platform::windows::smtc_session_to_playing_line(
            true,
            "chrome.exe",
            "Vídeo X",
            "Canal Y",
            "",
        )
        .unwrap();

        // Spotify minimized to tray (no windows): app rule matches SMTC source app.
        let spotify_hit = ActivityDetector::match_media_with_snapshots(
            &["Spotify".to_string()],
            now_ms,
            None,
            &[smtc_spotify],
            &[],
            &[],
            None,
        );
        assert_eq!(spotify_hit, (true, Some("Night Drive".to_string())));

        // Chrome playing YouTube in background window ("Vídeo X - YouTube - Google Chrome") matches youtube.com.
        let yt_win = WindowInfo {
            class: "chrome".into(),
            initial_class: "chrome".into(),
            title: "Vídeo X - YouTube - Google Chrome".into(),
            pid: 500,
            ..Default::default()
        };
        let yt_hit = ActivityDetector::match_media_with_snapshots(
            &["youtube.com".to_string()],
            now_ms,
            None,
            &[smtc_chrome.clone()],
            &[yt_win],
            &[],
            None,
        );
        assert_eq!(yt_hit, (true, Some("Vídeo X".to_string())));

        // Chrome playing unrelated media while another tab has Google search for "youtube" must NOT match youtube.com.
        let search_win = WindowInfo {
            class: "chrome".into(),
            initial_class: "chrome".into(),
            title: "youtube - Pesquisa Google - Google Chrome".into(),
            pid: 501,
            ..Default::default()
        };
        let smtc_other = crate::platform::windows::smtc_session_to_playing_line(
            true,
            "chrome.exe",
            "Podcast Episode 1",
            "",
            "",
        )
        .unwrap();
        let false_hit = ActivityDetector::match_media_with_snapshots(
            &["youtube.com".to_string()],
            now_ms,
            None,
            &[smtc_other],
            &[search_win],
            &[],
            None,
        );
        assert_eq!(false_hit, (false, None));
    }

    fn write_chromium_history_db(
        profile_dir: &std::path::Path,
        rows: &[(&str, &str, i64)],
        mtime: Option<std::time::SystemTime>,
    ) {
        std::fs::create_dir_all(profile_dir).unwrap();
        let db_path = profile_dir.join("History");
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE urls (id INTEGER PRIMARY KEY, url TEXT, title TEXT, last_visit_time INTEGER);",
        )
        .unwrap();
        for (url, title, ts) in rows {
            conn.execute(
                "INSERT INTO urls (url, title, last_visit_time) VALUES (?1, ?2, ?3)",
                rusqlite::params![url, title, ts],
            )
            .unwrap();
        }
        drop(conn);
        if let Some(t) = mtime {
            let f = std::fs::OpenOptions::new().write(true).open(&db_path).unwrap();
            let _ = f.set_modified(t);
        }
    }

    fn write_firefox_places_db(
        profile_dir: &std::path::Path,
        rows: &[(&str, &str, i64)],
        mtime: Option<std::time::SystemTime>,
    ) {
        std::fs::create_dir_all(profile_dir).unwrap();
        let db_path = profile_dir.join("places.sqlite");
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE moz_places (id INTEGER PRIMARY KEY, url TEXT, title TEXT, last_visit_date INTEGER);",
        )
        .unwrap();
        for (url, title, ts) in rows {
            conn.execute(
                "INSERT INTO moz_places (url, title, last_visit_date) VALUES (?1, ?2, ?3)",
                rusqlite::params![url, title, ts],
            )
            .unwrap();
        }
        drop(conn);
        if let Some(t) = mtime {
            let f = std::fs::OpenOptions::new().write(true).open(&db_path).unwrap();
            let _ = f.set_modified(t);
        }
    }

    #[test]
    fn adult_w_rel2_r3_1_history_only_in_profile2_is_found() {
        let base = std::env::temp_dir().join(format!("chronos_r3_t1_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let edge_root = base.join("Microsoft/Edge/User Data");
        let t_old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let t_new = t_old + std::time::Duration::from_secs(120);

        write_chromium_history_db(
            &edge_root.join("Default"),
            &[("https://wikipedia.org/", "Wikipedia", 200)],
            Some(t_new),
        );
        write_chromium_history_db(
            &edge_root.join("Profile 2"),
            &[(
                "https://sexogsamfunn.no/",
                "Sex og samfunn - FRIHET FRA SKAM - FRIHET TIL A. VELGE",
                100,
            )],
            Some(t_old),
        );

        let win = ActiveWindowDetails {
            class: "msedge".into(),
            initial_class: "msedge".into(),
            title: "Sex og samfunn - FRIHET FRA SKAM - FRIHET TIL A. VELGE - Profile 2 - Microsoft\u{200b} Edge".into(),
            pid: 1001,
            is_browser: true,
        };
        let roots = BrowserSearchRoots {
            chromium_roots: vec![edge_root.clone()],
            firefox_roots: vec![],
        };
        let (url, _) = ActivityDetector::get_active_browser_context_with_roots(&win, &roots, None);
        assert_eq!(url, "https://sexogsamfunn.no/");

        // Also check a higher-numbered profile (Profile 3) not in old hardcoded list
        write_chromium_history_db(
            &edge_root.join("Profile 3"),
            &[("https://pornhub.com/video", "Pornhub Video", 150)],
            Some(t_old),
        );
        let win_p3 = ActiveWindowDetails {
            title: "Pornhub Video - Profile 3 - Microsoft Edge".into(),
            ..win
        };
        let (url_p3, _) =
            ActivityDetector::get_active_browser_context_with_roots(&win_p3, &roots, None);
        assert_eq!(url_p3, "https://pornhub.com/video");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn adult_w_rel2_r3_2_same_title_in_default_and_profile2_prefers_title_profile() {
        let base = std::env::temp_dir().join(format!("chronos_r3_t2_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let edge_root = base.join("Microsoft/Edge/User Data");
        let t_old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let t_new = t_old + std::time::Duration::from_secs(120);

        write_chromium_history_db(
            &edge_root.join("Default"),
            &[("https://example.org/from-default", "Shared Page Title", 200)],
            Some(t_new),
        );
        write_chromium_history_db(
            &edge_root.join("Profile 2"),
            &[("https://sexogsamfunn.no/from-profile2", "Shared Page Title", 100)],
            Some(t_old),
        );

        let win = ActiveWindowDetails {
            class: "msedge".into(),
            initial_class: "msedge".into(),
            title: "Shared Page Title - Profile 2 - Microsoft\u{200b} Edge".into(),
            pid: 1002,
            is_browser: true,
        };
        let roots = BrowserSearchRoots {
            chromium_roots: vec![edge_root.clone()],
            firefox_roots: vec![],
        };
        let (url, _) = ActivityDetector::get_active_browser_context_with_roots(&win, &roots, None);
        assert_eq!(url, "https://sexogsamfunn.no/from-profile2");

        // Same test for Session_* fallback when History doesn't contain the tab
        let sess_edge_root = base.join("SessionOnly/Microsoft/Edge/User Data");
        let sess_def = sess_edge_root.join("Default/Sessions");
        let sess_p2 = sess_edge_root.join("Profile 2/Sessions");
        std::fs::create_dir_all(&sess_def).unwrap();
        std::fs::create_dir_all(&sess_p2).unwrap();
        let f_p2 = sess_p2.join("Session_100");
        std::fs::write(&f_p2, b"\x00\x01https://example.com/p2\x00").unwrap();
        let _ = std::fs::OpenOptions::new().write(true).open(&f_p2).unwrap().set_modified(t_old);
        let f_def = sess_def.join("Session_200");
        std::fs::write(&f_def, b"\x00\x01https://example.org/def\x00").unwrap();
        let _ = std::fs::OpenOptions::new().write(true).open(&f_def).unwrap().set_modified(t_new);

        let sess_win = ActiveWindowDetails {
            title: "Example - Profile 2 - Microsoft Edge".into(),
            ..win
        };
        let sess_roots = BrowserSearchRoots {
            chromium_roots: vec![sess_edge_root],
            firefox_roots: vec![],
        };
        let (sess_url, _) =
            ActivityDetector::get_active_browser_context_with_roots(&sess_win, &sess_roots, None);
        assert_eq!(sess_url, "https://example.com/p2");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn adult_w_rel2_r3_3_missing_or_locked_history_ignored_without_panic() {
        let base = std::env::temp_dir().join(format!("chronos_r3_t3_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let edge_root = base.join("Microsoft/Edge/User Data");
        let t_old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let t_mid = t_old + std::time::Duration::from_secs(60);
        let t_new = t_old + std::time::Duration::from_secs(120);

        // Default: directory exists with NO History file
        std::fs::create_dir_all(edge_root.join("Default")).unwrap();
        // Profile 1: corrupt/unreadable History (newer)
        std::fs::create_dir_all(edge_root.join("Profile 1")).unwrap();
        let bad1 = edge_root.join("Profile 1/History");
        std::fs::write(&bad1, b"not a sqlite database").unwrap();
        let _ = std::fs::OpenOptions::new().write(true).open(&bad1).unwrap().set_modified(t_new);

        // Profile 4: valid SQLite but locked / missing urls table (newer)
        std::fs::create_dir_all(edge_root.join("Profile 4")).unwrap();
        let bad4 = edge_root.join("Profile 4/History");
        {
            let c = rusqlite::Connection::open(&bad4).unwrap();
            c.execute_batch("CREATE TABLE other (x INTEGER);").unwrap();
        }
        let _ = std::fs::OpenOptions::new().write(true).open(&bad4).unwrap().set_modified(t_mid);

        // Profile 2: valid History (oldest)
        write_chromium_history_db(
            &edge_root.join("Profile 2"),
            &[("https://sexogsamfunn.no/", "Sex og samfunn", 100)],
            Some(t_old),
        );

        let win = ActiveWindowDetails {
            class: "msedge".into(),
            initial_class: "msedge".into(),
            title: "Sex og samfunn - Microsoft Edge".into(),
            pid: 1003,
            is_browser: true,
        };
        let roots = BrowserSearchRoots {
            chromium_roots: vec![edge_root],
            firefox_roots: vec![],
        };
        let (url, _) = ActivityDetector::get_active_browser_context_with_roots(&win, &roots, None);
        assert_eq!(url, "https://sexogsamfunn.no/");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn adult_w_rel2_r3_4_no_profile_has_tab_returns_empty_url() {
        let base = std::env::temp_dir().join(format!("chronos_r3_t4_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let edge_root = base.join("Microsoft/Edge/User Data");

        write_chromium_history_db(
            &edge_root.join("Default"),
            &[("https://wikipedia.org/", "Wikipedia", 100)],
            None,
        );
        write_chromium_history_db(
            &edge_root.join("Profile 2"),
            &[("https://rust-lang.org/", "Rust Programming Language", 100)],
            None,
        );

        let win = ActiveWindowDetails {
            class: "msedge".into(),
            initial_class: "msedge".into(),
            title: "Sex og samfunn - Profile 2 - Microsoft Edge".into(),
            pid: 1004,
            is_browser: true,
        };
        let roots = BrowserSearchRoots {
            chromium_roots: vec![edge_root],
            firefox_roots: vec![],
        };
        let ctx = ActivityDetector::get_active_browser_context_with_roots(&win, &roots, None);
        assert_eq!(ctx, (String::new(), String::new()));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn adult_w_rel2_r3_5_firefox_two_profiles_in_profiles_ini_finds_right_profile() {
        let base = std::env::temp_dir().join(format!("chronos_r3_t5_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let ff_root = base.join("mozilla/firefox");
        std::fs::create_dir_all(&ff_root).unwrap();

        let p0_dir = ff_root.join("abcd.default-release");
        let p1_dir = ff_root.join("efgh.trabalho");
        let t_old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let t_new = t_old + std::time::Duration::from_secs(120);

        std::fs::write(
            ff_root.join("profiles.ini"),
            "[Profile0]\nName=default-release\nIsRelative=1\nPath=abcd.default-release\nDefault=1\n\n[Profile1]\nName=Trabalho\nIsRelative=1\nPath=efgh.trabalho\n",
        )
        .unwrap();

        write_firefox_places_db(
            &p0_dir,
            &[("https://example.org/default-tab", "Tab Duplicada", 200)],
            Some(t_new),
        );
        write_firefox_places_db(
            &p1_dir,
            &[
                ("https://sexogsamfunn.no/trabalho-tab", "Tab Duplicada", 150),
                ("https://pornhub.com/", "Pornhub", 140),
            ],
            Some(t_old),
        );

        let roots = BrowserSearchRoots {
            chromium_roots: vec![],
            firefox_roots: vec![ff_root],
        };

        // Finds site only in Profile1 even when Profile0 is newer
        let win_only_p1 = ActiveWindowDetails {
            class: "firefox".into(),
            initial_class: "firefox".into(),
            title: "Pornhub — Mozilla Firefox".into(),
            pid: 1005,
            is_browser: true,
        };
        let (url1, _) =
            ActivityDetector::get_active_browser_context_with_roots(&win_only_p1, &roots, None);
        assert_eq!(url1, "https://pornhub.com/");

        // When both profiles share title and window title names Profile1 ("Trabalho"), prefers Profile1
        let win_dup = ActiveWindowDetails {
            title: "Tab Duplicada - Trabalho — Mozilla Firefox".into(),
            ..win_only_p1
        };
        let (url2, _) =
            ActivityDetector::get_active_browser_context_with_roots(&win_dup, &roots, None);
        assert_eq!(url2, "https://sexogsamfunn.no/trabalho-tab");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn adult_w_rel2_r3_7_default_profile_regression_still_works() {
        let base = std::env::temp_dir().join(format!("chronos_r3_t7_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let edge_root = base.join("Microsoft/Edge/User Data");

        write_chromium_history_db(
            &edge_root.join("Default"),
            &[("https://example.com/", "Example Domain", 100)],
            None,
        );

        let win = ActiveWindowDetails {
            class: "msedge".into(),
            initial_class: "msedge".into(),
            title: "Example Domain - Microsoft Edge".into(),
            pid: 1007,
            is_browser: true,
        };
        let roots = BrowserSearchRoots {
            chromium_roots: vec![edge_root],
            firefox_roots: vec![],
        };
        let (url, _) = ActivityDetector::get_active_browser_context_with_roots(&win, &roots, None);
        assert_eq!(url, "https://example.com/");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn adult_w_rel2_r4_1_exact_zwsp_edge_title_parses_family_profile_and_clean_title() {
        let title =
            "Sex og samfunn - FRIHET FRA SKAM - FRIHET TIL A. VELGE - Profile 2 - Microsoft\u{200B} Edge";
        let win = ActiveWindowDetails {
            class: String::new(),
            initial_class: String::new(),
            title: title.to_string(),
            pid: 1401,
            is_browser: true,
        };
        assert_eq!(crate::engine::browser_family_for_window(&win), Some("edge"));
        assert_eq!(
            ActivityDetector::extract_window_profile_hint(title).as_deref(),
            Some("profile 2")
        );
        assert_eq!(
            crate::engine::strip_browser_title_suffix(title),
            "sex og samfunn - frihet fra skam - frihet til a. velge"
        );
    }

    #[test]
    fn adult_w_rel2_r4_2_local_state_display_name_profile1_as_profile2_not_confused_with_folder() {
        let base = std::env::temp_dir().join(format!("chronos_r4_t2_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let edge_root = base.join("Microsoft/Edge/User Data");
        std::fs::create_dir_all(&edge_root).unwrap();
        std::fs::write(
            edge_root.join("Local State"),
            r#"{"profile":{"info_cache":{"Profile 1":{"name":"Profile 2"},"Profile 2":{"name":"Profile 4"}}}}"#,
        )
        .unwrap();

        let t_old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let t_new = t_old + std::time::Duration::from_secs(120);

        // History only in Profile 1 (display name "Profile 2")
        write_chromium_history_db(
            &edge_root.join("Profile 1"),
            &[(
                "https://sexogsamfunn.no/",
                "Sex og samfunn - FRIHET FRA SKAM - FRIHET TIL A. VELGE",
                100,
            )],
            Some(t_old),
        );

        let win = ActiveWindowDetails {
            class: "msedge".into(),
            initial_class: "msedge".into(),
            title: "Sex og samfunn - FRIHET FRA SKAM - FRIHET TIL A. VELGE - Profile 2 - Microsoft\u{200B} Edge".into(),
            pid: 1402,
            is_browser: true,
        };
        let roots = BrowserSearchRoots {
            chromium_roots: vec![edge_root.clone()],
            firefox_roots: vec![],
        };
        let (url, _) = ActivityDetector::get_active_browser_context_with_roots(&win, &roots, None);
        assert_eq!(url, "https://sexogsamfunn.no/");

        // Even if folder Profile 2 also has History (display name "Profile 4"), Profile 1 must win
        write_chromium_history_db(
            &edge_root.join("Profile 2"),
            &[(
                "https://wrong-folder.example/",
                "Sex og samfunn - FRIHET FRA SKAM - FRIHET TIL A. VELGE",
                200,
            )],
            Some(t_new),
        );
        let (url2, _) = ActivityDetector::get_active_browser_context_with_roots(&win, &roots, None);
        assert_eq!(url2, "https://sexogsamfunn.no/");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn adult_w_rel2_r4_3_other_invisible_chars_and_repeated_spaces_normalize_identically() {
        let title =
            "Sex\u{feff} og\u{200d} samfunn  -  FRIHET FRA SKAM - FRIHET TIL A. VELGE - Profile\u{2060} 2 - Microsoft \u{2060} Edge";
        let win = ActiveWindowDetails {
            class: String::new(),
            initial_class: String::new(),
            title: title.to_string(),
            pid: 1403,
            is_browser: true,
        };
        assert_eq!(crate::engine::browser_family_for_window(&win), Some("edge"));
        assert_eq!(
            ActivityDetector::extract_window_profile_hint(title).as_deref(),
            Some("profile 2")
        );
        assert_eq!(
            crate::engine::strip_browser_title_suffix(title),
            "sex og samfunn - frihet fra skam - frihet til a. velge"
        );
    }

    #[test]
    fn adult_w_rel2_r4_4_plain_title_without_invisibles_regression() {
        let title = "Sex og samfunn - FRIHET FRA SKAM - FRIHET TIL A. VELGE - Profile 2 - Microsoft Edge";
        let win = ActiveWindowDetails {
            class: String::new(),
            initial_class: String::new(),
            title: title.to_string(),
            pid: 1404,
            is_browser: true,
        };
        assert_eq!(crate::engine::browser_family_for_window(&win), Some("edge"));
        assert_eq!(
            ActivityDetector::extract_window_profile_hint(title).as_deref(),
            Some("profile 2")
        );
        assert_eq!(
            crate::engine::strip_browser_title_suffix(title),
            "sex og samfunn - frihet fra skam - frihet til a. velge"
        );
    }

    #[cfg(target_os = "linux")]
    struct SpawnGuard {
        child: std::process::Child,
    }

    #[cfg(target_os = "linux")]
    impl SpawnGuard {
        fn spawn(mut cmd: std::process::Command) -> Self {
            let prog = cmd.get_program().to_string_lossy().into_owned();
            let child = cmd
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap_or_else(|e| panic!("failed to spawn test process '{prog}': {e}"));
            Self { child }
        }

        fn is_alive(&mut self) -> bool {
            self.child.try_wait().expect("try_wait failed").is_none()
        }

        fn wait_dead(&mut self, timeout_ms: u64) -> bool {
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
            while std::time::Instant::now() < deadline {
                if !self.is_alive() {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            !self.is_alive()
        }
    }

    #[cfg(target_os = "linux")]
    impl Drop for SpawnGuard {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    #[cfg(target_os = "linux")]
    struct TempDirGuard(std::path::PathBuf);

    #[cfg(target_os = "linux")]
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(target_os = "linux")]
    fn pid_alive(pid: u32) -> bool {
        if pid == 0 {
            return false;
        }
        let stat_path = format!("/proc/{pid}/stat");
        if let Ok(stat) = std::fs::read_to_string(&stat_path) {
            // Treat zombie ('Z') as dead.
            if let Some(rparen) = stat.rfind(')') {
                let state = stat[rparen + 1..].trim_start().chars().next();
                return !matches!(state, Some('Z') | Some('X'));
            }
            return true;
        }
        false
    }

    #[cfg(target_os = "linux")]
    fn wait_pid_file(path: &std::path::Path) -> u32 {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while std::time::Instant::now() < deadline {
            if let Ok(s) = std::fs::read_to_string(path) {
                if let Ok(pid) = s.trim().parse::<u32>() {
                    if pid_alive(pid) {
                        return pid;
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("timed out waiting for pid file {}", path.display());
    }

    #[cfg(target_os = "linux")]
    fn unique_probe_name(prefix: &str) -> String {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        // Keep <= 15 chars so Linux /proc/<pid>/comm does not truncate it.
        let suffix = ((nanos as u64) ^ ((std::process::id() as u64) << 16)) & 0xffff_ffff;
        format!("{prefix}{suffix:08x}")
    }

    #[cfg(target_os = "linux")]
    fn resolve_bin(name: &str) -> Option<std::path::PathBuf> {
        use std::os::unix::fs::PermissionsExt;
        let is_exec = |p: &std::path::Path| {
            p.is_file()
                && std::fs::metadata(p)
                    .map(|m| m.permissions().mode() & 0o111 != 0)
                    .unwrap_or(false)
        };
        if let Some(paths) = std::env::var_os("PATH").filter(|v| !v.is_empty()) {
            for dir in std::env::split_paths(&paths) {
                let cand = dir.join(name);
                if is_exec(&cand) {
                    return Some(cand);
                }
            }
            return None;
        }
        for dir in ["/usr/bin", "/bin"] {
            let cand = std::path::Path::new(dir).join(name);
            if is_exec(&cand) {
                return Some(cand);
            }
        }
        None
    }

    #[cfg(target_os = "linux")]
    fn copy_executable(bin_name: &str, dest: &std::path::Path) {
        use std::os::unix::fs::PermissionsExt;
        let src = resolve_bin(bin_name).unwrap_or_else(|| panic!("{bin_name} not found in PATH"));
        std::fs::copy(&src, dest)
            .unwrap_or_else(|e| panic!("failed to copy {} to {}: {e}", src.display(), dest.display()));
        std::fs::set_permissions(dest, std::fs::Permissions::from_mode(0o755))
            .unwrap_or_else(|e| panic!("failed to chmod {}: {e}", dest.display()));
    }

    #[cfg(target_os = "linux")]
    fn create_exec_temp_dir(prefix: &str) -> TempDirGuard {
        use std::os::unix::fs::PermissionsExt;
        let mut bases = vec![std::env::temp_dir()];
        if let Some(p) = std::env::var_os("CARGO_TARGET_TMPDIR").filter(|v| !v.is_empty()) {
            bases.push(std::path::PathBuf::from(p));
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(parent) = exe.parent() {
                bases.push(parent.to_path_buf());
            }
        }
        if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            bases.push(std::path::PathBuf::from(home).join(".cache"));
        }
        let dir_name = format!("{prefix}_{}", std::process::id());
        let sleep_src = resolve_bin("sleep").expect("sleep not found in PATH");
        for base in bases {
            let dir = base.join(&dir_name);
            let _ = std::fs::remove_dir_all(&dir);
            if std::fs::create_dir_all(&dir).is_err() {
                continue;
            }
            let probe = dir.join(".exec_probe");
            let can_exec = std::fs::copy(&sleep_src, &probe).is_ok()
                && std::fs::set_permissions(&probe, std::fs::Permissions::from_mode(0o755)).is_ok()
                && std::process::Command::new(&probe).arg("0").status().is_ok();
            let _ = std::fs::remove_file(&probe);
            if can_exec {
                return TempDirGuard(dir);
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
        panic!("no writable executable temp directory found for {prefix}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn pkill_broad_1_real_processes_unique_target_vs_shell_args() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir_guard = create_exec_temp_dir("chronos_pk_u1");
        let dir = &dir_guard.0;

        let bash_bin = resolve_bin("bash").expect("bash not found in PATH");
        let sh_bin = resolve_bin("sh").expect("sh not found in PATH");
        let zsh_bin = resolve_bin("zsh");

        let target_name = unique_probe_name("qa-pk-");
        let target_bin = dir.join(&target_name);
        copy_executable("sleep", &target_bin);
        let target_path = target_bin.to_string_lossy().to_string();

        // (a) + (b): unique target kills only the executable process, never shells with target only in args.
        let mut target_direct = SpawnGuard::spawn({
            let mut c = std::process::Command::new(&target_bin);
            c.arg("30");
            c
        });
        let mut bash_with_child = SpawnGuard::spawn({
            let mut c = std::process::Command::new(&bash_bin);
            c.args(["-c", &format!("echo; {} 30; read _r", target_path)]);
            c
        });
        let mut bash_arg_only = SpawnGuard::spawn({
            let mut c = std::process::Command::new(&bash_bin);
            c.args(["-c", &format!("echo {target_name}; read _r")]);
            c
        });
        let mut bash_lc_arg = SpawnGuard::spawn({
            let mut c = std::process::Command::new(&bash_bin);
            c.args(["-lc", &format!("echo {target_path}; read _r")]);
            c
        });
        let mut sh_arg_only = SpawnGuard::spawn({
            let mut c = std::process::Command::new(&sh_bin);
            c.args(["-c", &format!("echo {target_name}; read _r")]);
            c
        });
        let mut zsh_arg_only = zsh_bin.map(|zsh| {
            SpawnGuard::spawn({
                let mut c = std::process::Command::new(zsh);
                c.args(["-c", &format!("echo {target_name}; read _r")]);
                c
            })
        });

        std::thread::sleep(std::time::Duration::from_millis(120));
        assert!(target_direct.is_alive());
        assert!(bash_with_child.is_alive());
        assert!(bash_arg_only.is_alive());
        assert!(bash_lc_arg.is_alive());
        assert!(sh_arg_only.is_alive());
        if let Some(ref mut zsh) = zsh_arg_only {
            assert!(zsh.is_alive());
        }

        let mut detector = ActivityDetector::new();
        detector.kill_processes(&target_name);
        std::thread::sleep(std::time::Duration::from_millis(150));

        assert!(target_direct.wait_dead(1500), "(b) alvo unico deve encerrar o executavel alvo");
        assert!(
            bash_with_child.is_alive(),
            "(a) alvo unico nao pode encerrar bash -c '...; <alvo> 30; read'"
        );
        assert!(
            bash_arg_only.is_alive(),
            "(a) alvo unico nao pode encerrar bash com alvo apenas nos argumentos"
        );
        assert!(
            bash_lc_arg.is_alive(),
            "(a) alvo unico nao pode encerrar bash -lc com alvo nos argumentos"
        );
        assert!(
            sh_arg_only.is_alive(),
            "(a) alvo unico nao pode encerrar sh com alvo apenas nos argumentos"
        );
        if let Some(ref mut zsh) = zsh_arg_only {
            assert!(
                zsh.is_alive(),
                "(a) alvo unico nao pode encerrar zsh com alvo apenas nos argumentos"
            );
        }

        // (e) Full path target kills the executable and preserves shells mentioning the path.
        let mut target_full = SpawnGuard::spawn({
            let mut c = std::process::Command::new(&target_bin);
            c.arg("30");
            c
        });
        let mut bash_full_arg = SpawnGuard::spawn({
            let mut c = std::process::Command::new(&bash_bin);
            c.args(["-c", &format!("echo {target_path}; read _r")]);
            c
        });
        std::thread::sleep(std::time::Duration::from_millis(120));

        detector.kill_processes(&target_path);
        std::thread::sleep(std::time::Duration::from_millis(150));

        assert!(target_full.wait_dead(1500), "(e) caminho completo deve encerrar o executavel");
        assert!(
            bash_full_arg.is_alive(),
            "(e) caminho completo nao pode encerrar bash com caminho nos argumentos"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn pkill_broad_2_exact_unique_vs_superstring_no_broad_kill() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir_guard = create_exec_temp_dir("chronos_pk_u2");
        let dir = &dir_guard.0;
        let bash_bin = resolve_bin("bash").expect("bash not found in PATH");

        // Unique short name (`qpk<4hex>`) and a superstring (`baqpk<4hex>`), analogous to `sh` vs `bash`.
        let exact_name = unique_probe_name("qpk");
        let super_name = format!("ba{exact_name}");
        let exact_bin = dir.join(&exact_name);
        let super_bin = dir.join(&super_name);
        copy_executable("sleep", &exact_bin);
        // Distinct executable binary so `is_renamed_copy` does not treat it as a copy of `exact_bin`.
        copy_executable("cat", &super_bin);

        let mut exact_proc = SpawnGuard::spawn({
            let mut c = std::process::Command::new(&exact_bin);
            c.arg("30");
            c
        });
        let mut super_proc = SpawnGuard::spawn(std::process::Command::new(&super_bin));
        let mut bash_with_arg = SpawnGuard::spawn({
            let mut c = std::process::Command::new(&bash_bin);
            c.args(["-c", &format!("echo {exact_name}; read _r")]);
            c
        });

        std::thread::sleep(std::time::Duration::from_millis(120));
        let mut detector = ActivityDetector::new();

        // Empty targets must not kill anything (and never invoke pkill).
        detector.kill_processes("");
        detector.kill_processes("   ");
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(exact_proc.is_alive(), "(d) alvo vazio nao pode matar nenhum processo");
        assert!(super_proc.is_alive());
        assert!(bash_with_arg.is_alive());

        // Unique target kills ONLY `exact_bin`, NOT `super_bin` and NOT `bash` with arg.
        detector.kill_processes(&exact_name);
        std::thread::sleep(std::time::Duration::from_millis(150));
        assert!(exact_proc.wait_dead(1500), "(d) executavel exato deve morrer");
        assert!(super_proc.is_alive(), "(d) executavel superstring nao pode morrer");
        assert!(bash_with_arg.is_alive(), "(d) shell com alvo nos argumentos nao pode morrer");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn pkill_broad_3_chronos_match_read_only_without_killing() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir_guard = create_exec_temp_dir("chronos_pk_u3");
        let dir = &dir_guard.0;

        // Read-only check with `is_process_running` (never calls kill): a `chronos_*` process
        // must NEVER match `process_matches_target`, even when the target explicitly names it.
        // Nome EXATO de um executável do Chronos (SELF-PREFIX 12/12: o prefixo genérico `chronos_` não protege mais).
        let fake_chronos_name = "chronos_setup".to_string();
        let fake_chronos_bin = dir.join(&fake_chronos_name);
        copy_executable("sleep", &fake_chronos_bin);
        let _fake_chronos = SpawnGuard::spawn({
            let mut c = std::process::Command::new(&fake_chronos_bin);
            c.arg("30");
            c
        });
        std::thread::sleep(std::time::Duration::from_millis(120));

        let mut detector = ActivityDetector::new();
        assert!(
            !detector.is_process_running(&fake_chronos_name),
            "(c) alvo com nome do proprio Chronos nunca deve casar processo Chronos"
        );
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn pkill_broad_4_pure_plan_protects_chronos_parent_children_and_exact_shells() {
        use std::sync::{Arc, Mutex};

        let procs = vec![
            // Ancestor shell -> chronos_app -> child helper
            ProcessCandidate {
                pid: 100,
                ppid: 1,
                name: "bash".into(),
                exe: "/usr/bin/bash".into(),
            },
            ProcessCandidate {
                pid: 200,
                ppid: 100,
                name: "chronos_app".into(),
                exe: "/opt/chronos/chronos_app".into(),
            },
            ProcessCandidate {
                pid: 201,
                ppid: 200,
                name: "sh".into(),
                exe: "/usr/bin/sh".into(),
            },
            // Separate daemon + its parent + child
            ProcessCandidate {
                pid: 300,
                ppid: 1,
                name: "systemd".into(),
                exe: "/usr/lib/systemd/systemd".into(),
            },
            ProcessCandidate {
                pid: 301,
                ppid: 300,
                name: "chronos_proxy".into(),
                exe: "/usr/bin/chronos_proxy".into(),
            },
            ProcessCandidate {
                pid: 302,
                ppid: 301,
                name: "sleep".into(),
                exe: "/usr/bin/sleep".into(),
            },
            ProcessCandidate {
                pid: 303,
                ppid: 1,
                name: "chronos_guard_w".into(),
                exe: r"C:\Program Files\Chronos\chronos_guard_win.exe".into(),
            },
            // Unrelated targets
            ProcessCandidate {
                pid: 400,
                ppid: 1,
                name: "sh".into(),
                exe: "/usr/bin/sh".into(),
            },
            ProcessCandidate {
                pid: 401,
                ppid: 1,
                name: "bash".into(),
                exe: "/usr/bin/bash".into(),
            },
            ProcessCandidate {
                pid: 402,
                ppid: 1,
                name: "zsh".into(),
                exe: "/usr/bin/zsh".into(),
            },
            ProcessCandidate {
                pid: 403,
                ppid: 1,
                name: "ssh".into(),
                exe: "/usr/bin/ssh".into(),
            },
            ProcessCandidate {
                pid: 404,
                ppid: 1,
                name: "sleep".into(),
                exe: "/usr/bin/sleep".into(),
            },
        ];

        // (c) Self, daemon, guard, parent (100, 300), and children (201, 302) are ALL protected.
        let protected = collect_protected_pids(200, &procs);
        for pid in [100, 200, 201, 300, 301, 302, 303] {
            assert!(protected.contains(&pid), "pid {pid} deve estar protegido");
        }
        assert!(!protected.contains(&400));
        assert!(!protected.contains(&404));

        // (c)+(d) Empty and Chronos targets kill nothing.
        for empty_or_chronos in [
            "",
            "   ",
            "chronos",
            "chronos_app",
            "chronos_proxy",
            "chronos_guard_win",
            "/opt/chronos/chronos_app",
        ] {
            assert!(
                plan_exact_process_kills(&procs, 200, empty_or_chronos).is_empty(),
                "alvo '{empty_or_chronos}' nao deve selecionar nenhum processo"
            );
        }

        // (d) "sh" selects ONLY unrelated exact "sh" (400), never bash/zsh/ssh or Chronos's child sh (201).
        assert_eq!(plan_exact_process_kills(&procs, 200, "sh"), vec![400]);

        // (d) "bash" selects ONLY unrelated exact "bash" (401), never Chronos's parent bash (100).
        assert_eq!(plan_exact_process_kills(&procs, 200, "bash"), vec![401]);

        // (b)+(e) "sleep" and "/usr/bin/sleep" select ONLY unrelated sleep (404), never Chronos's child (302).
        assert_eq!(plan_exact_process_kills(&procs, 200, "sleep"), vec![404]);
        assert_eq!(plan_exact_process_kills(&procs, 200, "/usr/bin/sleep"), vec![404]);

        // Fake ProcessInfo verifying `kill_processes_with_pi` never calls `terminate_by_pattern`
        // for empty/chronos targets and passes only clean basename otherwise.
        struct FakeProcessInfo {
            calls: Arc<Mutex<Vec<String>>>,
        }
        impl crate::platform::ProcessInfo for FakeProcessInfo {
            fn exe_path(&self, _pid: u32) -> Result<Option<std::path::PathBuf>, String> { Ok(None) }
            fn cmdline(&self, _pid: u32) -> Result<Vec<String>, String> { Ok(Vec::new()) }
            fn environ(&self, _pid: u32) -> Result<std::collections::HashMap<String, String>, String> {
                Ok(std::collections::HashMap::new())
            }
            fn scope(&self, _pid: u32) -> Result<Option<String>, String> { Ok(None) }
            fn is_sandboxed(&self, _pid: u32) -> Result<bool, String> { Ok(false) }
            fn terminate_pid(&self, _pid: u32) -> Result<(), String> { Ok(()) }
            fn terminate_by_pattern(&self, pattern: &str) -> Result<(), String> {
                self.calls.lock().unwrap().push(pattern.to_string());
                Ok(())
            }
            fn lower_current_thread_priority(&self) -> Result<(), String> { Ok(()) }
        }

        let calls = Arc::new(Mutex::new(Vec::new()));
        let fake_pi = FakeProcessInfo { calls: calls.clone() };
        let mut detector = ActivityDetector::new();
        assert_eq!(detector.kill_processes_with_pi("", &fake_pi), 0);
        assert_eq!(detector.kill_processes_with_pi("chronos", &fake_pi), 0);
        assert_eq!(detector.kill_processes_with_pi("chronos_app", &fake_pi), 0);
        assert_eq!(detector.kill_processes_with_pi("chronos_proxy", &fake_pi), 0);
        assert_eq!(detector.kill_processes_with_pi("chronos_guard_win", &fake_pi), 0);
        assert!(calls.lock().unwrap().is_empty(), "alvos vazios/chronos nao podem chamar terminate_by_pattern");

        assert_eq!(detector.kill_processes_with_pi("/usr/bin/qapk_nonexistent_xyz", &fake_pi), 0);
        assert_eq!(*calls.lock().unwrap(), vec!["qapk_nonexistent_xyz".to_string()]);
    }

    #[test]
    fn self_block_exact_chronos_match_allows_lookalikes_and_protects_chronos_windows() {
        assert!(is_chronos_binary_name("chronos_app"));
        assert!(is_chronos_binary_name("CHRONOS_APP.EXE"));
        assert!(is_chronos_binary_name("com.example.chronos_app.dev"));
        assert!(!is_chronos_binary_name("chronostimer"));
        assert!(!is_chronos_binary_name("chronosphere.exe"));
        assert!(!is_chronos_binary_name("mychronos"));

        let win = WindowInfo {
            address: "0x1".into(),
            class: "com.example.chronos_app.dev".into(),
            initial_class: "com.example.chronos_app.dev".into(),
            title: "Chronos".into(),
            pid: 4242,
        };
        assert!(!win.matches_app("Chronos", "chronos_app"));
    }

    #[test]
    fn app1_pure_classifier_and_exec_identity() {
        assert_eq!(extract_app_exec_identity("Microsoft Teams"), "microsoft teams");
        assert_eq!(extract_app_exec_identity(r"C:\Program Files\Discord\Discord.exe"), "discord");
        assert_eq!(extract_app_exec_identity("/usr/bin/code --unity-launch"), "code");
        assert_eq!(extract_app_exec_identity("   "), "");

        let edge = WindowInfo {
            address: "0xedge".into(),
            class: "msedge".into(),
            initial_class: "msedge".into(),
            title: "x - Microsoft Edge".into(),
            pid: 100,
        };
        assert_eq!(classify_window_for_app_block_with_self_pid(&edge, "Microsoft Teams", "ms-teams.exe", 9999), None);

        let uwp_calc = WindowInfo {
            address: "0xcalc".into(),
            class: "applicationframehost".into(),
            initial_class: "applicationframehost".into(),
            title: "Científica - Calculadora".into(),
            pid: 200,
        };
        assert_eq!(
            classify_window_for_app_block_with_self_pid(&uwp_calc, "CALCULADORA", "calculadora", 9999),
            Some(AppWindowCloseMatch::ApplicationFrameHostTitle)
        );
        assert_eq!(
            classify_window_for_app_block_with_self_pid(&uwp_calc, "Fotos", "fotos", 9999),
            None
        );

        let discord = WindowInfo {
            address: "0xdisc".into(),
            class: "com.discordapp.Discord".into(),
            initial_class: "com.discordapp.Discord".into(),
            title: "".into(),
            pid: 300,
        };
        assert_eq!(
            classify_window_for_app_block_with_self_pid(&discord, "Discord", "discord", 9999),
            Some(AppWindowCloseMatch::DirectProcessOrClass)
        );
        // self_pid is never matched
        assert_eq!(
            classify_window_for_app_block_with_self_pid(&discord, "Discord", "discord", 300),
            None
        );
    }
}

#[cfg(test)]
mod active_tab_path_tests {
    /// O teste não pode tocar no arquivo que o Chronos instalado do usuário está usando.
    #[test]
    fn unit_tests_use_their_own_active_tab_file() {
        let p = super::WindowInfo::active_tab_file_path();
        assert_ne!(p, std::path::Path::new("/tmp/chronos_active_tab.json"));
        assert_ne!(p, std::env::temp_dir().join("chronos_active_tab.json"));
        assert!(p.to_string_lossy().contains(&std::process::id().to_string()));
    }
}
