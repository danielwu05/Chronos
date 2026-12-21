//! GROUP-KW-COUNT: palavras-chave em regras `GROUP` (`"keywords":[...]`) devem contar cota
//! no foco e em janelas visíveis sem foco, e aparecer em `site_patterns_for_rule`.
use super::*;
use crate::detector::{ActiveWindowDetails, WindowInfo};

fn init_temp_db(tag: &str) -> String {
    let db_file = std::env::temp_dir()
        .join(format!("chronos_group_kw_{tag}_{}.db", std::process::id()))
        .to_string_lossy()
        .into_owned();
    let _ = std::fs::remove_file(&db_file);
    db::init_db(&db_file).expect("init temp db");
    LAST_NONCOUNTED.lock().clear();
    *LAST_ACTIVE_ENTITY.lock() = None;
    db_file
}

fn browser_focus(title: &str, pid: u32) -> ActiveWindowDetails {
    ActiveWindowDetails {
        class: "chromium".into(),
        initial_class: "chromium".into(),
        title: title.into(),
        pid,
        is_browser: true,
    }
}

fn app_focus(class: &str, title: &str, pid: u32) -> ActiveWindowDetails {
    ActiveWindowDetails {
        class: class.into(),
        initial_class: class.into(),
        title: title.into(),
        pid,
        is_browser: false,
    }
}

fn vis_ctx(win_lower: &str, url_lower: &str, title_lower: &str) -> VisibleBrowserCtx {
    VisibleBrowserCtx {
        win_lower: win_lower.into(),
        url_lower: url_lower.into(),
        title_lower: title_lower.into(),
    }
}

fn run_tick_auto(
    now: i64,
    active: &ActiveWindowDetails,
    url_lower: &str,
    tab_title_lower: &str,
    all_windows: &[WindowInfo],
    visible_ctxs: &[VisibleBrowserCtx],
) -> Option<TickState> {
    let noop_adult = |_: &str, _: &str| None;
    let noop_addr = |_: &ActiveWindowDetails| None;
    let noop_nav = |_: &str, _: &str| false;
    let noop_close = |_: &str| false;
    let noop_min = |_: &str| {};
    let noop_pub = |_: &str, _: &str, _: &str| {};
    let no_media_pats = |_: &[String]| (false, None);
    let no_media_bg = |_: &str| (false, None);

    tick_auto_with_env(
        now,
        active,
        url_lower,
        tab_title_lower,
        all_windows,
        visible_ctxs,
        false,
        &[],
        &noop_adult,
        &noop_addr,
        &noop_nav,
        &noop_close,
        &noop_min,
        &noop_pub,
        &no_media_pats,
        &no_media_bg,
        &|eid| {
            tick_entity_with(
                eid,
                now,
                active,
                url_lower,
                tab_title_lower,
                all_windows,
                visible_ctxs,
                &no_media_pats,
                &no_media_bg,
            )
        },
    )
}

#[test]
fn group_kw_focus_counts_usage_in_tick_auto_and_tick_entity() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db_file = init_temp_db("focus");
    let pat = r#"{"apps":[],"sites":[],"keywords":["Example Domain"]}"#;
    save_rule("g_kw_focus", "Grupo KW", 600, "SELF_CONTROL", "GROUP", pat, None, None).unwrap();

    let base = 86_400 * 20_000 + 43_200;
    let active = browser_focus("Example Domain - Chromium", 101);

    let t1 = run_tick_auto(base, &active, "", "", &[], &[]).expect("tick 1");
    assert_eq!(t1.entity_id, "g_kw_focus");
    assert!(t1.is_active_now, "grupo só com keywords deve ativar no foco pelo título");
    assert_eq!(t1.consumed_seconds, 1);

    let t2 = run_tick_auto(base + 1, &active, "", "", &[], &[]).expect("tick 2");
    assert!(t2.is_active_now);
    assert_eq!(t2.consumed_seconds, 2);

    // Casamento via URL/título da aba mesmo com título de janela genérico
    let generic_win = browser_focus("New Tab - Chromium", 101);
    let t3 = run_tick_auto(
        base + 2,
        &generic_win,
        "https://example.org/docs",
        "example domain guide",
        &[],
        &[],
    )
    .expect("tick 3");
    assert_eq!(t3.entity_id, "g_kw_focus");
    assert!(t3.is_active_now);
    assert_eq!(t3.consumed_seconds, 3);

    let _ = std::fs::remove_file(&db_file);
}

#[test]
fn group_kw_visible_unfocused_counts_usage() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db_file = init_temp_db("visible");
    let pat = r#"{"apps":[],"sites":[],"keywords":["Example Domain"]}"#;
    save_rule("g_kw_vis", "Grupo Vis", 600, "SELF_CONTROL", "GROUP", pat, None, None).unwrap();

    let items = site_patterns_for_rule("g_kw_vis", "GROUP", pat);
    let vis = vec![vis_ctx("example domain - chromium", "", "")];
    assert_eq!(
        first_item_in_visible_ctxs(&items, &vis).map(String::as_str),
        Some("Example Domain")
    );

    let base = 86_400 * 20_000 + 43_200;
    let code_focus = app_focus("code", "main.rs - Code", 55);

    let t1 = run_tick_auto(base, &code_focus, "", "", &[], &vis).expect("tick vis 1");
    assert_eq!(t1.entity_id, "g_kw_vis");
    assert!(t1.is_active_now, "grupo só com keywords deve ativar na janela visível sem foco");
    assert_eq!(t1.consumed_seconds, 1);

    let vis_url = vec![vis_ctx("chromium", "https://example.org/", "example domain")];
    let t2 = run_tick_auto(base + 1, &code_focus, "", "", &[], &vis_url).expect("tick vis 2");
    assert!(t2.is_active_now);
    assert_eq!(t2.consumed_seconds, 2);

    let _ = std::fs::remove_file(&db_file);
}

#[test]
fn group_kw_sites_and_keywords_both_match_without_double_count() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db_file = init_temp_db("both");
    let pat = r#"{"apps":[],"sites":["example.org"],"keywords":["Example Domain"]}"#;
    save_rule("g_both", "Grupo Ambos", 600, "SELF_CONTROL", "GROUP", pat, None, None).unwrap();

    let base = 86_400 * 20_000 + 43_200;
    let active = browser_focus("Example Domain - Chromium", 202);
    let vis = vec![vis_ctx("example domain - firefox", "https://example.org/", "example domain")];

    let t1 = run_tick_auto(base, &active, "https://example.org/", "example domain", &[], &vis)
        .expect("tick 1");
    assert_eq!(t1.consumed_seconds, 1, "sites + keywords no mesmo segundo conta 1 s");

    // Repetir o mesmo segundo não pode somar 2x
    let t1_dup = run_tick_auto(base, &active, "https://example.org/", "example domain", &[], &vis)
        .expect("tick 1 dup");
    assert_eq!(t1_dup.consumed_seconds, 1, "mesmo segundo não pode duplicar");

    let t2 = run_tick_auto(base + 1, &active, "https://example.org/", "example domain", &[], &vis)
        .expect("tick 2");
    assert_eq!(t2.consumed_seconds, 2, "segundo seguinte conta +1 s");

    // site em foco + keyword distinta em janela visível sem foco também conta só +1 s
    let _ = delete_rule("g_both");
    let pat_mix = r#"{"apps":[],"sites":["youtube.com"],"keywords":["Example Domain"]}"#;
    save_rule("g_mix", "Grupo Misto", 600, "SELF_CONTROL", "GROUP", pat_mix, None, None).unwrap();
    let yt_focus = browser_focus("YouTube - Chromium", 203);
    let vis_kw = vec![vis_ctx("example domain - chromium", "", "")];
    let tm1 = run_tick_auto(base + 10, &yt_focus, "https://www.youtube.com/", "youtube", &[], &vis_kw)
        .expect("tick mix 1");
    assert_eq!(tm1.entity_id, "g_mix");
    assert_eq!(tm1.consumed_seconds, 1);

    // Só a keyword batendo (site ausente) também conta +1 s
    let tm2 = run_tick_auto(base + 11, &app_focus("code", "x", 55), "", "", &[], &vis_kw)
        .expect("tick mix 2");
    assert_eq!(tm2.entity_id, "g_mix");
    assert_eq!(tm2.consumed_seconds, 2);

    let _ = std::fs::remove_file(&db_file);
}

#[test]
fn group_kw_dedups_repeated_words_in_sites_and_keywords() {
    let pat = r#"{"apps":[],"sites":["example.org","Reels"],"keywords":["reels","Reels","REELS","shorts"]}"#;
    let items = site_patterns_for_rule("g_dedup", "GROUP", pat);
    assert_eq!(items, vec!["example.org", "Reels", "shorts"]);
}

#[test]
fn group_kw_empty_missing_nonlist_nonstring_no_panic() {
    let cases = [
        (r#"{"apps":[],"sites":["youtube.com"],"keywords":[]}"#, vec!["youtube.com"]),
        (r#"{"apps":[],"sites":["youtube.com"]}"#, vec!["youtube.com"]),
        (r#"{"apps":[],"sites":["youtube.com"],"keywords":"Example Domain"}"#, vec!["youtube.com"]),
        (r#"{"apps":[],"sites":["youtube.com"],"keywords":123}"#, vec!["youtube.com"]),
        (r#"{"apps":[],"sites":["youtube.com"],"keywords":null}"#, vec!["youtube.com"]),
        (
            r#"{"apps":[],"sites":["youtube.com"],"keywords":[123,null,true,{"x":1},"  ","Example Domain"]}"#,
            vec!["youtube.com", "Example Domain"],
        ),
        (r#"{"apps":[],"sites":[],"keywords":[]}"#, vec![]),
        ("{invalid json", vec![]),
    ];
    for (pat, expected) in cases {
        let got = site_patterns_for_rule("g_edge", "GROUP", pat);
        assert_eq!(got, expected, "pattern: {pat}");
    }
}

#[test]
fn group_kw_ignores_chronos_targets() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db_file = init_temp_db("chronos_self");

    let pat = r#"{"apps":[],"sites":[],"keywords":["chronos","chronos_app","http://127.0.0.1:4545","blocked.html","Example Domain","chronostimer"]}"#;
    let items = site_patterns_for_rule("g_self", "GROUP", pat);
    assert_eq!(items, vec!["Example Domain", "chronostimer"]);

    let self_only = r#"{"apps":[],"sites":[],"keywords":["chronos","chronos_app","blocked.html"]}"#;
    {
        let conn = db::get_conn().lock();
        conn.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, updated_at_utc, target_type, pattern)
             VALUES ('g_self_only', 'SelfOnly', 600, 0, 'SELF_CONTROL', 1, 'GROUP', ?1)",
            [self_only],
        )
        .unwrap();
    }

    let base = 86_400 * 20_000 + 43_200;
    let active = browser_focus("Bloqueado - Chronos - Chromium", 303);
    let vis = vec![vis_ctx("chronos", "http://127.0.0.1:4545/blocked", "chronos")];
    let t = run_tick_auto(base, &active, "http://127.0.0.1:4545/blocked", "chronos", &[], &vis)
        .expect("tick self");
    assert!(!t.is_active_now, "alvo do próprio Chronos nunca deve ativar/contar");
    assert_eq!(t.consumed_seconds, 0);

    let _ = std::fs::remove_file(&db_file);
}

#[test]
fn group_kw_legacy_keyword_in_sites_no_regression() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db_file = init_temp_db("legacy");

    let pat = r#"{"apps":[{"name":"Counter-Strike 2","exec":"steam"}],"sites":["youtube.com","reels"]}"#;
    let (apps, sites) = parse_group_pattern_rich(pat);
    assert_eq!(apps.len(), 1);
    assert_eq!(sites, vec!["youtube.com", "reels"]);
    assert_eq!(site_patterns_for_rule("g_leg", "GROUP", pat), vec!["youtube.com", "reels"]);

    save_rule("g_leg", "Legado", 600, "SELF_CONTROL", "GROUP", pat, None, None).unwrap();
    let base = 86_400 * 20_000 + 43_200;
    let active = browser_focus("Funny Reels - Chromium", 404);
    let t1 = run_tick_auto(base, &active, "", "", &[], &[]).expect("tick legacy focus");
    assert_eq!(t1.entity_id, "g_leg");
    assert!(t1.is_active_now);
    assert_eq!(t1.consumed_seconds, 1);

    let code_focus = app_focus("code", "main.rs - Code", 55);
    let vis = vec![vis_ctx("watch reels - chromium", "", "")];
    let t2 = run_tick_auto(base + 1, &code_focus, "", "", &[], &vis).expect("tick legacy vis");
    assert!(t2.is_active_now);
    assert_eq!(t2.consumed_seconds, 2);

    let _ = std::fs::remove_file(&db_file);
}

#[test]
fn group_kw_site_patterns_for_rule_returns_keywords() {
    let pat = r#"{"apps":[{"name":"Discord","exec":"discord"}],"sites":["youtube.com"],"keywords":["Example Domain","shorts"]}"#;
    assert_eq!(
        site_patterns_for_rule("g_pat", "GROUP", pat),
        vec!["youtube.com", "Example Domain", "shorts"]
    );
}
