use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::Connection;

use super::*;
use super::merge::{
    capture_local_outbox, copy_rule_to_device, list_other_device_rules,
    migrate_rule_device_scopes, remove_device_from_rule_scope,
};
use super::reserve::refresh_reserve_caps;

static SEQ_M2: AtomicU64 = AtomicU64::new(1);

fn temp_path(prefix: &str, ext: &str) -> PathBuf {
    let n = SEQ_M2.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "chronos_m2_{prefix}_{}_{n}.{ext}",
        std::process::id()
    ))
}

fn open_legacy_db_without_scope_col() -> (Connection, PathBuf) {
    let path = temp_path("legacy", "sqlite");
    let _ = std::fs::remove_file(&path);
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         CREATE TABLE IF NOT EXISTS app_config (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL,
            updated_at_utc INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS rules (
            entity_id TEXT PRIMARY KEY,
            display_name TEXT NOT NULL,
            daily_quota_seconds INTEGER NOT NULL,
            is_blocked_completely INTEGER NOT NULL DEFAULT 0,
            mode TEXT NOT NULL,
            ratchet_locked_until_utc INTEGER,
            updated_at_utc INTEGER NOT NULL,
            target_type TEXT NOT NULL DEFAULT 'APP',
            pattern TEXT,
            weekend_quota_seconds INTEGER,
            schedule_json TEXT,
            reason TEXT,
            icon TEXT
         );
         CREATE TABLE IF NOT EXISTS usage_intervals (
            interval_id TEXT PRIMARY KEY,
            entity_id TEXT NOT NULL,
            device_id TEXT NOT NULL,
            started_at_utc INTEGER NOT NULL,
            ended_at_utc INTEGER NOT NULL,
            synced INTEGER NOT NULL DEFAULT 0,
            FOREIGN KEY (entity_id) REFERENCES rules (entity_id)
         );",
    )
    .unwrap();
    (conn, path)
}

fn open_m2_db(device_id: &str, app_mode: &str, role: &str) -> (Connection, PathBuf) {
    let (conn, path) = open_legacy_db_without_scope_col();
    crate::db::migrate_sync_tables(&conn).unwrap();
    set_cfg(&conn, "device_id", device_id);
    set_cfg(&conn, "app_mode", app_mode);
    set_cfg(&conn, "device_role", role);
    (conn, path)
}

fn set_cfg(conn: &Connection, key: &str, value: &str) {
    conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, 0)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        rusqlite::params![key, value],
    )
    .unwrap();
}

fn sample_m2_rule(entity_id: &str, quota: i64, updated_at: i64, scope: Vec<&str>) -> RuleSnapshot {
    RuleSnapshot {
        entity_id: entity_id.to_string(),
        display_name: entity_id.to_string(),
        daily_quota_seconds: quota,
        is_blocked_completely: false,
        mode: "SELF_CONTROL".to_string(),
        ratchet_locked_until_utc: None,
        updated_at_utc: updated_at,
        target_type: "SITE".to_string(),
        pattern: Some(entity_id.to_string()),
        weekend_quota_seconds: None,
        schedule_json: None,
        reason: None,
        icon: None,
        device_scope: Some(scope.into_iter().map(str::to_string).collect()),
        scope_seen: BTreeMap::new(),
    }
}

fn sync_step(
    sender_conn: &Connection,
    sender_keys: &DeviceKeys,
    sender_id: &str,
    receiver_conn: &Connection,
    now_utc: i64,
) -> ApplyReport {
    capture_local_outbox(sender_conn, sender_keys, sender_id, now_utc).unwrap();
    let (head, _) = remote_journal_head(receiver_conn, sender_id).unwrap();
    let Some(batch) = export_local_batch(sender_conn, sender_id, head + 1, 1).unwrap() else {
        return ApplyReport::default();
    };
    apply_remote_batch(receiver_conn, &batch, now_utc).unwrap()
}

// 1. Regra existente em aparelho COM pares -> device_scope = todos do grupo; SEM pares -> só ele.
#[test]
fn m2_01_migration_existing_rules_with_and_without_peers() {
    let keys_b = DeviceKeys::generate().unwrap();
    let keys_c = DeviceKeys::generate().unwrap();

    // Aparelho COM pares
    let (conn_with_peers, path_a) = open_legacy_db_without_scope_col();
    set_cfg(&conn_with_peers, "device_id", "DEV-A");
    conn_with_peers
        .execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern)
             VALUES ('yt', 'YouTube', 1800, 'SELF_CONTROL', 100, 'SITE', 'youtube.com')",
            [],
        )
        .unwrap();
    crate::db::migrate_sync_tables(&conn_with_peers).unwrap();
    // Simula pares existentes no momento da migração (antes de migrar escopos).
    // Primeiro limpa device_scope_json para simular banco antigo que já tinha pares.
    register_paired_device(&conn_with_peers, "DEV-B", "Celular", "PEER", &keys_b.public_keys(), 10).unwrap();
    register_paired_device(&conn_with_peers, "DEV-C", "Notebook", "PEER", &keys_c.public_keys(), 11).unwrap();
    conn_with_peers.execute("UPDATE rules SET device_scope_json = NULL", []).unwrap();
    migrate_rule_device_scopes(&conn_with_peers).unwrap();

    let snap_with_peers = load_rule_snapshot(&conn_with_peers, "yt").unwrap().unwrap();
    let scope_with_peers = snap_with_peers.device_scope.expect("migração deve preencher device_scope");
    assert!(scope_with_peers.contains(&"DEV-A".to_string()));
    assert!(scope_with_peers.contains(&"DEV-B".to_string()));
    assert!(scope_with_peers.contains(&"DEV-C".to_string()));
    assert_eq!(scope_with_peers.len(), 3);

    // Aparelho SEM pares
    let (conn_solo, path_solo) = open_legacy_db_without_scope_col();
    set_cfg(&conn_solo, "device_id", "DEV-SOLO");
    conn_solo
        .execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern)
             VALUES ('reddit', 'Reddit', 900, 'SELF_CONTROL', 100, 'SITE', 'reddit.com')",
            [],
        )
        .unwrap();
    crate::db::migrate_sync_tables(&conn_solo).unwrap();
    let snap_solo = load_rule_snapshot(&conn_solo, "reddit").unwrap().unwrap();
    assert_eq!(snap_solo.device_scope, Some(vec!["DEV-SOLO".to_string()]));

    drop(conn_with_peers);
    drop(conn_solo);
    let _ = std::fs::remove_file(path_a);
    let _ = std::fs::remove_file(path_solo);
}

// 2. Migração rodada 2x -> idempotente; banco antigo sem a coluna abre sem erro.
#[test]
fn m2_02_migration_idempotent_and_old_db_without_column_opens() {
    let keys_b = DeviceKeys::generate().unwrap();
    let (conn, path) = open_legacy_db_without_scope_col();
    set_cfg(&conn, "device_id", "DEV-A");
    conn.execute(
        "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern)
         VALUES ('social', 'Social', 1200, 'SELF_CONTROL', 100, 'SITE', 'instagram.com')",
        [],
    )
    .unwrap();

    // Banco antigo sem a coluna abre/lê sem erro antes mesmo de migrar.
    let before_mig = load_rule_snapshot(&conn, "social").unwrap().unwrap();
    assert_eq!(before_mig.device_scope, None);

    // Primeira migração
    crate::db::migrate_sync_tables(&conn).unwrap();
    let after_first = load_rule_snapshot(&conn, "social").unwrap().unwrap();
    assert_eq!(after_first.device_scope, Some(vec!["DEV-A".to_string()]));

    // Mesmo se entrar um par depois, rodar migração 2x não muda o escopo já migrado.
    register_paired_device(&conn, "DEV-B", "Celular", "PEER", &keys_b.public_keys(), 200).unwrap();
    crate::db::migrate_sync_tables(&conn).unwrap();
    let changed = migrate_rule_device_scopes(&conn).unwrap();
    assert_eq!(changed, 0);
    let after_second = load_rule_snapshot(&conn, "social").unwrap().unwrap();
    assert_eq!(after_second.device_scope, after_first.device_scope);

    drop(conn);
    let _ = std::fs::remove_file(path);
}

// 3. Regra criada agora em A -> vale em A, não em B; B enxerga a regra (para poder copiar).
#[test]
fn m2_03_new_rule_applies_on_origin_not_on_peer_and_peer_sees_it() {
    let keys_a = DeviceKeys::generate().unwrap();
    let keys_b = DeviceKeys::generate().unwrap();
    let (conn_a, path_a) = open_m2_db("DEV-A", "SELF_CONTROL", "NONE");
    let (conn_b, path_b) = open_m2_db("DEV-B", "SELF_CONTROL", "NONE");
    register_paired_device(&conn_a, "DEV-B", "Celular", "PEER", &keys_b.public_keys(), 10).unwrap();
    register_paired_device(&conn_b, "DEV-A", "PC", "PEER", &keys_a.public_keys(), 10).unwrap();

    let now = 1_800_000_000i64;
    crate::engine::save_rule_on_conn(
        &conn_a,
        "youtube.com",
        "YouTube",
        1800,
        "SELF_CONTROL",
        "SITE",
        "youtube.com",
        None,
        None,
        now,
    )
    .unwrap();

    // Em A: vale na hora e tem só DEV-A no escopo
    let snap_a = load_rule_snapshot(&conn_a, "youtube.com").unwrap().unwrap();
    assert_eq!(snap_a.device_scope, Some(vec!["DEV-A".to_string()]));
    assert!(crate::engine::get_all_rules_on_conn(&conn_a).iter().any(|r| r.entity_id == "youtube.com"));
    assert!(crate::engine::get_all_site_rules_status_on_conn(&conn_a, now).iter().any(|r| r.entity_id == "youtube.com"));
    assert_eq!(crate::engine::evaluate_foreground_on_conn(&conn_a, "youtube.com", now).matched_entity_id.as_deref(), Some("youtube.com"));

    // Sincroniza A -> B
    sync_step(&conn_a, &keys_a, "DEV-A", &conn_b, now + 1);

    // Em B: NÃO vale (nem aparece como regra ativa, nem bloqueia/conta), mas B enxerga para copiar.
    assert!(!crate::engine::get_all_rules_on_conn(&conn_b).iter().any(|r| r.entity_id == "youtube.com"));
    assert!(!crate::engine::get_all_site_rules_status_on_conn(&conn_b, now + 2).iter().any(|r| r.entity_id == "youtube.com"));
    assert_eq!(crate::engine::evaluate_foreground_on_conn(&conn_b, "youtube.com", now + 2).matched_entity_id, None);

    let remote_for_b = list_other_device_rules(&conn_b).unwrap();
    let seen = remote_for_b
        .iter()
        .find(|r| r.source_device_id == "DEV-A" && r.entity_id == "youtube.com")
        .expect("B precisa enxergar a regra de A para poder copiar");
    assert!(!seen.already_on_this_device);
    assert_eq!(seen.daily_quota_seconds, 1800);

    drop(conn_a);
    drop(conn_b);
    let _ = std::fs::remove_file(path_a);
    let _ = std::fs::remove_file(path_b);
}

// 4. B copia -> passa a valer em B na hora; copiar de novo não duplica nada.
#[test]
fn m2_04_copy_rule_applies_immediately_and_duplicate_copy_is_idempotent() {
    let keys_a = DeviceKeys::generate().unwrap();
    let keys_b = DeviceKeys::generate().unwrap();
    let (conn_a, path_a) = open_m2_db("DEV-A", "SELF_CONTROL", "NONE");
    let (conn_b, path_b) = open_m2_db("DEV-B", "SELF_CONTROL", "NONE");
    register_paired_device(&conn_a, "DEV-B", "Celular", "PEER", &keys_b.public_keys(), 10).unwrap();
    register_paired_device(&conn_b, "DEV-A", "PC", "PEER", &keys_a.public_keys(), 10).unwrap();

    let now = 1_800_000_000i64;
    crate::engine::save_rule_on_conn(
        &conn_a,
        "tiktok.com",
        "TikTok",
        900,
        "SELF_CONTROL",
        "SITE",
        "tiktok.com",
        None,
        None,
        now,
    )
    .unwrap();
    sync_step(&conn_a, &keys_a, "DEV-A", &conn_b, now + 1);

    let first = copy_rule_to_device(&conn_b, &keys_b, "DEV-A", "tiktok.com", "DEV-B", now + 2).unwrap();
    assert!(first.applied);
    assert!(!first.already_present);
    assert_eq!(first.scope, vec!["DEV-A".to_string(), "DEV-B".to_string()]);

    // Passa a valer em B na hora
    assert!(crate::engine::get_all_rules_on_conn(&conn_b).iter().any(|r| r.entity_id == "tiktok.com"));
    assert_eq!(
        crate::engine::evaluate_foreground_on_conn(&conn_b, "tiktok.com", now + 2)
            .matched_entity_id
            .as_deref(),
        Some("tiktok.com")
    );
    let other_after = list_other_device_rules(&conn_b).unwrap();
    assert!(other_after.iter().find(|r| r.entity_id == "tiktok.com").unwrap().already_on_this_device);

    // Copiar de novo não duplica nada
    let second = copy_rule_to_device(&conn_b, &keys_b, "DEV-A", "tiktok.com", "DEV-B", now + 3).unwrap();
    assert!(second.already_present);
    assert_eq!(second.scope, vec!["DEV-A".to_string(), "DEV-B".to_string()]);
    let count: i64 = conn_b
        .query_row("SELECT COUNT(*) FROM rules WHERE entity_id = 'tiktok.com'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 1);

    // Volta para A na próxima sincronização
    sync_step(&conn_b, &keys_b, "DEV-B", &conn_a, now + 4);
    let snap_a = load_rule_snapshot(&conn_a, "tiktok.com").unwrap().unwrap();
    assert_eq!(snap_a.device_scope, Some(vec!["DEV-A".to_string(), "DEV-B".to_string()]));

    drop(conn_a);
    drop(conn_b);
    let _ = std::fs::remove_file(path_a);
    let _ = std::fs::remove_file(path_b);
}

// 5. B já tem regra própria com o mesmo entity_id -> fica a mais rígida (menor cota / bloqueio vence) e o usuário é avisado; nunca afrouxa a regra local.
#[test]
fn m2_05_copy_when_peer_already_has_same_entity_id_keeps_stricter_and_warns() {
    let keys_a = DeviceKeys::generate().unwrap();
    let keys_b = DeviceKeys::generate().unwrap();
    let (conn_a, path_a) = open_m2_db("DEV-A", "SELF_CONTROL", "NONE");
    let (conn_b, path_b) = open_m2_db("DEV-B", "SELF_CONTROL", "NONE");
    register_paired_device(&conn_a, "DEV-B", "Celular", "PEER", &keys_b.public_keys(), 10).unwrap();
    register_paired_device(&conn_b, "DEV-A", "PC", "PEER", &keys_a.public_keys(), 10).unwrap();

    let now = 1_800_000_000i64;
    // Caso A: B é mais rígido (1800s) que A (3600s) -> mantém 1800s (nunca afrouxa!)
    crate::engine::save_rule_on_conn(&conn_a, "social", "Social A", 3600, "SELF_CONTROL", "SITE", "instagram.com", None, None, now).unwrap();
    crate::engine::save_rule_on_conn(&conn_b, "social", "Social B", 1800, "SELF_CONTROL", "SITE", "instagram.com", None, None, now).unwrap();

    // Caso B: A é mais rígido (900s) que B (3600s) -> aperta para 900s
    crate::engine::save_rule_on_conn(&conn_a, "gaming", "Jogos A", 900, "SELF_CONTROL", "SITE", "twitch.tv", None, None, now).unwrap();
    crate::engine::save_rule_on_conn(&conn_b, "gaming", "Jogos B", 3600, "SELF_CONTROL", "SITE", "twitch.tv", None, None, now).unwrap();

    // Caso C: A tem bloqueio total, B tem cota 1800s -> bloqueio vence
    crate::engine::save_rule_on_conn(&conn_a, "stream", "Stream A", 1800, "SELF_CONTROL", "SITE", "netflix.com", None, None, now).unwrap();
    conn_a.execute("UPDATE rules SET is_blocked_completely = 1 WHERE entity_id = 'stream'", []).unwrap();
    crate::engine::save_rule_on_conn(&conn_b, "stream", "Stream B", 1800, "SELF_CONTROL", "SITE", "netflix.com", None, None, now).unwrap();

    // Sincroniza A -> B: enquanto B não copiar, regras locais de B não são sobrescritas!
    sync_step(&conn_a, &keys_a, "DEV-A", &conn_b, now + 1);
    assert_eq!(load_rule_snapshot(&conn_b, "social").unwrap().unwrap().daily_quota_seconds, 1800);
    assert_eq!(load_rule_snapshot(&conn_b, "gaming").unwrap().unwrap().daily_quota_seconds, 3600);
    assert!(!load_rule_snapshot(&conn_b, "stream").unwrap().unwrap().is_blocked_completely);

    // B copia cada uma
    let out_social = copy_rule_to_device(&conn_b, &keys_b, "DEV-A", "social", "DEV-B", now + 2).unwrap();
    assert!(out_social.conflict_merged);
    assert!(out_social.warning.is_some(), "usuário precisa ser avisado da mescla");
    assert_eq!(load_rule_snapshot(&conn_b, "social").unwrap().unwrap().daily_quota_seconds, 1800);

    let out_gaming = copy_rule_to_device(&conn_b, &keys_b, "DEV-A", "gaming", "DEV-B", now + 3).unwrap();
    assert!(out_gaming.conflict_merged);
    assert!(out_gaming.warning.is_some());
    assert_eq!(load_rule_snapshot(&conn_b, "gaming").unwrap().unwrap().daily_quota_seconds, 900);

    let out_stream = copy_rule_to_device(&conn_b, &keys_b, "DEV-A", "stream", "DEV-B", now + 4).unwrap();
    assert!(out_stream.conflict_merged);
    assert!(out_stream.warning.is_some());
    assert!(load_rule_snapshot(&conn_b, "stream").unwrap().unwrap().is_blocked_completely);

    drop(conn_a);
    drop(conn_b);
    let _ = std::fs::remove_file(path_a);
    let _ = std::fs::remove_file(path_b);
}

// 6. Tirar B da lista: Anti-Burla ligado -> recusado; regra do responsável no filho -> recusado; sem nada disso -> aceito.
#[test]
fn m2_06_remove_device_from_scope_respects_anti_cheat_guardian_and_allows_normal() {
    let keys_a = DeviceKeys::generate().unwrap();
    let keys_b = DeviceKeys::generate().unwrap();
    let (conn_b, path_b) = open_m2_db("DEV-B", "SELF_CONTROL", "NONE");
    register_paired_device(&conn_b, "DEV-A", "PC", "PEER", &keys_a.public_keys(), 10).unwrap();

    let now = 1_800_000_000i64;
    let base = sample_m2_rule("yt", 1800, now, vec!["DEV-A", "DEV-B"]);
    let (conn_a, path_a) = open_m2_db("DEV-A", "SELF_CONTROL", "NONE");
    register_paired_device(&conn_a, "DEV-B", "Celular", "PEER", &keys_b.public_keys(), 10).unwrap();
    append_local_entry(&conn_a, &keys_a, "DEV-A", now, false, JournalPayload::RuleUpsert { rule: base.clone() }).unwrap();
    let batch1 = export_local_batch(&conn_a, "DEV-A", 1, 1).unwrap().unwrap();
    apply_remote_batch(&conn_b, &batch1, now + 1).unwrap();

    // 1) Anti-Burla ligado localmente -> recusado
    set_cfg(&conn_b, "anti_cheat_mode", "CHALLENGE");
    assert!(matches!(
        remove_device_from_rule_scope(&conn_b, &keys_b, "yt", "DEV-B", now + 2),
        Err(SyncError::LooseningRejected { .. })
    ));
    assert!(load_rule_snapshot(&conn_b, "yt").unwrap().unwrap().device_scope.unwrap().contains(&"DEV-B".to_string()));

    // Lote remoto tentando tirar B enquanto Anti-Burla ligado -> também recusado
    let mut drop_b = base.clone();
    drop_b.device_scope = Some(vec!["DEV-A".to_string()]);
    drop_b.updated_at_utc = now + 3;
    append_local_entry(&conn_a, &keys_a, "DEV-A", now + 3, false, JournalPayload::RuleUpsert { rule: drop_b.clone() }).unwrap();
    let batch2 = export_local_batch(&conn_a, "DEV-A", 2, 1).unwrap().unwrap();
    let rep_ac = apply_remote_batch(&conn_b, &batch2, now + 4).unwrap();
    assert_eq!(rep_ac.rules_rejected, 1);
    assert!(load_rule_snapshot(&conn_b, "yt").unwrap().unwrap().device_scope.unwrap().contains(&"DEV-B".to_string()));
    set_cfg(&conn_b, "anti_cheat_mode", "OFF");

    // 2) Regra do responsável no filho -> recusado
    set_cfg(&conn_b, "app_mode", "PARENTAL");
    set_cfg(&conn_b, "device_role", "CHILD");
    conn_b.execute("UPDATE rules SET guardian_managed = 1 WHERE entity_id = 'yt'", []).unwrap();
    assert!(matches!(
        remove_device_from_rule_scope(&conn_b, &keys_b, "yt", "DEV-B", now + 5),
        Err(SyncError::LooseningRejected { .. })
    ));
    set_cfg(&conn_b, "app_mode", "SELF_CONTROL");
    set_cfg(&conn_b, "device_role", "NONE");
    conn_b.execute("UPDATE rules SET guardian_managed = 0 WHERE entity_id = 'yt'", []).unwrap();

    // 3) Sem Anti-Burla e sem regra do responsável -> aceito!
    let removed = remove_device_from_rule_scope(&conn_b, &keys_b, "yt", "DEV-B", now + 6).unwrap();
    assert!(removed);
    let after = load_rule_snapshot(&conn_b, "yt").unwrap().unwrap();
    assert_eq!(after.device_scope, Some(vec!["DEV-A".to_string()]));
    assert!(!crate::engine::get_all_rules_on_conn(&conn_b).iter().any(|r| r.entity_id == "yt"));

    drop(conn_a);
    drop(conn_b);
    let _ = std::fs::remove_file(path_a);
    let _ = std::fs::remove_file(path_b);
}

// 7. Edições simultâneas: A+C e B+D -> {C,D}; A+C e B-C -> C fica, independente da ordem.
#[test]
fn m2_07_concurrent_scope_edits_converge_independently_of_batch_order() {
    let keys_a = DeviceKeys::generate().unwrap();
    let keys_b = DeviceKeys::generate().unwrap();
    let keys_c = DeviceKeys::generate().unwrap();
    let keys_d = DeviceKeys::generate().unwrap();

    let (conn_a, path_a) = open_m2_db("DEV-A", "SELF_CONTROL", "NONE");
    let (conn_b, path_b) = open_m2_db("DEV-B", "SELF_CONTROL", "NONE");
    let (conn_x1, path_x1) = open_m2_db("DEV-X1", "SELF_CONTROL", "NONE");
    let (conn_x2, path_x2) = open_m2_db("DEV-X2", "SELF_CONTROL", "NONE");

    for c in [&conn_x1, &conn_x2] {
        register_paired_device(c, "DEV-A", "A", "PEER", &keys_a.public_keys(), 1).unwrap();
        register_paired_device(c, "DEV-B", "B", "PEER", &keys_b.public_keys(), 1).unwrap();
        register_paired_device(c, "DEV-C", "C", "PEER", &keys_c.public_keys(), 1).unwrap();
        register_paired_device(c, "DEV-D", "D", "PEER", &keys_d.public_keys(), 1).unwrap();
    }
    register_paired_device(&conn_a, "DEV-B", "B", "PEER", &keys_b.public_keys(), 1).unwrap();
    register_paired_device(&conn_b, "DEV-A", "A", "PEER", &keys_a.public_keys(), 1).unwrap();

    let now = 1_800_000_000i64;
    // Parte 7a: base [A, B] -> A acrescenta C enquanto B acrescenta D
    let base_ab = sample_m2_rule("r1", 1800, now, vec!["DEV-A", "DEV-B"]);
    append_local_entry(&conn_a, &keys_a, "DEV-A", now, false, JournalPayload::RuleUpsert { rule: base_ab.clone() }).unwrap();
    let batch_init = export_local_batch(&conn_a, "DEV-A", 1, 1).unwrap().unwrap();
    apply_remote_batch(&conn_b, &batch_init, now + 1).unwrap();
    apply_remote_batch(&conn_x1, &batch_init, now + 1).unwrap();
    apply_remote_batch(&conn_x2, &batch_init, now + 1).unwrap();

    let mut a_adds_c = base_ab.clone();
    a_adds_c.device_scope = Some(vec!["DEV-A".into(), "DEV-B".into(), "DEV-C".into()]);
    a_adds_c.updated_at_utc = now + 10;
    append_local_entry(&conn_a, &keys_a, "DEV-A", now + 10, false, JournalPayload::RuleUpsert { rule: a_adds_c }).unwrap();
    let batch_a = export_local_batch(&conn_a, "DEV-A", 2, 1).unwrap().unwrap();

    let mut b_adds_d = base_ab.clone();
    b_adds_d.device_scope = Some(vec!["DEV-A".into(), "DEV-B".into(), "DEV-D".into()]);
    b_adds_d.updated_at_utc = now + 11;
    append_local_entry(&conn_b, &keys_b, "DEV-B", now + 11, false, JournalPayload::RuleUpsert { rule: b_adds_d }).unwrap();
    let batch_b = export_local_batch(&conn_b, "DEV-B", 1, 1).unwrap().unwrap();

    // Ordem 1: A depois B
    apply_remote_batch(&conn_x1, &batch_a, now + 20).unwrap();
    apply_remote_batch(&conn_x1, &batch_b, now + 20).unwrap();
    // Ordem 2: B depois A
    apply_remote_batch(&conn_x2, &batch_b, now + 20).unwrap();
    apply_remote_batch(&conn_x2, &batch_a, now + 20).unwrap();

    for c in [&conn_x1, &conn_x2] {
        let mut s = load_rule_snapshot(c, "r1").unwrap().unwrap().device_scope.unwrap();
        s.sort();
        assert_eq!(s, vec!["DEV-A", "DEV-B", "DEV-C", "DEV-D"]);
    }

    // Parte 7b: base [A, B, C] -> A acrescenta/toca C enquanto B tira C -> C fica nas duas ordens
    let base_abc = sample_m2_rule("r2", 1800, now, vec!["DEV-A", "DEV-B", "DEV-C"]);
    append_local_entry(&conn_a, &keys_a, "DEV-A", now + 30, false, JournalPayload::RuleUpsert { rule: base_abc.clone() }).unwrap();
    let batch_init2 = export_local_batch(&conn_a, "DEV-A", 3, 1).unwrap().unwrap();
    apply_remote_batch(&conn_b, &batch_a, now + 31).unwrap();
    apply_remote_batch(&conn_b, &batch_init2, now + 31).unwrap();
    apply_remote_batch(&conn_x1, &batch_init2, now + 31).unwrap();
    apply_remote_batch(&conn_x2, &batch_init2, now + 31).unwrap();

    let mut a_keeps_c = base_abc.clone();
    a_keeps_c.device_scope = Some(vec!["DEV-A".into(), "DEV-B".into(), "DEV-C".into()]);
    a_keeps_c.updated_at_utc = now + 40;
    append_local_entry(&conn_a, &keys_a, "DEV-A", now + 40, false, JournalPayload::RuleUpsert { rule: a_keeps_c }).unwrap();
    let batch_a2 = export_local_batch(&conn_a, "DEV-A", 4, 1).unwrap().unwrap();

    let mut b_drops_c = base_abc.clone();
    b_drops_c.device_scope = Some(vec!["DEV-A".into(), "DEV-B".into()]);
    b_drops_c.updated_at_utc = now + 41; // mesmo com relógio de B 1s à frente, edição simultânea aperta vence
    append_local_entry(&conn_b, &keys_b, "DEV-B", now + 41, false, JournalPayload::RuleUpsert { rule: b_drops_c }).unwrap();
    let batch_b2 = export_local_batch(&conn_b, "DEV-B", 2, 1).unwrap().unwrap();

    apply_remote_batch(&conn_x1, &batch_a2, now + 50).unwrap();
    apply_remote_batch(&conn_x1, &batch_b2, now + 50).unwrap();

    apply_remote_batch(&conn_x2, &batch_b2, now + 50).unwrap();
    apply_remote_batch(&conn_x2, &batch_a2, now + 50).unwrap();

    for c in [&conn_x1, &conn_x2] {
        let s = load_rule_snapshot(c, "r2").unwrap().unwrap().device_scope.unwrap();
        assert!(s.contains(&"DEV-C".to_string()), "C deve ficar em ambas as ordens: {s:?}");
    }

    for p in [path_a, path_b, path_x1, path_x2] {
        let _ = std::fs::remove_file(p);
    }
}

// 8. Lista vazia ou corrompida num lote -> nunca tira a regra de onde já valia (última válida ou só origem) + aviso no log.
#[test]
fn m2_08_empty_or_corrupted_scope_in_batch_preserves_valid_or_origin_and_warns() {
    let keys_a = DeviceKeys::generate().unwrap();
    let keys_b = DeviceKeys::generate().unwrap();
    let (conn_a, path_a) = open_m2_db("DEV-A", "SELF_CONTROL", "NONE");
    let (conn_b, path_b) = open_m2_db("DEV-B", "SELF_CONTROL", "NONE");
    register_paired_device(&conn_b, "DEV-A", "PC", "PEER", &keys_a.public_keys(), 10).unwrap();
    let _ = keys_b;

    let now = 1_800_000_000i64;
    // Regra válida inicial [DEV-A, DEV-B]
    let valid = sample_m2_rule("r_valid", 1800, now, vec!["DEV-A", "DEV-B"]);
    append_local_entry(&conn_a, &keys_a, "DEV-A", now, false, JournalPayload::RuleUpsert { rule: valid.clone() }).unwrap();
    let b1 = export_local_batch(&conn_a, "DEV-A", 1, 1).unwrap().unwrap();
    apply_remote_batch(&conn_b, &b1, now + 1).unwrap();

    // Lote com lista vazia -> mantém [DEV-A, DEV-B] + aviso
    let mut empty_scope = valid.clone();
    empty_scope.device_scope = Some(vec![]);
    empty_scope.updated_at_utc = now + 5;
    append_local_entry(&conn_a, &keys_a, "DEV-A", now + 5, false, JournalPayload::RuleUpsert { rule: empty_scope }).unwrap();
    let b2 = export_local_batch(&conn_a, "DEV-A", 2, 1).unwrap().unwrap();
    let rep2 = apply_remote_batch(&conn_b, &b2, now + 6).unwrap();
    assert!(!rep2.warnings.is_empty(), "esperado aviso no log para lista vazia");
    let after2 = load_rule_snapshot(&conn_b, "r_valid").unwrap().unwrap().device_scope.unwrap();
    assert_eq!(after2, vec!["DEV-A", "DEV-B"]);

    // Lote com regra nova + device_scope corrompido no JSON -> só a origem (DEV-A) + aviso
    let prev_hash = local_journal_head(&conn_a).unwrap().1;
    let mut new_rule = sample_m2_rule("r_corrupt", 900, now + 10, vec!["DEV-A"]);
    new_rule.device_scope = Some(vec!["  ".to_string()]);
    // Simula JSON com device_scope corrompido (ex.: número em vez de lista)
    let raw_corrupt_json = serde_json::json!({
        "entity_id": "r_corrupt",
        "display_name": "r_corrupt",
        "daily_quota_seconds": 900,
        "is_blocked_completely": false,
        "mode": "SELF_CONTROL",
        "ratchet_locked_until_utc": null,
        "updated_at_utc": now + 10,
        "target_type": "SITE",
        "pattern": "x.com",
        "weekend_quota_seconds": null,
        "schedule_json": null,
        "reason": null,
        "icon": null,
        "device_scope": 12345
    });
    let parsed_corrupt: RuleSnapshot = serde_json::from_value(raw_corrupt_json).unwrap();
    let entry_corrupt = JournalEntry::sign(
        &keys_a,
        "DEV-A",
        3,
        prev_hash,
        now + 10,
        false,
        JournalPayload::RuleUpsert { rule: parsed_corrupt },
    )
    .unwrap();
    let b3 = SyncBatch::new("DEV-A", 1, vec![entry_corrupt]).unwrap();
    let rep3 = apply_remote_batch(&conn_b, &b3, now + 11).unwrap();
    assert!(!rep3.warnings.is_empty(), "esperado aviso no log para lista corrompida");
    let seen_b = list_other_device_rules(&conn_b).unwrap();
    let corrupt_seen = seen_b.iter().find(|r| r.entity_id == "r_corrupt").unwrap();
    assert_eq!(corrupt_seen.device_scope, vec!["DEV-A".to_string()]);

    drop(conn_a);
    drop(conn_b);
    let _ = std::fs::remove_file(path_a);
    let _ = std::fs::remove_file(path_b);
}

// 9. Aparelho da lista revogado/desconhecido -> ignorado na cota e na reserva, sem quebrar a regra nos demais.
#[test]
fn m2_09_revoked_or_unknown_device_in_scope_ignored_in_quota_and_reserves() {
    let keys_a = DeviceKeys::generate().unwrap();
    let keys_rev = DeviceKeys::generate().unwrap();
    let (conn_a, path_a) = open_m2_db("DEV-A", "SELF_CONTROL", "NONE");
    let (conn_b, path_b) = open_m2_db("DEV-B", "SELF_CONTROL", "NONE");
    register_paired_device(&conn_b, "DEV-A", "PC", "PEER", &keys_a.public_keys(), 10).unwrap();
    register_paired_device(&conn_b, "DEV-REV", "Antigo", "PEER", &keys_rev.public_keys(), 10).unwrap();
    super::merge::revoke_paired_device(&conn_b, "DEV-REV").unwrap();

    let now = 1_800_005_000i64;
    let day_start = 1_800_000_000i64;
    let rule = sample_m2_rule("yt", 3600, day_start, vec!["DEV-A", "DEV-B", "DEV-REV", "DEV-GHOST"]);
    append_local_entry(&conn_a, &keys_a, "DEV-A", day_start, false, JournalPayload::RuleUpsert { rule }).unwrap();
    let batch = export_local_batch(&conn_a, "DEV-A", 1, 1).unwrap().unwrap();
    apply_remote_batch(&conn_b, &batch, day_start + 1).unwrap();

    // Regra continua valendo em B
    assert!(crate::engine::get_all_rules_on_conn(&conn_b).iter().any(|r| r.entity_id == "yt"));

    // Intervalos de A (600s), B (300s), REV (500s) e GHOST (400s)
    conn_b.execute_batch(
        "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced) VALUES
         ('i_a', 'yt', 'DEV-A', 1800001000, 1800001600, 1),
         ('i_b', 'yt', 'DEV-B', 1800002000, 1800002300, 0),
         ('i_rev', 'yt', 'DEV-REV', 1800003000, 1800003500, 1),
         ('i_ghost', 'yt', 'DEV-GHOST', 1800004000, 1800004400, 1);",
    )
    .unwrap();

    // Cota ignora REV e GHOST: 600 + 300 = 900s
    let consumed = consumed_seconds_for_entity(&conn_b, "yt", day_start, now).unwrap();
    assert_eq!(consumed, 900);

    // Reserva divide só entre A e B (sobra = 2700)
    let reserves = compute_group_reserves_from_db(&conn_b, "yt", "DEV-B", 3600, now, day_start).unwrap();
    assert!(!reserves.contains_key("DEV-REV"));
    assert!(!reserves.contains_key("DEV-GHOST"));
    assert_eq!(reserves.len(), 2);
    assert_eq!(reserves.values().sum::<i64>(), 2700);

    drop(conn_a);
    drop(conn_b);
    let _ = std::fs::remove_file(path_a);
    let _ = std::fs::remove_file(path_b);
}

// 10. Sucessão de id (MULTI-6: aparelho resetado ganha id novo) -> o id novo herda o lugar do antigo na lista.
#[test]
fn m2_10_device_id_succession_inherits_position_in_device_scope() {
    use super::registry::{apply_records, local_record, CFG_DEVICE_NAME_USER};
    let keys_a_old = DeviceKeys::generate().unwrap();
    let keys_b = DeviceKeys::generate().unwrap();
    let (conn_a, path_a) = open_m2_db("DEV-A", "SELF_CONTROL", "NONE");
    let (conn_b, path_b) = open_m2_db("DEV-B", "SELF_CONTROL", "NONE");
    set_cfg(&conn_a, CFG_DEVICE_NAME_USER, "Celular");
    register_paired_device(&conn_a, "DEV-B", "PC", "PEER", &keys_b.public_keys(), 10).unwrap();
    register_paired_device(&conn_b, "DEV-A", "Celular", "PEER", &keys_a_old.public_keys(), 10).unwrap();

    let now = 1_800_000_000i64;
    let shared = sample_m2_rule("social", 1800, now, vec!["DEV-A", "DEV-B"]);
    append_local_entry(&conn_a, &keys_a_old, "DEV-A", now, false, JournalPayload::RuleUpsert { rule: shared }).unwrap();
    let b1 = export_local_batch(&conn_a, "DEV-A", 1, 1).unwrap().unwrap();
    apply_remote_batch(&conn_b, &b1, now + 1).unwrap();
    // Garante regra também gravada localmente em A
    conn_a.execute(
        "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern, device_scope_json)
         VALUES ('social', 'social', 1800, 'SELF_CONTROL', ?1, 'SITE', 'social', '[\"DEV-A\",\"DEV-B\"]')",
        [now],
    ).unwrap();

    // A reseta com sucessão assinada pela chave antiga
    let keys_a_new = DeviceKeys::generate().unwrap();
    let new_id_a = crate::db::reset_onboarding_conn_with_keys(&conn_a, Some(&keys_a_old), &keys_a_new, now + 10).unwrap();
    let local_scope_a = load_rule_snapshot(&conn_a, "social").unwrap().unwrap().device_scope.unwrap();
    assert!(local_scope_a.contains(&new_id_a));
    assert!(!local_scope_a.contains(&"DEV-A".to_string()));

    // B lê registro do id novo com sucessão -> DEV-A é substituído por new_id_a em device_scope!
    let rec_new = local_record(&conn_a, &keys_a_new, now + 11).unwrap();
    apply_records(&conn_b, &[rec_new], now + 12).unwrap();
    let scope_on_b = load_rule_snapshot(&conn_b, "social").unwrap().unwrap().device_scope.unwrap();
    assert!(scope_on_b.contains(&new_id_a), "novo id deve herdar lugar do antigo: {scope_on_b:?}");
    assert!(!scope_on_b.contains(&"DEV-A".to_string()), "id antigo deve sair da lista: {scope_on_b:?}");
    assert!(scope_on_b.contains(&"DEV-B".to_string()));

    drop(conn_a);
    drop(conn_b);
    let _ = std::fs::remove_file(path_a);
    let _ = std::fs::remove_file(path_b);
}

// 11. Uso em A desconta em B quando os dois estão na lista; aparelho FORA da lista não soma nem desconta.
#[test]
fn m2_11_usage_counts_only_among_devices_in_scope() {
    let keys_a = DeviceKeys::generate().unwrap();
    let keys_b = DeviceKeys::generate().unwrap();
    let keys_c = DeviceKeys::generate().unwrap();
    let (conn_b, path_b) = open_m2_db("DEV-B", "SELF_CONTROL", "NONE");
    register_paired_device(&conn_b, "DEV-A", "PC", "PEER", &keys_a.public_keys(), 10).unwrap();
    register_paired_device(&conn_b, "DEV-C", "Tablet", "PEER", &keys_c.public_keys(), 10).unwrap();
    let _ = keys_b;

    let day_start = 1_800_000_000i64;
    let now = day_start + 5000;
    // Regra com escopo [DEV-A, DEV-B] (DEV-C está FORA da lista!)
    let rule = sample_m2_rule("yt", 1800, day_start, vec!["DEV-A", "DEV-B"]);
    append_local_entry(&conn_b, &keys_a, "DEV-A", day_start, false, JournalPayload::RuleUpsert { rule }).ok();
    // Insere regra e intervalos simulando A, B e C
    conn_b.execute(
        "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern, device_scope_json)
         VALUES ('yt', 'YouTube', 1800, 'SELF_CONTROL', ?1, 'SITE', 'youtube.com', '[\"DEV-A\",\"DEV-B\"]')",
        [day_start],
    ).unwrap();
    conn_b.execute_batch(
        "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced) VALUES
         ('iv_a', 'yt', 'DEV-A', 1800001000, 1800001900, 1),
         ('iv_b', 'yt', 'DEV-B', 1800002000, 1800002300, 0),
         ('iv_c', 'yt', 'DEV-C', 1800003000, 1800004500, 1);",
    ).unwrap();

    // C está fora da lista: só A (900) + B (300) = 1200s descontam em B (não 1200 + 1500 = 2700s!)
    assert_eq!(consumed_seconds_for_entity(&conn_b, "yt", day_start, now).unwrap(), 1200);
    let statuses = crate::engine::get_all_site_rules_status_on_conn(&conn_b, now);
    let yt = statuses.iter().find(|s| s.entity_id == "yt").unwrap();
    assert_eq!(yt.consumed_seconds, 1200);
    assert_eq!(yt.remaining_seconds, 600);
    assert!(!yt.is_blocked);

    drop(conn_b);
    let _ = std::fs::remove_file(path_b);
}

// 12. Reserva sem conexão dividida só entre os aparelhos da lista (N = tamanho da lista, não do grupo); lista com 1 aparelho = cota inteira para ele.
#[test]
fn m2_12_offline_reserve_splits_only_among_scope_and_single_device_gets_full_quota() {
    let keys_b = DeviceKeys::generate().unwrap();
    let keys_c = DeviceKeys::generate().unwrap();
    let (conn_a, path_a) = open_m2_db("DEV-A", "SELF_CONTROL", "NONE");
    // Grupo tem 3 aparelhos: A, B, C
    register_paired_device(&conn_a, "DEV-B", "B", "PEER", &keys_b.public_keys(), 10).unwrap();
    register_paired_device(&conn_a, "DEV-C", "C", "PEER", &keys_c.public_keys(), 10).unwrap();

    let day_start = 1_800_000_000i64;
    let day_end = day_start + 86_400;
    let now = day_start + 3600;

    // r_pair: escopo [DEV-A, DEV-B] (N = 2, NÃO 3!)
    conn_a.execute(
        "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern, device_scope_json)
         VALUES ('r_pair', 'Par', 3600, 'SELF_CONTROL', ?1, 'SITE', 'a.com', '[\"DEV-A\",\"DEV-B\"]')",
        [day_start],
    ).unwrap();
    // r_solo: escopo [DEV-A] (N = 1)
    conn_a.execute(
        "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern, device_scope_json)
         VALUES ('r_solo', 'Solo', 3600, 'SELF_CONTROL', ?1, 'SITE', 'b.com', '[\"DEV-A\"]')",
        [day_start],
    ).unwrap();

    let res_pair = compute_group_reserves_from_db(&conn_a, "r_pair", "DEV-A", 3600, now, day_start).unwrap();
    assert_eq!(res_pair.len(), 2);
    assert!(!res_pair.contains_key("DEV-C"));
    assert_eq!(res_pair.get("DEV-A"), Some(&1800));
    assert_eq!(res_pair.get("DEV-B"), Some(&1800));

    let res_solo = compute_group_reserves_from_db(&conn_a, "r_solo", "DEV-A", 3600, now, day_start).unwrap();
    assert_eq!(res_solo.len(), 1);
    assert_eq!(res_solo.get("DEV-A"), Some(&3600));

    let caps = refresh_reserve_caps(&conn_a, "DEV-A", now, day_start, day_end, false, &|_| Some(3600)).unwrap();
    assert_eq!(caps.caps.get("r_pair"), Some(&1800));
    assert_eq!(caps.caps.get("r_solo"), None, "lista com 1 aparelho recebe a cota inteira sem teto");

    drop(conn_a);
    let _ = std::fs::remove_file(path_a);
}

// 13. Lote de um aparelho na versão anterior (RuleUpsert sem device_scope) -> não apaga a lista conhecida; regra nova vinda dele = vale em todos.
#[test]
fn m2_13_legacy_batch_without_device_scope_preserves_known_scope_and_new_rule_applies_to_all() {
    let keys_old = DeviceKeys::generate().unwrap();
    let keys_c = DeviceKeys::generate().unwrap();
    let (conn_b, path_b) = open_m2_db("DEV-B", "SELF_CONTROL", "NONE");
    register_paired_device(&conn_b, "DEV-OLD", "Antigo", "PEER", &keys_old.public_keys(), 10).unwrap();
    register_paired_device(&conn_b, "DEV-C", "Novo", "PEER", &keys_c.public_keys(), 10).unwrap();

    let now = 1_800_000_000i64;
    // B já conhece r_known com escopo [DEV-OLD, DEV-B]
    conn_b.execute(
        "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern, device_scope_json)
         VALUES ('r_known', 'Conhecida', 3600, 'SELF_CONTROL', ?1, 'SITE', 'a.com', '[\"DEV-OLD\",\"DEV-B\"]')",
        [now],
    ).unwrap();

    // Lote legado (sem campo device_scope no JSON) atualizando r_known + criando r_legacy_new
    let mut legacy_update = sample_m2_rule("r_known", 1800, now + 10, vec![]);
    legacy_update.device_scope = None;
    let mut legacy_new = sample_m2_rule("r_legacy_new", 900, now + 10, vec![]);
    legacy_new.device_scope = None;

    let e1 = JournalEntry::sign(&keys_old, "DEV-OLD", 1, GENESIS_PREV_HASH, now + 10, false, JournalPayload::RuleUpsert { rule: legacy_update }).unwrap();
    let h1 = e1.entry_hash().unwrap();
    let e2 = JournalEntry::sign(&keys_old, "DEV-OLD", 2, h1, now + 11, false, JournalPayload::RuleUpsert { rule: legacy_new }).unwrap();
    let batch = SyncBatch::new("DEV-OLD", 1, vec![e1, e2]).unwrap();
    apply_remote_batch(&conn_b, &batch, now + 12).unwrap();

    // r_known mantém a lista conhecida [DEV-OLD, DEV-B]
    let known_after = load_rule_snapshot(&conn_b, "r_known").unwrap().unwrap();
    assert_eq!(known_after.daily_quota_seconds, 1800);
    assert_eq!(known_after.device_scope, Some(vec!["DEV-OLD".to_string(), "DEV-B".to_string()]));

    // r_legacy_new vale em todos (comportamento antigo)
    assert!(crate::engine::get_all_rules_on_conn(&conn_b).iter().any(|r| r.entity_id == "r_legacy_new"));
    let reserves = compute_group_reserves_from_db(&conn_b, "r_legacy_new", "DEV-B", 900, now + 20, now).unwrap();
    assert_eq!(reserves.len(), 3, "regra legada sem device_scope deve incluir todos do grupo: {reserves:?}");

    drop(conn_b);
    let _ = std::fs::remove_file(path_b);
}

// 14. Modo parental: pai copia regra para o aparelho do filho -> aceito; filho tenta se tirar da lista -> recusado e vira alerta da S4 (tamper).
#[test]
fn m2_14_parental_copy_to_child_accepted_and_child_removal_rejected_with_s4_alert() {
    use super::guardian::list_alerts;
    let keys_parent = DeviceKeys::generate().unwrap();
    let keys_child = DeviceKeys::generate().unwrap();
    let (parent_db, path_p) = open_m2_db("DEV-PAI", "PARENTAL", "PARENT");
    let (child_db, path_c) = open_m2_db("DEV-FILHO", "PARENTAL", "CHILD");
    register_paired_device(&parent_db, "DEV-FILHO", "Tablet Filho", "CHILD", &keys_child.public_keys(), 10).unwrap();
    register_paired_device(&child_db, "DEV-PAI", "PC Pai", "PARENT", &keys_parent.public_keys(), 10).unwrap();

    let now = 1_800_000_000i64;
    // Pai cria regra parental inicialmente só em DEV-PAI e depois copia para DEV-FILHO
    parent_db.execute(
        "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern, device_scope_json)
         VALUES ('jogos', 'Jogos', 1800, 'PARENTAL', ?1, 'SITE', 'twitch.tv', '[\"DEV-PAI\"]')",
        [now],
    ).unwrap();
    let copied = copy_rule_to_device(&parent_db, &keys_parent, "DEV-PAI", "jogos", "DEV-FILHO", now + 1).unwrap();
    assert!(copied.applied);
    assert!(copied.scope.contains(&"DEV-FILHO".to_string()));

    // Sincroniza Pai -> Filho: regra passa a valer no filho como guardian_managed
    sync_step(&parent_db, &keys_parent, "DEV-PAI", &child_db, now + 2);
    assert!(is_rule_guardian_managed(&child_db, "jogos"));
    assert!(crate::engine::get_all_rules_on_conn(&child_db).iter().any(|r| r.entity_id == "jogos"));

    // Filho tenta se tirar localmente -> recusado e grava evento de tamper S4
    let res_local = remove_device_from_rule_scope(&child_db, &keys_child, "jogos", "DEV-FILHO", now + 3);
    assert!(matches!(res_local, Err(SyncError::LooseningRejected { .. })));
    assert!(load_rule_snapshot(&child_db, "jogos").unwrap().unwrap().device_scope.unwrap().contains(&"DEV-FILHO".to_string()));

    // Sincroniza Filho -> Pai -> Pai recebe alerta S4
    sync_step(&child_db, &keys_child, "DEV-FILHO", &parent_db, now + 4);
    let alerts_after_local = list_alerts(&parent_db, now + 5, 20).unwrap();
    assert!(!alerts_after_local.is_empty(), "pai precisa receber alerta S4 após tentativa local do filho");

    // Filho também tenta enviar lote adulterado tirando DEV-FILHO -> Pai recusa e alerta S4 aparece
    let mut forged = load_rule_snapshot(&child_db, "jogos").unwrap().unwrap();
    forged.device_scope = Some(vec!["DEV-PAI".to_string()]);
    forged.updated_at_utc = now + 10;
    append_local_entry(&child_db, &keys_child, "DEV-FILHO", now + 10, false, JournalPayload::RuleUpsert { rule: forged }).unwrap();
    let rep = sync_step(&child_db, &keys_child, "DEV-FILHO", &parent_db, now + 11);
    assert_eq!(rep.rules_rejected, 1);
    let alerts_after_remote = list_alerts(&parent_db, now + 12, 20).unwrap();
    assert!(alerts_after_remote.len() >= 2, "tentativa remota do filho também deve virar alerta S4: {alerts_after_remote:?}");

    drop(parent_db);
    drop(child_db);
    let _ = std::fs::remove_file(path_p);
    let _ = std::fs::remove_file(path_c);
}

// 15. Remoção legítima propaga e não ressuscita na rodada seguinte de sincronização.
#[test]
fn m2_15_self_removal_propagates_and_does_not_resurrect_on_next_sync() {
    let keys_a = DeviceKeys::generate().unwrap();
    let keys_b = DeviceKeys::generate().unwrap();
    let keys_x = DeviceKeys::generate().unwrap();
    let (conn_a, path_a) = open_m2_db("DEV-A", "SELF_CONTROL", "NONE");
    let (conn_b, path_b) = open_m2_db("DEV-B", "SELF_CONTROL", "NONE");
    let (conn_x, path_x) = open_m2_db("DEV-X", "SELF_CONTROL", "NONE");

    register_paired_device(&conn_a, "DEV-B", "B", "PEER", &keys_b.public_keys(), 10).unwrap();
    register_paired_device(&conn_a, "DEV-X", "X", "PEER", &keys_x.public_keys(), 10).unwrap();
    register_paired_device(&conn_b, "DEV-A", "A", "PEER", &keys_a.public_keys(), 10).unwrap();
    register_paired_device(&conn_b, "DEV-X", "X", "PEER", &keys_x.public_keys(), 10).unwrap();
    register_paired_device(&conn_x, "DEV-A", "A", "PEER", &keys_a.public_keys(), 10).unwrap();
    register_paired_device(&conn_x, "DEV-B", "B", "PEER", &keys_b.public_keys(), 10).unwrap();

    let now = 1_800_000_000i64;
    // A cria a regra com [DEV-A, DEV-B]
    crate::engine::save_rule_on_conn(
        &conn_a,
        "youtube.com",
        "YouTube",
        1800,
        "SELF_CONTROL",
        "SITE",
        "youtube.com",
        None,
        None,
        now,
    )
    .unwrap();
    let copied = copy_rule_to_device(&conn_a, &keys_a, "DEV-A", "youtube.com", "DEV-B", now).unwrap();
    assert_eq!(copied.scope, vec!["DEV-A".to_string(), "DEV-B".to_string()]);

    // B e X recebem [DEV-A, DEV-B]
    sync_step(&conn_a, &keys_a, "DEV-A", &conn_b, now + 1);
    sync_step(&conn_a, &keys_a, "DEV-A", &conn_x, now + 1);
    assert!(crate::engine::get_all_rules_on_conn(&conn_b).iter().any(|r| r.entity_id == "youtube.com"));

    // B (sem Anti-Burla, sem responsável) se tira da lista
    let removed = remove_device_from_rule_scope(&conn_b, &keys_b, "youtube.com", "DEV-B", now + 2).unwrap();
    assert!(removed);
    assert!(!crate::engine::get_all_rules_on_conn(&conn_b).iter().any(|r| r.entity_id == "youtube.com"));
    assert_eq!(
        crate::engine::evaluate_foreground_on_conn(&conn_b, "youtube.com", now + 2).matched_entity_id,
        None
    );

    // Lote de B chega em A e em X -> B sai da lista nos dois e continua sem valer em B
    sync_step(&conn_b, &keys_b, "DEV-B", &conn_a, now + 3);
    sync_step(&conn_b, &keys_b, "DEV-B", &conn_x, now + 3);
    assert_eq!(
        load_rule_snapshot(&conn_a, "youtube.com").unwrap().unwrap().device_scope,
        Some(vec!["DEV-A".to_string()])
    );
    assert_eq!(
        load_rule_snapshot(&conn_x, "youtube.com").unwrap().unwrap().device_scope,
        Some(vec!["DEV-A".to_string()])
    );
    assert!(!crate::engine::get_all_rules_on_conn(&conn_b).iter().any(|r| r.entity_id == "youtube.com"));

    // Rodada seguinte de sincronização:
    // 1) Reentrega do lote inicial de A não ressuscita B em B nem em X
    let a_batch_1 = export_local_batch(&conn_a, "DEV-A", 1, 1).unwrap().unwrap();
    apply_remote_batch(&conn_b, &a_batch_1, now + 4).unwrap();
    apply_remote_batch(&conn_x, &a_batch_1, now + 4).unwrap();
    // 2) A edita/reenvia o próprio estado atual (ex.: cota 1200s) e sincroniza com B e X
    crate::engine::save_rule_on_conn(
        &conn_a,
        "youtube.com",
        "YouTube",
        1200,
        "SELF_CONTROL",
        "SITE",
        "youtube.com",
        None,
        None,
        now + 5,
    )
    .unwrap();
    sync_step(&conn_a, &keys_a, "DEV-A", &conn_b, now + 6);
    sync_step(&conn_a, &keys_a, "DEV-A", &conn_x, now + 6);
    sync_step(&conn_b, &keys_b, "DEV-B", &conn_a, now + 7);
    sync_step(&conn_x, &keys_x, "DEV-X", &conn_a, now + 7);

    assert_eq!(
        load_rule_snapshot(&conn_a, "youtube.com").unwrap().unwrap().device_scope,
        Some(vec!["DEV-A".to_string()])
    );
    assert_eq!(
        load_rule_snapshot(&conn_b, "youtube.com").unwrap().unwrap().device_scope,
        Some(vec!["DEV-A".to_string()])
    );
    assert_eq!(
        load_rule_snapshot(&conn_x, "youtube.com").unwrap().unwrap().device_scope,
        Some(vec!["DEV-A".to_string()])
    );
    assert!(!crate::engine::get_all_rules_on_conn(&conn_b).iter().any(|r| r.entity_id == "youtube.com"));
    assert_eq!(
        crate::engine::evaluate_foreground_on_conn(&conn_b, "youtube.com", now + 8).matched_entity_id,
        None
    );

    for p in [path_a, path_b, path_x] {
        let _ = std::fs::remove_file(p);
    }
}

// 16. Depois da remoção, A acrescenta B de novo (adição posterior, não concorrente) -> B volta em todos.
#[test]
fn m2_16_readding_device_after_removal_restores_it_everywhere() {
    let keys_a = DeviceKeys::generate().unwrap();
    let keys_b = DeviceKeys::generate().unwrap();
    let keys_x = DeviceKeys::generate().unwrap();
    let (conn_a, path_a) = open_m2_db("DEV-A", "SELF_CONTROL", "NONE");
    let (conn_b, path_b) = open_m2_db("DEV-B", "SELF_CONTROL", "NONE");
    let (conn_x, path_x) = open_m2_db("DEV-X", "SELF_CONTROL", "NONE");

    register_paired_device(&conn_a, "DEV-B", "B", "PEER", &keys_b.public_keys(), 10).unwrap();
    register_paired_device(&conn_a, "DEV-X", "X", "PEER", &keys_x.public_keys(), 10).unwrap();
    register_paired_device(&conn_b, "DEV-A", "A", "PEER", &keys_a.public_keys(), 10).unwrap();
    register_paired_device(&conn_b, "DEV-X", "X", "PEER", &keys_x.public_keys(), 10).unwrap();
    register_paired_device(&conn_x, "DEV-A", "A", "PEER", &keys_a.public_keys(), 10).unwrap();
    register_paired_device(&conn_x, "DEV-B", "B", "PEER", &keys_b.public_keys(), 10).unwrap();

    let now = 1_800_000_000i64;
    crate::engine::save_rule_on_conn(
        &conn_a,
        "youtube.com",
        "YouTube",
        1800,
        "SELF_CONTROL",
        "SITE",
        "youtube.com",
        None,
        None,
        now,
    )
    .unwrap();
    copy_rule_to_device(&conn_a, &keys_a, "DEV-A", "youtube.com", "DEV-B", now).unwrap();
    sync_step(&conn_a, &keys_a, "DEV-A", &conn_b, now + 1);
    sync_step(&conn_a, &keys_a, "DEV-A", &conn_x, now + 1);

    // B se tira e propaga para A e X
    assert!(remove_device_from_rule_scope(&conn_b, &keys_b, "youtube.com", "DEV-B", now + 2).unwrap());
    sync_step(&conn_b, &keys_b, "DEV-B", &conn_a, now + 3);
    sync_step(&conn_b, &keys_b, "DEV-B", &conn_x, now + 3);
    assert_eq!(
        load_rule_snapshot(&conn_a, "youtube.com").unwrap().unwrap().device_scope,
        Some(vec!["DEV-A".to_string()])
    );

    // Adição posterior (não concorrente): A acrescenta B de novo
    let readded = copy_rule_to_device(&conn_a, &keys_a, "DEV-A", "youtube.com", "DEV-B", now + 10).unwrap();
    assert!(readded.applied);
    assert_eq!(readded.scope, vec!["DEV-A".to_string(), "DEV-B".to_string()]);

    sync_step(&conn_a, &keys_a, "DEV-A", &conn_b, now + 11);
    sync_step(&conn_a, &keys_a, "DEV-A", &conn_x, now + 11);

    for (label, c) in [("A", &conn_a), ("B", &conn_b), ("X", &conn_x)] {
        let mut s = load_rule_snapshot(c, "youtube.com").unwrap().unwrap().device_scope.unwrap();
        s.sort();
        assert_eq!(s, vec!["DEV-A", "DEV-B"], "DEV-B deve voltar em {label}");
    }
    assert!(crate::engine::get_all_rules_on_conn(&conn_b).iter().any(|r| r.entity_id == "youtube.com"));
    assert_eq!(
        crate::engine::evaluate_foreground_on_conn(&conn_b, "youtube.com", now + 12)
            .matched_entity_id
            .as_deref(),
        Some("youtube.com")
    );

    for p in [path_a, path_b, path_x] {
        let _ = std::fs::remove_file(p);
    }
}

// 17. A tira C (sequencial, sem concorrência; Anti-Burla desligado) -> C some em B e X, nas duas ordens de lotes.
#[test]
fn m2_17_sequential_removal_of_c_propagates_to_b_and_x_in_both_batch_orders() {
    let keys_a = DeviceKeys::generate().unwrap();
    let keys_b = DeviceKeys::generate().unwrap();
    let keys_c = DeviceKeys::generate().unwrap();
    let keys_x = DeviceKeys::generate().unwrap();

    let (conn_a, path_a) = open_m2_db("DEV-A", "SELF_CONTROL", "NONE");
    let (conn_c, path_c) = open_m2_db("DEV-C", "SELF_CONTROL", "NONE");
    let (conn_b1, path_b1) = open_m2_db("DEV-B", "SELF_CONTROL", "NONE");
    let (conn_b2, path_b2) = open_m2_db("DEV-B", "SELF_CONTROL", "NONE");
    let (conn_x1, path_x1) = open_m2_db("DEV-X", "SELF_CONTROL", "NONE");
    let (conn_x2, path_x2) = open_m2_db("DEV-X", "SELF_CONTROL", "NONE");

    register_paired_device(&conn_a, "DEV-B", "B", "PEER", &keys_b.public_keys(), 1).unwrap();
    register_paired_device(&conn_a, "DEV-C", "C", "PEER", &keys_c.public_keys(), 1).unwrap();
    register_paired_device(&conn_a, "DEV-X", "X", "PEER", &keys_x.public_keys(), 1).unwrap();

    register_paired_device(&conn_c, "DEV-A", "A", "PEER", &keys_a.public_keys(), 1).unwrap();
    register_paired_device(&conn_c, "DEV-B", "B", "PEER", &keys_b.public_keys(), 1).unwrap();
    register_paired_device(&conn_c, "DEV-X", "X", "PEER", &keys_x.public_keys(), 1).unwrap();

    for c in [&conn_b1, &conn_b2] {
        register_paired_device(c, "DEV-A", "A", "PEER", &keys_a.public_keys(), 1).unwrap();
        register_paired_device(c, "DEV-C", "C", "PEER", &keys_c.public_keys(), 1).unwrap();
        register_paired_device(c, "DEV-X", "X", "PEER", &keys_x.public_keys(), 1).unwrap();
    }
    for c in [&conn_x1, &conn_x2] {
        register_paired_device(c, "DEV-A", "A", "PEER", &keys_a.public_keys(), 1).unwrap();
        register_paired_device(c, "DEV-B", "B", "PEER", &keys_b.public_keys(), 1).unwrap();
        register_paired_device(c, "DEV-C", "C", "PEER", &keys_c.public_keys(), 1).unwrap();
    }

    let now = 1_800_000_000i64;
    // 1. A cria a regra com [DEV-A, DEV-B] e C copia para si -> [DEV-A, DEV-B, DEV-C]
    crate::engine::save_rule_on_conn(
        &conn_a,
        "r_seq",
        "Regra Seq",
        1800,
        "SELF_CONTROL",
        "SITE",
        "example.com",
        None,
        None,
        now,
    )
    .unwrap();
    copy_rule_to_device(&conn_a, &keys_a, "DEV-A", "r_seq", "DEV-B", now).unwrap();
    capture_local_outbox(&conn_a, &keys_a, "DEV-A", now + 1).unwrap();
    let batch_a1 = export_local_batch(&conn_a, "DEV-A", 1, 1).unwrap().unwrap();

    apply_remote_batch(&conn_c, &batch_a1, now + 2).unwrap();
    apply_remote_batch(&conn_b1, &batch_a1, now + 2).unwrap();
    apply_remote_batch(&conn_b2, &batch_a1, now + 2).unwrap();
    apply_remote_batch(&conn_x1, &batch_a1, now + 2).unwrap();
    apply_remote_batch(&conn_x2, &batch_a1, now + 2).unwrap();

    let c_copy = copy_rule_to_device(&conn_c, &keys_c, "DEV-A", "r_seq", "DEV-C", now + 3).unwrap();
    assert!(c_copy.scope.contains(&"DEV-C".to_string()));
    capture_local_outbox(&conn_c, &keys_c, "DEV-C", now + 4).unwrap();
    let batch_c1 = export_local_batch(&conn_c, "DEV-C", 1, 1).unwrap().unwrap();

    // A recebe C:1 antes de remover C (sequencial, sem concorrência!)
    apply_remote_batch(&conn_a, &batch_c1, now + 5).unwrap();
    assert!(load_rule_snapshot(&conn_a, "r_seq").unwrap().unwrap().device_scope.unwrap().contains(&"DEV-C".to_string()));

    // 2. A tira C (Anti-Burla desligado)
    assert!(remove_device_from_rule_scope(&conn_a, &keys_a, "r_seq", "DEV-C", now + 10).unwrap());
    capture_local_outbox(&conn_a, &keys_a, "DEV-A", now + 11).unwrap();
    let batch_a2 = export_local_batch(&conn_a, "DEV-A", 2, 1).unwrap().unwrap();

    // Ordem 1 em B1 e X1: C:1 (que pôs C) chega antes de A:2 (que tirou C)
    apply_remote_batch(&conn_b1, &batch_c1, now + 20).unwrap();
    apply_remote_batch(&conn_b1, &batch_a2, now + 20).unwrap();
    apply_remote_batch(&conn_x1, &batch_c1, now + 20).unwrap();
    apply_remote_batch(&conn_x1, &batch_a2, now + 20).unwrap();

    // Ordem 2 em B2 e X2: A:2 (que tirou C) chega antes de C:1 (lote anterior que tinha C)
    apply_remote_batch(&conn_b2, &batch_a2, now + 20).unwrap();
    apply_remote_batch(&conn_b2, &batch_c1, now + 20).unwrap();
    apply_remote_batch(&conn_x2, &batch_a2, now + 20).unwrap();
    apply_remote_batch(&conn_x2, &batch_c1, now + 20).unwrap();

    for (label, c) in [("B1 (C->A)", &conn_b1), ("X1 (C->A)", &conn_x1), ("B2 (A->C)", &conn_b2), ("X2 (A->C)", &conn_x2)] {
        let mut s = load_rule_snapshot(c, "r_seq").unwrap().unwrap().device_scope.unwrap();
        s.sort();
        assert_eq!(s, vec!["DEV-A", "DEV-B"], "DEV-C deve sumir em {label}");
    }

    for p in [path_a, path_c, path_b1, path_b2, path_x1, path_x2] {
        let _ = std::fs::remove_file(p);
    }
}

// ---- SYNC-2b: rodada curta da nuvem enquanto um grupo compartilhado está sendo usado ----

fn sync2b_rule(conn: &Connection, entity_id: &str, scope_json: Option<&str>) {
    conn.execute(
        "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, updated_at_utc, target_type, pattern, device_scope_json)
         VALUES (?1, ?1, 3600, 0, 'STRICT', 0, 'GROUP', NULL, ?2)",
        rusqlite::params![entity_id, scope_json],
    )
    .unwrap();
}

fn sync2b_usage(conn: &Connection, entity_id: &str, device: &str, start: i64, end: i64) {
    conn.execute(
        "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
         VALUES (?1, ?2, ?3, ?4, ?5, 0)",
        rusqlite::params![format!("{entity_id}_{device}_{start}"), entity_id, device, start, end],
    )
    .unwrap();
}

fn sync2b_peer(conn: &Connection, device_id: &str, revoked: bool) {
    conn.execute(
        "INSERT INTO paired_devices (device_id, ed25519_public, x25519_public, paired_at_utc, revoked)
         VALUES (?1, X'00', X'00', 0, ?2)",
        rusqlite::params![device_id, revoked as i64],
    )
    .unwrap();
}

const SYNC2B_NOW: i64 = 1_800_000_000;

#[test]
fn sync2b_01_no_recent_usage_keeps_5_min_round() {
    let (conn, _p) = open_m2_db("DEV-A", "SELF_CONTROL", "PEER");
    sync2b_rule(&conn, "group_x", Some(r#"["DEV-A","DEV-W"]"#));
    assert_eq!(crate::sync::service::cloud_sync_interval_secs(&conn, SYNC2B_NOW), 300);
}

#[test]
fn sync2b_02_recent_usage_on_local_only_group_keeps_5_min() {
    let (conn, _p) = open_m2_db("DEV-A", "SELF_CONTROL", "PEER");
    sync2b_rule(&conn, "group_x", Some(r#"["DEV-A"]"#));
    sync2b_usage(&conn, "group_x", "DEV-A", SYNC2B_NOW - 30, SYNC2B_NOW - 5);
    assert_eq!(crate::sync::service::cloud_sync_interval_secs(&conn, SYNC2B_NOW), 300);
}

#[test]
fn sync2b_03_recent_usage_on_shared_group_uses_60s_round() {
    let (conn, _p) = open_m2_db("DEV-A", "SELF_CONTROL", "PEER");
    sync2b_rule(&conn, "group_x", Some(r#"["DEV-A","DEV-W"]"#));
    sync2b_usage(&conn, "group_x", "DEV-A", SYNC2B_NOW - 30, SYNC2B_NOW - 5);
    assert_eq!(crate::sync::service::cloud_sync_interval_secs(&conn, SYNC2B_NOW), 60);
}

#[test]
fn sync2b_04_remote_usage_also_shortens_round_for_the_receiver() {
    let (conn, _p) = open_m2_db("DEV-W", "SELF_CONTROL", "PEER");
    sync2b_rule(&conn, "group_x", Some(r#"["DEV-A","DEV-W"]"#));
    sync2b_usage(&conn, "group_x", "DEV-A", SYNC2B_NOW - 90, SYNC2B_NOW - 60);
    assert_eq!(crate::sync::service::cloud_sync_interval_secs(&conn, SYNC2B_NOW), 60);
}

#[test]
fn sync2b_05_usage_older_than_window_keeps_5_min() {
    let (conn, _p) = open_m2_db("DEV-A", "SELF_CONTROL", "PEER");
    sync2b_rule(&conn, "group_x", Some(r#"["DEV-A","DEV-W"]"#));
    sync2b_usage(&conn, "group_x", "DEV-A", SYNC2B_NOW - 600, SYNC2B_NOW - 121);
    assert_eq!(crate::sync::service::cloud_sync_interval_secs(&conn, SYNC2B_NOW), 300);
}

#[test]
fn sync2b_06_legacy_rule_without_scope_is_shared_only_with_active_peer() {
    let (conn, _p) = open_m2_db("DEV-A", "SELF_CONTROL", "PEER");
    sync2b_rule(&conn, "group_x", None);
    sync2b_usage(&conn, "group_x", "DEV-A", SYNC2B_NOW - 30, SYNC2B_NOW - 5);
    assert_eq!(crate::sync::service::cloud_sync_interval_secs(&conn, SYNC2B_NOW), 300, "sem pares");
    sync2b_peer(&conn, "DEV-OLD", true);
    assert_eq!(crate::sync::service::cloud_sync_interval_secs(&conn, SYNC2B_NOW), 300, "par revogado");
    sync2b_peer(&conn, "DEV-W", false);
    assert_eq!(crate::sync::service::cloud_sync_interval_secs(&conn, SYNC2B_NOW), 60, "par ativo");
}

#[test]
fn sync2b_07_clock_skew_future_interval_counts_as_recent_and_db_without_scope_column_is_safe() {
    let (conn, _p) = open_m2_db("DEV-A", "SELF_CONTROL", "PEER");
    sync2b_rule(&conn, "group_x", Some(r#"["DEV-A","DEV-W"]"#));
    sync2b_usage(&conn, "group_x", "DEV-W", SYNC2B_NOW + 10, SYNC2B_NOW + 40);
    assert_eq!(crate::sync::service::cloud_sync_interval_secs(&conn, SYNC2B_NOW), 60);
    let (legacy, _p2) = open_legacy_db_without_scope_col();
    assert_eq!(crate::sync::service::cloud_sync_interval_secs(&legacy, SYNC2B_NOW), 300);
}

// ---- SYNC-3: o restante de um aparelho não pode "voltar" por causa de lote de outro aparelho ----
// Restante visto por W = teto_efetivo − consumido_do_grupo. O uso de A que chega num lote não pode comer
// a parte de W (cair) e depois "devolver" no recálculo (subir).

struct Sync3 {
    conn: Connection,
    _path: PathBuf,
    day_start: i64,
    day_end: i64,
}

impl Sync3 {
    fn new() -> Self {
        let keys_a = DeviceKeys::generate().unwrap();
        let (conn, path) = open_m2_db("DEV-W", "SELF_CONTROL", "NONE");
        register_paired_device(&conn, "DEV-A", "A", "PEER", &keys_a.public_keys(), 10).unwrap();
        let day_start = 1_800_000_000i64;
        conn.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern, device_scope_json)
             VALUES ('g', 'Pos Reset', 3600, 'SELF_CONTROL', ?1, 'GROUP', NULL, '[\"DEV-W\",\"DEV-A\"]')",
            [day_start],
        )
        .unwrap();
        Sync3 { conn, _path: path, day_start, day_end: day_start + 86_400 }
    }
    fn use_(&self, dev: &str, start: i64, end: i64) {
        self.conn
            .execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                 VALUES (?1, 'g', ?2, ?3, ?4, 1)",
                rusqlite::params![format!("{dev}_{start}"), dev, self.day_start + start, self.day_start + end],
            )
            .unwrap();
    }
    fn refresh(&self, at: i64, tighten: bool) {
        refresh_reserve_caps(&self.conn, "DEV-W", self.day_start + at, self.day_start, self.day_end, tighten, &|_| Some(3600))
            .unwrap();
    }
    /// Restante que o motor de W enxerga agora.
    fn remaining(&self, at: i64) -> i64 {
        let now = self.day_start + at;
        let caps = super::reserve::effective_reserve_caps(&self.conn, "DEV-W", self.day_start, self.day_end, now);
        let quota = super::reserve::apply_reserve_cap(3600, caps.get("g").copied());
        let consumed = consumed_seconds_for_entity(&self.conn, "g", self.day_start, self.day_end).unwrap();
        (quota - consumed).max(0)
    }
}

#[test]
fn sync3_01_peer_batch_does_not_eat_local_share_before_refresh() {
    let t = Sync3::new();
    t.refresh(100, false); // sem uso: W fica com metade (1800)
    assert_eq!(t.remaining(100), 1800);
    t.use_("DEV-W", 100, 400); // W usa 300 s
    assert_eq!(t.remaining(400), 1500);
    t.use_("DEV-A", 200, 800); // chega o lote de A: 600 s
    assert_eq!(t.remaining(800), 1500, "o uso de A não pode sair da parte de W");
}

#[test]
fn sync3_02_remaining_never_rises_across_batches_and_ticks_without_refresh() {
    let t = Sync3::new();
    t.refresh(0, false);
    let mut last = t.remaining(0);
    let mut at = 0;
    for i in 0..10 {
        let (dev, len) = if i % 2 == 0 { ("DEV-W", 60) } else { ("DEV-A", 120) };
        t.use_(dev, at, at + len);
        at += len;
        let r = t.remaining(at);
        assert!(r <= last, "passo {i}: restante subiu {last} → {r}");
        last = r;
    }
    assert_eq!(last, 1800 - 5 * 60, "W só perde o próprio uso");
}

#[test]
fn sync3_03_refresh_after_batch_does_not_raise_remaining() {
    let t = Sync3::new();
    t.refresh(0, false);
    t.use_("DEV-W", 0, 300);
    t.use_("DEV-A", 0, 900);
    let before = t.remaining(900);
    t.refresh(900, false);
    let after = t.remaining(900);
    assert!(after <= before, "recálculo depois do lote não pode devolver tempo: {before} → {after}");
}

#[test]
fn sync3_04_offline_local_still_limited_to_own_share() {
    let t = Sync3::new();
    t.refresh(0, false);
    t.use_("DEV-W", 0, 1800); // W gasta a parte inteira sem sincronizar
    assert_eq!(t.remaining(1800), 0);
}

#[test]
fn sync3_05_overlapping_use_counts_once_and_never_negative() {
    let t = Sync3::new();
    t.refresh(0, false);
    t.use_("DEV-W", 0, 600);
    t.use_("DEV-A", 0, 600); // mesmo período nos dois
    assert_eq!(t.remaining(600), 1200);
    t.use_("DEV-A", 600, 3600); // A gasta todo o resto do grupo
    assert_eq!(t.remaining(3600), 0, "nunca passa da cota do grupo");
}

#[test]
fn sync3_06_legacy_caps_without_share_and_tighten_keep_static_cap() {
    let t = Sync3::new();
    // formato antigo gravado por versão anterior: só o teto
    t.conn
        .execute(
            "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('sync_reserve_caps', ?1, 0)",
            [format!(r#"{{"day_start_utc":{},"caps":{{"g":1800}}}}"#, t.day_start)],
        )
        .unwrap();
    t.use_("DEV-A", 0, 600);
    assert_eq!(t.remaining(600), 1200, "teto antigo = estático (comportamento anterior)");
    t.refresh(600, true); // apagamento detectado: só aperta
    assert!(t.remaining(600) <= 1200);
}

#[test]
fn sync3_07_caps_from_another_day_are_ignored() {
    let t = Sync3::new();
    t.refresh(0, false);
    // Gasta toda a parte de ontem; no dia seguinte o teto antigo é ignorado e congela a nova parte (1800, não 0 nem 3600).
    t.use_("DEV-W", 0, 1800);
    assert_eq!(t.remaining(1800), 0);
    let next = Sync3 { conn: t.conn, _path: t._path, day_start: t.day_start + 86_400, day_end: t.day_end + 86_400 };
    assert_eq!(next.remaining(10), 1800);
}

// ---- SYNC-4: parte congelada no dia; restante só cai com uso e recalcula apenas à meia-noite local ou edição explícita ----

struct Sync4 {
    conn: Connection,
    path: PathBuf,
    day_start: i64,
    day_end: i64,
    quota: i64,
    keys_a: DeviceKeys,
    next_seq_a: u64,
    last_hash_a: [u8; 32],
}

impl Sync4 {
    fn new_with_day(day_start: i64, day_end: i64, quota: i64) -> Self {
        let keys_a = DeviceKeys::generate().unwrap();
        let (conn, path) = open_m2_db("DEV-W", "SELF_CONTROL", "NONE");
        register_paired_device(&conn, "DEV-A", "A", "PEER", &keys_a.public_keys(), 10).unwrap();
        conn.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern, device_scope_json)
             VALUES ('g', 'Nuvem QA', ?2, 'SELF_CONTROL', ?1, 'GROUP', NULL, '[\"DEV-W\",\"DEV-A\"]')",
            rusqlite::params![day_start, quota],
        )
        .unwrap();
        Self {
            conn,
            path,
            day_start,
            day_end,
            quota,
            keys_a,
            next_seq_a: 1,
            last_hash_a: GENESIS_PREV_HASH,
        }
    }

    fn new() -> Self {
        let day_start = crate::holidays::to_days(2026, 11, 26) * 86_400 + 3 * 3600;
        Self::new_with_day(day_start, day_start + 86_400, 3600)
    }

    fn use_local(&self, start_abs: i64, end_abs: i64) {
        self.conn
            .execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                 VALUES (?1, 'g', 'DEV-W', ?2, ?3, 0)",
                rusqlite::params![format!("w_{start_abs}_{end_abs}"), start_abs, end_abs],
            )
            .unwrap();
    }

    fn peer_batch(&mut self, device_id: &str, keys: &DeviceKeys, created_at: i64, usages: &[(i64, i64)]) {
        let mut entries = Vec::new();
        let mut prev = if device_id == "DEV-A" { self.last_hash_a } else { GENESIS_PREV_HASH };
        let mut seq = if device_id == "DEV-A" {
            self.next_seq_a
        } else {
            remote_journal_head(&self.conn, device_id).unwrap().0 + 1
        };
        if device_id != "DEV-A" {
            prev = remote_journal_head(&self.conn, device_id).unwrap().1;
        }
        if usages.is_empty() {
            let e = JournalEntry::sign(
                keys,
                device_id,
                seq,
                prev,
                created_at,
                false,
                JournalPayload::TamperEvent {
                    at_utc: created_at,
                    tamper_kind: "ping".into(),
                    detail: "sync".into(),
                },
            )
            .unwrap();
            prev = e.entry_hash().unwrap();
            seq += 1;
            entries.push(e);
        } else {
            for (s, end) in usages {
                let e = JournalEntry::sign(
                    keys,
                    device_id,
                    seq,
                    prev,
                    created_at,
                    false,
                    JournalPayload::UsageInterval {
                        interval_id: format!("{device_id}_{s}_{end}"),
                        entity_id: "g".into(),
                        started_at_utc: *s,
                        ended_at_utc: *end,
                    },
                )
                .unwrap();
                prev = e.entry_hash().unwrap();
                seq += 1;
                entries.push(e);
            }
        }
        if device_id == "DEV-A" {
            self.next_seq_a = seq;
            self.last_hash_a = prev;
        }
        let batch = SyncBatch::new(device_id, 1, entries).unwrap();
        apply_remote_batch(&self.conn, &batch, created_at).unwrap();
    }

    fn refresh(&self, at_abs: i64, tighten: bool) {
        refresh_reserve_caps(
            &self.conn,
            "DEV-W",
            at_abs,
            self.day_start,
            self.day_end,
            tighten,
            &|_| Some(self.quota),
        )
        .unwrap();
    }

    fn remaining(&self, at_abs: i64) -> i64 {
        let caps = super::reserve::effective_reserve_caps(
            &self.conn,
            "DEV-W",
            self.day_start,
            self.day_end,
            at_abs,
        );
        let quota = super::reserve::apply_reserve_cap(self.quota, caps.get("g").copied());
        let consumed = consumed_seconds_for_entity(&self.conn, "g", self.day_start, self.day_end).unwrap();
        (quota - consumed).max(0)
    }

    fn share(&self) -> Option<i64> {
        super::reserve::load_reserve_caps(&self.conn)
            .shares
            .get("g")
            .map(|s| s.share_secs)
    }
}

impl Drop for Sync4 {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[test]
fn sync4_01_cloud_returns_midday_with_new_weights_share_and_remaining_do_not_change() {
    let mut t = Sync4::new();
    // Dia começa sem nuvem -> 1ª avaliação fixa divisão igual (1800 s).
    assert_eq!(t.remaining(t.day_start + 60), 1800);
    assert_eq!(t.share(), Some(1800));

    // W usa 70 s localmente -> cai exatamente 70 s.
    t.use_local(t.day_start + 60, t.day_start + 130);
    assert_eq!(t.remaining(t.day_start + 130), 1730);

    // Nuvem volta no meio do dia com histórico pesado de A nos últimos dias e rodada de refresh.
    let yest = t.day_start - 3600;
    let ka = t.keys_a.clone();
    t.peer_batch("DEV-A", &ka, yest, &[(yest - 6000, yest)]);
    t.refresh(t.day_start + 600, false);

    assert_eq!(t.share(), Some(1800), "nuvem no meio do dia não pode alterar a parte congelada");
    assert_eq!(t.remaining(t.day_start + 600), 1730, "restante não pode pular nem cair com pesos novos");
}

#[test]
fn sync4_02_rounds_without_usage_keep_identical_remaining() {
    let mut t = Sync4::new();
    let r0 = t.remaining(t.day_start + 10);
    assert_eq!(r0, 1800);
    let ka = t.keys_a.clone();
    for step in 1..=5 {
        let at = t.day_start + step * 300;
        t.peer_batch("DEV-A", &ka, at, &[]);
        t.refresh(at, false);
        assert_eq!(t.remaining(at), r0, "rodada {step} sem uso mudou restante");
    }
}

#[test]
fn sync4_03_local_70s_drops_exactly_70s_and_peer_usage_does_not_increase() {
    let mut t = Sync4::new();
    let ka = t.keys_a.clone();
    // Dia já começa com lote de ontem de A (pesos 3:1 -> A=2700, W=900).
    let yest = t.day_start - 7200;
    t.peer_batch("DEV-A", &ka, yest, &[(yest - 3000, yest)]);
    t.use_local(yest - 1000, yest);
    assert_eq!(t.remaining(t.day_start + 10), 900);
    assert_eq!(t.share(), Some(900));

    // Uso local de 70 s -> cai exatamente 70 s.
    t.use_local(t.day_start + 100, t.day_start + 170);
    assert_eq!(t.remaining(t.day_start + 170), 830);

    // Lote recebido de A (600 s hoje) não aumenta o restante de W (nem o reduz abaixo de 830).
    t.peer_batch("DEV-A", &ka, t.day_start + 800, &[(t.day_start + 200, t.day_start + 800)]);
    t.refresh(t.day_start + 800, false);
    assert_eq!(t.remaining(t.day_start + 800), 830);
}

#[test]
fn sync4_04_peer_usage_hitting_quota_drops_remaining_to_zero_and_never_rises() {
    let mut t = Sync4::new();
    assert_eq!(t.remaining(t.day_start + 10), 1800);
    t.use_local(t.day_start + 10, t.day_start + 80); // 70 s
    assert_eq!(t.remaining(t.day_start + 80), 1730);

    // Outro aparelho consome o restante da cota (total >= 3600 s).
    let ka = t.keys_a.clone();
    t.peer_batch("DEV-A", &ka, t.day_start + 3700, &[(t.day_start + 80, t.day_start + 3700)]);
    t.refresh(t.day_start + 3700, false);
    assert_eq!(t.remaining(t.day_start + 3700), 0);

    // Rodadas seguintes nunca devolvem tempo.
    t.refresh(t.day_start + 4000, false);
    assert_eq!(t.remaining(t.day_start + 4000), 0);
}

#[test]
fn sync4_05_local_midnight_rollover_minus03_and_dst_recalculates_once() {
    // Parte A: fuso -03:00 (2026-11-26 00:00 -03 = 2026-11-26 03:00 UTC).
    let d1_start = crate::holidays::to_days(2026, 11, 26) * 86_400 + 3 * 3600;
    let d1_end = d1_start + 86_400;
    let mut t = Sync4::new_with_day(d1_start, d1_end, 3600);
    assert_eq!(t.remaining(d1_start + 60), 1800);

    // Durante o dia 1 (inclusive 00:01 UTC = 21:01 -03 e 02:59:59 UTC = 23:59:59 -03), NÃO recalcula.
    let ka = t.keys_a.clone();
    t.use_local(d1_start + 100, d1_start + 1000); // W = 900 s
    t.peer_batch("DEV-A", &ka, d1_start + 3000, &[(d1_start + 100, d1_start + 2800)]); // A = 2700 s (3:1)
    let utc_midnight = d1_start + 21 * 3600;
    t.refresh(utc_midnight + 60, false);
    assert_eq!(t.share(), Some(1800), "meia-noite UTC não é meia-noite local -03");
    t.refresh(d1_end - 1, false);
    assert_eq!(t.share(), Some(1800), "23:59:59 -03 ainda é o mesmo dia");

    // Virou meia-noite -03 (d1_end): recalcula UMA vez com pesos 3:1 (W = 900, A = 2700).
    t.day_start = d1_end;
    t.day_end = d1_end + 86_400;
    assert_eq!(t.remaining(t.day_start + 10), 900);
    assert_eq!(t.share(), Some(900));

    // Mais uso no dia 2 + refresh não muda a parte congelada do dia 2.
    t.peer_batch("DEV-A", &ka, t.day_start + 500, &[(t.day_start + 100, t.day_start + 500)]);
    t.refresh(t.day_start + 500, false);
    assert_eq!(t.share(), Some(900));

    // Parte B: horário de verão — dia de 23h (avança 1h) e dia de 25h (atrasa 1h).
    let dst_spring_start = crate::holidays::to_days(2026, 3, 8) * 86_400 + 5 * 3600;
    let dst_spring_end = dst_spring_start + 23 * 3600;
    let mut dst = Sync4::new_with_day(dst_spring_start, dst_spring_end, 3600);
    let kd = dst.keys_a.clone();
    assert_eq!(dst.share().or_else(|| { dst.remaining(dst_spring_start + 10); dst.share() }), Some(1800));
    dst.use_local(dst_spring_start + 100, dst_spring_start + 1000); // 900 s
    dst.peer_batch("DEV-A", &kd, dst_spring_start + 3000, &[(dst_spring_start + 100, dst_spring_start + 2800)]); // 2700 s
    // Após 23h reais já é meia-noite local do dia seguinte (dia de 23h)!
    dst.day_start = dst_spring_end;
    dst.day_end = dst_spring_end + 86_400;
    assert_eq!(dst.remaining(dst.day_start + 5), 900, "dia de 23h deve virar após 23h");

    // Dia de 25h (volta 1h): com 24h decorridas ainda é o mesmo dia; só vira após 25h.
    let fall_start = dst.day_end;
    let fall_end = fall_start + 25 * 3600;
    dst.day_start = fall_start;
    dst.day_end = fall_end;
    dst.use_local(fall_start + 100, fall_start + 2800); // W = 2700 s
    dst.peer_batch("DEV-A", &kd, fall_start + 3000, &[(fall_start + 100, fall_start + 1000)]); // A = 900 s
    let _ = dst.remaining(fall_start + 60);
    let share_fall = dst.share();
    dst.refresh(fall_start + 24 * 3600 + 60, false);
    assert_eq!(dst.share(), share_fall, "dia de 25h não pode virar com 24h");
    dst.day_start = fall_end;
    dst.day_end = fall_end + 86_400;
    assert_ne!(dst.remaining(dst.day_start + 5), share_fall.unwrap(), "dia de 25h deve virar após 25h");
}

#[test]
fn sync4_06_removed_or_revoked_device_in_scope_excluded_and_sum_le_quota() {
    let keys_a = DeviceKeys::generate().unwrap();
    let keys_old = DeviceKeys::generate().unwrap();
    let (conn_w, path_w) = open_m2_db("DEV-W", "SELF_CONTROL", "NONE");
    let (conn_a, path_a) = open_m2_db("DEV-A", "SELF_CONTROL", "NONE");
    let keys_w = DeviceKeys::generate().unwrap();
    let day_start = 1_800_000_000i64;
    let day_end = day_start + 86_400;

    // Escopo inclui DEV-45F2 (antigo) e DEV-GHOST (desconhecido).
    for (conn, peer_id, peer_keys) in [
        (&conn_w, "DEV-A", keys_a.public_keys()),
        (&conn_a, "DEV-W", keys_w.public_keys()),
    ] {
        register_paired_device(conn, peer_id, peer_id, "PEER", &peer_keys, 10).unwrap();
        register_paired_device(conn, "DEV-45F2", "Antigo", "PEER", &keys_old.public_keys(), 10).unwrap();
        conn.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern, device_scope_json)
             VALUES ('g', 'Nuvem QA', 3600, 'SELF_CONTROL', ?1, 'GROUP', NULL, '[\"DEV-W\",\"DEV-A\",\"DEV-45F2\",\"DEV-GHOST\"]')",
            [day_start],
        )
        .unwrap();
    }

    // Em W: DEV-45F2 foi revogado localmente. Em A: DEV-45F2 ainda não foi revogado localmente,
    // mas não existe mais na lista da nuvem (`sync_cloud_devices`).
    super::merge::revoke_paired_device(&conn_w, "DEV-45F2").unwrap();
    set_cfg(&conn_a, "sync_cloud_devices", r#"["DEV-A","DEV-W"]"#);

    let caps_w = refresh_reserve_caps(&conn_w, "DEV-W", day_start + 10, day_start, day_end, false, &|_| Some(3600)).unwrap();
    let caps_a = refresh_reserve_caps(&conn_a, "DEV-A", day_start + 10, day_start, day_end, false, &|_| Some(3600)).unwrap();
    let share_w = caps_w.shares.get("g").map(|s| s.share_secs).unwrap_or(0);
    let share_a = caps_a.shares.get("g").map(|s| s.share_secs).unwrap_or(0);
    assert_eq!(share_w, 1800, "W deve dividir só entre 2 ativos");
    assert_eq!(share_a, 1800, "A deve ignorar DEV-45F2 ausente na nuvem");
    assert!(share_w + share_a <= 3600);

    drop(conn_w);
    drop(conn_a);
    let _ = std::fs::remove_file(path_w);
    let _ = std::fs::remove_file(path_a);
}

#[test]
fn sync4_07_missing_yesterday_batch_falls_back_to_equal_split_sum_le_quota() {
    let day_start = crate::holidays::to_days(2026, 11, 26) * 86_400 + 3 * 3600;
    let day_end = day_start + 86_400;
    let keys_a = DeviceKeys::generate().unwrap();
    let keys_c = DeviceKeys::generate().unwrap();
    let (conn, path) = open_m2_db("DEV-W", "SELF_CONTROL", "NONE");
    register_paired_device(&conn, "DEV-A", "A", "PEER", &keys_a.public_keys(), 10).unwrap();
    register_paired_device(&conn, "DEV-C", "C", "PEER", &keys_c.public_keys(), 10).unwrap();

    // Cota 100 s para 3 aparelhos -> 100 / 3 = 33 s (arredondado para baixo, 33*3 = 99 <= 100).
    conn.execute(
        "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern, device_scope_json)
         VALUES ('g', 'Grupo 3', 100, 'SELF_CONTROL', ?1, 'GROUP', NULL, '[\"DEV-W\",\"DEV-A\",\"DEV-C\"]')",
        [day_start],
    )
    .unwrap();

    // W teve muito uso nos últimos 7 dias e A mandou lote de ontem, mas C NÃO mandou lote de ontem.
    let yest = day_start - 3600;
    conn.execute(
        "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
         VALUES ('w_prev', 'g', 'DEV-W', ?1, ?2, 0)",
        rusqlite::params![yest - 5000, yest],
    )
    .unwrap();
    let e_a = JournalEntry::sign(
        &keys_a,
        "DEV-A",
        1,
        GENESIS_PREV_HASH,
        yest,
        false,
        JournalPayload::UsageInterval {
            interval_id: "a_yest".into(),
            entity_id: "g".into(),
            started_at_utc: yest - 100,
            ended_at_utc: yest,
        },
    )
    .unwrap();
    apply_remote_batch(&conn, &SyncBatch::new("DEV-A", 1, vec![e_a]).unwrap(), yest).unwrap();

    // C só tem lote de 2 dias atrás (não de ontem).
    let two_days_ago = day_start - 86_400 - 3600;
    let e_c = JournalEntry::sign(
        &keys_c,
        "DEV-C",
        1,
        GENESIS_PREV_HASH,
        two_days_ago,
        false,
        JournalPayload::UsageInterval {
            interval_id: "c_old".into(),
            entity_id: "g".into(),
            started_at_utc: two_days_ago - 100,
            ended_at_utc: two_days_ago,
        },
    )
    .unwrap();
    apply_remote_batch(&conn, &SyncBatch::new("DEV-C", 1, vec![e_c]).unwrap(), two_days_ago).unwrap();

    let caps = refresh_reserve_caps(&conn, "DEV-W", day_start + 10, day_start, day_end, false, &|_| Some(100)).unwrap();
    let share = caps.shares.get("g").map(|s| s.share_secs).expect("deve gravar parte");
    assert_eq!(share, 33, "sem lote de ontem de C -> divisão igual 100/3 arredondada para baixo");
    assert!(share * 3 <= 100);

    drop(conn);
    let _ = std::fs::remove_file(path);
}

#[test]
fn sync4_08_midday_quota_edit_recalculates_once_then_freezes() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db_file = std::env::temp_dir()
        .join(format!("chronos_sync4_08_{}.db", std::process::id()))
        .to_string_lossy()
        .into_owned();
    let _ = std::fs::remove_file(&db_file);
    crate::db::init_db(&db_file).expect("init temp db");
    crate::db::set_config("device_id", "DEV-W").unwrap();
    crate::db::set_config("app_mode", "SELF_CONTROL").unwrap();
    crate::db::set_config("device_role", "NONE").unwrap();

    let keys_a = DeviceKeys::generate().unwrap();
    let keys_w = DeviceKeys::generate().unwrap();
    let now = crate::trusted_time::now_secs();
    {
        let conn = crate::db::get_conn().lock();
        register_paired_device(&conn, "DEV-A", "A", "PEER", &keys_a.public_keys(), 10).unwrap();
    }

    crate::engine::save_rule("g_edit", "Grupo Edit", 3600, "SELF_CONTROL", "SITE", "example.com", None, None).unwrap();
    {
        let conn = crate::db::get_conn().lock();
        conn.execute(
            "UPDATE rules SET device_scope_json = '[\"DEV-W\",\"DEV-A\"]' WHERE entity_id = 'g_edit'",
            [],
        )
        .unwrap();
        let (ds, de, _) = crate::db::local_day_bounds_and_date(&conn, now);
        refresh_reserve_caps(&conn, "DEV-W", ds + 60, ds, de, false, &|_| Some(3600)).unwrap();
        conn.execute(
            "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
             VALUES ('w1', 'g_edit', 'DEV-W', ?1, ?2, 0)",
            rusqlite::params![ds + 60, ds + 260],
        )
        .unwrap();
    }

    let d1 = crate::engine::evaluate_foreground("example.com", now);
    assert_eq!(d1.remaining_seconds, 1600);

    // Edição explícita de cota no meio do dia (3600 -> 7200) recalcula UMA vez para 3600 (3600 - 200 = 3400).
    let res = crate::engine::update_quota_ratchet("g_edit", 7200);
    assert!(res.success, "{}", res.message);
    let d2 = crate::engine::evaluate_foreground("example.com", now);
    assert_eq!(d2.remaining_seconds, 3400, "edição de cota deve recalcular a parte uma vez");

    // Rodada de nuvem seguinte com lote de ontem de A NÃO muda a parte recém-calculada.
    {
        let conn = crate::db::get_conn().lock();
        let (ds, de, _) = crate::db::local_day_bounds_and_date(&conn, now);
        let yest = ds - 3600;
        let e = JournalEntry::sign(
            &keys_a,
            "DEV-A",
            1,
            GENESIS_PREV_HASH,
            yest,
            false,
            JournalPayload::UsageInterval {
                interval_id: "a_y".into(),
                entity_id: "g_edit".into(),
                started_at_utc: yest - 3000,
                ended_at_utc: yest,
            },
        )
        .unwrap();
        apply_remote_batch(&conn, &SyncBatch::new("DEV-A", 1, vec![e]).unwrap(), yest).unwrap();
        refresh_reserve_caps(&conn, "DEV-W", now, ds, de, false, &|_| Some(7200)).unwrap();
    }
    let d3 = crate::engine::evaluate_foreground("example.com", now);
    assert_eq!(d3.remaining_seconds, 3400, "após recálculo explícito volta a ficar congelada");

    // Também testa copiar o grupo para um 3º aparelho (mudança de escopo) -> recalcula uma vez (7200/3 - 200 = 2200).
    let keys_c = DeviceKeys::generate().unwrap();
    {
        let conn = crate::db::get_conn().lock();
        register_paired_device(&conn, "DEV-C", "C", "PEER", &keys_c.public_keys(), 10).unwrap();
        copy_rule_to_device(&conn, &keys_w, "DEV-W", "g_edit", "DEV-C", now).unwrap();
    }
    let d4 = crate::engine::evaluate_foreground("example.com", now);
    assert_eq!(d4.remaining_seconds, 2200, "mudar escopo deve recalcular uma vez");

    let _ = std::fs::remove_file(db_file);
}

#[test]
fn sync4_09_legacy_corrupted_or_other_day_caps_do_not_break_and_freeze() {
    for raw in [
        "{corrompido!!!",
        r#"{"caps":{"g":999}}"#,
        &format!(r#"{{"day_start_utc":{},"caps":{{"g":999}}}}"#, 1_000_000),
    ] {
        let mut t = Sync4::new();
        t.conn
            .execute(
                "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('sync_reserve_caps', ?1, 0)",
                [raw],
            )
            .unwrap();
        assert_eq!(t.remaining(t.day_start + 10), 1800, "raw={raw}");
        assert_eq!(t.share(), Some(1800), "deve congelar a partir de agora para raw={raw}");
        let ka = t.keys_a.clone();
        t.peer_batch("DEV-A", &ka, t.day_start - 3600, &[(t.day_start - 7200, t.day_start - 3600)]);
        t.refresh(t.day_start + 120, false);
        assert_eq!(t.remaining(t.day_start + 120), 1800);
    }

    // Formato antigo com o mesmo dia e sem `shares`: não quebra e congela ao sincronizar.
    let mut t = Sync4::new();
    t.conn
        .execute(
            "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('sync_reserve_caps', ?1, 0)",
            [format!(r#"{{"day_start_utc":{},"caps":{{"g":1500}}}}"#, t.day_start)],
        )
        .unwrap();
    assert_eq!(t.remaining(t.day_start + 10), 1500);
    t.refresh(t.day_start + 20, false);
    assert!(t.share().is_some(), "deve migrar e congelar a parte");
    assert!(t.remaining(t.day_start + 20) <= 1500);
    let ka = t.keys_a.clone();
    t.peer_batch("DEV-A", &ka, t.day_start + 300, &[(t.day_start + 100, t.day_start + 300)]);
    t.refresh(t.day_start + 300, false);
    assert!(t.remaining(t.day_start + 300) <= 1500);
}

#[test]
fn sync4_10_clock_going_backwards_does_not_recalculate_or_raise_remaining() {
    let mut t = Sync4::new();
    let d2_start = t.day_start;
    let d2_end = t.day_end;
    assert_eq!(t.remaining(d2_start + 10), 1800);
    t.use_local(d2_start + 10, d2_start + 510); // 500 s usados no dia 2
    assert_eq!(t.remaining(d2_start + 510), 1300);

    // Relógio volta para o dia anterior (D1 < D2): não recalcula nem sobe o restante!
    t.day_start = d2_start - 86_400;
    t.day_end = d2_start;
    t.refresh(t.day_start + 100, false);
    assert_eq!(
        super::reserve::load_reserve_caps(&t.conn).day_start_utc,
        d2_start,
        "não deve sobrescrever o dia mais novo"
    );
    assert!(
        t.remaining(t.day_start + 100) <= 1300,
        "relógio voltando ao dia anterior não pode subir o restante (got {})",
        t.remaining(t.day_start + 100)
    );
    let _ = d2_end;
}

#[test]
fn sync4_11_zero_quota_or_blocked_group_no_split_zero_remaining() {
    let t = Sync4::new_with_day(1_800_000_000, 1_800_086_400, 0);
    t.refresh(t.day_start + 10, false);
    assert_eq!(t.share(), None);
    assert_eq!(t.remaining(t.day_start + 10), 0);

    // Grupo bloqueado completamente com cota nominal > 0 também não divide e tem restante 0.
    t.conn
        .execute("UPDATE rules SET daily_quota_seconds = 3600, is_blocked_completely = 1 WHERE entity_id = 'g'", [])
        .unwrap();
    let caps = super::reserve::effective_reserve_caps(&t.conn, "DEV-W", t.day_start, t.day_end, t.day_start + 20);
    assert!(!caps.contains_key("g"));
    assert_eq!(t.share(), None);
}

fn save_raw_reserve_caps(conn: &Connection, day_start: i64, day_end: i64, cap: i64, share: i64, at_utc: i64) {
    let val = format!(
        r#"{{"day_start_utc":{day_start},"day_end_utc":{day_end},"caps":{{"g":{cap}}},"shares":{{"g":{{"share_secs":{share},"at_utc":{at_utc}}}}}}}"#
    );
    set_cfg(conn, super::reserve::RESERVE_CAPS_KEY, &val);
}

fn new_sync4_in_isolated_dir(prefix: &str, day_start: i64, day_end: i64, quota: i64) -> (Sync4, PathBuf) {
    let n = SEQ_M2.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("chronos_m2_{prefix}_{}_{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("chronos.db");
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         CREATE TABLE IF NOT EXISTS app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_utc INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS rules (
            entity_id TEXT PRIMARY KEY,
            display_name TEXT NOT NULL,
            daily_quota_seconds INTEGER NOT NULL,
            is_blocked_completely INTEGER NOT NULL DEFAULT 0,
            mode TEXT NOT NULL,
            ratchet_locked_until_utc INTEGER,
            updated_at_utc INTEGER NOT NULL,
            target_type TEXT NOT NULL DEFAULT 'APP',
            pattern TEXT,
            weekend_quota_seconds INTEGER,
            schedule_json TEXT,
            reason TEXT,
            icon TEXT
         );
         CREATE TABLE IF NOT EXISTS usage_intervals (
            interval_id TEXT PRIMARY KEY,
            entity_id TEXT NOT NULL,
            device_id TEXT NOT NULL,
            started_at_utc INTEGER NOT NULL,
            ended_at_utc INTEGER NOT NULL,
            synced INTEGER NOT NULL DEFAULT 0,
            FOREIGN KEY (entity_id) REFERENCES rules (entity_id)
         );",
    )
    .unwrap();
    crate::db::migrate_sync_tables(&conn).unwrap();
    set_cfg(&conn, "device_id", "DEV-W");
    set_cfg(&conn, "app_mode", "SELF_CONTROL");
    set_cfg(&conn, "device_role", "NONE");
    let keys_a = DeviceKeys::generate().unwrap();
    register_paired_device(&conn, "DEV-A", "A", "PEER", &keys_a.public_keys(), 10).unwrap();
    conn.execute(
        "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern, device_scope_json)
         VALUES ('g', 'Nuvem QA', ?2, 'SELF_CONTROL', ?1, 'GROUP', NULL, '[\"DEV-W\",\"DEV-A\"]')",
        rusqlite::params![day_start, quota],
    )
    .unwrap();
    let s = Sync4 {
        conn,
        path: db_path,
        day_start,
        day_end,
        quota,
        keys_a,
        next_seq_a: 1,
        last_hash_a: GENESIS_PREV_HASH,
    };
    (s, dir)
}

#[test]
fn sync4_12_future_d_plus_2_caps_with_110s_usage_resets_to_share() {
    let day_start = crate::holidays::to_days(2026, 12, 6) * 86_400 + 3 * 3600;
    let day_end = day_start + 86_400;
    let (t, dir) = new_sync4_in_isolated_dir("rf12", day_start, day_end, 3600);
    let d2_start = day_start + 2 * 86_400;
    let d2_end = d2_start + 86_400;
    save_raw_reserve_caps(&t.conn, d2_start, d2_end, 1800, 1800, d2_start + 10);
    t.use_local(day_start + 10, day_start + 120); // 110 s usados hoje

    let eff = super::reserve::effective_reserve_caps(&t.conn, "DEV-W", day_start, day_end, day_start + 120);
    assert_eq!(eff.get("g").copied(), Some(1800), "teto de hoje deve ser a parte (1800), não 1910");
    assert_eq!(t.remaining(day_start + 120), 1690, "restante deve cair para 1690, não ficar em 1800 fixo");
    assert_eq!(super::reserve::load_reserve_caps(&t.conn).day_start_utc, day_start);
    drop(t);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn sync4_13_future_d_plus_2_caps_with_1700s_usage_leaves_100s() {
    let day_start = crate::holidays::to_days(2026, 12, 6) * 86_400 + 3 * 3600;
    let day_end = day_start + 86_400;
    let (t, dir) = new_sync4_in_isolated_dir("rf13", day_start, day_end, 3600);
    let d2_start = day_start + 2 * 86_400;
    let d2_end = d2_start + 86_400;
    save_raw_reserve_caps(&t.conn, d2_start, d2_end, 1800, 1800, d2_start + 10);
    t.use_local(day_start + 10, day_start + 1710); // 1700 s usados hoje

    assert_eq!(t.remaining(day_start + 1710), 100, "com 1700s usados, restante deve ser 100");
    drop(t);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn sync4_14_yesterday_d_minus_1_refreezes_today_without_tamper() {
    let day_start = crate::holidays::to_days(2026, 12, 6) * 86_400 + 3 * 3600;
    let day_end = day_start + 86_400;
    let (t, dir) = new_sync4_in_isolated_dir("rf14", day_start, day_end, 3600);
    save_raw_reserve_caps(&t.conn, day_start - 86_400, day_start, 900, 900, day_start - 86_000);

    assert_eq!(t.remaining(day_start + 60), 1800);
    assert_eq!(t.share(), Some(1800));
    assert_eq!(super::reserve::load_reserve_caps(&t.conn).day_start_utc, day_start);
    let events = crate::vault::read_tamper_events_from(&dir.join("tamper.log"), 10);
    assert!(events.is_empty(), "virada D-1 -> D não pode registrar burla: {events:?}");
    drop(t);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn sync4_15_today_caps_remain_unchanged() {
    let day_start = crate::holidays::to_days(2026, 12, 6) * 86_400 + 3 * 3600;
    let day_end = day_start + 86_400;
    let (t, dir) = new_sync4_in_isolated_dir("rf15", day_start, day_end, 3600);
    save_raw_reserve_caps(&t.conn, day_start, day_end, 1200, 1200, day_start + 10);

    t.refresh(day_start + 200, false);
    assert_eq!(t.share(), Some(1200));
    assert_eq!(t.remaining(day_start + 200), 1200);
    let events = crate::vault::read_tamper_events_from(&dir.join("tamper.log"), 10);
    assert!(events.is_empty());
    drop(t);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn sync4_16_legitimate_timezone_shift_utc_minus3_to_plus14_same_instant_no_tamper() {
    // Instante real: 2026-12-06 11:00:00 UTC.
    // Em UTC+14 é 2026-12-07 01:00 (dia local inicia em 2026-12-06 10:00 UTC).
    // Em UTC-3 é 2026-12-06 08:00 (dia local inicia em 2026-12-06 03:00 UTC).
    // Em UTC-12 é 2026-12-05 23:00 (dia local inicia em 2026-12-05 12:00 UTC — 2 datas de diferença!).
    let utc_day0 = crate::holidays::to_days(2026, 12, 6) * 86_400;
    let now_utc = utc_day0 + 11 * 3600;
    let start_plus14 = utc_day0 + 10 * 3600;
    let end_plus14 = start_plus14 + 86_400;
    let start_minus3 = utc_day0 + 3 * 3600;
    let end_minus3 = start_minus3 + 86_400;
    let start_minus12 = utc_day0 - 12 * 3600;
    let end_minus12 = start_minus12 + 86_400;

    // 1) UTC-3 -> UTC+14 no mesmo instante
    let (t1, dir1) = new_sync4_in_isolated_dir("rf16a", start_minus3, end_minus3, 3600);
    save_raw_reserve_caps(&t1.conn, start_minus3, end_minus3, 1800, 1800, now_utc - 60);
    refresh_reserve_caps(&t1.conn, "DEV-W", now_utc, start_plus14, end_plus14, false, &|_| Some(3600)).unwrap();
    let _ = super::reserve::effective_reserve_caps(&t1.conn, "DEV-W", start_plus14, end_plus14, now_utc);
    let events1 = crate::vault::read_tamper_events_from(&dir1.join("tamper.log"), 10);
    assert!(events1.is_empty(), "fuso UTC-3 -> UTC+14 não deve registrar burla: {events1:?}");
    drop(t1);
    let _ = std::fs::remove_dir_all(dir1);

    // 2) UTC+14 -> UTC-3 e UTC+14 -> UTC-12 no mesmo instante (data gravada parece 1 ou 2 dias à frente, mas start <= now_utc)
    let (t2, dir2) = new_sync4_in_isolated_dir("rf16b", start_minus12, end_minus12, 3600);
    save_raw_reserve_caps(&t2.conn, start_plus14, end_plus14, 1800, 1800, now_utc - 60);
    refresh_reserve_caps(&t2.conn, "DEV-W", now_utc, start_minus3, end_minus3, false, &|_| Some(3600)).unwrap();
    let eff_m3 = super::reserve::effective_reserve_caps(&t2.conn, "DEV-W", start_minus3, end_minus3, now_utc);
    assert!(eff_m3.get("g").copied().unwrap_or(0) <= 1800);
    refresh_reserve_caps(&t2.conn, "DEV-W", now_utc, start_minus12, end_minus12, false, &|_| Some(3600)).unwrap();
    let eff_m12 = super::reserve::effective_reserve_caps(&t2.conn, "DEV-W", start_minus12, end_minus12, now_utc);
    assert!(eff_m12.get("g").copied().unwrap_or(0) <= 1800);
    let events2 = crate::vault::read_tamper_events_from(&dir2.join("tamper.log"), 10);
    assert!(events2.is_empty(), "fuso UTC+14 -> UTC-3/UTC-12 no mesmo instante não deve registrar burla: {events2:?}");
    drop(t2);
    let _ = std::fs::remove_dir_all(dir2);
}

#[test]
fn sync4_17_clock_forward_reserve_tamper_logged_once() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let day_start = crate::holidays::to_days(2026, 12, 6) * 86_400 + 3 * 3600;
    let day_end = day_start + 86_400;
    let (t, dir) = new_sync4_in_isolated_dir("rf17", day_start, day_end, 3600);
    struct VaultGuard {
        prev_vault: Option<std::ffi::OsString>,
        prev_prog_data: Option<std::ffi::OsString>,
    }
    impl Drop for VaultGuard {
        fn drop(&mut self) {
            match &self.prev_vault {
                Some(v) => unsafe { std::env::set_var("CHRONOS_VAULT_DIR", v) },
                None => unsafe { std::env::remove_var("CHRONOS_VAULT_DIR") },
            }
            match &self.prev_prog_data {
                Some(v) => unsafe { std::env::set_var("CHRONOS_PROGRAM_DATA_DIR", v) },
                None => unsafe { std::env::remove_var("CHRONOS_PROGRAM_DATA_DIR") },
            }
        }
    }
    let _vg = VaultGuard {
        prev_vault: std::env::var_os("CHRONOS_VAULT_DIR"),
        prev_prog_data: std::env::var_os("CHRONOS_PROGRAM_DATA_DIR"),
    };
    unsafe { std::env::remove_var("CHRONOS_VAULT_DIR") };
    unsafe { std::env::remove_var("CHRONOS_PROGRAM_DATA_DIR") };

    let d2_start = day_start + 2 * 86_400;
    let d2_end = d2_start + 86_400;
    save_raw_reserve_caps(&t.conn, d2_start, d2_end, 1800, 1800, d2_start + 10);

    // Múltiplas avaliações/refresh seguidos devem descartar na 1ª e registrar a burla UMA única vez.
    let _ = super::reserve::effective_reserve_caps(&t.conn, "DEV-W", day_start, day_end, day_start + 60);
    let _ = super::reserve::effective_reserve_caps(&t.conn, "DEV-W", day_start, day_end, day_start + 61);
    refresh_reserve_caps(&t.conn, "DEV-W", day_start + 62, day_start, day_end, false, &|_| Some(3600)).unwrap();
    super::reserve::recalculate_reserve_caps_on_conn(&t.conn, None, day_start + 63).unwrap();

    let events = crate::vault::read_tamper_events_from(&dir.join("tamper.log"), 10);
    let fwd: Vec<_> = events.iter().filter(|e| e.kind == "clock_forward_reserve").collect();
    assert_eq!(fwd.len(), 1, "esperado exatamente 1 evento clock_forward_reserve, obtido: {events:?}");

    drop(t);
    let _ = std::fs::remove_dir_all(dir);
}

// MULTI M3-3: "Nova regra para <pessoa>" nasce valendo só no responsável + aparelhos daquela pessoa.
#[test]
fn m33_new_parental_rule_scoped_to_person_devices() {
    let k = DeviceKeys::generate().unwrap();
    let (conn, path) = open_m2_db("DEV-PAI", "PARENTAL", "PARENT");
    register_paired_device(&conn, "DEV-PEDRO", "Celular do Pedro", "CHILD", &k.public_keys(), 10).unwrap();
    register_paired_device(&conn, "DEV-LAURA", "Tablet da Laura", "CHILD", &k.public_keys(), 10).unwrap();
    register_paired_device(&conn, "DEV-OUTRO-PAI", "PC da Ana", "PEER", &k.public_keys(), 10).unwrap();
    let now = 1_800_000_000i64;
    let pedro = vec!["DEV-PEDRO".to_string(), "DEV-NAO-EXISTE".to_string(), "DEV-OUTRO-PAI".to_string()];
    crate::engine::save_rule_on_conn_scoped(
        &conn, "jogos", "Jogos", 3600, "PARENTAL", "SITE", "roblox.com", None, None, now, Some(&pedro),
    )
    .unwrap();
    let snap = load_rule_snapshot(&conn, "jogos").unwrap().unwrap();
    // só CHILD conhecido e não revogado entra; desconhecido e PEER ficam de fora
    assert_eq!(snap.device_scope, Some(vec!["DEV-PAI".to_string(), "DEV-PEDRO".to_string()]));

    // sem escopo de pessoa: comportamento antigo (todos os filhos)
    crate::engine::save_rule_on_conn_scoped(
        &conn, "redes", "Redes", 3600, "PARENTAL", "SITE", "instagram.com", None, None, now, None,
    )
    .unwrap();
    let all = load_rule_snapshot(&conn, "redes").unwrap().unwrap().device_scope.unwrap();
    assert!(all.contains(&"DEV-PEDRO".to_string()) && all.contains(&"DEV-LAURA".to_string()));

    // regra que já existe mantém o escopo dela (editar pela tela da Laura não tira o Pedro)
    let laura = vec!["DEV-LAURA".to_string()];
    crate::engine::save_rule_on_conn_scoped(
        &conn, "jogos", "Jogos", 1800, "PARENTAL", "SITE", "roblox.com", None, None, now + 5, Some(&laura),
    )
    .unwrap();
    let snap = load_rule_snapshot(&conn, "jogos").unwrap().unwrap();
    assert_eq!(snap.device_scope, Some(vec!["DEV-PAI".to_string(), "DEV-PEDRO".to_string()]));
    assert_eq!(snap.daily_quota_seconds, 1800);

    drop(conn);
    let _ = std::fs::remove_file(path);
}

// M3-5c: regra parental entre dois responsáveis e o filho.
#[test]
fn m35c_parental_rule_between_two_guardians_and_child() {
    let (kp, km, kf) = (DeviceKeys::generate().unwrap(), DeviceKeys::generate().unwrap(), DeviceKeys::generate().unwrap());
    let (pai, p1) = open_m2_db("DEV-PAI", "PARENTAL", "PARENT");
    let (mae, p2) = open_m2_db("DEV-MAE", "PARENTAL", "PARENT");
    let (filho, p3) = open_m2_db("DEV-FILHO", "PARENTAL", "CHILD");
    register_paired_device(&pai, "DEV-MAE", "PC da Mãe", "PARENT", &km.public_keys(), 10).unwrap();
    register_paired_device(&pai, "DEV-FILHO", "Tablet", "CHILD", &kf.public_keys(), 10).unwrap();
    register_paired_device(&mae, "DEV-PAI", "PC do Pai", "PARENT", &kp.public_keys(), 10).unwrap();
    register_paired_device(&mae, "DEV-FILHO", "Tablet", "CHILD", &kf.public_keys(), 10).unwrap();
    register_paired_device(&filho, "DEV-PAI", "PC do Pai", "PARENT", &kp.public_keys(), 10).unwrap();
    register_paired_device(&filho, "DEV-MAE", "PC da Mãe", "PARENT", &km.public_keys(), 10).unwrap();
    let now = 1_800_000_000i64;
    let scope = vec!["DEV-FILHO".to_string()];
    crate::engine::save_rule_on_conn_scoped(
        &pai, "jogos", "Jogos", 3600, "PARENTAL", "SITE", "roblox.com", None, None, now, Some(&scope),
    )
    .unwrap();
    sync_step(&pai, &kp, "DEV-PAI", &mae, now + 1);
    sync_step(&pai, &kp, "DEV-PAI", &filho, now + 1);
    let quota = |c: &Connection| load_rule_snapshot(c, "jogos").unwrap().map(|r| r.daily_quota_seconds);
    assert_eq!(quota(&mae), Some(3600), "a mãe vê a regra do pai");
    assert_eq!(quota(&filho), Some(3600));
    // A mãe afrouxa: vale no filho e volta para o pai.
    crate::engine::save_rule_on_conn_scoped(
        &mae, "jogos", "Jogos", 7200, "PARENTAL", "SITE", "roblox.com", None, None, now + 10, Some(&scope),
    )
    .unwrap();
    sync_step(&mae, &km, "DEV-MAE", &filho, now + 11);
    sync_step(&mae, &km, "DEV-MAE", &pai, now + 11);
    assert_eq!(quota(&filho), Some(7200), "filho aceita a regra do 2º responsável");
    assert_eq!(quota(&pai), Some(7200));
    let on_filho = load_rule_snapshot(&filho, "jogos").unwrap().unwrap();
    assert!(super::merge::rule_applies_to_device(on_filho.device_scope.as_deref(), "DEV-FILHO"));
    for (c, p) in [(pai, p1), (mae, p2), (filho, p3)] {
        drop(c);
        let _ = std::fs::remove_file(p);
    }
}

/// SWARM 23/12 (G-sync): regra sem lista de aparelhos (= vale em todos, ex.: importada de backup).
/// Um par comum que manda a mesma regra só para ele não pode tirá-la daqui com Anti-Burla ligado.
#[test]
fn gsync_peer_cannot_scope_out_unscoped_rule_under_anti_cheat() {
    let keys = DeviceKeys::generate().unwrap();
    let now = 1_800_000_000i64;
    let run = |local_ac: bool, origin_ac: bool, ratchet: Option<i64>, scope: Vec<&str>| -> (bool, usize) {
        let (conn, path) = open_m2_db("DEV-A", "SELF_CONTROL", "NONE");
        register_paired_device(&conn, "DEV-B", "Outro", "PEER", &keys.public_keys(), 10).unwrap();
        conn.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern, ratchet_locked_until_utc)
             VALUES ('yt', 'yt', 900, 'SELF_CONTROL', ?1, 'SITE', 'yt', ?2)",
            rusqlite::params![now, ratchet],
        )
        .unwrap();
        if local_ac {
            set_cfg(&conn, "anti_cheat_mode", "CHALLENGE");
        }
        let mut rule = sample_m2_rule("yt", 900, now + 10, scope);
        rule.ratchet_locked_until_utc = ratchet;
        let e = JournalEntry::sign(&keys, "DEV-B", 1, GENESIS_PREV_HASH, now + 10, origin_ac, JournalPayload::RuleUpsert { rule }).unwrap();
        let rep = apply_remote_batch(&conn, &SyncBatch::new("DEV-B", 1, vec![e]).unwrap(), now + 11).unwrap();
        let applies = super::merge::is_rule_active_on_local_device(&conn, "yt");
        drop(conn);
        let _ = std::fs::remove_file(path);
        (applies, rep.rules_rejected)
    };
    assert_eq!(run(true, false, None, vec!["DEV-B"]), (true, 1), "Anti-Burla local");
    assert_eq!(run(false, true, None, vec!["DEV-B"]), (true, 1), "Anti-Burla na origem");
    assert_eq!(run(false, false, Some(now + 86_400), vec!["DEV-B"]), (true, 1), "catraca ativa");
    // Sem proteção, ou com este aparelho na lista, segue como antes.
    assert_eq!(run(false, false, None, vec!["DEV-B"]), (false, 0), "sem proteção");
    assert_eq!(run(true, false, None, vec!["DEV-A", "DEV-B"]), (true, 0), "lista inclui este aparelho");
}

// ── G-sync rodada 2: datas no futuro (aparelho com relógio adiantado) ──

const G2_NOW: i64 = 1_800_000_000;
const G2_YEAR: i64 = 365 * 86_400;

struct G2Pair {
    a: (Connection, PathBuf, DeviceKeys),
    b: (Connection, PathBuf, DeviceKeys),
}

impl G2Pair {
    /// Regra `yt` criada em DEV-A com o relógio um ano adiantado e já recebida por DEV-B.
    fn with_future_rule() -> Self {
        let (ka, kb) = (DeviceKeys::generate().unwrap(), DeviceKeys::generate().unwrap());
        let (ca, pa) = open_m2_db("DEV-A", "SELF_CONTROL", "PEER");
        let (cb, pb) = open_m2_db("DEV-B", "SELF_CONTROL", "PEER");
        register_paired_device(&ca, "DEV-B", "B", "PEER", &kb.public_keys(), 1).unwrap();
        register_paired_device(&cb, "DEV-A", "A", "PEER", &ka.public_keys(), 1).unwrap();
        ca.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern)
             VALUES ('yt', 'YouTube', 1800, 'SELF_CONTROL', ?1, 'SITE', 'youtube.com')",
            [G2_NOW + G2_YEAR],
        )
        .unwrap();
        let s = Self { a: (ca, pa, ka), b: (cb, pb, kb) };
        s.a_to_b(G2_NOW);
        assert_eq!(s.quota(&s.b.0), Some(1800));
        s
    }
    fn a_to_b(&self, now: i64) -> ApplyReport {
        sync_step(&self.a.0, &self.a.2, "DEV-A", &self.b.0, now)
    }
    fn b_to_a(&self, now: i64) -> ApplyReport {
        sync_step(&self.b.0, &self.b.2, "DEV-B", &self.a.0, now)
    }
    fn quota(&self, c: &Connection) -> Option<i64> {
        c.query_row("SELECT daily_quota_seconds FROM rules WHERE entity_id = 'yt'", [], |r| r.get(0)).ok()
    }
    fn edit(&self, c: &Connection, quota: i64, at: i64) {
        c.execute("UPDATE rules SET daily_quota_seconds = ?1, updated_at_utc = ?2 WHERE entity_id = 'yt'", [quota, at]).unwrap();
    }
}

impl Drop for G2Pair {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.a.1);
        let _ = std::fs::remove_file(&self.b.1);
    }
}

#[test]
fn gsync2_edit_made_after_seeing_future_dated_rule_is_applied() {
    let s = G2Pair::with_future_rule();
    s.edit(&s.b.0, 3600, G2_NOW + 60);
    let report = s.b_to_a(G2_NOW + 60);
    assert_eq!(s.quota(&s.a.0), Some(3600), "edição posterior ignorada por causa da data no futuro: {report:?}");
}

#[test]
fn gsync2_delete_made_after_seeing_future_dated_rule_is_applied() {
    let s = G2Pair::with_future_rule();
    s.b.0.execute("DELETE FROM rules WHERE entity_id = 'yt'", []).unwrap();
    s.b_to_a(G2_NOW + 60);
    assert_eq!(s.quota(&s.a.0), None, "exclusão posterior ignorada por causa da data no futuro");
}

/// O conserto não abre burla: afrouxar ou apagar sob Anti-Burla continua recusado, com qualquer relógio, e quem
/// não viu a edição não passa por cima dela.
#[test]
fn gsync2_future_date_fix_does_not_loosen_under_anti_cheat() {
    for receiver_ac in [true, false] {
        for clock in [G2_NOW + 60, G2_NOW + 3 * G2_YEAR] {
            let s = G2Pair::with_future_rule();
            set_cfg(if receiver_ac { &s.a.0 } else { &s.b.0 }, "anti_cheat_mode", "CHALLENGE");
            s.edit(&s.b.0, 7200, clock);
            assert_eq!(s.b_to_a(G2_NOW + 60).rules_rejected, 1);
            assert_eq!(s.quota(&s.a.0), Some(1800));
            s.b.0.execute("DELETE FROM rules WHERE entity_id = 'yt'", []).unwrap();
            assert_eq!(s.b_to_a(G2_NOW + 120).rules_rejected, 1);
            assert_eq!(s.quota(&s.a.0), Some(1800));
        }
    }
    // Edição concorrente (B ainda não viu a de A): fica o mais restritivo.
    let s = G2Pair::with_future_rule();
    s.edit(&s.a.0, 600, G2_NOW + 30);
    capture_local_outbox(&s.a.0, &s.a.2, "DEV-A", G2_NOW + 30).unwrap();
    s.edit(&s.b.0, 7200, G2_NOW + 60);
    s.b_to_a(G2_NOW + 60);
    assert_eq!(s.quota(&s.a.0), Some(600));
}

#[test]
fn gsync2_family_change_after_future_dated_one_reaches_other_guardian() {
    use crate::sync::family_sync::{create_person_synced, rename_person_synced};
    let (ka, kb, kc) = (DeviceKeys::generate().unwrap(), DeviceKeys::generate().unwrap(), DeviceKeys::generate().unwrap());
    let (a, pa) = open_m2_db("DEV-A", "PARENTAL", "PARENT");
    let (b, pb) = open_m2_db("DEV-B", "PARENTAL", "PARENT");
    for (conn, peer, k) in [(&a, "DEV-B", &kb), (&b, "DEV-A", &ka)] {
        crate::sync::people::ensure_schema(conn).unwrap();
        register_paired_device(conn, peer, peer, "PARENT", &k.public_keys(), 1).unwrap();
        register_paired_device(conn, "DEV-C", "C", "CHILD", &kc.public_keys(), 1).unwrap();
    }
    let future = G2_NOW + G2_YEAR;
    let id = create_person_synced(&a, &ka, "Ana", "DEPENDENTE", future).unwrap();
    crate::sync::family_sync::emit_member_joined(&a, &ka, "DEV-C", future).unwrap();
    sync_step(&a, &ka, "DEV-A", &b, G2_NOW);
    let name = || b.query_row("SELECT name FROM family_people WHERE person_id = ?1", [&id], |r| r.get::<_, String>(0)).unwrap();
    assert_eq!(name(), "Ana");

    // Relógio de A acertado: as mudanças seguintes têm de chegar.
    rename_person_synced(&a, &ka, &id, "Bia", G2_NOW + 60).unwrap();
    sync_step(&a, &ka, "DEV-A", &b, G2_NOW + 60);
    assert_eq!(name(), "Bia", "nome novo ignorado pelo outro responsável");
    let _ = std::fs::remove_file(pa);
    let _ = std::fs::remove_file(pb);
}

#[test]
fn gsync2_future_tamper_event_does_not_silence_later_alerts() {
    use crate::sync::guardian::forward_local_tamper_events as forward;
    let keys = DeviceKeys::generate().unwrap();
    let ev = |at: i64, kind: &str| crate::vault::TamperEvent { at, kind: kind.into(), detail: String::new() };
    let (c, path) = open_m2_db("DEV-F", "PARENTAL", "CHILD");
    assert_eq!(forward(&c, &keys, &[ev(G2_NOW - 10, "velho")], G2_NOW).unwrap(), 0, "histórico não vira alerta");
    // Relógio adiantado: o evento sai com data de daqui a um ano.
    let mut log = vec![ev(G2_NOW - 10, "velho"), ev(G2_NOW + G2_YEAR, "clock_changed")];
    assert_eq!(forward(&c, &keys, &log, G2_NOW + 10).unwrap(), 1);
    assert_eq!(forward(&c, &keys, &log, G2_NOW + 20).unwrap(), 0, "não repete");
    log.push(ev(G2_NOW + 30, "db_edit"));
    assert_eq!(forward(&c, &keys, &log, G2_NOW + 40).unwrap(), 1, "alerta seguinte calado pela data no futuro");
    // Dois eventos no mesmo segundo, em rodadas diferentes.
    log.push(ev(G2_NOW + 30, "daemon_stopped"));
    assert_eq!(forward(&c, &keys, &log, G2_NOW + 50).unwrap(), 1, "evento do mesmo segundo perdido");
    assert_eq!(forward(&c, &keys, &log, G2_NOW + 60).unwrap(), 0);

    // Marca já envenenada por uma versão anterior: volta a funcionar sem repetir o que já saiu.
    c.execute("DELETE FROM app_config WHERE key LIKE 's4_tamper_forwarded%'", []).unwrap();
    set_cfg(&c, "s4_tamper_forwarded_until", &(G2_NOW + G2_YEAR).to_string());
    assert_eq!(forward(&c, &keys, &log, G2_NOW + 70).unwrap(), 0);
    log.push(ev(G2_NOW + 80, "db_deleted"));
    assert_eq!(forward(&c, &keys, &log, G2_NOW + 90).unwrap(), 1, "marca antiga no futuro continua calando");
    let _ = std::fs::remove_file(path);
}

#[test]
fn gsync2_lockouts_set_with_clock_ahead_do_not_last_forever() {
    use crate::sync::auth::*;
    let (c, path) = open_m2_db("DEV-F", "PARENTAL", "CHILD");
    store_guardian_password_hash(&c, &hash_guardian_password("1234").unwrap(), G2_NOW).unwrap();
    set_cfg(&c, CFG_GPW_LOCKED_UNTIL, &(G2_NOW + G2_YEAR).to_string());
    let left = guardian_password_lockout_remaining_secs(&c, G2_NOW);
    assert!((1..=3600).contains(&left), "espera de {left} s");
    assert!(matches!(check_guardian_password_rate_limited(&c, "1234", G2_NOW + 10), GuardianPasswordCheck::RateLimited { .. }), "voltar o relógio não zera a espera");
    assert!(matches!(check_guardian_password_rate_limited(&c, "1234", G2_NOW + 3601), GuardianPasswordCheck::Valid));

    set_cfg(&c, "pairing_locked_until_utc", &(G2_NOW + G2_YEAR).to_string());
    let left = crate::sync::pairing::pairing_lockout_remaining_secs(&c, G2_NOW);
    assert!((1..=300).contains(&left), "pareamento: espera de {left} s");
    assert_eq!(crate::sync::pairing::pairing_lockout_remaining_secs(&c, G2_NOW + 301), 0);
    let _ = std::fs::remove_file(path);
}

/// O arquivo vem da nuvem: um número absurdo de voltas travaria o app por horas.
#[test]
fn gsync2_wrapped_group_key_with_absurd_iterations_is_refused() {
    use crate::sync::registry::{unwrap_group_key, wrap_group_key_with_iterations};
    let g = crate::sync::keys::GroupKeyState { group_key: GroupKey::generate().unwrap(), key_epoch: 3 };
    let wrapped = wrap_group_key_with_iterations(&g, "senha-boa", 5_000_001).unwrap();
    assert!(matches!(unwrap_group_key(&wrapped, "senha-boa"), Err(SyncError::InvalidPacket(_))));
}
