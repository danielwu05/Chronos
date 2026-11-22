use std::sync::Mutex;

use rust_lib_chronos_app::{adult, api, db, vault};

static TEST_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn guest_mode_defaults_anti_cheat_migration_vault_and_backup() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db_file = std::env::temp_dir().join(format!("chronos_guest_mode_{}.db", std::process::id()));
    let _ = std::fs::remove_file(&db_file);
    db::init_db(db_file.to_str().unwrap()).expect("init temp db");

    // 1. Default & migration: existing block_private_browsing=1 starts block_guest_mode=true
    db::set_config("block_private_browsing", "1").unwrap();
    assert!(adult::private_browsing_blocked());
    assert!(adult::guest_mode_blocked());
    assert!(api::adult::get_guest_mode_block());

    // 2. Anti-cheat active refuses turning guest mode block OFF, allows turning it ON
    assert!(adult::set_guest_mode_blocked(false, true).is_err());
    assert!(adult::guest_mode_blocked());

    db::set_config("anti_cheat_mode", "CHALLENGE").unwrap();
    let fb_denied = api::adult::set_guest_mode_block(false);
    assert!(!fb_denied.success);
    assert!(adult::guest_mode_blocked());

    // Turning ON under anti-cheat is always allowed
    assert!(adult::set_guest_mode_blocked(true, true).is_ok());
    assert!(api::adult::set_guest_mode_block(true).success);

    // 3. With anti-cheat off, guest mode can be toggled independently of incognito
    db::set_config("anti_cheat_mode", "OFF").unwrap();
    let fb_off = api::adult::set_guest_mode_block(false);
    assert!(fb_off.success);
    assert!(!adult::guest_mode_blocked());
    assert!(adult::private_browsing_blocked(), "incognito must remain unaffected");

    // 4. Activating Anti-Burla automatically turns guest mode block ON (and leaves it ON after disable)
    rust_lib_chronos_app::engine::enable_anti_cheat("CHALLENGE", None).unwrap();
    assert!(adult::guest_mode_blocked(), "activating CHALLENGE anti-cheat must turn guest mode block ON");

    // With Anti-Burla active, turning guest mode block OFF is refused
    let fb_denied_ac = api::adult::set_guest_mode_block(false);
    assert!(!fb_denied_ac.success);
    assert!(adult::guest_mode_blocked());

    // Disabling Anti-Burla leaves guest mode block ON (nothing is reverted)
    rust_lib_chronos_app::engine::debug_disable_anti_cheat().unwrap();
    assert!(adult::guest_mode_blocked(), "disabling anti-cheat must leave guest mode block ON");

    // User can turn it OFF manually now that Anti-Burla is OFF
    let fb_manual_off = api::adult::set_guest_mode_block(false);
    assert!(fb_manual_off.success);
    assert!(!adult::guest_mode_blocked());

    // Activating NUKE also turns guest mode block ON automatically
    rust_lib_chronos_app::engine::enable_anti_cheat("NUKE", Some(3600)).unwrap();
    assert!(adult::guest_mode_blocked(), "activating NUKE anti-cheat must turn guest mode block ON");
    assert!(!api::adult::set_guest_mode_block(false).success);
    rust_lib_chronos_app::engine::debug_disable_anti_cheat().unwrap();
    assert!(adult::guest_mode_blocked(), "disabling nuke must leave guest mode block ON");

    // 5. Vault protects block_guest_mode against tampering under anti-cheat
    assert!(vault::PROTECTED_KEYS.contains(&"block_guest_mode"));
    let mut prev = vault::Snapshot::default();
    prev.config.insert("anti_cheat_mode".into(), "CHALLENGE".into());
    prev.config.insert("block_guest_mode".into(), "1".into());
    let mut next = prev.clone();
    next.config.insert("block_guest_mode".into(), "0".into());
    let violations = vault::diff_violations(&prev, &next, 1000);
    assert!(
        violations.iter().any(|v| v.contains("convidado")),
        "expected guest tamper violation, got: {violations:?}"
    );

    // 6. Backup allowlist includes block_guest_mode
    assert!(api::backup::CONFIG_ALLOWLIST.contains(&"block_guest_mode"));

    let _ = std::fs::remove_file(&db_file);
}
