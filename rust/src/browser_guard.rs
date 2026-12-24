//! EXT-REMOVE: closes supported desktop browsers when Anti-Bypass (or an active
//! parental guardian rule) is enabled and the Chronos extension is disconnected or
//! missing in a private window.

use std::collections::HashMap;

use sysinfo::{ProcessesToUpdate, System};

use crate::detector::ActivityDetector;
use crate::{db, engine, platform, sync};

pub const SUPPORTED_EXTENSION_FAMILIES: &[&str] =
    &["chrome", "edge", "brave", "chromium", "firefox"];

pub const EXTENSION_REPORT_GRACE_MS: i64 = 20_000;
pub const REOPEN_WITHOUT_EXTENSION_COOLDOWN_MS: i64 = 60_000;
pub const INSTALLER_GRACE_MS: i64 = 60_000;
pub const PROCESS_SIGTERM_GRACE_MS: i64 = 5_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessSignal {
    SigTerm,
    SigKill,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessRecord {
    pub pid: u32,
    pub ppid: u32,
    pub uid: u32,
    pub comm: String,
    pub exe_path: Option<String>,
}

pub trait ProcessFallbackBackend {
    fn current_uid(&self) -> u32;
    fn list_processes(&self) -> Vec<ProcessRecord>;
    fn send_signal(&self, pid: u32, signal: ProcessSignal) -> Result<(), String>;
}

#[derive(Debug, Default)]
pub struct ProcessFallbackState {
    pub browser_opened_at_ms: HashMap<String, i64>,
    pub last_closed_for_missing_ext_ms: HashMap<String, i64>,
    pub pending_sigterm_ms: HashMap<u32, i64>,
}

impl ProcessFallbackState {
    pub fn sync_open_families(
        &mut self,
        open_families: &std::collections::HashSet<String>,
        now_ms: i64,
    ) {
        self.browser_opened_at_ms
            .retain(|fam, _| open_families.contains(fam));
        for fam in open_families {
            if let Some(opened) = self.browser_opened_at_ms.get_mut(fam) {
                if *opened > now_ms {
                    // Clock stepped backwards: reset to now so grace is never infinite.
                    *opened = now_ms;
                }
                continue;
            }
            let in_reopen_cooldown = self
                .last_closed_for_missing_ext_ms
                .get(fam)
                .is_some_and(|&closed_at| {
                    closed_at <= now_ms
                        && now_ms.saturating_sub(closed_at)
                            <= REOPEN_WITHOUT_EXTENSION_COOLDOWN_MS
                });
            let initial_opened_at = if in_reopen_cooldown {
                now_ms.saturating_sub(EXTENSION_REPORT_GRACE_MS + 1)
            } else {
                self.last_closed_for_missing_ext_ms.remove(fam);
                now_ms
            };
            self.browser_opened_at_ms
                .insert(fam.clone(), initial_opened_at);
        }
    }

    pub fn record_closed_for_missing_extension(&mut self, fam: &str, now_ms: i64) {
        self.browser_opened_at_ms.remove(fam);
        self.last_closed_for_missing_ext_ms
            .insert(fam.to_string(), now_ms);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenBrowserWindowInfo {
    pub family: String,
    pub title: String,
    pub address: String,
    pub pid: u32,
    pub is_private: bool,
    pub is_foreground: bool,
}

/// Normalizes a browser name/family to one of the 5 desktop families that support
/// the Chronos extension (`chrome`, `edge`, `brave`, `chromium`, `firefox`).
/// Returns `None` for unknown/unsupported browsers (CA-17).
pub fn normalize_supported_browser_family(raw: &str) -> Option<&'static str> {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    match s.as_str() {
        "edge" | "msedge" | "microsoft-edge" | "microsoft edge" => Some("edge"),
        "brave" | "brave-browser" | "brave browser" => Some("brave"),
        "chromium" | "chromium-browser" => Some("chromium"),
        "chrome" | "google-chrome" | "google chrome" | "chrome-beta" => Some("chrome"),
        "firefox" | "firefox-developer" | "firefox-esr" | "mozilla firefox" | "waterfox"
        | "librewolf" | "zen" => Some("firefox"),
        _ => None,
    }
}

/// Detects private/incognito/InPrivate browser windows from their title when the
/// extension is not running inside them.
pub fn is_private_browser_window_title(title: &str) -> bool {
    let lower = title.trim().to_lowercase();
    if lower.is_empty() {
        return false;
    }
    const MARKERS: &[&str] = &[
        "inprivate",
        "incognito",
        "private browsing",
        "navegação privada",
        "navegacao privada",
        "navegação privativa",
        "navegacao privativa",
        "navegação anônima",
        "navegacao anonima",
    ];
    MARKERS.iter().any(|m| lower.contains(m))
}

pub fn is_within_installer_grace_period(now_ms: i64, last_install_at_ms: Option<i64>) -> bool {
    if let Some(install_at) = last_install_at_ms {
        let install_age = now_ms.saturating_sub(install_at);
        return (-INSTALLER_GRACE_MS..=INSTALLER_GRACE_MS).contains(&install_age);
    }
    false
}

pub fn has_fresh_extension_report(now_ms: i64, last_report_at_ms: Option<i64>) -> bool {
    match last_report_at_ms {
        Some(rep) => {
            if rep > now_ms {
                // Clock stepped backwards: treat future timestamp as recent.
                true
            } else {
                now_ms.saturating_sub(rep) <= EXTENSION_REPORT_GRACE_MS
            }
        }
        None => false,
    }
}

pub fn is_within_browser_open_grace_period(
    now_ms: i64,
    browser_opened_at_ms: Option<i64>,
) -> bool {
    let Some(opened_at) = browser_opened_at_ms else {
        return false;
    };
    if opened_at > now_ms {
        // Clock stepped backwards: never grant infinite grace.
        return false;
    }
    now_ms.saturating_sub(opened_at) <= EXTENSION_REPORT_GRACE_MS
}

pub fn should_close_browser_for_pending_breath(
    browser_family: &str,
    now_ms: i64,
    last_report_at_ms: Option<i64>,
    browser_opened_at_ms: Option<i64>,
    last_install_at_ms: Option<i64>,
    is_foreground_window: bool,
    has_pending_breath_site: bool,
) -> bool {
    if normalize_supported_browser_family(browser_family).is_none() {
        return false;
    }
    if !is_foreground_window || !has_pending_breath_site {
        return false;
    }
    if is_within_installer_grace_period(now_ms, last_install_at_ms) {
        return false;
    }
    if has_fresh_extension_report(now_ms, last_report_at_ms) {
        return false;
    }
    !is_within_browser_open_grace_period(now_ms, browser_opened_at_ms)
}

/// Pure decision function (parity with Dart `shouldCloseBrowserWithoutExtension`).
#[allow(clippy::too_many_arguments)]
pub fn should_close_browser_without_extension_or_breath(
    anti_cheat_active: bool,
    has_parental_guardian_rule: bool,
    browser_family: &str,
    now_ms: i64,
    last_report_at_ms: Option<i64>,
    browser_opened_at_ms: Option<i64>,
    is_private_window: bool,
    incognito_allowed: Option<bool>,
    last_install_at_ms: Option<i64>,
    is_foreground_window: bool,
    has_pending_breath_site: bool,
) -> bool {
    if normalize_supported_browser_family(browser_family).is_none() {
        return false;
    }
    if is_within_installer_grace_period(now_ms, last_install_at_ms) {
        return false;
    }
    if should_close_browser_for_pending_breath(
        browser_family,
        now_ms,
        last_report_at_ms,
        browser_opened_at_ms,
        last_install_at_ms,
        is_foreground_window,
        has_pending_breath_site,
    ) {
        return true;
    }
    if !anti_cheat_active && !has_parental_guardian_rule {
        return false;
    }

    let has_fresh_report = has_fresh_extension_report(now_ms, last_report_at_ms);

    if is_private_window {
        if incognito_allowed == Some(false) {
            return true;
        }
        if incognito_allowed != Some(true) && has_fresh_report {
            return true;
        }
    }

    if has_fresh_report && (!is_private_window || incognito_allowed == Some(true)) {
        return false;
    }

    match browser_opened_at_ms {
        Some(opened) => {
            if opened > now_ms {
                // Clock stepped backwards: treat as newly opened.
                false
            } else {
                now_ms.saturating_sub(opened) > EXTENSION_REPORT_GRACE_MS
            }
        }
        None => true,
    }
}

/// Pure decision function (parity with Dart `shouldCloseBrowserWithoutExtension`).
#[allow(clippy::too_many_arguments)]
pub fn should_close_browser_without_extension(
    anti_cheat_active: bool,
    has_parental_guardian_rule: bool,
    browser_family: &str,
    now_ms: i64,
    last_report_at_ms: Option<i64>,
    browser_opened_at_ms: Option<i64>,
    is_private_window: bool,
    incognito_allowed: Option<bool>,
    last_install_at_ms: Option<i64>,
) -> bool {
    should_close_browser_without_extension_or_breath(
        anti_cheat_active,
        has_parental_guardian_rule,
        browser_family,
        now_ms,
        last_report_at_ms,
        browser_opened_at_ms,
        is_private_window,
        incognito_allowed,
        last_install_at_ms,
        false,
        false,
    )
}

pub fn has_active_parental_guardian_rule() -> bool {
    let Some(conn_m) = db::try_get_conn() else {
        return false;
    };
    let conn = conn_m.lock();
    if !sync::merge::local_app_mode(&conn).eq_ignore_ascii_case("PARENTAL") {
        return false;
    }
    sync::merge::list_guardian_managed_rule_ids(&conn)
        .iter()
        .any(|id| sync::merge::is_rule_active_on_local_device(&conn, id))
}

pub fn is_enforcement_active_for(
    dev: bool,
    apply_policies_env: Option<&str>,
    rule_or_anticheat_active: bool,
) -> bool {
    crate::profile::should_dev_apply_policies_for(dev, apply_policies_env)
        && rule_or_anticheat_active
}

pub fn is_enforcement_active() -> bool {
    if !crate::profile::should_dev_apply_policies() {
        return false;
    }
    engine::get_anti_cheat_state().is_active || has_active_parental_guardian_rule()
}

pub(crate) fn browser_family_for_process(exe_name: &str, exe_path: Option<&str>) -> Option<&'static str> {
    let name_l = exe_name.trim().to_ascii_lowercase();
    let stem = name_l.strip_suffix(".exe").unwrap_or(&name_l);
    let path_l = exe_path
        .map(|p| p.trim().to_ascii_lowercase())
        .unwrap_or_default();
    if crate::self_guard::is_chronos_app_target(stem)
        || crate::self_guard::is_chronos_app_target(&path_l)
    {
        return None;
    }
    if matches!(
        stem,
        "msedge"
            | "microsoft-edge"
            | "microsoft-edge-stable"
            | "microsoft-edge-beta"
            | "microsoft-edge-dev"
    ) {
        return Some("edge");
    }
    if matches!(
        stem,
        "brave" | "brave-browser" | "brave-browser-stable" | "brave-browser-beta"
    ) {
        return Some("brave");
    }
    if matches!(stem, "chromium" | "chromium-browser") {
        return Some("chromium");
    }
    if matches!(
        stem,
        "chrome"
            | "google-chrome"
            | "google-chrome-stable"
            | "google-chrome-beta"
            | "google-chrome-unstable"
    ) {
        if path_l.contains("chromium") {
            return Some("chromium");
        }
        return Some("chrome");
    }
    if matches!(
        stem,
        "firefox"
            | "firefox-bin"
            | "firefox-esr"
            | "firefox-developer-edition"
            | "librewolf"
            | "waterfox"
            | "zen"
            | "zen-bin"
    ) {
        return Some("firefox");
    }
    None
}

pub(crate) fn browser_family_for_process_record(
    comm: &str,
    exe_path: Option<&str>,
) -> Option<&'static str> {
    let exe_clean = exe_path
        .map(|p| p.trim().trim_end_matches(" (deleted)"))
        .filter(|p| !p.is_empty());
    let exe_name = exe_clean
        .and_then(|p| p.rsplit(['/', '\\']).next())
        .unwrap_or("");
    let comm_t = comm.trim();
    if crate::self_guard::is_chronos_app_target(comm_t)
        || (!exe_name.is_empty() && crate::self_guard::is_chronos_app_target(exe_name))
        || exe_clean.is_some_and(crate::self_guard::is_chronos_app_target)
    {
        return None;
    }
    if !exe_name.is_empty() {
        if let Some(fam) = browser_family_for_process(exe_name, exe_clean) {
            return Some(fam);
        }
        let exe_l = exe_clean.unwrap_or("").to_ascii_lowercase();
        let is_container = exe_l.starts_with("/snap/") || exe_l.starts_with("/app/");
        if exe_l.starts_with("/snap/firefox/")
            && (exe_name.to_ascii_lowercase().starts_with("firefox")
                || comm_t.eq_ignore_ascii_case("firefox")
                || comm_t.eq_ignore_ascii_case("firefox-bin"))
        {
            return Some("firefox");
        }
        if is_container && !comm_t.is_empty() {
            return browser_family_for_process(comm_t, exe_clean);
        }
        return None;
    }
    if !comm_t.is_empty() {
        return browser_family_for_process(comm_t, None);
    }
    None
}

pub fn find_main_browser_processes(
    procs: &[ProcessRecord],
    current_uid: u32,
    self_pid: u32,
) -> Vec<(ProcessRecord, &'static str)> {
    let mut matching: Vec<(&ProcessRecord, &'static str)> = Vec::new();
    let mut pid_to_family: HashMap<u32, &'static str> = HashMap::new();
    for p in procs {
        if p.pid <= 1 || p.pid == self_pid || p.uid != current_uid {
            continue;
        }
        if let Some(fam) = browser_family_for_process_record(&p.comm, p.exe_path.as_deref()) {
            pid_to_family.insert(p.pid, fam);
            matching.push((p, fam));
        }
    }
    let mut out: Vec<(ProcessRecord, &'static str)> = matching
        .into_iter()
        .filter(|(p, fam)| p.ppid != p.pid && pid_to_family.get(&p.ppid).copied() != Some(*fam))
        .map(|(p, fam)| (p.clone(), fam))
        .collect();
    out.sort_by_key(|(p, _)| p.pid);
    out
}

#[cfg(target_os = "linux")]
fn monotonic_now_ms() -> i64 {
    static EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    EPOCH.get_or_init(std::time::Instant::now).elapsed().as_millis() as i64
}

#[cfg(target_os = "linux")]
fn linux_fallback_state() -> &'static parking_lot::Mutex<ProcessFallbackState> {
    static STATE: std::sync::OnceLock<parking_lot::Mutex<ProcessFallbackState>> =
        std::sync::OnceLock::new();
    STATE.get_or_init(|| parking_lot::Mutex::new(ProcessFallbackState::default()))
}

#[cfg(target_os = "linux")]
struct LinuxProcessFallbackBackend;

#[cfg(target_os = "linux")]
impl ProcessFallbackBackend for LinuxProcessFallbackBackend {
    fn current_uid(&self) -> u32 {
        platform::linux::current_uid()
    }

    fn list_processes(&self) -> Vec<ProcessRecord> {
        platform::linux::read_linux_process_records()
    }

    fn send_signal(&self, pid: u32, signal: ProcessSignal) -> Result<(), String> {
        platform::linux::send_process_signal(pid, signal)
    }
}

pub fn collect_open_browser_windows_from_focused(
    windows: &[crate::detector::WindowInfo],
    focused: Option<&crate::platform::WindowRecord>,
) -> Vec<OpenBrowserWindowInfo> {
    let mut out = Vec::new();
    let mut matched_focused = false;
    for w in windows {
        let is_fg = focused.is_some_and(|fw| {
            if !w.address.is_empty() && !fw.address.is_empty() {
                w.address == fw.address
            } else {
                w.pid > 0 && w.pid == fw.pid && w.title == fw.title
            }
        });
        let title = if is_fg {
            matched_focused = true;
            focused
                .map(|fw| fw.title.trim())
                .filter(|t| !t.is_empty())
                .unwrap_or(&w.title)
                .to_string()
        } else {
            w.title.clone()
        };
        let active = crate::detector::ActiveWindowDetails {
            class: w.class.clone(),
            initial_class: w.initial_class.clone(),
            title: title.clone(),
            pid: w.pid,
            is_browser: w.is_browser(),
        };
        if let Some(fam) = engine::browser_family_for_window(&active)
            .and_then(normalize_supported_browser_family)
        {
            let is_private = is_private_browser_window_title(&title);
            out.push(OpenBrowserWindowInfo {
                family: fam.to_string(),
                title,
                address: w.address.clone(),
                pid: w.pid,
                is_private,
                is_foreground: is_fg,
            });
        }
    }
    if !matched_focused {
        if let Some(fw) = focused {
            let class_l = fw.class.trim().to_lowercase();
            let init_l = fw.initial_class.trim().to_lowercase();
            let title_t = fw.title.trim().to_string();
            let active = crate::detector::ActiveWindowDetails {
                class: class_l.clone(),
                initial_class: init_l.clone(),
                title: title_t.clone(),
                pid: fw.pid,
                is_browser: crate::detector::WindowInfo {
                    address: fw.address.clone(),
                    class: class_l,
                    initial_class: init_l,
                    title: title_t.clone(),
                    pid: fw.pid,
                }
                .is_browser(),
            };
            if let Some(fam) = engine::browser_family_for_window(&active)
                .and_then(normalize_supported_browser_family)
            {
                let is_private = is_private_browser_window_title(&title_t);
                out.push(OpenBrowserWindowInfo {
                    family: fam.to_string(),
                    title: title_t,
                    address: fw.address.clone(),
                    pid: fw.pid,
                    is_private,
                    is_foreground: true,
                });
            }
        }
    }
    out
}

pub fn collect_open_browser_windows_from(
    windows: &[crate::detector::WindowInfo],
) -> Vec<OpenBrowserWindowInfo> {
    collect_open_browser_windows_from_focused(windows, None)
}

pub fn collect_open_browser_windows() -> Vec<OpenBrowserWindowInfo> {
    let aw = platform::current().active_window();
    let focused = aw.focused_window().ok().flatten();
    let windows = ActivityDetector::get_all_windows_info();

    #[cfg(target_os = "linux")]
    {
        if !aw.is_supported() {
            let mut state = linux_fallback_state().lock();
            if !state.pending_sigterm_ms.is_empty() && !is_enforcement_active() {
                state.pending_sigterm_ms.clear();
            }
            let now_ms = monotonic_now_ms();
            return collect_open_browser_windows_with_backend(
                aw,
                &windows,
                focused.as_ref(),
                Some(&LinuxProcessFallbackBackend),
                &mut state,
                now_ms,
            );
        }
    }

    collect_open_browser_windows_from_focused(&windows, focused.as_ref())
}

pub fn browser_context_matches_pending_breath_site_on_conn(
    conn: &rusqlite::Connection,
    window_title: &str,
    browser_url_lower: &str,
    browser_title_lower: &str,
    now: i64,
) -> bool {
    engine::browser_context_has_pending_breath_on_conn(
        conn,
        window_title,
        browser_url_lower,
        browser_title_lower,
        now,
    )
}

pub fn title_matches_pending_breath_site_on_conn(
    conn: &rusqlite::Connection,
    window_title: &str,
    now: i64,
) -> bool {
    engine::window_title_has_pending_breath_on_conn(conn, window_title, now)
}

pub fn title_matches_pending_breath_site(window_title: &str) -> bool {
    engine::window_title_has_pending_breath(window_title)
}

pub fn close_browser_family(family: &str, private_only: bool) -> bool {
    close_browser_family_with_reason(family, private_only, None)
}

pub fn close_browser_family_with_reason(
    family: &str,
    private_only: bool,
    reason_override: Option<&str>,
) -> bool {
    if !crate::profile::should_dev_apply_policies() {
        return false;
    }
    let aw = platform::current().active_window();
    let windows = ActivityDetector::get_all_windows_info();

    #[cfg(target_os = "linux")]
    if !aw.is_supported() {
        let mut state = linux_fallback_state().lock();
        let now_ms = monotonic_now_ms();
        return close_browser_family_with_backend(
            family,
            private_only,
            reason_override,
            aw,
            &windows,
            Some(&LinuxProcessFallbackBackend),
            &mut state,
            now_ms,
        );
    }

    let mut unused_state = ProcessFallbackState::default();
    close_browser_family_with_backend(
        family,
        private_only,
        reason_override,
        aw,
        &windows,
        None,
        &mut unused_state,
        0,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn close_browser_family_with_backend(
    family: &str,
    private_only: bool,
    reason_override: Option<&str>,
    aw: &dyn platform::ActiveWindow,
    windows: &[crate::detector::WindowInfo],
    proc_backend: Option<&dyn ProcessFallbackBackend>,
    state: &mut ProcessFallbackState,
    now_ms: i64,
) -> bool {
    let Some(target_fam) = normalize_supported_browser_family(family) else {
        return false;
    };
    let reason = reason_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(if private_only {
            "privado"
        } else {
            "navegador_sem_extensao"
        });
    let caller = "browser_guard::close_browser_family";
    let _close_dbg = engine::enter_close_debug(reason, caller);
    let mut closed_any = false;

    for w in windows {
        let active = crate::detector::ActiveWindowDetails {
            class: w.class.clone(),
            initial_class: w.initial_class.clone(),
            title: w.title.clone(),
            pid: w.pid,
            is_browser: w.is_browser(),
        };
        let Some(fam) = engine::browser_family_for_window(&active)
            .and_then(normalize_supported_browser_family)
        else {
            continue;
        };
        if fam != target_fam {
            continue;
        }
        if private_only && !is_private_browser_window_title(&w.title) {
            continue;
        }
        if !w.address.is_empty()
            && engine::close_window_by_address_logged(aw, &w.address, reason, caller).is_ok()
        {
            closed_any = true;
        } else if !private_only
            && w.pid > 1
            && engine::close_window_by_pid_logged(aw, w.pid, reason, caller).is_ok()
        {
            closed_any = true;
        } else if !w.title.trim().is_empty()
            && engine::close_window_by_title_logged(aw, w.title.trim(), reason, caller).is_ok()
        {
            closed_any = true;
        }
    }

    if private_only {
        return closed_any;
    }

    if !aw.is_supported() {
        if let Some(pb) = proc_backend {
            let current_uid = pb.current_uid();
            let procs = pb.list_processes();
            let main_procs = find_main_browser_processes(&procs, current_uid, std::process::id());
            let sigkilled = escalate_pending_sigkills_on(pb, &main_procs, state, now_ms, reason, caller);
            if sigkilled.iter().any(|pid| {
                main_procs
                    .iter()
                    .any(|(p, fam)| p.pid == *pid && *fam == target_fam)
            }) {
                closed_any = true;
            }
            for (p, fam) in &main_procs {
                if *fam != target_fam || sigkilled.contains(&p.pid) {
                    continue;
                }
                if !state.pending_sigterm_ms.contains_key(&p.pid)
                    && pb.send_signal(p.pid, ProcessSignal::SigTerm).is_ok()
                {
                    state.pending_sigterm_ms.insert(p.pid, now_ms);
                    engine::tick_debug_record_close_action(
                        "process_sigterm",
                        &format!("{}:{}", p.pid, p.comm),
                        reason,
                        caller,
                    );
                    closed_any = true;
                }
            }
            return closed_any;
        }
    }

    let mut sys = System::new();
    sys.refresh_processes(ProcessesToUpdate::All, true);
    let my_pid = std::process::id();
    let proc_info_iface = platform::current().process_info();
    for (pid, proc_info) in sys.processes() {
        let pid_u32 = pid.as_u32();
        if pid_u32 <= 1 || pid_u32 == my_pid {
            continue;
        }
        let exe_name = proc_info.name().to_string_lossy();
        let exe_path = proc_info
            .exe()
            .map(|p| p.to_string_lossy().into_owned());
        if browser_family_for_process(&exe_name, exe_path.as_deref()) == Some(target_fam) {
            let killed_direct = proc_info.kill();
            if killed_direct {
                engine::tick_debug_record_close_action(
                    "process_kill",
                    &format!("{pid_u32}:{exe_name}"),
                    reason,
                    caller,
                );
                closed_any = true;
            } else if engine::terminate_pid_logged(proc_info_iface, pid_u32, reason, caller)
                .is_ok()
            {
                closed_any = true;
            }
        }
    }

    closed_any
}

fn escalate_pending_sigkills_on(
    proc_backend: &dyn ProcessFallbackBackend,
    main_procs: &[(ProcessRecord, &'static str)],
    state: &mut ProcessFallbackState,
    now_ms: i64,
    reason: &str,
    caller: &str,
) -> Vec<u32> {
    if state.pending_sigterm_ms.is_empty() {
        return Vec::new();
    }
    let live_main: HashMap<u32, &ProcessRecord> =
        main_procs.iter().map(|(p, _)| (p.pid, p)).collect();
    state
        .pending_sigterm_ms
        .retain(|pid, _| live_main.contains_key(pid));

    let expired: Vec<u32> = state
        .pending_sigterm_ms
        .iter()
        .filter_map(|(&pid, &sent_at)| {
            if sent_at <= now_ms && now_ms.saturating_sub(sent_at) >= PROCESS_SIGTERM_GRACE_MS {
                Some(pid)
            } else {
                None
            }
        })
        .collect();

    let mut killed = Vec::new();
    for pid in expired {
        state.pending_sigterm_ms.remove(&pid);
        if let Some(p) = live_main.get(&pid) {
            if proc_backend.send_signal(pid, ProcessSignal::SigKill).is_ok() {
                engine::tick_debug_record_close_action(
                    "process_sigkill",
                    &format!("{pid}:{}", p.comm),
                    reason,
                    caller,
                );
                killed.push(pid);
            }
        }
    }
    killed
}

#[allow(clippy::too_many_arguments)]
pub fn collect_open_browser_windows_with_backend(
    aw: &dyn platform::ActiveWindow,
    windows: &[crate::detector::WindowInfo],
    focused: Option<&crate::platform::WindowRecord>,
    proc_backend: Option<&dyn ProcessFallbackBackend>,
    state: &mut ProcessFallbackState,
    now_ms: i64,
) -> Vec<OpenBrowserWindowInfo> {
    let out = collect_open_browser_windows_from_focused(windows, focused);
    if aw.is_supported() || !out.is_empty() {
        return out;
    }
    let Some(pb) = proc_backend else {
        return out;
    };
    let current_uid = pb.current_uid();
    let procs = pb.list_processes();
    let main_procs = find_main_browser_processes(&procs, current_uid, std::process::id());
    let killed = escalate_pending_sigkills_on(
        pb,
        &main_procs,
        state,
        now_ms,
        "navegador_sem_extensao",
        "browser_guard::collect_open_browser_windows",
    );
    main_procs
        .into_iter()
        .filter(|(p, _)| !killed.contains(&p.pid))
        .map(|(p, fam)| OpenBrowserWindowInfo {
            family: fam.to_string(),
            title: String::new(),
            address: String::new(),
            pid: p.pid,
            is_private: false,
            is_foreground: false,
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub fn enforce_browser_guard_step_with_backends(
    enforcement_active: bool,
    apply_policies: bool,
    now_ms: i64,
    last_install_at_ms: Option<i64>,
    reports_ms: &HashMap<String, i64>,
    aw: &dyn platform::ActiveWindow,
    proc_backend: &dyn ProcessFallbackBackend,
    state: &mut ProcessFallbackState,
) -> bool {
    if !apply_policies {
        state.browser_opened_at_ms.clear();
        state.last_closed_for_missing_ext_ms.clear();
        state.pending_sigterm_ms.clear();
        return false;
    }
    if !enforcement_active {
        state.pending_sigterm_ms.clear();
    }
    let focused = aw.focused_window().ok().flatten();
    let records = aw.all_windows().unwrap_or_default();
    let win_infos: Vec<crate::detector::WindowInfo> = records
        .into_iter()
        .map(|r| crate::detector::WindowInfo {
            address: r.address,
            class: r.class.trim().to_lowercase(),
            initial_class: r.initial_class.trim().to_lowercase(),
            title: r.title.trim().to_string(),
            pid: r.pid,
        })
        .collect();

    if aw.is_supported() {
        let open = collect_open_browser_windows_from_focused(&win_infos, focused.as_ref());
        let mut open_families = std::collections::HashSet::new();
        for w in &open {
            open_families.insert(w.family.clone());
        }
        state.sync_open_families(&open_families, now_ms);
        if !enforcement_active {
            return false;
        }
        let mut acted = false;
        for fam in open_families {
            let last_rep = reports_ms.get(&fam).copied();
            let opened_at = state.browser_opened_at_ms.get(&fam).copied();
            if should_close_browser_without_extension(
                true,
                false,
                &fam,
                now_ms,
                last_rep,
                opened_at,
                false,
                None,
                last_install_at_ms,
            ) {
                for w in &win_infos {
                    let active = crate::detector::ActiveWindowDetails {
                        class: w.class.clone(),
                        initial_class: w.initial_class.clone(),
                        title: w.title.clone(),
                        pid: w.pid,
                        is_browser: w.is_browser(),
                    };
                    if engine::browser_family_for_window(&active)
                        .and_then(normalize_supported_browser_family)
                        == Some(fam.as_str())
                        && !w.address.is_empty()
                        && aw.close_window_by_address(&w.address).is_ok()
                    {
                        acted = true;
                    }
                }
                if acted {
                    state.record_closed_for_missing_extension(&fam, now_ms);
                }
            }
        }
        return acted;
    }

    let current_uid = proc_backend.current_uid();
    let procs = proc_backend.list_processes();
    let main_procs = find_main_browser_processes(&procs, current_uid, std::process::id());
    let sigkilled = if enforcement_active {
        escalate_pending_sigkills_on(
            proc_backend,
            &main_procs,
            state,
            now_ms,
            "navegador_sem_extensao",
            "browser_guard::enforce_browser_guard_step",
        )
    } else {
        Vec::new()
    };
    let mut acted = !sigkilled.is_empty();

    let remaining_main: Vec<(ProcessRecord, &'static str)> = main_procs
        .into_iter()
        .filter(|(p, _)| !sigkilled.contains(&p.pid))
        .collect();
    let mut open_families = std::collections::HashSet::new();
    for (_, fam) in &remaining_main {
        open_families.insert((*fam).to_string());
    }
    state.sync_open_families(&open_families, now_ms);
    if !enforcement_active {
        return false;
    }

    for fam in open_families {
        let last_rep = reports_ms.get(&fam).copied();
        let opened_at = state.browser_opened_at_ms.get(&fam).copied();
        if should_close_browser_without_extension(
            true,
            false,
            &fam,
            now_ms,
            last_rep,
            opened_at,
            false,
            None,
            last_install_at_ms,
        ) {
            let mut sent_for_fam = false;
            for (p, p_fam) in &remaining_main {
                if *p_fam != fam.as_str() {
                    continue;
                }
                if !state.pending_sigterm_ms.contains_key(&p.pid)
                    && proc_backend
                        .send_signal(p.pid, ProcessSignal::SigTerm)
                        .is_ok()
                {
                    state.pending_sigterm_ms.insert(p.pid, now_ms);
                    sent_for_fam = true;
                    acted = true;
                }
            }
            if sent_for_fam {
                state.record_closed_for_missing_extension(&fam, now_ms);
            }
        }
    }
    acted
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct FakeWindowBackend {
        supported: bool,
        focused: Option<platform::WindowRecord>,
        windows: Vec<platform::WindowRecord>,
        closed_addresses: parking_lot::Mutex<Vec<String>>,
    }

    impl FakeWindowBackend {
        fn gnome_wayland() -> Self {
            Self {
                supported: false,
                focused: None,
                windows: Vec::new(),
                closed_addresses: parking_lot::Mutex::new(Vec::new()),
            }
        }

        fn hyprland(win: platform::WindowRecord) -> Self {
            Self {
                supported: true,
                focused: Some(win.clone()),
                windows: vec![win],
                closed_addresses: parking_lot::Mutex::new(Vec::new()),
            }
        }
    }

    impl platform::ActiveWindow for FakeWindowBackend {
        fn is_supported(&self) -> bool {
            self.supported
        }
        fn focused_window(&self) -> Result<Option<platform::WindowRecord>, String> {
            Ok(self.focused.clone())
        }
        fn all_windows(&self) -> Result<Vec<platform::WindowRecord>, String> {
            Ok(self.windows.clone())
        }
        fn close_window_by_address(&self, address: &str) -> Result<(), String> {
            self.closed_addresses.lock().push(address.to_string());
            Ok(())
        }
        fn close_window_by_pid(&self, _pid: u32) -> Result<(), String> {
            Ok(())
        }
        fn close_window_by_class_pattern(&self, _class_pattern: &str) -> Result<(), String> {
            Ok(())
        }
        fn close_window_by_title(&self, _title: &str) -> Result<(), String> {
            Ok(())
        }
        fn is_screen_locked(&self) -> Result<bool, String> {
            Ok(false)
        }
    }

    struct FakeProcessBackend {
        uid: u32,
        processes: RefCell<Vec<ProcessRecord>>,
        signals: RefCell<Vec<(u32, ProcessSignal)>>,
        list_calls: RefCell<usize>,
        exit_on_sigterm: bool,
    }

    impl FakeProcessBackend {
        fn new(uid: u32, processes: Vec<ProcessRecord>, exit_on_sigterm: bool) -> Self {
            Self {
                uid,
                processes: RefCell::new(processes),
                signals: RefCell::new(Vec::new()),
                list_calls: RefCell::new(0),
                exit_on_sigterm,
            }
        }
    }

    impl ProcessFallbackBackend for FakeProcessBackend {
        fn current_uid(&self) -> u32 {
            self.uid
        }
        fn list_processes(&self) -> Vec<ProcessRecord> {
            *self.list_calls.borrow_mut() += 1;
            self.processes.borrow().clone()
        }
        fn send_signal(&self, pid: u32, signal: ProcessSignal) -> Result<(), String> {
            self.signals.borrow_mut().push((pid, signal));
            if signal == ProcessSignal::SigKill
                || (signal == ProcessSignal::SigTerm && self.exit_on_sigterm)
            {
                self.processes
                    .borrow_mut()
                    .retain(|p| p.pid != pid && p.ppid != pid);
            }
            Ok(())
        }
    }

    fn firefox_proc(pid: u32, ppid: u32, uid: u32, comm: &str, exe: &str) -> ProcessRecord {
        ProcessRecord {
            pid,
            ppid,
            uid,
            comm: comm.to_string(),
            exe_path: Some(exe.to_string()),
        }
    }

    #[test]
    fn process_name_mapping_excludes_chronos_and_maps_supported_families() {
        assert_eq!(browser_family_for_process("msedge.exe", None), Some("edge"));
        assert_eq!(browser_family_for_process("microsoft-edge", None), Some("edge"));
        assert_eq!(browser_family_for_process("brave", None), Some("brave"));
        assert_eq!(browser_family_for_process("chromium", None), Some("chromium"));
        assert_eq!(
            browser_family_for_process("chrome.exe", Some(r"C:\Chromium\Application\chrome.exe")),
            Some("chromium")
        );
        assert_eq!(
            browser_family_for_process("chrome.exe", Some(r"C:\Program Files\Google\Chrome\Application\chrome.exe")),
            Some("chrome")
        );
        assert_eq!(browser_family_for_process("firefox.exe", None), Some("firefox"));
        assert_eq!(browser_family_for_process("opera.exe", None), None);
        assert_eq!(browser_family_for_process("chronos_app.exe", None), None);
    }

    #[test]
    fn has_active_parental_guardian_rule_checks_mode_and_guardian_managed() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev_dev = crate::profile::is_dev();
        crate::profile::set_dev(false);
        let db_file = std::env::temp_dir().join(format!("chronos_bg_parental_{}.db", std::process::id()));
        let _ = std::fs::remove_file(&db_file);
        db::init_db(db_file.to_str().unwrap()).unwrap();

        assert!(!has_active_parental_guardian_rule());
        db::set_config("app_mode", "PARENTAL").unwrap();
        {
            let conn = db::get_conn().lock();
            conn.execute(
                "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, updated_at_utc, target_type, pattern, guardian_managed)
                 VALUES ('r1', 'YouTube', 600, 0, 'PARENTAL', 100, 'SITE', 'youtube.com', 1)",
                [],
            )
            .unwrap();
        }
        assert!(has_active_parental_guardian_rule());
        assert!(is_enforcement_active());

        // R1: dev profile without CHRONOS_DEV_APPLY_POLICIES=1 must disable enforcement
        // unless the env var is explicitly set in the runner environment.
        crate::profile::set_dev(true);
        if std::env::var("CHRONOS_DEV_APPLY_POLICIES").ok().as_deref() != Some("1") {
            assert!(!is_enforcement_active());
        }

        crate::profile::set_dev(prev_dev);
        let _ = std::fs::remove_file(&db_file);
    }

    #[test]
    fn collect_open_browser_windows_requires_visible_window() {
        assert!(collect_open_browser_windows_from(&[]).is_empty());

        let windows = vec![
            crate::detector::WindowInfo {
                address: "0x1".to_string(),
                class: "msedge".to_string(),
                initial_class: "msedge".to_string(),
                title: "New Tab - Microsoft Edge".to_string(),
                pid: 111,
            },
            crate::detector::WindowInfo {
                address: "0x2".to_string(),
                class: "firefox".to_string(),
                initial_class: "firefox".to_string(),
                title: "Nova guia - Navegação privada — Mozilla Firefox".to_string(),
                pid: 222,
            },
            crate::detector::WindowInfo {
                address: "0x3".to_string(),
                class: "opera".to_string(),
                initial_class: "opera".to_string(),
                title: "Opera".to_string(),
                pid: 333,
            },
        ];
        let found = collect_open_browser_windows_from(&windows);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].family, "edge");
        assert!(!found[0].is_private);
        assert_eq!(found[1].family, "firefox");
        assert!(found[1].is_private);
    }

    #[test]
    fn l_brw_05_a_gnome_wayland_firefox_without_heartbeat_sends_sigterm_to_main_pid() {
        let aw = FakeWindowBackend::gnome_wayland();
        let pb = FakeProcessBackend::new(
            1000,
            vec![firefox_proc(
                2000,
                1,
                1000,
                "firefox",
                "/snap/firefox/4848/usr/lib/firefox/firefox",
            )],
            true,
        );
        let mut state = ProcessFallbackState::default();
        let reports = HashMap::new();

        // t=0: detected via process fallback, within 20 s grace -> no signal
        let open = collect_open_browser_windows_with_backend(&aw, &[], None, Some(&pb), &mut state, 0);
        assert_eq!(open.len(), 1, "fallback deve enxergar firefox snap no GNOME Wayland");
        assert_eq!(open[0].family, "firefox");
        assert_eq!(open[0].pid, 2000);

        assert!(!enforce_browser_guard_step_with_backends(
            true,
            true,
            0,
            None,
            &reports,
            &aw,
            &pb,
            &mut state,
        ));
        assert!(pb.signals.borrow().is_empty());

        // t=21s (> 20s grace): SIGTERM sent to main PID
        assert!(enforce_browser_guard_step_with_backends(
            true,
            true,
            21_000,
            None,
            &reports,
            &aw,
            &pb,
            &mut state,
        ));
        assert_eq!(*pb.signals.borrow(), vec![(2000, ProcessSignal::SigTerm)]);
    }

    #[test]
    fn l_brw_05_b_gnome_wayland_recent_heartbeat_sends_nothing() {
        let aw = FakeWindowBackend::gnome_wayland();
        let pb = FakeProcessBackend::new(
            1000,
            vec![firefox_proc(
                2001,
                1,
                1000,
                "firefox-bin",
                "/app/lib/firefox/firefox-bin",
            )],
            true,
        );
        let mut state = ProcessFallbackState::default();
        let mut reports = HashMap::new();
        reports.insert("firefox".to_string(), 25_000);

        assert!(!enforce_browser_guard_step_with_backends(
            true,
            true,
            0,
            None,
            &reports,
            &aw,
            &pb,
            &mut state,
        ));
        assert!(!enforce_browser_guard_step_with_backends(
            true,
            true,
            30_000,
            None,
            &reports,
            &aw,
            &pb,
            &mut state,
        ));
        assert!(pb.signals.borrow().is_empty());
    }

    #[test]
    fn l_brw_05_c_other_uid_process_is_never_signaled() {
        let aw = FakeWindowBackend::gnome_wayland();
        let pb = FakeProcessBackend::new(
            1000,
            vec![firefox_proc(
                3001,
                1,
                1001,
                "firefox",
                "/usr/lib/firefox/firefox",
            )],
            true,
        );
        let mut state = ProcessFallbackState::default();
        let reports = HashMap::new();

        assert!(collect_open_browser_windows_with_backend(&aw, &[], None, Some(&pb), &mut state, 0).is_empty());
        assert!(!enforce_browser_guard_step_with_backends(
            true,
            true,
            0,
            None,
            &reports,
            &aw,
            &pb,
            &mut state,
        ));
        assert!(!enforce_browser_guard_step_with_backends(
            true,
            true,
            25_000,
            None,
            &reports,
            &aw,
            &pb,
            &mut state,
        ));
        assert!(pb.signals.borrow().is_empty());
    }

    #[test]
    fn l_brw_05_d_child_contentproc_processes_receive_no_signal_only_parent() {
        let aw = FakeWindowBackend::gnome_wayland();
        let pb = FakeProcessBackend::new(
            1000,
            vec![
                firefox_proc(
                    4000,
                    1,
                    1000,
                    "firefox",
                    "/snap/firefox/4848/usr/lib/firefox/firefox",
                ),
                firefox_proc(
                    4001,
                    4000,
                    1000,
                    "firefox",
                    "/snap/firefox/4848/usr/lib/firefox/firefox",
                ),
                firefox_proc(
                    4002,
                    4000,
                    1000,
                    "Isolated Web Co",
                    "/snap/firefox/4848/usr/lib/firefox/firefox",
                ),
            ],
            true,
        );
        let mut state = ProcessFallbackState::default();
        let reports = HashMap::new();

        let open = collect_open_browser_windows_with_backend(&aw, &[], None, Some(&pb), &mut state, 0);
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].pid, 4000);

        assert!(!enforce_browser_guard_step_with_backends(
            true,
            true,
            0,
            None,
            &reports,
            &aw,
            &pb,
            &mut state,
        ));
        assert!(enforce_browser_guard_step_with_backends(
            true,
            true,
            21_000,
            None,
            &reports,
            &aw,
            &pb,
            &mut state,
        ));
        assert_eq!(*pb.signals.borrow(), vec![(4000, ProcessSignal::SigTerm)]);
    }

    #[test]
    fn l_brw_05_e_hyprland_available_uses_old_window_path_and_skips_fallback() {
        let aw = FakeWindowBackend::hyprland(platform::WindowRecord {
            address: "0xdeadbeef".to_string(),
            class: "firefox".to_string(),
            initial_class: "firefox".to_string(),
            title: "Example — Mozilla Firefox".to_string(),
            pid: 5000,
            geometry: None,
            fullscreen: false,
            visibility: None,
        });
        let pb = FakeProcessBackend::new(
            1000,
            vec![firefox_proc(
                5000,
                1,
                1000,
                "firefox",
                "/usr/lib/firefox/firefox",
            )],
            true,
        );
        let mut state = ProcessFallbackState::default();
        let reports = HashMap::new();

        assert!(!enforce_browser_guard_step_with_backends(
            true,
            true,
            0,
            None,
            &reports,
            &aw,
            &pb,
            &mut state,
        ));
        assert!(enforce_browser_guard_step_with_backends(
            true,
            true,
            21_000,
            None,
            &reports,
            &aw,
            &pb,
            &mut state,
        ));
        assert_eq!(*aw.closed_addresses.lock(), vec!["0xdeadbeef"]);
        assert_eq!(*pb.list_calls.borrow(), 0, "fallback nao pode rodar com Hyprland ativo");
        assert!(pb.signals.borrow().is_empty());
    }

    #[test]
    fn l_brw_05_f_process_surviving_sigterm_receives_sigkill_after_5s_fake_clock() {
        let aw = FakeWindowBackend::gnome_wayland();
        let pb = FakeProcessBackend::new(
            1000,
            vec![firefox_proc(
                6000,
                1,
                1000,
                "firefox",
                "/usr/lib/firefox/firefox",
            )],
            false,
        );
        let mut state = ProcessFallbackState::default();
        let reports = HashMap::new();

        assert!(!enforce_browser_guard_step_with_backends(
            true,
            true,
            0,
            None,
            &reports,
            &aw,
            &pb,
            &mut state,
        ));
        // > 20 s without heartbeat -> SIGTERM
        assert!(enforce_browser_guard_step_with_backends(
            true,
            true,
            21_000,
            None,
            &reports,
            &aw,
            &pb,
            &mut state,
        ));
        assert_eq!(*pb.signals.borrow(), vec![(6000, ProcessSignal::SigTerm)]);

        // +4 s (< 5 s): still no SIGKILL
        assert!(!enforce_browser_guard_step_with_backends(
            true,
            true,
            25_000,
            None,
            &reports,
            &aw,
            &pb,
            &mut state,
        ));
        assert_eq!(*pb.signals.borrow(), vec![(6000, ProcessSignal::SigTerm)]);

        // +5 s (>= 5 s): SIGKILL sent
        assert!(enforce_browser_guard_step_with_backends(
            true,
            true,
            26_000,
            None,
            &reports,
            &aw,
            &pb,
            &mut state,
        ));
        assert_eq!(
            *pb.signals.borrow(),
            vec![
                (6000, ProcessSignal::SigTerm),
                (6000, ProcessSignal::SigKill),
            ]
        );
    }

    #[test]
    fn l_brw_05_g_unsupported_browser_not_in_list_receives_nothing() {
        let aw = FakeWindowBackend::gnome_wayland();
        let pb = FakeProcessBackend::new(
            1000,
            vec![
                firefox_proc(7000, 1, 1000, "opera", "/usr/bin/opera"),
                firefox_proc(7001, 1, 1000, "epiphany", "/usr/bin/epiphany"),
            ],
            true,
        );
        let mut state = ProcessFallbackState::default();
        let reports = HashMap::new();

        assert!(collect_open_browser_windows_with_backend(&aw, &[], None, Some(&pb), &mut state, 0).is_empty());
        assert!(!enforce_browser_guard_step_with_backends(
            true,
            true,
            0,
            None,
            &reports,
            &aw,
            &pb,
            &mut state,
        ));
        assert!(!enforce_browser_guard_step_with_backends(
            true,
            true,
            25_000,
            None,
            &reports,
            &aw,
            &pb,
            &mut state,
        ));
        assert!(pb.signals.borrow().is_empty());
    }

    #[test]
    fn l_brw_05_close_family_and_collect_escalate_sigterm_to_sigkill_and_respect_ab() {
        assert_eq!(
            browser_family_for_process_record(
                "MainThread",
                Some("/snap/firefox/4955/usr/lib/firefox/firefox")
            ),
            Some("firefox")
        );
        assert_eq!(
            browser_family_for_process_record("firefox-bin", None),
            Some("firefox")
        );
        assert_eq!(
            browser_family_for_process_record(
                "chrome",
                Some("/snap/chromium/2900/usr/lib/chromium-browser/chrome")
            ),
            Some("chromium")
        );

        let aw = FakeWindowBackend::gnome_wayland();
        let pb = FakeProcessBackend::new(
            1000,
            vec![
                firefox_proc(8000, 1, 1000, "firefox", "/snap/firefox/4955/usr/lib/firefox/firefox"),
                firefox_proc(8001, 8000, 1000, "firefox", "/snap/firefox/4955/usr/lib/firefox/firefox"),
            ],
            false,
        );
        let mut state = ProcessFallbackState::default();
        let reports = HashMap::new();

        // AB off -> never acts
        assert!(!enforce_browser_guard_step_with_backends(
            false,
            true,
            30_000,
            None,
            &reports,
            &aw,
            &pb,
            &mut state,
        ));
        assert!(pb.signals.borrow().is_empty());

        // close_browser_family_with_backend sends SIGTERM to main pid only,
        // and collect_open_browser_windows_with_backend escalates to SIGKILL after 5s
        assert!(close_browser_family_with_backend(
            "firefox",
            false,
            None,
            &aw,
            &[],
            Some(&pb),
            &mut state,
            10_000,
        ));
        assert_eq!(*pb.signals.borrow(), vec![(8000, ProcessSignal::SigTerm)]);

        let still_open = collect_open_browser_windows_with_backend(
            &aw,
            &[],
            None,
            Some(&pb),
            &mut state,
            14_999,
        );
        assert_eq!(still_open.len(), 1);
        assert_eq!(*pb.signals.borrow(), vec![(8000, ProcessSignal::SigTerm)]);

        let after_kill = collect_open_browser_windows_with_backend(
            &aw,
            &[],
            None,
            Some(&pb),
            &mut state,
            15_000,
        );
        assert!(after_kill.is_empty());
        assert_eq!(
            *pb.signals.borrow(),
            vec![
                (8000, ProcessSignal::SigTerm),
                (8000, ProcessSignal::SigKill),
            ]
        );
    }

    #[test]
    fn breath_falseclose_pure_table_fails_before_fix() {
        let now: i64 = 1_700_000_000_000;
        let sec = 1_000_i64;
        let hour = 3_600 * sec;

        // 1. Aberto há 5 s, sem relato, respiro pendente -> não fecha
        assert!(!should_close_browser_without_extension_or_breath(
            false,
            false,
            "firefox",
            now,
            None,
            Some(now - 5 * sec),
            false,
            None,
            None,
            true,
            true,
        ));

        // 2. 19,9 s -> não fecha; 20,1 s -> fecha
        assert!(!should_close_browser_without_extension_or_breath(
            false,
            false,
            "firefox",
            now,
            None,
            Some(now - 19_900),
            false,
            None,
            None,
            true,
            true,
        ));
        assert!(should_close_browser_without_extension_or_breath(
            false,
            false,
            "firefox",
            now,
            None,
            Some(now - 20_100),
            false,
            None,
            None,
            true,
            true,
        ));

        // 3. Aberto há 5 s com relato -> não fecha
        assert!(!should_close_browser_without_extension_or_breath(
            false,
            false,
            "firefox",
            now,
            Some(now - 2 * sec),
            Some(now - 5 * sec),
            false,
            None,
            None,
            true,
            true,
        ));

        // 4. Aberto há 1 h, relato vencido -> fecha
        assert!(should_close_browser_without_extension_or_breath(
            false,
            false,
            "firefox",
            now,
            Some(now - 25 * sec),
            Some(now - hour),
            false,
            None,
            None,
            true,
            true,
        ));

        // 5. Relógio para trás/para frente -> sem folga infinita
        assert!(should_close_browser_without_extension_or_breath(
            false,
            false,
            "firefox",
            now,
            None,
            Some(now + hour),
            false,
            None,
            None,
            true,
            true,
        ));
        assert!(should_close_browser_without_extension_or_breath(
            false,
            false,
            "firefox",
            now,
            None,
            Some(now - hour),
            false,
            None,
            None,
            true,
            true,
        ));

        // 6. Hora de abertura desconhecida na função pura -> fecha
        assert!(should_close_browser_without_extension_or_breath(
            false,
            false,
            "firefox",
            now,
            None,
            None,
            false,
            None,
            None,
            true,
            true,
        ));

        // 11. AB ligado -> mantém tabela atual
        assert!(!should_close_browser_without_extension_or_breath(
            true,
            false,
            "firefox",
            now,
            None,
            Some(now - 5 * sec),
            false,
            None,
            None,
            false,
            false,
        ));
        assert!(should_close_browser_without_extension_or_breath(
            true,
            false,
            "firefox",
            now,
            None,
            Some(now - 21 * sec),
            false,
            None,
            None,
            false,
            false,
        ));

        // 12. Navegador fora de foco -> não fecha (AB off)
        assert!(!should_close_browser_without_extension_or_breath(
            false,
            false,
            "firefox",
            now,
            None,
            Some(now - 25 * sec),
            false,
            None,
            None,
            false,
            true,
        ));
    }

    #[test]
    fn breath_falseclose_state_tracks_open_and_reopen_cooldown() {
        let aw = FakeWindowBackend::gnome_wayland();
        let pb = FakeProcessBackend::new(
            1000,
            vec![firefox_proc(
                9000,
                1,
                1000,
                "firefox",
                "/usr/lib/firefox/firefox",
            )],
            true,
        );
        let mut state = ProcessFallbackState::default();
        let reports = HashMap::new();

        // 10. AB off: browser já aberto ao iniciar -> registra hora de abertura uma única vez
        assert!(!enforce_browser_guard_step_with_backends(
            false,
            true,
            1_000_000,
            None,
            &reports,
            &aw,
            &pb,
            &mut state,
        ));
        assert_eq!(state.browser_opened_at_ms.get("firefox").copied(), Some(1_000_000));

        // 7. Nova aba/janela aos 15 s não renova
        assert!(!enforce_browser_guard_step_with_backends(
            false,
            true,
            1_015_000,
            None,
            &reports,
            &aw,
            &pb,
            &mut state,
        ));
        assert_eq!(state.browser_opened_at_ms.get("firefox").copied(), Some(1_000_000));

        // 8. Dois navegadores: cada um com sua hora
        pb.processes.borrow_mut().push(firefox_proc(
            9001,
            1,
            1000,
            "msedge",
            "/usr/bin/msedge",
        ));
        assert!(!enforce_browser_guard_step_with_backends(
            false,
            true,
            1_015_000,
            None,
            &reports,
            &aw,
            &pb,
            &mut state,
        ));
        assert_eq!(state.browser_opened_at_ms.get("firefox").copied(), Some(1_000_000));
        assert_eq!(state.browser_opened_at_ms.get("edge").copied(), Some(1_015_000));

        // 9. Fechamento por falta de extensão + reabertura em 10 s (sem folga) vs 61 s (com folga)
        state.record_closed_for_missing_extension("firefox", 1_021_000);
        let open_ff: std::collections::HashSet<String> = ["firefox".to_string()].into_iter().collect();
        state.sync_open_families(&open_ff, 1_031_000); // 10 s depois
        let opened_reopen_10s = state.browser_opened_at_ms.get("firefox").copied();
        assert!(should_close_browser_for_pending_breath(
            "firefox",
            1_031_000,
            None,
            opened_reopen_10s,
            None,
            true,
            true,
        ));

        state.record_closed_for_missing_extension("firefox", 1_031_000);
        state.sync_open_families(&std::collections::HashSet::new(), 1_040_000);
        state.sync_open_families(&open_ff, 1_092_000); // 61 s depois
        let opened_reopen_61s = state.browser_opened_at_ms.get("firefox").copied();
        assert_eq!(opened_reopen_61s, Some(1_092_000));
        assert!(!should_close_browser_for_pending_breath(
            "firefox",
            1_092_000,
            None,
            opened_reopen_61s,
            None,
            true,
            true,
        ));

        // 5. Relógio para trás ajusta para o novo agora (sem folga infinita)
        state.sync_open_families(&open_ff, 500_000);
        assert_eq!(state.browser_opened_at_ms.get("firefox").copied(), Some(500_000));
    }
}
