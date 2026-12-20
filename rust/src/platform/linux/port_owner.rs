use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};

use crate::api_port_guard::PortOwner;

fn parse_proc_net_tcp_entry(line: &str, target_port: u16, is_v6: bool) -> Option<(u8, u32, u64)> {
    let cols: Vec<&str> = line.split_whitespace().collect();
    if cols.len() < 10 || !cols[0].ends_with(':') {
        return None;
    }
    let (ip_hex, port_hex) = cols[1].split_once(':')?;
    let port = u16::from_str_radix(port_hex, 16).ok()?;
    if port != target_port {
        return None;
    }

    let addr_matches = if !is_v6 {
        if ip_hex.len() != 8 {
            return None;
        }
        let raw = u32::from_str_radix(ip_hex, 16).ok()?;
        let ip = Ipv4Addr::from(raw.to_ne_bytes());
        ip.is_loopback() || ip.is_unspecified()
    } else {
        if ip_hex.len() != 32 {
            return None;
        }
        let mut bytes = [0u8; 16];
        for (i, chunk) in bytes.chunks_exact_mut(4).enumerate() {
            let word = u32::from_str_radix(&ip_hex[i * 8..(i + 1) * 8], 16).ok()?;
            chunk.copy_from_slice(&word.to_ne_bytes());
        }
        let ip = Ipv6Addr::from(bytes);
        ip.is_loopback()
            || ip.is_unspecified()
            || ip
                .to_ipv4_mapped()
                .is_some_and(|v4| v4.is_loopback() || v4.is_unspecified())
    };
    if !addr_matches {
        return None;
    }

    let state = u8::from_str_radix(cols[3], 16).ok()?;
    let uid = cols[7].parse::<u32>().ok()?;
    let inode = cols[9].parse::<u64>().ok()?;
    if inode == 0 {
        return None;
    }
    Some((state, uid, inode))
}

fn find_matching_socket_in_text(text: &str, target_port: u16, is_v6: bool) -> Option<(u32, u64)> {
    let mut fallback: Option<(u32, u64)> = None;
    for line in text.lines() {
        let Some((state, uid, inode)) = parse_proc_net_tcp_entry(line, target_port, is_v6) else {
            continue;
        };
        if state == 0x0A {
            return Some((uid, inode));
        }
        if fallback.is_none() {
            fallback = Some((uid, inode));
        }
    }
    fallback
}

fn read_process_name(proc_dir: &Path, exe: Option<&Path>) -> Option<String> {
    if let Ok(comm) = std::fs::read_to_string(proc_dir.join("comm")) {
        let trimmed = comm.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    if let Some(exe_path) = exe {
        if let Some(name) = exe_path.file_name().and_then(|s| s.to_str()) {
            let trimmed = name.strip_suffix(" (deleted)").unwrap_or(name).trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn find_pid_for_socket_inode(
    proc_root: &Path,
    inode: u64,
) -> Option<(u32, Option<String>, Option<PathBuf>)> {
    let target = format!("socket:[{inode}]");
    let entries = std::fs::read_dir(proc_root).ok()?;
    for entry in entries.flatten() {
        let Some(pid_str) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };
        let proc_dir = entry.path();
        let Ok(fds) = std::fs::read_dir(proc_dir.join("fd")) else {
            continue;
        };
        for fd_entry in fds.flatten() {
            if let Ok(link) = std::fs::read_link(fd_entry.path()) {
                if link.to_string_lossy() == target {
                    let exe = std::fs::read_link(proc_dir.join("exe")).ok();
                    let name = read_process_name(&proc_dir, exe.as_deref());
                    return Some((pid, name, exe));
                }
            }
        }
    }
    None
}

pub(crate) fn find_port_owner_with_proc_root(proc_root: &Path, port: u16) -> Option<PortOwner> {
    let found = std::fs::read_to_string(proc_root.join("net/tcp"))
        .ok()
        .and_then(|txt| find_matching_socket_in_text(&txt, port, false))
        .or_else(|| {
            std::fs::read_to_string(proc_root.join("net/tcp6"))
                .ok()
                .and_then(|txt| find_matching_socket_in_text(&txt, port, true))
        })?;

    let (uid, inode) = found;
    let (pid, name, exe) = match find_pid_for_socket_inode(proc_root, inode) {
        Some((pid, name, exe)) => (Some(pid), name, exe),
        None => (None, None, None),
    };
    Some(PortOwner {
        pid,
        name,
        uid: Some(uid),
        inode,
        exe,
    })
}

/// Best-effort lookup of the process owning loopback/wildcard TCP `port` via `/proc/net/tcp{,6}`.
pub fn find_tcp_port_owner(port: u16) -> Option<PortOwner> {
    find_port_owner_with_proc_root(Path::new("/proc"), port)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn parse_proc_net_tcp_finds_listening_inode_for_loopback_and_any() {
        let sample = "\
  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:11C1 00000000:0000 06 00000000:00000000 00:00000000 00000000  1000        0 0 1 00000000 100 0 0 10 0
   1: 0100007F:11C1 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 987654 1 00000000 100 0 0 10 0
   2: 00000000:15A9 00000000:0000 0A 00000000:00000000 00:00000000 00000000   999        0 555111 1 00000000 100 0 0 10 0
";
        assert_eq!(find_matching_socket_in_text(sample, 4545, false), Some((1000, 987654)));
        assert_eq!(find_matching_socket_in_text(sample, 5545, false), Some((999, 555111)));
        assert_eq!(find_matching_socket_in_text(sample, 4546, false), None);
    }

    #[test]
    fn find_owner_in_proc_resolves_pid_and_name_for_socket_inode() {
        let root = std::env::temp_dir().join(format!("chronos_proc_mock_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("net")).unwrap();
        std::fs::create_dir_all(root.join("4242/fd")).unwrap();

        let tcp_txt = "\
  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:11C1 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 987654 1 00000000 100 0 0 10 0
";
        std::fs::write(root.join("net/tcp"), tcp_txt).unwrap();
        std::fs::write(root.join("4242/comm"), "python3\n").unwrap();
        std::os::unix::fs::symlink("socket:[987654]", root.join("4242/fd/3")).unwrap();

        let owner = find_port_owner_with_proc_root(&root, 4545).expect("must resolve owner");
        assert_eq!(owner.pid, Some(4242));
        assert_eq!(owner.name.as_deref(), Some("python3"));
        assert_eq!(owner.uid, Some(1000));
        assert_eq!(owner.inode, 987654);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn live_loopback_listener_resolves_current_pid_via_proc_net_tcp() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let owner = find_tcp_port_owner(port).expect("must find live listener in /proc/net/tcp");
        assert_eq!(owner.pid, Some(std::process::id()));
        assert!(owner.name.as_deref().is_some_and(|n| !n.is_empty()));
        drop(listener);
    }
}
