use std::sync::Mutex;

use rust_lib_chronos_app::db::{self, FocusFilters};
use rust_lib_chronos_app::filter_guard::{
    self, FilterService, GuardAction, GuardSurface, PlatformKind, REASON_FILTER_UNSUPPORTED,
    YOUTUBE_MUSIC_AND_KIDS_INCLUDED,
};
use rust_lib_chronos_app::{attempts, vault};

static TEST_LOCK: Mutex<()> = Mutex::new(());

fn all_filters_off() -> FocusFilters {
    FocusFilters::all_off()
}

fn init_temp_db(tag: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let db_file = std::env::temp_dir().join(format!(
        "chronos_fg_{tag}_{}_{}.db",
        std::process::id(),
        nanos
    ));
    let _ = std::fs::remove_file(&db_file);
    db::init_db(db_file.to_str().unwrap()).expect("init temp db");
    db_file
}

#[test]
fn case_01_no_service_filter_on_allows_native_app_and_any_browser() {
    let f = all_filters_off();
    let no_exts: Vec<(String, String, i64)> = vec![];

    for (pkg, platform) in [
        ("com.google.android.youtube", PlatformKind::Android),
        ("com.instagram.android", PlatformKind::Android),
        ("com.zhiliaoapp.musically", PlatformKind::Android),
        ("com.ss.android.ugc.trill", PlatformKind::Android),
        ("com.linkedin.android", PlatformKind::Android),
        ("com.twitter.android", PlatformKind::Android),
        ("com.reddit.frontpage", PlatformKind::Android),
        ("youtube", PlatformKind::Windows),
        ("tiktok", PlatformKind::Windows),
    ] {
        assert_eq!(
            filter_guard::decide(
                Some(&f),
                GuardSurface::NativeApp {
                    app_id: pkg,
                    window_title: pkg,
                },
                &no_exts,
                platform,
            ),
            GuardAction::Allow,
            "expected native app {pkg} allowed when all filters are off"
        );
    }

    for url in [
        "https://www.youtube.com/watch?v=abc",
        "https://www.instagram.com/reels/",
        "https://www.tiktok.com/foryou",
        "https://www.linkedin.com/feed/",
        "https://x.com/home",
        "https://www.reddit.com/",
    ] {
        assert_eq!(
            filter_guard::decide(
                Some(&f),
                GuardSurface::Browser {
                    browser_family: Some("chrome"),
                    host_or_url: url,
                },
                &no_exts,
                PlatformKind::Windows,
            ),
            GuardAction::Allow,
            "expected browser {url} allowed when all filters are off"
        );
    }
}

#[test]
fn case_02_per_service_guard_isolation_and_multiple_services_active() {
    let mut f = all_filters_off();
    f.yt_block_shorts = true;
    let no_exts: Vec<(String, String, i64)> = vec![];

    // Only YouTube filter on -> Instagram native app and Instagram browser are allowed
    assert_eq!(
        filter_guard::decide(
            Some(&f),
            GuardSurface::NativeApp {
                app_id: "com.instagram.android",
                window_title: "Instagram",
            },
            &no_exts,
            PlatformKind::Android,
        ),
        GuardAction::Allow
    );
    assert_eq!(
        filter_guard::decide(
            Some(&f),
            GuardSurface::Browser {
                browser_family: Some("chrome"),
                host_or_url: "https://www.instagram.com/",
            },
            &no_exts,
            PlatformKind::Android,
        ),
        GuardAction::Allow
    );
    // YouTube native app is blocked
    assert_eq!(
        filter_guard::decide(
            Some(&f),
            GuardSurface::NativeApp {
                app_id: "com.google.android.youtube",
                window_title: "YouTube",
            },
            &no_exts,
            PlatformKind::Android,
        ),
        GuardAction::BlockNativeApp {
            service: FilterService::YouTube,
            reason: REASON_FILTER_UNSUPPORTED,
        }
    );

    // Multiple services turned on simultaneously (YouTube + Instagram + TikTok + X + Reddit + LinkedIn)
    f.ig_block_comments = true;
    f.tt_block_feed = true;
    f.tw_block_trends = true;
    f.rd_block_nsfw = true;
    f.li_block_feed = true;

    assert_eq!(
        filter_guard::decide(
            Some(&f),
            GuardSurface::NativeApp {
                app_id: "com.instagram.android",
                window_title: "Instagram",
            },
            &no_exts,
            PlatformKind::Android,
        ),
        GuardAction::BlockNativeApp {
            service: FilterService::Instagram,
            reason: REASON_FILTER_UNSUPPORTED,
        }
    );
    assert_eq!(
        filter_guard::decide(
            Some(&f),
            GuardSurface::NativeApp {
                app_id: "com.zhiliaoapp.musically",
                window_title: "TikTok",
            },
            &no_exts,
            PlatformKind::Android,
        ),
        GuardAction::BlockNativeApp {
            service: FilterService::TikTok,
            reason: REASON_FILTER_UNSUPPORTED,
        }
    );
    assert_eq!(
        filter_guard::decide(
            Some(&f),
            GuardSurface::NativeApp {
                app_id: "com.twitter.android",
                window_title: "X",
            },
            &no_exts,
            PlatformKind::Android,
        ),
        GuardAction::BlockNativeApp {
            service: FilterService::X,
            reason: REASON_FILTER_UNSUPPORTED,
        }
    );
    assert_eq!(
        filter_guard::decide(
            Some(&f),
            GuardSurface::NativeApp {
                app_id: "com.reddit.frontpage",
                window_title: "Reddit",
            },
            &no_exts,
            PlatformKind::Android,
        ),
        GuardAction::BlockNativeApp {
            service: FilterService::Reddit,
            reason: REASON_FILTER_UNSUPPORTED,
        }
    );
    assert_eq!(
        filter_guard::decide(
            Some(&f),
            GuardSurface::NativeApp {
                app_id: "com.linkedin.android",
                window_title: "LinkedIn",
            },
            &no_exts,
            PlatformKind::Android,
        ),
        GuardAction::BlockNativeApp {
            service: FilterService::LinkedIn,
            reason: REASON_FILTER_UNSUPPORTED,
        }
    );
}

#[test]
fn case_03_filter_on_plus_native_app_blocks_with_filter_unsupported_reason() {
    let mut f = all_filters_off();
    f.yt_block_comments = true;

    let action = filter_guard::decide(
        Some(&f),
        GuardSurface::NativeApp {
            app_id: "com.google.android.youtube",
            window_title: "YouTube",
        },
        &[],
        PlatformKind::Android,
    );
    assert_eq!(
        action,
        GuardAction::BlockNativeApp {
            service: FilterService::YouTube,
            reason: "filter_unsupported",
        }
    );

    // FG-9: no Windows, app nativo com filtro ligado é Allow (guarda só vale no Android).
    let win_action = filter_guard::decide(
        Some(&f),
        GuardSurface::NativeApp {
            app_id: "applicationframehost",
            window_title: "YouTube",
        },
        &[],
        PlatformKind::Windows,
    );
    assert_eq!(win_action, GuardAction::Allow);
}

#[test]
fn case_04_extension_connected_allows_other_browser_blocks_and_stale_signal_blocks() {
    let mut f = all_filters_off();
    f.yt_block_shorts = true;

    // Android: extensão fresca permite; outro navegador sem extensão ou sinal expirado bloqueia.
    let edge_only = vec![("edge".to_string(), "1.2.0".to_string(), 5_000)];
    assert_eq!(
        filter_guard::decide(
            Some(&f),
            GuardSurface::Browser {
                browser_family: Some("edge"),
                host_or_url: "https://www.youtube.com/",
            },
            &edge_only,
            PlatformKind::Android,
        ),
        GuardAction::Allow
    );

    // Edge connected, user in Chrome -> Chrome blocked on Android
    assert_eq!(
        filter_guard::decide(
            Some(&f),
            GuardSurface::Browser {
                browser_family: Some("chrome"),
                host_or_url: "https://www.youtube.com/",
            },
            &edge_only,
            PlatformKind::Android,
        ),
        GuardAction::RedirectBrowserToBlocked {
            service: FilterService::YouTube,
            host: "youtube.com".to_string(),
            reason: REASON_FILTER_UNSUPPORTED,
        }
    );

    // Stale extension heartbeat (age 60_001 ms > EXTENSION_CONNECTED_MAX_AGE_MS 60_000 ms) -> disconnected -> blocked on Android
    let stale_edge = vec![("edge".to_string(), "1.2.0".to_string(), 60_001)];
    assert_eq!(
        filter_guard::decide(
            Some(&f),
            GuardSurface::Browser {
                browser_family: Some("edge"),
                host_or_url: "https://www.youtube.com/",
            },
            &stale_edge,
            PlatformKind::Android,
        ),
        GuardAction::RedirectBrowserToBlocked {
            service: FilterService::YouTube,
            host: "youtube.com".to_string(),
            reason: REASON_FILTER_UNSUPPORTED,
        }
    );

    // FG-9: Windows e Linux permitem mesmo sem extensão ou com sinal expirado.
    for platform in [PlatformKind::Windows, PlatformKind::Linux] {
        assert_eq!(
            filter_guard::decide(
                Some(&f),
                GuardSurface::Browser {
                    browser_family: Some("chrome"),
                    host_or_url: "https://www.youtube.com/",
                },
                &edge_only,
                platform,
            ),
            GuardAction::Allow
        );
        assert_eq!(
            filter_guard::decide(
                Some(&f),
                GuardSurface::Browser {
                    browser_family: Some("edge"),
                    host_or_url: "https://www.youtube.com/",
                },
                &stale_edge,
                platform,
            ),
            GuardAction::Allow
        );
    }
}

#[test]
fn case_05_filter_on_browser_without_extension_redirects_to_blocked_with_filter_reason() {
    let mut f = all_filters_off();
    f.ig_block_reels = true;

    let action = filter_guard::decide(
        Some(&f),
        GuardSurface::Browser {
            browser_family: Some("chrome"),
            host_or_url: "https://www.instagram.com/reels/",
        },
        &[],
        PlatformKind::Android,
    );
    assert_eq!(
        action,
        GuardAction::RedirectBrowserToBlocked {
            service: FilterService::Instagram,
            host: "instagram.com".to_string(),
            reason: REASON_FILTER_UNSUPPORTED,
        }
    );

    let url = filter_guard::blocked_url_for_guard(FilterService::Instagram, "instagram.com");
    assert!(url.contains("/blocked"));
    assert!(url.contains("reason=filter_unsupported"));
    assert!(url.contains("service=instagram"));
}

#[test]
fn case_06_focused_browser_counts_as_supported_while_normal_site_rule_still_blocks() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db_file = init_temp_db("case06");

    let mut f = all_filters_off();
    f.yt_block_shorts = true;

    // Focused browser is allowed by filter_guard even with no extension reports
    assert_eq!(
        filter_guard::decide(
            Some(&f),
            GuardSurface::ChronosFocusedBrowser {
                host_or_url: "https://m.youtube.com/",
            },
            &[],
            PlatformKind::Android,
        ),
        GuardAction::Allow
    );

    // Normal site block / exhausted quota rule still blocks inside evaluate_foreground -> /blocked
    rust_lib_chronos_app::engine::save_rule(
        "yt_rule",
        "YouTube",
        0,
        "SELF_CONTROL",
        "SITE",
        "youtube.com",
        None,
        None,
    )
    .unwrap();
    let fg = rust_lib_chronos_app::engine::evaluate_foreground("m.youtube.com", 1_700_000_000);
    assert!(fg.is_blocked, "normal rule block must still apply inside Focused Browser");

    let _ = std::fs::remove_file(db_file);
}

#[test]
fn case_07_packages_and_hosts_edge_cases_and_youtube_music_kids_policy() {
    // TikTok both packages
    assert_eq!(
        filter_guard::service_for_android_package("com.zhiliaoapp.musically"),
        Some(FilterService::TikTok)
    );
    assert_eq!(
        filter_guard::service_for_android_package("com.ss.android.ugc.trill"),
        Some(FilterService::TikTok)
    );

    // Hosts: m., www., youtu.be, mobile.twitter.com, x.com, uppercase, trailing dot, port
    assert_eq!(filter_guard::service_for_host("m.youtube.com"), Some(FilterService::YouTube));
    assert_eq!(filter_guard::service_for_host("www.youtube.com"), Some(FilterService::YouTube));
    assert_eq!(filter_guard::service_for_host("youtu.be"), Some(FilterService::YouTube));
    assert_eq!(filter_guard::service_for_host("mobile.twitter.com"), Some(FilterService::X));
    assert_eq!(filter_guard::service_for_host("x.com"), Some(FilterService::X));
    assert_eq!(
        filter_guard::service_for_host("HTTPS://WWW.YOUTUBE.COM.:8443/shorts/xyz"),
        Some(FilterService::YouTube)
    );
    assert_eq!(filter_guard::service_for_host("YouTube.COM."), Some(FilterService::YouTube));
    assert_eq!(filter_guard::service_for_host("X.COM.:443"), Some(FilterService::X));

    // Must NOT match lookalike / evil suffix domains
    assert_eq!(filter_guard::service_for_host("notyoutube.com"), None);
    assert_eq!(filter_guard::service_for_host("youtube.com.evil.com"), None);
    assert_eq!(filter_guard::service_for_host("notx.com"), None);
    assert_eq!(filter_guard::service_for_host("x.com.evil.com"), None);

    // Explicit policy declaration & test for YouTube Music / YouTube Kids:
    // Both are explicitly EXCLUDED (YOUTUBE_MUSIC_AND_KIDS_INCLUDED == false) because
    // YouTube content filters (Shorts, Playables, comments, feed) do not target Music/Kids.
    assert!(!YOUTUBE_MUSIC_AND_KIDS_INCLUDED);
    assert_eq!(filter_guard::service_for_host("music.youtube.com"), None);
    assert_eq!(filter_guard::service_for_host("kids.youtube.com"), None);
    assert_eq!(filter_guard::service_for_host("youtubekids.com"), None);
    assert_eq!(
        filter_guard::service_for_android_package("com.google.android.apps.youtube.music"),
        None
    );
    assert_eq!(
        filter_guard::service_for_android_package("com.google.android.apps.youtube.kids"),
        None
    );
}

#[test]
fn case_08_linux_native_app_never_blocks_only_browsers() {
    let mut f = all_filters_off();
    f.yt_block_shorts = true;
    f.ig_block_reels = true;
    f.tt_block_feed = true;
    f.rd_block_feed = true;
    f.tw_block_feed = true;
    f.li_block_feed = true;

    for (app_id, title) in [
        ("youtube", "YouTube"),
        ("com.google.android.youtube", "YouTube"),
        ("tiktok", "TikTok"),
        ("instagram", "Instagram"),
        ("reddit", "Reddit"),
        ("linkedin", "LinkedIn"),
        ("twitter", "X"),
    ] {
        assert_eq!(
            filter_guard::decide(
                Some(&f),
                GuardSurface::NativeApp {
                    app_id,
                    window_title: title,
                },
                &[],
                PlatformKind::Linux,
            ),
            GuardAction::Allow,
            "Linux native app surface must never block ({app_id})"
        );
    }

    // FG-9: no Linux, nem app nativo nem navegador sem extensão são bloqueados pela guarda.
    assert_eq!(
        filter_guard::decide(
            Some(&f),
            GuardSurface::Browser {
                browser_family: Some("chrome"),
                host_or_url: "https://www.youtube.com/",
            },
            &[],
            PlatformKind::Linux,
        ),
        GuardAction::Allow
    );
}

#[test]
fn case_09_empty_or_corrupted_filter_config_disables_guard_and_logs_warning() {
    for raw in [None, Some(""), Some("   "), Some("{corrupted"), Some("{}"), Some("null"), Some("[]")] {
        let mut warnings: Vec<String> = Vec::new();
        let parsed = filter_guard::parse_focus_filters_for_guard(raw, &mut |msg| {
            warnings.push(msg.to_string());
        });
        assert!(parsed.is_none(), "expected None for raw={raw:?}");
        assert!(!warnings.is_empty(), "expected warning log for raw={raw:?}");

        // Guard action must be Allow when config is empty/corrupted
        assert_eq!(
            filter_guard::decide(
                parsed.as_ref(),
                GuardSurface::NativeApp {
                    app_id: "com.google.android.youtube",
                    window_title: "YouTube",
                },
                &[],
                PlatformKind::Android,
            ),
            GuardAction::Allow
        );
    }

    // Also verify DB path with empty/corrupted focus_filters row
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db_file = init_temp_db("case09");
    {
        let conn = db::get_conn().lock();
        conn.execute(
            "INSERT OR REPLACE INTO app_config (key, value, updated_at_utc) VALUES ('focus_filters', '{broken-json', 0)",
            [],
        )
        .unwrap();
    }
    let mut warnings: Vec<String> = Vec::new();
    let from_db = filter_guard::load_filters_for_guard_from_db_with_log(&mut |msg| {
        warnings.push(msg.to_string());
    });
    assert!(from_db.is_none());
    assert!(!warnings.is_empty());

    let _ = std::fs::remove_file(db_file);
}

#[test]
fn case_10_guard_never_records_attempts_or_tamper_events() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db_file = init_temp_db("case10");
    let tamper_path = std::env::temp_dir().join(format!(
        "chronos_fg_tamper_{}.log",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&tamper_path);

    let mut f = all_filters_off();
    f.yt_block_shorts = true;
    db::set_focus_filters(&f);

    let attempts_before = attempts::attempts_today_for_rule("youtube");
    let tamper_before = vault::read_tamper_events_from(&tamper_path, 50).len();

    // Run guard evaluation + enforcement helper on both native app & browser
    let native_action = filter_guard::decide(
        Some(&f),
        GuardSurface::NativeApp {
            app_id: "com.google.android.youtube",
            window_title: "YouTube",
        },
        &[],
        PlatformKind::Android,
    );
    assert!(matches!(native_action, GuardAction::BlockNativeApp { .. }));

    let browser_action = filter_guard::decide(
        Some(&f),
        GuardSurface::Browser {
            browser_family: Some("chrome"),
            host_or_url: "https://www.youtube.com/shorts/123",
        },
        &[],
        PlatformKind::Android,
    );
    assert!(matches!(browser_action, GuardAction::RedirectBrowserToBlocked { .. }));

    // Simulate filter guard block enforcement (must not touch attempts or tamper.log)
    filter_guard::enforce_browser_guard_with(
        FilterService::YouTube,
        "youtube.com",
        Some("0x1234"),
        &|_addr, _url| true,
        &|_addr| false,
        &|_addr| {},
        &|_site, _reason, _svc| {},
    );

    assert_eq!(attempts::attempts_today_for_rule("youtube"), attempts_before);
    assert_eq!(attempts::attempts_today_for_rule("youtube.com"), 0);
    assert_eq!(attempts::attempts_today_for_rule("filter_guard"), 0);
    assert_eq!(vault::read_tamper_events_from(&tamper_path, 50).len(), tamper_before);

    let _ = std::fs::remove_file(db_file);
    let _ = std::fs::remove_file(tamper_path);
}

#[test]
fn case_11_turning_filter_off_while_native_app_open_allows_on_next_check() {
    let mut f = all_filters_off();
    f.yt_block_shorts = true;

    let surface = GuardSurface::NativeApp {
        app_id: "com.google.android.youtube",
        window_title: "YouTube",
    };

    // First check while open -> blocked
    assert!(matches!(
        filter_guard::decide(Some(&f), surface.clone(), &[], PlatformKind::Android),
        GuardAction::BlockNativeApp {
            service: FilterService::YouTube,
            ..
        }
    ));

    // User disables YouTube filter -> next check immediately allows (no sticky lock)
    f.yt_block_shorts = false;
    assert_eq!(
        filter_guard::decide(Some(&f), surface, &[], PlatformKind::Android),
        GuardAction::Allow
    );
}

fn assert_filters_eq(actual: &FocusFilters, expected: &FocusFilters) {
    assert_eq!(
        serde_json::to_value(actual).expect("serialize actual filters"),
        serde_json::to_value(expected).expect("serialize expected filters"),
    );
}

#[test]
fn case_12_anti_cheat_requires_challenge_to_turn_off_any_item_but_allows_turning_on() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db_file = init_temp_db("case12");

    // Start with all filters off
    let off = all_filters_off();
    assert!(db::set_focus_filters(&off));

    // Under Anti-Burla: turning ON a filter (e.g. YouTube Shorts) is allowed without challenge
    let mut yt_on = off.clone();
    yt_on.yt_block_shorts = true;
    assert!(
        db::set_focus_filters_checked(&yt_on, true).is_ok(),
        "turning ON filter under Anti-Burla must succeed"
    );

    // Adding a second YouTube item while Anti-Burla is on is also allowed
    let mut yt_two = yt_on.clone();
    yt_two.yt_block_comments = true;
    assert!(db::set_focus_filters_checked(&yt_two, true).is_ok());

    // AB-FILTER-LOOSEN: under Anti-Burla, NO active filter may be turned off,
    // even while another filter of the same service stays ON.
    let mut yt_one_left = yt_two.clone();
    yt_one_left.yt_block_comments = false;
    assert!(
        db::set_focus_filters_checked(&yt_one_left, true).is_err(),
        "turning OFF any active filter item under Anti-Burla must fail"
    );
    assert_filters_eq(&db::get_focus_filters(), &yt_two);

    // Turning OFF the other item while the second stays ON, or turning OFF both, must also fail
    let mut yt_comments_only = yt_two.clone();
    yt_comments_only.yt_block_shorts = false;
    assert!(
        db::set_focus_filters_checked(&yt_comments_only, true).is_err(),
        "turning OFF first active item while second stays ON under Anti-Burla must fail"
    );
    assert_filters_eq(&db::get_focus_filters(), &yt_two);
    assert!(
        db::set_focus_filters_checked(&off, true).is_err(),
        "turning OFF all active items under Anti-Burla must fail"
    );
    assert_filters_eq(&db::get_focus_filters(), &yt_two);

    // Same for Instagram, TikTok, LinkedIn, X, Reddit (both YouTube items stay ON)
    for (svc_name, enable_fn, disable_fn) in [
        (
            "Instagram",
            Box::new(|f: &mut FocusFilters| f.ig_block_reels = true) as Box<dyn Fn(&mut FocusFilters)>,
            Box::new(|f: &mut FocusFilters| f.ig_block_reels = false) as Box<dyn Fn(&mut FocusFilters)>,
        ),
        (
            "TikTok",
            Box::new(|f: &mut FocusFilters| f.tt_block_feed = true),
            Box::new(|f: &mut FocusFilters| f.tt_block_feed = false),
        ),
        (
            "LinkedIn",
            Box::new(|f: &mut FocusFilters| f.li_block_feed = true),
            Box::new(|f: &mut FocusFilters| f.li_block_feed = false),
        ),
        (
            "X",
            Box::new(|f: &mut FocusFilters| f.tw_block_feed = true),
            Box::new(|f: &mut FocusFilters| f.tw_block_feed = false),
        ),
        (
            "Reddit",
            Box::new(|f: &mut FocusFilters| f.rd_block_feed = true),
            Box::new(|f: &mut FocusFilters| f.rd_block_feed = false),
        ),
    ] {
        let mut next = db::get_focus_filters();
        assert!(next.yt_block_shorts && next.yt_block_comments);
        enable_fn(&mut next);
        assert!(
            db::set_focus_filters_checked(&next, true).is_ok(),
            "enabling {svc_name} under Anti-Burla must succeed"
        );
        let mut turn_off = db::get_focus_filters();
        disable_fn(&mut turn_off);
        assert!(
            db::set_focus_filters_checked(&turn_off, true).is_err(),
            "disabling active item of {svc_name} under Anti-Burla must fail"
        );
        assert_filters_eq(&db::get_focus_filters(), &next);
    }

    // With Anti-Burla disabled (challenge passed), turning off all active items succeeds
    assert!(db::set_focus_filters_checked(&off, false).is_ok());
    assert_filters_eq(&db::get_focus_filters(), &off);

    let _ = std::fs::remove_file(db_file);
}

#[test]
fn case_13_fg4_repeated_redirect_same_host_within_2s_does_not_stack() {
    let url = filter_guard::blocked_url_for_guard(FilterService::YouTube, "www.youtube.com");
    assert!(url.contains("entity=filter_guard"));
    assert!(url.contains("service=youtube"));
    assert!(url.contains("via=nav"));

    let navigated = std::cell::RefCell::new(Vec::<(String, String)>::new());
    for _ in 0..2 {
        filter_guard::enforce_browser_guard_with(
            FilterService::YouTube,
            "youtube.com",
            Some("0xFG4_DEDUPE"),
            &|addr, target_url| {
                navigated
                    .borrow_mut()
                    .push((addr.to_string(), target_url.to_string()));
                true
            },
            &|_| panic!("não deve fechar a aba quando redirecionamento repetido é suprimido"),
            &|_| panic!("não deve minimizar quando redirecionamento repetido é suprimido"),
            &|_, _, _| panic!("não deve publicar tela de bloqueio durante cooldown"),
        );
    }
    assert_eq!(
        navigated.borrow().len(),
        1,
        "FG-4: redirecionamento repetido para o mesmo host em < 2 s não deve empilhar várias entradas /blocked"
    );

    // Host diferente na mesma janela não deve ser bloqueado pelo cooldown do host anterior
    filter_guard::enforce_browser_guard_with(
        FilterService::Instagram,
        "instagram.com",
        Some("0xFG4_DEDUPE"),
        &|addr, target_url| {
            navigated
                .borrow_mut()
                .push((addr.to_string(), target_url.to_string()));
            true
        },
        &|_| false,
        &|_| {},
        &|_, _, _| {},
    );
    assert_eq!(navigated.borrow().len(), 2);
}

#[test]
fn case_14_fg6_site_guard_never_publishes_fullscreen_or_closes_window_and_minimizes_only_on_nav_failure() {
    // 1. Navegação para /blocked deu certo -> não fecha aba/janela, não minimiza, não publica tela cheia
    let navigated = std::cell::RefCell::new(Vec::<(String, String)>::new());
    let closed = std::cell::RefCell::new(0usize);
    let minimized = std::cell::RefCell::new(0usize);
    let published = std::cell::RefCell::new(0usize);
    filter_guard::enforce_browser_guard_with(
        FilterService::YouTube,
        "youtube.com",
        Some("0xFG6_OK"),
        &|addr, url| {
            navigated.borrow_mut().push((addr.to_string(), url.to_string()));
            true
        },
        &|_| {
            *closed.borrow_mut() += 1;
            true
        },
        &|_| {
            *minimized.borrow_mut() += 1;
        },
        &|_, _, _| {
            *published.borrow_mut() += 1;
        },
    );
    assert_eq!(navigated.borrow().len(), 1);
    assert!(navigated.borrow()[0].1.contains("/blocked?entity=filter_guard"));
    assert_eq!(*closed.borrow(), 0, "FG-6: navegação bem-sucedida não pode fechar aba/janela");
    assert_eq!(*minimized.borrow(), 0, "FG-6: navegação bem-sucedida não pode minimizar janela");
    assert_eq!(*published.borrow(), 0, "FG-6: guarda de site não pode publicar tela cheia");

    // 2. Navegação para /blocked falhou -> fallback minimiza janela, NUNCA fecha aba/janela e NUNCA publica tela cheia
    let closed_fail = std::cell::RefCell::new(0usize);
    let minimized_fail = std::cell::RefCell::new(Vec::<String>::new());
    let published_fail = std::cell::RefCell::new(0usize);
    filter_guard::enforce_browser_guard_with(
        FilterService::YouTube,
        "youtube.com",
        Some("0xFG6_FAIL"),
        &|_, _| false,
        &|_| {
            *closed_fail.borrow_mut() += 1;
            true
        },
        &|addr| {
            minimized_fail.borrow_mut().push(addr.to_string());
        },
        &|_, _, _| {
            *published_fail.borrow_mut() += 1;
        },
    );
    assert_eq!(
        *published_fail.borrow(),
        0,
        "FG-6: falha na navegação da guarda de site NÃO deve publicar bloqueio de tela cheia"
    );
    assert_eq!(
        *closed_fail.borrow(),
        0,
        "FG-6: falha na navegação da guarda de site NÃO deve fechar aba (Ctrl+W fecha janela de 1 aba)"
    );
    assert_eq!(
        *minimized_fail.borrow(),
        vec!["0xFG6_FAIL".to_string()],
        "FG-6: fallback ao falhar navegação da guarda deve apenas minimizar a janela"
    );

    // 3. Sem endereço de janela -> não fecha, não minimiza, não publica tela cheia
    let closed_none = std::cell::RefCell::new(0usize);
    let minimized_none = std::cell::RefCell::new(0usize);
    let published_none = std::cell::RefCell::new(0usize);
    filter_guard::enforce_browser_guard_with(
        FilterService::YouTube,
        "youtube.com",
        None,
        &|_, _| false,
        &|_| {
            *closed_none.borrow_mut() += 1;
            true
        },
        &|_| {
            *minimized_none.borrow_mut() += 1;
        },
        &|_, _, _| {
            *published_none.borrow_mut() += 1;
        },
    );
    assert_eq!(*closed_none.borrow(), 0);
    assert_eq!(*minimized_none.borrow(), 0);
    assert_eq!(
        *published_none.borrow(),
        0,
        "FG-6: guarda de site sem endereço de janela NÃO deve publicar bloqueio de tela cheia"
    );
}

#[test]
fn case_15_fg6_native_app_guard_still_publishes_fullscreen_block_regression() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp_dir = std::env::temp_dir().join(format!(
        "chronos_fg6_native_alert_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(&temp_dir).unwrap();
    let prev_home = std::env::var_os("HOME");
    let prev_dir = rust_lib_chronos_app::profile::data_dir();
    std::env::set_var("HOME", &temp_dir);
    rust_lib_chronos_app::profile::set_app_data_dir(temp_dir.to_str().unwrap());
    std::fs::create_dir_all(rust_lib_chronos_app::profile::data_dir()).unwrap();

    let mut f = all_filters_off();
    f.yt_block_shorts = true;

    // FG-9: app nativo no Windows (desktop) agora retorna Allow e NÃO publica screen_alert.json.
    let win_action = filter_guard::decide(
        Some(&f),
        GuardSurface::NativeApp {
            app_id: "applicationframehost",
            window_title: "YouTube",
        },
        &[],
        PlatformKind::Windows,
    );
    assert_eq!(win_action, GuardAction::Allow);
    assert!(
        !rust_lib_chronos_app::screen_guard::alert_path().exists(),
        "FG-9: app nativo no Windows não deve gravar screen_alert.json"
    );

    // Regressão Android: app nativo continua retornando BlockNativeApp.
    let android_action = filter_guard::decide(
        Some(&f),
        GuardSurface::NativeApp {
            app_id: "com.google.android.youtube",
            window_title: "YouTube",
        },
        &[],
        PlatformKind::Android,
    );
    assert_eq!(
        android_action,
        GuardAction::BlockNativeApp {
            service: FilterService::YouTube,
            reason: REASON_FILTER_UNSUPPORTED,
        }
    );

    match prev_home {
        Some(v) => std::env::set_var("HOME", v),
        None => std::env::remove_var("HOME"),
    }
    rust_lib_chronos_app::profile::set_app_data_dir(prev_dir.to_str().unwrap());
    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn case_16_fg7_desktop_guard_windows_and_linux_never_mention_navegador_focado() {
    let mut f = all_filters_off();
    f.yt_block_shorts = true;
    f.ig_block_reels = true;
    f.tt_block_feed = true;
    f.rd_block_feed = true;
    f.tw_block_feed = true;
    f.li_block_feed = true;

    let services = [
        (FilterService::YouTube, "youtube.com"),
        (FilterService::Instagram, "instagram.com"),
        (FilterService::TikTok, "tiktok.com"),
        (FilterService::Reddit, "reddit.com"),
        (FilterService::X, "x.com"),
        (FilterService::LinkedIn, "linkedin.com"),
    ];

    for platform in [PlatformKind::Windows, PlatformKind::Linux] {
        for (svc, host) in services {
            let block_url = filter_guard::blocked_url_for_guard(svc, host);
            let lower_url = block_url.to_lowercase();
            assert!(
                !lower_url.contains("navegador focado") && !lower_url.contains("focused browser"),
                "FG-7: URL de bloqueio ({platform:?}) não deve citar 'Navegador focado': {block_url}"
            );

            // FG-9: no desktop a decisão da guarda é sempre Allow.
            let action = filter_guard::decide(
                Some(&f),
                GuardSurface::NativeApp {
                    app_id: "applicationframehost",
                    window_title: svc.display_name(),
                },
                &[],
                platform,
            );
            assert_eq!(action, GuardAction::Allow);
        }
    }
}

#[test]
fn case_17_fg9_desktop_browsers_without_extension_and_native_apps_always_allow() {
    let mut f = all_filters_off();
    f.yt_block_shorts = true;
    f.ig_block_reels = true;
    f.tt_block_feed = true;
    f.li_block_feed = true;
    f.tw_block_feed = true;
    f.rd_block_feed = true;

    for platform in [PlatformKind::Windows, PlatformKind::Linux] {
        for browser_family in [Some("chrome"), Some("firefox"), Some("edge"), None] {
            for url in [
                "https://www.youtube.com/shorts/abc",
                "https://www.instagram.com/reels/",
                "https://www.tiktok.com/foryou",
                "https://www.linkedin.com/feed/",
                "https://x.com/home",
                "https://www.reddit.com/",
            ] {
                assert_eq!(
                    filter_guard::decide(
                        Some(&f),
                        GuardSurface::Browser {
                            browser_family,
                            host_or_url: url,
                        },
                        &[],
                        platform,
                    ),
                    GuardAction::Allow,
                    "FG-9: desktop ({platform:?}, {browser_family:?}) deve permitir {url} sem extensão"
                );
            }
        }
    }

    for (app_id, title) in [
        ("tiktok", "TikTok"),
        ("applicationframehost", "TikTok"),
        ("applicationframehost", "YouTube"),
        ("youtube", "YouTube"),
        ("instagram", "Instagram"),
        ("reddit", "Reddit"),
        ("linkedin", "LinkedIn"),
        ("twitter", "X"),
    ] {
        assert_eq!(
            filter_guard::decide(
                Some(&f),
                GuardSurface::NativeApp {
                    app_id,
                    window_title: title,
                },
                &[],
                PlatformKind::Windows,
            ),
            GuardAction::Allow,
            "FG-9: app nativo no Windows ({app_id}/{title}) deve ser Allow"
        );
    }
}

#[test]
fn case_18_fg9_android_guard_and_desktop_normal_site_rule_regressions() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db_file = init_temp_db("case18_fg9");

    let mut f = all_filters_off();
    f.yt_block_shorts = true;
    f.tt_block_feed = true;

    // Regressão Android: app nativo e navegador sem extensão continuam bloqueando
    assert_eq!(
        filter_guard::decide(
            Some(&f),
            GuardSurface::NativeApp {
                app_id: "com.google.android.youtube",
                window_title: "YouTube",
            },
            &[],
            PlatformKind::Android,
        ),
        GuardAction::BlockNativeApp {
            service: FilterService::YouTube,
            reason: REASON_FILTER_UNSUPPORTED,
        }
    );
    assert_eq!(
        filter_guard::decide(
            Some(&f),
            GuardSurface::NativeApp {
                app_id: "com.zhiliaoapp.musically",
                window_title: "TikTok",
            },
            &[],
            PlatformKind::Android,
        ),
        GuardAction::BlockNativeApp {
            service: FilterService::TikTok,
            reason: REASON_FILTER_UNSUPPORTED,
        }
    );
    assert_eq!(
        filter_guard::decide(
            Some(&f),
            GuardSurface::Browser {
                browser_family: Some("chrome"),
                host_or_url: "https://www.youtube.com/shorts/123",
            },
            &[],
            PlatformKind::Android,
        ),
        GuardAction::RedirectBrowserToBlocked {
            service: FilterService::YouTube,
            host: "youtube.com".to_string(),
            reason: REASON_FILTER_UNSUPPORTED,
        }
    );
    assert_eq!(
        filter_guard::decide(
            Some(&f),
            GuardSurface::ChronosFocusedBrowser {
                host_or_url: "https://m.youtube.com/",
            },
            &[],
            PlatformKind::Android,
        ),
        GuardAction::Allow
    );

    // Regressão regra comum de site no desktop continua bloqueando normalmente
    rust_lib_chronos_app::engine::save_rule(
        "fg9_site_rule",
        "YouTube",
        0,
        "SELF_CONTROL",
        "SITE",
        "youtube.com",
        None,
        None,
    )
    .unwrap();
    let fg = rust_lib_chronos_app::engine::evaluate_foreground("www.youtube.com", 1_700_000_000);
    assert!(fg.is_blocked, "FG-9: regra comum de site no desktop deve continuar bloqueando");

    let _ = std::fs::remove_file(db_file);
}

#[test]
fn case_19_fg9_stale_filter_guard_screen_alert_is_ignored_and_cleaned_on_desktop() {
    let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp_dir = std::env::temp_dir().join(format!(
        "chronos_fg9_stale_alert_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(&temp_dir).unwrap();
    let prev_home = std::env::var_os("HOME");
    let prev_dir = rust_lib_chronos_app::profile::data_dir();
    std::env::set_var("HOME", &temp_dir);
    rust_lib_chronos_app::profile::set_app_data_dir(temp_dir.to_str().unwrap());
    std::fs::create_dir_all(rust_lib_chronos_app::profile::data_dir()).unwrap();

    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;

    for (seq, kind) in [(7_i64, "filter_guard"), (8_i64, "filter_guard_site")] {
        let stale = serde_json::json!({
            "seq": seq,
            "at_ms": now_ms,
            "kind": kind,
            "name": "YouTube",
            "reason": REASON_FILTER_UNSUPPORTED,
            "address": "",
            "entity_id": "youtube",
            "breath_seconds": 0,
        });
        std::fs::write(
            rust_lib_chronos_app::screen_guard::alert_path(),
            stale.to_string(),
        )
        .unwrap();

        let dto = rust_lib_chronos_app::api::adult::get_screen_alert();
        assert_eq!(dto.seq, 0, "FG-9: alerta antigo {kind} deve ser ignorado (seq=0)");
        assert!(dto.kind.is_empty(), "FG-9: alerta antigo {kind} deve retornar kind vazio");

        let cleaned_raw = std::fs::read_to_string(rust_lib_chronos_app::screen_guard::alert_path())
            .expect("screen_alert.json deve continuar existindo com seq preservado");
        let cleaned: serde_json::Value = serde_json::from_str(&cleaned_raw).unwrap();
        assert_eq!(cleaned["kind"], "", "FG-9: arquivo screen_alert.json deve ser limpo para {kind}");
        assert_eq!(cleaned["seq"], seq, "FG-9: seq deve ser preservado ao limpar {kind}");
    }

    // Regressão: alerta comum ("app") continua sendo retornado normalmente com seq incrementado
    rust_lib_chronos_app::screen_guard::publish_app_block("Steam", "quota", "steam_rule");
    let app_dto = rust_lib_chronos_app::api::adult::get_screen_alert();
    assert_eq!(app_dto.seq, 9);
    assert_eq!(app_dto.kind, "app");
    assert_eq!(app_dto.name, "Steam");

    match prev_home {
        Some(v) => std::env::set_var("HOME", v),
        None => std::env::remove_var("HOME"),
    }
    rust_lib_chronos_app::profile::set_app_data_dir(prev_dir.to_str().unwrap());
    let _ = std::fs::remove_dir_all(&temp_dir);
}
