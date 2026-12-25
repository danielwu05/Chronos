//! Linux Admin Contract artifact generator and state/release validator.
//!
//! Never mutates real `/etc` or invokes `pkexec`/`sudo` directly: `apply` generates
//! the `/etc/sudoers.d/zz-chronos-contract` content, polkit rule, saved group state, and
//! the `chronos-guard` commands that the privileged guard executes when the user
//! explicitly confirms in the UI. In SELF_CONTROL mode the contract is system-wide:
//! every other human account loses its admin groups and root's password login is locked.

use std::path::{Path, PathBuf};

use crate::platform::{
    AdminContract, ContractArtifacts, ContractAuthorization, ContractMode, ContractReleasePlan,
    ContractStatus, GuardCommand,
};
use crate::trusted_time;

pub const GUARD_BIN_PATH: &str = "/usr/local/lib/chronos/chronos-guard";
/// Same list as `ADMIN_GROUPS` in `system/guard/chronos-guard`: groups that grant root
/// directly (wheel/sudo/admin) or trivially (docker/lxd/incus/libvirt/disk).
pub const ADMIN_GROUPS: &[&str] = &["wheel", "sudo", "admin", "docker", "lxd", "incus", "libvirt", "disk"];
/// sudo reads `/etc/sudoers.d` in lexical order and the LAST matching rule wins, so the
/// contract must sort after any file granting sudo to wheel.
pub const SUDOERS_REL_PATH: &str = "etc/sudoers.d/zz-chronos-contract";
/// Pre-`zz-` name, migrated (removed) by the guard.
pub const LEGACY_SUDOERS_REL_PATH: &str = "etc/sudoers.d/chronos-contract";
const CONTRACT_SYSTEM_DIR: &str = "var/lib/chronos/contract/system";

/// Fixed-argument, absolute-path maintenance commands allowed under the contract.
/// Every entry must avoid shells, editors, pagers, `su`, `-i`, wildcards, and Chronos files.
pub const MAINTENANCE_ALLOWLIST: &[&str] = &[
    "/usr/bin/pacman -Syu",
    "/usr/bin/apt-get update",
    "/usr/bin/apt-get upgrade",
    "/usr/bin/dnf upgrade",
    "/usr/bin/zypper refresh",
    "/usr/bin/zypper update",
    "/usr/bin/fwupdmgr refresh",
    "/usr/bin/fwupdmgr update",
    "/usr/bin/mount -a",
    "/usr/bin/fstrim -av",
    "/usr/bin/systemctl restart NetworkManager",
    "/usr/bin/systemctl restart systemd-resolved",
    "/usr/bin/systemctl restart systemd-timesyncd",
    "/usr/bin/systemctl restart bluetooth",
    "/usr/bin/systemctl restart cups",
    "/usr/bin/systemctl restart avahi-daemon",
    "/usr/bin/systemctl restart wpa_supplicant",
    "/usr/bin/resolvectl flush-caches",
    "/usr/bin/nmcli networking on",
    "/usr/bin/nmcli networking off",
    "/usr/bin/nmcli radio wifi on",
    "/usr/bin/nmcli radio wifi off",
    "/usr/bin/nmcli device wifi rescan",
    "/usr/bin/rfkill unblock all",
];

pub struct LinuxAdminContract {
    root_override: Option<PathBuf>,
    user_override: Option<String>,
    wall_override: Option<i64>,
    trusted_override: Option<i64>,
}

pub static LINUX_ADMIN_CONTRACT: LinuxAdminContract = LinuxAdminContract::system();

impl LinuxAdminContract {
    pub const fn system() -> Self {
        Self {
            root_override: None,
            user_override: None,
            wall_override: None,
            trusted_override: None,
        }
    }

    pub fn for_root(root: PathBuf, user: impl Into<String>) -> Self {
        Self {
            root_override: Some(root),
            user_override: Some(user.into()),
            wall_override: None,
            trusted_override: None,
        }
    }

    pub fn with_wall_now(mut self, wall_utc: i64) -> Self {
        self.wall_override = Some(wall_utc);
        self
    }

    pub fn with_trusted_now(mut self, now_utc: i64) -> Self {
        self.trusted_override = Some(now_utc);
        self
    }

    fn effective_root(&self) -> PathBuf {
        if let Some(ref r) = self.root_override {
            return r.clone();
        }
        if let Some(env_root) = std::env::var_os("CHRONOS_GUARD_ROOT") {
            if !env_root.is_empty() {
                return PathBuf::from(env_root);
            }
        }
        PathBuf::from("/")
    }

    fn effective_user(&self) -> String {
        if let Some(ref u) = self.user_override {
            return u.clone();
        }
        crate::vault::current_user()
    }

    fn trusted_now(&self, root: &Path, user: &str) -> i64 {
        if let Some(t) = self.trusted_override {
            return t;
        }
        let wall = self.wall_override.unwrap_or_else(trusted_time::system_now_secs);
        let vault_state_file = root_join(root, &format!("var/lib/chronos/vault/{user}/state.json"));
        let offset = std::fs::read_to_string(&vault_state_file)
            .ok()
            .and_then(|s| serde_json::from_str::<crate::vault::VaultState>(&s).ok())
            .map(|v| v.clock.offset)
            .unwrap_or_else(|| {
                if self.root_override.is_none() && std::env::var_os("CHRONOS_GUARD_ROOT").is_none() {
                    trusted_time::offset_secs()
                } else {
                    0
                }
            });
        wall + offset
    }
}

fn root_join(root: &Path, rel: &str) -> PathBuf {
    let rel = rel.trim_start_matches('/');
    if root == Path::new("/") {
        PathBuf::from("/").join(rel)
    } else {
        root.join(rel)
    }
}

fn validate_username(user: &str) -> Result<(), String> {
    if user.is_empty() || user == "root" {
        return Err("usuário inválido para contrato de administrador".into());
    }
    let mut chars = user.chars();
    let first_ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c == '_');
    let rest_ok = chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
    if !first_ok || !rest_ok {
        return Err(format!("nome de usuário inválido: {user}"));
    }
    Ok(())
}

fn read_group_members(root: &Path) -> Vec<(String, Vec<String>)> {
    let path = root_join(root, "etc/group");
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split(':');
            let name = parts.next()?.trim();
            let _pw = parts.next()?;
            let _gid = parts.next()?;
            let members = parts
                .next()
                .unwrap_or("")
                .split(',')
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .map(str::to_string)
                .collect();
            Some((name.to_string(), members))
        })
        .collect()
}

fn user_admin_groups(root: &Path, user: &str) -> Vec<String> {
    let groups = read_group_members(root);
    ADMIN_GROUPS
        .iter()
        .filter(|&&g| {
            groups
                .iter()
                .any(|(name, members)| name == g && members.iter().any(|m| m == user))
        })
        .map(|&g| g.to_string())
        .collect()
}

fn has_other_admin(root: &Path, skip_user: &str) -> bool {
    let groups = read_group_members(root);
    ADMIN_GROUPS.iter().any(|&g| {
        groups.iter().any(|(name, members)| {
            name == g && members.iter().any(|m| m != skip_user)
        })
    })
}

/// Local human accounts (UID >= 1000 except nobody, with a login shell), like the guard.
fn human_accounts(root: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(root_join(root, "etc/passwd")) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split(':').collect();
            if f.len() < 7 || f[0] == "root" {
                return None;
            }
            let uid: u32 = f[2].parse().ok()?;
            let shell = f[6].rsplit('/').next().unwrap_or("");
            let login_shell = !f[6].is_empty()
                && !matches!(shell, "nologin" | "false" | "sync" | "halt" | "shutdown");
            (uid >= 1000 && uid != 65534 && login_shell && validate_username(f[0]).is_ok())
                .then(|| f[0].to_string())
        })
        .collect()
}

/// Accounts already saved by an active system-wide contract (`system/<account>.groups`).
fn read_system_saved(root: &Path) -> Vec<(String, Vec<String>)> {
    let Ok(entries) = std::fs::read_dir(root_join(root, CONTRACT_SYSTEM_DIR)) else {
        return Vec::new();
    };
    let mut out: Vec<(String, Vec<String>)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let acc = name.strip_suffix(".groups")?.to_string();
            validate_username(&acc).ok()?;
            let text = std::fs::read_to_string(e.path()).ok()?;
            Some((acc, text.split_whitespace().map(str::to_string).collect()))
        })
        .collect();
    out.sort();
    out
}

fn contract_state_path(root: &Path, user: &str) -> PathBuf {
    root_join(root, &format!("var/lib/chronos/contract/{user}.state"))
}

/// Whether a SELF_CONTROL contract other than `skip_user`'s is active.
fn other_self_control_active(root: &Path, skip_user: &str) -> bool {
    let Ok(entries) = std::fs::read_dir(root_join(root, "var/lib/chronos/contract")) else {
        return false;
    };
    entries.flatten().any(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        match name.strip_suffix(".state") {
            Some(u) if u != skip_user => read_contract_state(root, u)
                .is_some_and(|s| s.mode == ContractMode::SelfControl),
            _ => false,
        }
    })
}

/// SELF_CONTROL: groups each other human account loses (already-saved state wins, so a
/// re-apply never overwrites the original groups).
fn system_wide_groups(root: &Path, user: &str) -> Vec<(String, Vec<String>)> {
    let saved = read_system_saved(root);
    human_accounts(root)
        .into_iter()
        .filter(|acc| acc != user && !contract_state_path(root, acc).is_file())
        .map(|acc| {
            let groups = saved
                .iter()
                .find(|(a, _)| *a == acc)
                .map(|(_, g)| g.clone())
                .unwrap_or_else(|| user_admin_groups(root, &acc));
            (acc, groups)
        })
        .collect()
}

pub fn render_sudoers(user: &str) -> String {
    format!(
        "# Chronos Admin Contract — allowlist de manutenção (gerado automaticamente)\n\
         Defaults:{user} !setenv, env_reset\n\
         {user} ALL=(ALL:ALL) !ALL\n\
         {user} ALL=(root) {}\n",
        MAINTENANCE_ALLOWLIST.join(", ")
    )
}

pub fn render_polkit_rules(user: &str, mode: ContractMode) -> String {
    render_polkit_rules_for_accounts(user, mode, &[])
}

fn render_polkit_rules_for_accounts(
    user: &str,
    mode: ContractMode,
    extra_accounts: &[String],
) -> String {
    let mut all_accounts: Vec<&str> = std::iter::once(user)
        .chain(extra_accounts.iter().map(String::as_str))
        .collect();
    all_accounts.sort_unstable();
    all_accounts.dedup();
    let all_list = all_accounts
        .into_iter()
        .map(|u| format!("\"{u}\""))
        .collect::<Vec<_>>()
        .join(",");
    let sc_list = match mode {
        ContractMode::SelfControl => format!("\"{user}\""),
        ContractMode::Parental => String::new(),
    };
    format!(
        "// Chronos admin contract: deny privileged polkit actions immediately (including current session)\n\
         // while allowing everyday actions, safe guard updates, and authorized contract release.\n\
         polkit.addRule(function(action, subject) {{\n\
           if ([{all_list}].indexOf(subject.user) < 0) {{\n\
             return polkit.Result.NOT_HANDLED;\n\
           }}\n\
           var id = action.id;\n\
           if (subject.local && subject.active) {{\n\
             if (id === \"org.chronos.guard.run\") {{\n\
               var cmd = action.lookup(\"command_line\") || \"\";\n\
               if ([{sc_list}].indexOf(subject.user) >= 0 &&\n\
                   (cmd === \"{GUARD_BIN_PATH} contract-release \" + subject.user + \" anti-cheat\" ||\n\
                    cmd === \"{GUARD_BIN_PATH} contract-release \" + subject.user + \" expired\")) {{\n\
                 return polkit.Result.YES;\n\
               }}\n\
               if ([{sc_list}].indexOf(subject.user) < 0 &&\n\
                   cmd.indexOf(\"{GUARD_BIN_PATH} contract-release \" + subject.user + \" guardian:\") === 0) {{\n\
                 return polkit.Result.AUTH_ADMIN;\n\
               }}\n\
               if (cmd === \"{GUARD_BIN_PATH} apply\" ||\n\
                   cmd === \"{GUARD_BIN_PATH} apply --quiet\" ||\n\
                   /^\\/usr\\/local\\/lib\\/chronos\\/chronos-guard update-crx \\/[^ ]+\\/\\.local\\/share\\/chronos\\/guard\\/build\\/chronos\\.crx [0-9.]+$/.test(cmd) ||\n\
                   /^\\/usr\\/local\\/lib\\/chronos\\/chronos-guard update-ca \\/[^ ]+\\/\\.local\\/share\\/chronos\\/ca\\/chronos-proxy-ca\\.crt \\/[^ ]+\\/\\.local\\/share\\/chronos\\/proxy\\.pac$/.test(cmd) ||\n\
                   /^\\/usr\\/local\\/lib\\/chronos\\/chronos-guard set-dns (adguard|cloudflare|opendns) 1$/.test(cmd) ||\n\
                   cmd === \"{GUARD_BIN_PATH} set-incognito 1\" ||\n\
               cmd === \"{GUARD_BIN_PATH} set-guest 1\") {{\n\
                 return polkit.Result.NOT_HANDLED;\n\
               }}\n\
               return polkit.Result.NO;\n\
             }}\n\
             if (id === \"org.chronos.vault.run\") {{\n\
               var vcmd = action.lookup(\"command_line\") || \"\";\n\
               if (vcmd.indexOf(\"/usr/local/lib/chronos/chronos_vault unlock --user \" + subject.user + \" --db \") === 0 ||\n\
                   vcmd.indexOf(\"/usr/local/lib/chronos/chronos_vault unlock-guardian --user \" + subject.user + \" --db \") === 0) {{\n\
                 return polkit.Result.NOT_HANDLED;\n\
               }}\n\
               return polkit.Result.NO;\n\
             }}\n\
             var allowed = [\n\
               \"org.freedesktop.NetworkManager.network-control\",\n\
               \"org.freedesktop.NetworkManager.enable-disable-wifi\",\n\
               \"org.freedesktop.NetworkManager.enable-disable-network\",\n\
               \"org.freedesktop.NetworkManager.wifi.scan\",\n\
               \"org.freedesktop.NetworkManager.settings.modify.own\",\n\
               \"org.freedesktop.udisks2.filesystem-mount\",\n\
               \"org.freedesktop.udisks2.filesystem-mount-other-seat\",\n\
               \"org.freedesktop.udisks2.eject-media\",\n\
               \"org.freedesktop.udisks2.power-off-drive\",\n\
               \"org.freedesktop.login1.power-off\",\n\
               \"org.freedesktop.login1.reboot\",\n\
               \"org.freedesktop.login1.suspend\",\n\
               \"org.freedesktop.login1.hibernate\",\n\
               \"org.freedesktop.timedate1.set-timezone\",\n\
               \"org.freedesktop.packagekit.package-install\",\n\
               \"org.freedesktop.packagekit.system-update\",\n\
               \"org.freedesktop.packagekit.system-sources-refresh\"\n\
             ];\n\
             if (allowed.indexOf(id) >= 0 || id.indexOf(\"org.opensuse.cupspkhelper.mechanism.\") === 0 || id.indexOf(\"org.bluez.\") === 0) {{\n\
               return polkit.Result.YES;\n\
             }}\n\
           }}\n\
           return polkit.Result.NO;\n\
         }});\n"
    )
}

#[derive(Debug, Clone)]
struct ParsedContractState {
    mode: ContractMode,
    until_utc: Option<i64>,
    groups: Vec<String>,
}

fn read_contract_state(root: &Path, user: &str) -> Option<ParsedContractState> {
    let path = root_join(root, &format!("var/lib/chronos/contract/{user}.state"));
    let text = std::fs::read_to_string(path).ok()?;
    let mut mode = None;
    let mut until_raw: i64 = 0;
    let mut groups = Vec::new();
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("MODE=") {
            mode = match v.trim() {
                "PARENTAL" => Some(ContractMode::Parental),
                "SELF_CONTROL" => Some(ContractMode::SelfControl),
                _ => None,
            };
        } else if let Some(v) = line.strip_prefix("UNTIL_UTC=") {
            until_raw = v.trim().parse().unwrap_or(0);
        } else if let Some(v) = line.strip_prefix("GROUPS=") {
            groups = v
                .trim()
                .trim_matches('"')
                .split_whitespace()
                .map(str::to_string)
                .collect();
        }
    }
    Some(ParsedContractState {
        mode: mode?,
        until_utc: (until_raw > 0).then_some(until_raw),
        groups,
    })
}

fn is_anti_cheat_active_in_root(root: &Path, user: &str, now: i64) -> Option<bool> {
    let vault_path = root_join(root, &format!("var/lib/chronos/vault/{user}/state.json"));
    match std::fs::read_to_string(&vault_path) {
        Ok(text) => {
            return serde_json::from_str::<crate::vault::VaultState>(&text)
                .ok()
                .map(|vs| crate::vault::anti_cheat_active(&vs.snapshot, now));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return None,
    }
    // Without a readable vault, DB can prove active (`Some(true)`) but never confirm OFF.
    let db_path = root_join(root, &format!("home/{user}/Documents/chronos.db"));
    if db_path.is_file() {
        if let Ok(conn) = rusqlite::Connection::open_with_flags(
            &db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        ) {
            let mut mode = String::new();
            let mut until = 0i64;
            if let Ok(mut st) = conn.prepare(
                "SELECT key, value FROM app_config WHERE key IN ('anti_cheat_mode','anti_cheat_nuke_until_utc')",
            ) {
                if let Ok(rows) = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) {
                    for (k, v) in rows.flatten() {
                        match k.as_str() {
                            "anti_cheat_mode" => mode = v.to_uppercase(),
                            "anti_cheat_nuke_until_utc" => until = v.parse().unwrap_or(0),
                            _ => {}
                        }
                    }
                    if mode == "CHALLENGE" || (mode == "NUKE" && until > now) {
                        return Some(true);
                    }
                }
            }
        }
    }
    None
}

impl AdminContract for LinuxAdminContract {
    fn is_supported(&self) -> bool {
        true
    }

    fn apply(&self, until: Option<i64>, mode: ContractMode) -> Result<ContractArtifacts, String> {
        let user = self.effective_user();
        validate_username(&user)?;
        let root = self.effective_root();
        let now = self.trusted_now(&root, &user);

        if let Some(u) = until {
            if u <= now {
                return Err("prazo do contrato já expirou".into());
            }
        }
        if mode == ContractMode::Parental && !has_other_admin(&root, &user) {
            return Err("nenhuma outra conta de administrador para modo parental".into());
        }

        let mut original_groups = if let Some(existing) = read_contract_state(&root, &user) {
            existing.groups
        } else {
            user_admin_groups(&root, &user)
        };
        // Groups saved for this user by a system-wide contract move into its own state.
        if let Some((_, saved)) = read_system_saved(&root).into_iter().find(|(a, _)| *a == user) {
            for g in saved {
                if !original_groups.contains(&g) {
                    original_groups.push(g);
                }
            }
        }
        let (system_groups, lock_root) = match mode {
            ContractMode::SelfControl => (system_wide_groups(&root, &user), true),
            ContractMode::Parental => (Vec::new(), false),
        };

        let until_raw = until.unwrap_or(0);
        let sudoers_path = root_join(&root, SUDOERS_REL_PATH);
        let polkit_rules_path = root_join(&root, "etc/polkit-1/rules.d/47-chronos-contract.rules");
        let saved_state_path = contract_state_path(&root, &user);

        let sudoers_content = std::iter::once(user.as_str())
            .chain(system_groups.iter().map(|(a, _)| a.as_str()))
            .map(render_sudoers)
            .collect::<Vec<_>>()
            .join("");
        let extra_accounts: Vec<String> = system_groups.iter().map(|(a, _)| a.clone()).collect();
        let polkit_rules_content = render_polkit_rules_for_accounts(&user, mode, &extra_accounts);
        let saved_state_content = format!(
            "USER={user}\nMODE={}\nUNTIL_UTC={until_raw}\nAPPLIED_AT_UTC={now}\nGROUPS=\"{}\"\n",
            mode.as_str(),
            original_groups.join(" ")
        );

        let mut guard_commands: Vec<GuardCommand> = original_groups
            .iter()
            .map(|g| GuardCommand {
                program: "gpasswd".into(),
                args: vec!["-d".into(), user.clone(), g.clone()],
            })
            .collect();
        for (acc, groups) in &system_groups {
            for g in groups {
                guard_commands.push(GuardCommand {
                    program: "gpasswd".into(),
                    args: vec!["-d".into(), acc.clone(), g.clone()],
                });
            }
        }
        if lock_root {
            guard_commands.push(GuardCommand {
                program: "usermod".into(),
                args: vec!["-L".into(), "root".into()],
            });
        }
        guard_commands.push(GuardCommand {
            program: "visudo".into(),
            args: vec!["-c".into(), "-f".into(), sudoers_path.to_string_lossy().into_owned()],
        });
        guard_commands.push(GuardCommand {
            program: "pkexec".into(),
            args: vec![
                GUARD_BIN_PATH.into(),
                "contract-apply".into(),
                user.clone(),
                mode.as_str().into(),
                until_raw.to_string(),
            ],
        });

        Ok(ContractArtifacts {
            user,
            mode,
            until_utc: until,
            sudoers_path,
            sudoers_content,
            polkit_rules_path,
            polkit_rules_content,
            saved_state_path,
            saved_state_content,
            original_groups,
            system_groups,
            lock_root,
            guard_commands,
        })
    }

    fn status(&self) -> Result<ContractStatus, String> {
        let user = self.effective_user();
        let root = self.effective_root();
        let sudoers_path = root_join(&root, SUDOERS_REL_PATH);
        let sudoers_present = match std::fs::metadata(&sudoers_path) {
            Ok(m) => m.is_file(),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                root_join(&root, "var/lib/chronos/contract/.sudoers-present").is_file()
            }
            Err(_) => false,
        };

        let Some(state) = read_contract_state(&root, &user) else {
            return Ok(ContractStatus {
                active: false,
                expired: false,
                mode: None,
                user,
                until_utc: None,
                remaining_seconds: 0,
                original_groups: Vec::new(),
                sudoers_present,
            });
        };

        let now = self.trusted_now(&root, &user);
        let mut expired = false;
        let mut active = true;
        let mut remaining_seconds = 0;

        if state.mode == ContractMode::SelfControl {
            if let Some(until) = state.until_utc {
                if now >= until {
                    expired = true;
                    active = false;
                } else {
                    remaining_seconds = until - now;
                }
            }
        }

        Ok(ContractStatus {
            active,
            expired,
            mode: Some(state.mode),
            user,
            until_utc: state.until_utc,
            remaining_seconds,
            original_groups: state.groups,
            sudoers_present,
        })
    }

    fn release(&self, authorization: &ContractAuthorization) -> Result<ContractReleasePlan, String> {
        let user = self.effective_user();
        validate_username(&user)?;
        let root = self.effective_root();
        let state = read_contract_state(&root, &user)
            .ok_or_else(|| format!("nenhum contrato ativo para {user}"))?;
        let now = self.trusted_now(&root, &user);

        let auth_arg = match (&state.mode, authorization) {
            (_, ContractAuthorization::None) => {
                return Err("liberação recusada: autorização ausente".into());
            }
            (ContractMode::Parental, ContractAuthorization::Guardian(token)) => {
                if token.trim().is_empty() {
                    return Err("liberação recusada: token do responsável vazio".into());
                }
                format!("guardian:{}", token.trim())
            }
            (ContractMode::Parental, _) => {
                return Err("liberação recusada: no modo parental exige autorização do responsável".into());
            }
            (ContractMode::SelfControl, ContractAuthorization::Expired) => {
                let expired = state.until_utc.is_some_and(|u| now >= u);
                if !expired {
                    return Err("liberação recusada: prazo do contrato ainda não expirou".into());
                }
                "expired".to_string()
            }
            (ContractMode::SelfControl, ContractAuthorization::AntiCheatDisabled) => {
                if let Some(until) = state.until_utc {
                    if now < until {
                        return Err("liberação recusada: Modo Nuke ainda está ativo".into());
                    }
                }
                match is_anti_cheat_active_in_root(&root, &user, now) {
                    Some(false) => {}
                    Some(true) => return Err("liberação recusada: Anti-Burla ainda está ativo".into()),
                    None => {
                        return Err(
                            "liberação recusada: estado do Anti-Burla ilegível ou ausente (fail-closed)".into(),
                        )
                    }
                }
                "anti-cheat".to_string()
            }
            (ContractMode::SelfControl, ContractAuthorization::Guardian(_)) => {
                return Err("liberação recusada: autorização inválida para autocontrole".into());
            }
        };

        let state_file = contract_state_path(&root, &user);
        let sudoers_file = root_join(&root, SUDOERS_REL_PATH);
        let sudoers_legacy_file = root_join(&root, LEGACY_SUDOERS_REL_PATH);
        let sudoers_marker = root_join(&root, "var/lib/chronos/contract/.sudoers-present");
        let polkit_file = root_join(&root, "etc/polkit-1/rules.d/47-chronos-contract.rules");

        // Ending the last SELF_CONTROL contract also ends the system-wide part.
        let ends_system_wide =
            state.mode == ContractMode::SelfControl && !other_self_control_active(&root, &user);
        let (restore_system_groups, unlock_root) = if ends_system_wide {
            (
                read_system_saved(&root),
                root_join(&root, CONTRACT_SYSTEM_DIR).join("root.shadow").exists(),
            )
        } else {
            (Vec::new(), false)
        };

        let mut guard_commands: Vec<GuardCommand> = state
            .groups
            .iter()
            .map(|g| GuardCommand {
                program: "gpasswd".into(),
                args: vec!["-a".into(), user.clone(), g.clone()],
            })
            .collect();
        for (acc, groups) in &restore_system_groups {
            for g in groups {
                guard_commands.push(GuardCommand {
                    program: "gpasswd".into(),
                    args: vec!["-a".into(), acc.clone(), g.clone()],
                });
            }
        }
        if unlock_root {
            // The guard pipes the saved shadow field on stdin (never on the command line).
            guard_commands.push(GuardCommand {
                program: "chpasswd".into(),
                args: vec!["-e".into()],
            });
        }
        guard_commands.push(GuardCommand {
            program: "pkexec".into(),
            args: vec![
                GUARD_BIN_PATH.into(),
                "contract-release".into(),
                user.clone(),
                auth_arg,
            ],
        });

        let mut files_to_remove = vec![
            state_file,
            sudoers_file,
            sudoers_legacy_file,
            sudoers_marker,
            polkit_file,
        ];
        if ends_system_wide {
            let sys_dir = root_join(&root, CONTRACT_SYSTEM_DIR);
            files_to_remove.extend(
                restore_system_groups
                    .iter()
                    .map(|(acc, _)| sys_dir.join(format!("{acc}.groups"))),
            );
            if unlock_root {
                files_to_remove.push(sys_dir.join("root.shadow"));
            }
        }

        Ok(ContractReleasePlan {
            user,
            mode: state.mode,
            restore_groups: state.groups,
            restore_system_groups,
            unlock_root,
            files_to_remove,
            guard_commands,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trusted_time::ClockState;
    use crate::vault::{Snapshot, VaultState};
    use std::process::Command;

    struct TempDirGuard(PathBuf);
    impl TempDirGuard {
        fn new(prefix: &str) -> Self {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!("{prefix}_{}_{}", std::process::id(), nanos));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn find_visudo() -> Option<PathBuf> {
        for cand in ["visudo", "/usr/bin/visudo", "/usr/sbin/visudo"] {
            let p = Path::new(cand);
            if p.is_absolute() && p.is_file() {
                return Some(p.to_path_buf());
            }
            if let Ok(out) = Command::new("which").arg(cand).output() {
                if out.status.success() {
                    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    if !s.is_empty() {
                        return Some(PathBuf::from(s));
                    }
                }
            }
        }
        None
    }

    fn write_fake_etc(root: &Path, group_contents: &str, passwd_contents: &str) {
        let etc = root.join("etc");
        std::fs::create_dir_all(&etc).unwrap();
        std::fs::write(etc.join("group"), group_contents).unwrap();
        std::fs::write(etc.join("passwd"), passwd_contents).unwrap();
    }

    fn group_members(root: &Path, group: &str) -> Vec<String> {
        let mut members = read_group_members(root)
            .into_iter()
            .find(|(name, _)| name == group)
            .map(|(_, m)| m)
            .unwrap_or_default();
        members.sort();
        members
    }

    fn write_vault_state(root: &Path, user: &str, mode: &str, until: i64, offset: i64) {
        let dir = root.join(format!("var/lib/chronos/vault/{user}"));
        std::fs::create_dir_all(&dir).unwrap();
        let mut snap = Snapshot::default();
        snap.config.insert("anti_cheat_mode".into(), mode.into());
        snap.config
            .insert("anti_cheat_nuke_until_utc".into(), until.to_string());
        let vs = VaultState {
            snapshot: snap,
            clock: ClockState {
                offset,
                ..Default::default()
            },
            ..Default::default()
        };
        std::fs::write(dir.join("state.json"), serde_json::to_vec_pretty(&vs).unwrap()).unwrap();
    }

    #[test]
    fn generated_sudoers_passes_visudo_on_temp_file() {
        let tmp = TempDirGuard::new("chronos_visudo");
        let sudoers_tmp = tmp.path().join("chronos-contract");
        let content = render_sudoers("alice");
        std::fs::write(&sudoers_tmp, &content).unwrap();

        let visudo = find_visudo().expect("visudo must be installed to validate sudoers syntax");
        let out = Command::new(&visudo)
            .args(["-c", "-f", sudoers_tmp.to_str().unwrap()])
            .output()
            .expect("visudo failed to execute");
        assert!(
            out.status.success(),
            "visudo -c failed: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn allowlist_forbids_shells_editors_su_dash_i_and_wildcards() {
        let sudoers = render_sudoers("alice");
        assert!(sudoers.contains("Defaults:alice !setenv, env_reset"));
        assert!(!sudoers.contains("NOPASSWD"));
        assert!(!sudoers.contains("SETENV"));
        let deny_idx = sudoers
            .find("alice ALL=(ALL:ALL) !ALL\n")
            .expect("explicit current-session deny-all rule must precede allowlist");
        let allow_idx = sudoers
            .find("alice ALL=(root) ")
            .expect("allowlist line present");
        assert!(deny_idx < allow_idx, "!ALL rule must appear before allowlist");

        let forbidden_substrings = [
            "/sh", "/bash", "/zsh", "/fish", "/dash", "/csh", "/ksh",
            "vim", "nvim", "nano", "emacs", "sudoedit", "pkexec", "doas",
            "less", "more", "systemctl edit", "chronos", "hosts", "policies",
            "*", "?", "[",
        ];
        let cmd_line = sudoers
            .lines()
            .find(|l| l.starts_with("alice ALL=(root) "))
            .expect("sudoers command line present");

        for bad in forbidden_substrings {
            assert!(
                !cmd_line.contains(bad),
                "allowlist must not contain forbidden pattern `{bad}` in `{cmd_line}`"
            );
        }

        let cmds_part = cmd_line.strip_prefix("alice ALL=(root) ").unwrap();
        for entry in cmds_part.split(',').map(str::trim) {
            let tokens: Vec<&str> = entry.split_whitespace().collect();
            assert!(
                tokens.len() >= 2,
                "every allowlisted command must fix its subcommand/args (no bare binary): `{entry}`"
            );
            assert!(
                tokens[0].starts_with('/'),
                "every allowlisted command must use an absolute path: `{entry}`"
            );
            for tok in &tokens {
                assert_ne!(*tok, "su", "allowlist must not contain `su`");
                assert_ne!(*tok, "-i", "allowlist must not contain `-i`");
                assert_ne!(*tok, "-s", "allowlist must not contain `-s`");
                assert_ne!(*tok, "vi", "allowlist must not contain `vi`");
                assert_ne!(*tok, "ed", "allowlist must not contain `ed`");
                assert_ne!(*tok, "ALL", "allowlist must not grant ALL commands");
            }
        }
    }

    #[test]
    fn apply_generates_artifacts_without_mutating_and_release_restores_groups() {
        let tmp = TempDirGuard::new("chronos_contract_gen");
        let group_before = "wheel:x:998:alice,guardian\nsudo:x:27:alice\nadmin:x:110:\n";
        let passwd = "alice:x:1000:1000::/home/alice:/bin/bash\nguardian:x:1001:1001::/home/guardian:/bin/bash\n";
        write_fake_etc(tmp.path(), group_before, passwd);

        let contract = LinuxAdminContract::for_root(tmp.path().to_path_buf(), "alice")
            .with_trusted_now(1_000);
        let artifacts = contract
            .apply(Some(5_000), ContractMode::SelfControl)
            .expect("apply should generate artifacts");

        assert_eq!(artifacts.user, "alice");
        assert_eq!(artifacts.mode, ContractMode::SelfControl);
        assert_eq!(artifacts.until_utc, Some(5_000));
        assert_eq!(artifacts.original_groups, vec!["wheel", "sudo"]);
        assert!(artifacts.sudoers_content.contains("alice ALL=(root)"));
        assert!(artifacts.saved_state_content.contains("GROUPS=\"wheel sudo\""));
        assert!(artifacts
            .guard_commands
            .iter()
            .any(|c| c.program == "gpasswd" && c.args == vec!["-d", "alice", "wheel"]));
        assert!(artifacts
            .guard_commands
            .iter()
            .any(|c| c.program == "pkexec" && c.args.contains(&"contract-apply".to_string())));

        // apply() must NOT write state or mutate /etc/group!
        assert!(!artifacts.saved_state_path.exists());
        assert!(!artifacts.sudoers_path.exists());
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("etc/group")).unwrap(),
            group_before
        );

        // Simulate the guard applying those artifacts, then verify status() & release().
        std::fs::create_dir_all(artifacts.saved_state_path.parent().unwrap()).unwrap();
        std::fs::write(&artifacts.saved_state_path, &artifacts.saved_state_content).unwrap();
        std::fs::create_dir_all(artifacts.sudoers_path.parent().unwrap()).unwrap();
        std::fs::write(&artifacts.sudoers_path, &artifacts.sudoers_content).unwrap();

        let status = contract.status().unwrap();
        assert!(status.active);
        assert!(!status.expired);
        assert_eq!(status.remaining_seconds, 4_000);
        assert_eq!(status.original_groups, vec!["wheel", "sudo"]);
        assert!(status.sudoers_present);

        // At deadline (trusted now >= 5000), release(Expired) generates restore plan.
        let expired_contract = LinuxAdminContract::for_root(tmp.path().to_path_buf(), "alice")
            .with_trusted_now(5_000);
        let plan = expired_contract
            .release(&ContractAuthorization::Expired)
            .expect("expired contract should release");
        assert_eq!(plan.restore_groups, vec!["wheel", "sudo"]);
        assert!(plan
            .guard_commands
            .iter()
            .any(|c| c.program == "gpasswd" && c.args == vec!["-a", "alice", "wheel"]));
        assert!(plan
            .guard_commands
            .iter()
            .any(|c| c.program == "gpasswd" && c.args == vec!["-a", "alice", "sudo"]));
        assert!(plan.files_to_remove.contains(&artifacts.sudoers_path));
        assert!(plan.files_to_remove.contains(&artifacts.saved_state_path));
    }

    #[test]
    fn contract_expires_with_trusted_time_offset() {
        let tmp = TempDirGuard::new("chronos_contract_tt");
        write_fake_etc(
            tmp.path(),
            "wheel:x:998:alice\n",
            "alice:x:1000:1000::/home/alice:/bin/bash\n",
        );
        // Vault says clock was moved back by 3600s, so offset = +3600.
        write_vault_state(tmp.path(), "alice", "NUKE", 10_000, 3_600);

        let state_dir = tmp.path().join("var/lib/chronos/contract");
        std::fs::create_dir_all(&state_dir).unwrap();
        std::fs::write(
            state_dir.join("alice.state"),
            "USER=alice\nMODE=SELF_CONTROL\nUNTIL_UTC=10000\nAPPLIED_AT_UTC=5000\nGROUPS=\"wheel\"\n",
        )
        .unwrap();

        // Wall = 6000 -> trusted = 9600 (< 10000): still active, not expired.
        let before = LinuxAdminContract::for_root(tmp.path().to_path_buf(), "alice")
            .with_wall_now(6_000);
        let st_before = before.status().unwrap();
        assert!(st_before.active);
        assert!(!st_before.expired);
        assert_eq!(st_before.remaining_seconds, 400);
        assert!(before.release(&ContractAuthorization::Expired).is_err());

        // Wall = 6400 -> trusted = 10000 (>= 10000): expired even though wall < 10000!
        let at_deadline = LinuxAdminContract::for_root(tmp.path().to_path_buf(), "alice")
            .with_wall_now(6_400);
        let st_after = at_deadline.status().unwrap();
        assert!(!st_after.active);
        assert!(st_after.expired);
        assert_eq!(st_after.remaining_seconds, 0);
        let plan = at_deadline.release(&ContractAuthorization::Expired).unwrap();
        assert_eq!(plan.restore_groups, vec!["wheel"]);
    }

    #[test]
    fn release_without_authorization_is_refused() {
        let tmp = TempDirGuard::new("chronos_contract_auth");
        write_fake_etc(
            tmp.path(),
            "wheel:x:998:alice,guardian\n",
            "alice:x:1000:1000::/home/alice:/bin/bash\nguardian:x:1001:1001::/home/guardian:/bin/bash\n",
        );
        let state_dir = tmp.path().join("var/lib/chronos/contract");
        std::fs::create_dir_all(&state_dir).unwrap();

        // 1. Self-control Nuke active: None, Guardian, Expired, AntiCheatDisabled all refused.
        write_vault_state(tmp.path(), "alice", "NUKE", 5_000, 0);
        std::fs::write(
            state_dir.join("alice.state"),
            "USER=alice\nMODE=SELF_CONTROL\nUNTIL_UTC=5000\nAPPLIED_AT_UTC=1000\nGROUPS=\"wheel\"\n",
        )
        .unwrap();
        let sc = LinuxAdminContract::for_root(tmp.path().to_path_buf(), "alice")
            .with_trusted_now(2_000);
        assert!(sc.release(&ContractAuthorization::None).is_err());
        assert!(sc.release(&ContractAuthorization::Expired).is_err());
        assert!(sc.release(&ContractAuthorization::AntiCheatDisabled).is_err());
        assert!(sc.release(&ContractAuthorization::Guardian("secret".into())).is_err());

        // 2. Self-control Challenge active: AntiCheatDisabled refused while vault says active.
        write_vault_state(tmp.path(), "alice", "CHALLENGE", 0, 0);
        std::fs::write(
            state_dir.join("alice.state"),
            "USER=alice\nMODE=SELF_CONTROL\nUNTIL_UTC=0\nAPPLIED_AT_UTC=1000\nGROUPS=\"wheel\"\n",
        )
        .unwrap();
        assert!(sc.release(&ContractAuthorization::AntiCheatDisabled).is_err());

        // Vault says OFF -> AntiCheatDisabled succeeds.
        write_vault_state(tmp.path(), "alice", "OFF", 0, 0);
        assert!(sc.release(&ContractAuthorization::AntiCheatDisabled).is_ok());

        // 3. Parental mode: None, empty Guardian, AntiCheatDisabled, Expired refused; non-empty Guardian succeeds.
        std::fs::write(
            state_dir.join("alice.state"),
            "USER=alice\nMODE=PARENTAL\nUNTIL_UTC=0\nAPPLIED_AT_UTC=1000\nGROUPS=\"wheel\"\n",
        )
        .unwrap();
        assert!(sc.release(&ContractAuthorization::None).is_err());
        assert!(sc.release(&ContractAuthorization::AntiCheatDisabled).is_err());
        assert!(sc.release(&ContractAuthorization::Expired).is_err());
        assert!(sc.release(&ContractAuthorization::Guardian("".into())).is_err());
        assert!(sc.release(&ContractAuthorization::Guardian("   ".into())).is_err());
        let plan = sc
            .release(&ContractAuthorization::Guardian("guardian-ok".into()))
            .expect("guardian authorization should release parental contract");
        assert_eq!(plan.restore_groups, vec!["wheel"]);
    }

    #[test]
    fn guard_script_fake_root_lifecycle_and_security() {
        let tmp = TempDirGuard::new("chronos_guard_fakeroot");
        let root = tmp.path();
        write_fake_etc(
            root,
            "wheel:x:998:alice,guardian\nsudo:x:27:alice\nusers:x:100:alice\n",
            "alice:x:1000:1000::/home/alice:/bin/bash\nguardian:x:1001:1001::/home/guardian:/bin/bash\n",
        );
        // Vault offset = +500 so wall=1500 -> trusted=2000.
        write_vault_state(root, "alice", "NUKE", 2_000, 500);

        let guard_script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("system/guard/chronos-guard");
        assert!(guard_script.is_file());

        let run_guard = |args: &[&str], env_extra: &[(&str, &str)]| {
            let mut cmd = Command::new("bash");
            cmd.arg(&guard_script)
                .args(args)
                .env("CHRONOS_GUARD_ROOT", root);
            for (k, v) in env_extra {
                cmd.env(k, v);
            }
            cmd.output().expect("chronos-guard failed to run")
        };

        // 1. Apply SELF_CONTROL Nuke contract until 2000 at trusted now 1000.
        let out = run_guard(
            &["contract-apply", "alice", "SELF_CONTROL", "2000"],
            &[("CHRONOS_TEST_NOW", "1000")],
        );
        assert!(
            out.status.success(),
            "contract-apply failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );

        let groups_after_apply = std::fs::read_to_string(root.join("etc/group")).unwrap();
        assert!(!groups_after_apply.contains("wheel:x:998:alice"));
        // SELF_CONTROL is system-wide: the other admin (guardian) loses wheel too.
        assert!(groups_after_apply.contains("wheel:x:998:\n"));
        assert!(groups_after_apply.contains("sudo:x:27:\n"));
        assert!(groups_after_apply.contains("users:x:100:alice"));

        let sudoers_file = root.join("etc/sudoers.d/zz-chronos-contract");
        let sudoers_legacy_file = root.join("etc/sudoers.d/chronos-contract");
        let sudoers_marker = root.join("var/lib/chronos/contract/.sudoers-present");
        let polkit_file = root.join("etc/polkit-1/rules.d/47-chronos-contract.rules");
        assert!(sudoers_file.is_file());
        assert!(!sudoers_legacy_file.exists(), "only the zz- sudoers file may exist");
        assert!(sudoers_marker.is_file());
        assert!(polkit_file.is_file());
        let sudoers_text = std::fs::read_to_string(&sudoers_file).unwrap();
        let deny_pos = sudoers_text.find("alice ALL=(ALL:ALL) !ALL").unwrap();
        let allow_pos = sudoers_text.find("alice ALL=(root) ").unwrap();
        assert!(deny_pos < allow_pos);
        assert!(sudoers_text.contains("guardian ALL=(ALL:ALL) !ALL"));
        let polkit_text = std::fs::read_to_string(&polkit_file).unwrap();
        assert!(polkit_text.contains("return polkit.Result.NO;"));
        assert!(!polkit_text.ends_with("return polkit.Result.NOT_HANDLED;\n});\n"));
        if let Some(visudo) = find_visudo() {
            let v = Command::new(&visudo)
                .args(["-c", "-f", sudoers_file.to_str().unwrap()])
                .output()
                .unwrap();
            assert!(v.status.success());
        }

        // 2. Status reports active=1, expired=0, sudoers_present=1.
        let st = run_guard(&["contract-status", "alice"], &[("CHRONOS_TEST_NOW", "1500")]);
        assert!(st.status.success());
        let st_out = String::from_utf8_lossy(&st.stdout);
        assert!(st_out.contains("active=1"));
        assert!(st_out.contains("expired=0"));
        assert!(st_out.contains("remaining_seconds=500"));
        assert!(st_out.contains("sudoers_present=1"));

        // 3. Unauthorized releases must all fail.
        for bad_auth in ["", "none", "anti-cheat", "expired", "guardian:secret"] {
            let rel = run_guard(
                &["contract-release", "alice", bad_auth],
                &[("CHRONOS_TEST_NOW", "1500")],
            );
            assert!(!rel.status.success(), "release `{bad_auth}` should be refused");
        }

        // 4. Tick before trusted deadline keeps contract active (wall=1400 + offset=500 = 1900 < 2000).
        let tick_early = run_guard(&["contract-tick"], &[("CHRONOS_TEST_WALL", "1400")]);
        assert!(tick_early.status.success());
        assert!(root.join("var/lib/chronos/contract/alice.state").is_file());

        // 5. Tick at trusted deadline (wall=1500 + offset=500 = 2000) expires and restores groups!
        let tick_exp = run_guard(&["contract-tick"], &[("CHRONOS_TEST_WALL", "1500")]);
        assert!(tick_exp.status.success());
        assert!(!root.join("var/lib/chronos/contract/alice.state").exists());
        assert!(!sudoers_file.exists());
        assert!(!sudoers_legacy_file.exists());
        assert!(!sudoers_marker.exists());
        assert!(!polkit_file.exists());
        assert_eq!(group_members(root, "wheel"), vec!["alice", "guardian"]);
        assert_eq!(group_members(root, "sudo"), vec!["alice"]);

        // 6. Parental mode requires guardian authorization.
        let p_apply = run_guard(
            &["contract-apply", "alice", "PARENTAL", "0"],
            &[("CHRONOS_TEST_NOW", "2100")],
        );
        assert!(p_apply.status.success());
        for bad_auth in ["anti-cheat", "expired", "guardian:"] {
            let rel = run_guard(
                &["contract-release", "alice", bad_auth],
                &[("CHRONOS_TEST_NOW", "2200")],
            );
            assert!(!rel.status.success(), "parental release `{bad_auth}` must be refused");
        }
        let p_ok = run_guard(
            &["contract-release", "alice", "guardian:parent-123"],
            &[("CHRONOS_TEST_NOW", "2200")],
        );
        assert!(p_ok.status.success());
        assert_eq!(group_members(root, "wheel"), vec!["alice", "guardian"]);
        assert_eq!(group_members(root, "sudo"), vec!["alice"]);
    }

    #[test]
    fn polkit_rules_deny_admin_actions_while_preserving_unlock_and_release() {
        let sc = render_polkit_rules("alice", ContractMode::SelfControl);
        assert!(sc.contains("return polkit.Result.NO;"));
        assert!(sc.contains("org.chronos.vault.run"));
        assert!(sc.contains("chronos_vault unlock --user \" + subject.user + \" --db "));
        assert!(sc.contains("chronos_vault unlock-guardian --user \" + subject.user + \" --db "), "PGJ-2");
        assert!(sc.contains("contract-release \" + subject.user + \" anti-cheat"));
        assert!(sc.contains("contract-release \" + subject.user + \" expired"));
        assert!(sc.contains(&format!("{GUARD_BIN_PATH} set-guest 1")));
        assert!(!sc.contains(&format!("{GUARD_BIN_PATH} set-guest 0")));
        assert!(!sc.trim_end().ends_with("return polkit.Result.NOT_HANDLED;\n});"));

        let par = render_polkit_rules("alice", ContractMode::Parental);
        assert!(par.contains("return polkit.Result.AUTH_ADMIN;"));
        assert!(par.contains("return polkit.Result.NO;"));
    }

    fn write_fake_proc_entry(
        proc_dir: &Path,
        pid: u32,
        ppid: u32,
        comm: &str,
        uid: u32,
        loginuid: Option<u32>,
        environ: &[(&str, &str)],
    ) {
        let p = proc_dir.join(pid.to_string());
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("stat"), format!("{pid} ({comm}) S {ppid} {pid} {pid} 0 -1 0\n"))
            .unwrap();
        std::fs::write(
            p.join("status"),
            format!("Name:\t{comm}\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\n"),
        )
        .unwrap();
        std::fs::write(
            p.join("loginuid"),
            format!("{}\n", loginuid.unwrap_or(4_294_967_295)),
        )
        .unwrap();
        let mut env_bytes = Vec::new();
        for (k, v) in environ {
            env_bytes.extend_from_slice(format!("{k}={v}").as_bytes());
            env_bytes.push(0);
        }
        std::fs::write(p.join("environ"), env_bytes).unwrap();
        std::fs::write(p.join("cmdline"), format!("{comm}\0")).unwrap();
    }

    #[test]
    fn guard_script_fake_root_kills_open_root_sessions_and_protects_current_session() {
        let tmp = TempDirGuard::new("chronos_guard_sessions");
        let root = tmp.path();
        write_fake_etc(
            root,
            "wheel:x:998:alice,guardian\n",
            "alice:x:1000:1000::/home/alice:/bin/bash\nguardian:x:1001:1001::/home/guardian:/bin/bash\n",
        );

        let proc_dir = root.join("proc");
        // Unrelated system processes and alice's non-root shell: must NEVER be killed.
        write_fake_proc_entry(&proc_dir, 1, 0, "systemd", 0, None, &[]);
        write_fake_proc_entry(&proc_dir, 50, 1, "chronos-guard", 0, None, &[]);
        write_fake_proc_entry(&proc_dir, 150, 1, "bash", 1000, Some(1000), &[]);

        // Previously opened root sessions by alice (sudo -i, su, pkexec): MUST all be killed.
        write_fake_proc_entry(
            &proc_dir,
            200,
            150,
            "sudo",
            0,
            Some(1000),
            &[("SUDO_USER", "alice"), ("SUDO_UID", "1000")],
        );
        write_fake_proc_entry(
            &proc_dir,
            201,
            200,
            "bash",
            0,
            Some(1000),
            &[("SUDO_USER", "alice"), ("SUDO_UID", "1000")],
        );
        write_fake_proc_entry(&proc_dir, 202, 201, "sleep", 0, Some(1000), &[]);

        write_fake_proc_entry(&proc_dir, 300, 150, "su", 0, Some(1000), &[]);
        write_fake_proc_entry(&proc_dir, 301, 300, "bash", 0, Some(1000), &[]);

        write_fake_proc_entry(
            &proc_dir,
            400,
            150,
            "pkexec",
            0,
            Some(1000),
            &[("PKEXEC_UID", "1000")],
        );
        write_fake_proc_entry(
            &proc_dir,
            401,
            400,
            "bash",
            0,
            Some(1000),
            &[("PKEXEC_UID", "1000")],
        );

        // Current contract-apply invocation (pkexec 900 -> chronos-guard 901): MUST NOT be killed!
        write_fake_proc_entry(
            &proc_dir,
            900,
            150,
            "pkexec",
            0,
            Some(1000),
            &[("PKEXEC_UID", "1000")],
        );
        write_fake_proc_entry(
            &proc_dir,
            901,
            900,
            "chronos-guard",
            0,
            Some(1000),
            &[("PKEXEC_UID", "1000")],
        );

        let guard_script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("system/guard/chronos-guard");
        let out = Command::new("bash")
            .arg(&guard_script)
            .args(["contract-apply", "alice", "SELF_CONTROL", "5000"])
            .env("CHRONOS_GUARD_ROOT", root)
            .env("CHRONOS_TEST_NOW", "1000")
            .env("CHRONOS_TEST_SELF_PID", "901")
            .output()
            .expect("chronos-guard contract-apply failed to execute");
        assert!(
            out.status.success(),
            "contract-apply failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );

        let killed_log =
            std::fs::read_to_string(root.join("var/lib/chronos/contract/killed-sessions.log"))
                .expect("killed-sessions.log should be written in fake root");
        let killed_pids: Vec<&str> = killed_log
            .lines()
            .filter_map(|l| l.split_whitespace().nth(1))
            .collect();

        for expected_killed in ["200", "201", "202", "300", "301", "400", "401"] {
            assert!(
                killed_pids.contains(&expected_killed),
                "root session PID {expected_killed} should have been terminated; log:\n{killed_log}"
            );
        }
        for must_survive in ["1", "50", "150", "900", "901"] {
            assert!(
                !killed_pids.contains(&must_survive),
                "PID {must_survive} must NOT be terminated; log:\n{killed_log}"
            );
        }

        // Also verify sudoers deny-all + allowlist and marker/status in fake root.
        let sudoers = std::fs::read_to_string(root.join("etc/sudoers.d/zz-chronos-contract")).unwrap();
        assert!(!root.join("etc/sudoers.d/chronos-contract").exists());
        assert!(sudoers.contains("alice ALL=(ALL:ALL) !ALL"));
        assert!(sudoers.contains("alice ALL=(root) /usr/bin/pacman -Syu"));

        let st = Command::new("bash")
            .arg(&guard_script)
            .args(["contract-status", "alice"])
            .env("CHRONOS_GUARD_ROOT", root)
            .env("CHRONOS_TEST_NOW", "1200")
            .output()
            .unwrap();
        assert!(st.status.success());
        let st_out = String::from_utf8_lossy(&st.stdout);
        assert!(st_out.contains("active=1"));
        assert!(st_out.contains("sudoers_present=1"));
    }

    #[test]
    fn system_wide_self_control_locks_two_admins_and_root_and_survives_reboot_idempotently() {
        let tmp = TempDirGuard::new("chronos_b2_system_wide");
        let root = tmp.path();
        let orig_root_hash = "$6$rounds=5000$saltsalt$OriginalRootHashValue123";
        write_fake_etc(
            root,
            "wheel:x:998:alice,bob\n\
             sudo:x:27:alice\n\
             docker:x:970:alice,svc_docker\n\
             libvirt:x:971:bob\n\
             disk:x:6:bob\n\
             users:x:100:alice,bob,carol\n",
            "root:x:0:0::/root:/bin/bash\n\
             daemon:x:2:2::/:/usr/sbin/nologin\n\
             alice:x:1000:1000::/home/alice:/bin/bash\n\
             bob:x:1001:1001::/home/bob:/usr/bin/zsh\n\
             carol:x:1002:1002::/home/carol:/bin/bash\n\
             svc_docker:x:1050:1050::/var/lib/docker:/usr/sbin/nologin\n\
             nobody:x:65534:65534::/nonexistent:/usr/sbin/nologin\n",
        );
        std::fs::write(
            root.join("etc/shadow"),
            format!(
                "root:{orig_root_hash}:19000:0:99999:7:::\n\
                 alice:$6$alicehash:19000:0:99999:7:::\n\
                 bob:$6$bobhash:19000:0:99999:7:::\n"
            ),
        )
        .unwrap();

        // Pre-populate legacy sudoers file to verify migration to zz-chronos-contract.
        let sudoers_dir = root.join("etc/sudoers.d");
        std::fs::create_dir_all(&sudoers_dir).unwrap();
        let legacy_sudoers = sudoers_dir.join("chronos-contract");
        let zz_sudoers = sudoers_dir.join("zz-chronos-contract");
        std::fs::write(&legacy_sudoers, "# legacy file\n").unwrap();

        write_vault_state(root, "alice", "NUKE", 3_000, 0);

        // 1. Verify Rust artifact generator plans system-wide groups + root lock.
        let contract = LinuxAdminContract::for_root(root.to_path_buf(), "alice")
            .with_trusted_now(1_000);
        let artifacts = contract
            .apply(Some(3_000), ContractMode::SelfControl)
            .expect("apply should succeed");
        assert_eq!(artifacts.original_groups, vec!["wheel", "sudo", "docker"]);
        assert_eq!(
            artifacts.system_groups,
            vec![
                (
                    "bob".to_string(),
                    vec!["wheel".to_string(), "libvirt".to_string(), "disk".to_string()],
                ),
                ("carol".to_string(), Vec::<String>::new()),
            ]
        );
        assert!(artifacts.lock_root);
        assert_eq!(artifacts.sudoers_path, zz_sudoers);
        assert!(artifacts.sudoers_content.contains("alice ALL=(ALL:ALL) !ALL"));
        assert!(artifacts.sudoers_content.contains("bob ALL=(ALL:ALL) !ALL"));
        assert!(artifacts.sudoers_content.contains("carol ALL=(ALL:ALL) !ALL"));
        assert!(!artifacts.sudoers_content.contains("svc_docker"));
        assert!(
            artifacts
                .polkit_rules_content
                .contains("[\"alice\",\"bob\",\"carol\"].indexOf(subject.user)")
        );

        let guard_script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("system/guard/chronos-guard");
        let run_guard = |args: &[&str], now: &str| {
            Command::new("bash")
                .arg(&guard_script)
                .args(args)
                .env("CHRONOS_GUARD_ROOT", root)
                .env("CHRONOS_TEST_NOW", now)
                .output()
                .expect("chronos-guard failed to run")
        };

        // 2. Apply system-wide SELF_CONTROL contract via chronos-guard in fake root.
        let out = run_guard(&["contract-apply", "alice", "SELF_CONTROL", "3000"], "1000");
        assert!(
            out.status.success(),
            "contract-apply failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );

        // Legacy sudoers migrated/removed; zz-chronos-contract created.
        assert!(!legacy_sudoers.exists(), "legacy chronos-contract must be removed");
        assert!(zz_sudoers.is_file(), "zz-chronos-contract must exist");
        let sudoers_on_disk = std::fs::read_to_string(&zz_sudoers).unwrap();
        assert!(sudoers_on_disk.contains("alice ALL=(root) /usr/bin/pacman -Syu"));
        assert!(sudoers_on_disk.contains("bob ALL=(root) /usr/bin/pacman -Syu"));
        assert!(!sudoers_on_disk.contains("svc_docker"));

        // Saved state written before mutation.
        let sys_dir = root.join("var/lib/chronos/contract/system");
        assert_eq!(
            std::fs::read_to_string(sys_dir.join("bob.groups")).unwrap().trim(),
            "wheel libvirt disk"
        );
        assert_eq!(
            std::fs::read_to_string(sys_dir.join("root.shadow")).unwrap().trim(),
            orig_root_hash
        );

        // Both human admins stripped of all admin/equivalent groups; service & regular groups untouched.
        assert!(group_members(root, "wheel").is_empty());
        assert!(group_members(root, "sudo").is_empty());
        assert_eq!(group_members(root, "docker"), vec!["svc_docker"]);
        assert!(group_members(root, "libvirt").is_empty());
        assert!(group_members(root, "disk").is_empty());
        assert_eq!(group_members(root, "users"), vec!["alice", "bob", "carol"]);

        // Root password locked in /etc/shadow.
        let shadow_during = std::fs::read_to_string(root.join("etc/shadow")).unwrap();
        assert!(
            shadow_during.contains(&format!("root:!{orig_root_hash}:19000:")),
            "root shadow should be locked with leading '!', got:\n{shadow_during}"
        );

        // 3. Idempotency & tamper resistance during active contract:
        // Simulate someone re-adding bob to wheel and re-running contract-tick + re-apply.
        let tampered_group = std::fs::read_to_string(root.join("etc/group"))
            .unwrap()
            .replace("wheel:x:998:", "wheel:x:998:bob");
        std::fs::write(root.join("etc/group"), tampered_group).unwrap();
        assert!(run_guard(&["contract-tick"], "1500").status.success());
        assert!(group_members(root, "wheel").is_empty());
        assert_eq!(
            std::fs::read_to_string(sys_dir.join("bob.groups")).unwrap().trim(),
            "wheel libvirt disk",
            "saved original groups must never be overwritten on tick/re-enforce"
        );
        assert_eq!(
            std::fs::read_to_string(sys_dir.join("root.shadow")).unwrap().trim(),
            orig_root_hash,
            "saved original root hash must never be overwritten with locked hash"
        );

        // Verify Rust release() plan while system-wide state is present.
        let expired_contract = LinuxAdminContract::for_root(root.to_path_buf(), "alice")
            .with_trusted_now(3_000);
        let plan = expired_contract
            .release(&ContractAuthorization::Expired)
            .expect("release plan at deadline");
        assert_eq!(plan.restore_groups, vec!["wheel", "sudo", "docker"]);
        assert_eq!(
            plan.restore_system_groups,
            vec![
                (
                    "bob".to_string(),
                    vec!["wheel".to_string(), "libvirt".to_string(), "disk".to_string()],
                ),
                ("carol".to_string(), Vec::<String>::new()),
            ]
        );
        assert!(plan.unlock_root);

        // 4. Expiry via contract-tick restores BOTH admin accounts and root's exact hash.
        assert!(run_guard(&["contract-tick"], "3000").status.success());
        assert_eq!(group_members(root, "wheel"), vec!["alice", "bob"]);
        assert_eq!(group_members(root, "sudo"), vec!["alice"]);
        assert_eq!(group_members(root, "docker"), vec!["alice", "svc_docker"]);
        assert_eq!(group_members(root, "libvirt"), vec!["bob"]);
        assert_eq!(group_members(root, "disk"), vec!["bob"]);
        assert_eq!(group_members(root, "users"), vec!["alice", "bob", "carol"]);

        let shadow_after = std::fs::read_to_string(root.join("etc/shadow")).unwrap();
        assert!(
            shadow_after.contains(&format!("root:{orig_root_hash}:19000:")),
            "root shadow must be restored to exact original hash, got:\n{shadow_after}"
        );
        assert!(!zz_sudoers.exists());
        assert!(!sys_dir.join("bob.groups").exists());
        assert!(!sys_dir.join("root.shadow").exists());

        // 5. Reboot mid-restore resilience & idempotency:
        // Simulate a crash/reboot right after alice.state was removed but before system/ was restored.
        assert!(run_guard(&["contract-apply", "alice", "SELF_CONTROL", "5000"], "3100").status.success());
        std::fs::remove_file(root.join("var/lib/chronos/contract/alice.state")).unwrap();
        assert!(run_guard(&["contract-tick"], "3200").status.success());
        assert!(run_guard(&["contract-tick"], "3205").status.success());
        assert_eq!(group_members(root, "wheel"), vec!["bob"]);
        let shadow_reboot = std::fs::read_to_string(root.join("etc/shadow")).unwrap();
        assert!(shadow_reboot.contains(&format!("root:{orig_root_hash}:19000:")));
    }

    /// `printf | grep -q` com `pipefail`: o grep acha e sai, o printf morre com SIGPIPE e o guard lia "não é do wheel".
    /// Milhares de grupos enchem o cano e tornam a corrida certa.
    #[test]
    fn contract_apply_removes_admin_group_of_an_account_with_many_groups() {
        let tmp = TempDirGuard::new("many_groups");
        let root = tmp.path();
        let mut groups = String::from("wheel:x:998:alice\n");
        for i in 0..6000 {
            groups.push_str(&format!("grupo_comprido_{i}:x:{}:alice\n", 20_000 + i));
        }
        write_fake_etc(root, &groups, "alice:x:1000:1000::/home/alice:/bin/bash\n");
        write_vault_state(root, "alice", "CHALLENGE", 0, 0);
        let guard = PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("system/guard/chronos-guard");
        let out = Command::new("bash")
            .arg(&guard)
            .args(["contract-apply", "alice", "SELF_CONTROL", "0"])
            .env("CHRONOS_GUARD_ROOT", root)
            .env("CHRONOS_TEST_NOW", "1000")
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert!(group_members(root, "wheel").is_empty(), "a conta continuou administradora");
    }

    /// Nenhuma decisão do guard pode depender de `… | grep -q` (ver acima).
    #[test]
    fn guard_script_never_pipes_into_quiet_grep() {
        let guard = PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("system/guard/chronos-guard");
        let script = std::fs::read_to_string(guard).unwrap();
        let bad: Vec<_> = script
            .lines()
            .enumerate()
            .filter(|(_, l)| !l.trim_start().starts_with('#') && l.contains("| grep -q"))
            .map(|(i, l)| format!("{}: {}", i + 1, l.trim()))
            .collect();
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    fn setup_active_challenge_contract(
        prefix: &str,
        until_utc: &str,
    ) -> (TempDirGuard, PathBuf) {
        let tmp = TempDirGuard::new(prefix);
        let root = tmp.path();
        write_fake_etc(
            root,
            "wheel:x:998:alice,guardian\nsudo:x:27:alice\nusers:x:100:alice\n",
            "alice:x:1000:1000::/home/alice:/bin/bash\nguardian:x:1001:1001::/home/guardian:/bin/bash\n",
        );
        write_vault_state(
            root,
            "alice",
            if until_utc == "0" { "CHALLENGE" } else { "NUKE" },
            until_utc.parse().unwrap_or(0),
            0,
        );
        let guard_script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("system/guard/chronos-guard");
        let out = Command::new("bash")
            .arg(&guard_script)
            .args(["contract-apply", "alice", "SELF_CONTROL", until_utc])
            .env("CHRONOS_GUARD_ROOT", root)
            .env("CHRONOS_TEST_NOW", "1000")
            .output()
            .expect("contract-apply failed to run");
        assert!(
            out.status.success(),
            "contract-apply failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(root.join("var/lib/chronos/contract/alice.state").is_file());
        assert!(root.join("etc/sudoers.d/zz-chronos-contract").is_file());
        assert!(group_members(root, "sudo").is_empty());
        assert!(group_members(root, "wheel").is_empty());
        (tmp, guard_script)
    }

    fn write_fake_vault_bin(root: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = root.join("fake_chronos_vault");
        std::fs::write(&path, format!("#!/usr/bin/env bash\n{body}\n")).unwrap();
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms).unwrap();
        path
    }

    fn assert_contract_maintained(root: &Path, ctx: &str) {
        assert!(
            root.join("var/lib/chronos/contract/alice.state").is_file(),
            "{ctx}: state file must remain"
        );
        assert!(
            root.join("etc/sudoers.d/zz-chronos-contract").is_file(),
            "{ctx}: sudoers contract must remain"
        );
        assert!(
            group_members(root, "sudo").is_empty(),
            "{ctx}: alice must NOT be restored to sudo"
        );
        assert!(
            group_members(root, "wheel").is_empty(),
            "{ctx}: alice must NOT be restored to wheel"
        );
    }

    fn assert_contract_restored(root: &Path, ctx: &str) {
        assert!(
            !root.join("var/lib/chronos/contract/alice.state").exists(),
            "{ctx}: state file must be removed on restore"
        );
        assert!(
            !root.join("etc/sudoers.d/zz-chronos-contract").exists(),
            "{ctx}: sudoers contract must be removed on restore"
        );
        assert_eq!(
            group_members(root, "sudo"),
            vec!["alice"],
            "{ctx}: alice must be restored to sudo"
        );
        assert_eq!(
            group_members(root, "wheel"),
            vec!["alice", "guardian"],
            "{ctx}: wheel members must be restored"
        );
    }

    #[test]
    fn contract_lost_l_a_fake_vault_error_keeps_contract() {
        let (tmp, guard_script) = setup_active_challenge_contract("cll_a", "0");
        let root = tmp.path();
        let fake_vault = write_fake_vault_bin(root, "echo 'busy' >&2\nexit 1");

        let out = Command::new("bash")
            .arg(&guard_script)
            .arg("contract-tick")
            .env("CHRONOS_GUARD_ROOT", root)
            .env("CHRONOS_VAULT_BIN", &fake_vault)
            .output()
            .unwrap();
        assert!(out.status.success());
        assert_contract_maintained(root, "(a) fake vault exit 1");

        let rel = Command::new("bash")
            .arg(&guard_script)
            .args(["contract-release", "alice", "anti-cheat"])
            .env("CHRONOS_GUARD_ROOT", root)
            .env("CHRONOS_VAULT_BIN", &fake_vault)
            .output()
            .unwrap();
        assert!(!rel.status.success(), "(a) contract-release must fail closed on vault error");
        assert_contract_maintained(root, "(a) after refused contract-release");
    }

    #[test]
    fn contract_lost_l_b_fake_vault_empty_output_keeps_contract() {
        let (tmp, guard_script) = setup_active_challenge_contract("cll_b", "0");
        let root = tmp.path();
        let fake_vault = write_fake_vault_bin(root, "exit 0");

        let out = Command::new("bash")
            .arg(&guard_script)
            .arg("contract-tick")
            .env("CHRONOS_GUARD_ROOT", root)
            .env("CHRONOS_VAULT_BIN", &fake_vault)
            .output()
            .unwrap();
        assert!(out.status.success());
        assert_contract_maintained(root, "(b) fake vault empty output");
    }

    #[test]
    fn contract_lost_l_c_valid_vault_inactive_restores_and_logs_reason() {
        let (tmp, guard_script) = setup_active_challenge_contract("cll_c", "0");
        let root = tmp.path();
        write_vault_state(root, "alice", "OFF", 0, 0);
        let fake_vault = write_fake_vault_bin(
            root,
            "printf 'anti_cheat_active=0\\nparental=0\\n'\nexit 0",
        );

        let out = Command::new("bash")
            .arg(&guard_script)
            .arg("contract-tick")
            .env("CHRONOS_GUARD_ROOT", root)
            .env("CHRONOS_VAULT_BIN", &fake_vault)
            .output()
            .unwrap();
        assert!(out.status.success());
        assert_contract_restored(root, "(c) valid anti_cheat_active=0");

        let tamper_log = std::fs::read_to_string(root.join("var/lib/chronos/vault/alice/tamper.log"))
            .expect("tamper.log must record restore decision");
        assert!(
            tamper_log.contains("contract_restored") && tamper_log.contains("anti_cheat"),
            "tamper.log must record restore kind and reason, got:\n{tamper_log}"
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("restaurado") && stderr.contains("anti_cheat"),
            "journal/stderr must record restore reason, got:\n{stderr}"
        );
    }

    #[test]
    fn contract_lost_l_d_corrupt_state_json_keeps_contract() {
        let (tmp, guard_script) = setup_active_challenge_contract("cll_d", "0");
        let root = tmp.path();
        std::fs::write(
            root.join("var/lib/chronos/vault/alice/state.json"),
            b"{corrupt-json-not-valid",
        )
        .unwrap();

        let out = Command::new("bash")
            .arg(&guard_script)
            .arg("contract-tick")
            .env("CHRONOS_GUARD_ROOT", root)
            .env("CHRONOS_TEST_NOW", "2000")
            .output()
            .unwrap();
        assert!(out.status.success());
        assert_contract_maintained(root, "(d) corrupt state.json");
    }

    #[test]
    fn contract_lost_l_e_missing_vault_keeps_contract() {
        let (tmp, guard_script) = setup_active_challenge_contract("cll_e", "0");
        let root = tmp.path();
        std::fs::remove_file(root.join("var/lib/chronos/vault/alice/state.json")).unwrap();

        // Even if the user-owned SQLite DB claims OFF, missing vault must keep the contract!
        let db_dir = root.join("home/alice/Documents");
        std::fs::create_dir_all(&db_dir).unwrap();
        let conn = rusqlite::Connection::open(db_dir.join("chronos.db")).unwrap();
        conn.execute(
            "CREATE TABLE app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO app_config (key, value) VALUES ('anti_cheat_mode', 'OFF')",
            [],
        )
        .unwrap();
        drop(conn);

        let out = Command::new("bash")
            .arg(&guard_script)
            .arg("contract-tick")
            .env("CHRONOS_GUARD_ROOT", root)
            .env("CHRONOS_TEST_NOW", "2000")
            .output()
            .unwrap();
        assert!(out.status.success());
        assert_contract_maintained(root, "(e) missing vault with OFF db");

        let rel = Command::new("bash")
            .arg(&guard_script)
            .args(["contract-release", "alice", "anti-cheat"])
            .env("CHRONOS_GUARD_ROOT", root)
            .env("CHRONOS_TEST_NOW", "2000")
            .output()
            .unwrap();
        assert!(!rel.status.success(), "(e) contract-release must refuse without vault");
        assert_contract_maintained(root, "(e) after refused contract-release");

        let lc = LinuxAdminContract::for_root(root.to_path_buf(), "alice").with_trusted_now(2000);
        assert!(
            lc.release(&ContractAuthorization::AntiCheatDisabled).is_err(),
            "(e) LinuxAdminContract::release must fail closed without vault"
        );
    }

    #[test]
    fn contract_lost_l_f_nuke_expired_by_trusted_clock_restores_and_logs() {
        let (tmp, guard_script) = setup_active_challenge_contract("cll_f", "2000");
        let root = tmp.path();
        write_vault_state(root, "alice", "NUKE", 2_000, 500);

        let early = Command::new("bash")
            .arg(&guard_script)
            .arg("contract-tick")
            .env("CHRONOS_GUARD_ROOT", root)
            .env("CHRONOS_TEST_WALL", "1499")
            .output()
            .unwrap();
        assert!(early.status.success());
        assert_contract_maintained(root, "(f) before trusted deadline");

        let expired = Command::new("bash")
            .arg(&guard_script)
            .arg("contract-tick")
            .env("CHRONOS_GUARD_ROOT", root)
            .env("CHRONOS_TEST_WALL", "1500")
            .output()
            .unwrap();
        assert!(expired.status.success());
        assert_contract_restored(root, "(f) at trusted deadline");

        let tamper_log = std::fs::read_to_string(root.join("var/lib/chronos/vault/alice/tamper.log"))
            .expect("tamper.log must record nuke expiry restore");
        assert!(
            tamper_log.contains("contract_restored") && tamper_log.contains("nuke_expired"),
            "tamper.log must mention nuke_expired, got:\n{tamper_log}"
        );
    }

    #[test]
    fn contract_lost_l_g_system_clock_ahead_without_trusted_clock_keeps_contract() {
        let (tmp, guard_script) = setup_active_challenge_contract("cll_g", "2000");
        let root = tmp.path();

        // Case 1: vault offset compensates for system clock jumped +1 day ahead (87500 - 86400 = 1100 < 2000).
        write_vault_state(root, "alice", "NUKE", 2_000, -86_400);
        let jumped = Command::new("bash")
            .arg(&guard_script)
            .arg("contract-tick")
            .env("CHRONOS_GUARD_ROOT", root)
            .env("CHRONOS_TEST_WALL", "87500")
            .output()
            .unwrap();
        assert!(jumped.status.success());
        assert_contract_maintained(root, "(g) wall jumped with negative vault offset");

        // Case 2: system clock ahead WITHOUT readable trusted clock (vault missing / corrupt).
        std::fs::remove_file(root.join("var/lib/chronos/vault/alice/state.json")).unwrap();
        let no_trusted = Command::new("bash")
            .arg(&guard_script)
            .arg("contract-tick")
            .env("CHRONOS_GUARD_ROOT", root)
            .env("CHRONOS_TEST_WALL", "87500")
            .output()
            .unwrap();
        assert!(no_trusted.status.success());
        assert_contract_maintained(root, "(g) wall jumped without trusted clock");
    }

    #[test]
    fn contract_lost_l_h_qal_dead_app_locked_db_and_occupied_4545_keeps_contract() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        let (tmp, guard_script) = setup_active_challenge_contract("cll_h", "0");
        let root = tmp.path();

        // Simulate qa-l scenario: port 4545 occupied by `python3 -m http.server`,
        // vault unavailable/failing, and DB locked during restore.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_srv = Arc::clone(&stop);
        let srv = std::thread::spawn(move || {
            while !stop_srv.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let mut buf = [0u8; 512];
                        let _ = stream.read(&mut buf);
                        let _ = stream.write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 19\r\n\r\n<html>http</html>\r\n",
                        );
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        let db_dir = root.join("home/alice/Documents");
        std::fs::create_dir_all(&db_dir).unwrap();
        let db_path = db_dir.join("chronos.db");
        {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            conn.execute(
                "CREATE TABLE app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO app_config (key, value) VALUES ('anti_cheat_mode', 'CHALLENGE')",
                [],
            )
            .unwrap();
        }
        // Hold an EXCLUSIVE lock on chronos.db so any reader fails with "database is locked".
        let lock_conn = rusqlite::Connection::open(&db_path).unwrap();
        lock_conn.execute_batch("BEGIN EXCLUSIVE;").unwrap();

        // Sub-case 1: vault absent + locked DB + fake HTTP server on status port.
        std::fs::remove_file(root.join("var/lib/chronos/vault/alice/state.json")).unwrap();
        let status_url = format!("http://127.0.0.1:{port}/api/status");
        let out1 = Command::new("bash")
            .arg(&guard_script)
            .arg("contract-tick")
            .env("CHRONOS_GUARD_ROOT", root)
            .env("CHRONOS_TEST_STATUS_URL", &status_url)
            .output()
            .unwrap();
        assert!(out1.status.success());
        assert_contract_maintained(root, "(h1) missing vault + locked DB + occupied port");

        // Sub-case 2: vault file exists + fake vault binary fails + occupied port.
        write_vault_state(root, "alice", "CHALLENGE", 0, 0);
        let fake_vault = write_fake_vault_bin(root, "exit 1");
        let out2 = Command::new("bash")
            .arg(&guard_script)
            .arg("contract-tick")
            .env("CHRONOS_GUARD_ROOT", root)
            .env("CHRONOS_VAULT_BIN", &fake_vault)
            .env("CHRONOS_TEST_STATUS_URL", &status_url)
            .output()
            .unwrap();
        assert!(out2.status.success());
        assert_contract_maintained(root, "(h2) failing vault + locked DB + occupied port");

        drop(lock_conn);
        stop.store(true, Ordering::Relaxed);
        let _ = srv.join();
    }
}
