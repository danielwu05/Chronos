//! Root-side anti-cheat vault (installed by the guard as /usr/local/lib/chronos/chronos_vault).
//!   chronos_vault sync --user U --db PATH      mirror/restore (guard loop, every 5 s)
//!   chronos_vault unlock --user U --db PATH    challenge text on stdin
//!   chronos_vault serve --user U --db PATH     privileged cloud IPC socket server
//!   chronos_vault status --user U
//!   chronos_vault uninstall --user U
//!   chronos_vault _user-write [--home H] --path P --mode M   (unprivileged child helper)

#[cfg(target_os = "linux")]
use rust_lib_chronos_app::sync::cloud::guard_ipc::{serve_linux_guard_socket, LinuxVaultCloudStore};
#[cfg(target_os = "linux")]
use rust_lib_chronos_app::vault;
#[cfg(target_os = "linux")]
use std::ffi::OsString;
#[cfg(target_os = "linux")]
use std::io::Read;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
#[cfg(target_os = "linux")]
use std::sync::atomic::AtomicBool;
#[cfg(target_os = "linux")]
use std::sync::Arc;

#[cfg(target_os = "linux")]
fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

#[cfg(target_os = "linux")]
fn parse_user_write_args(args: &[OsString]) -> Result<(Option<PathBuf>, PathBuf, u32), String> {
    let mut home: Option<PathBuf> = None;
    let mut path: Option<PathBuf> = None;
    let mut mode: Option<u32> = None;
    let mut positional: Vec<OsString> = Vec::new();
    let mut i = 0usize;
    while i < args.len() {
        let a = &args[i];
        if a == "--home" {
            let v = args.get(i + 1).ok_or_else(|| "faltando valor para --home".to_string())?;
            home = Some(PathBuf::from(v));
            i += 2;
        } else if a == "--path" {
            let v = args.get(i + 1).ok_or_else(|| "faltando valor para --path".to_string())?;
            path = Some(PathBuf::from(v));
            i += 2;
        } else if a == "--mode" {
            let v = args
                .get(i + 1)
                .and_then(|s| s.to_str())
                .ok_or_else(|| "valor inválido para --mode".to_string())?;
            mode = Some(
                u32::from_str_radix(v.trim_start_matches("0o"), 8)
                    .map_err(|_| format!("modo octal inválido: {v}"))?,
            );
            i += 2;
        } else {
            positional.push(a.clone());
            i += 1;
        }
    }
    if path.is_none() && !positional.is_empty() {
        path = Some(PathBuf::from(&positional[0]));
    }
    if mode.is_none() && positional.len() >= 2 {
        let v = positional[1]
            .to_str()
            .ok_or_else(|| "modo inválido".to_string())?;
        mode = Some(
            u32::from_str_radix(v.trim_start_matches("0o"), 8)
                .map_err(|_| format!("modo octal inválido: {v}"))?,
        );
    }
    let path = path.ok_or_else(|| "uso: chronos_vault _user-write [--home H] --path P --mode M".to_string())?;
    let mode = mode.unwrap_or(0o600);
    Ok((home, path, mode))
}

#[cfg(target_os = "linux")]
fn run_user_write(args: &[OsString]) -> i32 {
    let (home, path, mode) = match parse_user_write_args(args) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("chronos_vault _user-write: {e}");
            return 2;
        }
    };
    let mut bytes = Vec::new();
    if let Err(e) = std::io::stdin().read_to_end(&mut bytes) {
        eprintln!("chronos_vault _user-write: erro ao ler stdin: {e}");
        return 1;
    }
    match vault::user_write_no_follow(home.as_deref(), &path, mode, &bytes) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("chronos_vault _user-write: {e}");
            1
        }
    }
}

#[cfg(target_os = "linux")]
fn should_force_release_vault(debug_assertions: bool, is_test: bool, locked_env: bool) -> bool {
    (!debug_assertions && !is_test) || locked_env
}

#[cfg(target_os = "linux")]
fn main() {
    if should_force_release_vault(
        cfg!(debug_assertions),
        cfg!(test),
        rust_lib_chronos_app::profile::is_locked_release(),
    ) {
        rust_lib_chronos_app::profile::lock_release();
    }
    let args_os: Vec<OsString> = std::env::args_os().collect();
    if args_os.get(1).is_some_and(|a| a == "_user-write") {
        std::process::exit(run_user_write(&args_os[2..]));
    }
    let args: Vec<String> = args_os
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let cmd = args.get(1).map(String::as_str).unwrap_or("");
    let Some(user) = arg(&args, "--user").filter(|u| !u.is_empty() && !u.contains('/')) else {
        eprintln!("chronos_vault: --user obrigatório");
        std::process::exit(2);
    };
    let db = arg(&args, "--db").map(PathBuf::from);
    let code = match cmd {
        "sync" => match db {
            Some(db) => match vault::sync(&user, &db) {
                Ok(r) => {
                    for (k, d) in &r.events {
                        println!("{k}: {d}");
                    }
                    0
                }
                Err(e) => {
                    eprintln!("chronos_vault: {e}");
                    1
                }
            },
            None => 2,
        },
        "unlock" => {
            let mut text = String::new();
            let _ = std::io::stdin().read_to_string(&mut text);
            match db {
                Some(db) => match vault::unlock(&user, &db, &text) {
                    Ok(()) => 0,
                    Err(e) => {
                        eprintln!("{e}");
                        1
                    }
                },
                None => 2,
            }
        }
        // PGJ-2: filho no controle parental desliga o Anti-Burla com a senha do responsável (stdin).
        "unlock-guardian" => {
            let mut text = String::new();
            let _ = std::io::stdin().read_to_string(&mut text);
            match db {
                Some(db) => match vault::unlock_guardian(&user, &db, text.trim_end_matches(['\n', '\r'])) {
                    Ok(()) => 0,
                    Err(e) => {
                        eprintln!("{e}");
                        1
                    }
                },
                None => 2,
            }
        }
        "status" => match vault::status_checked(&user) {
            Ok(Some((active, parental))) => {
                println!("anti_cheat_active={}", active as u8);
                println!("parental={}", parental as u8);
                0
            }
            Ok(None) => {
                eprintln!("chronos_vault: cofre ausente para {user}");
                1
            }
            Err(e) => {
                eprintln!("chronos_vault: {e}");
                1
            }
        },
        "serve" => match db {
            Some(db) => {
                let sock = arg(&args, "--socket")
                    .map(PathBuf::from)
                    .unwrap_or_else(vault::guard_socket_path);
                let store = Arc::new(LinuxVaultCloudStore::new(user.clone(), db));
                let stop = Arc::new(AtomicBool::new(false));
                match serve_linux_guard_socket(&sock, &user, store, stop) {
                    Ok(()) => 0,
                    Err(e) => {
                        eprintln!("chronos_vault serve: {e}");
                        1
                    }
                }
            }
            None => 2,
        },
        "uninstall" => match vault::uninstall(&user) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
        _ => {
            eprintln!("uso: chronos_vault {{sync|unlock|serve|status|uninstall}} --user U [--db PATH] [--socket PATH]");
            2
        }
    };
    std::process::exit(code);
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("unsupported platform");
    std::process::exit(1);
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn parses_user_write_flags_and_positional() {
        let args: Vec<OsString> = vec![
            "--home".into(),
            "/home/u".into(),
            "--path".into(),
            "/home/u/.config/a".into(),
            "--mode".into(),
            "644".into(),
        ];
        let (home, path, mode) = parse_user_write_args(&args).unwrap();
        assert_eq!(home, Some(PathBuf::from("/home/u")));
        assert_eq!(path, PathBuf::from("/home/u/.config/a"));
        assert_eq!(mode, 0o644);

        let pos: Vec<OsString> = vec!["/tmp/x".into(), "600".into()];
        let (home2, path2, mode2) = parse_user_write_args(&pos).unwrap();
        assert_eq!(home2, None);
        assert_eq!(path2, PathBuf::from("/tmp/x"));
        assert_eq!(mode2, 0o600);
    }

    #[test]
    fn release_vault_always_forces_release_profile() {
        // Release binary (debug_assertions=false, is_test=false) always locks release,
        // even if copied outside /usr/local/lib/chronos and run as non-root.
        assert!(should_force_release_vault(false, false, false));
        // Debug binary locks release when in a locked context (root or /usr/local/lib/chronos).
        assert!(should_force_release_vault(true, false, true));
        // Debug binary non-root outside /usr/local/lib/chronos accepts dev profile/env.
        assert!(!should_force_release_vault(true, false, false));
        // Unit test context doesn't force lock unless locked_env is true.
        assert!(!should_force_release_vault(false, true, false));
    }
}
