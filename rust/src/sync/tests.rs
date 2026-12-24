use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::Connection;

use super::*;

static SEQ_TMP: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let n = SEQ_TMP.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "chronos_sync_{prefix}_{}_{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp_path(prefix: &str, ext: &str) -> PathBuf {
    let n = SEQ_TMP.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "chronos_sync_{prefix}_{}_{n}.{ext}",
        std::process::id()
    ))
}

fn open_migrated_db() -> (Connection, PathBuf) {
    let path = temp_path("db", "sqlite");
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
    crate::db::migrate_sync_tables(&conn).unwrap();
    (conn, path)
}

fn sample_rule(entity_id: &str, quota: i64, updated_at: i64) -> RuleSnapshot {
    RuleSnapshot {
        entity_id: entity_id.to_string(),
        display_name: "Redes Sociais".to_string(),
        daily_quota_seconds: quota,
        is_blocked_completely: false,
        mode: "SELF_CONTROL".to_string(),
        ratchet_locked_until_utc: None,
        updated_at_utc: updated_at,
        target_type: "GROUP".to_string(),
        pattern: Some(r#"{"apps":[],"sites":["instagram.com","tiktok.com"]}"#.to_string()),
        weekend_quota_seconds: None,
        schedule_json: None,
        reason: None,
        icon: None,
        device_scope: None,
        scope_seen: BTreeMap::new(),
    }
}

#[test]
fn vault_device_keys_roundtrip_dh_and_tamper_detection() {
    let key_file = temp_path("keys", "json");
    let _ = std::fs::remove_file(&key_file);

    let k1 = DeviceKeys::load_or_create_at(&key_file).unwrap();
    assert!(key_file.exists());
    let k1_reloaded = DeviceKeys::load_or_create_at(&key_file).unwrap();
    assert_eq!(k1.ed25519_public_bytes(), k1_reloaded.ed25519_public_bytes());
    assert_eq!(k1.x25519_public_bytes(), k1_reloaded.x25519_public_bytes());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&key_file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "arquivo de chaves deve ter permissão 0600");
    }

    // Troca X25519 simétrica entre dois aparelhos
    let k2 = DeviceKeys::generate().unwrap();
    assert_eq!(
        k1.diffie_hellman(k2.x25519_public_bytes()),
        k2.diffie_hellman(k1.x25519_public_bytes())
    );

    // Adulteração do arquivo salvo deve ser detectada ao carregar (DPAPI envelope no Windows ou JSON em claro no Unix/Android)
    let mut raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&key_file).unwrap()).unwrap();
    if let Some(hex_ct) = raw.get("ciphertext_hex").and_then(|v| v.as_str()) {
        let mut bytes = hex_ct.as_bytes().to_vec();
        bytes[0] = if bytes[0] == b'0' { b'1' } else { b'0' };
        raw["ciphertext_hex"] = serde_json::Value::String(String::from_utf8(bytes).unwrap());
    } else {
        raw["ed25519_public"][0] =
            serde_json::json!(raw["ed25519_public"][0].as_u64().unwrap() ^ 1);
    }
    std::fs::write(&key_file, serde_json::to_vec(&raw).unwrap()).unwrap();
    assert!(matches!(
        DeviceKeys::load_or_create_at(&key_file),
        Err(SyncError::Crypto(_))
    ));

    let _ = std::fs::remove_file(&key_file);
}

#[cfg(target_os = "linux")]
#[test]
fn vault_rs_read_write_device_keys_roundtrip() {
    let key_file = temp_path("vault_rs_keys", "json");
    let _ = std::fs::remove_file(&key_file);
    let keys = DeviceKeys::generate().unwrap();
    let rec = crate::vault::StoredDeviceKeys {
        ed25519_secret: [7u8; 32],
        ed25519_public: keys.ed25519_public_bytes(),
        x25519_secret: [9u8; 32],
        x25519_public: keys.x25519_public_bytes(),
    };
    crate::vault::write_device_keys_to(&key_file, &rec).unwrap();
    let loaded = crate::vault::read_device_keys_from(&key_file).unwrap();
    assert_eq!(loaded, rec);
    let _ = std::fs::remove_file(&key_file);
}

#[test]
fn journal_all_spec_payload_types_and_chain_verification() {
    let keys = DeviceKeys::generate().unwrap();
    let mut usage_map = BTreeMap::new();
    usage_map.insert("social".to_string(), 1800);
    usage_map.insert("games".to_string(), 900);

    let payloads = vec![
        JournalPayload::UsageInterval {
            interval_id: "iv_1".into(),
            entity_id: "social".into(),
            started_at_utc: 1_000,
            ended_at_utc: 1_120,
        },
        JournalPayload::RuleUpsert {
            rule: sample_rule("social", 3600, 1_125),
        },
        JournalPayload::Attempt {
            entity_id: "social".into(),
            target: "instagram.com".into(),
            attempt_kind: "quota_exhausted".into(),
            at_utc: 1_200,
            detail: Some("bloqueado na extensão".into()),
        },
        JournalPayload::FocusDiary {
            entry_id: "pom_1".into(),
            started_at_utc: 1_300,
            ended_at_utc: 2_800,
            focus_secs: 1500,
            cycles_completed: 1,
            note: Some("estudo".into()),
        },
        JournalPayload::TamperEvent {
            at_utc: 2_900,
            tamper_kind: "clock_changed".into(),
            detail: "relógio adiantado 1h".into(),
        },
        JournalPayload::ParentalReport {
            period_start_utc: 0,
            period_end_utc: 604_800,
            usage_by_entity_secs: usage_map,
            attempts_count: 4,
            streak_days: 5,
            rules_changed: 1,
            tamper_count: 1,
        },
        JournalPayload::RuleDelete {
            entity_id: "social".into(),
            deleted_at_utc: 3_000,
        },
    ];

    let mut entries = Vec::new();
    let mut prev = GENESIS_PREV_HASH;
    for (idx, payload) in payloads.into_iter().enumerate() {
        let seq = (idx + 1) as u64;
        let entry = JournalEntry::sign(
            &keys,
            "DEV-A",
            seq,
            prev,
            1_000 + idx as i64 * 100,
            false,
            payload,
        )
        .unwrap();
        // Serialização estável em ida e volta
        let bytes1 = entry.canonical_bytes().unwrap();
        let decoded: JournalEntry = serde_json::from_slice(&bytes1).unwrap();
        let bytes2 = decoded.canonical_bytes().unwrap();
        assert_eq!(bytes1, bytes2);
        prev = entry.entry_hash().unwrap();
        entries.push(entry);
    }

    let (head_seq, head_hash) =
        verify_full_chain(&entries, "DEV-A", &keys.verifying_key()).unwrap();
    assert_eq!(head_seq, 7);
    assert_eq!(head_hash, prev);
}

#[test]
fn journal_detects_missing_seq_wrong_hash_and_swapped_signature() {
    let keys_a = DeviceKeys::generate().unwrap();
    let keys_b = DeviceKeys::generate().unwrap();

    let e1 = JournalEntry::sign(
        &keys_a,
        "DEV-A",
        1,
        GENESIS_PREV_HASH,
        100,
        false,
        JournalPayload::Attempt {
            entity_id: "g".into(),
            target: "x.com".into(),
            attempt_kind: "blocked".into(),
            at_utc: 100,
            detail: None,
        },
    )
    .unwrap();
    let h1 = e1.entry_hash().unwrap();

    let e2 = JournalEntry::sign(
        &keys_a,
        "DEV-A",
        2,
        h1,
        200,
        false,
        JournalPayload::Attempt {
            entity_id: "g".into(),
            target: "x.com".into(),
            attempt_kind: "blocked".into(),
            at_utc: 200,
            detail: None,
        },
    )
    .unwrap();
    let h2 = e2.entry_hash().unwrap();

    let e3 = JournalEntry::sign(
        &keys_a,
        "DEV-A",
        3,
        h2,
        300,
        false,
        JournalPayload::Attempt {
            entity_id: "g".into(),
            target: "x.com".into(),
            attempt_kind: "blocked".into(),
            at_utc: 300,
            detail: None,
        },
    )
    .unwrap();

    // 1. seq faltando (pula seq=2)
    let err = verify_full_chain(&[e1.clone(), e3.clone()], "DEV-A", &keys_a.verifying_key())
        .unwrap_err();
    assert_eq!(err, SyncError::MissingSequence { expected: 2, got: 3 });

    // 2. prev_hash errado
    let mut bad_hash_e2 = e2.clone();
    bad_hash_e2.prev_hash[0] ^= 0xff;
    let err = verify_full_chain(&[e1.clone(), bad_hash_e2], "DEV-A", &keys_a.verifying_key())
        .unwrap_err();
    assert!(matches!(err, SyncError::PrevHashMismatch { seq: 2, .. }));

    // 3. assinatura trocada / chave de outro aparelho
    let err = verify_full_chain(&[e1.clone(), e2.clone()], "DEV-A", &keys_b.verifying_key())
        .unwrap_err();
    assert_eq!(
        err,
        SyncError::InvalidSignature {
            seq: 1,
            device_id: "DEV-A".into()
        }
    );

    let mut swapped_sig_e2 = e2.clone();
    swapped_sig_e2.sig = e1.sig;
    let err = verify_full_chain(&[e1.clone(), swapped_sig_e2], "DEV-A", &keys_a.verifying_key())
        .unwrap_err();
    assert_eq!(
        err,
        SyncError::InvalidSignature {
            seq: 2,
            device_id: "DEV-A".into()
        }
    );

    // 4. payload adulterado (assinatura inválida mesmo mantendo seq/prev_hash)
    let mut tampered_e1 = e1.clone();
    tampered_e1.created_at_utc = 999;
    let err = verify_full_chain(&[tampered_e1], "DEV-A", &keys_a.verifying_key()).unwrap_err();
    assert_eq!(
        err,
        SyncError::InvalidSignature {
            seq: 1,
            device_id: "DEV-A".into()
        }
    );
}

#[test]
fn encrypted_packet_roundtrip_stability_and_tamper_rejection() {
    let keys = DeviceKeys::generate().unwrap();
    let group_key = GroupKey::generate().unwrap();
    let wrong_key = GroupKey::generate().unwrap();

    let e1 = JournalEntry::sign(
        &keys,
        "DEV-A",
        1,
        GENESIS_PREV_HASH,
        100,
        false,
        JournalPayload::UsageInterval {
            interval_id: "i1".into(),
            entity_id: "social".into(),
            started_at_utc: 100,
            ended_at_utc: 160,
        },
    )
    .unwrap();
    let e2 = JournalEntry::sign(
        &keys,
        "DEV-A",
        2,
        e1.entry_hash().unwrap(),
        200,
        false,
        JournalPayload::UsageInterval {
            interval_id: "i2".into(),
            entity_id: "social".into(),
            started_at_utc: 200,
            ended_at_utc: 260,
        },
    )
    .unwrap();

    let batch = SyncBatch::new("DEV-A", 2, vec![e1, e2]).unwrap();
    let c1 = batch.to_canonical_bytes().unwrap();
    let c2 = SyncBatch::from_canonical_bytes(&c1)
        .unwrap()
        .to_canonical_bytes()
        .unwrap();
    assert_eq!(c1, c2, "serialização do lote deve ser idêntica em ida e volta");

    let pkt = seal_batch(&group_key, &batch).unwrap();
    assert_eq!(&pkt[..4], &PACKET_MAGIC);
    assert_eq!(pkt[4], PACKET_VERSION);

    let opened = open_batch(&group_key, Some(2), &pkt).unwrap();
    assert_eq!(opened, batch);

    // Chave errada
    assert!(matches!(
        open_batch(&wrong_key, None, &pkt),
        Err(SyncError::Crypto(_))
    ));

    // Bit adulterado no ciphertext
    let mut bad_ct = pkt.clone();
    let last = bad_ct.len() - 1;
    bad_ct[last] ^= 0x01;
    assert!(matches!(
        open_batch(&group_key, None, &bad_ct),
        Err(SyncError::Crypto(_))
    ));

    // Bit adulterado no AAD (key_epoch no cabeçalho)
    let mut bad_aad = pkt.clone();
    bad_aad[12] ^= 0x01;
    assert!(matches!(
        open_batch(&group_key, None, &bad_aad),
        Err(SyncError::Crypto(_))
    ));

    // Época antiga recusada
    assert_eq!(
        open_batch(&group_key, Some(3), &pkt),
        Err(SyncError::StaleKeyEpoch {
            expected_min: 3,
            got: 2
        })
    );
}

#[test]
fn interval_union_simultaneous_same_group_1x_and_different_groups_separate() {
    let spans = vec![
        // Mesmo grupo "social" em dois aparelhos com sobreposição [120, 160):
        // [100, 160) U [120, 180) = [100, 180) => 80 s (não 120 s)
        UsageSpan {
            entity_id: "social".into(),
            device_id: "DEV-A".into(),
            started_at_utc: 100,
            ended_at_utc: 160,
        },
        UsageSpan {
            entity_id: "social".into(),
            device_id: "DEV-B".into(),
            started_at_utc: 120,
            ended_at_utc: 180,
        },
        // Grupo diferente "games" no mesmo horário [100, 160): conta separado => 60 s
        UsageSpan {
            entity_id: "games".into(),
            device_id: "DEV-B".into(),
            started_at_utc: 100,
            ended_at_utc: 160,
        },
        // Adjacente [180, 200) em "social" => soma +20 s => total 100 s
        UsageSpan {
            entity_id: "social".into(),
            device_id: "DEV-C".into(),
            started_at_utc: 180,
            ended_at_utc: 200,
        },
    ];

    let by_group = union_duration_by_entity(&spans, 0, 1_000);
    assert_eq!(by_group.get("social").copied(), Some(100));
    assert_eq!(by_group.get("games").copied(), Some(60));

    // Recorte na fronteira de janela [110, 170):
    // social: [110, 170) => 60 s; games: [110, 160) => 50 s
    let clipped = union_duration_by_entity(&spans, 110, 170);
    assert_eq!(clipped.get("social").copied(), Some(60));
    assert_eq!(clipped.get("games").copied(), Some(50));
}

#[test]
fn apply_remote_batch_reordered_entries_reordered_batches_and_equivocation() {
    let (conn, path) = open_migrated_db();
    let keys_b = DeviceKeys::generate().unwrap();
    register_paired_device(&conn, "DEV-B", "Celular", "PEER", &keys_b.public_keys(), 100)
        .unwrap();

    let e1 = JournalEntry::sign(
        &keys_b,
        "DEV-B",
        1,
        GENESIS_PREV_HASH,
        110,
        false,
        JournalPayload::RuleUpsert {
            rule: sample_rule("social", 1800, 110),
        },
    )
    .unwrap();
    let e2 = JournalEntry::sign(
        &keys_b,
        "DEV-B",
        2,
        e1.entry_hash().unwrap(),
        120,
        false,
        JournalPayload::UsageInterval {
            interval_id: "b_1".into(),
            entity_id: "social".into(),
            started_at_utc: 100,
            ended_at_utc: 160,
        },
    )
    .unwrap();
    let e3 = JournalEntry::sign(
        &keys_b,
        "DEV-B",
        3,
        e2.entry_hash().unwrap(),
        200,
        false,
        JournalPayload::UsageInterval {
            interval_id: "b_2".into(),
            entity_id: "social".into(),
            started_at_utc: 130,
            ended_at_utc: 190,
        },
    )
    .unwrap();

    // Registros reordenados dentro de um lote são recusados
    let bad_reordered_batch = SyncBatch {
        format_version: 1,
        sender_device_id: "DEV-B".into(),
        seq_start: 1,
        seq_end: 2,
        key_epoch: 1,
        entries: vec![e2.clone(), e1.clone()],
    };
    assert_eq!(
        apply_remote_batch(&conn, &bad_reordered_batch, 500),
        Err(SyncError::MissingSequence {
            expected: 1,
            got: 2
        })
    );

    // Lote posterior chegando antes do primeiro falha por seq faltando
    let batch_1 = SyncBatch::new("DEV-B", 1, vec![e1.clone()]).unwrap();
    let batch_2 = SyncBatch::new("DEV-B", 1, vec![e2.clone(), e3.clone()]).unwrap();
    assert_eq!(
        apply_remote_batch(&conn, &batch_2, 500),
        Err(SyncError::MissingSequence {
            expected: 1,
            got: 2
        })
    );

    // Lotes recebidos fora de ordem e ordenados por `apply_remote_batches` são aplicados
    let report = apply_remote_batches(&conn, &[batch_2.clone(), batch_1.clone()], 500).unwrap();
    assert_eq!(report.applied_entries, 3);
    assert_eq!(report.rules_updated, 1);
    assert_eq!(report.intervals_applied, 2);

    // Consumo por união ([100, 160) U [130, 190) = 90s)
    assert_eq!(consumed_seconds_for_entity(&conn, "social", 0, 1000).unwrap(), 90);

    // Reenvio idêntico é aceito como duplicata ignorada
    let dup = apply_remote_batch(&conn, &batch_1, 510).unwrap();
    assert_eq!(dup.applied_entries, 0);
    assert_eq!(dup.skipped_duplicates, 1);

    // Equivocação (mesmo seq=1 com conteúdo diferente) é recusada
    let alt_e1 = JournalEntry::sign(
        &keys_b,
        "DEV-B",
        1,
        GENESIS_PREV_HASH,
        111,
        false,
        JournalPayload::RuleUpsert {
            rule: sample_rule("social", 1800, 111),
        },
    )
    .unwrap();
    let equiv_batch = SyncBatch::new("DEV-B", 1, vec![alt_e1]).unwrap();
    assert_eq!(
        apply_remote_batch(&conn, &equiv_batch, 520),
        Err(SyncError::Equivocation {
            seq: 1,
            device_id: "DEV-B".into()
        })
    );

    drop(conn);
    let _ = std::fs::remove_file(path);
}

#[test]
fn rule_loosening_rejected_under_anti_cheat_and_tightening_always_accepted() {
    let (conn, path) = open_migrated_db();
    let tamper_log = temp_path("tamper_policy", "log");
    let _ = std::fs::remove_file(&tamper_log);
    let keys_b = DeviceKeys::generate().unwrap();
    register_paired_device(&conn, "DEV-B", "Outro PC", "PEER", &keys_b.public_keys(), 100)
        .unwrap();

    // Regra inicial: 1800 s (30 min)
    let e1 = JournalEntry::sign(
        &keys_b,
        "DEV-B",
        1,
        GENESIS_PREV_HASH,
        100,
        false,
        JournalPayload::RuleUpsert {
            rule: sample_rule("social", 1800, 100),
        },
    )
    .unwrap();
    apply_remote_batch_with_tamper_log(
        &conn,
        &SyncBatch::new("DEV-B", 1, vec![e1.clone()]).unwrap(),
        100,
        Some(&tamper_log),
    )
    .unwrap();
    let mut head_seq = 1;
    let mut head_hash = e1.entry_hash().unwrap();

    // 1. Afrouxar (1800 -> 3600) assinado SOB Anti-Burla: RECUSADO sem travar a corrente
    let loosen_under_ac = JournalEntry::sign(
        &keys_b,
        "DEV-B",
        head_seq + 1,
        head_hash,
        200,
        true,
        JournalPayload::RuleUpsert {
            rule: sample_rule("social", 3600, 200),
        },
    )
    .unwrap();
    let rep1 = apply_remote_batch_with_tamper_log(
        &conn,
        &SyncBatch::new("DEV-B", 1, vec![loosen_under_ac.clone()]).unwrap(),
        200,
        Some(&tamper_log),
    )
    .unwrap();
    assert_eq!(rep1.rules_rejected, 1);
    assert_eq!(rep1.rules_updated, 0);
    head_seq = loosen_under_ac.seq;
    head_hash = loosen_under_ac.entry_hash().unwrap();
    let quota_now: i64 = conn
        .query_row(
            "SELECT daily_quota_seconds FROM rules WHERE entity_id = 'social'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(quota_now, 1800);

    // 2. Excluir regra sob Anti-Burla: RECUSADO sem travar a corrente
    let delete_under_ac = JournalEntry::sign(
        &keys_b,
        "DEV-B",
        head_seq + 1,
        head_hash,
        210,
        true,
        JournalPayload::RuleDelete {
            entity_id: "social".into(),
            deleted_at_utc: 210,
        },
    )
    .unwrap();
    let rep2 = apply_remote_batch_with_tamper_log(
        &conn,
        &SyncBatch::new("DEV-B", 1, vec![delete_under_ac.clone()]).unwrap(),
        210,
        Some(&tamper_log),
    )
    .unwrap();
    assert_eq!(rep2.rules_rejected, 1);
    assert_eq!(rep2.rules_deleted, 0);
    head_seq = delete_under_ac.seq;
    head_hash = delete_under_ac.entry_hash().unwrap();

    // 3. Apertar (1800 -> 900) mesmo SOB Anti-Burla: SEMPRE ACEITO na mesma corrente contínua
    let tighten = JournalEntry::sign(
        &keys_b,
        "DEV-B",
        head_seq + 1,
        head_hash,
        220,
        true,
        JournalPayload::RuleUpsert {
            rule: sample_rule("social", 900, 220),
        },
    )
    .unwrap();
    let rep3 = apply_remote_batch_with_tamper_log(
        &conn,
        &SyncBatch::new("DEV-B", 1, vec![tighten.clone()]).unwrap(),
        220,
        Some(&tamper_log),
    )
    .unwrap();
    assert_eq!(rep3.rules_updated, 1);
    assert_eq!(rep3.rules_rejected, 0);
    head_seq = tighten.seq;
    head_hash = tighten.entry_hash().unwrap();
    let quota_now: i64 = conn
        .query_row(
            "SELECT daily_quota_seconds FROM rules WHERE entity_id = 'social'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(quota_now, 900);

    // 4. Afrouxar (900 -> 2400) assinado FORA do Anti-Burla (e receptor sem Anti-Burla): ACEITO
    let loosen_ok = JournalEntry::sign(
        &keys_b,
        "DEV-B",
        head_seq + 1,
        head_hash,
        300,
        false,
        JournalPayload::RuleUpsert {
            rule: sample_rule("social", 2400, 300),
        },
    )
    .unwrap();
    apply_remote_batch_with_tamper_log(
        &conn,
        &SyncBatch::new("DEV-B", 1, vec![loosen_ok.clone()]).unwrap(),
        300,
        Some(&tamper_log),
    )
    .unwrap();
    head_seq = loosen_ok.seq;
    head_hash = loosen_ok.entry_hash().unwrap();
    let quota_now: i64 = conn
        .query_row(
            "SELECT daily_quota_seconds FROM rules WHERE entity_id = 'social'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(quota_now, 2400);

    // 5. Se o receptor estiver com Anti-Burla local ativo, afrouxamento remoto também é recusado
    conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('anti_cheat_mode', 'CHALLENGE', 350)",
        [],
    )
    .unwrap();
    let loosen_local_ac = JournalEntry::sign(
        &keys_b,
        "DEV-B",
        head_seq + 1,
        head_hash,
        360,
        false,
        JournalPayload::RuleUpsert {
            rule: sample_rule("social", 4000, 360),
        },
    )
    .unwrap();
    let rep5 = apply_remote_batch_with_tamper_log(
        &conn,
        &SyncBatch::new("DEV-B", 1, vec![loosen_local_ac]).unwrap(),
        360,
        Some(&tamper_log),
    )
    .unwrap();
    assert_eq!(rep5.rules_rejected, 1);
    let quota_after: i64 = conn
        .query_row(
            "SELECT daily_quota_seconds FROM rules WHERE entity_id = 'social'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(quota_after, 2400);

    drop(conn);
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(tamper_log);
}

#[test]
fn time_reserve_for_1_2_and_3_devices() {
    // 1 aparelho: recebe toda a sobra
    let r1 = compute_time_reserves(
        1800,
        &[DeviceUsage7d {
            device_id: "A".into(),
            recent_7d_secs: 500,
        }],
        MIN_RESERVE_SECS,
    );
    assert_eq!(r1.get("A"), Some(&1800));
    let r1_small = compute_time_reserves(
        250,
        &[DeviceUsage7d {
            device_id: "A".into(),
            recent_7d_secs: 500,
        }],
        MIN_RESERVE_SECS,
    );
    assert_eq!(r1_small.get("A"), Some(&250));

    // 2 aparelhos: proporcional 3:1 (ambos >= 600s)
    let r2 = compute_time_reserves(
        3600,
        &[
            DeviceUsage7d {
                device_id: "A".into(),
                recent_7d_secs: 3000,
            },
            DeviceUsage7d {
                device_id: "B".into(),
                recent_7d_secs: 1000,
            },
        ],
        MIN_RESERVE_SECS,
    );
    assert_eq!(r2.get("A"), Some(&2700));
    assert_eq!(r2.get("B"), Some(&900));

    // 2 aparelhos: um sem uso recente recebe o mínimo de 10 min (600s)
    let r2_floor = compute_time_reserves(
        3600,
        &[
            DeviceUsage7d {
                device_id: "A".into(),
                recent_7d_secs: 10_000,
            },
            DeviceUsage7d {
                device_id: "B".into(),
                recent_7d_secs: 0,
            },
        ],
        MIN_RESERVE_SECS,
    );
    assert_eq!(r2_floor.get("A"), Some(&3000));
    assert_eq!(r2_floor.get("B"), Some(&600));

    // 3 aparelhos: 6:3:1 em 3600s -> C teria 360s, sobe para 600s; A e B dividem 3000s (2:1)
    let r3 = compute_time_reserves(
        3600,
        &[
            DeviceUsage7d {
                device_id: "A".into(),
                recent_7d_secs: 6000,
            },
            DeviceUsage7d {
                device_id: "B".into(),
                recent_7d_secs: 3000,
            },
            DeviceUsage7d {
                device_id: "C".into(),
                recent_7d_secs: 1000,
            },
        ],
        MIN_RESERVE_SECS,
    );
    assert_eq!(r3.get("A"), Some(&2000));
    assert_eq!(r3.get("B"), Some(&1000));
    assert_eq!(r3.get("C"), Some(&600));
    assert_eq!(r3.values().sum::<i64>(), 3600);

    // 3 aparelhos com resto não divisível e dois no piso: soma exata preservada
    let r3_odd = compute_time_reserves(
        3601,
        &[
            DeviceUsage7d {
                device_id: "A".into(),
                recent_7d_secs: 5000,
            },
            DeviceUsage7d {
                device_id: "B".into(),
                recent_7d_secs: 100,
            },
            DeviceUsage7d {
                device_id: "C".into(),
                recent_7d_secs: 100,
            },
        ],
        MIN_RESERVE_SECS,
    );
    assert_eq!(r3_odd.get("B"), Some(&600));
    assert_eq!(r3_odd.get("C"), Some(&600));
    assert_eq!(r3_odd.get("A"), Some(&2401));
    assert_eq!(r3_odd.values().sum::<i64>(), 3601);

    // 3 aparelhos com todos 0s de uso recente: divisão igual
    let r3_zero = compute_time_reserves(
        3600,
        &[
            DeviceUsage7d {
                device_id: "A".into(),
                recent_7d_secs: 0,
            },
            DeviceUsage7d {
                device_id: "B".into(),
                recent_7d_secs: 0,
            },
            DeviceUsage7d {
                device_id: "C".into(),
                recent_7d_secs: 0,
            },
        ],
        MIN_RESERVE_SECS,
    );
    assert_eq!(r3_zero.get("A"), Some(&1200));
    assert_eq!(r3_zero.get("B"), Some(&1200));
    assert_eq!(r3_zero.get("C"), Some(&1200));

    // Sobra menor que N * 600s: não cria cota fantasma
    let r3_tight = compute_time_reserves(
        900,
        &[
            DeviceUsage7d {
                device_id: "A".into(),
                recent_7d_secs: 600,
            },
            DeviceUsage7d {
                device_id: "B".into(),
                recent_7d_secs: 300,
            },
            DeviceUsage7d {
                device_id: "C".into(),
                recent_7d_secs: 0,
            },
        ],
        MIN_RESERVE_SECS,
    );
    assert_eq!(r3_tight.values().sum::<i64>(), 900);
    assert_eq!(r3_tight.get("A"), Some(&600));
    assert_eq!(r3_tight.get("B"), Some(&300));
    assert_eq!(r3_tight.get("C"), Some(&0));
}

#[test]
fn db_migration_and_end_to_end_local_to_remote_sync_and_reserves() {
    let _guard = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db_a_path = temp_path("e2e_a", "db");
    let _ = std::fs::remove_file(&db_a_path);
    crate::db::init_db(db_a_path.to_str().unwrap()).unwrap();

    // Migração idempotente e presença das 3 tabelas novas
    {
        let conn_a = crate::db::get_conn().lock();
        crate::db::migrate_sync_tables(&conn_a).unwrap();
        for tbl in ["paired_devices", "sync_journal_local", "sync_journal_remote"] {
            let exists: bool = conn_a
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
                    [tbl],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(exists, "tabela {tbl} deve existir após migração");
        }
    }

    let keys_a = DeviceKeys::generate().unwrap();
    let keys_b = DeviceKeys::generate().unwrap();
    let keys_parent = DeviceKeys::generate().unwrap();
    let group_key = GroupKey::generate().unwrap();

    // Aparelho A grava regra + intervalo no diário local e sela em pacote AEAD
    let sealed = {
        let conn_a = crate::db::get_conn().lock();
        append_local_entry(
            &conn_a,
            &keys_a,
            "DEV-A",
            1_000_050,
            false,
            JournalPayload::RuleUpsert {
                rule: sample_rule("social", 3600, 1_000_050),
            },
        )
        .unwrap();
        append_local_entry(
            &conn_a,
            &keys_a,
            "DEV-A",
            1_000_600,
            false,
            JournalPayload::UsageInterval {
                interval_id: "a_1".into(),
                entity_id: "social".into(),
                started_at_utc: 1_000_000,
                ended_at_utc: 1_000_600,
            },
        )
        .unwrap();

        let batch = export_local_batch(&conn_a, "DEV-A", 1, 1).unwrap().unwrap();
        seal_batch(&group_key, &batch).unwrap()
    };

    // Aparelho B (segundo banco isolado) recebe o pacote, decifra, aplica e calcula reserva
    let (conn_b, db_b_path) = open_migrated_db();
    register_paired_device(&conn_b, "DEV-A", "Notebook", "PEER", &keys_a.public_keys(), 900_000)
        .unwrap();
    register_paired_device(
        &conn_b,
        "DEV-PARENT",
        "Responsável",
        "PARENT",
        &keys_parent.public_keys(),
        900_000,
    )
    .unwrap();

    let batch_on_b = open_batch(&group_key, Some(1), &sealed).unwrap();
    apply_remote_batch(&conn_b, &batch_on_b, 1_000_700).unwrap();

    // Uso local em B (sobreposto em parte com A: [1_000_300, 1_000_900) => união [1_000_000, 1_000_900) = 900s)
    // Uso recente anterior (ontem) em B: 300s (total 7d B = 600 + 300 = 900s; A = 600s)
    let _ = keys_b; // chaves de B reservadas para simetria do cenário
    conn_b
        .execute(
            "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
             VALUES ('b_today', 'social', 'DEV-B', 1000300, 1000900, 0),
                    ('b_yesterday', 'social', 'DEV-B', 913600, 913900, 0)",
            [],
        )
        .unwrap();

    let day_start = 1_000_000;
    let now = 1_001_000;
    assert_eq!(
        consumed_seconds_for_entity(&conn_b, "social", day_start, now).unwrap(),
        900
    );

    // Sobra = 3600 - 900 = 2700s; uso 7d: DEV-A = 600s, DEV-B = 900s (2:3); DEV-PARENT não entra na divisão
    let reserves =
        compute_group_reserves_from_db(&conn_b, "social", "DEV-B", 3600, now, day_start).unwrap();
    assert!(!reserves.contains_key("DEV-PARENT"));
    assert_eq!(reserves.get("DEV-A"), Some(&1080));
    assert_eq!(reserves.get("DEV-B"), Some(&1620));
    assert_eq!(reserves.values().sum::<i64>(), 2700);

    drop(conn_b);
    let _ = std::fs::remove_file(db_b_path);
    let _ = std::fs::remove_file(db_a_path);
}

#[test]
fn rule_loosening_policy_edge_cases_and_deterministic_packet_seal() {
    let base = sample_rule("g", 1800, 100);

    // Renomear com mesmo JSON de pattern (ordem de chaves diferente) NÃO afrouxa
    let mut renamed = base.clone();
    renamed.display_name = "Novo Nome".into();
    renamed.pattern = Some(r#"{"sites":["instagram.com","tiktok.com"],"apps":[]}"#.into());
    assert!(!is_rule_loosening(&base, Some(&renamed)));

    // weekend_quota None (1800) -> Some(2400) afrouxa; None -> Some(1200) aperta
    let mut wk_loosen = base.clone();
    wk_loosen.weekend_quota_seconds = Some(2400);
    assert!(is_rule_loosening(&base, Some(&wk_loosen)));

    let mut wk_tighten = base.clone();
    wk_tighten.weekend_quota_seconds = Some(1200);
    assert!(!is_rule_loosening(&base, Some(&wk_tighten)));

    // is_blocked_completely true -> false afrouxa; false -> true aperta
    let mut blocked = base.clone();
    blocked.is_blocked_completely = true;
    assert!(!is_rule_loosening(&base, Some(&blocked)));
    assert!(is_rule_loosening(&blocked, Some(&base)));

    // Reduzir ratchet_locked_until_utc afrouxa
    let mut locked = base.clone();
    locked.ratchet_locked_until_utc = Some(5000);
    assert!(!is_rule_loosening(&base, Some(&locked)));
    assert!(is_rule_loosening(&locked, Some(&base)));

    // Selagem determinística com nonce fixo produz bytes idênticos
    let keys = DeviceKeys::from_secret_bytes([3u8; 32], [4u8; 32]);
    let group_key = GroupKey::from_bytes([5u8; 32]);
    let e = JournalEntry::sign(
        &keys,
        "DEV-X",
        1,
        GENESIS_PREV_HASH,
        100,
        false,
        JournalPayload::RuleUpsert { rule: base },
    )
    .unwrap();
    let batch = SyncBatch::new("DEV-X", 1, vec![e]).unwrap();
    let p1 = packet::seal_batch_with_nonce(&group_key, &batch, &[9u8; 24]).unwrap();
    let p2 = packet::seal_batch_with_nonce(&group_key, &batch, &[9u8; 24]).unwrap();
    assert_eq!(p1, p2);
    assert_eq!(open_batch(&group_key, Some(1), &p1).unwrap(), batch);
}

#[test]
fn rejected_loosening_does_not_stall_chain_and_logs_tamper() {
    let (conn, path) = open_migrated_db();
    let tamper_log = temp_path("tamper_stall", "log");
    let _ = std::fs::remove_file(&tamper_log);
    let keys_b = DeviceKeys::generate().unwrap();
    register_paired_device(&conn, "DEV-B", "Celular", "PEER", &keys_b.public_keys(), 50).unwrap();

    // Regra inicial (seq 1)
    let e1 = JournalEntry::sign(
        &keys_b,
        "DEV-B",
        1,
        GENESIS_PREV_HASH,
        100,
        false,
        JournalPayload::RuleUpsert {
            rule: sample_rule("social", 1800, 100),
        },
    )
    .unwrap();
    apply_remote_batch_with_tamper_log(
        &conn,
        &SyncBatch::new("DEV-B", 1, vec![e1.clone()]).unwrap(),
        100,
        Some(&tamper_log),
    )
    .unwrap();

    // Lote único: [intervalo (seq 2), afrouxar sob Anti-Burla (seq 3), intervalo (seq 4)]
    let e2 = JournalEntry::sign(
        &keys_b,
        "DEV-B",
        2,
        e1.entry_hash().unwrap(),
        150,
        true,
        JournalPayload::UsageInterval {
            interval_id: "b_iv1".into(),
            entity_id: "social".into(),
            started_at_utc: 100,
            ended_at_utc: 150,
        },
    )
    .unwrap();
    let e3 = JournalEntry::sign(
        &keys_b,
        "DEV-B",
        3,
        e2.entry_hash().unwrap(),
        200,
        true,
        JournalPayload::RuleUpsert {
            rule: sample_rule("social", 7200, 200),
        },
    )
    .unwrap();
    let e4 = JournalEntry::sign(
        &keys_b,
        "DEV-B",
        4,
        e3.entry_hash().unwrap(),
        260,
        true,
        JournalPayload::UsageInterval {
            interval_id: "b_iv2".into(),
            entity_id: "social".into(),
            started_at_utc: 200,
            ended_at_utc: 260,
        },
    )
    .unwrap();

    let batch = SyncBatch::new("DEV-B", 1, vec![e2, e3.clone(), e4.clone()]).unwrap();
    let rep = apply_remote_batch_with_tamper_log(&conn, &batch, 300, Some(&tamper_log)).unwrap();
    assert_eq!(rep.applied_entries, 3);
    assert_eq!(rep.intervals_applied, 2);
    assert_eq!(rep.rules_rejected, 1);
    assert_eq!(rep.rules_updated, 0);

    // Regra intacta (1800s)
    let quota: i64 = conn
        .query_row(
            "SELECT daily_quota_seconds FROM rules WHERE entity_id = 'social'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(quota, 1800);

    // Os 2 intervalos foram aplicados em usage_intervals e contam no consumo (50 + 60 = 110s)
    let iv_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM usage_intervals WHERE entity_id = 'social'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(iv_count, 2);
    assert_eq!(consumed_seconds_for_entity(&conn, "social", 0, 1000).unwrap(), 110);

    // Cabeça da corrente avançou para seq=4
    let dev = get_paired_device(&conn, "DEV-B").unwrap().unwrap();
    assert_eq!(dev.last_seq_applied, 4);
    assert_eq!(dev.last_hash_applied, e4.entry_hash().unwrap());

    // Recusa registrada em sync_journal_remote (applied=0, rejected_reason preenchido)
    let (applied_flag, rejected_reason): (i64, Option<String>) = conn
        .query_row(
            "SELECT applied, rejected_reason FROM sync_journal_remote WHERE device_id = 'DEV-B' AND seq = 3",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(applied_flag, 0);
    assert!(rejected_reason
        .as_deref()
        .is_some_and(|r| r.contains("Anti-Burla")));

    // Evento de tamper local registrado
    let events = crate::vault::read_tamper_events_from(&tamper_log, 10);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, "sync_loosening_rejected");
    assert!(events[0].detail.contains("DEV-B"));

    // Próximo lote (seq 5) continua normalmente sem travar
    let e5 = JournalEntry::sign(
        &keys_b,
        "DEV-B",
        5,
        e4.entry_hash().unwrap(),
        320,
        true,
        JournalPayload::UsageInterval {
            interval_id: "b_iv3".into(),
            entity_id: "social".into(),
            started_at_utc: 300,
            ended_at_utc: 320,
        },
    )
    .unwrap();
    let rep_next = apply_remote_batch_with_tamper_log(
        &conn,
        &SyncBatch::new("DEV-B", 1, vec![e5]).unwrap(),
        320,
        Some(&tamper_log),
    )
    .unwrap();
    assert_eq!(rep_next.intervals_applied, 1);
    assert_eq!(consumed_seconds_for_entity(&conn, "social", 0, 1000).unwrap(), 130);

    // Reenvio do lote antigo é aceito como duplicata ignorada
    let dup = apply_remote_batch_with_tamper_log(&conn, &batch, 330, Some(&tamper_log)).unwrap();
    assert_eq!(dup.skipped_duplicates, 3);

    drop(conn);
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(tamper_log);
}

#[test]
fn out_of_order_intervals_before_rule_arrival_match_normal_order() {
    let keys_a = DeviceKeys::generate().unwrap();
    let keys_b = DeviceKeys::generate().unwrap();

    // Lote de A: cria regra 'social' e registra intervalo [120, 180)
    let a1 = JournalEntry::sign(
        &keys_a,
        "DEV-A",
        1,
        GENESIS_PREV_HASH,
        100,
        false,
        JournalPayload::RuleUpsert {
            rule: sample_rule("social", 3600, 100),
        },
    )
    .unwrap();
    let a2 = JournalEntry::sign(
        &keys_a,
        "DEV-A",
        2,
        a1.entry_hash().unwrap(),
        180,
        false,
        JournalPayload::UsageInterval {
            interval_id: "a_1".into(),
            entity_id: "social".into(),
            started_at_utc: 120,
            ended_at_utc: 180,
        },
    )
    .unwrap();
    let batch_a = SyncBatch::new("DEV-A", 1, vec![a1, a2]).unwrap();

    // Lote de B: registra intervalos [100, 160) (sobrepõe A) e [200, 230) antes de A chegar em C
    let b1 = JournalEntry::sign(
        &keys_b,
        "DEV-B",
        1,
        GENESIS_PREV_HASH,
        160,
        false,
        JournalPayload::UsageInterval {
            interval_id: "b_1".into(),
            entity_id: "social".into(),
            started_at_utc: 100,
            ended_at_utc: 160,
        },
    )
    .unwrap();
    let b2 = JournalEntry::sign(
        &keys_b,
        "DEV-B",
        2,
        b1.entry_hash().unwrap(),
        230,
        false,
        JournalPayload::UsageInterval {
            interval_id: "b_2".into(),
            entity_id: "social".into(),
            started_at_utc: 200,
            ended_at_utc: 230,
        },
    )
    .unwrap();
    let batch_b = SyncBatch::new("DEV-B", 1, vec![b1, b2]).unwrap();

    // Receptor C: ordem B antes de A
    let (conn_c, path_c) = open_migrated_db();
    register_paired_device(&conn_c, "DEV-A", "PC", "PEER", &keys_a.public_keys(), 50).unwrap();
    register_paired_device(&conn_c, "DEV-B", "Cel", "PEER", &keys_b.public_keys(), 50).unwrap();

    let rep_c_b = apply_remote_batch(&conn_c, &batch_b, 300).unwrap();
    assert_eq!(rep_c_b.intervals_pending, 2);
    assert_eq!(rep_c_b.intervals_applied, 0);
    let pending_rows: i64 = conn_c
        .query_row(
            "SELECT COUNT(*) FROM sync_journal_remote WHERE applied = 0 AND rejected_reason IS NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(pending_rows, 2);

    let rep_c_a = apply_remote_batch(&conn_c, &batch_a, 310).unwrap();
    assert_eq!(rep_c_a.rules_updated, 1);
    assert_eq!(rep_c_a.intervals_applied, 3); // 2 pendentes de B + 1 de A

    // Receptor D: ordem normal A antes de B
    let (conn_d, path_d) = open_migrated_db();
    register_paired_device(&conn_d, "DEV-A", "PC", "PEER", &keys_a.public_keys(), 50).unwrap();
    register_paired_device(&conn_d, "DEV-B", "Cel", "PEER", &keys_b.public_keys(), 50).unwrap();
    apply_remote_batch(&conn_d, &batch_a, 300).unwrap();
    apply_remote_batch(&conn_d, &batch_b, 310).unwrap();

    // Consumo e linhas em usage_intervals devem ser idênticos ([100,180) U [200,230) = 80 + 30 = 110s)
    let consumed_c = consumed_seconds_for_entity(&conn_c, "social", 0, 1000).unwrap();
    let consumed_d = consumed_seconds_for_entity(&conn_d, "social", 0, 1000).unwrap();
    assert_eq!(consumed_c, 110);
    assert_eq!(consumed_c, consumed_d);

    let load_ivs = |c: &Connection| -> Vec<(String, String, i64, i64)> {
        let mut st = c
            .prepare(
                "SELECT interval_id, device_id, started_at_utc, ended_at_utc
                 FROM usage_intervals WHERE entity_id = 'social' ORDER BY interval_id ASC",
            )
            .unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect()
    };
    assert_eq!(load_ivs(&conn_c), load_ivs(&conn_d));

    drop(conn_c);
    drop(conn_d);
    let _ = std::fs::remove_file(path_c);
    let _ = std::fs::remove_file(path_d);
}

#[test]
fn key_envelope_cipher_path_with_fake_protects_keys_and_detects_tamper() {
    use chacha20poly1305::{
        aead::{Aead, KeyInit},
        XChaCha20Poly1305, XNonce,
    };

    struct FakeUserKeyCipher {
        secret: [u8; 32],
    }

    impl KeyEnvelopeCipher for FakeUserKeyCipher {
        fn format_id(&self) -> &'static str {
            "fake-dpapi-v1"
        }

        fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>, SyncError> {
            let cipher = XChaCha20Poly1305::new((&self.secret).into());
            let mut nonce = [0u8; 24];
            getrandom::getrandom(&mut nonce).map_err(|e| SyncError::Crypto(e.to_string()))?;
            let ct = cipher
                .encrypt(XNonce::from_slice(&nonce), plaintext)
                .map_err(|e| SyncError::Crypto(e.to_string()))?;
            let mut out = Vec::with_capacity(24 + ct.len());
            out.extend_from_slice(&nonce);
            out.extend_from_slice(&ct);
            Ok(out)
        }

        fn open(&self, sealed: &[u8]) -> Result<Vec<u8>, SyncError> {
            if sealed.len() < 24 {
                return Err(SyncError::Crypto("envelope truncado".into()));
            }
            let cipher = XChaCha20Poly1305::new((&self.secret).into());
            cipher
                .decrypt(XNonce::from_slice(&sealed[..24]), &sealed[24..])
                .map_err(|_| SyncError::Crypto("falha ao decifrar envelope fake".into()))
        }
    }

    let key_file = temp_path("keys_cipher", "json");
    let _ = std::fs::remove_file(&key_file);
    let cipher = FakeUserKeyCipher { secret: [42u8; 32] };
    let wrong_cipher = FakeUserKeyCipher { secret: [99u8; 32] };

    let k1 = DeviceKeys::load_or_create_at_with_cipher(&key_file, &cipher).unwrap();
    let raw_text = std::fs::read_to_string(&key_file).unwrap();
    assert!(raw_text.contains("fake-dpapi-v1"));
    assert!(
        !raw_text.contains("ed25519_secret") && !raw_text.contains("x25519_secret"),
        "arquivo cifrado não pode conter segredos em texto claro"
    );

    // Recarga com a cifra correta devolve as mesmas chaves
    let k1_reloaded = DeviceKeys::load_or_create_at_with_cipher(&key_file, &cipher).unwrap();
    assert_eq!(k1.ed25519_public_bytes(), k1_reloaded.ed25519_public_bytes());
    assert_eq!(k1.x25519_public_bytes(), k1_reloaded.x25519_public_bytes());

    // Cifra de outro usuário falha fechado
    assert!(matches!(
        DeviceKeys::load_or_create_at_with_cipher(&key_file, &wrong_cipher),
        Err(SyncError::Crypto(_))
    ));

    // Adulteração no ciphertext falha fechado
    let mut env: serde_json::Value = serde_json::from_str(&raw_text).unwrap();
    let hex_ct = env["ciphertext_hex"].as_str().unwrap().to_string();
    let mut bytes = hex_ct.into_bytes();
    bytes[0] = if bytes[0] == b'0' { b'1' } else { b'0' };
    env["ciphertext_hex"] = serde_json::Value::String(String::from_utf8(bytes).unwrap());
    std::fs::write(&key_file, serde_json::to_vec(&env).unwrap()).unwrap();
    assert!(matches!(
        DeviceKeys::load_or_create_at_with_cipher(&key_file, &cipher),
        Err(SyncError::Crypto(_))
    ));

    // Substituir por JSON em texto claro também é recusado (fail-closed)
    std::fs::write(
        &key_file,
        br#"{"ed25519_secret":[1],"ed25519_public":[1],"x25519_secret":[1],"x25519_public":[1]}"#,
    )
    .unwrap();
    assert!(matches!(
        DeviceKeys::load_or_create_at_with_cipher(&key_file, &cipher),
        Err(SyncError::Crypto(_))
    ));

    let _ = std::fs::remove_file(&key_file);
}

#[test]
fn remote_rule_delete_moves_rule_and_intervals_to_deleted_trash() {
    let (conn, path) = open_migrated_db();
    let keys_a = DeviceKeys::generate().unwrap();
    register_paired_device(&conn, "DEV-A", "PC", "PEER", &keys_a.public_keys(), 50).unwrap();

    let e1 = JournalEntry::sign(
        &keys_a,
        "DEV-A",
        1,
        GENESIS_PREV_HASH,
        100,
        false,
        JournalPayload::RuleUpsert {
            rule: sample_rule("social", 1800, 100),
        },
    )
    .unwrap();
    let e2 = JournalEntry::sign(
        &keys_a,
        "DEV-A",
        2,
        e1.entry_hash().unwrap(),
        160,
        false,
        JournalPayload::UsageInterval {
            interval_id: "iv_del_1".into(),
            entity_id: "social".into(),
            started_at_utc: 100,
            ended_at_utc: 160,
        },
    )
    .unwrap();
    let e3 = JournalEntry::sign(
        &keys_a,
        "DEV-A",
        3,
        e2.entry_hash().unwrap(),
        200,
        false,
        JournalPayload::RuleDelete {
            entity_id: "social".into(),
            deleted_at_utc: 200,
        },
    )
    .unwrap();

    let rep = apply_remote_batch(
        &conn,
        &SyncBatch::new("DEV-A", 1, vec![e1, e2, e3]).unwrap(),
        200,
    )
    .unwrap();
    assert_eq!(rep.rules_deleted, 1);

    // Regra saiu de `rules`, mas foi para `deleted_trash` com seus intervalos
    let trash_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM deleted_trash WHERE kind = 'rule' AND id = 'social'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(trash_count, 1);

    // Desfazer dentro da janela restaura regra e intervalo
    {
        let tx = conn.unchecked_transaction().unwrap();
        crate::db::restore_deleted_tx(&tx, crate::db::TRASH_KIND_RULE, "social", 205).unwrap();
        tx.commit().unwrap();
    }
    let restored_iv_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM usage_intervals WHERE entity_id = 'social' AND interval_id = 'iv_del_1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(restored_iv_count, 1);

    drop(conn);
    let _ = std::fs::remove_file(path);
}

fn open_sync_device_db(
    prefix: &str,
    device_id: &str,
    app_mode: &str,
    device_role: &str,
) -> (parking_lot::Mutex<Connection>, PathBuf) {
    let (conn, path) = open_migrated_db();
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS open_attempts (
            id TEXT PRIMARY KEY,
            entity TEXT NOT NULL,
            rule_id TEXT NOT NULL,
            kind TEXT NOT NULL,
            ts_utc INTEGER NOT NULL,
            device_id TEXT NOT NULL
        );",
    )
    .unwrap();
    for (k, v) in [
        ("device_id", device_id),
        ("app_mode", app_mode),
        ("device_role", device_role),
        ("is_paired", "false"),
    ] {
        conn.execute(
            "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, 1000)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [k, v],
        )
        .unwrap();
    }
    let _ = prefix;
    (parking_lot::Mutex::new(conn), path)
}

#[test]
fn pairing_codes_bijection_uri_and_guardian_password_hash() {
    let pin = auth::generate_pairing_pin_8().unwrap();
    assert_eq!(pin.len(), 8);
    let words = auth::pin_to_words(&pin).unwrap();
    assert_eq!(words.split('-').count(), 6);
    assert_eq!(auth::normalize_pairing_code(&words), Some(pin.clone()));
    assert_eq!(
        auth::normalize_pairing_code(&auth::format_pairing_pin(&pin)),
        Some(pin.clone())
    );

    let keys = DeviceKeys::generate().unwrap();
    let uri = auth::build_pairing_uri(
        "DEV-CHILD",
        "Celular do Filho",
        "android",
        &keys.public_keys(),
        &["192.168.1.50:5548".to_string()],
        &pin,
        1700000600,
    );
    assert!(uri.contains("role=CHILD"));
    assert!(uri.contains("mode=PARENTAL"));
    assert!(!uri.contains("guardian"));

    let parsed = auth::parse_pairing_uri(&uri).unwrap();
    assert_eq!(parsed.device_id, "DEV-CHILD");
    assert_eq!(parsed.display_name, "Celular do Filho");
    assert_eq!(parsed.platform, "android");
    assert_eq!(parsed.public_keys, keys.public_keys());
    assert_eq!(parsed.code, pin);
    assert_eq!(parsed.expires_at_utc, 1700000600);

    let hash = auth::hash_guardian_password("SenhaForte123").unwrap();
    assert!(auth::verify_guardian_password_hash(&hash, "SenhaForte123"));
    assert!(!auth::verify_guardian_password_hash(&hash, &pin));
    assert!(!auth::verify_guardian_password_hash(&hash, "errada"));
}

#[test]
fn pairing_secret_right_wrong_expired_and_lockout_after_5_errors() {
    let (child_db, child_path) = open_sync_device_db("pair_child", "DEV-CHILD", "PARENTAL", "CHILD");
    let child_keys = DeviceKeys::generate().unwrap();
    let parent_keys = DeviceKeys::generate().unwrap();
    let _child_gk_dir = TempDirGuard::new("child_gk");
    let child_gk_path = _child_gk_dir.path("group_key.json");

    let now = 2_000_000_000i64;
    let session = {
        let conn = child_db.lock();
        pairing::start_pairing_session(
            &conn,
            &child_keys,
            &["127.0.0.1:5548".to_string()],
            now,
        )
        .unwrap()
    };

    let guardian_hash = auth::hash_guardian_password("Guardi@o99").unwrap();
    let gk_state = keys::GroupKeyState::generate_initial().unwrap();
    let hh = b"noise-handshake-hash-test-32byte";

    // 1. Segredo errado -> recusa clara e registra tentativa no diário
    for attempt in 1..=4 {
        let bad_req = pairing::build_pair_init_request(
            &parent_keys,
            "DEV-PARENT",
            "PC Pai",
            5548,
            hh,
            "00000000",
            &gk_state,
            &guardian_hash,
        )
        .unwrap();
        let conn = child_db.lock();
        let resp = pairing::handle_pair_init_request(
            &conn,
            &child_keys,
            hh,
            Some(parent_keys.x25519_public_bytes()),
            Some("127.0.0.1"),
            &bad_req,
            &child_gk_path,
            now + attempt,
        )
        .unwrap();
        match resp {
            pairing::PairResponse::Rejected {
                code,
                retry_after_secs,
                ..
            } => {
                assert_eq!(code, "INVALID_CODE");
                assert!(retry_after_secs.is_none());
            }
            other => panic!("esperava Rejected, veio {other:?}"),
        }
    }

    // 2. 5o erro seguido -> bloqueio de 5 min + evento de tamper
    let bad_req_5 = pairing::build_pair_init_request(
        &parent_keys,
        "DEV-PARENT",
        "PC Pai",
        5548,
        hh,
        "99999999",
        &gk_state,
        &guardian_hash,
    )
    .unwrap();
    {
        let conn = child_db.lock();
        let resp = pairing::handle_pair_init_request(
            &conn,
            &child_keys,
            hh,
            Some(parent_keys.x25519_public_bytes()),
            Some("127.0.0.1"),
            &bad_req_5,
            &child_gk_path,
            now + 5,
        )
        .unwrap();
        match resp {
            pairing::PairResponse::Rejected {
                code,
                retry_after_secs,
                ..
            } => {
                assert_eq!(code, "INVALID_CODE");
                assert_eq!(retry_after_secs, Some(300));
            }
            other => panic!("esperava lockout na 5a tentativa, veio {other:?}"),
        }

        // Durante os 5 minutos, até o código certo é bloqueado
        let good_req_during_lock = pairing::build_pair_init_request(
            &parent_keys,
            "DEV-PARENT",
            "PC Pai",
            5548,
            hh,
            &session.pin_code,
            &gk_state,
            &guardian_hash,
        )
        .unwrap();
        let resp_locked = pairing::handle_pair_init_request(
            &conn,
            &child_keys,
            hh,
            Some(parent_keys.x25519_public_bytes()),
            Some("127.0.0.1"),
            &good_req_during_lock,
            &child_gk_path,
            now + 100,
        )
        .unwrap();
        assert!(matches!(
            resp_locked,
            pairing::PairResponse::Rejected { ref code, .. } if code == "LOCKED_OUT"
        ));

        let attempt_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sync_journal_local WHERE payload_type = 'attempt'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(attempt_count, 5);
        let tamper_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sync_journal_local WHERE payload_type = 'tamper_event'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(tamper_count, 1);
    }

    // 3. Sessão expirada (passados 10 min + lockout) -> recusa EXPIRED
    {
        let conn = child_db.lock();
        let req_expired = pairing::build_pair_init_request(
            &parent_keys,
            "DEV-PARENT",
            "PC Pai",
            5548,
            hh,
            &session.pin_code,
            &gk_state,
            &guardian_hash,
        )
        .unwrap();
        let resp_exp = pairing::handle_pair_init_request(
            &conn,
            &child_keys,
            hh,
            Some(parent_keys.x25519_public_bytes()),
            Some("127.0.0.1"),
            &req_expired,
            &child_gk_path,
            now + 700,
        )
        .unwrap();
        assert!(matches!(
            resp_exp,
            pairing::PairResponse::Rejected { ref code, .. } if code == "EXPIRED"
        ));
    }

    // 4. Nova sessão + segredo certo (em 6 palavras!) -> aceita e grava senha do responsável
    let session2 = {
        let conn = child_db.lock();
        pairing::start_pairing_session(
            &conn,
            &child_keys,
            &["127.0.0.1:5548".to_string()],
            now + 800,
        )
        .unwrap()
    };
    let mut ok_req = pairing::build_pair_init_request(
        &parent_keys,
        "DEV-PARENT",
        "PC Pai",
        5548,
        hh,
        &session2.word_code,
        &gk_state,
        &guardian_hash,
    )
    .unwrap();
    // S3 + CLOUD-CRED: a conta de nuvem do responsável vai junto (canal Noise cifrado) e é gravada só no serviço.
    let _srv_dir = TempDirGuard::new("pair_cloud_srv");
    let srv = crate::sync::cloud::guard_ipc::start_test_guard_server(
        _srv_dir.0.clone(),
        "child",
        child_path.clone(),
    );
    let _guard_scope = crate::sync::cloud::guard_ipc::TestGuardScope::install(srv.client());
    ok_req.cloud_account = Some(crate::sync::cloud::account::CloudAccount::webdav(
        "https://nuvem.exemplo.com/dav/",
        "pai",
        "senha-de-app",
    ));
    let nonce = ok_req.client_nonce;
    let resp_ok = {
        let conn = child_db.lock();
        pairing::handle_pair_init_request(
            &conn,
            &child_keys,
            hh,
            Some(parent_keys.x25519_public_bytes()),
            Some("127.0.0.1"),
            &ok_req,
            &child_gk_path,
            now + 810,
        )
        .unwrap()
    };
    let (cid, _, _, ckeys) = pairing::verify_pair_accepted_response(
        hh,
        Some(child_keys.x25519_public_bytes()),
        Some("DEV-CHILD"),
        Some(&child_keys.public_keys()),
        &session2.pin_code,
        &nonce,
        &resp_ok,
    )
    .unwrap();
    assert_eq!(cid, "DEV-CHILD");
    assert_eq!(ckeys, child_keys.public_keys());
    assert!(
        crate::sync::cloud::account::load_account(&crate::sync::cloud::account::account_path(
            &child_gk_path,
        ))
        .unwrap()
        .is_none(),
        "cloud_account.json do usuário não pode existir no modo filho"
    );
    let child_cloud =
        crate::sync::cloud::account::load_privileged_account(&srv.cloud_account_file())
            .unwrap()
            .expect("serviço recebeu a conta de nuvem do responsável");
    assert_eq!(child_cloud.webdav_url, "https://nuvem.exemplo.com/dav");
    assert_eq!(child_cloud.username, "pai");

    // PIN de pareamento NUNCA destrava o filho; só a senha do responsável destrava!
    {
        let conn = child_db.lock();
        assert!(!auth::verify_stored_guardian_password(&conn, &session2.pin_code));
        assert!(auth::verify_stored_guardian_password(&conn, "Guardi@o99"));
        let paired = get_paired_device(&conn, "DEV-PARENT").unwrap().unwrap();
        assert_eq!(paired.role, "PARENT");
    }

    drop(child_db);
    let _ = std::fs::remove_file(child_path);
    let _ = std::fs::remove_file(child_gk_path);
}

#[test]
fn two_noise_servers_pair_sync_enforce_roles_and_unpair_rotates_key() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    let (parent_db_raw, parent_path) =
        open_sync_device_db("srv_parent", "DEV-PAI", "PARENTAL", "PARENT");
    let (child_db_raw, child_path) =
        open_sync_device_db("srv_child", "DEV-FILHO", "PARENTAL", "CHILD");
    let parent_db = Arc::new(parent_db_raw);
    let child_db = Arc::new(child_db_raw);

    let parent_keys = DeviceKeys::generate().unwrap();
    let child_keys = DeviceKeys::generate().unwrap();
    let _parent_gk_dir = TempDirGuard::new("srv_parent_gk");
    let _child_gk_dir = TempDirGuard::new("srv_child_gk");
    let parent_gk_path = _parent_gk_dir.path("group_key.json");
    let child_gk_path = _child_gk_dir.path("group_key.json");

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();

    let (parent_listener, parent_port, child_listener, child_port) = rt.block_on(async {
        let pl = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let pp = pl.local_addr().unwrap().port();
        let cl = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let cp = cl.local_addr().unwrap().port();
        (pl, pp, cl, cp)
    });

    let parent_ctx = Arc::new(net::SyncContext {
        db: net::SyncDb::Isolated(Arc::clone(&parent_db)),
        keys: parent_keys.clone(),
        live_keys: None,
        group_key_path: parent_gk_path.clone(),
        listen_port: parent_port,
        on_remote_change: None,
    });
    let child_ctx = Arc::new(net::SyncContext {
        db: net::SyncDb::Isolated(Arc::clone(&child_db)),
        keys: child_keys.clone(),
        live_keys: None,
        group_key_path: child_gk_path.clone(),
        listen_port: child_port,
        on_remote_change: None,
    });

    let stop = Arc::new(AtomicBool::new(false));
    let _h_p = rt.spawn(net::run_sync_server(
        parent_listener,
        Arc::clone(&parent_ctx),
        Arc::clone(&stop),
    ));
    let _h_c = rt.spawn(net::run_sync_server(
        child_listener,
        Arc::clone(&child_ctx),
        Arc::clone(&stop),
    ));

    let now = 2_000_100_000i64;
    let child_addr = format!("127.0.0.1:{child_port}");
    let session = {
        let conn = child_db.lock();
        pairing::start_pairing_session(&conn, &child_keys, std::slice::from_ref(&child_addr), now)
            .unwrap()
    };

    // 1. Pareamento real por TCP + Noise usando o QR URI do filho
    let pair_out = rt
        .block_on(net::pair_with_child_over_tcp(
            &parent_ctx,
            &session.qr_payload,
            None,
            "MinhaSenhaPai",
            now,
        ))
        .unwrap();
    assert_eq!(pair_out.child_device_id, "DEV-FILHO");

    // 2. Pai cria regra -> sincroniza via Noise -> passa a valer no Filho como "definida pelo responsável"
    {
        let conn = parent_db.lock();
        conn.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, updated_at_utc, target_type, pattern)
             VALUES ('yt', 'YouTube', 900, 0, 'PARENTAL', ?1, 'SITE', 'youtube.com')",
            [now + 10],
        )
        .unwrap();
    }
    let sync_out = rt
        .block_on(net::sync_with_peer_over_tcp(
            &parent_ctx,
            "DEV-FILHO",
            &child_addr,
            now + 11,
        ))
        .unwrap();
    assert!(sync_out.sent_entries >= 1);

    {
        let conn = child_db.lock();
        assert!(is_rule_guardian_managed(&conn, "yt"));
        let child_rule: (i64, String) = conn
            .query_row(
                "SELECT daily_quota_seconds, mode FROM rules WHERE entity_id = 'yt'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(child_rule, (900, "PARENTAL".to_string()));

        // No filho, remover ou afrouxar localmente é recusado; apertar (600 s) é aceito
        assert!(validate_local_child_rule_mutation(&conn, "yt", None).is_err());
        let mut looser = load_rule_snapshot(&conn, "yt").unwrap().unwrap();
        looser.daily_quota_seconds = 3600;
        assert!(validate_local_child_rule_mutation(&conn, "yt", Some(&looser)).is_err());
        let mut tighter = looser.clone();
        tighter.daily_quota_seconds = 600;
        assert!(validate_local_child_rule_mutation(&conn, "yt", Some(&tighter)).is_ok());
    }

    // 3. Filho registra uso e tentativa + tenta enviar afrouxamento para o Pai ->
    //    Pai aceita uso e tentativa, e RECUSA o afrouxamento mantendo 900 s!
    {
        let conn = child_db.lock();
        conn.execute(
            "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
             VALUES ('iv_child_1', 'yt', 'DEV-FILHO', ?1, ?2, 0)",
            [now + 20, now + 140],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO open_attempts (id, entity, rule_id, kind, ts_utc, device_id)
             VALUES ('att_1', 'youtube.com', 'yt', 'blocked', ?1, 'DEV-FILHO')",
            [now + 150],
        )
        .unwrap();
        let mut child_cheat = load_rule_snapshot(&conn, "yt").unwrap().unwrap();
        child_cheat.daily_quota_seconds = 7200;
        child_cheat.updated_at_utc = now + 200;
        append_local_entry(
            &conn,
            &child_keys,
            "DEV-FILHO",
            now + 200,
            false,
            JournalPayload::RuleUpsert { rule: child_cheat },
        )
        .unwrap();
    }

    let sync_back = rt
        .block_on(net::sync_with_peer_over_tcp(
            &parent_ctx,
            "DEV-FILHO",
            &child_addr,
            now + 210,
        ))
        .unwrap();
    assert_eq!(sync_back.received_report.intervals_applied, 1);
    assert_eq!(sync_back.received_report.rules_rejected, 1);

    {
        let conn = parent_db.lock();
        let quota_on_parent: i64 = conn
            .query_row(
                "SELECT daily_quota_seconds FROM rules WHERE entity_id = 'yt'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(quota_on_parent, 900, "afrouxamento do filho não pode alterar regra do pai");
        let child_consumed = consumed_seconds_for_entity(&conn, "yt", now, now + 1000).unwrap();
        assert_eq!(child_consumed, 120);
    }

    // 4. Pai edita regra para afrouxar (1800 s) -> Filho ACEITA porque veio do Pai!
    {
        let conn = parent_db.lock();
        conn.execute(
            "UPDATE rules SET daily_quota_seconds = 1800, updated_at_utc = ?1 WHERE entity_id = 'yt'",
            [now + 300],
        )
        .unwrap();
    }
    let sync_parent_loosen = rt
        .block_on(net::sync_with_peer_over_tcp(
            &parent_ctx,
            "DEV-FILHO",
            &child_addr,
            now + 305,
        ))
        .unwrap();
    assert_eq!(sync_parent_loosen.sent_entries, 1);
    {
        let conn = child_db.lock();
        let quota_on_child: i64 = conn
            .query_row(
                "SELECT daily_quota_seconds FROM rules WHERE entity_id = 'yt'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(quota_on_child, 1800, "pai deve conseguir editar/afrouxar regra no filho");
    }

    // 5. Desparear pelo Pai -> remove o par dos dois lados e rotaciona a chave nos dois!
    let gk_before_parent = keys::GroupKeyState::load_at(&parent_gk_path).unwrap().unwrap();
    let gk_before_child = keys::GroupKeyState::load_at(&child_gk_path).unwrap().unwrap();
    assert_eq!(gk_before_parent.group_key, gk_before_child.group_key);

    let notified = rt
        .block_on(net::unpair_device_over_tcp(
            &parent_ctx,
            "DEV-FILHO",
            None,
            now + 400,
        ))
        .unwrap();
    assert!(notified);

    {
        let p_conn = parent_db.lock();
        assert!(list_paired_devices(&p_conn).unwrap().is_empty());
    }
    {
        let c_conn = child_db.lock();
        assert!(list_paired_devices(&c_conn).unwrap().is_empty());
        assert!(!is_rule_guardian_managed(&c_conn, "yt"));
    }

    let gk_after_parent = keys::GroupKeyState::load_at(&parent_gk_path).unwrap().unwrap();
    let gk_after_child = keys::GroupKeyState::load_at(&child_gk_path).unwrap().unwrap();
    assert_eq!(gk_after_parent.key_epoch, gk_before_parent.key_epoch + 1);
    assert_ne!(gk_after_parent.group_key, gk_before_parent.group_key);
    assert_eq!(gk_after_child.key_epoch, gk_before_child.key_epoch + 1);
    assert_ne!(gk_after_child.group_key, gk_before_child.group_key);

    stop.store(true, Ordering::SeqCst);
    rt.shutdown_timeout(std::time::Duration::from_secs(1));
    drop(parent_ctx);
    drop(child_ctx);
    drop(parent_db);
    drop(child_db);
    let _ = std::fs::remove_file(parent_path);
    let _ = std::fs::remove_file(child_path);
    let _ = std::fs::remove_file(parent_gk_path);
    let _ = std::fs::remove_file(child_gk_path);
}

#[test]
fn two_parents_keep_independent_guardian_passwords_and_both_unlock_child() {
    let (child_db, child_path) = open_sync_device_db("two_p_child", "DEV-FILHO", "PARENTAL", "CHILD");
    let child_keys = DeviceKeys::generate().unwrap();
    let parent1_keys = DeviceKeys::generate().unwrap();
    let parent2_keys = DeviceKeys::generate().unwrap();
    let _child_gk_dir = TempDirGuard::new("two_p_gk");
    let child_gk_path = _child_gk_dir.path("group_key.json");

    let now = 2_000_200_000i64;
    let gk_state = keys::GroupKeyState::generate_initial().unwrap();
    let hh = b"noise-handshake-hash-test-32byte";
    let hash1 = auth::hash_guardian_password("senha1234").unwrap();
    let hash2 = auth::hash_guardian_password("outra5678").unwrap();

    // 1. Primeiro pai pareia com senha1234
    let s1 = {
        let conn = child_db.lock();
        pairing::start_pairing_session(&conn, &child_keys, &["127.0.0.1:5548".to_string()], now)
            .unwrap()
    };
    let req1 = pairing::build_pair_init_request(
        &parent1_keys,
        "DEV-PAI-1",
        "Linux Pai",
        5548,
        hh,
        &s1.pin_code,
        &gk_state,
        &hash1,
    )
    .unwrap();
    {
        let conn = child_db.lock();
        let resp1 = pairing::handle_pair_init_request(
            &conn,
            &child_keys,
            hh,
            Some(parent1_keys.x25519_public_bytes()),
            Some("127.0.0.1"),
            &req1,
            &child_gk_path,
            now + 1,
        )
        .unwrap();
        assert!(matches!(resp1, pairing::PairResponse::Accepted { .. }));
    }

    // 2. Segundo pai pareia com outra5678 — NÃO pode apagar a do 1o pai
    let s2 = {
        let conn = child_db.lock();
        pairing::start_pairing_session(&conn, &child_keys, &["127.0.0.1:5548".to_string()], now + 2)
            .unwrap()
    };
    let req2 = pairing::build_pair_init_request(
        &parent2_keys,
        "DEV-PAI-2",
        "Windows Pai",
        5548,
        hh,
        &s2.pin_code,
        &gk_state,
        &hash2,
    )
    .unwrap();
    {
        let conn = child_db.lock();
        let resp2 = pairing::handle_pair_init_request(
            &conn,
            &child_keys,
            hh,
            Some(parent2_keys.x25519_public_bytes()),
            Some("127.0.0.1"),
            &req2,
            &child_gk_path,
            now + 3,
        )
        .unwrap();
        assert!(matches!(resp2, pairing::PairResponse::Accepted { .. }));

        assert!(auth::verify_stored_guardian_password(&conn, "senha1234"));
        assert!(auth::verify_stored_guardian_password(&conn, "outra5678"));
        assert!(!auth::verify_stored_guardian_password(&conn, "errada"));

        // Removendo o 1o pai, apenas a senha do 2o permanece
        merge::remove_paired_device(&conn, "DEV-PAI-1").unwrap();
        assert!(!auth::verify_stored_guardian_password(&conn, "senha1234"));
        assert!(auth::verify_stored_guardian_password(&conn, "outra5678"));
    }

    drop(child_db);
    let _ = std::fs::remove_file(child_path);
    let _ = std::fs::remove_file(child_gk_path);
}

#[test]
fn personal_rules_do_not_go_to_child_and_repair_resends_parental_rules_with_installed_apps_and_left_notice() {
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    let (parent_db_raw, parent_path) =
        open_sync_device_db("s2_parent", "DEV-PAI", "PARENTAL", "PARENT");
    let (child_db_raw, child_path) =
        open_sync_device_db("s2_child", "DEV-FILHO", "PARENTAL", "CHILD");
    let parent_db = Arc::new(parent_db_raw);
    let child_db = Arc::new(child_db_raw);

    let parent_keys = DeviceKeys::generate().unwrap();
    let child_keys = DeviceKeys::generate().unwrap();
    let _parent_gk_dir = TempDirGuard::new("s2_p_gk");
    let _child_gk_dir = TempDirGuard::new("s2_c_gk");
    let parent_gk_path = _parent_gk_dir.path("group_key.json");
    let child_gk_path = _child_gk_dir.path("group_key.json");

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let (parent_listener, parent_port, child_listener, child_port) = rt.block_on(async {
        let pl = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let pp = pl.local_addr().unwrap().port();
        let cl = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let cp = cl.local_addr().unwrap().port();
        (pl, pp, cl, cp)
    });

    let parent_ctx = Arc::new(net::SyncContext {
        db: net::SyncDb::Isolated(Arc::clone(&parent_db)),
        keys: parent_keys.clone(),
        live_keys: None,
        group_key_path: parent_gk_path.clone(),
        listen_port: parent_port,
        on_remote_change: None,
    });
    let child_ctx = Arc::new(net::SyncContext {
        db: net::SyncDb::Isolated(Arc::clone(&child_db)),
        keys: child_keys.clone(),
        live_keys: None,
        group_key_path: child_gk_path.clone(),
        listen_port: child_port,
        on_remote_change: None,
    });
    let stop = Arc::new(AtomicBool::new(false));
    let _hp = rt.spawn(net::run_sync_server(parent_listener, Arc::clone(&parent_ctx), Arc::clone(&stop)));
    let _hc = rt.spawn(net::run_sync_server(child_listener, Arc::clone(&child_ctx), Arc::clone(&stop)));

    let now = 2_000_300_000i64;
    let child_addr = format!("127.0.0.1:{child_port}");
    let parent_addr = format!("127.0.0.1:{parent_port}");

    // Pai já tinha uma regra PESSOAL antiga + uma regra PARENTAL (S2-9)
    {
        let conn = parent_db.lock();
        conn.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, updated_at_utc, target_type, pattern)
             VALUES ('personal_old', 'Focus Pessoal', 3600, 0, 'SELF_CONTROL', ?1, 'SITE', 'reddit.com')",
            [now],
        ).unwrap();
        conn.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, updated_at_utc, target_type, pattern)
             VALUES ('parental_yt', 'YouTube Filho', 0, 1, 'PARENTAL', ?1, 'SITE', 'youtube.com')",
            [now],
        ).unwrap();
    }
    // Filho publica sua lista de apps instalados (S2-2)
    {
        let conn = child_db.lock();
        merge::set_local_installed_apps_in_db(
            &conn,
            &[journal::SyncInstalledApp {
                id: "com.zhiliaoapp.musically".to_string(),
                name: "TikTok".to_string(),
                exec: "com.zhiliaoapp.musically".to_string(),
            }],
            now,
        )
        .unwrap();
    }

    let s1 = {
        let conn = child_db.lock();
        pairing::start_pairing_session(&conn, &child_keys, std::slice::from_ref(&child_addr), now).unwrap()
    };
    rt.block_on(net::pair_with_child_over_tcp(&parent_ctx, &s1.qr_payload, None, "SenhaPai1", now + 1)).unwrap();

    // S2-9: regra pessoal NÃO foi para o filho; regra parental foi e tem guardian_managed=1
    // S2-2: pai recebeu lista de apps instalados do filho
    {
        let c_conn = child_db.lock();
        assert!(load_rule_snapshot(&c_conn, "personal_old").unwrap().is_none(), "regra pessoal do pai não deve ir para o filho");
        assert!(is_rule_guardian_managed(&c_conn, "parental_yt"));
        // Simula endereço alcançável do pai no filho
        merge::update_paired_device_addr(&c_conn, "DEV-PAI", &parent_addr).unwrap();
    }
    {
        let p_conn = parent_db.lock();
        let child_apps = merge::get_child_installed_apps_from_db(&p_conn, "DEV-FILHO");
        assert_eq!(child_apps.len(), 1);
        assert_eq!(child_apps[0].exec, "com.zhiliaoapp.musically");
    }

    // S2-7: Filho sai do modo parental -> avisa o pai e limpa pareamento no filho
    let notified = rt.block_on(net::notify_child_left_parental_over_tcp(
        &child_ctx,
        &BTreeMap::new(),
        now + 10,
    ));
    assert_eq!(notified, 1);
    {
        let p_conn = parent_db.lock();
        let child_dev = get_paired_device(&p_conn, "DEV-FILHO").unwrap().unwrap();
        assert!(child_dev.revoked);
        assert_eq!(child_dev.last_sync_status, "left_parental");
    }

    // Simula reset do filho: limpa paired_devices/diários e vira regra comum (guardian_managed=0)
    {
        let c_conn = child_db.lock();
        c_conn.execute("UPDATE rules SET guardian_managed = 0, origin_device_id = NULL, updated_at_utc = ?1", [now + 20]).unwrap();
        c_conn.execute("DELETE FROM paired_devices", []).unwrap();
        c_conn.execute("DELETE FROM sync_journal_remote", []).unwrap();
        c_conn.execute("DELETE FROM sync_journal_local", []).unwrap();
    }

    // S2-10: Re-parear -> pai reenvia todas as regras parentais -> filho volta a marcar guardian_managed=1
    let s2 = {
        let conn = child_db.lock();
        pairing::start_pairing_session(&conn, &child_keys, std::slice::from_ref(&child_addr), now + 30).unwrap()
    };
    rt.block_on(net::pair_with_child_over_tcp(&parent_ctx, &s2.qr_payload, None, "SenhaPai1", now + 31)).unwrap();

    {
        let c_conn = child_db.lock();
        assert!(is_rule_guardian_managed(&c_conn, "parental_yt"), "regra parental deve voltar a ficar guardian_managed=1 após re-parear");
    }

    stop.store(true, Ordering::SeqCst);
    rt.shutdown_timeout(std::time::Duration::from_secs(1));
    drop(parent_ctx);
    drop(child_ctx);
    drop(parent_db);
    drop(child_db);
    let _ = std::fs::remove_file(parent_path);
    let _ = std::fs::remove_file(child_path);
    let _ = std::fs::remove_file(parent_gk_path);
    let _ = std::fs::remove_file(child_gk_path);
}

#[test]
fn display_name_ignores_localhost_and_sync_addrs_exclude_chronos_vpn() {
    use std::net::Ipv4Addr;

    pairing::set_local_display_name_override("localhost");
    assert_ne!(pairing::local_display_name().to_ascii_lowercase(), "localhost");

    pairing::set_local_display_name_override("Pixel 8");
    assert_eq!(pairing::local_display_name(), "Pixel 8");
    pairing::set_local_display_name_override("");

    assert!(net::is_excluded_sync_ipv4(Ipv4Addr::new(10, 215, 173, 1)));
    assert!(net::is_excluded_sync_ipv4(Ipv4Addr::new(10, 215, 173, 2)));
    assert!(net::is_excluded_sync_ipv4(Ipv4Addr::new(127, 0, 0, 1)));
    assert!(!net::is_excluded_sync_ipv4(Ipv4Addr::new(192, 168, 1, 50)));
}

fn set_cfg(conn: &Connection, key: &str, value: &str) {
    conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, 0)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        rusqlite::params![key, value],
    )
    .unwrap();
}

/// S3-1: o responsável conecta, troca e desconecta a nuvem depois do pareamento; o filho segue
/// pela corrente assinada. Irmão (CHILD) não consegue impor conta; revisão antiga é ignorada.
#[test]
fn s3_1_guardian_cloud_account_updates_reach_already_paired_child() {
    use crate::sync::cloud::account::{account_path, load_account, CloudAccount};
    use crate::sync::cloud::{apply_guardian_account_update, publish_account_update};

    let parent_keys = DeviceKeys::generate().unwrap();
    let child_keys = DeviceKeys::generate().unwrap();
    let sibling_keys = DeviceKeys::generate().unwrap();

    let (parent, parent_path) = open_migrated_db();
    set_cfg(&parent, "device_id", "DEV-PARENT");
    set_cfg(&parent, "app_mode", "PARENTAL");
    set_cfg(&parent, "device_role", "PARENT");

    let (child, child_path) = open_migrated_db();
    set_cfg(&child, "device_id", "DEV-CHILD");
    set_cfg(&child, "app_mode", "PARENTAL");
    set_cfg(&child, "device_role", "CHILD");
    set_cfg(&child, crate::sync::cloud::ACCOUNT_PARENT_REV_KEY, "1000"); // pareado em t=1000 (relógio do pai)
    register_paired_device(&child, "DEV-PARENT", "Pai", "PARENT", &parent_keys.public_keys(), 1000)
        .unwrap();
    register_paired_device(&child, "DEV-SIB", "Irmão", "CHILD", &sibling_keys.public_keys(), 1000)
        .unwrap();
    let _child_gk_dir = TempDirGuard::new("s3_1_gk");
    let child_gk = _child_gk_dir.path("group_key.json");
    let child_acc = account_path(&child_gk);
    let _srv_dir = TempDirGuard::new("s3_1_srv");
    let srv = crate::sync::cloud::guard_ipc::start_test_guard_server(
        _srv_dir.0.clone(),
        "child",
        child_path.clone(),
    );
    let _guard_scope = crate::sync::cloud::guard_ipc::TestGuardScope::install(srv.client());

    // Sem filho pareado o pai não grava nada no diário.
    assert!(!publish_account_update(&parent, &parent_keys, None, 1500).unwrap());
    register_paired_device(&parent, "DEV-CHILD", "Filho", "CHILD", &child_keys.public_keys(), 1000)
        .unwrap();
    // O filho nunca publica conta.
    assert!(!publish_account_update(&child, &child_keys, None, 1500).unwrap());

    let deliver = |from_seq: u64| {
        let batch = export_local_batch(&parent, "DEV-PARENT", from_seq, 1).unwrap().unwrap();
        apply_remote_batch(&child, &batch, 9_999).unwrap();
        apply_guardian_account_update(&child, &child_gk, 9_999).unwrap()
    };

    // (e) revisão anterior ao pareamento: ignorada.
    let stale = CloudAccount::webdav("https://velha.exemplo/dav", "pai", "x");
    assert!(publish_account_update(&parent, &parent_keys, Some(&stale), 900).unwrap());
    assert!(!deliver(1));
    assert!(load_account(&child_acc).unwrap().is_none());
    assert!(
        crate::sync::cloud::account::load_privileged_account(&srv.cloud_account_file())
            .unwrap()
            .is_none()
    );

    // (a) pai conecta depois de parear -> filho recebe só no serviço com privilégio.
    let a = CloudAccount::webdav("https://a.exemplo/dav", "pai", "senha-a");
    assert!(publish_account_update(&parent, &parent_keys, Some(&a), 2000).unwrap());
    assert!(deliver(2));
    assert!(load_account(&child_acc).unwrap().is_none());
    assert_eq!(
        crate::sync::cloud::account::load_privileged_account(&srv.cloud_account_file()).unwrap(),
        Some(a.clone())
    );
    // Reaplicar a mesma revisão não muda nada.
    assert!(!apply_guardian_account_update(&child, &child_gk, 9_999).unwrap());

    // (b) pai troca de conta -> filho troca no serviço.
    let b = CloudAccount::webdav("https://b.exemplo/dav", "pai", "senha-b");
    assert!(publish_account_update(&parent, &parent_keys, Some(&b), 3000).unwrap());
    assert!(deliver(3));
    assert!(load_account(&child_acc).unwrap().is_none());
    assert_eq!(
        crate::sync::cloud::account::load_privileged_account(&srv.cloud_account_file()).unwrap(),
        Some(b.clone())
    );

    // (d) irmão (CHILD) tenta impor uma conta: entrada recusada, conta continua a do pai.
    let (sib_db, sib_path) = open_migrated_db();
    append_local_entry(
        &sib_db,
        &sibling_keys,
        "DEV-SIB",
        5000,
        false,
        JournalPayload::CloudAccountUpdate {
            revision_utc: 5000,
            account: Some(CloudAccount::webdav("https://irmao.exemplo/dav", "irmao", "x")),
        },
    )
    .unwrap();
    let sib_batch = export_local_batch(&sib_db, "DEV-SIB", 1, 1).unwrap().unwrap();
    apply_remote_batch(&child, &sib_batch, 9_999).unwrap();
    assert!(!apply_guardian_account_update(&child, &child_gk, 9_999).unwrap());
    assert!(load_account(&child_acc).unwrap().is_none());
    assert_eq!(
        crate::sync::cloud::account::load_privileged_account(&srv.cloud_account_file()).unwrap(),
        Some(b)
    );
    let rejected: Option<String> = child
        .query_row(
            "SELECT rejected_reason FROM sync_journal_remote WHERE device_id = 'DEV-SIB'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(rejected.is_some());

    // (c) pai desconecta -> filho fica sem conta no serviço.
    assert!(publish_account_update(&parent, &parent_keys, None, 4000).unwrap());
    assert!(deliver(4));
    assert!(load_account(&child_acc).unwrap().is_none());
    assert!(
        crate::sync::cloud::account::load_privileged_account(&srv.cloud_account_file())
            .unwrap()
            .is_none()
    );

    drop(parent);
    drop(child);
    drop(sib_db);
    for p in [parent_path, child_path, sib_path, child_acc] {
        let _ = std::fs::remove_file(p);
    }
}

/// Um responsável que desconecta a PRÓPRIA nuvem não apaga do filho a conta que outro responsável definiu (sem conta, o
/// filho não recebe a prova de saída do último responsável). O Guard recusa pelo mesmo motivo.
#[test]
fn guardian_disconnect_only_removes_the_account_that_guardian_sent() {
    use crate::sync::cloud::account::CloudAccount;
    use crate::sync::cloud::guard_ipc::{start_test_guard_server, TestGuardScope};
    use crate::sync::cloud::{apply_guardian_account_update, publish_account_update, ACCOUNT_PARENT_REV_KEY};

    let child_keys = DeviceKeys::generate().unwrap();
    let guardian = |id: &str| {
        let keys = DeviceKeys::generate().unwrap();
        let (db, path) = open_migrated_db();
        set_cfg(&db, "device_id", id);
        set_cfg(&db, "app_mode", "PARENTAL");
        set_cfg(&db, "device_role", "PARENT");
        register_paired_device(&db, "DEV-CHILD", "Filho", "CHILD", &child_keys.public_keys(), 1000).unwrap();
        (keys, db, path)
    };
    let (dad_keys, dad, dad_path) = guardian("DEV-DAD");
    let (mom_keys, mom, mom_path) = guardian("DEV-MOM");
    let (child, child_path) = open_migrated_db();
    set_cfg(&child, "device_id", "DEV-CHILD");
    set_cfg(&child, "app_mode", "PARENTAL");
    set_cfg(&child, "device_role", "CHILD");
    set_cfg(&child, ACCOUNT_PARENT_REV_KEY, "1000");
    register_paired_device(&child, "DEV-DAD", "Pai", "PARENT", &dad_keys.public_keys(), 1000).unwrap();
    register_paired_device(&child, "DEV-MOM", "Mãe", "PARENT", &mom_keys.public_keys(), 1000).unwrap();
    let dir = TempDirGuard::new("disc_owner");
    let gk = dir.path("group_key.json");
    let srv = start_test_guard_server(dir.0.clone(), "child", child_path.clone());
    let _scope = TestGuardScope::install(srv.client());
    let stored = || crate::sync::cloud::account::load_privileged_account(&srv.cloud_account_file()).unwrap();
    let deliver = |from: &rusqlite::Connection, id: &str, seq: u64| {
        let batch = export_local_batch(from, id, seq, 1).unwrap().unwrap();
        apply_remote_batch(&child, &batch, 9_999).unwrap();
        apply_guardian_account_update(&child, &gk, 9_999).unwrap()
    };

    let a = CloudAccount::webdav("https://a.exemplo/dav", "pai", "senha-a");
    publish_account_update(&dad, &dad_keys, Some(&a), 2000).unwrap();
    assert!(deliver(&dad, "DEV-DAD", 1));
    publish_account_update(&mom, &mom_keys, None, 3000).unwrap();
    assert!(!deliver(&mom, "DEV-MOM", 1), "a mãe apagou a conta do pai");
    assert_eq!(stored(), Some(a.clone()));
    assert!(srv.client().disconnect(None, true).is_err(), "o Guard aceitou apagar a conta do pai");

    // O pai sai (o diário dele some do filho): a conta continua até a mãe trocar ou sair.
    child.execute("DELETE FROM sync_journal_remote WHERE device_id = 'DEV-DAD'", []).unwrap();
    child.execute("DELETE FROM paired_devices WHERE device_id = 'DEV-DAD'", []).unwrap();
    assert!(!apply_guardian_account_update(&child, &gk, 9_999).unwrap());
    assert_eq!(stored(), Some(a));

    // A conta que a própria mãe enviou, ela pode retirar.
    let b = CloudAccount::webdav("https://b.exemplo/dav", "mae", "senha-b");
    publish_account_update(&mom, &mom_keys, Some(&b), 4000).unwrap();
    assert!(deliver(&mom, "DEV-MOM", 2));
    assert_eq!(stored(), Some(b));
    publish_account_update(&mom, &mom_keys, None, 5000).unwrap();
    assert!(deliver(&mom, "DEV-MOM", 3));
    assert_eq!(stored(), None);

    drop((dad, mom, child));
    for p in [dad_path, mom_path, child_path] {
        let _ = std::fs::remove_file(p);
    }
}

/// S4: filho repassa o log de tamper sem duplicar e detecta "serviço parado" só acordado no mesmo boot.
#[test]
fn s4_child_forwards_tamper_log_once_and_detects_service_gap_only_while_awake() {
    use crate::sync::guardian::{forward_local_tamper_events, record_heartbeat, Clocks};
    use crate::vault::TamperEvent;

    let keys = DeviceKeys::generate().unwrap();
    let (child, path) = open_migrated_db();
    set_cfg(&child, "device_id", "DEV-CHILD");
    let ev = |at: i64, kind: &str| TamperEvent { at, kind: kind.into(), detail: format!("d{at}") };
    let journal_count = |c: &Connection| -> i64 {
        c.query_row("SELECT COUNT(*) FROM sync_journal_local WHERE payload_type = 'tamper_event'", [], |r| r.get(0))
            .unwrap()
    };

    // Fora do modo parental: nada.
    assert_eq!(forward_local_tamper_events(&child, &keys, &[ev(10, "x")], 100).unwrap(), 0);
    set_cfg(&child, "app_mode", "PARENTAL");
    set_cfg(&child, "device_role", "CHILD");

    // 1ª vez: histórico antigo vira linha de base, sem alertas.
    let old = vec![ev(50, "unlock_failed")];
    assert_eq!(forward_local_tamper_events(&child, &keys, &old, 100).unwrap(), 0);
    // Novos: repassados em ordem; cloud_* e pairing_lockout já vão direto pelo diário.
    let mut all = old.clone();
    all.extend([ev(150, "unlock_failed"), ev(140, "window_switch_burst"), ev(160, "cloud_batch_missing"), ev(170, "pairing_lockout")]);
    assert_eq!(forward_local_tamper_events(&child, &keys, &all, 200).unwrap(), 2);
    assert_eq!(forward_local_tamper_events(&child, &keys, &all, 210).unwrap(), 0);
    assert_eq!(journal_count(&child), 2);

    // Batimentos.
    let hb = |wall: i64, awake: i64, boot: i64| {
        record_heartbeat(&child, &keys, Clocks { awake_secs: awake, boot_secs: boot }, wall).unwrap()
    };
    assert_eq!(hb(1_000, 500, 600), None); // primeiro
    assert_eq!(hb(1_600, 1_100, 1_200), None); // 10 min acordado
    assert_eq!(hb(10_000, 1_200, 9_600), None); // 2 h suspenso, só 100 s acordado
    assert_eq!(hb(13_000, 40, 50), None); // reiniciou (boot menor)
    assert_eq!(hb(15_000, 2_000, 2_010), Some(32)); // 32 min acordado sem rodada
    assert_eq!(journal_count(&child), 3);

    drop(child);
    let _ = std::fs::remove_file(path);
}

/// S4: no pai, alertas do filho (lido/não lido, sem sinal), notificação uma vez só e relatório semanal.
#[test]
fn s4_parent_alerts_notifications_and_weekly_report() {
    use crate::sync::guardian::{
        list_alerts, local_day_start, mark_alerts_seen, take_notifications, weekly_report, KIND_NO_SIGNAL,
    };

    let parent_keys = DeviceKeys::generate().unwrap();
    let child_keys = DeviceKeys::generate().unwrap();
    let (parent, parent_path) = open_migrated_db();
    set_cfg(&parent, "device_id", "DEV-PARENT");
    set_cfg(&parent, "app_mode", "PARENTAL");
    set_cfg(&parent, "device_role", "PARENT");
    register_paired_device(&parent, "DEV-CHILD", "Tablet", "CHILD", &child_keys.public_keys(), 1).unwrap();
    let (child, child_path) = open_migrated_db();

    // "Agora" = uma segunda-feira ao meio-dia (hora local), para o relatório semanal.
    let mut now: i64 = 1_800_000_000;
    loop {
        if crate::locked_tz::local_time_info_for_conn(&parent, now).dow == 1 {
            break;
        }
        now += 86_400;
    }
    now = local_day_start(&parent, now, 0) + 12 * 3600;
    let yesterday = local_day_start(&parent, now, 1);
    let two_days = local_day_start(&parent, now, 2);

    parent
        .execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc)
             VALUES ('games', 'Jogos', 3600, 'PARENTAL', 1)",
            [],
        )
        .unwrap();

    // Primeira chamada: só marca a linha de base (sem notificar histórico).
    let _ = take_notifications(&parent, now - 86_400).unwrap();

    let entries = [
        JournalPayload::UsageInterval {
            interval_id: "i1".into(),
            entity_id: "games".into(),
            started_at_utc: yesterday + 3600,
            ended_at_utc: yesterday + 3600 + 7200,
        },
        JournalPayload::UsageInterval {
            interval_id: "i2".into(),
            entity_id: "games".into(),
            started_at_utc: two_days + 3600,
            ended_at_utc: two_days + 3600 + 1800,
        },
        JournalPayload::TamperEvent {
            at_utc: yesterday + 100,
            tamper_kind: "service_stopped".into(),
            detail: "O Chronos ficou parado por 45 min".into(),
        },
    ];
    for (i, p) in entries.into_iter().enumerate() {
        append_local_entry(&child, &child_keys, "DEV-CHILD", yesterday + 200 + i as i64, false, p).unwrap();
    }
    let batch = export_local_batch(&child, "DEV-CHILD", 1, 1).unwrap().unwrap();
    apply_remote_batch(&parent, &batch, now).unwrap();
    crate::sync::merge::update_paired_device_sync_status(&parent, "DEV-CHILD", "ok", None, Some(now)).unwrap();

    let alerts = list_alerts(&parent, now, 50).unwrap();
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].kind, "service_stopped");
    assert!(alerts[0].unread);
    assert_eq!(alerts[0].device_name, "Tablet");

    let notes = take_notifications(&parent, now).unwrap();
    assert!(notes.iter().any(|n| n.title.contains("Chronos parado")), "{notes:?}");
    assert!(notes.iter().any(|n| n.title.contains("Relatório semanal")), "{notes:?}");
    assert!(take_notifications(&parent, now + 30).unwrap().is_empty(), "cada aviso só uma vez");

    mark_alerts_seen(&parent, now + 1).unwrap();
    assert!(!list_alerts(&parent, now + 2, 50).unwrap()[0].unread);

    let r = weekly_report(&parent, "DEV-CHILD", now).unwrap();
    assert_eq!(r.total_seconds, 7200 + 1800);
    assert_eq!(r.rules.len(), 1);
    assert_eq!(r.rules[0].seconds, 9000);
    assert_eq!(r.alerts, 1);
    assert_eq!(r.days_within_quota, 6); // ontem passou da cota (2 h > 1 h)
    assert_eq!(r.streak_days, 0);

    // Sem sinal há mais de 24 h → alerta calculado na hora.
    let later = now + 3 * 86_400;
    let alerts = list_alerts(&parent, later, 50).unwrap();
    assert!(alerts.iter().any(|a| a.kind == KIND_NO_SIGNAL && a.unread), "{alerts:?}");

    // Fora do papel de responsável: nenhuma notificação.
    assert!(take_notifications(&child, now).unwrap().is_empty());

    drop(parent);
    drop(child);
    let _ = std::fs::remove_file(parent_path);
    let _ = std::fs::remove_file(child_path);
}

#[test]
fn s4_limits_unscaled_in_release() {
    use crate::sync::guardian::{no_signal_secs, service_gap_secs, NO_SIGNAL_SECS, SERVICE_GAP_SECS};
    let prev = crate::profile::is_dev();
    crate::profile::set_dev(false);
    assert_eq!(service_gap_secs(), SERVICE_GAP_SECS);
    assert_eq!(no_signal_secs(), NO_SIGNAL_SECS);
    crate::profile::set_dev(prev);
}

#[test]
fn ec_m2_causal_parent_loosening_allowed_while_concurrent_picks_stricter() {
    let p1 = DeviceKeys::generate().unwrap();
    let p2 = DeviceKeys::generate().unwrap();
    let (conn_p1, path_p1) = open_sync_device_db("ecm2_p1", "DEV-P1", "PARENTAL", "PARENT");
    let (conn_p2, path_p2) = open_sync_device_db("ecm2_p2", "DEV-P2", "PARENTAL", "PARENT");
    register_paired_device(&conn_p1.lock(), "DEV-P2", "P2", "PARENT", &p2.public_keys(), 100).unwrap();
    register_paired_device(&conn_p2.lock(), "DEV-P1", "P1", "PARENT", &p1.public_keys(), 100).unwrap();

    // P2 sets 10 min (600) at t=200
    let mut r_p2 = sample_rule("jogos", 600, 200);
    r_p2.mode = "PARENTAL".to_string();
    let b_p2 = {
        let c = conn_p2.lock();
        merge::append_local_entry(
            &c,
            &p2,
            "DEV-P2",
            200,
            false,
            JournalPayload::RuleUpsert { rule: r_p2 },
        )
        .unwrap();
        export_local_batch(&c, "DEV-P2", 1, 1).unwrap().unwrap()
    };

    // P1 receives P2's edit FIRST, then loosens to 30 min (1800) at t=210
    let b_p1 = {
        let c = conn_p1.lock();
        apply_remote_batch(&c, &b_p2, 205).unwrap();
        let mut r_p1 = sample_rule("jogos", 1800, 210);
        r_p1.mode = "PARENTAL".to_string();
        merge::append_local_entry(
            &c,
            &p1,
            "DEV-P1",
            210,
            false,
            JournalPayload::RuleUpsert { rule: r_p1 },
        )
        .unwrap();
        export_local_batch(&c, "DEV-P1", 1, 1).unwrap().unwrap()
    };

    // Child receives in both orders -> causal loosening to 1800 wins in both!
    for order in [[&b_p2, &b_p1], [&b_p1, &b_p2]] {
        let (child, c_path) = open_sync_device_db("ecm2_c", "DEV-C", "PARENTAL", "CHILD");
        {
            let c = child.lock();
            register_paired_device(&c, "DEV-P1", "P1", "PARENT", &p1.public_keys(), 100).unwrap();
            register_paired_device(&c, "DEV-P2", "P2", "PARENT", &p2.public_keys(), 100).unwrap();
            for b in order {
                apply_remote_batch(&c, b, 300).unwrap();
            }
            let q: i64 = c
                .query_row("SELECT daily_quota_seconds FROM rules WHERE entity_id = 'jogos'", [], |r| r.get(0))
                .unwrap();
            assert_eq!(q, 1800, "edição que viu a anterior deve poder afrouxar em qualquer ordem");
        }
        drop(child);
        let _ = std::fs::remove_file(c_path);
    }

    drop(conn_p1);
    drop(conn_p2);
    let _ = std::fs::remove_file(path_p1);
    let _ = std::fs::remove_file(path_p2);
}

/// PARENTAL-GROUP-JOIN (Claude 14/12): o filho pareado anuncia os irmãos do grupo "Meus aparelhos" ao pai, com as chaves;
/// a resposta sem o campo (aparelho 1.3.0) continua sendo lida; o revogado não é anunciado.
#[test]
fn pgj_pairing_announces_group_siblings_and_stays_compatible_with_1_3_0() {
    let (child_db, child_path) = open_sync_device_db("pgj_child", "DEV-C1", "SELF_CONTROL", "NONE");
    let child_keys = DeviceKeys::generate().unwrap();
    let parent_keys = DeviceKeys::generate().unwrap();
    let sib = DeviceKeys::generate().unwrap();
    let gone = DeviceKeys::generate().unwrap();
    let _gk = TempDirGuard::new("pgj_gk");
    let gk_path = _gk.path("group_key.json");
    let now = 2_000_300_000i64;
    {
        let conn = child_db.lock();
        merge::register_paired_device(&conn, "DEV-C2", "Celular", "PEER", &sib.public_keys(), now).unwrap();
        merge::register_paired_device(&conn, "DEV-OLD", "Velho", "PEER", &gone.public_keys(), now).unwrap();
        merge::revoke_paired_device(&conn, "DEV-OLD").unwrap();
    }
    let gk_state = keys::GroupKeyState::generate_initial().unwrap();
    let hh = b"noise-handshake-hash-test-32byte";
    let hash = auth::hash_guardian_password("senha1234").unwrap();
    let s = pairing::start_pairing_session(&child_db.lock(), &child_keys, &["127.0.0.1:5548".to_string()], now).unwrap();
    let req = pairing::build_pair_init_request(&parent_keys, "DEV-PAI", "Pai", 5548, hh, &s.pin_code, &gk_state, &hash)
        .unwrap();
    let resp = pairing::handle_pair_init_request(
        &child_db.lock(),
        &child_keys,
        hh,
        Some(parent_keys.x25519_public_bytes()),
        Some("127.0.0.1"),
        &req,
        &gk_path,
        now + 1,
    )
    .unwrap();
    let pairing::PairResponse::Accepted { ref group_siblings, .. } = resp else { panic!("{resp:?}") };
    assert_eq!(group_siblings.len(), 1);
    assert_eq!(group_siblings[0].device_id, "DEV-C2");
    assert_eq!(group_siblings[0].public_keys().unwrap(), sib.public_keys());

    // JSON de um filho 1.3.0 (sem group_siblings) continua lendo e verificando
    let mut v = serde_json::to_value(&resp).unwrap();
    v.as_object_mut().unwrap().remove("group_siblings");
    let old: pairing::PairResponse = serde_json::from_value(v).unwrap();
    let pairing::PairResponse::Accepted { group_siblings: ref gs_old, .. } = old else { panic!() };
    assert!(gs_old.is_empty());
    // e o pai 1.3.0 ignora o campo novo (serde sem deny_unknown_fields): o JSON novo tem o campo
    assert!(serde_json::to_string(&resp).unwrap().contains("group_siblings"));
    drop(child_db);
    let _ = std::fs::remove_file(child_path);
}
