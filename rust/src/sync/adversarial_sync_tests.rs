//! Testes ADVERSARIAIS de sincronização (Claude, 12/12) — itens 🤖 OBRIG da triagem (EC-M2, PB-3-like, replay).
//! Vermelho = bug real; conserte o app, não o teste.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::Connection;

use super::*;

static SEQ: AtomicU64 = AtomicU64::new(1);

/// Mesmo esquema mínimo de `sync/tests.rs::open_migrated_db`.
fn open_db(tag: &str) -> (Connection, PathBuf) {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("chronos_advsync_{tag}_{}_{n}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         CREATE TABLE IF NOT EXISTS app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_utc INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS rules (
            entity_id TEXT PRIMARY KEY, display_name TEXT NOT NULL, daily_quota_seconds INTEGER NOT NULL,
            is_blocked_completely INTEGER NOT NULL DEFAULT 0, mode TEXT NOT NULL, ratchet_locked_until_utc INTEGER,
            updated_at_utc INTEGER NOT NULL, target_type TEXT NOT NULL DEFAULT 'APP', pattern TEXT,
            weekend_quota_seconds INTEGER, schedule_json TEXT, reason TEXT, icon TEXT);
         CREATE TABLE IF NOT EXISTS usage_intervals (
            interval_id TEXT PRIMARY KEY, entity_id TEXT NOT NULL, device_id TEXT NOT NULL,
            started_at_utc INTEGER NOT NULL, ended_at_utc INTEGER NOT NULL, synced INTEGER NOT NULL DEFAULT 0,
            FOREIGN KEY (entity_id) REFERENCES rules (entity_id));",
    )
    .unwrap();
    crate::db::migrate_sync_tables(&conn).unwrap();
    for (k, v) in [("device_id", "DEV-CHILD"), ("app_mode", "PARENTAL"), ("device_role", "CHILD"), ("is_paired", "true")] {
        conn.execute(
            "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, 1000)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [k, v],
        )
        .unwrap();
    }
    (conn, path)
}

fn guardian_rule(entity_id: &str, quota: i64, updated_at: i64) -> RuleSnapshot {
    RuleSnapshot {
        entity_id: entity_id.to_string(),
        display_name: "Jogos".to_string(),
        daily_quota_seconds: quota,
        is_blocked_completely: false,
        mode: "PARENTAL".to_string(),
        ratchet_locked_until_utc: None,
        updated_at_utc: updated_at,
        target_type: "SITE".to_string(),
        pattern: Some("jogos.example".to_string()),
        weekend_quota_seconds: None,
        schedule_json: None,
        reason: None,
        icon: None,
        device_scope: None,
        scope_seen: BTreeMap::new(),
    }
}

fn quota_of(conn: &Connection, id: &str) -> i64 {
    conn.query_row("SELECT daily_quota_seconds FROM rules WHERE entity_id = ?1", [id], |r| r.get(0)).unwrap()
}

/// EC-M2: dois responsáveis editam a MESMA regra do filho sem rede, quase ao mesmo tempo (P1: 30 min; P2: 10 min).
/// Os lotes chegam ao filho em ordens diferentes (em dois "filhos" = dois cenários). Resultado tem de ser o MESMO nos
/// dois (convergência) e nunca o mais frouxo dos dois (não pode depender de quem chegou por último).
#[test]
fn adv_sync_two_guardians_offline_edit_converges_to_same_strict_value() {
    let p1 = DeviceKeys::generate().unwrap();
    let p2 = DeviceKeys::generate().unwrap();
    // P2 editou ANTES (t=200, 10 min); P1 editou DEPOIS (t=210, 30 min) sem ter visto a edição de P2.
    let e_p2 = JournalEntry::sign(&p2, "DEV-P2", 1, GENESIS_PREV_HASH, 200, false,
        JournalPayload::RuleUpsert { rule: guardian_rule("jogos", 600, 200) }).unwrap();
    let e_p1 = JournalEntry::sign(&p1, "DEV-P1", 1, GENESIS_PREV_HASH, 210, false,
        JournalPayload::RuleUpsert { rule: guardian_rule("jogos", 1800, 210) }).unwrap();
    let b_p1 = SyncBatch::new("DEV-P1", 1, vec![e_p1]).unwrap();
    let b_p2 = SyncBatch::new("DEV-P2", 1, vec![e_p2]).unwrap();

    let mut finals = Vec::new();
    for order in [[&b_p1, &b_p2], [&b_p2, &b_p1]] {
        let (conn, path) = open_db("ecm2");
        register_paired_device(&conn, "DEV-P1", "Pai", "PARENT", &p1.public_keys(), 100).unwrap();
        register_paired_device(&conn, "DEV-P2", "Mãe", "PARENT", &p2.public_keys(), 100).unwrap();
        for b in order {
            let _ = apply_remote_batch(&conn, b, 500);
        }
        finals.push(quota_of(&conn, "jogos"));
        drop(conn);
        let _ = std::fs::remove_file(path);
    }
    assert_eq!(finals[0], finals[1], "a ordem de chegada mudou o resultado: {finals:?} (não convergiu)");
    assert_eq!(finals[0], 600, "edições simultâneas de dois responsáveis: vale a MAIS RESTRITIVA (10 min), não a última");
}

/// BURLA "reenviar o mesmo lote": aplicar o mesmo lote de uso 2× não pode contar o uso em dobro (nem afrouxar nada),
/// e um lote com o mesmo seq mas conteúdo diferente (equivocação) é recusado.
#[test]
fn adv_sync_replayed_batch_is_idempotent_and_equivocation_rejected() {
    let (conn, path) = open_db("replay");
    let peer = DeviceKeys::generate().unwrap();
    register_paired_device(&conn, "DEV-B", "Celular", "PARENT", &peer.public_keys(), 100).unwrap();
    let e1 = JournalEntry::sign(&peer, "DEV-B", 1, GENESIS_PREV_HASH, 110, false,
        JournalPayload::RuleUpsert { rule: guardian_rule("jogos", 1800, 110) }).unwrap();
    let e2 = JournalEntry::sign(&peer, "DEV-B", 2, e1.entry_hash().unwrap(), 120, false,
        JournalPayload::UsageInterval { interval_id: "b_1".into(), entity_id: "jogos".into(), started_at_utc: 100, ended_at_utc: 400 }).unwrap();
    let batch = SyncBatch::new("DEV-B", 1, vec![e1.clone(), e2.clone()]).unwrap();
    apply_remote_batch(&conn, &batch, 500).unwrap();
    let _ = apply_remote_batch(&conn, &batch, 600);
    let used: i64 = conn
        .query_row("SELECT COALESCE(SUM(ended_at_utc - started_at_utc), 0) FROM usage_intervals WHERE entity_id = 'jogos'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(used, 300, "mesmo lote 2× não pode dobrar o uso");

    // equivocação: outro registro seq 2 assinado pelo mesmo aparelho, dizendo "uso 0" / cota frouxa
    let e2_fake = JournalEntry::sign(&peer, "DEV-B", 2, e1.entry_hash().unwrap(), 121, false,
        JournalPayload::RuleUpsert { rule: guardian_rule("jogos", 86_400, 121) }).unwrap();
    let fake = SyncBatch::new("DEV-B", 1, vec![e1, e2_fake]).unwrap();
    let _ = apply_remote_batch(&conn, &fake, 700);
    assert_eq!(quota_of(&conn, "jogos"), 1800, "seq repetido com outro conteúdo (equivocação) não pode afrouxar a regra");
    drop(conn);
    let _ = std::fs::remove_file(path);
}
