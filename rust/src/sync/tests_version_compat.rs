//! VERSION-COMPAT mini 1 (Claude 14/12): registro de tipo desconhecido (app mais novo no outro aparelho) não trava o sync;
//! campo novo num tipo conhecido não quebra a assinatura; o JSON guardado volta igual byte a byte.
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::Connection;

use super::journal::encode_hex;
use super::merge::{export_remote_batch_range, reprocess_unknown_payloads};
use super::*;

static SEQ_VC: AtomicU64 = AtomicU64::new(1);
const SIGN_DOMAIN_V1: &[u8] = b"chronos-sync-entry-v1\0";
const HASH_DOMAIN_V1: &[u8] = b"chronos-sync-hash-v1\0";
const T0: i64 = 1_797_000_000;

fn open_db() -> (Connection, PathBuf) {
    let n = SEQ_VC.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("chronos_vc_{}_{n}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let conn = Connection::open(&path).unwrap();
    crate::db::init_schema_on_conn(&conn).unwrap();
    for (k, v) in [("device_id", "DEV-W"), ("app_mode", "SELF_CONTROL"), ("device_role", "NONE")] {
        conn.execute(
            "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, 0)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            rusqlite::params![k, v],
        )
        .unwrap();
    }
    (conn, path)
}

/// Registro assinado montado como um app de OUTRA versão faria: o payload é JSON cru.
struct RawEntry {
    json: String,
    hash: [u8; 32],
}

fn raw_entry(keys: &DeviceKeys, device_id: &str, seq: u64, prev: [u8; 32], payload: &str) -> RawEntry {
    let prev_hex = encode_hex(&prev);
    let unsigned = format!(
        r#"{{"device_id":"{device_id}","seq":{seq},"prev_hash":"{prev_hex}","created_at_utc":{},"anti_cheat_active":false,"payload":{payload}}}"#,
        T0 + seq as i64
    );
    let mut msg = SIGN_DOMAIN_V1.to_vec();
    msg.extend_from_slice(unsigned.as_bytes());
    let sig = keys.sign(&msg);
    let json = format!(
        r#"{{"device_id":"{device_id}","seq":{seq},"prev_hash":"{prev_hex}","created_at_utc":{},"anti_cheat_active":false,"payload":{payload},"sig":"{}"}}"#,
        T0 + seq as i64,
        encode_hex(&sig)
    );
    let mut h = blake3::Hasher::new();
    h.update(HASH_DOMAIN_V1);
    h.update(json.as_bytes());
    RawEntry { json, hash: *h.finalize().as_bytes() }
}

fn chain(keys: &DeviceKeys, payloads: &[String]) -> Vec<RawEntry> {
    let mut prev = GENESIS_PREV_HASH;
    let mut out = Vec::new();
    for (i, p) in payloads.iter().enumerate() {
        let e = raw_entry(keys, "DEV-A", i as u64 + 1, prev, p);
        prev = e.hash;
        out.push(e);
    }
    out
}

fn batch_bytes(entries: &[RawEntry], seq_start: u64) -> Vec<u8> {
    let body: Vec<&str> = entries.iter().map(|e| e.json.as_str()).collect();
    format!(
        r#"{{"format_version":1,"sender_device_id":"DEV-A","seq_start":{seq_start},"seq_end":{},"key_epoch":1,"entries":[{}]}}"#,
        seq_start + entries.len() as u64 - 1,
        body.join(",")
    )
    .into_bytes()
}

fn usage(n: u32) -> String {
    format!(
        r#"{{"kind":"usage_interval","interval_id":"iv{n}","entity_id":"g","started_at_utc":{},"ended_at_utc":{}}}"#,
        T0 + n as i64 * 100,
        T0 + n as i64 * 100 + 60
    )
}

const FUTURE: &str = r#"{"kind":"future_thing_v9","zeta":1,"alpha":{"b":2.5,"a":[3,"x"]},"note":"ção"}"#;

fn rule_upsert_json(extra: &str) -> String {
    format!(
        r#"{{"kind":"rule_upsert","rule":{{"entity_id":"r_new","display_name":"Regra Nova","daily_quota_seconds":600,"is_blocked_completely":false,"mode":"SELF_CONTROL","ratchet_locked_until_utc":null,"updated_at_utc":{},"target_type":"GROUP","pattern":null,"weekend_quota_seconds":null,"schedule_json":null,"reason":null,"icon":null,"device_scope":["DEV-W","DEV-A"]{extra}}}}}"#,
        T0 + 10
    )
}

fn setup() -> (Connection, PathBuf, DeviceKeys) {
    let (conn, path) = open_db();
    let keys = DeviceKeys::generate().unwrap();
    register_paired_device(&conn, "DEV-A", "A", "PEER", &keys.public_keys(), 10).unwrap();
    conn.execute(
        "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, device_scope_json)
         VALUES ('g', 'G', 3600, 'SELF_CONTROL', ?1, 'GROUP', '[\"DEV-W\",\"DEV-A\"]')",
        [T0],
    )
    .unwrap();
    (conn, path, keys)
}

fn intervals(conn: &Connection) -> i64 {
    conn.query_row("SELECT COUNT(*) FROM usage_intervals WHERE device_id = 'DEV-A'", [], |r| r.get(0)).unwrap()
}

#[test]
fn vc1_unknown_kind_in_middle_does_not_block_batch_and_is_kept() {
    let (conn, _p, keys) = setup();
    let entries = chain(&keys, &[usage(1), usage(2), FUTURE.to_string(), usage(3)]);
    let batch = SyncBatch::from_canonical_bytes(&batch_bytes(&entries, 1)).expect("lote com tipo novo deve ser lido");
    let report = apply_remote_batch(&conn, &batch, T0 + 1000).expect("lote não pode ser recusado pelo tipo novo");
    assert_eq!(report.intervals_applied, 3);
    assert_eq!(intervals(&conn), 3);
    assert_eq!(remote_journal_head(&conn, "DEV-A").unwrap(), (4, entries[3].hash), "a cadeia segue até o fim");
    let (ptype, raw, applied): (String, String, i64) = conn
        .query_row(
            "SELECT payload_type, payload_json, applied FROM sync_journal_remote WHERE device_id='DEV-A' AND seq=3",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(ptype, "unknown");
    assert_eq!(applied, 0);
    assert_eq!(raw, FUTURE, "JSON guardado igual byte a byte");

    // o próximo lote (seq 5) continua sendo aceito
    let mut prev = entries[3].hash;
    let e5 = raw_entry(&keys, "DEV-A", 5, prev, &usage(5));
    prev = e5.hash;
    let b2 = SyncBatch::from_canonical_bytes(&batch_bytes(&[e5], 5)).unwrap();
    apply_remote_batch(&conn, &b2, T0 + 2000).unwrap();
    assert_eq!(remote_journal_head(&conn, "DEV-A").unwrap(), (5, prev));
}

#[test]
fn vc2_unknown_entry_with_bad_signature_is_rejected() {
    let (conn, _p, keys) = setup();
    let other = DeviceKeys::generate().unwrap();
    let e1 = raw_entry(&keys, "DEV-A", 1, GENESIS_PREV_HASH, &usage(1));
    let e2 = raw_entry(&other, "DEV-A", 2, e1.hash, FUTURE);
    let batch = SyncBatch::from_canonical_bytes(&batch_bytes(&[e1, e2], 1)).unwrap();
    let err = apply_remote_batch(&conn, &batch, T0 + 1000).unwrap_err();
    assert!(matches!(err, SyncError::InvalidSignature { seq: 2, .. }), "{err:?}");
    assert_eq!(intervals(&conn), 0, "lote recusado inteiro, como hoje");
}

#[test]
fn vc3_unknown_field_inside_known_kind_verifies_applies_and_reexports_same_bytes() {
    let (conn, _p, keys) = setup();
    let p = rule_upsert_json(r#","future_field":{"z":1,"a":2}"#);
    let entries = chain(&keys, &[p.clone()]);
    let batch = SyncBatch::from_canonical_bytes(&batch_bytes(&entries, 1)).unwrap();
    apply_remote_batch(&conn, &batch, T0 + 1000).expect("campo novo não pode quebrar a assinatura");
    let name: String = conn.query_row("SELECT display_name FROM rules WHERE entity_id='r_new'", [], |r| r.get(0)).unwrap();
    assert_eq!(name, "Regra Nova");
    let again = export_remote_batch_range(&conn, "DEV-A", 1, 1, 1).unwrap().expect("reexporta");
    assert_eq!(again.entries[0].entry_hash().unwrap(), entries[0].hash, "reenvio para um 3º aparelho mantém o hash");
    assert_eq!(again.entries[0].canonical_bytes().unwrap(), entries[0].json.as_bytes());
}

#[test]
fn vc4_unknown_entry_reexported_byte_for_byte() {
    let (conn, _p, keys) = setup();
    let entries = chain(&keys, &[usage(1), FUTURE.to_string()]);
    let batch = SyncBatch::from_canonical_bytes(&batch_bytes(&entries, 1)).unwrap();
    apply_remote_batch(&conn, &batch, T0 + 1000).unwrap();
    let again = export_remote_batch_range(&conn, "DEV-A", 1, 2, 1).unwrap().expect("reexporta");
    assert_eq!(again.entries[1].canonical_bytes().unwrap(), entries[1].json.as_bytes());
    // e o lote reexportado passa na verificação de outro aparelho
    let (conn2, _p2) = open_db();
    register_paired_device(&conn2, "DEV-A", "A", "PEER", &keys.public_keys(), 10).unwrap();
    let rt = SyncBatch::from_canonical_bytes(&again.to_canonical_bytes().unwrap()).unwrap();
    apply_remote_batch(&conn2, &rt, T0 + 1000).expect("3º aparelho aceita o lote reenviado");
}

#[test]
fn vc5_stored_unknown_is_applied_after_update() {
    // Simula o aparelho que guardou um registro sem entender (app antigo) e depois atualizou:
    // a linha 'unknown' tem agora um tipo conhecido → reprocessar aplica e marca como aplicado.
    let (conn, _p, keys) = setup();
    let entries = chain(&keys, &[usage(1), rule_upsert_json("")]);
    let b1 = SyncBatch::from_canonical_bytes(&batch_bytes(&entries[..1], 1)).unwrap();
    apply_remote_batch(&conn, &b1, T0 + 1000).unwrap();
    // seq 2 gravado como o app antigo gravaria (verificado, guardado, não aplicado)
    let e2 = SyncBatch::from_canonical_bytes(&batch_bytes(&entries[1..], 2)).unwrap().entries[0].clone();
    conn.execute(
        "INSERT INTO sync_journal_remote (device_id, seq, prev_hash, entry_hash, payload_type, payload_json, created_at_utc,
           anti_cheat_active, sig, received_at_utc, applied, rejected_reason)
         VALUES ('DEV-A', 2, ?1, ?2, 'unknown', ?3, ?4, 0, ?5, ?6, 0, 'tipo desconhecido')",
        rusqlite::params![
            e2.prev_hash.as_slice(),
            entries[1].hash.as_slice(),
            e2.payload_json().unwrap(),
            e2.created_at_utc,
            e2.sig.as_slice(),
            T0 + 1000
        ],
    )
    .unwrap();
    conn.execute(
        "UPDATE paired_devices SET last_seq_applied = 2, last_hash_applied = ?1 WHERE device_id = 'DEV-A'",
        [entries[1].hash.as_slice()],
    )
    .unwrap();
    assert!(conn.query_row("SELECT COUNT(*) FROM rules WHERE entity_id='r_new'", [], |r| r.get::<_, i64>(0)).unwrap() == 0);
    let n = reprocess_unknown_payloads(&conn, T0 + 3000).unwrap();
    assert_eq!(n, 1);
    let name: String = conn.query_row("SELECT display_name FROM rules WHERE entity_id='r_new'", [], |r| r.get(0)).unwrap();
    assert_eq!(name, "Regra Nova");
    let (ptype, applied): (String, i64) = conn
        .query_row("SELECT payload_type, applied FROM sync_journal_remote WHERE seq=2", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!((ptype.as_str(), applied), ("rule_upsert", 1));
    assert_eq!(reprocess_unknown_payloads(&conn, T0 + 4000).unwrap(), 0, "idempotente");
    // ainda desconhecido continua guardado
    let entries2 = chain(&keys, &[usage(1), rule_upsert_json(""), FUTURE.to_string()]);
    let b3 = SyncBatch::from_canonical_bytes(&batch_bytes(&entries2[2..], 3)).unwrap();
    apply_remote_batch(&conn, &b3, T0 + 5000).unwrap();
    assert_eq!(reprocess_unknown_payloads(&conn, T0 + 6000).unwrap(), 0);
}

#[test]
fn vc6_known_entries_still_produce_identical_bytes() {
    // regressão: registros conhecidos sem campo extra continuam com a mesma serialização (assinatura antiga válida)
    let keys = DeviceKeys::generate().unwrap();
    let e = JournalEntry::sign(&keys, "DEV-A", 1, GENESIS_PREV_HASH, T0, false, JournalPayload::TamperEvent {
        at_utc: T0,
        tamper_kind: "x".into(),
        detail: "y".into(),
    })
    .unwrap();
    let bytes = e.canonical_bytes().unwrap();
    let back: JournalEntry = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(back.canonical_bytes().unwrap(), bytes);
    assert_eq!(back.entry_hash().unwrap(), e.entry_hash().unwrap());
    back.verify_signature(&keys.public_keys().verifying_key().unwrap()).unwrap();
}
