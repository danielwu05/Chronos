#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::process::Command;

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn make_fake_vault(tag: &str, user: &str) -> TempDirGuard {
    let dir = std::env::temp_dir().join(format!(
        "chronos_l_file_04_{tag}_{}",
        std::process::id()
    ));
    let user_dir = dir.join(user);
    std::fs::create_dir_all(&user_dir).expect("create fake vault user dir");
    std::fs::write(
        user_dir.join("state.json"),
        r#"{"snapshot":{"config":{"anti_cheat_mode":"OFF","anti_cheat_nuke_until_utc":"0"}}}"#,
    )
    .expect("write fake state.json");
    TempDirGuard(dir)
}

#[test]
fn l_file_04_chronos_vault_release_ignores_env_and_debug_accepts() {
    let user = "l_file_04_fake_user";
    let vault_dir = make_fake_vault("bin", user);
    let out = Command::new(env!("CARGO_BIN_EXE_chronos_vault"))
        .args(["status", "--user", user])
        .env("CHRONOS_PROFILE", "dev")
        .env("CHRONOS_VAULT_DIR", &vault_dir.0)
        .env("CHRONOS_CLOUD_DIR", vault_dir.0.join("cloud"))
        .env("CHRONOS_GUARD_SOCKET", vault_dir.0.join("guard.sock"))
        .output()
        .expect("run chronos_vault");

    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);

    if cfg!(debug_assertions) {
        assert!(
            out.status.success(),
            "debug/dev chronos_vault should accept dev env override; stderr={stderr}"
        );
        assert!(
            stdout.contains("anti_cheat_active=0"),
            "debug/dev chronos_vault should read fake vault state; stdout={stdout}"
        );
    } else {
        assert!(
            !out.status.success(),
            "release chronos_vault must ignore fake vault env (not succeed for nonexistent /var/lib/chronos/vault/{user}); stdout={stdout}"
        );
        assert!(
            !stdout.contains("anti_cheat_active=0"),
            "release chronos_vault must never read fake vault state; stdout={stdout}"
        );
        assert!(
            stderr.contains("ignoring CHRONOS_VAULT_DIR in release profile"),
            "release chronos_vault should log ignored override; stderr={stderr}"
        );
    }
}

#[test]
fn l_file_04_system_bundle_and_root_lock_release_while_dev_daemon_works() {
    use rust_lib_chronos_app::profile::{resolve_is_dev_for, should_lock_release_for};
    use rust_lib_chronos_app::vault::{cloud_dir_for, guard_socket_path_for, vault_root_for};

    // Guard/bundle binaries in /usr/local/lib/chronos and root (euid 0) ignore CHRONOS_PROFILE=dev
    for (euid, exe) in [
        (Some(1000), "/usr/local/lib/chronos/chronos_vault"),
        (Some(1000), "/usr/local/lib/chronos/bundle/chronos_proxy"),
        (Some(1000), "/usr/local/lib/chronos/bundle/chronos_app"),
        (Some(0), "/tmp/copied_vault"),
    ] {
        let locked = should_lock_release_for(false, euid, Some(Path::new(exe)));
        assert!(locked, "must lock release for euid={euid:?} exe={exe}");
        let is_dev = resolve_is_dev_for(0, locked, Some("dev"));
        assert!(!is_dev, "must ignore CHRONOS_PROFILE=dev for {exe}");
        assert_eq!(
            vault_root_for(is_dev, false, Some("/tmp/fake_vault".into())),
            PathBuf::from("/var/lib/chronos/vault")
        );
        assert_eq!(
            cloud_dir_for(is_dev, false, Some("/tmp/fake_cloud".into()), Some("/tmp/fake_vault".into())),
            PathBuf::from("/var/lib/chronos/cloud")
        );
        assert_eq!(
            guard_socket_path_for(is_dev, false, Some("/tmp/fake.sock".into()), Some("/tmp/fake_vault".into())),
            PathBuf::from("/run/chronos/guard.sock")
        );
    }

    // Dev daemon (~/.local/share/chronos-dev/bin/chronos_proxy), even if compiled in --release,
    // is NOT locked and continues honoring CHRONOS_PROFILE=dev.
    let dev_daemon = Path::new("/home/tester/.local/share/chronos-dev/bin/chronos_proxy");
    let locked_dev = should_lock_release_for(false, Some(1000), Some(dev_daemon));
    assert!(!locked_dev);
    assert!(resolve_is_dev_for(0, locked_dev, Some("dev")));
}
