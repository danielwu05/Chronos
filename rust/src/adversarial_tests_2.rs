//! Testes ADVERSARIAIS, parte 2 (Claude, 12/12) — itens 🤖 OBRIG de docs/triagem-release.md.
//! Cada teste simula uma burla/bug. Vermelho = bug real. Conserte o APP, não o teste.
//! Itens: TOKENS-MONTHLY, CA-14 (força bruta da senha do responsável), V-3 (backup não clona identidade/modo).

use std::time::{SystemTime, UNIX_EPOCH};

fn init_temp_db(tag: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let db_file = std::env::temp_dir().join(format!("chronos_adv2_{tag}_{nanos}.db"));
    let _ = std::fs::remove_file(&db_file);
    crate::db::init_db(db_file.to_str().unwrap()).unwrap();
    db_file
}

/// Põe o relógio CONFIÁVEL do processo em `target` (unix s) e volta ao normal no fim do teste.
struct ClockAt;
impl ClockAt {
    fn set(target: i64) -> Self {
        crate::trusted_time::set_runtime_offset(target - crate::trusted_time::system_now_secs());
        ClockAt
    }
}
impl Drop for ClockAt {
    fn drop(&mut self) {
        crate::trusted_time::clear_runtime_offset();
    }
}

// 2026-12-15 12:00 e 2027-01-05 12:00 (UTC-3, meio do dia: sem ambiguidade de fuso)
const DEC_15: i64 = 1_797_346_800;
const JAN_05: i64 = 1_799_161_200;

fn set_tokens(n: i64, last_reset_month: i64, lock_until: i64) {
    let conn = crate::db::get_conn().lock();
    conn.execute(
        "UPDATE emergency_tokens SET remaining_tokens = ?1, last_reset_month = ?2, leisure_locked_until_utc = ?3 WHERE id = 1",
        rusqlite::params![n, last_reset_month, lock_until],
    )
    .unwrap();
    drop(conn);
    crate::db::set_config("emergency_leisure_lock_start_utc", "0").unwrap();
}

fn tokens_left() -> i64 {
    let conn = crate::db::get_conn().lock();
    conn.query_row("SELECT remaining_tokens FROM emergency_tokens WHERE id = 1", [], |r| r.get(0)).unwrap()
}

fn quota_rule(id: &str) {
    crate::engine::save_rule(id, id, 600, "SELF_CONTROL", "SITE", &format!("{id}.example"), None, None).unwrap();
}

// ───────────────────────────── TOKENS-MONTHLY ─────────────────────────────

/// O app promete "2 tokens por mês". Gastou tudo em dezembro → em janeiro tem de ter de novo.
/// Hoje NADA grava/consulta `last_reset_month` (bug confirmado A e L).
#[test]
fn adv2_tokens_renew_on_new_month_dec_to_jan() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db = init_temp_db("tok_month");
    quota_rule("tm_a");
    set_tokens(0, 202612, 0);
    let _clock = ClockAt::set(JAN_05);
    let r = crate::engine::use_emergency_token("tm_a");
    assert!(r.success, "virada dez→jan deveria renovar os tokens: {}", r.message);
    assert_eq!(tokens_left(), 1, "renovou para 2 e gastou 1");
    let _ = std::fs::remove_file(db);
}

/// Mesmo mês: sem renovação (senão é token infinito).
#[test]
fn adv2_tokens_do_not_renew_within_same_month() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db = init_temp_db("tok_same");
    quota_rule("tm_b");
    set_tokens(0, 202612, 0);
    let _clock = ClockAt::set(DEC_15);
    assert!(!crate::engine::use_emergency_token("tm_b").success, "mesmo mês não pode renovar");
    assert_eq!(tokens_left(), 0);
    let _ = std::fs::remove_file(db);
}

/// BURLA "vai e volta no relógio": renovou em janeiro; voltar a dezembro e avançar a janeiro de novo NÃO renova outra vez.
#[test]
fn adv2_tokens_clock_back_and_forth_renews_only_once() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db = init_temp_db("tok_back");
    quota_rule("tm_c");
    set_tokens(0, 202612, 0);
    {
        let _c = ClockAt::set(JAN_05);
        let _ = crate::engine::use_emergency_token("tm_c"); // renova (2) e gasta 1 → 1
    }
    {
        let conn = crate::db::get_conn().lock();
        conn.execute("UPDATE emergency_tokens SET remaining_tokens = 0, leisure_locked_until_utc = 0 WHERE id = 1", []).unwrap();
    }
    crate::db::set_config("emergency_leisure_lock_start_utc", "0").unwrap();
    {
        let _c = ClockAt::set(DEC_15);
        let _ = crate::engine::use_emergency_token("tm_c");
    }
    let _c = ClockAt::set(JAN_05 + 3600);
    assert!(!crate::engine::use_emergency_token("tm_c").success, "janeiro já renovou uma vez; ir e voltar no relógio não dá 2ª renovação");
    assert_eq!(tokens_left(), 0);
    let _ = std::fs::remove_file(db);
}

/// A renovação do mês NÃO pode apagar a trava de lazer de 24 h (senão virar o mês = escapar da penalidade).
#[test]
fn adv2_tokens_renewal_keeps_leisure_lock() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db = init_temp_db("tok_lock");
    quota_rule("tm_d");
    set_tokens(0, 202612, JAN_05 + 20 * 3600); // trava vai até 20 h depois
    crate::db::set_config("emergency_leisure_lock_start_utc", &(JAN_05 - 3600).to_string()).unwrap();
    let _c = ClockAt::set(JAN_05);
    assert!(!crate::engine::use_emergency_token("tm_d").success, "trava de lazer ativa: token recusado mesmo no mês novo");
    let lock: i64 = {
        let conn = crate::db::get_conn().lock();
        conn.query_row("SELECT leisure_locked_until_utc FROM emergency_tokens WHERE id = 1", [], |r| r.get(0)).unwrap()
    };
    assert_eq!(lock, JAN_05 + 20 * 3600, "a renovação não pode mexer na trava de lazer");
    let _ = std::fs::remove_file(db);
}

// ─────────────── CA-14 / GPW-LIMIT: força bruta da senha do responsável ───────────────

/// BURLA "força bruta": o filho testa senhas sem limite. Depois de 10 erros seguidos, mesmo a senha CERTA tem de ser
/// recusada por um tempo (trava/atraso); depois da espera volta a funcionar (sem trancar o pai para sempre).
#[test]
fn adv2_guardian_password_brute_force_is_rate_limited() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db = init_temp_db("gpw");
    {
        let conn = crate::db::get_conn().lock();
        let hash = crate::sync::auth::hash_guardian_password("senha-certa-123").unwrap();
        crate::sync::auth::store_guardian_password_hash(&conn, &hash, 1).unwrap();
    }
    let t0 = crate::trusted_time::system_now_secs();
    let _c = ClockAt::set(t0);
    assert!(crate::api::sync::verify_guardian_password("senha-certa-123".into()).success, "pré-condição: senha certa funciona");

    for i in 0..10 {
        let r = crate::api::sync::verify_guardian_password(format!("chute-{i}"));
        assert!(!r.success);
    }
    let r = crate::api::sync::verify_guardian_password("senha-certa-123".into());
    assert!(!r.success, "após 10 erros seguidos a senha certa deve esperar (força bruta sem limite = burla)");
    drop(_c);

    let _c2 = ClockAt::set(t0 + 2 * 3600);
    assert!(
        crate::api::sync::verify_guardian_password("senha-certa-123".into()).success,
        "depois da espera a senha certa volta a funcionar"
    );
    let _ = std::fs::remove_file(db);
}

// ─────────────── V-3: backup forjado não clona identidade nem vira o modo ───────────────

/// BURLA "backup forjado": um arquivo de backup editado à mão com chaves de identidade/pareamento/modo/Anti-Burla
/// não pode mudar nada disso. Só as chaves da lista permitida entram.
#[test]
fn adv2_backup_import_ignores_identity_mode_and_anticheat_keys() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db = init_temp_db("bkp_forge");
    crate::db::set_config("app_mode", "PARENTAL").unwrap();
    crate::db::set_config("device_role", "CHILD").unwrap();
    crate::db::set_config("is_paired", "true").unwrap();
    let before_id = crate::db::get_config("device_id");

    let dir = std::env::temp_dir().join(format!("chronos_adv2_bkp_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("chronos-backup-20261212-2200.json");
    std::fs::write(
        &file,
        serde_json::json!({
            "format": "chronos-backup", "version": 1, "exported_at_utc": 1_765_000_000,
            "rules": [], "whitelist_groups": [],
            "config": {
                "theme_mode": "light",
                "app_mode": "SELF_CONTROL",
                "device_role": "PARENT",
                "is_paired": "false",
                "device_id": "DEV-CLONADO",
                "guardian_password_hash": "pbkdf2-sha256:1:AAAA:BBBB",
                "anti_cheat_mode": "OFF",
                "penalty_until": "0"
            }
        })
        .to_string(),
    )
    .unwrap();

    let res = crate::api::backup::import_settings_from_file(file.to_string_lossy().into_owned());
    assert!(res.success, "backup válido (só com chaves extras) deve importar o que é permitido: {}", res.message);
    assert_eq!(crate::db::get_config("app_mode").as_deref(), Some("PARENTAL"), "backup não pode tirar do controle parental");
    assert_eq!(crate::db::get_config("device_role").as_deref(), Some("CHILD"), "backup não pode virar o filho em pai");
    assert_eq!(crate::db::get_config("is_paired").as_deref(), Some("true"), "backup não pode desparear");
    assert_eq!(crate::db::get_config("device_id"), before_id, "backup não pode clonar a identidade de outro aparelho");
    assert_ne!(
        crate::db::get_config("guardian_password_hash").as_deref(),
        Some("pbkdf2-sha256:1:AAAA:BBBB"),
        "backup não pode trocar a senha do responsável"
    );
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_file(db);
}
