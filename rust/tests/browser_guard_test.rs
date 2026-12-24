use rust_lib_chronos_app::browser_guard::{
    browser_context_matches_pending_breath_site_on_conn, collect_open_browser_windows_from,
    collect_open_browser_windows_from_focused, is_enforcement_active_for,
    is_private_browser_window_title, normalize_supported_browser_family,
    should_close_browser_for_pending_breath, should_close_browser_without_extension,
    should_close_browser_without_extension_or_breath, title_matches_pending_breath_site_on_conn,
};
use rust_lib_chronos_app::detector::WindowInfo;
use rust_lib_chronos_app::platform::WindowRecord;
use rust_lib_chronos_app::profile::should_dev_apply_policies_for;

#[test]
fn ext_remove_decision_cases_parity() {
    let now: i64 = 1_700_000_000_000;
    let sec = 1_000_i64;

    // AB off -> não fecha
    assert!(!should_close_browser_without_extension(
        false,
        false,
        "chrome",
        now,
        None,
        Some(now - 30 * sec),
        false,
        None,
        None,
    ));

    // AB on, relato há 5 s -> não
    assert!(!should_close_browser_without_extension(
        true,
        false,
        "chrome",
        now,
        Some(now - 5 * sec),
        Some(now - 60 * sec),
        false,
        None,
        None,
    ));

    // AB on, relato há 21 s -> fecha
    assert!(should_close_browser_without_extension(
        true,
        false,
        "chrome",
        now,
        Some(now - 21 * sec),
        Some(now - 60 * sec),
        false,
        None,
        None,
    ));

    // nunca relatou e navegador aberto há 10 s -> não
    assert!(!should_close_browser_without_extension(
        true,
        false,
        "edge",
        now,
        None,
        Some(now - 10 * sec),
        false,
        None,
        None,
    ));

    // nunca relatou e navegador aberto há 25 s -> fecha
    assert!(should_close_browser_without_extension(
        true,
        false,
        "edge",
        now,
        None,
        Some(now - 25 * sec),
        false,
        None,
        None,
    ));

    // relato só do Edge e navegador Chrome -> fecha o Chrome
    assert!(!should_close_browser_without_extension(
        true,
        false,
        "edge",
        now,
        Some(now - 3 * sec),
        Some(now - 40 * sec),
        false,
        None,
        None,
    ));
    assert!(should_close_browser_without_extension(
        true,
        false,
        "chrome",
        now,
        None,
        Some(now - 40 * sec),
        false,
        None,
        None,
    ));

    // janela privada sem relato incognito -> fecha; com incognito=true -> não
    assert!(should_close_browser_without_extension(
        true,
        false,
        "edge",
        now,
        Some(now - 4 * sec),
        Some(now - 40 * sec),
        true,
        Some(false),
        None,
    ));
    assert!(should_close_browser_without_extension(
        true,
        false,
        "edge",
        now,
        Some(now - 4 * sec),
        Some(now - 40 * sec),
        true,
        None,
        None,
    ));
    assert!(!should_close_browser_without_extension(
        true,
        false,
        "edge",
        now,
        Some(now - 4 * sec),
        Some(now - 40 * sec),
        true,
        Some(true),
        None,
    ));

    // instalação do Chronos há 30 s -> não; há 61 s -> fecha
    assert!(!should_close_browser_without_extension(
        true,
        false,
        "firefox",
        now,
        None,
        Some(now - 45 * sec),
        false,
        None,
        Some(now - 30 * sec),
    ));
    assert!(should_close_browser_without_extension(
        true,
        false,
        "firefox",
        now,
        None,
        Some(now - 70 * sec),
        false,
        None,
        Some(now - 61 * sec),
    ));

    // relógio voltando (relato no futuro) -> trata como recente (não fecha)
    assert!(!should_close_browser_without_extension(
        true,
        false,
        "brave",
        now,
        Some(now + 300 * sec),
        Some(now - 40 * sec),
        false,
        None,
        None,
    ));

    // família desconhecida -> não fecha (CA-17)
    for unknown in ["", "opera", "vivaldi", "safari", "unknown"] {
        assert_eq!(normalize_supported_browser_family(unknown), None);
        assert!(!should_close_browser_without_extension(
            true,
            false,
            unknown,
            now,
            None,
            Some(now - 300 * sec),
            false,
            None,
            None,
        ));
    }

    // parental com regra do responsável e AB off -> fecha
    assert!(should_close_browser_without_extension(
        false,
        true,
        "chrome",
        now,
        None,
        Some(now - 25 * sec),
        false,
        None,
        None,
    ));
}

#[test]
fn private_title_detection() {
    assert!(is_private_browser_window_title("New Tab - InPrivate - Microsoft Edge"));
    assert!(is_private_browser_window_title("Nova guia - Navegação privada — Mozilla Firefox"));
    assert!(is_private_browser_window_title("YouTube - Google Chrome (Incognito)"));
    assert!(is_private_browser_window_title("DuckDuckGo — Mozilla Firefox (Private Browsing)"));
    assert!(is_private_browser_window_title("Google - Navegação anônima - Brave"));
    assert!(!is_private_browser_window_title("GitHub - Google Chrome"));
}

#[test]
fn r1_dev_profile_policy_gate() {
    assert!(!should_dev_apply_policies_for(true, None));
    assert!(!should_dev_apply_policies_for(true, Some("0")));
    assert!(should_dev_apply_policies_for(true, Some("1")));
    assert!(should_dev_apply_policies_for(false, None));

    assert!(!is_enforcement_active_for(true, None, true));
    assert!(is_enforcement_active_for(true, Some("1"), true));
    assert!(is_enforcement_active_for(false, None, true));
    assert!(!is_enforcement_active_for(false, None, false));
}

#[test]
fn r2_open_windows_requires_visible_window() {
    // Plataforma sem lista de janelas ou apenas processo em segundo plano -> lista vazia
    assert!(collect_open_browser_windows_from(&[]).is_empty());

    let windows = vec![
        WindowInfo {
            address: "0x10".to_string(),
            class: "code".to_string(),
            initial_class: "code".to_string(),
            title: "Visual Studio Code".to_string(),
            pid: 100,
        },
        WindowInfo {
            address: "0x20".to_string(),
            class: "google-chrome".to_string(),
            initial_class: "google-chrome".to_string(),
            title: "Docs - Google Chrome".to_string(),
            pid: 200,
        },
    ];
    let found = collect_open_browser_windows_from(&windows);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].family, "chrome");
    assert_eq!(found[0].pid, 200);
}

#[test]
fn w_breath_noext_decision_parity() {
    let now: i64 = 1_700_000_000_000;
    let sec = 1_000_i64;

    // 1. Sem extensão, sem AB, primeiro plano + respiro pendente (após carência de 20 s) -> fecha
    assert!(should_close_browser_without_extension_or_breath(
        false,
        false,
        "edge",
        now,
        None,
        Some(now - 21 * sec),
        false,
        None,
        None,
        true,
        true,
    ));
    assert!(should_close_browser_for_pending_breath(
        "chrome",
        now,
        None,
        Some(now - 21 * sec),
        None,
        true,
        true,
    ));

    // 3. Extensão com relatório recente -> não fecha
    assert!(!should_close_browser_without_extension_or_breath(
        false,
        false,
        "chrome",
        now,
        Some(now - 5 * sec),
        Some(now),
        false,
        None,
        None,
        true,
        true,
    ));

    // 4. Site sem respiro sem AB -> não fecha
    assert!(!should_close_browser_without_extension_or_breath(
        false,
        false,
        "edge",
        now,
        None,
        Some(now),
        false,
        None,
        None,
        true,
        false,
    ));

    // 5. Navegador não suportado -> não fecha
    assert!(!should_close_browser_without_extension_or_breath(
        false,
        false,
        "opera",
        now,
        None,
        Some(now),
        false,
        None,
        None,
        true,
        true,
    ));

    // 6. Dentro da graça do instalador -> não fecha
    assert!(!should_close_browser_without_extension_or_breath(
        false,
        false,
        "edge",
        now,
        None,
        Some(now),
        false,
        None,
        Some(now - 30 * sec),
        true,
        true,
    ));

    // 7. Janela em segundo plano -> não fecha
    assert!(!should_close_browser_without_extension_or_breath(
        false,
        false,
        "edge",
        now,
        None,
        Some(now),
        false,
        None,
        None,
        false,
        true,
    ));
}

#[test]
fn w_breath_noext_foreground_window_and_title_matching() {
    let windows = vec![
        WindowInfo {
            address: "0x1".to_string(),
            class: "msedge".to_string(),
            initial_class: "msedge".to_string(),
            title: "Example Domain — example.net".to_string(),
            pid: 101,
        },
        WindowInfo {
            address: "0x2".to_string(),
            class: "google-chrome".to_string(),
            initial_class: "google-chrome".to_string(),
            title: "Other Tab - Google Chrome".to_string(),
            pid: 202,
        },
    ];
    let focused_edge = WindowRecord {
        address: "0x1".to_string(),
        class: "msedge".to_string(),
        initial_class: "msedge".to_string(),
        title: "Example Domain — example.net".to_string(),
        pid: 101,
        geometry: None,
        fullscreen: false,
        visibility: None,
    };
    let found = collect_open_browser_windows_from_focused(&windows, Some(&focused_edge));
    assert_eq!(found.len(), 2);
    assert!(found[0].is_foreground);
    assert!(!found[1].is_foreground);

    // SQLite em memória com regra "Respiro QA" (example.net, breath_seconds=10) vs normal (google.com, breath_seconds=0)
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE config (key TEXT PRIMARY KEY, value TEXT);
         CREATE TABLE rules (
             entity_id TEXT PRIMARY KEY,
             display_name TEXT NOT NULL,
             daily_quota_seconds INTEGER NOT NULL,
             is_blocked_completely INTEGER NOT NULL DEFAULT 0,
             mode TEXT NOT NULL DEFAULT 'PERSONAL',
             updated_at_utc INTEGER NOT NULL DEFAULT 0,
             target_type TEXT NOT NULL DEFAULT 'SITE',
             pattern TEXT NOT NULL DEFAULT '',
             weekend_quota_seconds INTEGER,
             schedule_json TEXT,
             reason TEXT,
             icon TEXT,
             breath_seconds INTEGER NOT NULL DEFAULT 0,
             guardian_managed INTEGER NOT NULL DEFAULT 0
         );
         CREATE TABLE usage_intervals (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             entity_id TEXT NOT NULL,
             started_at_utc INTEGER NOT NULL,
             ended_at_utc INTEGER NOT NULL
         );
         CREATE TABLE whitelist_groups (
             entity_id TEXT PRIMARY KEY,
             display_name TEXT NOT NULL DEFAULT '',
             items TEXT NOT NULL DEFAULT ''
         );
         CREATE TABLE breath_grace (
             entity_id TEXT PRIMARY KEY,
             granted_until_utc INTEGER NOT NULL
         );",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, target_type, pattern, breath_seconds)
         VALUES ('r_breath', 'Respiro QA', 600, 'SITE', 'example.net', 10),
                ('r_normal', 'Normal QA', 600, 'SITE', 'google.com', 0)",
        [],
    )
    .unwrap();

    let now: i64 = 1_700_000_000;
    // 1. Título sem domínio ("Example Domain - Microsoft Edge") + URL ativa https://example.net/ -> true
    assert!(browser_context_matches_pending_breath_site_on_conn(
        &conn,
        "Example Domain - Microsoft Edge",
        "https://example.net/",
        "example domain",
        now,
    ));
    // 1b. Controle: Wikipedia (sem respiro) -> false
    assert!(!browser_context_matches_pending_breath_site_on_conn(
        &conn,
        "Exemplo – Wikipédia, a enciclopédia livre - Microsoft Edge",
        "https://pt.wikipedia.org/wiki/Exemplo",
        "exemplo – wikipédia, a enciclopédia livre",
        now,
    ));
    // 1c. Fallback por título quando URL não existe
    assert!(title_matches_pending_breath_site_on_conn(
        &conn,
        "Example Domain — example.net",
        now,
    ));
    // 4. Site sem respiro (regra normal com cota) -> false
    assert!(!title_matches_pending_breath_site_on_conn(
        &conn,
        "Google — google.com",
        now,
    ));
    // 2. Com graça de respiro válida no futuro -> false
    conn.execute(
        "INSERT INTO breath_grace (entity_id, granted_until_utc) VALUES ('r_breath', ?1)",
        [now + 600],
    )
    .unwrap();
    assert!(!browser_context_matches_pending_breath_site_on_conn(
        &conn,
        "Example Domain - Microsoft Edge",
        "https://example.net/",
        "example domain",
        now,
    ));
    assert!(!title_matches_pending_breath_site_on_conn(
        &conn,
        "Example Domain — example.net",
        now,
    ));
}
