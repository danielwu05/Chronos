//! Testes ADVERSARIAIS (Claude, 12/12): cada teste simula uma burla ou um bug e tenta REPROVAR o app.
//! Um teste que falha aqui = burla/bug real. Não "conserte" o teste para passar: conserte o app
//! (ou, se o comportamento for decisão do usuário, registre e ajuste com o Claude).
//!
//! Áreas: respiro (pré-carregar), tokens de emergência (gasto duplo em corrida), SELF-BLOCK
//! (o Chronos nunca bloqueia a si mesmo nem às próprias páginas de bloqueio).

use std::sync::{Arc, Barrier};
use std::time::{SystemTime, UNIX_EPOCH};

fn init_temp_db(tag: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let db_file = std::env::temp_dir().join(format!("chronos_adv_{tag}_{nanos}.db"));
    let _ = std::fs::remove_file(&db_file);
    crate::db::init_db(db_file.to_str().unwrap()).unwrap();
    db_file
}

fn site_rule(id: &str, pattern: &str, breath: i64) {
    crate::engine::save_rule(id, id, 1800, "SELF_CONTROL", "SITE", pattern, None, None).unwrap();
    if breath > 0 {
        crate::engine::set_rule_breath_seconds(id, breath).unwrap();
    }
}

// ───────────────────────────── Respiro ─────────────────────────────

/// BURLA "respiro pré-carregado": abrir a página do respiro de manhã (registra o início), fechar,
/// e horas depois chamar só `/api/breath/complete` → liberação na hora, sem esperar nada.
/// O início só pode valer dentro da mesma janela que `record_breath_start_at` já usa (respiro + 300 s).
#[test]
fn adv_breath_stale_start_cannot_be_used_hours_later() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db = init_temp_db("breath_stale");
    site_rule("adv_yt", "youtube.com", 30);

    let t0 = 1_750_000_000;
    crate::attempts::record_breath_start_at("adv_yt", t0).unwrap();
    let late = t0 + 3 * 3600;
    assert!(
        crate::screen_guard::complete_breath_at("adv_yt", Some("youtube.com"), late).is_err(),
        "respiro iniciado há 3 h não pode liberar na hora (pré-carregar o respiro é burla)"
    );
    assert!(!crate::attempts::has_active_breath_grace_at("adv_yt", late));
    let _ = std::fs::remove_file(db);
}

/// O respiro de uma regra não pode liberar OUTRA regra (trocar o entityId no complete).
#[test]
fn adv_breath_grace_does_not_leak_to_other_rule() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db = init_temp_db("breath_leak");
    site_rule("adv_a", "a.example", 30);
    site_rule("adv_b", "b.example", 30);

    let t0 = 1_750_000_000;
    crate::attempts::record_breath_start_at("adv_a", t0).unwrap();
    assert!(crate::screen_guard::complete_breath_at("adv_b", None, t0 + 31).is_err(), "início de A não completa B");
    crate::screen_guard::complete_breath_at("adv_a", None, t0 + 31).unwrap();
    assert!(crate::attempts::has_active_breath_grace_at("adv_a", t0 + 31));
    assert!(!crate::attempts::has_active_breath_grace_at("adv_b", t0 + 31), "liberação de A não vale para B");
    let _ = std::fs::remove_file(db);
}

/// Variações de maiúsculas/espaços no entityId não podem criar um segundo início nem pular a espera.
#[test]
fn adv_breath_case_and_spaces_do_not_skip_wait() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db = init_temp_db("breath_case");
    site_rule("adv_case", "case.example", 30); // respiro máx. = 30 s (normalize_breath_seconds)

    let t0 = 1_750_000_000;
    crate::attempts::record_breath_start_at("adv_case", t0).unwrap();
    assert!(crate::screen_guard::complete_breath_at("  ADV_CASE ", None, t0 + 10).is_err());
    assert!(crate::screen_guard::complete_breath_at("Adv_Case", None, t0 + 29).is_err());
    let _ = std::fs::remove_file(db);
}

// ─────────────────────── Tokens de emergência ───────────────────────

fn set_tokens(n: i64) {
    let conn = crate::db::get_conn().lock();
    conn.execute("UPDATE emergency_tokens SET remaining_tokens = ?1, leisure_locked_until_utc = 0 WHERE id = 1", [n])
        .unwrap();
    drop(conn);
    crate::db::set_config("emergency_leisure_lock_start_utc", "0").unwrap();
}

fn tokens_left() -> i64 {
    let conn = crate::db::get_conn().lock();
    conn.query_row("SELECT remaining_tokens FROM emergency_tokens WHERE id = 1", [], |r| r.get(0)).unwrap()
}

/// BURLA "clique duplo / duas abas": com 1 token, duas chamadas AO MESMO TEMPO (duas regras) não podem
/// as duas ganhar +1 h, e o saldo nunca pode ficar negativo. `use_emergency_token` lê o saldo, solta o
/// banco e só depois desconta (checar-e-usar fora da mesma transação).
#[test]
fn adv_emergency_token_concurrent_calls_cannot_double_spend() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db = init_temp_db("token_race");
    site_rule("adv_t1", "t1.example", 0);
    site_rule("adv_t2", "t2.example", 0);

    for round in 0..40 {
        set_tokens(1);
        let barrier = Arc::new(Barrier::new(2));
        let handles: Vec<_> = ["adv_t1", "adv_t2"]
            .into_iter()
            .map(|id| {
                let b = barrier.clone();
                std::thread::spawn(move || {
                    b.wait();
                    crate::engine::use_emergency_token(id).success
                })
            })
            .collect();
        let wins = handles.into_iter().map(|h| h.join().unwrap()).filter(|w| *w).count();
        let left = tokens_left();
        assert!(wins <= 1, "rodada {round}: 1 token rendeu {wins} liberações");
        assert!(left >= 0, "rodada {round}: saldo de tokens ficou negativo ({left})");
    }
    let _ = std::fs::remove_file(db);
}

/// Saldo zerado ou corrompido (negativo) nunca libera.
#[test]
fn adv_emergency_token_zero_or_negative_balance_never_unlocks() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db = init_temp_db("token_zero");
    site_rule("adv_t0", "t0.example", 0);
    for n in [0, -1, -999] {
        set_tokens(n);
        assert!(!crate::engine::use_emergency_token("adv_t0").success, "saldo {n} não pode liberar");
        assert_eq!(tokens_left(), n, "saldo {n} não pode mudar ao recusar");
    }
    let _ = std::fs::remove_file(db);
}

/// Usar o token duas vezes seguidas (mesma regra) com 2 tokens: a 2ª é recusada (hora extra já ativa)
/// e não desconta.
#[test]
fn adv_emergency_token_second_use_while_active_is_refused_and_free() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db = init_temp_db("token_twice");
    site_rule("adv_tw", "tw.example", 0);
    set_tokens(2);
    assert!(crate::engine::use_emergency_token("adv_tw").success);
    assert!(!crate::engine::use_emergency_token("adv_tw").success, "2ª hora extra seguida não pode");
    assert_eq!(tokens_left(), 1, "a recusa não pode descontar token");
    let _ = std::fs::remove_file(db);
}

// ─────────────── SELF-BLOCK (docs/handoff-self-block.md) ───────────────
// Esperado FALHAR até a SELF-BLOCK ser implementada (testes escritos antes do código).

/// Identidades do próprio Chronos em L, W e A (dev e release).
const SELF_IDS: &[&str] = &[
    "chronos_app",
    "CHRONOS_APP.EXE",
    "chronos_app.exe",
    "chronos_proxy",
    "chronos_guard_win.exe",
    "io.github.danielwu05.chronos",
    "io.github.danielwu05.chronos.dev",
    "com.example.chronos_app",
    "com.example.chronos_app.dev",
];

#[test]
fn adv_self_block_rule_creation_targeting_chronos_is_refused() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db = init_temp_db("self_create");
    for (i, id) in SELF_IDS.iter().enumerate() {
        let r = crate::engine::save_rule(&format!("adv_self_{i}"), "x", 60, "SELF_CONTROL", "APP", id, None, None);
        assert!(r.is_err(), "regra APP contra o próprio Chronos (`{id}`) tem de ser recusada");
    }
    for (i, site) in ["127.0.0.1", "localhost", "localhost:5545", "http://127.0.0.1:5545/blocked"].iter().enumerate() {
        let r = crate::engine::save_rule(&format!("adv_selfsite_{i}"), "x", 60, "SELF_CONTROL", "SITE", site, None, None);
        assert!(r.is_err(), "regra SITE contra as páginas do Chronos (`{site}`) tem de ser recusada");
    }
    let _ = std::fs::remove_file(db);
}

/// Dado ANTIGO (gravado antes da proteção, ou vindo de backup/nuvem): a regra existe e está em bloqueio
/// total, mas o motor nunca pode bloquear o próprio Chronos. Controle: `chronostimer` (nome parecido) bloqueia.
#[test]
fn adv_self_block_old_rule_in_db_never_blocks_chronos() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db = init_temp_db("self_old");
    let now = crate::trusted_time::now_secs();

    crate::engine::save_rule("adv_ctrl", "ctrl", 60, "SELF_CONTROL", "APP", "chronostimer", None, None).unwrap();
    crate::engine::toggle_entity_block("adv_ctrl", true).unwrap();
    crate::engine::save_rule("adv_old", "old", 60, "SELF_CONTROL", "APP", "placeholder_app", None, None).unwrap();
    crate::engine::toggle_entity_block("adv_old", true).unwrap();
    {
        let conn = crate::db::get_conn().lock();
        conn.execute("UPDATE rules SET pattern = ?1 WHERE entity_id = 'adv_old'", [SELF_IDS.join(",")]).unwrap();
    }

    assert!(crate::engine::evaluate_foreground("chronostimer", now).is_blocked, "controle: nome parecido bloqueia");
    for id in SELF_IDS {
        let d = crate::engine::evaluate_foreground(id, now);
        assert!(!d.is_blocked, "o Chronos (`{id}`) foi bloqueado por ele mesmo (regra {:?})", d.matched_entity_id);
    }
    let _ = std::fs::remove_file(db);
}

/// Grupo com o Chronos + outro app: o outro bloqueia, o Chronos não.
#[test]
fn adv_self_block_group_with_chronos_blocks_only_the_other_app() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db = init_temp_db("self_group");
    let now = crate::trusted_time::now_secs();
    crate::engine::save_rule("adv_grp", "grp", 60, "SELF_CONTROL", "APP", "firefox", None, None).unwrap();
    crate::engine::toggle_entity_block("adv_grp", true).unwrap();
    {
        let conn = crate::db::get_conn().lock();
        conn.execute("UPDATE rules SET pattern = 'firefox,chronos_app' WHERE entity_id = 'adv_grp'", []).unwrap();
    }
    assert!(crate::engine::evaluate_foreground("firefox", now).is_blocked);
    assert!(!crate::engine::evaluate_foreground("chronos_app", now).is_blocked, "Chronos no grupo não pode ser bloqueado");
    let _ = std::fs::remove_file(db);
}

/// Página de bloqueio: regra SITE antiga com `127.0.0.1` em bloqueio total não pode bloquear `/blocked`
/// (senão a página de bloqueio fica presa num laço).
#[test]
fn adv_self_block_old_site_rule_never_blocks_block_page() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db = init_temp_db("self_page");
    let now = crate::trusted_time::now_secs();
    crate::engine::save_rule("adv_page", "page", 60, "SELF_CONTROL", "SITE", "placeholder.example", None, None).unwrap();
    crate::engine::toggle_entity_block("adv_page", true).unwrap();
    {
        let conn = crate::db::get_conn().lock();
        conn.execute("UPDATE rules SET pattern = '127.0.0.1,localhost' WHERE entity_id = 'adv_page'", []).unwrap();
    }
    for host in ["127.0.0.1", "localhost"] {
        assert!(!crate::engine::evaluate_foreground(host, now).is_blocked, "página do Chronos em `{host}` foi bloqueada");
    }
    let _ = std::fs::remove_file(db);
}

// ───────────── Anti-Burla ligado: nada pode AFROUXAR uma regra ─────────────

fn ab_on() {
    crate::db::set_config("anti_cheat_mode", "CHALLENGE").unwrap();
    assert!(crate::engine::get_anti_cheat_state().is_active, "pré-condição: Anti-Burla ligado");
}

fn rule_row(id: &str) -> (i64, i64, String, String, Option<i64>, Option<String>) {
    let conn = crate::db::get_conn().lock();
    conn.query_row(
        "SELECT daily_quota_seconds, is_blocked_completely, COALESCE(target_type,''), COALESCE(pattern,''), weekend_quota_seconds, schedule_json
         FROM rules WHERE entity_id = ?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
    )
    .unwrap()
}

/// BURLA "regravar a regra": com AB ligado, `save_rule` com o MESMO id não pode aumentar a cota, trocar o alvo
/// por um site inofensivo, dar cota maior no fim de semana nem trocar o tipo (SITE→APP). Aceitar e ignorar
/// também serve; o que não pode é a regra no banco ficar mais frouxa.
#[test]
fn adv_ab_save_rule_cannot_loosen_existing_rule() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db = init_temp_db("ab_resave");
    crate::engine::save_rule("adv_ab", "YT", 1800, "SELF_CONTROL", "SITE", "youtube.com", Some(1800), None).unwrap();
    ab_on();
    let before = rule_row("adv_ab");

    let attempts: [(&str, i64, &str, &str, Option<i64>); 4] = [
        ("cota maior", 7200, "SITE", "youtube.com", Some(1800)),
        ("alvo inofensivo", 1800, "SITE", "nada.example", Some(1800)),
        ("fim de semana maior", 1800, "SITE", "youtube.com", Some(86_400)),
        ("tipo trocado", 1800, "APP", "youtube.com", Some(1800)),
    ];
    for (what, quota, ttype, pattern, weekend) in attempts {
        let _ = crate::engine::save_rule("adv_ab", "YT", quota, "SELF_CONTROL", ttype, pattern, weekend, None);
        let after = rule_row("adv_ab");
        assert!(after.0 <= before.0, "AB ligado: `{what}` aumentou a cota ({} → {})", before.0, after.0);
        assert_eq!(after.3, before.3, "AB ligado: `{what}` trocou o alvo");
        assert_eq!(after.2, before.2, "AB ligado: `{what}` trocou o tipo");
        assert!(after.4.unwrap_or(0) <= before.4.unwrap_or(0), "AB ligado: `{what}` aumentou a cota do fim de semana");
    }
    let _ = std::fs::remove_file(db);
}

/// BURLA "horário": com AB ligado, uma regra sem horário (vale o dia todo) não pode ganhar um horário que a deixa
/// valer só de madrugada (afrouxar pela agenda).
#[test]
fn adv_ab_schedule_cannot_shrink_rule_window() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db = init_temp_db("ab_sched");
    crate::engine::save_rule("adv_sc", "IG", 1800, "SELF_CONTROL", "SITE", "instagram.com", None, None).unwrap();
    ab_on();
    // formato real de `parse_schedule_window` (engine.rs:385): só segunda-feira, e só 03:00–03:01
    for narrow in [
        r#"{"days":[1]}"#,
        r#"{"days":[0,1,2,3,4,5,6],"time_window_enabled":true,"time_window_start":"03:00","time_window_end":"03:01","time_window_mode":"BLOCK_INSIDE"}"#,
    ] {
        let _ = crate::engine::save_rule("adv_sc", "IG", 1800, "SELF_CONTROL", "SITE", "instagram.com", None, Some(narrow));
        assert_eq!(rule_row("adv_sc").5, None, "AB ligado: a regra de dia inteiro ganhou horário estreito {narrow}");
    }
    let _ = std::fs::remove_file(db);
}

/// Com AB ligado: apagar, tirar o bloqueio total, aumentar a cota pela catraca e encurtar o respiro → tudo recusado.
#[test]
fn adv_ab_direct_loosening_calls_are_refused() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db = init_temp_db("ab_direct");
    crate::engine::save_rule("adv_d", "X", 600, "SELF_CONTROL", "SITE", "x.example", None, None).unwrap();
    crate::engine::set_rule_breath_seconds("adv_d", 30).unwrap();
    crate::engine::save_rule("adv_blk", "B", 600, "SELF_CONTROL", "SITE", "b.example", None, None).unwrap();
    crate::engine::toggle_entity_block("adv_blk", true).unwrap();
    ab_on();

    assert!(crate::engine::delete_rule("adv_d").is_err(), "AB: apagar regra");
    assert!(crate::engine::toggle_entity_block("adv_blk", false).is_err(), "AB: tirar bloqueio total");
    assert!(!crate::engine::update_quota_ratchet("adv_d", 6000).success, "AB: aumentar cota");
    assert!(crate::engine::set_rule_breath_seconds("adv_d", 5).is_err(), "AB: encurtar respiro");
    assert!(crate::engine::set_rule_breath_seconds("adv_d", 0).is_err(), "AB: desligar respiro");
    assert_eq!(rule_row("adv_d").0, 600);
    assert_eq!(rule_row("adv_blk").1, 1);
    // apagar e restaurar da lixeira não pode "renascer" mais frouxa: aqui nem apaga; confere que a regra continua lá
    assert!(crate::engine::get_all_rules().iter().any(|r| r.entity_id == "adv_d"));
    let _ = std::fs::remove_file(db);
}

/// BURLA "renomear para chronos-*": a proteção do próprio Chronos não pode usar PREFIXO genérico.
/// Um app de terceiro (ou um jogo renomeado pelo filho) chamado `chronos-quest`/`chronos_game.exe` tem de ser bloqueável;
/// só os binários EXATOS do Chronos ficam protegidos. (`self_guard.rs` PREFIXES `chronos_`/`chronos-` → furo.)
#[test]
fn adv_self_block_generic_chronos_prefix_is_still_blockable() {
    for name in ["chronos-quest", "chronos_game.exe", "chronos-tracker", "Chronos_Notes.exe", "chronos-beta"] {
        assert!(
            !crate::self_guard::is_chronos_app_target(name),
            "`{name}` não é o Chronos: tratar como Chronos deixa qualquer app renomeado impossível de bloquear"
        );
    }
    // controle: os binários reais continuam protegidos
    for name in ["chronos_app", "chronos_app.exe", "chronos_proxy", "chronos_guard_win.exe", "io.github.danielwu05.chronos"] {
        assert!(crate::self_guard::is_chronos_app_target(name), "`{name}` é o Chronos e tem de ser protegido");
    }
}
