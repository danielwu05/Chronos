//! Windows firewall helper for local-network device sync (S2).
//!
//! Pure `netsh` argument builders are compiled and unit-tested on all platforms;
//! actual `netsh advfirewall` / UAC elevation calls run only on Windows.

use crate::db;

pub const SYNC_FIREWALL_RULE_RELEASE: &str = "Chronos Sync";
pub const SYNC_FIREWALL_RULE_DEV: &str = "Chronos Sync (Dev)";
const FIREWALL_PROMPTED_KEY: &str = "windows_sync_firewall_prompted";

pub fn firewall_rule_name(is_dev: bool) -> &'static str {
    if is_dev {
        SYNC_FIREWALL_RULE_DEV
    } else {
        SYNC_FIREWALL_RULE_RELEASE
    }
}

pub fn build_netsh_show_firewall_args(rule_name: &str) -> Vec<String> {
    vec![
        "advfirewall".to_string(),
        "firewall".to_string(),
        "show".to_string(),
        "rule".to_string(),
        format!("name={rule_name}"),
    ]
}

pub fn build_netsh_add_firewall_args(rule_name: &str, port: u16) -> Vec<String> {
    vec![
        "advfirewall".to_string(),
        "firewall".to_string(),
        "add".to_string(),
        "rule".to_string(),
        format!("name={rule_name}"),
        "dir=in".to_string(),
        "action=allow".to_string(),
        "protocol=TCP".to_string(),
        format!("localport={port}"),
        "profile=any".to_string(),
    ]
}

pub fn build_netsh_delete_firewall_args(rule_name: &str) -> Vec<String> {
    vec![
        "advfirewall".to_string(),
        "firewall".to_string(),
        "delete".to_string(),
        "rule".to_string(),
        format!("name={rule_name}"),
    ]
}

#[cfg(target_os = "windows")]
pub fn is_sync_firewall_rule_present(is_dev: bool) -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let args = build_netsh_show_firewall_args(firewall_rule_name(is_dev));
    std::process::Command::new("netsh")
        .args(&args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .is_ok_and(|o| o.status.success())
}

#[cfg(not(target_os = "windows"))]
pub fn is_sync_firewall_rule_present(_is_dev: bool) -> bool {
    true
}

/// Ensures an inbound Windows Defender Firewall rule exists for `port`.
///
/// - If already present, returns `Ok(false)`.
/// - Tries `netsh advfirewall firewall add rule ...` directly (works when elevated or
///   called from `chronos-guard` / installer).
/// - In dev profile, if not elevated and not yet prompted (`windows_sync_firewall_prompted`),
///   triggers a one-time UAC elevation prompt (`runas`) on `netsh.exe` and records the
///   prompt flag so startup isn't interrupted repeatedly.
#[cfg(target_os = "windows")]
pub fn ensure_sync_firewall_rule_first_use(port: u16, is_dev: bool) -> Result<bool, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    if is_sync_firewall_rule_present(is_dev) {
        return Ok(false);
    }

    let rule_name = firewall_rule_name(is_dev);
    let add_args = build_netsh_add_firewall_args(rule_name, port);
    let direct = std::process::Command::new("netsh")
        .args(&add_args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("falha ao executar netsh: {e}"))?;
    if direct.status.success() {
        return Ok(true);
    }

    if is_dev {
        let already_prompted = db::try_get_conn()
            .and_then(|_| db::get_config(FIREWALL_PROMPTED_KEY))
            .is_some_and(|v| v == "true");
        if already_prompted {
            return Ok(false);
        }
        if db::try_get_conn().is_some() {
            let _ = db::set_config(FIREWALL_PROMPTED_KEY, "true");
        }
        let joined_args = add_args
            .iter()
            .map(|a| {
                if a.contains(' ') {
                    format!("\"{a}\"")
                } else {
                    a.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        run_elevated_netsh(&joined_args)?;
        return Ok(true);
    }

    let stderr = String::from_utf8_lossy(&direct.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&direct.stdout).trim().to_string();
    Err(format!(
        "não foi possível criar regra de firewall '{rule_name}': {stdout} {stderr}"
    ))
}

#[cfg(target_os = "windows")]
fn run_elevated_netsh(params: &str) -> Result<(), String> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

    let verb: Vec<u16> = "runas\0".encode_utf16().collect();
    let file: Vec<u16> = "netsh.exe\0".encode_utf16().collect();
    let args: Vec<u16> = params.encode_utf16().chain(std::iter::once(0)).collect();
    let res = unsafe {
        ShellExecuteW(
            HWND(0),
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR(args.as_ptr()),
            PCWSTR::null(),
            SW_HIDE,
        )
    };
    if (res.0 as isize) <= 32 {
        return Err(format!(
            "elevação UAC para liberar porta do sync recusada ou falhou (código {})",
            res.0 as isize
        ));
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
pub fn ensure_sync_firewall_rule_first_use(_port: u16, _is_dev: bool) -> Result<bool, String> {
    let _ = FIREWALL_PROMPTED_KEY;
    let _ = db::try_get_conn();
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn firewall_rule_names_and_netsh_args_are_well_formed() {
        assert_eq!(firewall_rule_name(false), "Chronos Sync");
        assert_eq!(firewall_rule_name(true), "Chronos Sync (Dev)");

        let add_dev = build_netsh_add_firewall_args(firewall_rule_name(true), 5548);
        assert_eq!(
            add_dev,
            vec![
                "advfirewall",
                "firewall",
                "add",
                "rule",
                "name=Chronos Sync (Dev)",
                "dir=in",
                "action=allow",
                "protocol=TCP",
                "localport=5548",
                "profile=any",
            ]
        );

        let show = build_netsh_show_firewall_args(firewall_rule_name(false));
        assert_eq!(
            show,
            vec!["advfirewall", "firewall", "show", "rule", "name=Chronos Sync"]
        );

        let del = build_netsh_delete_firewall_args(firewall_rule_name(false));
        assert_eq!(
            del,
            vec!["advfirewall", "firewall", "delete", "rule", "name=Chronos Sync"]
        );
    }
}
