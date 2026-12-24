//! Windows platform backend (W1 + W2): ActiveWindow, ProcessInfo (with `chronos-guard`
//! named-pipe elevation fallback for terminating elevated processes), TrayIcon
//! (`Shell_NotifyIconW`), Notifier (tray balloon fallback), multi-monitor click-through
//! layered Overlay, borderless topmost PillHost, and `chronos-guard` IPC/hosts/Firefox policies.

#[path = "windows_admin_contract.rs"]
pub mod admin_contract;
#[path = "windows_guard.rs"]
pub mod guard;
#[path = "windows_overlay.rs"]
pub mod overlay;
#[path = "windows_pill.rs"]
pub mod pill;
#[path = "windows_shader.rs"]
pub mod shader;

use super::{
    ActiveWindow, AdminContract, NotificationRequest, Notifier, NotifyUrgency, Overlay, PillHost,
    Platform, ProcessInfo, ScreenCapture, ScreenShader, TrayIcon, UnsupportedBackend,
};

/// Application User Model ID registered by the Inno Setup installer (`chronos.iss`)
/// on the Start Menu shortcut and under `Software\Classes\AppUserModelId` so WinRT
/// `ToastNotificationManager` can deliver native Windows 10 (1809+) / 11 toasts.
pub const CHRONOS_AUMID: &str = "Chronos.Focus.App";

pub struct WindowsPlatform;

pub static WINDOWS_PLATFORM: WindowsPlatform = WindowsPlatform;

impl Platform for WindowsPlatform {
    fn name(&self) -> &'static str {
        "windows"
    }

    fn active_window(&self) -> &dyn ActiveWindow {
        #[cfg(target_os = "windows")]
        {
            &imp::WIN_ACTIVE_WINDOW
        }
        #[cfg(not(target_os = "windows"))]
        {
            &UnsupportedBackend
        }
    }

    fn screen_capture(&self) -> &dyn ScreenCapture {
        &UnsupportedBackend
    }

    fn notifier(&self) -> &dyn Notifier {
        #[cfg(target_os = "windows")]
        {
            &imp::WIN_NOTIFIER
        }
        #[cfg(not(target_os = "windows"))]
        {
            &UnsupportedBackend
        }
    }

    fn process_info(&self) -> &dyn ProcessInfo {
        #[cfg(target_os = "windows")]
        {
            &imp::WIN_PROCESS_INFO
        }
        #[cfg(not(target_os = "windows"))]
        {
            &UnsupportedBackend
        }
    }

    fn overlay(&self) -> &dyn Overlay {
        #[cfg(target_os = "windows")]
        {
            &overlay::imp::WIN_OVERLAY
        }
        #[cfg(not(target_os = "windows"))]
        {
            &UnsupportedBackend
        }
    }

    fn tray_icon(&self) -> &dyn TrayIcon {
        #[cfg(target_os = "windows")]
        {
            &imp::WIN_TRAY_ICON
        }
        #[cfg(not(target_os = "windows"))]
        {
            &UnsupportedBackend
        }
    }

    fn pill_host(&self) -> &dyn PillHost {
        #[cfg(target_os = "windows")]
        {
            &pill::imp::WIN_PILL_HOST
        }
        #[cfg(not(target_os = "windows"))]
        {
            &UnsupportedBackend
        }
    }

    fn admin_contract(&self) -> &dyn AdminContract {
        #[cfg(target_os = "windows")]
        {
            &admin_contract::WIN_ADMIN_CONTRACT
        }
        #[cfg(not(target_os = "windows"))]
        {
            &UnsupportedBackend
        }
    }

    fn screen_shader(&self) -> &dyn ScreenShader {
        #[cfg(target_os = "windows")]
        {
            &shader::imp::WIN_SCREEN_SHADER
        }
        #[cfg(not(target_os = "windows"))]
        {
            &UnsupportedBackend
        }
    }
}

// ---------------------------------------------------------------------------
// Pure helpers (shared across platforms & unit-tested on Linux)

pub(crate) fn basename_from_windows_path(path: &str) -> &str {
    let trimmed = path.trim().trim_end_matches(['\\', '/']);
    trimmed
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(trimmed)
}

pub(crate) fn normalize_windows_class(exe_or_path: &str) -> String {
    let base = basename_from_windows_path(exe_or_path).to_ascii_lowercase();
    base.strip_suffix(".exe").unwrap_or(&base).to_string()
}

pub(crate) fn format_hwnd_address(raw: isize) -> String {
    format!("0x{:x}", raw as usize)
}

pub(crate) fn parse_hwnd_address(address: &str) -> Option<isize> {
    let s = address.trim();
    let hex = s
        .strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .unwrap_or(s);
    if hex.is_empty() {
        return None;
    }
    usize::from_str_radix(hex, 16).ok().map(|v| v as isize)
}

/// Encodes `s` into a NUL-terminated fixed-size UTF-16 buffer without splitting
/// surrogate pairs at the truncation boundary.
pub(crate) fn encode_utf16_fixed<const N: usize>(s: &str) -> [u16; N] {
    let mut buf = [0u16; N];
    if N == 0 {
        return buf;
    }
    let max_units = N - 1;
    let mut len = 0usize;
    for ch in s.chars() {
        let needed = ch.len_utf16();
        if len + needed > max_units {
            break;
        }
        let mut tmp = [0u16; 2];
        let encoded = ch.encode_utf16(&mut tmp);
        buf[len..len + encoded.len()].copy_from_slice(encoded);
        len += encoded.len();
    }
    buf[len] = 0;
    buf
}

pub(crate) fn decode_utf16_nul(slice: &[u16]) -> String {
    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    String::from_utf16_lossy(&slice[..end])
}

pub(crate) fn process_matches_pattern(exe_name: &str, exe_path: Option<&str>, pattern: &str) -> bool {
    let pat = pattern.trim();
    if pat.is_empty() || guard::is_protected_system_process(exe_name, exe_path) {
        return false;
    }
    let name_l = exe_name.trim().to_ascii_lowercase();
    let exe_path_l = exe_path.map(|p| p.trim().to_ascii_lowercase()).unwrap_or_default();
    let pat_l = pat.to_ascii_lowercase();
    if pat_l.contains(['\\', '/']) {
        if !exe_path_l.is_empty()
            && exe_path_l.replace('/', "\\") == pat_l.replace('/', "\\")
        {
            return true;
        }
        let pat_base = basename_from_windows_path(&pat_l);
        let pat_stem = pat_base.strip_suffix(".exe").unwrap_or(pat_base);
        return crate::detector::process_identity_matches(pat_stem, &name_l, &exe_path_l);
    }
    let clean = crate::detector::extract_binary_basename(&pat_l);
    crate::detector::process_identity_matches(&clean, &name_l, &exe_path_l)
}

pub(crate) fn windows_class_matches_close_pattern(
    win_class: &str,
    win_initial_class: &str,
    class_pattern: &str,
) -> bool {
    let pat = class_pattern.trim().to_lowercase();
    let pat_stem = pat.strip_suffix(".exe").unwrap_or(&pat);
    if pat_stem.is_empty()
        || crate::self_guard::is_chronos_app_target(pat_stem)
        || crate::self_guard::is_chronos_window(win_class, win_initial_class)
    {
        return false;
    }
    let c = win_class.trim().to_lowercase();
    let ic = win_initial_class.trim().to_lowercase();
    if crate::detector::is_browser_class(&c) || crate::detector::is_browser_class(&ic) {
        return false;
    }
    let c_stem = c.strip_suffix(".exe").unwrap_or(&c);
    let ic_stem = ic.strip_suffix(".exe").unwrap_or(&ic);
    (!c_stem.is_empty() && c_stem == pat_stem) || (!ic_stem.is_empty() && ic_stem == pat_stem)
}

pub(crate) fn windows_title_matches_close_pattern(win_title: &str, title_pattern: &str) -> bool {
    let pat = title_pattern.trim().to_lowercase();
    let t = win_title.trim().to_lowercase();
    if pat.is_empty()
        || t.is_empty()
        || crate::self_guard::is_chronos_app_target(&pat)
        || crate::self_guard::is_chronos_block_page_title(&pat)
        || crate::self_guard::is_chronos_block_page_title(&t)
    {
        return false;
    }
    t == pat
}

/// Normalizes a Windows SMTC `SourceAppUserModelId` into an MPRIS-compatible player name.
pub fn normalize_smtc_source_app(aumid: &str) -> String {
    let trimmed = aumid.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_ascii_lowercase();

    // Mozilla Firefox Windows installations register deterministic CityHash AUMIDs.
    if matches!(
        lower.as_str(),
        "308046b0af4a39cb" | "6f193ccc56814779" | "e7cf176e110c211b"
    ) {
        return "firefox".to_string();
    }

    // Store / UWP AUMIDs follow `<PackageName>_<PublisherId>!<AppId>`.
    if let Some((pkg_family, app_id)) = lower.split_once('!') {
        let pkg_name = match pkg_family.rsplit_once('_') {
            Some((prefix, pub_id)) if pub_id.len() >= 8 && pub_id.chars().all(|c| c.is_ascii_alphanumeric()) => prefix,
            _ => pkg_family,
        };
        let app_clean = app_id.trim();
        let pkg_clean = pkg_name.trim();
        if !app_clean.is_empty() && app_clean != "app" && !pkg_clean.contains(app_clean) {
            return format!("{pkg_clean} {app_clean}").trim().to_string();
        }
        return pkg_clean.to_string();
    }

    if lower.contains(['\\', '/']) || lower.ends_with(".exe") {
        return normalize_windows_class(trimmed);
    }
    lower
}

/// Converts a Windows SMTC session snapshot into the 5-column vector consumed by
/// `ActivityDetector::match_media_with_snapshots` (same shape as `playerctl` MPRIS rows).
pub fn smtc_session_to_playing_line(
    is_playing: bool,
    source_app_id: &str,
    title: &str,
    artist: &str,
    subtitle: &str,
) -> Option<Vec<String>> {
    if !is_playing {
        return None;
    }
    let player = normalize_smtc_source_app(source_app_id);
    let clean_title = if !title.trim().is_empty() {
        title.trim().to_string()
    } else if !artist.trim().is_empty() {
        artist.trim().to_string()
    } else {
        subtitle.trim().to_string()
    };
    Some(vec![
        "Playing".to_string(),
        player,
        clean_title,
        String::new(),
        String::new(),
    ])
}

/// Resolves the Windows `app.json` state file path (`%LOCALAPPDATA%\chronos[-dev]\app.json`).
pub(crate) fn windows_app_state_path_for(
    local_app_data: Option<&str>,
    user_profile: Option<&str>,
    is_dev: bool,
) -> std::path::PathBuf {
    let dir_name = crate::profile::data_dir_name_for(is_dev);
    if let Some(base) = local_app_data
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| user_profile.map(str::trim).filter(|s| !s.is_empty()))
    {
        return std::path::PathBuf::from(base).join(dir_name).join("app.json");
    }
    crate::profile::data_dir().join("app.json")
}

#[cfg(target_os = "windows")]
pub(crate) fn windows_app_state_path() -> std::path::PathBuf {
    let local = std::env::var("LOCALAPPDATA").ok();
    let user = std::env::var("USERPROFILE").ok();
    windows_app_state_path_for(local.as_deref(), user.as_deref(), crate::profile::is_dev())
}

/// Renders a 64x64 RGBA8 badge (rounded colored square by urgency + optional label).
pub(crate) fn render_badge_rgba(label: &str, urgency: u8, font: Option<&fontdue::Font>) -> Vec<u8> {
    const N: u32 = 64;
    let mut rgba = vec![0u8; (N * N * 4) as usize];
    let bg: (f32, f32, f32) = match urgency {
        2 => (220.0, 38.0, 38.0),
        1 => (217.0, 119.0, 6.0),
        _ => (13.0, 148.0, 136.0),
    };
    let r = 14.0f32;
    for y in 0..N {
        for x in 0..N {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let cx = fx.clamp(r, N as f32 - r);
            let cy = fy.clamp(r, N as f32 - r);
            let d = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
            let cov = (r - d + 0.5).clamp(0.0, 1.0);
            let i = ((y * N + x) * 4) as usize;
            rgba[i] = bg.0 as u8;
            rgba[i + 1] = bg.1 as u8;
            rgba[i + 2] = bg.2 as u8;
            rgba[i + 3] = (255.0 * cov) as u8;
        }
    }

    let Some(font) = font else {
        return rgba;
    };
    if label.trim().is_empty() {
        return rgba;
    }

    let text_width = |px: f32| -> f32 {
        label.chars().map(|c| font.metrics(c, px).advance_width).sum()
    };
    let mut px = 46.0f32;
    while px > 18.0 && text_width(px) > N as f32 - 8.0 {
        px -= 2.0;
    }
    let line = font.horizontal_line_metrics(px);
    let ascent = line.map_or(px * 0.8, |l| l.ascent);
    let descent = line.map_or(-px * 0.2, |l| l.descent);
    let baseline = (N as f32 + ascent + descent) / 2.0;
    let mut pen = (N as f32 - text_width(px)) / 2.0;
    for ch in label.chars() {
        let (m, bitmap) = font.rasterize(ch, px);
        let gx = (pen + m.xmin as f32).round() as i32;
        let gy = (baseline - m.height as f32 - m.ymin as f32).round() as i32;
        for by in 0..m.height {
            for bx in 0..m.width {
                let cov = bitmap[by * m.width + bx] as f32 / 255.0;
                let (x, y) = (gx + bx as i32, gy + by as i32);
                if cov > 0.0 && x >= 0 && y >= 0 && (x as u32) < N && (y as u32) < N {
                    let i = ((y as u32 * N + x as u32) * 4) as usize;
                    for c in 0..3 {
                        rgba[i + c] = (255.0 * cov + rgba[i + c] as f32 * (1.0 - cov)) as u8;
                    }
                }
            }
        }
        pen += m.advance_width;
    }
    rgba
}

/// Minimal PNG encoder (RGBA8, no filter, zlib through flate2).
pub(crate) fn encode_png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    use std::io::Write;
    fn crc32(data: &[u8]) -> u32 {
        let mut c = 0xFFFF_FFFFu32;
        for &b in data {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
        !c
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend_from_slice(data);
        out.extend(&body);
        out.extend(crc32(&body).to_be_bytes());
    }
    let mut raw = Vec::with_capacity(((w * 4 + 1) * h) as usize);
    for row in rgba.chunks((w * 4) as usize) {
        raw.push(0);
        raw.extend_from_slice(row);
    }
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    let _ = z.write_all(&raw);
    let idat = z.finish().unwrap_or_default();
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend(w.to_be_bytes());
    ihdr.extend(h.to_be_bytes());
    ihdr.extend([8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &idat);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// Escapes special XML characters and strips illegal XML 1.0 control characters
/// for safe embedding inside a WinRT Toast `<text>` element.
pub fn escape_toast_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c == '\t' || c == '\n' || c == '\r' || (c as u32) >= 0x20 => out.push(c),
            _ => {}
        }
    }
    out
}

/// Builds a Windows 10 (1809+) / 11 `ToastGeneric` XML document for WinRT
/// `ToastNotificationManager`.
pub fn build_toast_xml(summary: &str, body: &str, urgency: NotifyUrgency) -> String {
    let duration = match urgency {
        NotifyUrgency::Critical => "long",
        NotifyUrgency::Normal | NotifyUrgency::Low => "short",
    };
    let audio = match urgency {
        NotifyUrgency::Low => "<audio silent=\"true\"/>",
        NotifyUrgency::Normal | NotifyUrgency::Critical => "",
    };
    let title_esc = escape_toast_xml(summary);
    let body_esc = escape_toast_xml(body);
    format!(
        "<toast duration=\"{duration}\"><visual><binding template=\"ToastGeneric\"><text>{title_esc}</text><text>{body_esc}</text></binding></visual>{audio}</toast>"
    )
}

/// Tries to deliver `req` via WinRT `ToastNotificationManager` first (`try_toast`),
/// falling back to the classic `Shell_NotifyIconW` tray balloon (`try_balloon`) if
/// WinRT toast delivery fails (e.g., unpackaged dev run without the Start Menu AUMID shortcut).
pub(crate) fn notify_with_fallback<T, B>(
    req: NotificationRequest<'_>,
    mut try_toast: T,
    mut try_balloon: B,
) -> Result<(), String>
where
    T: FnMut(NotificationRequest<'_>) -> Result<(), String>,
    B: FnMut(NotificationRequest<'_>) -> Result<(), String>,
{
    match try_toast(req.clone()) {
        Ok(()) => Ok(()),
        Err(toast_err) => try_balloon(req).map_err(|balloon_err| {
            format!("WinRT toast failed ({toast_err}); tray balloon fallback failed ({balloon_err})")
        }),
    }
}

// ---------------------------------------------------------------------------
// Installed applications discovery helpers (shared with unit tests)

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WindowsAppCandidate {
    pub name: String,
    pub exec: String,
    pub exe_path: String,
    pub icon_source: String,
    pub icon_index: i32,
}

/// Parses a Windows `DisplayIcon` / `.lnk` icon string (`"C:\App\app.exe,0"` or
/// `"\"C:\App\app.exe\",-1"`) into `(clean_path, icon_index)`.
pub(crate) fn parse_windows_display_icon(raw: &str) -> (String, i32) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (String::new(), 0);
    }
    if let Some(after_open) = trimmed.strip_prefix('"') {
        if let Some((path, rest)) = after_open.split_once('"') {
            let idx = rest
                .trim()
                .trim_start_matches(',')
                .trim()
                .parse::<i32>()
                .unwrap_or(0);
            return (path.trim().to_string(), idx);
        }
    }
    if let Some((left, right)) = trimmed.rsplit_once(',') {
        if let Ok(idx) = right.trim().parse::<i32>() {
            return (left.trim().trim_matches('"').to_string(), idx);
        }
    }
    (trimmed.trim_matches('"').to_string(), 0)
}

pub(crate) fn expand_windows_env_vars_with<F>(input: &str, mut lookup: F) -> String
where
    F: FnMut(&str) -> Option<String>,
{
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('%') {
            let var_name = &after[..end];
            if !var_name.is_empty() {
                if let Some(val) = lookup(var_name) {
                    out.push_str(&val);
                    rest = &after[end + 1..];
                    continue;
                }
            }
            out.push('%');
            out.push_str(var_name);
            out.push('%');
            rest = &after[end + 1..];
        } else {
            out.push('%');
            rest = after;
            break;
        }
    }
    out.push_str(rest);
    out
}

pub(crate) fn is_uninstaller_or_helper_exe(exe_or_path: &str) -> bool {
    let base = basename_from_windows_path(exe_or_path).to_ascii_lowercase();
    let stem = base.strip_suffix(".exe").unwrap_or(&base);
    stem.is_empty()
        || stem == "msiexec"
        || stem == "rundll32"
        || stem == "regsvr32"
        || stem.starts_with("unins")
        || stem.starts_with("uninstall")
        || stem.contains("uninst")
        || stem.starts_with("setup")
        || stem.starts_with("crashpad")
        || stem.ends_with("updater")
        || stem.ends_with("helper")
}

pub(crate) fn should_skip_windows_uninstall_entry(
    display_name: &str,
    system_component: bool,
    has_parent_key: bool,
    is_uninstall_only: bool,
) -> bool {
    let n = display_name.trim().to_ascii_lowercase();
    if n.is_empty() || system_component || has_parent_key || is_uninstall_only {
        return true;
    }
    n.starts_with("uninstall ")
        || n.starts_with("desinstalar ")
        || n.starts_with("update for ")
        || n.starts_with("security update ")
        || n.starts_with("kb") && n[2..].chars().all(|c| c.is_ascii_digit())
        || n.contains("visual c++") && n.contains("redistributable")
        || n.contains(".net desktop runtime")
        || n.contains(".net runtime")
        || n.contains("windows sdk")
}

pub(crate) fn infer_windows_app_tags(name: &str, exe_or_path: &str) -> String {
    let combined = format!(
        "{} {}",
        name.trim().to_ascii_lowercase(),
        exe_or_path.trim().to_ascii_lowercase()
    );
    let mut tags: Vec<&'static str> = Vec::new();
    let mut push = |t: &'static str| {
        if !tags.contains(&t) {
            tags.push(t);
        }
    };

    if ["msedge", "chrome", "firefox", "brave", "opera", "vivaldi", "zen", "librewolf", "waterfox", "floorp"]
        .iter()
        .any(|k| combined.contains(k))
    {
        push("Navegadores");
    }
    if ["steam", "epic", "gog", "riot", "battle.net", "ubisoft", "ea app", "minecraft", "roblox", "xbox"]
        .iter()
        .any(|k| combined.contains(k))
    {
        push("Jogos");
    }
    if ["discord", "teams", "slack", "zoom", "whatsapp", "telegram", "skype", "signal", "thunderbird"]
        .iter()
        .any(|k| combined.contains(k))
    {
        push("Comunicação");
    }
    if ["vscode", "visual studio", "code.exe", "windowsterminal", "wt.exe", "powershell", "cmd.exe", "git", "rust", "python", "intellij", "pycharm"]
        .iter()
        .any(|k| combined.contains(k))
    {
        push("Desenvolvimento");
    }
    if ["spotify", "vlc", "obs", "itunes", "audacity", "mpv", "media player", "foobar"]
        .iter()
        .any(|k| combined.contains(k))
    {
        push("Mídia");
    }
    if ["word", "excel", "powerpoint", "onenote", "outlook", "libreoffice", "acrobat", "foxit", "notion", "obsidian"]
        .iter()
        .any(|k| combined.contains(k))
    {
        push("Escritório");
    }
    if ["notepad", "calc", "mspaint", "paint", "snipping", "7-zip", "7zfm", "winrar", "explorer"]
        .iter()
        .any(|k| combined.contains(k))
    {
        push("Utilitários");
    }
    if tags.is_empty() {
        return "Outros".to_string();
    }
    tags.join(",")
}

/// Returns true for broad Windows/Program Files roots where scanning all `.exe` files is slow and noisy.
pub(crate) fn is_broad_windows_dir(dir: &std::path::Path) -> bool {
    let norm = dir
        .to_string_lossy()
        .trim()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase();
    if norm.is_empty() {
        return true;
    }
    if norm.len() <= 3 && norm.ends_with(':') {
        return true;
    }
    norm.ends_with("\\windows")
        || norm.ends_with("\\windows\\system32")
        || norm.ends_with("\\windows\\syswow64")
        || norm.ends_with("\\program files")
        || norm.ends_with("\\program files (x86)")
        || norm.ends_with("\\programdata")
        || norm.contains("\\windows kits\\")
}

/// Skips known Appx runtime/framework/system packages before opening `AppxManifest.xml`.
pub(crate) fn should_skip_appx_package(subkey: &str, pkg_root: &str) -> bool {
    let root_lower = pkg_root.replace('/', "\\").to_ascii_lowercase();
    if root_lower.contains("\\windows\\systemapps\\")
        || root_lower.contains("\\windows\\immersivecontrolpanel\\")
        || root_lower.contains("\\windows kits\\")
    {
        return true;
    }
    let sub_lower = subkey.trim().to_ascii_lowercase();
    const SKIP_PREFIXES: &[&str] = &[
        "microsoft.vclibs.",
        "microsoft.net.",
        "microsoft.ui.xaml.",
        "microsoft.windowsappruntime.",
        "microsoft.directx",
        "microsoft.services.store.",
        "microsoft.advertising.",
        "microsoft.aad.brokerplugin_",
        "microsoft.accountscontrol_",
        "microsoft.asynctextservice_",
        "microsoft.bioenrollment_",
        "microsoft.creddialoghost_",
        "microsoft.ecapp_",
        "microsoft.lockapp_",
        "microsoft.win32webviewhost_",
        "microsoft.xboxidentityprovider_",
        "microsoft.xboxspeechtotextoverlay_",
        "microsoftwindows.client.",
        "windows.immersivecontrolpanel_",
        "windows.cbspreview_",
        "windows.printdialog_",
    ];
    if SKIP_PREFIXES.iter().any(|p| sub_lower.starts_with(p)) {
        return true;
    }
    sub_lower.contains(".framework_") || sub_lower.contains("_framework_")
}

/// Scans top-level `.exe` files in `dir` and picks the best executable matching `display_name`.
pub(crate) fn pick_best_exe_in_dir(dir: &std::path::Path, display_name: &str) -> Option<std::path::PathBuf> {
    if is_broad_windows_dir(dir) {
        return None;
    }
    let entries = std::fs::read_dir(dir).ok()?;
    let norm_name: String = display_name
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    let mut candidates: Vec<(i32, std::path::PathBuf)> = Vec::new();
    for entry in entries.flatten().take(200) {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let ext_ok = p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
        if !ext_ok {
            continue;
        }
        let fname = p.file_name().and_then(|f| f.to_str()).unwrap_or("");
        if is_uninstaller_or_helper_exe(fname) {
            continue;
        }
        let stem: String = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect();
        let score = if !norm_name.is_empty() && stem == norm_name {
            100
        } else if !norm_name.is_empty() && (stem.contains(&norm_name) || norm_name.contains(&stem)) && stem.len() >= 3 {
            50
        } else {
            10
        };
        candidates.push((score, p));
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    candidates.into_iter().next().map(|(_, p)| p)
}

pub(crate) fn is_raw_windows_resource_name(name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("@{") || lower.contains("ms-resource:") {
        return true;
    }
    // Bare GUID package identifiers such as `1527c705-839a-4527-99ab-974677102b34`.
    let parts: Vec<&str> = lower.split('-').collect();
    parts.len() == 5
        && [8, 4, 4, 4, 12]
            .iter()
            .zip(parts.iter())
            .all(|(len, p)| p.len() == *len && p.chars().all(|c| c.is_ascii_hexdigit()))
}

pub(crate) fn is_internal_windows_system_app(name: &str, exec: &str, exe_path: &str) -> bool {
    if is_raw_windows_resource_name(name) {
        return true;
    }
    let name_lower = name.trim().to_ascii_lowercase();
    if name_lower == "actionsmcphost"
        || name_lower.starts_with("application verifier")
        || name_lower == "administrative tools"
        || name_lower == "control panel"
        || name_lower.starts_with("documentation for ")
        || name_lower.starts_with("sample desktop apps")
        || name_lower.starts_with("sample uwp apps")
        || name_lower.starts_with("tools for desktop apps")
        || name_lower.starts_with("tools for uwp apps")
        || name_lower == "windows software development kit"
        || name_lower == "windows app cert kit"
        || name_lower == "debuggable package manager"
        || name_lower == "git release notes"
    {
        return true;
    }
    let path_lower = exe_path.trim().replace('/', "\\").to_ascii_lowercase();
    if path_lower.contains("\\windows\\systemapps\\")
        || path_lower.contains("\\windows\\immersivecontrolpanel\\")
        || path_lower.contains("\\windows kits\\")
    {
        return true;
    }
    let base = basename_from_windows_path(exec).to_ascii_lowercase();
    let stem = base.strip_suffix(".exe").unwrap_or(&base);
    matches!(
        stem,
        "filepicker"
            | "fileexplorer"
            | "appresolverux"
            | "pickerhost"
            | "shellexperiencehost"
            | "startmenuexperiencehost"
            | "searchapp"
            | "searchhost"
            | "lockapp"
            | "credentialuibroker"
            | "bioenrollmenthost"
            | "capturepicker"
            | "pinningconfirmationdialog"
            | "printdialog"
            | "win32webviewhost"
            | "assignedaccesslockapp"
            | "oobenetworkcaptiveportal"
            | "oobenetworkconnectionflow"
            | "peopleexperiencehost"
            | "ncsiuwpapp"
            | "textinputhost"
            | "applicationframehost"
            | "systemsettings"
            | "immersivecontrolpanel"
            | "sechealthui"
            | "smartscreen"
            | "cbspreview"
            | "widgets"
            | "widgetservice"
            | "explorer"
            | "actionsmcphost"
            | "appverif"
            | "control"
            | "accountscontrol"
            | "creddialoghost"
            | "cloudexperiencehost"
            | "startexperiencesapp"
            | "parentalcontrols"
            | "webexperience"
            | "mmc"
            | "dfrgui"
            | "cleanmgr"
            | "recoverydrive"
            | "odbcad32"
            | "iscsicpl"
            | "mdsched"
            | "msconfig"
            | "msinfo32"
            | "perfmon"
            | "resmon"
            | "psr"
            | "regedit"
            | "taskmgr"
            | "osk"
            | "narrator"
            | "magnify"
            | "livecaptions"
            | "voiceaccess"
            | "msdt"
            | "dxdiag"
            | "verifier"
    )
}

/// Extracts `(name, exe_basename)` pairs from a Windows Store `AppxManifest.xml`.
pub(crate) fn parse_appx_manifest_apps(xml: &str, fallback_name: &str) -> Vec<(String, String)> {
    fn extract_attr(tag: &str, attr: &str) -> Option<String> {
        let needle = format!("{attr}=\"");
        let idx = tag.find(&needle)?;
        let rest = &tag[idx + needle.len()..];
        let end = rest.find('"')?;
        Some(rest[..end].trim().to_string())
    }
    fn extract_tag_text(src: &str, tag_name: &str) -> Option<String> {
        let open = format!("<{tag_name}>");
        let close = format!("</{tag_name}>");
        let start = src.find(&open)? + open.len();
        let end = src[start..].find(&close)? + start;
        let val = src[start..end].trim();
        (!is_raw_windows_resource_name(val)).then(|| val.to_string())
    }

    let pkg_display = extract_tag_text(xml, "DisplayName")
        .or_else(|| (!is_raw_windows_resource_name(fallback_name)).then(|| fallback_name.trim().to_string()));
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(pos) = rest.find("<Application ") {
        let after = &rest[pos..];
        let end = after.find('>').unwrap_or(after.len());
        let open_tag = &after[..end];
        if let Some(exe) = extract_attr(open_tag, "Executable") {
            let clean_exe = basename_from_windows_path(&exe).to_string();
            if !clean_exe.is_empty() && clean_exe.to_ascii_lowercase().ends_with(".exe") {
                let app_block_end = after.find("</Application>").unwrap_or(after.len());
                let block = &after[..app_block_end];
                let visual_tag = block
                    .find("<uap:VisualElements")
                    .or_else(|| block.find("<VisualElements"))
                    .map(|vpos| {
                        let vslice = &block[vpos..];
                        let vend = vslice.find('>').unwrap_or(vslice.len());
                        &vslice[..vend]
                    });
                let hidden_app_list = visual_tag
                    .and_then(|tag| extract_attr(tag, "AppListEntry"))
                    .is_some_and(|v| v.eq_ignore_ascii_case("none"));
                if !hidden_app_list {
                    let visual_name = visual_tag
                        .and_then(|tag| extract_attr(tag, "DisplayName"))
                        .filter(|s| !is_raw_windows_resource_name(s));
                    if let Some(name) = visual_name.or_else(|| pkg_display.clone()) {
                        if !is_raw_windows_resource_name(&name) {
                            out.push((name.trim().to_string(), clean_exe));
                        }
                    }
                }
            }
        }
        rest = &after[end.min(after.len())..];
    }
    out
}

/// Converts top-down 32-bit BGRA icon pixels (plus optional 32-bit BGRA mask DIB when
/// the color bitmap carries all-zero alpha) into RGBA8 for [`encode_png`].
pub(crate) fn bgra_icon_pixels_to_rgba(
    color_bgra: &[u8],
    mask_bgra: Option<&[u8]>,
    w: u32,
    h: u32,
) -> Vec<u8> {
    let px_count = (w as usize).saturating_mul(h as usize);
    let expected = px_count.saturating_mul(4);
    if color_bgra.len() < expected || expected == 0 {
        return Vec::new();
    }
    let has_alpha = color_bgra[..expected]
        .chunks_exact(4)
        .any(|c| c[3] != 0);
    let mut out = vec![0u8; expected];
    for i in 0..px_count {
        let off = i * 4;
        let b = color_bgra[off];
        let g = color_bgra[off + 1];
        let r = color_bgra[off + 2];
        let a = if has_alpha {
            color_bgra[off + 3]
        } else if let Some(mask) = mask_bgra.filter(|m| m.len() >= expected) {
            // In an icon AND mask DIB, white (255) = transparent, black (0) = opaque.
            if mask[off] > 128 { 0 } else { 255 }
        } else {
            255
        };
        out[off] = r;
        out[off + 1] = g;
        out[off + 2] = b;
        out[off + 3] = a;
    }
    out
}

pub(crate) fn merge_and_dedupe_windows_apps<F>(
    candidates: Vec<WindowsAppCandidate>,
    resolve_icon_png: F,
) -> Vec<crate::engine::InstalledAppItem>
where
    F: FnMut(&WindowsAppCandidate) -> String,
{
    merge_and_dedupe_windows_apps_with_source(candidates, resolve_icon_png, |_, _| {})
}

pub(crate) fn merge_and_dedupe_windows_apps_with_source<F, S>(
    candidates: Vec<WindowsAppCandidate>,
    mut resolve_icon_png: F,
    mut on_candidate: S,
) -> Vec<crate::engine::InstalledAppItem>
where
    F: FnMut(&WindowsAppCandidate) -> String,
    S: FnMut(&str, &WindowsAppCandidate),
{
    let mut by_exec: std::collections::HashMap<String, WindowsAppCandidate> =
        std::collections::HashMap::new();
    for cand in candidates {
        let name = cand.name.trim().to_string();
        let exec_clean = basename_from_windows_path(&cand.exec).trim().to_string();
        if name.is_empty()
            || exec_clean.is_empty()
            || is_uninstaller_or_helper_exe(&exec_clean)
            || is_internal_windows_system_app(&name, &exec_clean, &cand.exe_path)
        {
            continue;
        }
        let key = exec_clean.to_ascii_lowercase();
        match by_exec.get_mut(&key) {
            Some(existing) => {
                // Prefer candidates with a real exe_path on disk and cleaner display names.
                let new_has_exe = !cand.exe_path.trim().is_empty();
                let old_has_exe = !existing.exe_path.trim().is_empty();
                if (!old_has_exe && new_has_exe)
                    || (existing.icon_source.is_empty() && !cand.icon_source.is_empty())
                {
                    let prefer_new_name = (!old_has_exe && new_has_exe)
                        || (name.chars().any(|c| c.is_uppercase())
                            && !existing.name.chars().any(|c| c.is_uppercase()))
                        || name.len() > existing.name.len();
                    *existing = WindowsAppCandidate {
                        name: if prefer_new_name {
                            name
                        } else {
                            existing.name.clone()
                        },
                        exec: exec_clean,
                        exe_path: if new_has_exe {
                            cand.exe_path
                        } else {
                            existing.exe_path.clone()
                        },
                        icon_source: if !cand.icon_source.is_empty() {
                            cand.icon_source
                        } else {
                            existing.icon_source.clone()
                        },
                        icon_index: cand.icon_index,
                    };
                }
            }
            None => {
                by_exec.insert(
                    key,
                    WindowsAppCandidate {
                        name,
                        exec: exec_clean,
                        exe_path: cand.exe_path,
                        icon_source: cand.icon_source,
                        icon_index: cand.icon_index,
                    },
                );
            }
        }
    }

    let mut items: Vec<crate::engine::InstalledAppItem> = by_exec
        .into_iter()
        .map(|(key, c)| {
            on_candidate(&key, &c);
            let icon_path = resolve_icon_png(&c);
            let tags = infer_windows_app_tags(&c.name, &c.exec);
            crate::engine::InstalledAppItem {
                id: key,
                name: c.name,
                exec: c.exec,
                icon_name: tags,
                icon_path,
            }
        })
        .collect();
    items.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    items
}

pub(crate) fn is_firefox_window_class(class_name: &str) -> bool {
    let lower = class_name.trim().to_ascii_lowercase();
    lower.contains("mozillawindowclass") || lower.contains("firefox")
}

pub(crate) fn should_descend_uia_node(is_document: bool, depth: u32, is_firefox: bool) -> bool {
    if !is_document {
        return true;
    }
    // Firefox's chrome UI (`browser.xhtml`) may appear as a root/level-1 Document,
    // whereas webpage DOM Documents sit deeper inside the tab panel (depth >= 2).
    is_firefox && depth <= 1
}

pub(crate) fn is_non_address_bar_automation_id(automation_id: &str) -> bool {
    let lower = automation_id.trim().to_ascii_lowercase();
    !lower.is_empty()
        && (lower.contains("find")
            || lower.contains("search-tabs")
            || lower.contains("searchtabs"))
}

pub(crate) fn is_preferred_address_bar_automation_id(automation_id: &str) -> bool {
    let lower = automation_id.trim().to_ascii_lowercase();
    lower == "urlbar-input"
        || lower == "urlbar"
        || lower.contains("address")
        || lower.contains("omnibox")
}

pub(crate) fn address_bar_value_accepted(current_value: &str, target_url: &str) -> bool {
    let cur = current_value.trim();
    let target = target_url.trim();
    if cur.is_empty() || target.is_empty() {
        return false;
    }
    if cur == target {
        return true;
    }
    cur.contains("127.0.0.1") && cur.contains("/blocked")
}

pub(crate) fn url_to_unicode_code_units(url: &str) -> Vec<u16> {
    url.encode_utf16().collect()
}

/// BLOCK-PAGE: tenta UI Automation na barra de endereços primeiro; se a barra não for
/// acessível (ex.: Firefox sem ValuePattern gravável), usa Ctrl+L + digitação da URL + Enter.
/// Só se ambos falharem o chamador fecha a aba.
pub(crate) fn navigate_active_tab_plan(
    try_uia: &mut dyn FnMut() -> bool,
    try_ctrl_l: &mut dyn FnMut() -> bool,
) -> bool {
    if try_uia() {
        return true;
    }
    try_ctrl_l()
}

// ---------------------------------------------------------------------------
// Win32 implementation

#[cfg(target_os = "windows")]
pub(crate) use imp::volume_free_bytes;

#[cfg(target_os = "windows")]
mod imp {
    use std::collections::HashMap;
    use std::mem::size_of;
    use std::path::PathBuf;
    use std::sync::{Condvar, Mutex, OnceLock};
    use std::time::{Duration, Instant};

    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{BOOL, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits, GetMonitorInfoW, GetObjectW,
        MonitorFromPoint, MonitorFromWindow, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER,
        BI_RGB, DIB_RGB_COLORS, HBITMAP, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::StationsAndDesktops::{
        CloseDesktop, GetUserObjectInformationW, OpenInputDesktop, DESKTOP_CONTROL_FLAGS,
        DESKTOP_READOBJECTS, UOI_NAME,
    };
    use windows::Win32::System::Threading::{
        GetCurrentThread, OpenProcess, QueryFullProcessImageNameW, SetThreadPriority, TerminateProcess,
        PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
        THREAD_PRIORITY_BELOW_NORMAL,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, MapVirtualKeyW, SendInput, VkKeyScanW, INPUT, INPUT_0, INPUT_KEYBOARD,
        KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, VIRTUAL_KEY, VK_CONTROL,
        VK_MENU, VK_RETURN, VK_SHIFT,
    };
    use windows::Win32::UI::Shell::{
        ExtractIconExW, SHGetFileInfoW, Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE,
        NIF_TIP, NIIF_ERROR, NIIF_INFO, NIIF_NONE, NIM_ADD, NIM_MODIFY, NOTIFYICONDATAW,
        NOTIFYICONDATAW_0, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateIconFromResourceEx, CreateWindowExW, DefWindowProcW, DestroyIcon, EnumWindows,
        GetAncestor, GetClassNameW, GetForegroundWindow, GetIconInfo, GetWindowLongW, GetWindowRect,
        GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow,
        IsWindowVisible, LoadIconW, PostMessageW, RegisterClassW, SetForegroundWindow, ShowWindow,
        GA_ROOTOWNER, HICON, HWND_MESSAGE, ICONINFO, IDI_APPLICATION, LR_DEFAULTCOLOR, SW_MINIMIZE,
        GWL_EXSTYLE, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_USER, WNDCLASSW, WS_EX_TRANSPARENT,
    };

    use super::{
        address_bar_value_accepted, decode_utf16_nul, encode_png, encode_utf16_fixed,
        format_hwnd_address, is_firefox_window_class, is_non_address_bar_automation_id,
        is_preferred_address_bar_automation_id, navigate_active_tab_plan, normalize_windows_class,
        parse_hwnd_address, process_matches_pattern, render_badge_rgba, should_descend_uia_node,
        url_to_unicode_code_units,
    };
    use crate::platform::{
        ActiveWindow, NotificationRequest, Notifier, NotifyUrgency, ProcessInfo, ScreenRect,
        TrayIcon, WindowGeometry, WindowRecord, WindowVisibility,
    };

    pub struct WindowsActiveWindow;
    pub struct WindowsProcessInfo;
    pub struct WindowsNotifier;
    pub struct WindowsTrayIcon;

    pub static WIN_ACTIVE_WINDOW: WindowsActiveWindow = WindowsActiveWindow;
    pub static WIN_PROCESS_INFO: WindowsProcessInfo = WindowsProcessInfo;
    pub static WIN_NOTIFIER: WindowsNotifier = WindowsNotifier;
    pub static WIN_TRAY_ICON: WindowsTrayIcon = WindowsTrayIcon;

    fn to_wide_nul(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub(crate) fn volume_free_bytes(path: &std::path::Path) -> Result<u64, String> {
        use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

        let dir = crate::platform::query_dir_for_path(path);
        let wide = to_wide_nul(&dir.to_string_lossy());
        let mut free_bytes_available: u64 = 0;
        unsafe {
            GetDiskFreeSpaceExW(
                PCWSTR(wide.as_ptr()),
                Some(&mut free_bytes_available),
                None,
                None,
            )
        }
        .map_err(|e| format!("GetDiskFreeSpaceExW({:?}): {e}", dir))?;
        Ok(free_bytes_available)
    }

    struct OwnedHandle(HANDLE);
    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }

    fn query_exe_path(pid: u32) -> Option<PathBuf> {
        if pid == 0 {
            return None;
        }
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
        let _guard = OwnedHandle(handle);
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = unsafe {
            QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
        };
        if ok.is_err() || len == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        (!path.is_empty()).then(|| PathBuf::from(path))
    }

    fn window_title(hwnd: HWND) -> String {
        let len = unsafe { GetWindowTextLengthW(hwnd) };
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len as usize) + 2];
        let written = unsafe { GetWindowTextW(hwnd, &mut buf) };
        if written <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..written as usize])
    }

    fn window_class_name(hwnd: HWND) -> String {
        let mut buf = [0u16; 256];
        let written = unsafe { GetClassNameW(hwnd, &mut buf) };
        if written <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..written as usize])
    }

    fn window_geometry(hwnd: HWND) -> Option<WindowGeometry> {
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err() {
            return None;
        }
        Some(WindowGeometry {
            x: rect.left as i64,
            y: rect.top as i64,
            w: (rect.right - rect.left).max(0) as i64,
            h: (rect.bottom - rect.top).max(0) as i64,
        })
    }

    fn window_is_fullscreen(hwnd: HWND, geom: Option<WindowGeometry>) -> bool {
        if unsafe { IsIconic(hwnd) }.as_bool() {
            return false;
        }
        let Some(g) = geom else {
            return false;
        };
        let mon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        if mon.0 == 0 {
            return false;
        }
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !unsafe { GetMonitorInfoW(mon, &mut mi) }.as_bool() {
            return false;
        }
        g.x <= mi.rcMonitor.left as i64
            && g.y <= mi.rcMonitor.top as i64
            && (g.x + g.w) >= mi.rcMonitor.right as i64
            && (g.y + g.h) >= mi.rcMonitor.bottom as i64
    }

    fn record_from_hwnd(hwnd: HWND) -> WindowRecord {
        let mut pid = 0u32;
        unsafe {
            let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        let title = window_title(hwnd);
        let exe_path = query_exe_path(pid);
        let exe_class = exe_path
            .as_ref()
            .and_then(|p| p.to_str().map(normalize_windows_class))
            .filter(|c| !c.is_empty());
        // CA-17: navegador com o .exe renomeado → `class` = nome original do executável; `initial_class` = nome em disco.
        let (class, initial_class) = match exe_class {
            Some(exe) => {
                let orig = exe_path.as_deref().and_then(exe_original_filename);
                (crate::platform::resolve_browser_exe_identity(&exe, orig.as_deref()), exe)
            }
            None => {
                let c = window_class_name(hwnd).to_ascii_lowercase();
                (c.clone(), c)
            }
        };
        let geometry = window_geometry(hwnd);
        let fullscreen = window_is_fullscreen(hwnd, geometry);
        let visibility = Some(window_visibility(hwnd));
        WindowRecord {
            address: format_hwnd_address(hwnd.0),
            class,
            initial_class,
            title,
            pid,
            geometry,
            fullscreen,
            visibility,
        }
    }

    /// VISIBLE-COUNT: minimizada/cloaked (DWM: UWP suspenso, outra área de trabalho virtual).
    /// `z` é preenchida por `enum_visible_windows_cb` (ordem do `EnumWindows` = topo→fundo);
    /// janela "click-through" (WS_EX_TRANSPARENT, sobreposições) fica sem `z` → não cobre ninguém.
    fn window_visibility(hwnd: HWND) -> WindowVisibility {
        use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
        let iconic = unsafe { IsIconic(hwnd) }.as_bool();
        let mut cloaked: u32 = 0;
        let cloaked_ok = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                &mut cloaked as *mut u32 as *mut core::ffi::c_void,
                std::mem::size_of::<u32>() as u32,
            )
        }
        .is_ok();
        WindowVisibility {
            minimized: iconic || (cloaked_ok && cloaked != 0),
            on_screen_workspace: true,
            workspace: None,
            z: None,
        }
    }

    fn window_is_click_through(hwnd: HWND) -> bool {
        let ex = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
        ex & WS_EX_TRANSPARENT.0 != 0
    }

    /// `OriginalFilename` do VERSIONINFO do executável (não muda ao renomear o arquivo). Em cache por caminho.
    fn exe_original_filename(path: &std::path::Path) -> Option<String> {
        use std::collections::HashMap;
        use std::sync::Mutex;
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
        static CACHE: std::sync::OnceLock<Mutex<HashMap<std::path::PathBuf, Option<String>>>> = std::sync::OnceLock::new();
        let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        if let Some(v) = cache.lock().ok().and_then(|m| m.get(path).cloned()) {
            return v;
        }
        let result = (|| {
            let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
            let pcw = windows::core::PCWSTR(wide.as_ptr());
            let size = unsafe { GetFileVersionInfoSizeW(pcw, None) };
            if size == 0 {
                return None;
            }
            let mut buf = vec![0u8; size as usize];
            unsafe { GetFileVersionInfoW(pcw, 0, size, buf.as_mut_ptr() as *mut _) }.ok()?;
            // Primeira tradução (idioma + página de código).
            let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
            let mut len: u32 = 0;
            let q: Vec<u16> = "\\VarFileInfo\\Translation\0".encode_utf16().collect();
            if !unsafe { VerQueryValueW(buf.as_ptr() as *const _, windows::core::PCWSTR(q.as_ptr()), &mut ptr, &mut len) }.as_bool()
                || len < 4
                || ptr.is_null()
            {
                return None;
            }
            let (lang, cp) = unsafe { (*(ptr as *const u16), *(ptr as *const u16).add(1)) };
            let key = format!("\\StringFileInfo\\{lang:04x}{cp:04x}\\OriginalFilename\0");
            let kq: Vec<u16> = key.encode_utf16().collect();
            let mut sp: *mut core::ffi::c_void = std::ptr::null_mut();
            let mut slen: u32 = 0;
            if !unsafe { VerQueryValueW(buf.as_ptr() as *const _, windows::core::PCWSTR(kq.as_ptr()), &mut sp, &mut slen) }.as_bool()
                || sp.is_null()
                || slen == 0
            {
                return None;
            }
            let chars = unsafe { std::slice::from_raw_parts(sp as *const u16, slen as usize) };
            let s = String::from_utf16_lossy(chars).trim_end_matches('\0').trim().to_string();
            (!s.is_empty()).then_some(s)
        })();
        if let Ok(mut m) = cache.lock() {
            m.insert(path.to_path_buf(), result.clone());
        }
        result
    }

    unsafe extern "system" fn enum_visible_windows_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut rec = record_from_hwnd(hwnd);
        if rec.class.is_empty() && rec.title.is_empty() {
            return BOOL(1);
        }
        let list = &mut *(lparam.0 as *mut Vec<WindowRecord>);
        if let Some(v) = rec.visibility.as_mut() {
            if !window_is_click_through(hwnd) {
                v.z = Some(list.len() as u32);
            }
        }
        list.push(rec);
        BOOL(1)
    }

    struct PidCloseTarget {
        pid: u32,
        closed: bool,
    }

    unsafe extern "system" fn close_by_pid_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut pid = 0u32;
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let target = &mut *(lparam.0 as *mut PidCloseTarget);
        if pid == target.pid && PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok() {
            target.closed = true;
        }
        BOOL(1)
    }

    impl ActiveWindow for WindowsActiveWindow {
        fn is_supported(&self) -> bool {
            true
        }

        fn focused_window(&self) -> Result<Option<WindowRecord>, String> {
            let hwnd = unsafe { GetForegroundWindow() };
            if hwnd.0 == 0 {
                return Ok(None);
            }
            let rec = record_from_hwnd(hwnd);
            if rec.class.is_empty() && rec.title.is_empty() && rec.pid == 0 {
                return Ok(None);
            }
            Ok(Some(rec))
        }

        fn all_windows(&self) -> Result<Vec<WindowRecord>, String> {
            let mut list: Vec<WindowRecord> = Vec::new();
            unsafe {
                EnumWindows(
                    Some(enum_visible_windows_cb),
                    LPARAM(&mut list as *mut Vec<WindowRecord> as isize),
                )
            }
            .map_err(|e| format!("EnumWindows failed: {e}"))?;
            Ok(list)
        }

        fn close_window_by_address(&self, address: &str) -> Result<(), String> {
            crate::engine::tick_debug_record_close_if_unguarded(
                "close_window_by_address",
                address,
                "windows_direto",
                "platform::windows::close_window_by_address",
            );
            let Some(raw) = parse_hwnd_address(address) else {
                return Err(format!("invalid window address: {address}"));
            };
            unsafe { PostMessageW(HWND(raw), WM_CLOSE, WPARAM(0), LPARAM(0)) }
                .map_err(|e| format!("PostMessageW(WM_CLOSE) failed: {e}"))
        }

        fn close_active_tab_by_address(&self, address: &str) -> Result<bool, String> {
            crate::engine::tick_debug_record_close_if_unguarded(
                "close_active_tab_by_address",
                address,
                "windows_direto",
                "platform::windows::close_active_tab_by_address",
            );
            let Some(raw) = parse_hwnd_address(address) else {
                return Err(format!("invalid window address: {address}"));
            };
            let target = HWND(raw);
            if !ensure_foreground_owned(target) {
                return Ok(false);
            }
            let title_before = window_title(target);
            if !send_ctrl_key_chord('w', VIRTUAL_KEY(0x57)) {
                return Ok(false);
            }
            // Wait until the browser actually closes the tab (title changes or window closes)
            // before publishing the screen block alert; otherwise the overlay steals focus
            // and leaves the blocked tab open (W-32 loop).
            for _ in 0..16 {
                std::thread::sleep(Duration::from_millis(25));
                if !unsafe { IsWindow(target) }.as_bool()
                    || !unsafe { IsWindowVisible(target) }.as_bool()
                    || unsafe { IsIconic(target) }.as_bool()
                {
                    return Ok(true);
                }
                if window_title(target) != title_before {
                    return Ok(true);
                }
            }
            Ok(false)
        }

        fn navigate_active_tab_by_address(&self, address: &str, url: &str) -> Result<bool, String> {
            let Some(raw) = parse_hwnd_address(address) else {
                return Err(format!("invalid window address: {address}"));
            };
            let target = HWND(raw);
            if !ensure_foreground_owned(target) {
                // Só mexe na aba que o usuário está vendo.
                let fg = unsafe { GetForegroundWindow() };
                block_page_log(&format!("nav: janela {address} não está em primeiro plano (fg={:?})", fg.0));
                return Ok(false);
            }
            let _com = enter_com_mta()?;
            let title_before = window_title(target);

            let ok = navigate_active_tab_plan(
                &mut || {
                    match uia_set_address_bar(target, url) {
                        Ok(true) => {
                            block_page_log(&format!("nav: barra UIA encontrada, url escrita; título antes={title_before:?}"));
                            if !send_enter_key() {
                                return false;
                            }
                            wait_for_title_change(target, &title_before, "UIA")
                        }
                        Ok(false) => {
                            block_page_log("nav: barra UIA não acessível, tentando reserva Ctrl+L");
                            false
                        }
                        Err(e) => {
                            block_page_log(&format!("nav: erro UIA ({e}), tentando reserva Ctrl+L"));
                            false
                        }
                    }
                },
                &mut || {
                    if !ensure_foreground_owned(target) {
                        return false;
                    }
                    if !send_ctrl_l_navigate(url) {
                        block_page_log("nav: Ctrl+L SendInput falhou");
                        return false;
                    }
                    wait_for_title_change(target, &title_before, "Ctrl+L")
                },
            );
            Ok(ok)
        }

        fn minimize_window_by_address(&self, address: &str) -> Result<(), String> {
            let Some(raw) = parse_hwnd_address(address) else {
                return Err(format!("invalid window address: {address}"));
            };
            unsafe {
                let _ = ShowWindow(HWND(raw), SW_MINIMIZE);
            }
            Ok(())
        }

        fn close_window_by_pid(&self, pid: u32) -> Result<(), String> {
            crate::engine::tick_debug_record_close_if_unguarded(
                "close_window_by_pid",
                &pid.to_string(),
                "windows_direto",
                "platform::windows::close_window_by_pid",
            );
            if pid == 0 || pid == std::process::id() {
                return Ok(());
            }
            let mut target = PidCloseTarget { pid, closed: false };
            unsafe {
                EnumWindows(
                    Some(close_by_pid_cb),
                    LPARAM(&mut target as *mut PidCloseTarget as isize),
                )
            }
            .map_err(|e| format!("EnumWindows failed: {e}"))?;
            Ok(())
        }

        fn close_window_by_class_pattern(&self, class_pattern: &str) -> Result<(), String> {
            crate::engine::tick_debug_record_close_if_unguarded(
                "close_window_by_class_pattern",
                class_pattern,
                "windows_direto",
                "platform::windows::close_window_by_class_pattern",
            );
            let _close_dbg = crate::engine::enter_close_debug(
                "windows_close_by_class_pattern",
                "platform::windows::close_window_by_class_pattern",
            );
            let pat = class_pattern.trim().to_lowercase();
            if pat.is_empty() || crate::self_guard::is_chronos_app_target(&pat) {
                return Ok(());
            }
            for win in self.all_windows()? {
                if win.pid == std::process::id()
                    || crate::self_guard::is_chronos_window(&win.class, &win.initial_class)
                    || crate::self_guard::is_chronos_block_page_title(&win.title)
                {
                    continue;
                }
                if crate::platform::windows::windows_class_matches_close_pattern(
                    &win.class,
                    &win.initial_class,
                    class_pattern,
                ) {
                    let _ = self.close_window_by_address(&win.address);
                }
            }
            Ok(())
        }

        fn close_window_by_title(&self, title: &str) -> Result<(), String> {
            crate::engine::tick_debug_record_close_if_unguarded(
                "close_window_by_title",
                title,
                "windows_direto",
                "platform::windows::close_window_by_title",
            );
            let _close_dbg = crate::engine::enter_close_debug(
                "windows_close_by_title",
                "platform::windows::close_window_by_title",
            );
            let pat = title.trim().to_lowercase();
            if pat.is_empty()
                || crate::self_guard::is_chronos_app_target(&pat)
                || crate::self_guard::is_chronos_block_page_title(&pat)
            {
                return Ok(());
            }
            for win in self.all_windows()? {
                if win.pid == std::process::id()
                    || crate::self_guard::is_chronos_window(&win.class, &win.initial_class)
                    || crate::self_guard::is_chronos_block_page_title(&win.title)
                {
                    continue;
                }
                if crate::platform::windows::windows_title_matches_close_pattern(&win.title, title) {
                    let _ = self.close_window_by_address(&win.address);
                }
            }
            Ok(())
        }

        fn is_screen_locked(&self) -> Result<bool, String> {
            let desktop = unsafe { OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) };
            let Ok(hdesk) = desktop else {
                // On Windows, failing to open the input desktop (Access Denied) indicates the
                // secure Winlogon desktop (lock screen or UAC prompt) is active.
                return Ok(true);
            };
            let mut buf = [0u16; 128];
            let mut needed = 0u32;
            let ok = unsafe {
                GetUserObjectInformationW(
                    HANDLE(hdesk.0),
                    UOI_NAME,
                    Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
                    (buf.len() * 2) as u32,
                    Some(&mut needed),
                )
            };
            unsafe {
                let _ = CloseDesktop(hdesk);
            }
            if ok.is_err() {
                return Ok(false);
            }
            let name = decode_utf16_nul(&buf);
            Ok(name.eq_ignore_ascii_case("Winlogon"))
        }

        fn workarea_for_window(&self, geometry: WindowGeometry) -> Option<ScreenRect> {
            let pt = POINT {
                x: (geometry.x + geometry.w / 2) as i32,
                y: (geometry.y + geometry.h / 2) as i32,
            };
            let mon = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
            if mon.0 == 0 {
                return None;
            }
            let mut mi = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !unsafe { GetMonitorInfoW(mon, &mut mi) }.as_bool() {
                return None;
            }
            Some(ScreenRect {
                x: mi.rcWork.left,
                y: mi.rcWork.top,
                w: (mi.rcWork.right - mi.rcWork.left).max(0),
                h: (mi.rcWork.bottom - mi.rcWork.top).max(0),
            })
        }
    }

    impl ProcessInfo for WindowsProcessInfo {
        fn exe_path(&self, pid: u32) -> Result<Option<PathBuf>, String> {
            Ok(query_exe_path(pid))
        }

        fn cmdline(&self, pid: u32) -> Result<Vec<String>, String> {
            Ok(query_exe_path(pid)
                .map(|p| vec![p.to_string_lossy().into_owned()])
                .unwrap_or_default())
        }

        fn environ(&self, _pid: u32) -> Result<HashMap<String, String>, String> {
            Ok(HashMap::new())
        }

        fn scope(&self, _pid: u32) -> Result<Option<String>, String> {
            Ok(None)
        }

        fn is_sandboxed(&self, _pid: u32) -> Result<bool, String> {
            Ok(false)
        }

        fn terminate_pid(&self, pid: u32) -> Result<(), String> {
            crate::engine::tick_debug_record_close_if_unguarded(
                "terminate_pid",
                &pid.to_string(),
                "windows_direto",
                "platform::windows::terminate_pid",
            );
            if let Some(exe_path) = query_exe_path(pid) {
                let exe_name = exe_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("");
                let full_str = exe_path.to_str();
                if super::guard::is_protected_system_process(exe_name, full_str) {
                    return Err(format!(
                        "refusing to terminate protected system process pid={pid}"
                    ));
                }
            }
            super::guard::terminate_pid_with_fallback(
                pid,
                std::process::id(),
                |target_pid| {
                    let handle = unsafe { OpenProcess(PROCESS_TERMINATE, false, target_pid) }
                        .map_err(|e| format!("OpenProcess({target_pid}) failed: {e}"))?;
                    let _guard = OwnedHandle(handle);
                    unsafe { TerminateProcess(handle, 1) }
                        .map_err(|e| format!("TerminateProcess({target_pid}) failed: {e}"))
                },
                super::guard::guard_kill_process,
            )
        }

        fn terminate_by_pattern(&self, pattern: &str) -> Result<(), String> {
            crate::engine::tick_debug_record_close_if_unguarded(
                "terminate_by_pattern",
                pattern,
                "windows_direto",
                "platform::windows::terminate_by_pattern",
            );
            if pattern.trim().is_empty() {
                return Ok(());
            }
            let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }
                .map_err(|e| format!("CreateToolhelp32Snapshot failed: {e}"))?;
            let _guard = OwnedHandle(snapshot);

            let mut entry = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            if unsafe { Process32FirstW(snapshot, &mut entry) }.is_err() {
                return Ok(());
            }

            let my_pid = std::process::id();
            loop {
                let pid = entry.th32ProcessID;
                if pid > 4 && pid != my_pid {
                    let exe_name = decode_utf16_nul(&entry.szExeFile);
                    let full = query_exe_path(pid);
                    let full_str = full.as_ref().and_then(|p| p.to_str());
                    if !super::guard::is_protected_system_process(&exe_name, full_str)
                        && process_matches_pattern(&exe_name, full_str, pattern)
                    {
                        crate::engine::tick_debug_record_close_with_ctx(
                            "terminate_by_pattern_match",
                            &format!("{pid}:{exe_name}"),
                            "windows_direto",
                            "platform::windows::terminate_by_pattern",
                        );
                        let _ = WIN_ACTIVE_WINDOW.close_window_by_pid(pid);
                        let _ = self.terminate_pid(pid);
                    }
                }
                if unsafe { Process32NextW(snapshot, &mut entry) }.is_err() {
                    break;
                }
            }
            Ok(())
        }

        fn lower_current_thread_priority(&self) -> Result<(), String> {
            unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) }
                .map_err(|e| format!("SetThreadPriority failed: {e}"))
        }
    }

    fn load_windows_tray_font() -> Option<fontdue::Font> {
        static FONT: OnceLock<Option<fontdue::Font>> = OnceLock::new();
        FONT.get_or_init(|| {
            let win_dir = std::env::var("SystemRoot")
                .or_else(|_| std::env::var("WINDIR"))
                .unwrap_or_else(|_| r"C:\Windows".to_string());
            let fonts_dir = PathBuf::from(win_dir).join("Fonts");
            for file in ["segoeuib.ttf", "seguisb.ttf", "arialbd.ttf", "arial.ttf"] {
                if let Ok(bytes) = std::fs::read(fonts_dir.join(file)) {
                    if let Ok(font) = fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()) {
                        return Some(font);
                    }
                }
            }
            None
        })
        .clone()
    }

    impl TrayIcon for WindowsTrayIcon {
        fn is_supported(&self) -> bool {
            true
        }

        fn render_icon_png(&self, label: &str, urgency: u8) -> Result<Vec<u8>, String> {
            let font = load_windows_tray_font();
            let rgba = render_badge_rgba(label, urgency, font.as_ref());
            Ok(encode_png(64, 64, &rgba))
        }
    }

    struct TrayState {
        hwnd_raw: isize,
        hicon_raw: isize,
        added: bool,
    }

    static TRAY_STATE: OnceLock<Mutex<TrayState>> = OnceLock::new();

    unsafe extern "system" fn tray_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    fn create_default_tray_icon() -> HICON {
        if let Ok(png) = WIN_TRAY_ICON.render_icon_png("", 0) {
            if let Ok(hicon) = unsafe {
                CreateIconFromResourceEx(&png, true, 0x0003_0000, 32, 32, LR_DEFAULTCOLOR)
            } {
                return hicon;
            }
        }
        unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap_or_default()
    }

    fn ensure_tray_window_and_icon(state: &mut TrayState) -> Result<HWND, String> {
        if state.hwnd_raw == 0 {
            let hmod = unsafe { GetModuleHandleW(None) }
                .map_err(|e| format!("GetModuleHandleW failed: {e}"))?;
            let hinst = HINSTANCE(hmod.0);
            let class_name = to_wide_nul("ChronosTrayMessageWindow");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(tray_wnd_proc),
                hInstance: hinst,
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            unsafe {
                let _ = RegisterClassW(&wc);
            }
            let title = to_wide_nul("ChronosTray");
            let hwnd = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(class_name.as_ptr()),
                    PCWSTR(title.as_ptr()),
                    WINDOW_STYLE(0),
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    None,
                    hinst,
                    None,
                )
            };
            if hwnd.0 == 0 {
                return Err("CreateWindowExW(HWND_MESSAGE) failed".to_string());
            }
            state.hwnd_raw = hwnd.0;
        }

        if state.hicon_raw == 0 {
            state.hicon_raw = create_default_tray_icon().0;
        }

        let hwnd = HWND(state.hwnd_raw);
        if !state.added {
            let nid = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: 1,
                uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
                uCallbackMessage: WM_USER + 1,
                hIcon: HICON(state.hicon_raw),
                szTip: encode_utf16_fixed("Chronos"),
                ..Default::default()
            };
            if unsafe { Shell_NotifyIconW(NIM_ADD, &nid) }.as_bool() {
                state.added = true;
            } else {
                if state.hicon_raw != 0 {
                    unsafe {
                        let _ = DestroyIcon(HICON(state.hicon_raw));
                    }
                    state.hicon_raw = 0;
                }
                return Err("Shell_NotifyIconW(NIM_ADD) failed".to_string());
            }
        }
        Ok(hwnd)
    }

    struct ComApartmentGuard(bool);
    impl Drop for ComApartmentGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe {
                    windows::Win32::System::Com::CoUninitialize();
                }
            }
        }
    }

    /// Diagnóstico da BLOCK-PAGE (só no perfil dev): `%TEMP%\\chronos_blockpage.log`.
    fn block_page_log(msg: &str) {
        if !crate::profile::is_dev() {
            return;
        }
        use std::io::Write;
        let path = std::env::temp_dir().join("chronos_blockpage.log");
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{} {msg}", crate::trusted_time::now_secs());
        }
    }

    fn ensure_foreground_owned(target: HWND) -> bool {
        let fg = unsafe { GetForegroundWindow() };
        if fg == target {
            return true;
        }
        let root_owner = unsafe { GetAncestor(fg, GA_ROOTOWNER) };
        if root_owner != target {
            return false;
        }
        unsafe {
            let _ = SetForegroundWindow(target);
        }
        std::thread::sleep(Duration::from_millis(30));
        true
    }

    fn vk_input(vk: VIRTUAL_KEY, key_up: bool) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: unsafe { MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) as u16 },
                    dwFlags: if key_up {
                        KEYEVENTF_KEYUP
                    } else {
                        Default::default()
                    },
                    ..Default::default()
                },
            },
        }
    }

    fn unicode_input(code_unit: u16, key_up: bool) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: code_unit,
                    dwFlags: if key_up {
                        KEYEVENTF_UNICODE | KEYEVENTF_KEYUP
                    } else {
                        KEYEVENTF_UNICODE
                    },
                    ..Default::default()
                },
            },
        }
    }

    fn release_held_modifiers(inputs: &mut Vec<INPUT>) {
        // Release Shift/Alt if physically held so Ctrl+W / Ctrl+L do not turn into
        // Ctrl+Shift+W (closes window) or Ctrl+Alt+L.
        unsafe {
            if GetAsyncKeyState(VK_SHIFT.0 as i32) < 0 {
                inputs.push(vk_input(VK_SHIFT, true));
            }
            if GetAsyncKeyState(VK_MENU.0 as i32) < 0 {
                inputs.push(vk_input(VK_MENU, true));
            }
        }
    }

    fn send_ctrl_key_chord(ch: char, fallback_vk: VIRTUAL_KEY) -> bool {
        let scan = unsafe { VkKeyScanW(ch as u16) };
        let vk = if scan == -1 {
            fallback_vk
        } else {
            VIRTUAL_KEY((scan & 0xFF) as u16)
        };
        let mut inputs = Vec::with_capacity(6);
        release_held_modifiers(&mut inputs);
        inputs.push(vk_input(VK_CONTROL, false));
        inputs.push(vk_input(vk, false));
        inputs.push(vk_input(vk, true));
        inputs.push(vk_input(VK_CONTROL, true));
        let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
        sent == inputs.len() as u32
    }

    fn send_enter_key() -> bool {
        let inputs = [vk_input(VK_RETURN, false), vk_input(VK_RETURN, true)];
        let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
        sent == inputs.len() as u32
    }

    fn send_ctrl_l_navigate(url: &str) -> bool {
        if !send_ctrl_key_chord('l', VIRTUAL_KEY(0x4C)) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(60));
        let units = url_to_unicode_code_units(url);
        for chunk in units.chunks(64) {
            let mut inputs = Vec::with_capacity(chunk.len() * 2);
            for &u in chunk {
                inputs.push(unicode_input(u, false));
                inputs.push(unicode_input(u, true));
            }
            let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
            if sent != inputs.len() as u32 {
                return false;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
        send_enter_key()
    }

    fn wait_for_title_change(target: HWND, title_before: &str, method: &str) -> bool {
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(50));
            if !unsafe { IsWindow(target) }.as_bool() {
                return true;
            }
            let t = window_title(target);
            // Título mudou = o site saiu da tela (página do Chronos, ou ela já pulou de volta
            // para a página anterior quando o usuário voltou pelo histórico).
            if t != title_before {
                block_page_log(&format!("nav ({method}): ok, título={t:?}"));
                return true;
            }
        }
        block_page_log(&format!(
            "nav ({method}): título não mudou em 2 s (agora={:?})",
            window_title(target)
        ));
        false
    }

    /// BLOCK-PAGE: acha a barra de endereços do navegador (controle Edit ou ComboBox da barra
    /// com ValuePattern gravável fora do conteúdo da página) e escreve `url` nela, com o foco nela.
    fn uia_set_address_bar(hwnd: HWND, url: &str) -> Result<bool, String> {
        use windows::core::BSTR;
        use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
        use windows::Win32::UI::Accessibility::{
            CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationValuePattern,
            UIA_ComboBoxControlTypeId, UIA_DocumentControlTypeId, UIA_EditControlTypeId,
            UIA_ValuePatternId,
        };

        let is_firefox = is_firefox_window_class(&window_class_name(hwnd));
        let uia: IUIAutomation = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
            .map_err(|e| format!("CUIAutomation: {e}"))?;
        let root = unsafe { uia.ElementFromHandle(hwnd) }.map_err(|e| format!("ElementFromHandle: {e}"))?;
        let walker = unsafe { uia.ControlViewWalker() }.map_err(|e| format!("ControlViewWalker: {e}"))?;

        // Busca em largura limitada; não desce no DOM da página (a página pode ter campos de texto).
        let mut queue: std::collections::VecDeque<(IUIAutomationElement, u32)> =
            std::collections::VecDeque::from([(root, 0)]);
        let mut visited = 0u32;
        while let Some((el, depth)) = queue.pop_front() {
            visited += 1;
            if visited > 900 {
                break;
            }
            let ct = unsafe { el.CurrentControlType() }.unwrap_or_default();
            if !should_descend_uia_node(ct == UIA_DocumentControlTypeId, depth, is_firefox) {
                continue;
            }
            let auto_id = unsafe { el.CurrentAutomationId() }
                .map(|b| b.to_string())
                .unwrap_or_default();
            let is_candidate = !is_non_address_bar_automation_id(&auto_id)
                && (ct == UIA_EditControlTypeId
                    || (ct == UIA_ComboBoxControlTypeId
                        && is_preferred_address_bar_automation_id(&auto_id)));
            if is_candidate {
                if let Ok(vp) = unsafe { el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) } {
                    let is_readonly = unsafe { vp.CurrentIsReadOnly() }
                        .map(|b| b.as_bool())
                        .unwrap_or(false);
                    if !is_readonly {
                        let _ = unsafe { el.SetFocus() };
                        let set_res = unsafe { vp.SetValue(&BSTR::from(url)) };
                        if set_res.is_ok() {
                            let accepted = match unsafe { vp.CurrentValue() } {
                                Ok(cur) => address_bar_value_accepted(&cur.to_string(), url),
                                Err(_) => true,
                            };
                            if accepted {
                                block_page_log(&format!(
                                    "uia: match ct={:?} auto_id={auto_id:?} depth={depth} visited={visited}",
                                    ct.0
                                ));
                                return Ok(true);
                            }
                            block_page_log(&format!(
                                "uia: SetValue Ok mas valor não atualizado (auto_id={auto_id:?})"
                            ));
                        } else {
                            block_page_log(&format!(
                                "uia: SetValue falhou em auto_id={auto_id:?}: {:?}",
                                set_res.err()
                            ));
                        }
                    } else {
                        block_page_log(&format!("uia: controle somente leitura auto_id={auto_id:?}"));
                    }
                }
            }
            if depth >= 18 {
                continue;
            }
            let mut child = unsafe { walker.GetFirstChildElement(&el) }.ok();
            while let Some(c) = child {
                let next = unsafe { walker.GetNextSiblingElement(&c) }.ok();
                queue.push_back((c, depth + 1));
                child = next;
            }
        }
        Ok(false)
    }

    /// Keeps the process MTA alive forever (the cookie is never released). windows-rs caches
    /// WinRT factories in statics: if the last `CoUninitialize` tore the MTA down, COM would
    /// unload their DLLs and the next cached call would read unmapped memory (0xC0000005).
    fn pin_process_mta() -> Result<(), String> {
        use windows::Win32::System::Com::CoIncrementMTAUsage;

        static PINNED: Mutex<bool> = Mutex::new(false);
        let mut pinned = PINNED.lock().unwrap_or_else(|e| e.into_inner());
        if !*pinned {
            unsafe { CoIncrementMTAUsage() }.map_err(|e| format!("CoIncrementMTAUsage failed: {e}"))?;
            *pinned = true;
        }
        Ok(())
    }

    fn enter_com_mta() -> Result<ComApartmentGuard, String> {
        use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK};
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

        pin_process_mta()?;
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr == S_OK || hr == S_FALSE {
            Ok(ComApartmentGuard(true))
        } else if hr == RPC_E_CHANGED_MODE {
            // Thread already initialized as STA (e.g. UI thread); WinRT still works here.
            Ok(ComApartmentGuard(false))
        } else {
            Err(format!("CoInitializeEx failed: 0x{:08x}", hr.0 as u32))
        }
    }

    pub fn fetch_smtc_playing_lines() -> Vec<Vec<String>> {
        use windows::Media::Control::{
            GlobalSystemMediaTransportControlsSessionManager,
            GlobalSystemMediaTransportControlsSessionPlaybackStatus,
        };

        let Ok(_com_guard) = enter_com_mta() else {
            return Vec::new();
        };
        let Ok(op) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync() else {
            return Vec::new();
        };
        let Ok(manager) = op.get() else {
            return Vec::new();
        };
        let Ok(sessions) = manager.GetSessions() else {
            return Vec::new();
        };
        let count = sessions.Size().unwrap_or(0);
        let mut out = Vec::new();
        for i in 0..count {
            let Ok(session) = sessions.GetAt(i) else {
                continue;
            };
            let is_playing = session
                .GetPlaybackInfo()
                .and_then(|info| info.PlaybackStatus())
                .is_ok_and(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing);
            if !is_playing {
                continue;
            }
            let aumid = session
                .SourceAppUserModelId()
                .map(|h| h.to_string_lossy())
                .unwrap_or_default();
            let (title, artist, subtitle) = match session
                .TryGetMediaPropertiesAsync()
                .and_then(|prop_op| prop_op.get())
            {
                Ok(props) => (
                    props.Title().map(|h| h.to_string_lossy()).unwrap_or_default(),
                    props.Artist().map(|h| h.to_string_lossy()).unwrap_or_default(),
                    props.Subtitle().map(|h| h.to_string_lossy()).unwrap_or_default(),
                ),
                Err(_) => (String::new(), String::new(), String::new()),
            };
            if let Some(line) = super::smtc_session_to_playing_line(true, &aumid, &title, &artist, &subtitle) {
                out.push(line);
            }
        }
        out
    }

    pub fn pause_smtc_playing_sessions() {
        use windows::Media::Control::{
            GlobalSystemMediaTransportControlsSessionManager,
            GlobalSystemMediaTransportControlsSessionPlaybackStatus,
        };

        let Ok(_com_guard) = enter_com_mta() else {
            return;
        };
        let Ok(op) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync() else {
            return;
        };
        let Ok(manager) = op.get() else {
            return;
        };
        let Ok(sessions) = manager.GetSessions() else {
            return;
        };
        let count = sessions.Size().unwrap_or(0);
        for i in 0..count {
            let Ok(session) = sessions.GetAt(i) else {
                continue;
            };
            let is_playing = session
                .GetPlaybackInfo()
                .and_then(|info| info.PlaybackStatus())
                .is_ok_and(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing);
            if is_playing {
                if let Ok(pause_op) = session.TryPauseAsync() {
                    let _ = pause_op.get();
                }
            }
        }
    }

    fn send_winrt_toast(req: NotificationRequest<'_>, aumid: &str) -> Result<(), String> {
        use windows::core::HSTRING;
        use windows::Data::Xml::Dom::XmlDocument;
        use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};

        let aumid_trimmed = aumid.trim();
        if aumid_trimmed.is_empty() {
            return Err("missing AUMID for WinRT ToastNotificationManager".to_string());
        }
        let _com_guard = enter_com_mta()?;
        let summary = if req.summary.trim().is_empty() {
            if req.app_name.trim().is_empty() {
                "Chronos"
            } else {
                req.app_name
            }
        } else {
            req.summary
        };
        let xml_payload = super::build_toast_xml(summary, req.body, req.urgency);
        let xml_doc = XmlDocument::new()
            .map_err(|e| format!("XmlDocument::new failed: {e}"))?;
        xml_doc
            .LoadXml(&HSTRING::from(xml_payload.as_str()))
            .map_err(|e| format!("XmlDocument::LoadXml failed: {e}"))?;
        let toast = ToastNotification::CreateToastNotification(&xml_doc)
            .map_err(|e| format!("CreateToastNotification failed: {e}"))?;
        let notifier =
            ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(aumid_trimmed))
                .map_err(|e| format!("CreateToastNotifierWithId({aumid_trimmed}) failed: {e}"))?;
        notifier
            .Show(&toast)
            .map_err(|e| format!("ToastNotifier::Show failed: {e}"))
    }

    fn send_tray_balloon(req: NotificationRequest<'_>) -> Result<(), String> {
        let mutex = TRAY_STATE.get_or_init(|| {
            Mutex::new(TrayState {
                hwnd_raw: 0,
                hicon_raw: 0,
                added: false,
            })
        });
        let mut state = mutex.lock().map_err(|_| "tray state poisoned".to_string())?;
        let hwnd = ensure_tray_window_and_icon(&mut state)?;

        let info_flags = match req.urgency {
            NotifyUrgency::Critical => NIIF_ERROR,
            NotifyUrgency::Normal => NIIF_INFO,
            NotifyUrgency::Low => NIIF_NONE,
        };
        let tip_label = if req.app_name.trim().is_empty() {
            "Chronos"
        } else {
            req.app_name
        };
        let nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_INFO | NIF_TIP,
            hIcon: HICON(state.hicon_raw),
            szTip: encode_utf16_fixed(tip_label),
            szInfo: encode_utf16_fixed(req.body),
            szInfoTitle: encode_utf16_fixed(req.summary),
            dwInfoFlags: info_flags,
            Anonymous: NOTIFYICONDATAW_0 { uTimeout: 5000 },
            ..Default::default()
        };
        if unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) }.as_bool() {
            return Ok(());
        }
        if unsafe { Shell_NotifyIconW(NIM_ADD, &nid) }.as_bool() {
            state.added = true;
            return Ok(());
        }
        Err("Shell_NotifyIconW(NIF_INFO) failed".to_string())
    }

    impl Notifier for WindowsNotifier {
        fn notify(&self, req: NotificationRequest<'_>) -> Result<(), String> {
            super::notify_with_fallback(
                req,
                |r| send_winrt_toast(r, super::CHRONOS_AUMID),
                send_tray_balloon,
            )
        }
    }

    struct LocalFreeBlob {
        ptr: *mut u8,
        len: usize,
        zeroize_on_drop: bool,
    }

    impl Drop for LocalFreeBlob {
        fn drop(&mut self) {
            if !self.ptr.is_null() {
                if self.zeroize_on_drop && self.len > 0 {
                    // SAFETY: `ptr` foi alocado por CryptUnprotectData com `len` bytes válidos.
                    let slice = unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) };
                    zeroize::Zeroize::zeroize(slice);
                }
                // SAFETY: `ptr` foi retornado por CryptProtectData / CryptUnprotectData via LocalAlloc.
                unsafe {
                    let _ = windows::Win32::Foundation::LocalFree(
                        windows::Win32::Foundation::HLOCAL(self.ptr as *mut std::ffi::c_void),
                    );
                }
            }
        }
    }

    /// Cifra bytes com Windows DPAPI no escopo do usuário atual (`CryptProtectData`).
    pub fn dpapi_protect(plaintext: &[u8], entropy: &[u8]) -> Result<Vec<u8>, String> {
        use windows::Win32::Security::Cryptography::{
            CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        };
        let in_len = u32::try_from(plaintext.len())
            .map_err(|_| "dados excedem limite u32 do DPAPI".to_string())?;
        let ent_len = u32::try_from(entropy.len())
            .map_err(|_| "entropia excede limite u32 do DPAPI".to_string())?;
        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: in_len,
            pbData: plaintext.as_ptr() as *mut u8,
        };
        let entropy_blob = CRYPT_INTEGER_BLOB {
            cbData: ent_len,
            pbData: entropy.as_ptr() as *mut u8,
        };
        let mut out_blob = CRYPT_INTEGER_BLOB::default();
        // SAFETY: Ponteiros válidos durante a chamada síncrona; `out_blob` é liberado via `LocalFreeBlob`.
        unsafe {
            CryptProtectData(
                &in_blob,
                windows::core::w!("Chronos Device Keys"),
                if entropy.is_empty() {
                    None
                } else {
                    Some(&entropy_blob)
                },
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        }
        .map_err(|e| format!("CryptProtectData falhou: {e}"))?;

        let _guard = LocalFreeBlob {
            ptr: out_blob.pbData,
            len: out_blob.cbData as usize,
            zeroize_on_drop: false,
        };
        if out_blob.pbData.is_null() {
            return Err("CryptProtectData retornou ponteiro nulo".to_string());
        }
        // SAFETY: `pbData` aponta para `cbData` bytes alocados pelo DPAPI.
        let bytes = unsafe {
            std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize)
        };
        Ok(bytes.to_vec())
    }

    /// Decifra bytes protegidos por Windows DPAPI (`CryptUnprotectData`, escopo do usuário).
    pub fn dpapi_unprotect(ciphertext: &[u8], entropy: &[u8]) -> Result<Vec<u8>, String> {
        use windows::Win32::Security::Cryptography::{
            CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        };
        let in_len = u32::try_from(ciphertext.len())
            .map_err(|_| "ciphertext excede limite u32 do DPAPI".to_string())?;
        let ent_len = u32::try_from(entropy.len())
            .map_err(|_| "entropia excede limite u32 do DPAPI".to_string())?;
        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: in_len,
            pbData: ciphertext.as_ptr() as *mut u8,
        };
        let entropy_blob = CRYPT_INTEGER_BLOB {
            cbData: ent_len,
            pbData: entropy.as_ptr() as *mut u8,
        };
        let mut out_blob = CRYPT_INTEGER_BLOB::default();
        // SAFETY: Ponteiros válidos durante a chamada síncrona; `out_blob` é zerado e liberado via `LocalFreeBlob`.
        unsafe {
            CryptUnprotectData(
                &in_blob,
                None,
                if entropy.is_empty() {
                    None
                } else {
                    Some(&entropy_blob)
                },
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        }
        .map_err(|e| format!("CryptUnprotectData falhou: {e}"))?;

        let _guard = LocalFreeBlob {
            ptr: out_blob.pbData,
            len: out_blob.cbData as usize,
            zeroize_on_drop: true,
        };
        if out_blob.pbData.is_null() {
            return Err("CryptUnprotectData retornou ponteiro nulo".to_string());
        }
        // SAFETY: `pbData` aponta para `cbData` bytes decifrados pelo DPAPI.
        let bytes = unsafe {
            std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize)
        };
        Ok(bytes.to_vec())
    }

    // -----------------------------------------------------------------------
    // Windows installed apps discovery + icon PNG cache (W-3)

    fn expand_env_vars(raw: &str) -> String {
        super::expand_windows_env_vars_with(raw, |var| std::env::var(var).ok())
    }

    fn resolve_exe_if_exists(raw: &str) -> Option<PathBuf> {
        let expanded = expand_env_vars(raw.trim().trim_matches('"'));
        if expanded.is_empty() {
            return None;
        }
        let p = PathBuf::from(&expanded);
        if p.is_file()
            && p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
        {
            return Some(p);
        }
        None
    }

    fn reg_open_key(
        root: windows::Win32::System::Registry::HKEY,
        subkey: &str,
    ) -> Option<windows::Win32::System::Registry::HKEY> {
        use windows::Win32::System::Registry::{RegOpenKeyExW, HKEY, KEY_READ};
        let wide = to_wide_nul(subkey);
        let mut hkey = HKEY::default();
        let err = unsafe { RegOpenKeyExW(root, PCWSTR(wide.as_ptr()), 0, KEY_READ, &mut hkey) };
        if err.0 == 0 { Some(hkey) } else { None }
    }

    fn reg_query_string(
        hkey: windows::Win32::System::Registry::HKEY,
        value_name: Option<&str>,
    ) -> Option<String> {
        use windows::Win32::System::Registry::{RegQueryValueExW, REG_EXPAND_SZ, REG_SZ, REG_VALUE_TYPE};
        let wide_name = value_name.map(to_wide_nul);
        let name_ptr = wide_name.as_ref().map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr()));
        let mut val_type = REG_VALUE_TYPE::default();
        let mut size = 0u32;
        let err = unsafe { RegQueryValueExW(hkey, name_ptr, None, Some(&mut val_type), None, Some(&mut size)) };
        if err.0 != 0 || size == 0 || (val_type != REG_SZ && val_type != REG_EXPAND_SZ) {
            return None;
        }
        let mut buf = vec![0u16; (size as usize / 2) + 2];
        let mut buf_bytes = (buf.len() * 2) as u32;
        let err2 = unsafe {
            RegQueryValueExW(
                hkey,
                name_ptr,
                None,
                Some(&mut val_type),
                Some(buf.as_mut_ptr() as *mut u8),
                Some(&mut buf_bytes),
            )
        };
        if err2.0 != 0 {
            return None;
        }
        let s = decode_utf16_nul(&buf).trim().to_string();
        if s.is_empty() {
            None
        } else if val_type == REG_EXPAND_SZ {
            Some(expand_env_vars(&s))
        } else {
            Some(s)
        }
    }

    fn reg_query_dword(
        hkey: windows::Win32::System::Registry::HKEY,
        value_name: &str,
    ) -> Option<u32> {
        use windows::Win32::System::Registry::{RegQueryValueExW, REG_DWORD, REG_VALUE_TYPE};
        let wide_name = to_wide_nul(value_name);
        let mut val_type = REG_VALUE_TYPE::default();
        let mut val = 0u32;
        let mut size = size_of::<u32>() as u32;
        let err = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(wide_name.as_ptr()),
                None,
                Some(&mut val_type),
                Some(&mut val as *mut u32 as *mut u8),
                Some(&mut size),
            )
        };
        if err.0 == 0 && val_type == REG_DWORD {
            Some(val)
        } else {
            None
        }
    }

    fn reg_enum_subkeys(hkey: windows::Win32::System::Registry::HKEY) -> Vec<String> {
        use windows::Win32::System::Registry::RegEnumKeyExW;
        let mut out = Vec::new();
        let mut idx = 0u32;
        loop {
            let mut buf = [0u16; 512];
            let mut len = buf.len() as u32;
            let err = unsafe {
                RegEnumKeyExW(
                    hkey,
                    idx,
                    PWSTR(buf.as_mut_ptr()),
                    &mut len,
                    None,
                    PWSTR::null(),
                    None,
                    None,
                )
            };
            if err.0 != 0 {
                break;
            }
            out.push(String::from_utf16_lossy(&buf[..len as usize]));
            idx += 1;
        }
        out
    }

    fn collect_uninstall_apps(out: &mut Vec<super::WindowsAppCandidate>) {
        use windows::Win32::System::Registry::{
            RegCloseKey, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
        };
        let roots = [
            (HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
            (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"),
            (HKEY_CURRENT_USER, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
        ];
        for (hive, path) in roots {
            let Some(parent) = reg_open_key(hive, path) else { continue };
            for sub in reg_enum_subkeys(parent) {
                let Some(child) = reg_open_key(parent, &sub) else { continue };
                let name = reg_query_string(child, Some("DisplayName")).unwrap_or_default();
                let sys_comp = reg_query_dword(child, "SystemComponent").unwrap_or(0) == 1;
                let has_parent = reg_query_string(child, Some("ParentKeyName")).is_some();
                let raw_icon = reg_query_string(child, Some("DisplayIcon")).unwrap_or_default();
                let install_loc = reg_query_string(child, Some("InstallLocation")).unwrap_or_default();
                unsafe {
                    let _ = RegCloseKey(child);
                }

                if super::should_skip_windows_uninstall_entry(&name, sys_comp, has_parent, false) {
                    continue;
                }

                let (icon_path_raw, icon_idx) = super::parse_windows_display_icon(&raw_icon);
                let icon_exe = resolve_exe_if_exists(&icon_path_raw)
                    .filter(|p| !super::is_uninstaller_or_helper_exe(&p.to_string_lossy()));
                let dir_exe = if icon_exe.is_none()
                    && !install_loc.trim().is_empty()
                    && !super::is_internal_windows_system_app(&name, "", &install_loc)
                {
                    let loc = PathBuf::from(expand_env_vars(install_loc.trim().trim_matches('"')));
                    super::pick_best_exe_in_dir(&loc, &name)
                } else {
                    None
                };
                let Some(exe) = icon_exe.or(dir_exe) else {
                    continue;
                };
                let exe_str = exe.to_string_lossy().into_owned();
                let exec = super::basename_from_windows_path(&exe_str).to_string();
                let icon_src = if !icon_path_raw.is_empty() && PathBuf::from(&icon_path_raw).is_file() {
                    icon_path_raw
                } else {
                    exe_str.clone()
                };
                out.push(super::WindowsAppCandidate {
                    name,
                    exec,
                    exe_path: exe_str,
                    icon_source: icon_src,
                    icon_index: icon_idx,
                });
            }
            unsafe {
                let _ = RegCloseKey(parent);
            }
        }
    }

    fn collect_app_paths_registry(out: &mut Vec<super::WindowsAppCandidate>) {
        use windows::Win32::System::Registry::{
            RegCloseKey, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
        };
        for hive in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
            let Some(parent) = reg_open_key(hive, r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths") else {
                continue;
            };
            for sub in reg_enum_subkeys(parent) {
                if !sub.to_ascii_lowercase().ends_with(".exe") {
                    continue;
                }
                let Some(child) = reg_open_key(parent, &sub) else { continue };
                let raw = reg_query_string(child, None).unwrap_or_default();
                unsafe {
                    let _ = RegCloseKey(child);
                }
                let Some(exe) = resolve_exe_if_exists(&raw) else { continue };
                let exe_str = exe.to_string_lossy().into_owned();
                let exec = super::basename_from_windows_path(&exe_str).to_string();
                let stem = exe.file_stem().and_then(|s| s.to_str()).unwrap_or(&exec);
                let name = if stem.eq_ignore_ascii_case("msedge") {
                    "Microsoft Edge".to_string()
                } else if stem.eq_ignore_ascii_case("notepad") {
                    "Notepad".to_string()
                } else {
                    stem.to_string()
                };
                out.push(super::WindowsAppCandidate {
                    name,
                    exec,
                    exe_path: exe_str.clone(),
                    icon_source: exe_str,
                    icon_index: 0,
                });
            }
            unsafe {
                let _ = RegCloseKey(parent);
            }
        }
    }

    fn collect_start_menu_shortcuts(out: &mut Vec<super::WindowsAppCandidate>) {
        use windows::core::Interface;
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED, STGM,
        };
        use windows::Win32::UI::Shell::{IShellLinkW, ShellLink, SLGP_RAWPATH};

        let mut roots = Vec::new();
        if let Ok(pd) = std::env::var("ProgramData") {
            roots.push(PathBuf::from(pd).join(r"Microsoft\Windows\Start Menu\Programs"));
        }
        if let Ok(ad) = std::env::var("APPDATA") {
            roots.push(PathBuf::from(ad).join(r"Microsoft\Windows\Start Menu\Programs"));
        }

        let mut lnk_files = Vec::new();
        let mut stack = roots;
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
                {
                    lnk_files.push(p);
                }
            }
        }
        if lnk_files.is_empty() {
            return;
        }

        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let need_uninit = hr.is_ok();

        let shared_link: Option<(IShellLinkW, IPersistFile)> =
            unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }
                .ok()
                .and_then(|link: IShellLinkW| link.cast::<IPersistFile>().ok().map(|pf| (link, pf)));

        for lnk in lnk_files {
            let display_name = lnk
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if super::should_skip_windows_uninstall_entry(&display_name, false, false, false)
                || display_name.to_ascii_lowercase().contains("help")
                || display_name.to_ascii_lowercase().contains("readme")
            {
                continue;
            }
            let Some((ref link, ref pf)) = shared_link else {
                break;
            };
            let lnk_w = to_wide_nul(&lnk.to_string_lossy());
            if unsafe { pf.Load(PCWSTR(lnk_w.as_ptr()), STGM(0)) }.is_err() {
                continue;
            }
            let mut target_buf = [0u16; 1024];
            if unsafe { link.GetPath(&mut target_buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32) }
                .is_err()
            {
                continue;
            }
            let target_raw = decode_utf16_nul(&target_buf);
            let Some(exe) = resolve_exe_if_exists(&target_raw) else {
                continue;
            };
            let exe_str = exe.to_string_lossy().into_owned();
            if super::is_uninstaller_or_helper_exe(&exe_str) {
                continue;
            }
            let mut icon_buf = [0u16; 1024];
            let mut icon_idx = 0i32;
            let _ = unsafe { link.GetIconLocation(&mut icon_buf, &mut icon_idx) };
            let icon_loc = expand_env_vars(&decode_utf16_nul(&icon_buf));
            let icon_source = if !icon_loc.is_empty() && PathBuf::from(&icon_loc).is_file() {
                icon_loc
            } else {
                exe_str.clone()
            };
            out.push(super::WindowsAppCandidate {
                name: display_name,
                exec: super::basename_from_windows_path(&exe_str).to_string(),
                exe_path: exe_str,
                icon_source,
                icon_index: icon_idx,
            });
        }

        drop(shared_link);
        if need_uninit {
            unsafe {
                CoUninitialize();
            }
        }
    }

    fn collect_appx_and_builtin_apps(out: &mut Vec<super::WindowsAppCandidate>) {
        use windows::Win32::System::Registry::{RegCloseKey, HKEY_CURRENT_USER};

        // 1. Classic Windows inbox tools (Notepad, Calculator, Paint, Snipping Tool)
        let win_dir = std::env::var("SystemRoot")
            .or_else(|_| std::env::var("WINDIR"))
            .unwrap_or_else(|_| r"C:\Windows".to_string());
        let sys32 = PathBuf::from(&win_dir).join("System32");
        for (fname, label) in [
            ("notepad.exe", "Notepad"),
            ("calc.exe", "Calculator"),
            ("mspaint.exe", "Paint"),
            ("SnippingTool.exe", "Snipping Tool"),
        ] {
            let p = sys32.join(fname);
            if p.is_file() {
                let ps = p.to_string_lossy().into_owned();
                out.push(super::WindowsAppCandidate {
                    name: label.to_string(),
                    exec: fname.to_string(),
                    exe_path: ps.clone(),
                    icon_source: ps,
                    icon_index: 0,
                });
            }
        }

        // 2. UWP / Store packages registered for the user (Win11 Notepad, Terminal, Calculator, etc.)
        if let Some(pkgs) = reg_open_key(
            HKEY_CURRENT_USER,
            r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages",
        ) {
            for sub in reg_enum_subkeys(pkgs) {
                let Some(child) = reg_open_key(pkgs, &sub) else { continue };
                let pkg_root = reg_query_string(child, Some("PackageRootFolder")).unwrap_or_default();
                let display = reg_query_string(child, Some("DisplayName")).unwrap_or_default();
                unsafe {
                    let _ = RegCloseKey(child);
                }
                if pkg_root.is_empty() || super::should_skip_appx_package(&sub, &pkg_root) {
                    continue;
                }
                let root_path = PathBuf::from(&pkg_root);
                let manifest_path = root_path.join("AppxManifest.xml");
                let Ok(xml) = std::fs::read_to_string(&manifest_path) else {
                    continue;
                };
                let fallback = if !super::is_raw_windows_resource_name(&display) {
                    display
                } else {
                    let pkg_short = sub.split('_').next().unwrap_or(&sub).trim();
                    if super::is_raw_windows_resource_name(pkg_short) {
                        String::new()
                    } else {
                        pkg_short.to_string()
                    }
                };
                for (app_name, exe_name) in super::parse_appx_manifest_apps(&xml, &fallback) {
                    let full_exe = root_path.join(&exe_name);
                    let exe_path = if full_exe.is_file() {
                        full_exe.to_string_lossy().into_owned()
                    } else {
                        String::new()
                    };
                    out.push(super::WindowsAppCandidate {
                        name: app_name,
                        exec: exe_name,
                        exe_path: exe_path.clone(),
                        icon_source: exe_path,
                        icon_index: 0,
                    });
                }
            }
            unsafe {
                let _ = RegCloseKey(pkgs);
            }
        }

        // 3. WindowsApps execution aliases (fallback if manifest had ms-resource:)
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let win_apps = PathBuf::from(local).join(r"Microsoft\WindowsApps");
            if let Ok(entries) = std::fs::read_dir(&win_apps) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
                    {
                        let fname = p.file_name().and_then(|f| f.to_str()).unwrap_or("").to_string();
                        if fname.is_empty() || super::is_uninstaller_or_helper_exe(&fname) {
                            continue;
                        }
                        let ps = p.to_string_lossy().into_owned();
                        let label = p
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or(&fname)
                            .to_string();
                        out.push(super::WindowsAppCandidate {
                            name: label,
                            exec: fname,
                            exe_path: ps.clone(),
                            icon_source: ps,
                            icon_index: 0,
                        });
                    }
                }
            }
        }
    }

    fn icon_cache_dir() -> PathBuf {
        let local = std::env::var("LOCALAPPDATA")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        local
            .join(crate::profile::data_dir_name_for(crate::profile::is_dev()))
            .join("app_icons")
    }

    fn fnv1a_hex(input: &str) -> String {
        let mut h: u64 = 0xcbf29ce484222325;
        for b in input.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        format!("{h:016x}")
    }

    fn hicon_to_png_bytes(hicon: HICON) -> Option<Vec<u8>> {
        if hicon.0 == 0 {
            return None;
        }
        let mut info = ICONINFO::default();
        if unsafe { GetIconInfo(hicon, &mut info) }.is_err() {
            return None;
        }
        struct IconBmps(HBITMAP, HBITMAP);
        impl Drop for IconBmps {
            fn drop(&mut self) {
                unsafe {
                    if self.0.0 != 0 {
                        let _ = DeleteObject(self.0);
                    }
                    if self.1.0 != 0 {
                        let _ = DeleteObject(self.1);
                    }
                }
            }
        }
        let _bmps = IconBmps(info.hbmColor, info.hbmMask);
        if info.hbmColor.0 == 0 {
            return None;
        }

        let mut bmp = BITMAP::default();
        if unsafe {
            GetObjectW(
                info.hbmColor,
                size_of::<BITMAP>() as i32,
                Some(&mut bmp as *mut BITMAP as *mut core::ffi::c_void),
            )
        } == 0
        {
            return None;
        }
        let w = bmp.bmWidth.clamp(1, 128) as u32;
        let h = bmp.bmHeight.clamp(1, 128) as u32;

        let screen_dc = unsafe { GetDC(None) };
        if screen_dc.0 == 0 {
            return None;
        }
        let mem_dc = unsafe { CreateCompatibleDC(screen_dc) };
        if mem_dc.0 == 0 {
            unsafe {
                ReleaseDC(None, screen_dc);
            }
            return None;
        }

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut color_bgra = vec![0u8; (w as usize) * (h as usize) * 4];
        let lines = unsafe {
            GetDIBits(
                mem_dc,
                info.hbmColor,
                0,
                h,
                Some(color_bgra.as_mut_ptr() as *mut core::ffi::c_void),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        };
        let mut mask_bgra: Option<Vec<u8>> = None;
        if lines > 0 && info.hbmMask.0 != 0 {
            let mut m = vec![0u8; (w as usize) * (h as usize) * 4];
            let mlines = unsafe {
                GetDIBits(
                    mem_dc,
                    info.hbmMask,
                    0,
                    h,
                    Some(m.as_mut_ptr() as *mut core::ffi::c_void),
                    &mut bmi,
                    DIB_RGB_COLORS,
                )
            };
            if mlines > 0 {
                mask_bgra = Some(m);
            }
        }

        unsafe {
            let _ = DeleteDC(mem_dc);
            ReleaseDC(None, screen_dc);
        }
        if lines <= 0 {
            return None;
        }
        let rgba = super::bgra_icon_pixels_to_rgba(&color_bgra, mask_bgra.as_deref(), w, h);
        if rgba.is_empty() {
            return None;
        }
        Some(encode_png(w, h, &rgba))
    }

    fn icon_cache_file(cand: &super::WindowsAppCandidate, cache_dir: &std::path::Path) -> Option<(String, PathBuf)> {
        let src = if !cand.icon_source.trim().is_empty() {
            cand.icon_source.trim()
        } else {
            cand.exe_path.trim()
        };
        if src.is_empty() {
            return None;
        }
        let cache_key = format!("{}#{}", src.to_ascii_lowercase(), cand.icon_index);
        let out_file = cache_dir.join(format!("{}.png", fnv1a_hex(&cache_key)));
        Some((src.to_string(), out_file))
    }

    fn cached_icon_png_if_exists(cand: &super::WindowsAppCandidate, cache_dir: &std::path::Path) -> String {
        let Some((_, out_file)) = icon_cache_file(cand, cache_dir) else {
            return String::new();
        };
        if out_file.is_file() {
            out_file.to_string_lossy().into_owned()
        } else {
            String::new()
        }
    }

    fn extract_icon_png_cached(cand: &super::WindowsAppCandidate, cache_dir: &std::path::Path) -> String {
        let Some((src, out_file)) = icon_cache_file(cand, cache_dir) else {
            return String::new();
        };
        if out_file.is_file() {
            return out_file.to_string_lossy().into_owned();
        }
        if !PathBuf::from(&src).is_file() {
            return String::new();
        }

        let wide = to_wide_nul(&src);
        let mut large_icon = HICON::default();
        let extracted = unsafe {
            ExtractIconExW(
                PCWSTR(wide.as_ptr()),
                cand.icon_index,
                Some(&mut large_icon),
                None,
                1,
            )
        };
        let mut hicon = if extracted > 0 && large_icon.0 != 0 {
            large_icon
        } else {
            let mut sfi = SHFILEINFOW::default();
            let res = unsafe {
                SHGetFileInfoW(
                    PCWSTR(wide.as_ptr()),
                    windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL,
                    Some(&mut sfi),
                    size_of::<SHFILEINFOW>() as u32,
                    SHGFI_ICON | SHGFI_LARGEICON,
                )
            };
            if res != 0 { sfi.hIcon } else { HICON::default() }
        };
        if hicon.0 == 0 {
            return String::new();
        }
        let png = hicon_to_png_bytes(hicon);
        unsafe {
            let _ = DestroyIcon(hicon);
            hicon = HICON::default();
            let _ = hicon;
        }
        let Some(bytes) = png else {
            return String::new();
        };
        if std::fs::create_dir_all(cache_dir).is_ok() && std::fs::write(&out_file, bytes).is_ok() {
            return out_file.to_string_lossy().into_owned();
        }
        String::new()
    }

    static ICON_CANDIDATES: OnceLock<Mutex<HashMap<String, super::WindowsAppCandidate>>> =
        OnceLock::new();

    struct AppsScanState {
        scanning: bool,
        cached: Option<(Instant, Vec<crate::engine::InstalledAppItem>)>,
    }

    static APPS_SCAN_CACHE: OnceLock<(Mutex<AppsScanState>, Condvar)> = OnceLock::new();
    const APPS_CACHE_TTL: Duration = Duration::from_secs(120);

    fn scan_installed_windows_apps_uncached() -> Result<Vec<crate::engine::InstalledAppItem>, String> {
        let mut c1 = Vec::new();
        let mut c2 = Vec::new();
        let mut c3 = Vec::new();
        let mut c4 = Vec::new();
        std::thread::scope(|s| {
            s.spawn(|| collect_start_menu_shortcuts(&mut c1));
            s.spawn(|| collect_app_paths_registry(&mut c2));
            s.spawn(|| collect_uninstall_apps(&mut c3));
            s.spawn(|| collect_appx_and_builtin_apps(&mut c4));
        });
        let mut candidates = Vec::with_capacity(c1.len() + c2.len() + c3.len() + c4.len());
        candidates.extend(c1);
        candidates.extend(c2);
        candidates.extend(c3);
        candidates.extend(c4);

        if candidates.is_empty() {
            return Err("No installed applications found in Start Menu, Registry, or WindowsApps.".to_string());
        }
        let cache_dir = icon_cache_dir();
        let mut icon_map = HashMap::new();
        let items = super::merge_and_dedupe_windows_apps_with_source(
            candidates,
            |c| cached_icon_png_if_exists(c, &cache_dir),
            |key, c| {
                icon_map.insert(key.to_string(), c.clone());
            },
        );
        if let Ok(mut guard) = ICON_CANDIDATES.get_or_init(|| Mutex::new(HashMap::new())).lock() {
            *guard = icon_map;
        }
        Ok(items)
    }

    pub fn list_installed_windows_apps() -> Result<Vec<crate::engine::InstalledAppItem>, String> {
        let (lock, cvar) = APPS_SCAN_CACHE.get_or_init(|| {
            (
                Mutex::new(AppsScanState {
                    scanning: false,
                    cached: None,
                }),
                Condvar::new(),
            )
        });
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some((ts, ref items)) = state.cached {
                if ts.elapsed() < APPS_CACHE_TTL && !items.is_empty() {
                    return Ok(items.clone());
                }
            }
            if !state.scanning {
                state.scanning = true;
                break;
            }
            state = cvar.wait(state).unwrap_or_else(|e| e.into_inner());
        }
        drop(state);

        let res = scan_installed_windows_apps_uncached();
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.scanning = false;
        if let Ok(ref items) = res {
            if !items.is_empty() {
                state.cached = Some((Instant::now(), items.clone()));
            }
        }
        cvar.notify_all();
        res
    }

    pub fn resolve_windows_app_icon(exec: &str) -> String {
        let key = super::basename_from_windows_path(exec).trim().to_ascii_lowercase();
        if key.is_empty() {
            return String::new();
        }
        let cand = ICON_CANDIDATES
            .get()
            .and_then(|m| m.lock().ok())
            .and_then(|g| g.get(&key).cloned());
        let Some(cand) = cand else {
            return String::new();
        };
        let cache_dir = icon_cache_dir();
        extract_icon_png_cached(&cand, &cache_dir)
    }

    /// Reads a `REG_SZ` or `REG_EXPAND_SZ` string value from `HKCU` (`hkcu = true`) or
    /// `HKLM` (`hkcu = false`). Returns `None` if missing, unreadable, or empty.
    pub fn read_registry_string(hkcu: bool, subkey: &str, value_name: &str) -> Option<String> {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::ERROR_SUCCESS;
        use windows::Win32::System::Registry::{
            RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER,
            HKEY_LOCAL_MACHINE, KEY_READ, REG_EXPAND_SZ, REG_SZ, REG_VALUE_TYPE,
        };

        let root = if hkcu {
            HKEY_CURRENT_USER
        } else {
            HKEY_LOCAL_MACHINE
        };
        let subkey_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
        let val_w: Vec<u16> = value_name.encode_utf16().chain(std::iter::once(0)).collect();
        let mut hkey = HKEY::default();
        let rc = unsafe { RegOpenKeyExW(root, PCWSTR(subkey_w.as_ptr()), 0, KEY_READ, &mut hkey) };
        if rc != ERROR_SUCCESS {
            return None;
        }
        let mut val_type = REG_VALUE_TYPE::default();
        let mut data_len = 0u32;
        let qrc = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(val_w.as_ptr()),
                None,
                Some(&mut val_type),
                None,
                Some(&mut data_len),
            )
        };
        if qrc != ERROR_SUCCESS || data_len == 0 {
            unsafe {
                let _ = RegCloseKey(hkey);
            }
            return None;
        }
        let mut buf = vec![0u8; data_len as usize];
        let qrc2 = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(val_w.as_ptr()),
                None,
                Some(&mut val_type),
                Some(buf.as_mut_ptr()),
                Some(&mut data_len),
            )
        };
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        if qrc2 != ERROR_SUCCESS || (val_type != REG_SZ && val_type != REG_EXPAND_SZ) {
            return None;
        }
        let u16_count = (data_len as usize).min(buf.len()) / 2;
        let mut u16_vals = Vec::with_capacity(u16_count);
        for chunk in buf[..u16_count * 2].chunks_exact(2) {
            u16_vals.push(u16::from_le_bytes([chunk[0], chunk[1]]));
        }
        while u16_vals.last() == Some(&0) {
            u16_vals.pop();
        }
        let s = String::from_utf16_lossy(&u16_vals).trim().to_string();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }

    /// windows-rs caches WinRT factories in statics; the MTA must outlive every guard, or COM
    /// unloads the DLL behind the cached pointer (0xC0000005 in CI run 50717493416).
    #[cfg(test)]
    mod com_mta_tests {
        use super::*;

        fn mta_alive_from_fresh_thread() -> bool {
            use windows::Win32::System::Com::{
                CoGetApartmentType, APTTYPE, APTTYPEQUALIFIER, APTTYPE_MTA,
            };
            std::thread::spawn(|| {
                let mut kind = APTTYPE::default();
                let mut qualifier = APTTYPEQUALIFIER::default();
                unsafe { CoGetApartmentType(&mut kind, &mut qualifier) }.is_ok() && kind == APTTYPE_MTA
            })
            .join()
            .unwrap()
        }

        #[test]
        fn mta_survives_last_guard_drop() {
            std::thread::spawn(|| drop(enter_com_mta().unwrap())).join().unwrap();
            assert!(mta_alive_from_fresh_thread(), "MTA died with the last guard");
        }

        #[test]
        fn mta_survives_guard_on_sta_thread() {
            use windows::Win32::System::Com::{
                CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED,
            };
            std::thread::spawn(|| {
                assert!(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok());
                drop(enter_com_mta().unwrap());
                unsafe { CoUninitialize() };
            })
            .join()
            .unwrap();
            assert!(mta_alive_from_fresh_thread(), "MTA not kept when the caller is STA");
        }

        #[test]
        fn smtc_repeated_calls_from_short_lived_threads_do_not_crash() {
            for _ in 0..30 {
                std::thread::spawn(fetch_smtc_playing_lines).join().unwrap();
            }
        }
    }
}

#[cfg(target_os = "windows")]
pub use imp::{
    dpapi_protect, dpapi_unprotect, fetch_smtc_playing_lines, list_installed_windows_apps,
    pause_smtc_playing_sessions, read_registry_string, resolve_windows_app_icon,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_path_and_class_normalization() {
        assert_eq!(
            basename_from_windows_path(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
            "chrome.exe"
        );
        assert_eq!(basename_from_windows_path("C:/Games/steam.exe/"), "steam.exe");
        assert_eq!(
            normalize_windows_class(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"),
            "msedge"
        );
        assert_eq!(normalize_windows_class("Discord.EXE"), "discord");
        assert_eq!(normalize_windows_class("obsidian"), "obsidian");
    }

    #[test]
    fn hwnd_address_roundtrip_and_invalid() {
        let addr = format_hwnd_address(0x1234ABCD);
        assert_eq!(addr, "0x1234abcd");
        assert_eq!(parse_hwnd_address(&addr), Some(0x1234ABCD));
        assert_eq!(parse_hwnd_address("  0X1a2b "), Some(0x1A2B));
        assert_eq!(parse_hwnd_address(""), None);
        assert_eq!(parse_hwnd_address("0x"), None);
        assert_eq!(parse_hwnd_address("not_hex"), None);
    }

    #[test]
    fn utf16_fixed_encoding_truncates_safely_at_surrogate_boundaries() {
        let buf: [u16; 8] = encode_utf16_fixed("Chronos");
        assert_eq!(decode_utf16_nul(&buf), "Chronos");
        assert_eq!(buf[7], 0);

        // Emoji takes 2 UTF-16 code units; buffer of 4 has room for 3 units.
        // "ab😀" needs 4 units + NUL -> emoji must not leave an unpaired high surrogate.
        let trunc: [u16; 4] = encode_utf16_fixed("ab😀cd");
        assert_eq!(decode_utf16_nul(&trunc), "ab");
        assert_eq!(trunc[2], 0);
    }

    #[test]
    fn process_pattern_matching_checks_stem_and_full_path() {
        assert!(process_matches_pattern("chrome.exe", None, "CHROME"));
        assert!(process_matches_pattern("msedge.exe", None, "msedge"));
        assert!(!process_matches_pattern(
            "python.exe",
            Some(r"C:\Users\alice\AppData\Local\Programs\MyApp\python.exe"),
            "myapp"
        ));
        assert!(process_matches_pattern(
            "python.exe",
            Some(r"C:\Users\alice\AppData\Local\Programs\MyApp\python.exe"),
            r"C:\Users\alice\AppData\Local\Programs\MyApp\python.exe"
        ));
        assert!(!process_matches_pattern("notepad.exe", None, "firefox"));
        assert!(!process_matches_pattern("notepad.exe", None, "   "));
    }

    #[test]
    fn badge_png_renders_valid_header_and_urgency_colors() {
        let rgba_low = render_badge_rgba("", 0, None);
        let rgba_crit = render_badge_rgba("", 2, None);
        assert_eq!(rgba_low.len(), 64 * 64 * 4);
        assert_ne!(rgba_low, rgba_crit);
        let png = encode_png(64, 64, &rgba_crit);
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(png.len() > 64);
    }

    #[test]
    fn toast_xml_builder_escapes_special_chars_and_handles_urgency() {
        assert_eq!(CHRONOS_AUMID, "Chronos.Focus.App");
        let xml_crit = build_toast_xml(
            "Limite <Atingido> & \"Bloqueado\"",
            "Restam 0's\0",
            NotifyUrgency::Critical,
        );
        assert_eq!(
            xml_crit,
            "<toast duration=\"long\"><visual><binding template=\"ToastGeneric\"><text>Limite &lt;Atingido&gt; &amp; &quot;Bloqueado&quot;</text><text>Restam 0&apos;s</text></binding></visual></toast>"
        );

        let xml_low = build_toast_xml("Chronos", "Modo foco ativo", NotifyUrgency::Low);
        assert!(xml_low.contains("duration=\"short\""));
        assert!(xml_low.contains("<audio silent=\"true\"/>"));
    }

    #[test]
    fn notifier_fallback_uses_winrt_toast_first_and_tray_balloon_on_failure() {
        let req = NotificationRequest {
            summary: "Aviso",
            body: "Restam 5 min",
            urgency: NotifyUrgency::Normal,
            app_name: "Chronos",
        };

        let mut toast_calls = 0usize;
        let mut balloon_calls = 0usize;
        assert!(notify_with_fallback(
            req.clone(),
            |_| {
                toast_calls += 1;
                Ok(())
            },
            |_| {
                balloon_calls += 1;
                Ok(())
            }
        )
        .is_ok());
        assert_eq!(toast_calls, 1);
        assert_eq!(balloon_calls, 0);

        // When WinRT ToastNotificationManager fails (e.g. AUMID not registered), falls back to tray balloon.
        assert!(notify_with_fallback(
            req,
            |_| {
                toast_calls += 1;
                Err("Element not found (0x80070490)".to_string())
            },
            |_| {
                balloon_calls += 1;
                Ok(())
            }
        )
        .is_ok());
        assert_eq!(toast_calls, 2);
        assert_eq!(balloon_calls, 1);
    }

    #[test]
    fn smtc_source_app_normalization_and_playing_line_mapping() {
        assert_eq!(normalize_smtc_source_app("chrome.exe"), "chrome");
        assert_eq!(
            normalize_smtc_source_app(r"C:\Program Files\Microsoft\Edge\Application\msedge.exe"),
            "msedge"
        );
        assert_eq!(normalize_smtc_source_app("308046B0AF4A39CB"), "firefox");
        assert_eq!(
            normalize_smtc_source_app("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"),
            "spotifyab.spotifymusic"
        );
        assert_eq!(
            normalize_smtc_source_app("Vendor.MediaSuite_abc12345!Player"),
            "vendor.mediasuite player"
        );
        assert_eq!(
            normalize_smtc_source_app("Microsoft.MicrosoftEdge.Stable_8wekyb3d8bbwe!App"),
            "microsoft.microsoftedge.stable"
        );

        assert_eq!(
            smtc_session_to_playing_line(false, "chrome.exe", "Paused Video", "", ""),
            None
        );
        assert_eq!(
            smtc_session_to_playing_line(true, "chrome.exe", "Vídeo X", "Canal Y", ""),
            Some(vec![
                "Playing".to_string(),
                "chrome".to_string(),
                "Vídeo X".to_string(),
                String::new(),
                String::new(),
            ])
        );
        assert_eq!(
            smtc_session_to_playing_line(
                true,
                "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify",
                "",
                "Artist Name",
                ""
            ),
            Some(vec![
                "Playing".to_string(),
                "spotifyab.spotifymusic".to_string(),
                "Artist Name".to_string(),
                String::new(),
                String::new(),
            ])
        );
    }

    #[test]
    fn windows_app_state_path_uses_local_appdata_and_respects_dev_profile() {
        assert_eq!(
            windows_app_state_path_for(Some(r"C:\Users\Alice\AppData\Local"), None, false),
            std::path::PathBuf::from(r"C:\Users\Alice\AppData\Local")
                .join("chronos")
                .join("app.json")
        );
        assert_eq!(
            windows_app_state_path_for(Some(r"C:\Users\Alice\AppData\Local"), None, true),
            std::path::PathBuf::from(r"C:\Users\Alice\AppData\Local")
                .join("chronos-dev")
                .join("app.json")
        );
    }

    #[test]
    fn windows_installed_apps_helpers_parse_dedupe_filter_and_infer_tags() {
        assert_eq!(
            parse_windows_display_icon(r#""C:\Program Files\App\app.exe",0"#),
            (r"C:\Program Files\App\app.exe".to_string(), 0)
        );
        assert_eq!(
            parse_windows_display_icon(r"C:\Windows\System32\notepad.exe,-2"),
            (r"C:\Windows\System32\notepad.exe".to_string(), -2)
        );
        assert_eq!(
            expand_windows_env_vars_with(r"%SystemRoot%\System32\notepad.exe", |k| {
                (k == "SystemRoot").then(|| r"C:\Windows".to_string())
            }),
            r"C:\Windows\System32\notepad.exe"
        );

        assert!(is_uninstaller_or_helper_exe(r"C:\App\unins000.exe"));
        assert!(is_uninstaller_or_helper_exe("msiexec.exe"));
        assert!(!is_uninstaller_or_helper_exe("notepad.exe"));

        assert!(should_skip_windows_uninstall_entry("Microsoft Visual C++ 2022 Redistributable", false, false, false));
        assert!(should_skip_windows_uninstall_entry("Some App", true, false, false));
        assert!(!should_skip_windows_uninstall_entry("Mozilla Firefox", false, false, false));

        assert_eq!(infer_windows_app_tags("Microsoft Edge", "msedge.exe"), "Navegadores");
        assert_eq!(infer_windows_app_tags("Notepad", "notepad.exe"), "Utilitários");
        assert_eq!(infer_windows_app_tags("Custom App", "custom.exe"), "Outros");

        let xml = r#"<Package><Properties><DisplayName>Windows Notepad</DisplayName></Properties><Applications><Application Id="App" Executable="Notepad\Notepad.exe"><uap:VisualElements DisplayName="Notepad"/></Application></Applications></Package>"#;
        assert_eq!(
            parse_appx_manifest_apps(xml, "Fallback"),
            vec![("Notepad".to_string(), "Notepad.exe".to_string())]
        );

        let merged = merge_and_dedupe_windows_apps(
            vec![
                WindowsAppCandidate {
                    name: "notepad".to_string(),
                    exec: "notepad.exe".to_string(),
                    exe_path: String::new(),
                    icon_source: String::new(),
                    icon_index: 0,
                },
                WindowsAppCandidate {
                    name: "Notepad".to_string(),
                    exec: r"C:\Windows\System32\notepad.exe".to_string(),
                    exe_path: r"C:\Windows\System32\notepad.exe".to_string(),
                    icon_source: r"C:\Windows\System32\notepad.exe".to_string(),
                    icon_index: 0,
                },
                WindowsAppCandidate {
                    name: "Uninstall Notepad".to_string(),
                    exec: "unins000.exe".to_string(),
                    exe_path: r"C:\unins000.exe".to_string(),
                    icon_source: String::new(),
                    icon_index: 0,
                },
            ],
            |c| format!("/cache/{}.png", c.exec),
        );
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].id, "notepad.exe");
        assert_eq!(merged[0].name, "Notepad");
        assert_eq!(merged[0].exec, "notepad.exe");
        assert_eq!(merged[0].icon_name, "Utilitários");
        assert_eq!(merged[0].icon_path, "/cache/notepad.exe.png");

        // BGRA with alpha=0 falls back to AND mask
        let color = [10u8, 20, 30, 0, 40, 50, 60, 0];
        let mask = [0u8, 0, 0, 0, 255, 255, 255, 0];
        let rgba = bgra_icon_pixels_to_rgba(&color, Some(&mask), 2, 1);
        assert_eq!(rgba, vec![30, 20, 10, 255, 60, 50, 40, 0]);

        let tmp = std::env::temp_dir().join(format!("chronos_pick_exe_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(tmp.join("unins000.exe"), b"").unwrap();
        std::fs::write(tmp.join("helper.exe"), b"").unwrap();
        std::fs::write(tmp.join("MyApp.exe"), b"").unwrap();
        let picked = pick_best_exe_in_dir(&tmp, "MyApp").unwrap();
        assert_eq!(picked.file_name().unwrap().to_str().unwrap(), "MyApp.exe");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn windows_w18_filters_raw_resource_and_internal_system_apps() {
        assert!(is_raw_windows_resource_name("@{1527c705-839a-4527-99ab-974677102b34_10.0.22621.1?ms-resource://x}"));
        assert!(is_raw_windows_resource_name("ms-resource:AppDisplayName"));
        assert!(is_raw_windows_resource_name("1527c705-839a-4527-99ab-974677102b34"));
        assert!(!is_raw_windows_resource_name("Notepad"));

        // AppxManifest with AppListEntry="none" or ms-resource fallback must not produce raw entries.
        let hidden_xml = r#"<Package><Properties><DisplayName>ms-resource:PkgName</DisplayName></Properties><Applications><Application Id="Picker" Executable="FilePicker.exe"><uap:VisualElements DisplayName="ms-resource:AppName" AppListEntry="none"/></Application></Applications></Package>"#;
        assert!(parse_appx_manifest_apps(hidden_xml, "@{1527c705-839a-4527-99ab-974677102b34?ms-resource://a}").is_empty());

        let raw_fallback_xml = r#"<Package><Properties><DisplayName>ms-resource:PkgName</DisplayName></Properties><Applications><Application Id="App" Executable="AppResolverUX.exe"><uap:VisualElements DisplayName="ms-resource:AppName"/></Application></Applications></Package>"#;
        assert!(parse_appx_manifest_apps(raw_fallback_xml, "@{E2A4F912-2574-4A75-9BB0-0D023378592B?ms-resource://a}").is_empty());

        let merged = merge_and_dedupe_windows_apps(
            vec![
                WindowsAppCandidate {
                    name: "@{1527c705-839a-4527-99ab-974677102b34_10.0.22621.1}".to_string(),
                    exec: "FilePicker.exe".to_string(),
                    exe_path: r"C:\Windows\SystemApps\1527c705-839a\FilePicker.exe".to_string(),
                    icon_source: String::new(),
                    icon_index: 0,
                },
                WindowsAppCandidate {
                    name: "ms-resource:AppTitle".to_string(),
                    exec: "FileExplorer.exe".to_string(),
                    exe_path: r"C:\Windows\SystemApps\c5e2524a\FileExplorer.exe".to_string(),
                    icon_source: String::new(),
                    icon_index: 0,
                },
                WindowsAppCandidate {
                    name: "AppResolverUX".to_string(),
                    exec: "AppResolverUX.exe".to_string(),
                    exe_path: r"C:\Windows\SystemApps\E2A4F912\AppResolverUX.exe".to_string(),
                    icon_source: String::new(),
                    icon_index: 0,
                },
                WindowsAppCandidate {
                    name: "ActionsMcpHost".to_string(),
                    exec: "ActionsMcpHost.exe".to_string(),
                    exe_path: r"C:\Program Files\WindowsApps\ActionsMcpHost\ActionsMcpHost.exe".to_string(),
                    icon_source: String::new(),
                    icon_index: 0,
                },
                WindowsAppCandidate {
                    name: "Application Verifier (WOW)".to_string(),
                    exec: "appverif.exe".to_string(),
                    exe_path: r"C:\Windows\SysWOW64\appverif.exe".to_string(),
                    icon_source: String::new(),
                    icon_index: 0,
                },
                WindowsAppCandidate {
                    name: "Administrative Tools".to_string(),
                    exec: "control.exe".to_string(),
                    exe_path: r"C:\Windows\System32\control.exe".to_string(),
                    icon_source: String::new(),
                    icon_index: 0,
                },
                WindowsAppCandidate {
                    name: "Microsoft Edge".to_string(),
                    exec: "msedge.exe".to_string(),
                    exe_path: r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe".to_string(),
                    icon_source: String::new(),
                    icon_index: 0,
                },
            ],
            |_| String::new(),
        );
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].name, "Microsoft Edge");
        assert_eq!(merged[0].exec, "msedge.exe");
    }

    #[test]
    fn windows_w24_skips_framework_appx_and_broad_dirs() {
        assert!(should_skip_appx_package(
            "Microsoft.VCLibs.140.00_14.0.33519.0_x64__8wekyb3d8bbwe",
            r"C:\Program Files\WindowsApps\Microsoft.VCLibs.140.00"
        ));
        assert!(should_skip_appx_package(
            "MicrosoftWindows.Client.CBS_1000.22684.1000.0_x64__cw5n1h2txyewy",
            r"C:\Windows\SystemApps\MicrosoftWindows.Client.CBS"
        ));
        assert!(!should_skip_appx_package(
            "Microsoft.WindowsNotepad_11.2405.13.0_x64__8wekyb3d8bbwe",
            r"C:\Program Files\WindowsApps\Microsoft.WindowsNotepad_11.2405.13.0_x64"
        ));
        assert!(is_broad_windows_dir(std::path::Path::new(r"C:\Windows\System32")));
        assert!(is_broad_windows_dir(std::path::Path::new(r"C:\Program Files (x86)")));
        assert!(!is_broad_windows_dir(std::path::Path::new(r"C:\Program Files\Mozilla Firefox")));
    }

    #[test]
    fn fx_w1_firefox_uia_helpers_and_ctrl_l_fallback_order() {
        assert!(is_firefox_window_class("MozillaWindowClass"));
        assert!(is_firefox_window_class("firefox"));
        assert!(!is_firefox_window_class("Chrome_WidgetWin_1"));

        // Firefox allows descending root/level-1 chrome Document, never deeper webpage DOMs.
        assert!(should_descend_uia_node(true, 0, true));
        assert!(should_descend_uia_node(true, 1, true));
        assert!(!should_descend_uia_node(true, 2, true));
        assert!(!should_descend_uia_node(true, 0, false));
        assert!(should_descend_uia_node(false, 4, false));

        assert!(is_preferred_address_bar_automation_id("urlbar-input"));
        assert!(is_preferred_address_bar_automation_id("urlbar"));
        assert!(is_preferred_address_bar_automation_id("addressEdit"));
        assert!(!is_preferred_address_bar_automation_id("search-box"));
        assert!(is_non_address_bar_automation_id("findbar-textbox"));
        assert!(is_non_address_bar_automation_id("search-tabs-input"));
        assert!(!is_non_address_bar_automation_id("urlbar-input"));

        let blocked_url = "http://127.0.0.1:4545/blocked?entity=r1&site=example.com&url=https%3A%2F%2Fexample.com&via=nav";
        assert!(address_bar_value_accepted(blocked_url, blocked_url));
        assert!(address_bar_value_accepted("127.0.0.1:4545/blocked?entity=r1", blocked_url));
        assert!(!address_bar_value_accepted("https://example.com/", blocked_url));
        assert!(!address_bar_value_accepted("", blocked_url));

        let units = url_to_unicode_code_units(blocked_url);
        assert_eq!(String::from_utf16(&units).unwrap(), blocked_url);

        // Plan order: UIA succeeds -> Ctrl+L fallback is NOT invoked.
        let steps = std::cell::RefCell::new(Vec::new());
        let ok = navigate_active_tab_plan(
            &mut || {
                steps.borrow_mut().push("uia");
                true
            },
            &mut || {
                steps.borrow_mut().push("ctrl_l");
                true
            },
        );
        assert!(ok);
        assert_eq!(*steps.borrow(), vec!["uia"]);

        // UIA fails (Firefox address bar inaccessible) -> Ctrl+L fallback runs and succeeds.
        let steps2 = std::cell::RefCell::new(Vec::new());
        let ok2 = navigate_active_tab_plan(
            &mut || {
                steps2.borrow_mut().push("uia");
                false
            },
            &mut || {
                steps2.borrow_mut().push("ctrl_l");
                true
            },
        );
        assert!(ok2);
        assert_eq!(*steps2.borrow(), vec!["uia", "ctrl_l"]);

        // Both fail -> returns false so engine falls back to closing tab + screen block.
        let steps3 = std::cell::RefCell::new(Vec::new());
        let ok3 = navigate_active_tab_plan(
            &mut || {
                steps3.borrow_mut().push("uia");
                false
            },
            &mut || {
                steps3.borrow_mut().push("ctrl_l");
                false
            },
        );
        assert!(!ok3);
        assert_eq!(*steps3.borrow(), vec!["uia", "ctrl_l"]);
    }

    #[test]
    fn pkill_broad_windows_process_matches_pattern_exact_only() {
        assert!(process_matches_pattern("sleep.exe", None, "sleep"));
        assert!(process_matches_pattern(
            "sleep.exe",
            Some(r"C:\Tools\sleep.exe"),
            r"C:\Tools\sleep.exe"
        ));
        assert!(!process_matches_pattern("bash.exe", None, "sh"));
        assert!(!process_matches_pattern("powershell.exe", None, "sh"));
        assert!(!process_matches_pattern("autosleep.exe", None, "sleep"));
        assert!(!process_matches_pattern(
            "notepad.exe",
            Some(r"C:\Users\alice\AppData\Local\Programs\sleep\notepad.exe"),
            "sleep"
        ));
        assert!(!process_matches_pattern(
            "notepad.exe",
            Some(r"C:\Users\alice\AppData\Local\Programs\MyApp\notepad.exe"),
            "app"
        ));
        assert!(!process_matches_pattern("chronos_app.exe", None, "chronos"));
        assert!(!process_matches_pattern("chronos_app.exe", None, "chronos_app"));
        assert!(!process_matches_pattern("chronos_guard_win.exe", None, "chronos_guard_win"));
    }

    #[test]
    fn app1_windows_close_helpers_require_exact_non_browser_match() {
        assert!(!windows_class_matches_close_pattern("msedge", "msedge", "microsoft"));
        assert!(!windows_class_matches_close_pattern("msedge", "msedge", "msedge"));
        assert!(windows_class_matches_close_pattern("Discord.exe", "Discord.exe", "discord"));
        assert!(!windows_class_matches_close_pattern("discord_helper", "discord_helper", "discord"));

        assert!(!windows_title_matches_close_pattern("x - Microsoft Edge", "microsoft"));
        assert!(!windows_title_matches_close_pattern("Discord - Google Chrome", "Discord"));
        assert!(!windows_title_matches_close_pattern("Notas da aula - Word", "Notas"));
        assert!(windows_title_matches_close_pattern("MÚSICA", "música"));
        assert!(!windows_title_matches_close_pattern("Bloqueado - Chronos", "Bloqueado - Chronos"));
    }
}
