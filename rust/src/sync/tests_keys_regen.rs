//! M35-KEYS-REGEN (Claude 18/12): o aparelho gerou chaves novas mas manteve o diário antigo (mesmo device_id).
//! Quem pareia depois recebe a chave nova e recusa o diário inteiro ("assinatura inválida seq=1").
//! Decisão do usuário (18/12): o aparelho vira aparelho NOVO — device_id novo e diário próprio do zero; regras,
//! modo (parental continua parental), senha do responsável, pareados e diário dos outros ficam.
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::Connection;

use super::merge::{
    append_local_entry, capture_local_outbox, ensure_local_identity_matches_keys, export_local_batch,
    local_device_id_from_conn,
};
use super::journal::JournalPayload;
use super::*;

static SEQ_KR: AtomicU64 = AtomicU64::new(1);
const T0: i64 = 1_797_000_000;

fn open_db(mode: &str, role: &str) -> (Connection, PathBuf) {
    let n = SEQ_KR.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("chronos_kr_{}_{n}.sqlite", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let conn = Connection::open(&path).unwrap();
    crate::db::init_schema_on_conn(&conn).unwrap();
    for (k, v) in [
        ("device_id", "DEV-OLD1"),
        ("app_mode", mode),
        ("device_role", role),
        ("guardian_password_hash", "pbkdf2$hash"),
        ("is_onboarded", "true"),
    ] {
        set_cfg(&conn, k, v);
    }
    conn.execute(
        "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern)
         VALUES ('yt', 'YouTube', 1800, ?1, 100, 'SITE', 'youtube.com')",
        [mode],
    )
    .unwrap();
    let pai = DeviceKeys::generate().unwrap();
    register_paired_device(&conn, "DEV-PAI", "PC do pai", "PARENT", &pai.public_keys(), 10).unwrap();
    (conn, path)
}

fn set_cfg(conn: &Connection, k: &str, v: &str) {
    conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, 0)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        rusqlite::params![k, v],
    )
    .unwrap();
}

fn cfg(conn: &Connection, k: &str) -> String {
    conn.query_row("SELECT value FROM app_config WHERE key = ?1", [k], |r| r.get(0))
        .unwrap_or_default()
}

fn count(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0)).unwrap()
}

fn heartbeat(conn: &Connection, keys: &DeviceKeys, id: &str, t: i64) {
    append_local_entry(
        conn,
        keys,
        id,
        t,
        false,
        JournalPayload::RuleDelete { entity_id: format!("x{t}"), deleted_at_utc: t },
    )
    .unwrap();
}

fn seed_cloud_state(conn: &Connection) {
    let mut st = cloud::CloudState::default();
    st.verified = true;
    st.key_epoch = 3;
    st.own_uploaded = vec![(1, 2)];
    st.own_digests.insert("1-2".into(), cloud::OwnBatchDigest { len: 10, sha256_hex: "ab".into() });
    st.seen.insert("DEV-PAI".into(), vec![(1, 7)]);
    cloud::save_state(conn, &st, T0).unwrap();
}

#[test]
fn kr_journal_signed_by_current_keys_is_left_alone() {
    let (conn, path) = open_db("SELF_CONTROL", "NONE");
    let keys = DeviceKeys::generate().unwrap();
    capture_local_outbox(&conn, &keys, "DEV-OLD1", T0).unwrap();
    heartbeat(&conn, &keys, "DEV-OLD1", T0 + 1);
    let before = count(&conn, "sync_journal_local");
    assert!(before >= 2);
    assert_eq!(ensure_local_identity_matches_keys(&conn, &keys, T0 + 2).unwrap(), None);
    assert_eq!(local_device_id_from_conn(&conn), "DEV-OLD1");
    assert_eq!(count(&conn, "sync_journal_local"), before);
    let _ = std::fs::remove_file(path);
}

#[test]
fn kr_empty_journal_is_a_fresh_install_not_a_regen() {
    let (conn, path) = open_db("SELF_CONTROL", "NONE");
    let keys = DeviceKeys::generate().unwrap();
    assert_eq!(ensure_local_identity_matches_keys(&conn, &keys, T0).unwrap(), None);
    assert_eq!(local_device_id_from_conn(&conn), "DEV-OLD1");
    let _ = std::fs::remove_file(path);
}

#[test]
fn kr_new_keys_with_old_journal_becomes_a_new_device_and_keeps_local_state() {
    let (conn, path) = open_db("PARENTAL", "CHILD");
    let old_keys = DeviceKeys::generate().unwrap();
    let new_keys = DeviceKeys::generate().unwrap();
    capture_local_outbox(&conn, &old_keys, "DEV-OLD1", T0).unwrap();
    heartbeat(&conn, &old_keys, "DEV-OLD1", T0 + 1);
    conn.execute(
        "INSERT INTO sync_journal_remote (device_id, seq, prev_hash, entry_hash, payload_type, payload_json,
             created_at_utc, anti_cheat_active, sig, received_at_utc, applied)
         VALUES ('DEV-PAI', 1, X'00', X'00', 'rule_delete', '{}', 0, 0, X'00', 0, 1)",
        [],
    )
    .unwrap();
    seed_cloud_state(&conn);

    let new_id = ensure_local_identity_matches_keys(&conn, &new_keys, T0 + 5)
        .unwrap()
        .expect("chaves novas + diário antigo → aparelho novo");

    assert_ne!(new_id, "DEV-OLD1");
    assert_eq!(local_device_id_from_conn(&conn), new_id);
    assert!(registry::previous_device_ids(&conn).contains(&"DEV-OLD1".to_string()));
    // Sucessão DEV-OLD1 → novo assinada pela chave ATUAL: quem já recebeu a chave nova sob o id velho (o pai que pareou
    // depois da troca) segue o aparelho sozinho; quem só conhece a chave velha recusa.
    let succ = registry::local_succession(&conn).expect("sucessão gravada");
    assert_eq!(succ.old_device_id, "DEV-OLD1");
    assert_eq!(succ.new_device_id, new_id);
    assert!(succ.verify_against(&new_keys.public_keys(), &new_id, &new_keys.ed25519_public_bytes()));
    assert!(!succ.verify_against(&old_keys.public_keys(), &new_id, &new_keys.ed25519_public_bytes()));
    // Diário próprio do zero (e a captura recomeça).
    assert_eq!(count(&conn, "sync_journal_local"), 0);
    assert_eq!(count(&conn, "sync_outbox_rules"), 0);
    // Estado local preservado: regra, modo parental (anti-burla: apagar a chave não tira do parental), senha, pareados,
    // diário dos outros.
    assert_eq!(count(&conn, "rules"), 1);
    assert_eq!(cfg(&conn, "app_mode"), "PARENTAL");
    assert_eq!(cfg(&conn, "device_role"), "CHILD");
    assert_eq!(cfg(&conn, "guardian_password_hash"), "pbkdf2$hash");
    assert_eq!(cfg(&conn, "is_onboarded"), "true");
    assert_eq!(count(&conn, "paired_devices"), 1);
    assert_eq!(count(&conn, "sync_journal_remote"), 1);
    // Nuvem: o que ESTE aparelho subiu é esquecido (o novo começa em seq 1); o que viu dos outros fica.
    let st = cloud::load_state(&conn);
    assert!(st.own_uploaded.is_empty());
    assert!(st.own_digests.is_empty());
    assert_eq!(st.seen.get("DEV-PAI"), Some(&vec![(1, 7)]));
    assert!(st.verified);
    assert_eq!(st.key_epoch, 3);
    let _ = std::fs::remove_file(path);
}

#[test]
fn kr_mixed_chain_old_first_entry_new_head_is_detected() {
    // O caso da VM W: seq 1..N com a chave velha, entradas novas (depois da troca) com a chave nova.
    let (conn, path) = open_db("SELF_CONTROL", "NONE");
    let old_keys = DeviceKeys::generate().unwrap();
    let new_keys = DeviceKeys::generate().unwrap();
    heartbeat(&conn, &old_keys, "DEV-OLD1", T0);
    heartbeat(&conn, &new_keys, "DEV-OLD1", T0 + 1);
    assert!(ensure_local_identity_matches_keys(&conn, &new_keys, T0 + 2).unwrap().is_some());
    let _ = std::fs::remove_file(path);
}

#[test]
fn kr_head_signed_by_other_keys_is_detected() {
    // Chave voltou de um backup antigo: a 1ª entrada confere, a cabeça não.
    let (conn, path) = open_db("SELF_CONTROL", "NONE");
    let k1 = DeviceKeys::generate().unwrap();
    let k2 = DeviceKeys::generate().unwrap();
    heartbeat(&conn, &k1, "DEV-OLD1", T0);
    heartbeat(&conn, &k2, "DEV-OLD1", T0 + 1);
    assert!(ensure_local_identity_matches_keys(&conn, &k1, T0 + 2).unwrap().is_some());
    let _ = std::fs::remove_file(path);
}

#[test]
fn kr_corrupt_signature_blob_counts_as_mismatch() {
    let (conn, path) = open_db("SELF_CONTROL", "NONE");
    let keys = DeviceKeys::generate().unwrap();
    heartbeat(&conn, &keys, "DEV-OLD1", T0);
    conn.execute("UPDATE sync_journal_local SET sig = X'0102'", []).unwrap();
    assert!(ensure_local_identity_matches_keys(&conn, &keys, T0 + 1).unwrap().is_some());
    let _ = std::fs::remove_file(path);
}

#[test]
fn kr_after_reanchor_rules_are_reemitted_and_chain_verifies_with_new_keys() {
    let (conn, path) = open_db("SELF_CONTROL", "NONE");
    let old_keys = DeviceKeys::generate().unwrap();
    let new_keys = DeviceKeys::generate().unwrap();
    capture_local_outbox(&conn, &old_keys, "DEV-OLD1", T0).unwrap();
    let new_id = ensure_local_identity_matches_keys(&conn, &new_keys, T0 + 1).unwrap().unwrap();
    // Idempotente: rodar de novo não troca outra vez.
    assert_eq!(ensure_local_identity_matches_keys(&conn, &new_keys, T0 + 2).unwrap(), None);

    let emitted = capture_local_outbox(&conn, &new_keys, &new_id, T0 + 3).unwrap();
    assert!(emitted >= 1, "a regra existente volta para o diário novo");
    let batch = export_local_batch(&conn, &new_id, 1, 1).unwrap().unwrap();
    assert_eq!(batch.entries[0].seq, 1);
    assert!(batch.entries.iter().any(|e| matches!(&e.payload, JournalPayload::RuleUpsert { rule } if rule.entity_id == "yt")));
    for e in &batch.entries {
        assert_eq!(e.device_id, new_id);
        e.verify_signature(&new_keys.verifying_key()).unwrap();
    }
    let _ = std::fs::remove_file(path);
}

#[test]
#[ignore]
fn kr_probe_real_db() {
    let db = std::env::var("KR_DB").unwrap();
    let kp = std::env::var("KR_KEYS").unwrap();
    let conn = Connection::open(db).unwrap();
    let keys = DeviceKeys::load_or_create_at(std::path::Path::new(&kp)).unwrap();
    let id = local_device_id_from_conn(&conn);
    let n = count(&conn, "sync_journal_local");
    let ok = super::merge::local_journal_signed_by_for_probe(&conn, &keys, &id).unwrap();
    eprintln!("PROBE id={id} entries={n} signed_by_keys={ok}");
}

#[test]
fn kr_ephemeral_keys_never_reanchor() {
    // Cofre não abriu nesta execução → chaves temporárias: não pode virar aparelho novo.
    let (conn, path) = open_db("PARENTAL", "CHILD");
    let real = DeviceKeys::generate().unwrap();
    let temp = DeviceKeys::generate().unwrap();
    heartbeat(&conn, &real, "DEV-OLD1", T0);
    let r = super::merge::ensure_local_identity_if_keys_persisted(&conn, &temp, T0 + 1, false).unwrap();
    assert_eq!(r, None);
    assert_eq!(local_device_id_from_conn(&conn), "DEV-OLD1");
    assert_eq!(count(&conn, "sync_journal_local"), 1);
    assert!(super::merge::ensure_local_identity_if_keys_persisted(&conn, &temp, T0 + 2, true).unwrap().is_some());
    let _ = std::fs::remove_file(path);
}

/// O filho segue com o mesmo responsável quando ele troca de id: a senha continua valendo e uma prova de saída assinada
/// antes de o filho (desligado) saber da troca não é "mais antiga que o pareamento".
#[test]
fn kr_child_keeps_password_and_pairing_date_of_guardian_with_new_id() {
    let mom_keys = DeviceKeys::generate().unwrap();
    let (mom, mp) = open_db("PARENTAL", "PARENT");
    heartbeat(&mom, &DeviceKeys::generate().unwrap(), "DEV-OLD1", T0);
    let new_id = ensure_local_identity_matches_keys(&mom, &mom_keys, T0 + 1).unwrap().unwrap();
    let rec = registry::local_record(&mom, &mom_keys, T0 + 2).unwrap();

    let (child, cp) = open_db("PARENTAL", "CHILD");
    set_cfg(&child, "device_id", "DEV-FILHO");
    set_cfg(&child, "anti_cheat_mode", "CHALLENGE");
    super::merge::remove_paired_device(&child, "DEV-PAI").unwrap();
    register_paired_device(&child, "DEV-OLD1", "Mãe", "PARENT", &mom_keys.public_keys(), 10).unwrap();
    let hash = super::auth::hash_guardian_password("senha-da-mae").unwrap();
    super::auth::store_parent_guardian_password_hash(&child, "DEV-OLD1", &hash).unwrap();
    let left_at = T0 + 5;
    registry::apply_records(&child, &[rec], T0 + 1000).unwrap();

    let now_mom = super::merge::get_paired_device(&child, &new_id).unwrap().unwrap();
    assert!(super::auth::verify_stored_guardian_password(&child, "senha-da-mae"), "a senha da mãe se perdeu");
    let proof = crate::guardian_release::ReleaseProof::sign(&mom_keys, &new_id, "DEV-FILHO", left_at);
    let key = std::env::temp_dir().join(format!("kr_child_{}.json", std::process::id()));
    assert!(crate::guardian_release::guardian_left(&child, &now_mom, &key, Some(&proof), T0 + 1001).unwrap());
    assert_eq!(super::merge::local_app_mode(&child), "SELF_CONTROL");
    for p in [mp, cp, key] {
        let _ = std::fs::remove_file(p);
    }
}

#[test]
fn kr_parental_parent_follows_succession_of_known_coguardian() {
    // Caso real 18/12: pai L (PARENTAL/PARENT) tem o W corresponsável como DEV-OLD1 com a chave ATUAL do W.
    // O W vira DEV-novo; no parental o pai não cadastra aparelho novo da nuvem — mas a sucessão assinada pela chave que
    // ele já conhece para DEV-OLD1 vale: cadastra o novo com o mesmo papel e revoga o velho.
    let w_keys = DeviceKeys::generate().unwrap();
    let old_w_keys = DeviceKeys::generate().unwrap();
    let (w, wp) = open_db("PARENTAL", "PARENT");
    heartbeat(&w, &old_w_keys, "DEV-OLD1", T0);
    let new_id = ensure_local_identity_matches_keys(&w, &w_keys, T0 + 1).unwrap().unwrap();
    let rec = registry::local_record(&w, &w_keys, T0 + 2).unwrap();
    assert!(rec.succession.is_some());

    let (pai, pp) = open_db("PARENTAL", "PARENT");
    set_cfg(&pai, "device_id", "DEV-PAI1");
    register_paired_device(&pai, "DEV-OLD1", "PC escritorio", "PARENT", &w_keys.public_keys(), 10).unwrap();
    registry::apply_records(&pai, &[rec.clone()], T0 + 3).unwrap();

    let novo = super::merge::get_paired_device(&pai, &new_id).unwrap().expect("pai cadastrou o id novo");
    assert!(!novo.revoked);
    assert_eq!(novo.role, "PARENT");
    assert_eq!(novo.ed25519_public, w_keys.ed25519_public_bytes());
    assert_eq!(novo.display_name, "PC escritorio");
    assert!(super::merge::get_paired_device(&pai, "DEV-OLD1").unwrap().unwrap().revoked);

    // Pai que só conhece a chave VELHA do W: sucessão não confere → nada muda (não cadastra estranho).
    let (pai2, pp2) = open_db("PARENTAL", "PARENT");
    set_cfg(&pai2, "device_id", "DEV-PAI2");
    register_paired_device(&pai2, "DEV-OLD1", "PC escritorio", "PARENT", &old_w_keys.public_keys(), 10).unwrap();
    registry::apply_records(&pai2, &[rec], T0 + 3).unwrap();
    assert!(super::merge::get_paired_device(&pai2, &new_id).unwrap().is_none());
    assert!(!super::merge::get_paired_device(&pai2, "DEV-OLD1").unwrap().unwrap().revoked);
    for p in [wp, pp, pp2] {
        let _ = std::fs::remove_file(p);
    }
}
