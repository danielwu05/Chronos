//! System "Do Not Disturb" integration during focus (item 8: Linux & Windows).
//!
//! - Linux: detects `mako`, `swaync`, `dunst`, `kde` (D-Bus `org.freedesktop.Notifications`
//!   `Inhibit`/`UnInhibit`), or `gnome` (`gsettings show-banners`). If none are available,
//!   reports `available = false` with explanation.
//! - Windows: no stable public API for Focus/DND; reports `available = false`
//!   (`"windows_unsupported"`) so Chronos only silences its own notifications.
//! - Saves prior DND state and only disables DND on focus exit if Chronos turned it on.

use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;

use crate::db;

pub const DND_DURING_FOCUS_KEY: &str = "dnd_during_focus";
const DND_MANAGED_KEY: &str = "dnd_managed_by_chronos";
const DND_BACKEND_USED_KEY: &str = "dnd_managed_backend";

static SYNC_LOCK: Mutex<()> = Mutex::new(());
static SHUTDOWN_RESTORED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DndBackendKind {
    Mako,
    Swaync,
    Dunst,
    Kde,
    Gnome,
    UnsupportedWindows,
    None,
}

impl DndBackendKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DndBackendKind::Mako => "mako",
            DndBackendKind::Swaync => "swaync",
            DndBackendKind::Dunst => "dunst",
            DndBackendKind::Kde => "kde",
            DndBackendKind::Gnome => "gnome",
            DndBackendKind::UnsupportedWindows => "windows_unsupported",
            DndBackendKind::None => "none",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim() {
            "mako" => DndBackendKind::Mako,
            "swaync" => DndBackendKind::Swaync,
            "dunst" => DndBackendKind::Dunst,
            "kde" => DndBackendKind::Kde,
            "gnome" => DndBackendKind::Gnome,
            "windows_unsupported" => DndBackendKind::UnsupportedWindows,
            _ => DndBackendKind::None,
        }
    }

    pub fn is_available(self) -> bool {
        matches!(
            self,
            DndBackendKind::Mako
                | DndBackendKind::Swaync
                | DndBackendKind::Dunst
                | DndBackendKind::Kde
                | DndBackendKind::Gnome
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FocusDndStatus {
    pub available: bool,
    pub backend: String,
    pub enabled_during_focus: bool,
    pub system_dnd_active: bool,
    pub managed_by_chronos: bool,
    /// `"ok"`, `"windows_unsupported"`, or `"no_backend"`.
    pub reason: String,
}

pub trait DndDriver {
    fn detect(&self) -> DndBackendKind;
    fn is_dnd_active(&self, backend: DndBackendKind) -> Result<bool, String>;
    fn set_dnd_active(&self, backend: DndBackendKind, on: bool) -> Result<(), String>;
}

pub fn is_dnd_during_focus_enabled() -> bool {
    db::try_get_conn()
        .and_then(|_| db::get_config(DND_DURING_FOCUS_KEY))
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

pub fn is_managed_by_chronos() -> bool {
    db::try_get_conn()
        .and_then(|_| db::get_config(DND_MANAGED_KEY))
        .is_some_and(|v| v == "1")
}

pub fn set_dnd_during_focus_enabled(enabled: bool) -> Result<FocusDndStatus, String> {
    if db::try_get_conn().is_none() {
        return Err("Banco de dados não inicializado.".to_string());
    }
    db::set_config(DND_DURING_FOCUS_KEY, if enabled { "1" } else { "0" })
        .map_err(|e| e.to_string())?;
    let _ = db::bump_state_revision();
    let focus_active = crate::pomodoro::is_focus_active(crate::trusted_time::now_secs());
    sync_focus_dnd(focus_active);
    Ok(get_status())
}

pub fn get_status() -> FocusDndStatus {
    get_status_with(&RealDndDriver)
}

pub fn get_status_with(driver: &dyn DndDriver) -> FocusDndStatus {
    let backend = driver.detect();
    let enabled = is_dnd_during_focus_enabled();
    let managed = is_managed_by_chronos();
    let active = if backend.is_available() {
        driver.is_dnd_active(backend).unwrap_or(false)
    } else {
        false
    };
    let reason = match backend {
        DndBackendKind::UnsupportedWindows => "windows_unsupported".to_string(),
        DndBackendKind::None => "no_backend".to_string(),
        _ => "ok".to_string(),
    };
    FocusDndStatus {
        available: backend.is_available(),
        backend: backend.as_str().to_string(),
        enabled_during_focus: enabled,
        system_dnd_active: active,
        managed_by_chronos: managed,
        reason,
    }
}

pub fn sync_focus_dnd(focus_active: bool) {
    let _guard = SYNC_LOCK.lock();
    sync_focus_dnd_with(focus_active, &RealDndDriver);
}

/// Returns whether Chronos should silence its own non-critical notifications during focus.
/// On Windows (where system DND is unavailable), focus always silences Chronos's own
/// notifications; on Linux it also silences them when `dnd_during_focus` is enabled.
pub fn should_silence_own_notifications_with(focus_active: bool, driver: &dyn DndDriver) -> bool {
    if !focus_active {
        return false;
    }
    driver.detect() == DndBackendKind::UnsupportedWindows || is_dnd_during_focus_enabled()
}

pub fn should_silence_own_notifications() -> bool {
    let focus_active = db::try_get_conn()
        .is_some_and(|_| crate::pomodoro::is_focus_active(crate::trusted_time::now_secs()));
    should_silence_own_notifications_with(focus_active, &RealDndDriver)
}

pub fn restore_on_shutdown() {
    if SHUTDOWN_RESTORED.swap(true, Ordering::SeqCst) {
        return;
    }
    let _guard = SYNC_LOCK.lock();
    sync_focus_dnd_with(false, &RealDndDriver);
}

pub fn sync_focus_dnd_with(focus_active: bool, driver: &dyn DndDriver) {
    if db::try_get_conn().is_none() {
        return;
    }
    let option_enabled = is_dnd_during_focus_enabled();
    let managed = is_managed_by_chronos();

    if !option_enabled || !focus_active {
        if managed {
            let stored_backend = db::get_config(DND_BACKEND_USED_KEY)
                .map(|s| DndBackendKind::from_str(&s))
                .filter(|b| b.is_available())
                .unwrap_or_else(|| driver.detect());
            if stored_backend.is_available() {
                let _ = driver.set_dnd_active(stored_backend, false);
            }
            let _ = db::set_config(DND_MANAGED_KEY, "0");
            let _ = db::set_config(DND_BACKEND_USED_KEY, "");
        }
        return;
    }

    // option_enabled && focus_active
    let backend = driver.detect();
    if !backend.is_available() {
        return;
    }
    if managed {
        // Already turned on by Chronos for this focus session.
        return;
    }
    match driver.is_dnd_active(backend) {
        Ok(true) => {
            // User already had DND enabled before focus started: do NOT take ownership
            // and do NOT turn it off when focus exits.
            let _ = db::set_config(DND_MANAGED_KEY, "0");
        }
        Ok(false) => {
            if driver.set_dnd_active(backend, true).is_ok() {
                let _ = db::set_config(DND_MANAGED_KEY, "1");
                let _ = db::set_config(DND_BACKEND_USED_KEY, backend.as_str());
                SHUTDOWN_RESTORED.store(false, Ordering::SeqCst);
            }
        }
        Err(_) => {}
    }
}

pub struct RealDndDriver;

impl DndDriver for RealDndDriver {
    fn detect(&self) -> DndBackendKind {
        #[cfg(target_os = "windows")]
        {
            DndBackendKind::UnsupportedWindows
        }
        #[cfg(target_os = "linux")]
        {
            linux_imp::detect_backend()
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            DndBackendKind::None
        }
    }

    fn is_dnd_active(&self, backend: DndBackendKind) -> Result<bool, String> {
        #[cfg(target_os = "linux")]
        {
            linux_imp::is_dnd_active(backend)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = backend;
            Err("unsupported".to_string())
        }
    }

    fn set_dnd_active(&self, backend: DndBackendKind, on: bool) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        {
            linux_imp::set_dnd_active(backend, on)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (backend, on);
            Err("unsupported".to_string())
        }
    }
}

/// Pure detection helper so backend priority and desktop matching can be tested without OS calls.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn select_linux_backend(
    mako_ok: bool,
    swaync_ok: bool,
    dunst_ok: bool,
    kde_ok: bool,
    gnome_ok: bool,
) -> DndBackendKind {
    if mako_ok {
        DndBackendKind::Mako
    } else if swaync_ok {
        DndBackendKind::Swaync
    } else if dunst_ok {
        DndBackendKind::Dunst
    } else if kde_ok {
        DndBackendKind::Kde
    } else if gnome_ok {
        DndBackendKind::Gnome
    } else {
        DndBackendKind::None
    }
}

#[cfg(target_os = "linux")]
mod linux_imp {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use std::process::Command;
    use std::time::Duration;

    use parking_lot::Mutex;

    use super::{select_linux_backend, DndBackendKind};

    struct KdeInhibitHolder {
        stream: UnixStream,
        cookie: u32,
        next_serial: u32,
    }

    static KDE_HOLDER: Mutex<Option<KdeInhibitHolder>> = Mutex::new(None);

    fn run_cmd(exe: &str, args: &[&str]) -> Result<String, String> {
        let out = Command::new(exe)
            .args(args)
            .output()
            .map_err(|e| format!("{exe}: {e}"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
        } else {
            Err(format!(
                "{exe} exit {:?}: {}",
                out.status.code(),
                String::from_utf8_lossy(&out.stderr).trim()
            ))
        }
    }

    fn cmd_exists(name: &str) -> bool {
        if let Ok(path) = std::env::var("PATH") {
            for dir in path.split(':').filter(|s| !s.is_empty()) {
                if std::path::Path::new(dir).join(name).is_file() {
                    return true;
                }
            }
        }
        false
    }

    fn desktop_env_lower() -> String {
        let cur = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        let sess = std::env::var("DESKTOP_SESSION").unwrap_or_default();
        format!("{cur} {sess}").to_lowercase()
    }

    pub fn detect_backend() -> DndBackendKind {
        let mako_ok = cmd_exists("makoctl") && run_cmd("makoctl", &["mode"]).is_ok();
        let swaync_ok = cmd_exists("swaync-client") && run_cmd("swaync-client", &["-D"]).is_ok();
        let dunst_ok = cmd_exists("dunstctl") && run_cmd("dunstctl", &["is-paused"]).is_ok();

        let env_desk = desktop_env_lower();
        let server_info = dbus_get_server_information().ok();
        let server_lower = server_info
            .as_ref()
            .map(|(n, v)| format!("{n} {v}").to_lowercase())
            .unwrap_or_default();

        let kde_ok = !mako_ok
            && !swaync_ok
            && !dunst_ok
            && (server_lower.contains("plasma")
                || server_lower.contains("kde")
                || env_desk.contains("kde")
                || env_desk.contains("plasma"))
            && dbus_is_inhibited().is_ok();

        let gnome_hint = env_desk.contains("gnome")
            || env_desk.contains("ubuntu")
            || env_desk.contains("pop")
            || env_desk.contains("cinnamon")
            || env_desk.contains("zorin")
            || server_lower.contains("gnome");
        let gnome_ok = gnome_hint
            && cmd_exists("gsettings")
            && run_cmd(
                "gsettings",
                &["get", "org.gnome.desktop.notifications", "show-banners"],
            )
            .is_ok();

        select_linux_backend(mako_ok, swaync_ok, dunst_ok, kde_ok, gnome_ok)
    }

    pub fn is_dnd_active(backend: DndBackendKind) -> Result<bool, String> {
        match backend {
            DndBackendKind::Mako => {
                let out = run_cmd("makoctl", &["mode"])?;
                Ok(out.lines().any(|l| l.trim() == "do-not-disturb"))
            }
            DndBackendKind::Swaync => {
                let out = run_cmd("swaync-client", &["-D"])?;
                Ok(out.trim().eq_ignore_ascii_case("true"))
            }
            DndBackendKind::Dunst => {
                let out = run_cmd("dunstctl", &["is-paused"])?;
                Ok(out.trim().eq_ignore_ascii_case("true"))
            }
            DndBackendKind::Gnome => {
                let out = run_cmd(
                    "gsettings",
                    &["get", "org.gnome.desktop.notifications", "show-banners"],
                )?;
                Ok(out.trim().eq_ignore_ascii_case("false"))
            }
            DndBackendKind::Kde => {
                if KDE_HOLDER.lock().is_some() {
                    return Ok(true);
                }
                dbus_is_inhibited()
            }
            _ => Err("unsupported".to_string()),
        }
    }

    pub fn set_dnd_active(backend: DndBackendKind, on: bool) -> Result<(), String> {
        match backend {
            DndBackendKind::Mako => {
                let flag = if on { "-a" } else { "-r" };
                run_cmd("makoctl", &["mode", flag, "do-not-disturb"]).map(|_| ())
            }
            DndBackendKind::Swaync => {
                let flag = if on { "--dnd-on" } else { "--dnd-off" };
                run_cmd("swaync-client", &[flag]).map(|_| ())
            }
            DndBackendKind::Dunst => {
                run_cmd("dunstctl", &["set-paused", if on { "true" } else { "false" }]).map(|_| ())
            }
            DndBackendKind::Gnome => run_cmd(
                "gsettings",
                &[
                    "set",
                    "org.gnome.desktop.notifications",
                    "show-banners",
                    if on { "false" } else { "true" },
                ],
            )
            .map(|_| ()),
            DndBackendKind::Kde => {
                let mut holder = KDE_HOLDER.lock();
                if on {
                    if holder.is_some() {
                        return Ok(());
                    }
                    let h = dbus_inhibit()?;
                    *holder = Some(h);
                    Ok(())
                } else if let Some(mut h) = holder.take() {
                    let _ = dbus_uninhibit(&mut h);
                    Ok(())
                } else {
                    Ok(())
                }
            }
            _ => Err("unsupported".to_string()),
        }
    }

    // ---------------- Minimal pure-Rust D-Bus Unix socket client for KDE ----------------

    fn dbus_unix_path() -> Result<String, String> {
        if let Ok(addr) = std::env::var("DBUS_SESSION_BUS_ADDRESS") {
            for part in addr.split(';') {
                if let Some(rest) = part.strip_prefix("unix:") {
                    for kv in rest.split(',') {
                        if let Some(p) = kv.strip_prefix("path=") {
                            return Ok(p.to_string());
                        }
                    }
                }
            }
        }
        if let Ok(rt) = std::env::var("XDG_RUNTIME_DIR") {
            let candidate = format!("{rt}/bus");
            if std::path::Path::new(&candidate).exists() {
                return Ok(candidate);
            }
        }
        Err("DBUS_SESSION_BUS_ADDRESS not available".to_string())
    }

    fn connect_dbus() -> Result<(UnixStream, u32), String> {
        let path = dbus_unix_path()?;
        let mut stream = UnixStream::connect(&path).map_err(|e| e.to_string())?;
        let _ = stream.set_read_timeout(Some(Duration::from_millis(800)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(800)));

        let uid_str = unsafe { libc::getuid() }.to_string();
        let uid_hex: String = uid_str.bytes().map(|b| format!("{b:02x}")).collect();
        let auth = format!("\0AUTH EXTERNAL {uid_hex}\r\n");
        stream.write_all(auth.as_bytes()).map_err(|e| e.to_string())?;

        let line = read_crlf_line(&mut stream)?;
        if !line.starts_with("OK ") {
            return Err(format!("dbus auth failed: {line}"));
        }
        stream.write_all(b"BEGIN\r\n").map_err(|e| e.to_string())?;

        let mut serial = 1u32;
        let _hello = dbus_call(
            &mut stream,
            &mut serial,
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "Hello",
            None,
            &[],
        )?;
        Ok((stream, serial))
    }

    fn read_crlf_line(stream: &mut UnixStream) -> Result<String, String> {
        let mut buf = Vec::with_capacity(64);
        let mut b = [0u8; 1];
        loop {
            stream.read_exact(&mut b).map_err(|e| e.to_string())?;
            buf.push(b[0]);
            if buf.ends_with(b"\r\n") || buf.len() > 512 {
                break;
            }
        }
        Ok(String::from_utf8_lossy(&buf).trim().to_string())
    }

    fn pad_to(buf: &mut Vec<u8>, align: usize) {
        while buf.len() % align != 0 {
            buf.push(0);
        }
    }

    fn push_str(buf: &mut Vec<u8>, s: &str) {
        pad_to(buf, 4);
        buf.extend_from_slice(&(s.len() as u32).to_le_bytes());
        buf.extend_from_slice(s.as_bytes());
        buf.push(0);
    }

    fn push_header_field_str(fields: &mut Vec<u8>, code: u8, sig: u8, val: &str) {
        pad_to(fields, 8);
        fields.push(code);
        fields.push(1);
        fields.push(sig);
        fields.push(0);
        if sig == b'g' {
            fields.push(val.len() as u8);
            fields.extend_from_slice(val.as_bytes());
            fields.push(0);
        } else {
            push_str(fields, val);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn dbus_call(
        stream: &mut UnixStream,
        serial: &mut u32,
        dest: &str,
        path: &str,
        iface: &str,
        member: &str,
        sig: Option<&str>,
        body: &[u8],
    ) -> Result<(u8, Vec<u8>), String> {
        let my_serial = *serial;
        *serial = serial.wrapping_add(1).max(1);

        let mut fields = Vec::with_capacity(128);
        push_header_field_str(&mut fields, 1, b'o', path);
        push_header_field_str(&mut fields, 2, b's', iface);
        push_header_field_str(&mut fields, 3, b's', member);
        push_header_field_str(&mut fields, 6, b's', dest);
        if let Some(s) = sig {
            push_header_field_str(&mut fields, 8, b'g', s);
        }

        let mut msg = Vec::with_capacity(16 + fields.len() + 8 + body.len());
        msg.push(b'l'); // little-endian
        msg.push(1); // METHOD_CALL
        msg.push(0); // flags
        msg.push(1); // protocol version
        msg.extend_from_slice(&(body.len() as u32).to_le_bytes());
        msg.extend_from_slice(&my_serial.to_le_bytes());
        msg.extend_from_slice(&(fields.len() as u32).to_le_bytes());
        msg.extend_from_slice(&fields);
        pad_to(&mut msg, 8);
        msg.extend_from_slice(body);

        stream.write_all(&msg).map_err(|e| e.to_string())?;

        for _ in 0..32 {
            let mut hdr = [0u8; 16];
            stream.read_exact(&mut hdr).map_err(|e| e.to_string())?;
            let big = hdr[0] == b'B';
            let mtype = hdr[1];
            let read_u32 = |slice: &[u8]| -> u32 {
                let arr: [u8; 4] = slice.try_into().unwrap_or([0; 4]);
                if big {
                    u32::from_be_bytes(arr)
                } else {
                    u32::from_le_bytes(arr)
                }
            };
            let body_len = read_u32(&hdr[4..8]) as usize;
            let fields_len = read_u32(&hdr[12..16]) as usize;
            let padded_fields = (fields_len + 7) & !7;
            let mut fbuf = vec![0u8; padded_fields];
            stream.read_exact(&mut fbuf).map_err(|e| e.to_string())?;
            let mut bbuf = vec![0u8; body_len];
            stream.read_exact(&mut bbuf).map_err(|e| e.to_string())?;
            if mtype == 2 || mtype == 3 {
                return Ok((if big { 1 } else { 0 }, bbuf));
            }
        }
        Err("dbus reply timeout".to_string())
    }

    fn read_dbus_str(buf: &[u8], pos: &mut usize, big: bool) -> Option<String> {
        *pos = (*pos + 3) & !3;
        if *pos + 4 > buf.len() {
            return None;
        }
        let arr: [u8; 4] = buf[*pos..*pos + 4].try_into().ok()?;
        let len = if big {
            u32::from_be_bytes(arr)
        } else {
            u32::from_le_bytes(arr)
        } as usize;
        *pos += 4;
        if *pos + len + 1 > buf.len() {
            return None;
        }
        let s = String::from_utf8_lossy(&buf[*pos..*pos + len]).into_owned();
        *pos += len + 1;
        Some(s)
    }

    fn dbus_get_server_information() -> Result<(String, String), String> {
        let (mut stream, mut serial) = connect_dbus()?;
        let (big_flag, body) = dbus_call(
            &mut stream,
            &mut serial,
            "org.freedesktop.Notifications",
            "/org/freedesktop/Notifications",
            "org.freedesktop.Notifications",
            "GetServerInformation",
            None,
            &[],
        )?;
        let big = big_flag != 0;
        let mut pos = 0;
        let name = read_dbus_str(&body, &mut pos, big).unwrap_or_default();
        let vendor = read_dbus_str(&body, &mut pos, big).unwrap_or_default();
        Ok((name, vendor))
    }

    fn dbus_is_inhibited() -> Result<bool, String> {
        let (mut stream, mut serial) = connect_dbus()?;
        let mut req = Vec::new();
        push_str(&mut req, "org.freedesktop.Notifications");
        push_str(&mut req, "Inhibited");
        let (big_flag, body) = dbus_call(
            &mut stream,
            &mut serial,
            "org.freedesktop.Notifications",
            "/org/freedesktop/Notifications",
            "org.freedesktop.DBus.Properties",
            "Get",
            Some("ss"),
            &req,
        )?;
        let big = big_flag != 0;
        if body.len() < 4 {
            return Err("short dbus variant".to_string());
        }
        let sig_len = body[0] as usize;
        let mut pos = 1 + sig_len + 1;
        pos = (pos + 3) & !3;
        if pos + 4 > body.len() {
            return Err("missing boolean in dbus variant".to_string());
        }
        let arr: [u8; 4] = body[pos..pos + 4].try_into().unwrap_or([0; 4]);
        let val = if big {
            u32::from_be_bytes(arr)
        } else {
            u32::from_le_bytes(arr)
        };
        Ok(val != 0)
    }

    fn dbus_inhibit() -> Result<KdeInhibitHolder, String> {
        let (mut stream, mut serial) = connect_dbus()?;
        let mut req = Vec::new();
        push_str(&mut req, "chronos");
        push_str(&mut req, "Chronos Focus");
        pad_to(&mut req, 4);
        req.extend_from_slice(&0u32.to_le_bytes()); // empty a{sv}
        let (big_flag, body) = dbus_call(
            &mut stream,
            &mut serial,
            "org.freedesktop.Notifications",
            "/org/freedesktop/Notifications",
            "org.freedesktop.Notifications",
            "Inhibit",
            Some("ssa{sv}"),
            &req,
        )?;
        if body.len() < 4 {
            return Err("Inhibit did not return cookie".to_string());
        }
        let arr: [u8; 4] = body[0..4].try_into().unwrap_or([0; 4]);
        let cookie = if big_flag != 0 {
            u32::from_be_bytes(arr)
        } else {
            u32::from_le_bytes(arr)
        };
        Ok(KdeInhibitHolder {
            stream,
            cookie,
            next_serial: serial,
        })
    }

    fn dbus_uninhibit(holder: &mut KdeInhibitHolder) -> Result<(), String> {
        let body = holder.cookie.to_le_bytes();
        let _ = dbus_call(
            &mut holder.stream,
            &mut holder.next_serial,
            "org.freedesktop.Notifications",
            "/org/freedesktop/Notifications",
            "org.freedesktop.Notifications",
            "UnInhibit",
            Some("u"),
            &body,
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::time::{SystemTime, UNIX_EPOCH};

    struct FakeDndDriver {
        backend: DndBackendKind,
        system_on: Cell<bool>,
        calls: RefCell<Vec<bool>>,
    }

    impl FakeDndDriver {
        fn new(backend: DndBackendKind, initial_on: bool) -> Self {
            Self {
                backend,
                system_on: Cell::new(initial_on),
                calls: RefCell::new(Vec::new()),
            }
        }
    }

    impl DndDriver for FakeDndDriver {
        fn detect(&self) -> DndBackendKind {
            self.backend
        }

        fn is_dnd_active(&self, _backend: DndBackendKind) -> Result<bool, String> {
            Ok(self.system_on.get())
        }

        fn set_dnd_active(&self, _backend: DndBackendKind, on: bool) -> Result<(), String> {
            self.system_on.set(on);
            self.calls.borrow_mut().push(on);
            Ok(())
        }
    }

    fn init_temp_db(tag: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let db_file = std::env::temp_dir().join(format!("chronos_dnd_{tag}_{nanos}.db"));
        let _ = std::fs::remove_file(&db_file);
        db::init_db(db_file.to_str().unwrap()).unwrap();
        db_file
    }

    #[test]
    fn restores_dnd_on_exit_only_when_chronos_enabled_it() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("restore");
        db::set_config(DND_DURING_FOCUS_KEY, "1").unwrap();

        // Case 1: System DND was OFF -> Chronos turns it ON during focus and OFF on exit.
        let drv_off = FakeDndDriver::new(DndBackendKind::Mako, false);
        sync_focus_dnd_with(true, &drv_off);
        assert!(drv_off.system_on.get());
        assert!(is_managed_by_chronos());
        assert_eq!(*drv_off.calls.borrow(), vec![true]);

        sync_focus_dnd_with(false, &drv_off);
        assert!(!drv_off.system_on.get());
        assert!(!is_managed_by_chronos());
        assert_eq!(*drv_off.calls.borrow(), vec![true, false]);

        // Case 2: System DND was ALREADY ON -> Chronos leaves it untouched on enter AND exit.
        let drv_on = FakeDndDriver::new(DndBackendKind::Swaync, true);
        sync_focus_dnd_with(true, &drv_on);
        assert!(drv_on.system_on.get());
        assert!(!is_managed_by_chronos());
        assert!(drv_on.calls.borrow().is_empty());

        sync_focus_dnd_with(false, &drv_on);
        assert!(drv_on.system_on.get());
        assert!(drv_on.calls.borrow().is_empty());

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn windows_and_none_backends_report_unavailable_cleanly() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = init_temp_db("unavail");

        let win_status = get_status_with(&FakeDndDriver::new(DndBackendKind::UnsupportedWindows, false));
        assert!(!win_status.available);
        assert_eq!(win_status.backend, "windows_unsupported");
        assert_eq!(win_status.reason, "windows_unsupported");

        let none_status = get_status_with(&FakeDndDriver::new(DndBackendKind::None, false));
        assert!(!none_status.available);
        assert_eq!(none_status.backend, "none");
        assert_eq!(none_status.reason, "no_backend");

        assert_eq!(select_linux_backend(true, true, true, true, true), DndBackendKind::Mako);
        assert_eq!(select_linux_backend(false, true, true, true, true), DndBackendKind::Swaync);
        assert_eq!(select_linux_backend(false, false, true, true, true), DndBackendKind::Dunst);
        assert_eq!(select_linux_backend(false, false, false, true, true), DndBackendKind::Kde);
        assert_eq!(select_linux_backend(false, false, false, false, true), DndBackendKind::Gnome);
        assert_eq!(select_linux_backend(false, false, false, false, false), DndBackendKind::None);

        let win_drv = FakeDndDriver::new(DndBackendKind::UnsupportedWindows, false);
        assert!(!should_silence_own_notifications_with(false, &win_drv));
        assert!(should_silence_own_notifications_with(true, &win_drv));

        let linux_drv = FakeDndDriver::new(DndBackendKind::Mako, false);
        assert!(!should_silence_own_notifications_with(true, &linux_drv));
        db::set_config(DND_DURING_FOCUS_KEY, "1").unwrap();
        assert!(should_silence_own_notifications_with(true, &linux_drv));

        let _ = std::fs::remove_file(db_file);
    }
}
