//! VISIBLE-COUNT (gabarito docs/gabarito/visible-count.md): sites em janela de navegador visível sem foco.
use super::*;
use crate::detector::{ActiveWindowDetails, WindowInfo};

fn browser(addr: &str, title: &str, pid: u32) -> WindowInfo {
    WindowInfo {
        address: addr.into(),
        class: "firefox".into(),
        initial_class: "firefox".into(),
        title: title.into(),
        pid,
    }
}

fn focus(class: &str, title: &str, pid: u32, is_browser: bool) -> ActiveWindowDetails {
    ActiveWindowDetails {
        class: class.into(),
        initial_class: class.into(),
        title: title.into(),
        pid,
        is_browser,
    }
}

/// Histórico falso: "Example Domain" → https://example.org/.
fn fake_ctx(d: &ActiveWindowDetails) -> (String, String) {
    let t = d.title.to_lowercase();
    if t.starts_with("example domain") {
        ("https://example.org/".into(), "example domain".into())
    } else {
        (String::new(), String::new())
    }
}

fn items(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

// Gabarito 12: foco num app sem regra + navegador visível com site de regra → a regra conta.
#[test]
fn vc_engine_focus_on_other_app_visible_browser_site_counts() {
    let active = focus("code", "main.rs - Code", 10, false);
    let vis = vec![browser("0x1", "Example Domain — Mozilla Firefox", 20)];
    let ctxs = visible_unfocused_browser_ctxs(&active, &vis, &mut fake_ctx);
    assert_eq!(ctxs.len(), 1);
    assert_eq!(ctxs[0].url_lower, "https://example.org/");
    let it = items(&["example.org"]);
    assert_eq!(first_item_in_visible_ctxs(&it, &ctxs).map(String::as_str), Some("example.org"));
}

// Gabarito 1: 2 navegadores lado a lado, regras A (foco) e B (visível) → B também ativa.
#[test]
fn vc_engine_two_browsers_side_by_side_unfocused_one_counts() {
    let active = focus("firefox", "YouTube — Mozilla Firefox", 20, true);
    let vis = vec![
        browser("0x1", "YouTube — Mozilla Firefox", 20),
        browser("0x2", "Example Domain - Chromium", 30),
    ];
    let ctxs = visible_unfocused_browser_ctxs(&active, &vis, &mut fake_ctx);
    assert_eq!(ctxs.len(), 1, "a janela do foco sai da lista: {ctxs:?}");
    assert!(first_item_in_visible_ctxs(&items(&["example.org"]), &ctxs).is_some());
    assert!(first_item_in_visible_ctxs(&items(&["youtube.com"]), &ctxs).is_none());
}

// Sem URL: casa pelo título estrito ("YouTube" no fim), como o foco sem extensão.
#[test]
fn vc_engine_title_fallback_when_no_url() {
    let active = focus("code", "x", 10, false);
    let vis = vec![browser("0x1", "Lofi - YouTube — Mozilla Firefox", 20)];
    let ctxs = visible_unfocused_browser_ctxs(&active, &vis, &mut fake_ctx);
    assert!(first_item_in_visible_ctxs(&items(&["youtube.com"]), &ctxs).is_some());
    // palavra-chave casa por substring do título
    assert!(first_item_in_visible_ctxs(&items(&["lofi"]), &ctxs).is_some());
}

// URL conhecida manda: busca no Google com "youtube" não casa o domínio youtube.com.
#[test]
fn vc_engine_url_is_authoritative() {
    let active = focus("code", "x", 10, false);
    let vis = vec![browser("0x1", "youtube - Google Search — Mozilla Firefox", 20)];
    let mut ctx = |_: &ActiveWindowDetails| {
        ("https://www.google.com/search?q=youtube".to_string(), "youtube - google search".to_string())
    };
    let ctxs = visible_unfocused_browser_ctxs(&active, &vis, &mut ctx);
    assert!(first_item_in_visible_ctxs(&items(&["youtube.com"]), &ctxs).is_none());
}

// Gabarito 9: janela do Chronos / página de bloqueio visível nunca conta.
#[test]
fn vc_engine_chronos_and_block_page_never_count() {
    let active = focus("code", "x", 10, false);
    let chronos = WindowInfo {
        address: "0x9".into(),
        class: "chronos_app".into(),
        initial_class: "chronos_app".into(),
        title: "Chronos".into(),
        pid: 99,
    };
    let block = browser("0x8", "Bloqueado - Chronos — Mozilla Firefox", 20);
    let ctxs = visible_unfocused_browser_ctxs(&active, &[chronos, block], &mut fake_ctx);
    assert!(first_item_in_visible_ctxs(&items(&["chronos"]), &ctxs).is_none());
    assert!(first_item_in_visible_ctxs(&items(&["bloqueado"]), &ctxs).is_none());
}

// Janela que não é navegador (editor com "youtube.com" no título) não conta como site.
#[test]
fn vc_engine_non_browser_window_ignored() {
    let active = focus("firefox", "a", 20, true);
    let editor = WindowInfo {
        address: "0x3".into(),
        class: "code".into(),
        initial_class: "code".into(),
        title: "notes about YouTube - Visual Studio Code".into(),
        pid: 40,
    };
    let ctxs = visible_unfocused_browser_ctxs(&active, &[editor], &mut fake_ctx);
    assert!(ctxs.is_empty());
}

// Gabarito 10: nenhuma janela visível (backend sem suporte) → nada a mais.
#[test]
fn vc_engine_empty_visible_list() {
    let active = focus("firefox", "Example Domain — Mozilla Firefox", 20, true);
    let ctxs = visible_unfocused_browser_ctxs(&active, &[], &mut fake_ctx);
    assert!(ctxs.is_empty());
    assert!(first_item_in_visible_ctxs(&items(&["example.org"]), &ctxs).is_none());
}

// Gabarito 8 (mesma regra em 2 janelas = 1 s/s): `usage_tick_sum_equals_n_seconds_and_ignores_same_second_duplicate_calls`.

fn consumed_today(eid: &str, at: i64) -> i64 {
    let conn = db::get_conn().lock();
    let (s, e, _) = db::local_day_bounds_and_date(&conn, at);
    consumed_for_rule_on_conn(&conn, eid, s, e)
}

// Gabarito 8 (Android): foco em example.org + janela visível em example.net, mesma regra, mesmo
// segundo → 1 s. Gabarito 13: com a cota esgotada a janela visível não passa do limite.
#[test]
fn vc_engine_same_rule_two_identities_once_and_never_past_quota() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db_file = std::env::temp_dir()
        .join(format!("chronos_vc_quota_{}.db", std::process::id()))
        .to_string_lossy()
        .into_owned();
    let _ = std::fs::remove_file(&db_file);
    db::init_db(&db_file).expect("init temp db");
    save_rule("r_vc", "VC", 10, "SELF_CONTROL", "SITE", "example.org,example.net", None, None).unwrap();
    LAST_NONCOUNTED.lock().remove("r_vc");

    let base = 86_400 * 20_000 + 3_600;
    assert!(record_usage_interval("example.org", base, base + 1));
    let _ = record_usage_interval("example.net", base, base + 1);
    assert_eq!(consumed_today("r_vc", base + 1), 1, "mesma regra por 2 janelas no mesmo segundo = 1 s");

    for t in 1..20 {
        let _ = record_usage_interval("example.net", base + t, base + t + 1);
    }
    assert_eq!(consumed_today("r_vc", base + 20), 10, "janela visível não passa da cota de 10 s");
    let _ = std::fs::remove_file(db_file);
}

// Diagnóstico W 16/12: título real do Edge com perfil e espaço de largura zero.
#[test]
fn vc_engine_edge_profile_title_matches_site() {
    let t = "wikipedia - profile 1 - microsoft\u{200b} edge";
    assert!(matches_site_or_keyword("wikipedia.org", t, "", ""), "título do Edge com perfil");
}

// Regressão W 16/12: consultar o histórico do navegador a cada tick deixou o tick lento (contava
// ~2 s em 20 s). O contexto de cada janela sem foco é guardado por título (30 s).
#[test]
fn vc_engine_ctx_cached_per_title() {
    let mut cache = std::collections::HashMap::new();
    let mut calls = 0;
    let mut fetch = |_: &str| {
        calls += 1;
        ("https://example.org/".to_string(), "example domain".to_string())
    };
    let a = cached_title_ctx(&mut cache, "Example Domain - Edge", 1_000, &mut fetch);
    let b = cached_title_ctx(&mut cache, "Example Domain - Edge", 20_000, &mut fetch);
    assert_eq!(a, b);
    let _ = cached_title_ctx(&mut cache, "Other - Edge", 20_000, &mut fetch);
    let _ = cached_title_ctx(&mut cache, "Example Domain - Edge", 40_000, &mut fetch); // venceu
    assert_eq!(calls, 3);
    assert!(cache.len() <= 2, "entradas vencidas saem");
}
