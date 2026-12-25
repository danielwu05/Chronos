//! Testes ADVERSARIAIS, parte 3 (TESTES-ADV-3) — itens 🤖 de `docs/triagem-release.md`.
//! Vermelho = bug real. Conserte o app, não o teste.
//! Itens: T-5, PB-2, S31-7, S31-8, S31-9, S4-9, S4-12, S4-15, S4-16, V-4, CA-15, EC-M5 (Rust), EC-E1 (Rust).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Barrier};
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use rusqlite::Connection;

use crate::sync::cloud::account::CloudAccount;
use crate::sync::cloud::{apply_guardian_account_update, publish_account_update, ACCOUNT_REV_APPLIED_KEY};
use crate::sync::guardian::{list_alerts, local_day_start, mark_alerts_seen, take_notifications, weekly_report};
use crate::sync::journal::{JournalPayload, GENESIS_PREV_HASH};
use crate::sync::keys::DeviceKeys;
use crate::sync::merge::{
    append_local_entry, apply_remote_batch, collect_usage_spans_in_window, export_local_batch,
    list_paired_devices, register_paired_device, union_duration_in_window,
};
use crate::sync::net::{pair_with_child_over_tcp, run_sync_server, unpair_device_over_tcp, SyncContext, SyncDb};
use crate::sync::pairing::start_pairing_session;
use crate::sync::{RuleSnapshot, SyncBatch};

static SEQ: AtomicU64 = AtomicU64::new(1);

fn init_temp_db(tag: &str) -> PathBuf {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let db_file = std::env::temp_dir().join(format!("chronos_adv3_{tag}_{nanos}_{n}.db"));
    let _ = std::fs::remove_file(&db_file);
    crate::db::init_db(db_file.to_str().unwrap()).unwrap();
    db_file
}

fn open_sync_db(tag: &str, device_id: &str, mode: &str, role: &str) -> (Connection, PathBuf) {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "chronos_adv3_sync_{tag}_{}_{n}.sqlite",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    let conn = Connection::open(&path).unwrap();
    crate::db::init_schema_on_conn(&conn).unwrap();
    for (k, v) in [
        ("device_id", device_id),
        ("app_mode", mode),
        ("device_role", role),
        ("is_paired", if mode == "PARENTAL" { "true" } else { "false" }),
    ] {
        conn.execute(
            "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, 1000)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [k, v],
        )
        .unwrap();
    }
    (conn, path)
}

fn set_cfg(conn: &Connection, key: &str, value: &str) {
    conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, 1000)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [key, value],
    )
    .unwrap();
}

struct TempDirGuard(PathBuf);
impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "chronos_adv3_dir_{prefix}_{}_{n}",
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

struct LockedTzGuard;
impl LockedTzGuard {
    fn set_global(iana: &str) -> Self {
        let conn = crate::db::get_conn().lock();
        set_cfg(&conn, crate::locked_tz::CONFIG_KEY, iana);
        drop(conn);
        crate::locked_tz::set_cache_for_test(jiff::tz::TimeZone::get(iana).unwrap());
        LockedTzGuard
    }
}
impl Drop for LockedTzGuard {
    fn drop(&mut self) {
        crate::locked_tz::invalidate_cache();
    }
}

fn parental_site_rule(entity_id: &str, name: &str, quota: i64, updated_at: i64) -> RuleSnapshot {
    RuleSnapshot {
        entity_id: entity_id.to_string(),
        display_name: name.to_string(),
        daily_quota_seconds: quota,
        is_blocked_completely: false,
        mode: "PARENTAL".to_string(),
        ratchet_locked_until_utc: None,
        updated_at_utc: updated_at,
        target_type: "SITE".to_string(),
        pattern: Some(format!("{entity_id}.example")),
        weekend_quota_seconds: None,
        schedule_json: None,
        reason: None,
        icon: None,
        device_scope: None,
        scope_seen: BTreeMap::new(),
    }
}

// ───────────────────────────── T-5 ─────────────────────────────

/// T-5: Uso atravessando a meia-noite local em A enquanto B está offline.
/// Dia 1 (23:40..00:00 local -03:00 = 1200 s) + Dia 2 (00:00..00:15 local = 900 s).
/// Ao sincronizar com B (2× seguidas), cada dia em B recebe só a sua parte (1200 s e 900 s),
/// sem dobrar nem jogar o uso de ontem no dia de hoje.
#[test]
fn adv3_t5_usage_crossing_midnight_while_peer_offline_splits_by_day_and_syncs() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db_a_path = init_temp_db("t5_a");

    // 2026-12-10 00:00 America/Sao_Paulo (-03:00) = 2026-12-10 03:00:00 UTC.
    let _tz = LockedTzGuard::set_global("America/Sao_Paulo");
    let (d1_start, d1_end, _) = {
        let conn = crate::db::get_conn().lock();
        crate::locked_tz::day_bounds_and_date_for_conn(&conn, 1_796_900_000)
    };
    let midnight = d1_end; // 2026-12-11 00:00 -03:00

    crate::engine::save_rule("yt", "YouTube", 1800, "SELF_CONTROL", "SITE", "youtube.com", None, None).unwrap();

    // A usa de 23:40 do dia 1 até 00:15 do dia 2 (2100 s cruzando a meia-noite).
    {
        let _c = ClockAt::set(midnight + 1000);
        assert!(crate::engine::record_usage_interval("youtube.com", midnight - 1200, midnight + 900));
    }

    // Confere no próprio A: dia 2 tem 900 s restantes (1800 - 900), não 0!
    {
        let _c = ClockAt::set(midnight + 901);
        let st = crate::engine::get_all_site_rules_status()
            .into_iter()
            .find(|s| s.entity_id == "yt")
            .unwrap();
        assert_eq!(st.consumed_seconds, 900, "dia 2 em A deve ter apenas 900 s");
        assert!(!st.is_blocked, "dia 2 não pode bloquear usando os 1200 s de ontem");
        assert_eq!(st.remaining_seconds, 900);
    }

    // Exporta os lotes de A e aplica no banco offline B (que ficou offline até o dia 2).
    let dev_a_id = {
        let conn = crate::db::get_conn().lock();
        crate::sync::merge::local_device_id_from_conn(&conn)
    };
    let ka = DeviceKeys::generate().unwrap();
    {
        let conn = crate::db::get_conn().lock();
        crate::sync::merge::capture_local_outbox(&conn, &ka, &dev_a_id, midnight + 1000).unwrap();
    }
    let batch = {
        let conn = crate::db::get_conn().lock();
        export_local_batch(&conn, &dev_a_id, 1, 1).unwrap().unwrap()
    };

    let (conn_b, db_b_path) = open_sync_db("t5_b", "DEV-B", "SELF_CONTROL", "NONE");
    set_cfg(&conn_b, crate::locked_tz::CONFIG_KEY, "America/Sao_Paulo");
    register_paired_device(&conn_b, &dev_a_id, "A", "PEER", &ka.public_keys(), d1_start).unwrap();

    apply_remote_batch(&conn_b, &batch, midnight + 3600).unwrap();
    // Reaplicar o mesmo lote não pode dobrar.
    let _ = apply_remote_batch(&conn_b, &batch, midnight + 3601);

    let spans_d1 = collect_usage_spans_in_window(&conn_b, Some("yt"), d1_start, midnight).unwrap();
    let iv_d1: Vec<(i64, i64)> = spans_d1.iter().map(|s| (s.started_at_utc, s.ended_at_utc)).collect();
    assert_eq!(union_duration_in_window(&iv_d1, d1_start, midnight), 1200, "dia 1 em B = 1200 s");

    let spans_d2 = collect_usage_spans_in_window(&conn_b, Some("yt"), midnight, midnight + 86_400).unwrap();
    let iv_d2: Vec<(i64, i64)> = spans_d2.iter().map(|s| (s.started_at_utc, s.ended_at_utc)).collect();
    assert_eq!(union_duration_in_window(&iv_d2, midnight, midnight + 86_400), 900, "dia 2 em B = 900 s");

    drop(conn_b);
    let _ = std::fs::remove_file(db_a_path);
    let _ = std::fs::remove_file(db_b_path);
}

// ───────────────────────────── PB-2 ─────────────────────────────

/// PB-2: Filho sem rede por 24 h mantém bloqueio (cota + bloqueio total) nos 2 dias
/// e ao voltar envia o uso acumulado ao responsável sem perda nem duplicação.
#[test]
fn adv3_pb2_child_offline_24h_keeps_blocking_and_syncs_usage_to_parent() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db_c_path = init_temp_db("pb2_c");
    let _tz = LockedTzGuard::set_global("UTC");

    let day1: i64 = 1_797_033_600; // 2026-12-12 00:00:00 UTC
    let day2: i64 = day1 + 86_400;

    let parent_keys = DeviceKeys::generate().unwrap();
    let child_keys = DeviceKeys::generate().unwrap();
    {
        let conn = crate::db::get_conn().lock();
        set_cfg(&conn, "device_id", "DEV-CHILD");
        set_cfg(&conn, "app_mode", "PARENTAL");
        set_cfg(&conn, "device_role", "CHILD");
        set_cfg(&conn, "is_paired", "true");
        set_cfg(&conn, "anti_cheat_mode", "CHALLENGE");
        register_paired_device(&conn, "DEV-PARENT", "Pai", "PARENT", &parent_keys.public_keys(), day1)
            .unwrap();
    }

    // Pai envia regra com cota 600 s e outra de bloqueio total antes do filho ficar offline.
    let mut r_total = parental_site_rule("total_blk", "Total", 0, day1 + 1);
    r_total.is_blocked_completely = true;
    let e1 = JournalPayload::RuleUpsert {
        rule: parental_site_rule("yt", "YouTube", 600, day1 + 1),
    };
    let e2 = JournalPayload::RuleUpsert { rule: r_total };
    let je1 = crate::sync::JournalEntry::sign(&parent_keys, "DEV-PARENT", 1, GENESIS_PREV_HASH, day1 + 1, false, e1).unwrap();
    let je2 = crate::sync::JournalEntry::sign(&parent_keys, "DEV-PARENT", 2, je1.entry_hash().unwrap(), day1 + 2, false, e2).unwrap();
    let init_batch = SyncBatch::new("DEV-PARENT", 1, vec![je1, je2]).unwrap();
    {
        let conn = crate::db::get_conn().lock();
        apply_remote_batch(&conn, &init_batch, day1 + 5).unwrap();
    }

    // Dia 1 (offline): filho consome toda a cota (600 s) -> bloqueia mesmo sem rede.
    {
        let _c = ClockAt::set(day1 + 700);
        assert!(crate::engine::record_usage_interval("yt.example", day1 + 100, day1 + 700));
        let statuses = crate::engine::get_all_site_rules_status();
        let yt = statuses.iter().find(|s| s.entity_id == "yt").unwrap();
        let tot = statuses.iter().find(|s| s.entity_id == "total_blk").unwrap();
        assert!(yt.is_blocked && yt.remaining_seconds == 0, "dia 1 offline deve bloquear ao esgotar");
        assert!(tot.is_blocked, "bloqueio total deve seguir bloqueado offline");
    }

    // Dia 2 (+24 h, ainda offline): bloqueio total segue ativo; cota diária usada até esgotar bloqueia de novo.
    {
        let _c = ClockAt::set(day2 + 800);
        let tot_d2 = crate::engine::get_all_site_rules_status()
            .into_iter()
            .find(|s| s.entity_id == "total_blk")
            .unwrap();
        assert!(tot_d2.is_blocked, "24 h depois offline, bloqueio total continua bloqueado");

        assert!(crate::engine::record_usage_interval("yt.example", day2 + 100, day2 + 700));
        let yt_d2 = crate::engine::get_all_site_rules_status()
            .into_iter()
            .find(|s| s.entity_id == "yt")
            .unwrap();
        assert!(yt_d2.is_blocked && yt_d2.remaining_seconds == 0, "dia 2 offline bloqueia ao atingir cota");
    }

    // Volta à rede depois de > 24 h: envia os intervalos para o pai.
    let child_batch = {
        let conn = crate::db::get_conn().lock();
        crate::sync::merge::capture_local_outbox(&conn, &child_keys, "DEV-CHILD", day2 + 900).unwrap();
        export_local_batch(&conn, "DEV-CHILD", 1, 1).unwrap().unwrap()
    };
    let (parent_conn, db_p_path) = open_sync_db("pb2_p", "DEV-PARENT", "PARENTAL", "PARENT");
    register_paired_device(&parent_conn, "DEV-CHILD", "Filho", "CHILD", &child_keys.public_keys(), day1)
        .unwrap();
    parent_conn
        .execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern)
             VALUES ('yt', 'YouTube', 600, 'PARENTAL', ?1, 'SITE', 'yt.example')",
            [day1],
        )
        .unwrap();
    apply_remote_batch(&parent_conn, &child_batch, day2 + 901).unwrap();
    let _ = apply_remote_batch(&parent_conn, &child_batch, day2 + 902);

    let total_at_parent: i64 = parent_conn
        .query_row(
            "SELECT COALESCE(SUM(ended_at_utc - started_at_utc), 0) FROM usage_intervals WHERE entity_id = 'yt'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(total_at_parent, 1200, "uso offline dos 2 dias (600+600) deve chegar inteiro ao pai");

    drop(parent_conn);
    let _ = std::fs::remove_file(db_c_path);
    let _ = std::fs::remove_file(db_p_path);
}

// ───────────────────────────── S31-7 / S31-8 / S31-9 ─────────────────────────────

/// S31-7: 2 pais (L + W) conectam/trocam conta sequencialmente para 1 filho.
/// Filho fica sempre com a revisão mais recente (Drive), mesmo se lotes chegarem fora de ordem,
/// e regras dos dois pais continuam sendo aplicadas.
#[cfg(target_os = "linux")]
#[test]
fn adv3_s31_7_two_parents_switch_cloud_account_sequentially_for_one_child() {
    use crate::sync::cloud::account::load_privileged_account;
    use crate::sync::cloud::guard_ipc::{start_linux_test_guard_server, TestGuardScope};
    let p_l_keys = DeviceKeys::generate().unwrap();
    let p_w_keys = DeviceKeys::generate().unwrap();
    let child_keys = DeviceKeys::generate().unwrap();

    let (p_l, p_l_path) = open_sync_db("s317_pl", "DEV-PL", "PARENTAL", "PARENT");
    let (p_w, p_w_path) = open_sync_db("s317_pw", "DEV-PW", "PARENTAL", "PARENT");
    let (child, child_path) = open_sync_db("s317_c", "DEV-C", "PARENTAL", "CHILD");

    set_cfg(&child, ACCOUNT_REV_APPLIED_KEY, "1000");
    register_paired_device(&child, "DEV-PL", "Pai L", "PARENT", &p_l_keys.public_keys(), 1000).unwrap();
    register_paired_device(&child, "DEV-PW", "Pai W", "PARENT", &p_w_keys.public_keys(), 1000).unwrap();
    register_paired_device(&p_l, "DEV-C", "Filho", "CHILD", &child_keys.public_keys(), 1000).unwrap();
    register_paired_device(&p_w, "DEV-C", "Filho", "CHILD", &child_keys.public_keys(), 1000).unwrap();

    let gk_dir = TempDirGuard::new("s317_gk");
    let child_gk = gk_dir.path("group_key.json");
    let srv_dir = TempDirGuard::new("s317_srv");
    let srv = start_linux_test_guard_server(srv_dir.0.clone(), "child", child_path.clone());
    let _scope = TestGuardScope::install(srv.client());

    // Pai L conecta WebDAV em t=2000 + cria regra `rule_l`.
    let webdav = CloudAccount::webdav("https://dav.exemplo/dav", "pai-l", "pw-l");
    assert!(publish_account_update(&p_l, &p_l_keys, Some(&webdav), 2000).unwrap());
    append_local_entry(
        &p_l,
        &p_l_keys,
        "DEV-PL",
        2001,
        false,
        JournalPayload::RuleUpsert {
            rule: parental_site_rule("rule_l", "Site L", 600, 2001),
        },
    )
    .unwrap();

    // Pai W conecta Drive em t=3000 + cria regra `rule_w`.
    let mut gdrive = CloudAccount::webdav("https://drive.exemplo", "pai-w", "tok");
    gdrive.provider = "gdrive".to_string();
    assert!(publish_account_update(&p_w, &p_w_keys, Some(&gdrive), 3000).unwrap());
    append_local_entry(
        &p_w,
        &p_w_keys,
        "DEV-PW",
        3001,
        false,
        JournalPayload::RuleUpsert {
            rule: parental_site_rule("rule_w", "Site W", 900, 3001),
        },
    )
    .unwrap();

    // Ordem 1: Pai L chega primeiro, depois Pai W.
    let b_l = export_local_batch(&p_l, "DEV-PL", 1, 1).unwrap().unwrap();
    let b_w = export_local_batch(&p_w, "DEV-PW", 1, 1).unwrap().unwrap();
    apply_remote_batch(&child, &b_l, 3100).unwrap();
    assert!(apply_guardian_account_update(&child, &child_gk, 3100).unwrap());
    assert_eq!(load_privileged_account(&srv.cloud_account_file()).unwrap(), Some(webdav));

    apply_remote_batch(&child, &b_w, 3200).unwrap();
    assert!(apply_guardian_account_update(&child, &child_gk, 3200).unwrap());
    assert_eq!(
        load_privileged_account(&srv.cloud_account_file()).unwrap(),
        Some(gdrive.clone()),
        "filho deve ficar com a conta mais recente (Pai W)"
    );

    // Ordem invertida: reaplicar lote de Pai L não pode reverter para WebDAV, e as 2 regras existem.
    let _ = apply_remote_batch(&child, &b_l, 3300);
    assert!(!apply_guardian_account_update(&child, &child_gk, 3300).unwrap());
    assert_eq!(load_privileged_account(&srv.cloud_account_file()).unwrap(), Some(gdrive));

    let rule_count: i64 = child
        .query_row("SELECT COUNT(*) FROM rules WHERE entity_id IN ('rule_l', 'rule_w')", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rule_count, 2, "regras dos dois pais devem chegar ao filho");

    drop(p_l);
    drop(p_w);
    drop(child);
    for p in [p_l_path, p_w_path, child_path] {
        let _ = std::fs::remove_file(p);
    }
}

/// S31-8: Pai com conta A pareia -> desparear -> pai conecta B -> re-parear:
/// filho fica com B e não volta para A por causa do histórico antigo.
#[cfg(target_os = "linux")]
#[test]
fn adv3_s31_8_repair_after_account_switch_keeps_new_account_b() {
    use crate::sync::cloud::account::load_privileged_account;
    use crate::sync::cloud::guard_ipc::{start_linux_test_guard_server, TestGuardScope};
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (parent_db_raw, parent_path) = open_sync_db("s318_p", "DEV-PAI", "PARENTAL", "PARENT");
    let (child_db_raw, child_path) = open_sync_db("s318_c", "DEV-FILHO", "PARENTAL", "CHILD");
    let parent_db = Arc::new(Mutex::new(parent_db_raw));
    let child_db = Arc::new(Mutex::new(child_db_raw));

    let parent_keys = DeviceKeys::generate().unwrap();
    let child_keys = DeviceKeys::generate().unwrap();
    let parent_gk_dir = TempDirGuard::new("s318_pgk");
    let child_gk_dir = TempDirGuard::new("s318_cgk");
    let parent_gk = parent_gk_dir.path("group_key.json");
    let child_gk = child_gk_dir.path("group_key.json");

    let srv_dir = TempDirGuard::new("s318_srv");
    let srv = start_linux_test_guard_server(srv_dir.0.clone(), "child", child_path.clone());
    let _scope = TestGuardScope::install(srv.client());

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (pl, pp, cl, cp) = rt.block_on(async {
        let pl = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let pp = pl.local_addr().unwrap().port();
        let cl = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let cp = cl.local_addr().unwrap().port();
        (pl, pp, cl, cp)
    });

    let parent_ctx = Arc::new(SyncContext {
        db: SyncDb::Isolated(Arc::clone(&parent_db)),
        keys: parent_keys.clone(),
        live_keys: None,
        group_key_path: parent_gk.clone(),
        listen_port: pp,
        on_remote_change: None,
    });
    let child_ctx = Arc::new(SyncContext {
        db: SyncDb::Isolated(Arc::clone(&child_db)),
        keys: child_keys.clone(),
        live_keys: None,
        group_key_path: child_gk.clone(),
        listen_port: cp,
        on_remote_change: None,
    });
    let stop = Arc::new(AtomicBool::new(false));
    let _hp = rt.spawn(run_sync_server(pl, Arc::clone(&parent_ctx), Arc::clone(&stop)));
    let _hc = rt.spawn(run_sync_server(cl, Arc::clone(&child_ctx), Arc::clone(&stop)));

    let now = 2_000_200_000i64;
    let child_addr = format!("127.0.0.1:{cp}");

    // 1. Pai tem conta A, pareia com filho e também publica atualização de conta A no diário.
    let acc_a = CloudAccount::webdav("https://conta-a.exemplo/dav", "pai", "pw-a");
    {
        let _c = ClockAt::set(now);
        crate::sync::cloud::save_cloud_account_for_mode(&parent_db.lock(), &parent_gk, &acc_a, now).unwrap();

        let sess1 = start_pairing_session(&child_db.lock(), &child_keys, std::slice::from_ref(&child_addr), now).unwrap();
        rt.block_on(pair_with_child_over_tcp(&parent_ctx, &sess1.qr_payload, None, "SenhaPai123", now))
            .unwrap();
        assert_eq!(load_privileged_account(&srv.cloud_account_file()).unwrap(), Some(acc_a.clone()));
    }
    {
        let _c = ClockAt::set(now + 10);
        publish_account_update(&parent_db.lock(), &parent_keys, Some(&acc_a), now + 10).unwrap();
    }

    // 2. Despareia pelo pai -> pai troca para conta B -> re-pareia com o mesmo filho.
    {
        let _c = ClockAt::set(now + 20);
        rt.block_on(unpair_device_over_tcp(&parent_ctx, "DEV-FILHO", Some("SenhaPai123"), now + 20)).unwrap();
    }
    let acc_b = CloudAccount::webdav("https://conta-b.exemplo/dav", "pai", "pw-b");
    {
        let _c = ClockAt::set(now + 30);
        crate::sync::cloud::save_cloud_account_for_mode(&parent_db.lock(), &parent_gk, &acc_b, now + 30).unwrap();
    }
    {
        let _c = ClockAt::set(now + 40);
        let sess2 = start_pairing_session(&child_db.lock(), &child_keys, std::slice::from_ref(&child_addr), now + 40).unwrap();
        rt.block_on(pair_with_child_over_tcp(&parent_ctx, &sess2.qr_payload, None, "SenhaPai123", now + 40))
            .unwrap();
    }

    // Sincroniza histórico do pai após re-pareamento e aplica atualizações no filho.
    {
        let _c = ClockAt::set(now + 50);
        let _ = rt.block_on(crate::sync::net::sync_with_peer_over_tcp(
            &parent_ctx,
            "DEV-FILHO",
            &child_addr,
            now + 50,
        ));
        let _ = apply_guardian_account_update(&child_db.lock(), &child_gk, now + 51).unwrap();
    }

    assert_eq!(
        load_privileged_account(&srv.cloud_account_file()).unwrap(),
        Some(acc_b),
        "S31-8: após re-pareamento filho deve ficar com conta B e não voltar para conta A"
    );

    stop.store(true, Ordering::SeqCst);
    let _ = std::fs::remove_file(parent_path);
    let _ = std::fs::remove_file(child_path);
}

/// S31-9: Filho com relógio 10 min adiantado ao parear; pai troca de conta logo após parear.
/// Hoje `ACCOUNT_REV_APPLIED_KEY` grava o relógio do filho (t+600), então a troca do pai (t+60)
/// é ignorada silenciosamente (bug/limitação conhecida).
#[cfg(target_os = "linux")]
#[test]
fn adv3_s31_9_child_clock_10min_ahead_accepts_parent_account_switch_right_after_pairing() {
    use crate::sync::cloud::account::load_privileged_account;
    use crate::sync::cloud::guard_ipc::{start_linux_test_guard_server, TestGuardScope};
    let parent_keys = DeviceKeys::generate().unwrap();
    let child_keys = DeviceKeys::generate().unwrap();
    let (parent, p_path) = open_sync_db("s319_p", "DEV-P", "PARENTAL", "PARENT");
    let (child, c_path) = open_sync_db("s319_c", "DEV-C", "PARENTAL", "CHILD");

    let t_parent = 2_000_000_000i64;
    let t_child_ahead = t_parent + 600; // filho 10 min adiantado no momento do pareamento
    set_cfg(&child, ACCOUNT_REV_APPLIED_KEY, &t_child_ahead.to_string());
    register_paired_device(&child, "DEV-P", "Pai", "PARENT", &parent_keys.public_keys(), t_child_ahead).unwrap();
    register_paired_device(&parent, "DEV-C", "Filho", "CHILD", &child_keys.public_keys(), t_parent).unwrap();

    let gk_dir = TempDirGuard::new("s319_gk");
    let child_gk = gk_dir.path("group_key.json");
    let srv_dir = TempDirGuard::new("s319_srv");
    let srv = start_linux_test_guard_server(srv_dir.0.clone(), "child", c_path.clone());
    let _scope = TestGuardScope::install(srv.client());

    // 1 min depois no relógio do pai (t_parent + 60 < t_child_ahead!), pai conecta/troca a conta.
    let new_acc = CloudAccount::webdav("https://nova.exemplo/dav", "pai", "pw");
    assert!(publish_account_update(&parent, &parent_keys, Some(&new_acc), t_parent + 60).unwrap());
    let batch = export_local_batch(&parent, "DEV-P", 1, 1).unwrap().unwrap();
    apply_remote_batch(&child, &batch, t_child_ahead + 60).unwrap();
    let changed = apply_guardian_account_update(&child, &child_gk, t_child_ahead + 60).unwrap();

    assert!(
        changed && load_privileged_account(&srv.cloud_account_file()).unwrap() == Some(new_acc),
        "S31-9: troca de conta do pai logo após o pareamento foi IGNORADA porque o relógio do filho estava 10 min adiantado"
    );

    drop(parent);
    drop(child);
    let _ = std::fs::remove_file(p_path);
    let _ = std::fs::remove_file(c_path);
}

/// S31-9b: Filho com relógio 10 min ATRASADO no pareamento real TCP:
/// - atualização anterior ao re-pareamento (entre t_child e t_parent) é ignorada;
/// - troca de conta logo após o pareamento é aceita mesmo com relógio do filho atrasado.
#[cfg(target_os = "linux")]
#[test]
fn adv3_s31_9b_child_clock_10min_behind_accepts_parent_switch_and_ignores_pre_pairing() {
    use crate::sync::cloud::account::load_privileged_account;
    use crate::sync::cloud::guard_ipc::{start_linux_test_guard_server, TestGuardScope};
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (parent_db_raw, parent_path) = open_sync_db("s319b_p", "DEV-PAI", "PARENTAL", "PARENT");
    let (child_db_raw, child_path) = open_sync_db("s319b_c", "DEV-FILHO", "PARENTAL", "CHILD");
    let parent_db = Arc::new(Mutex::new(parent_db_raw));
    let child_db = Arc::new(Mutex::new(child_db_raw));

    let parent_keys = DeviceKeys::generate().unwrap();
    let child_keys = DeviceKeys::generate().unwrap();
    let parent_gk_dir = TempDirGuard::new("s319b_pgk");
    let child_gk_dir = TempDirGuard::new("s319b_cgk");
    let parent_gk = parent_gk_dir.path("group_key.json");
    let child_gk = child_gk_dir.path("group_key.json");

    let srv_dir = TempDirGuard::new("s319b_srv");
    let srv = start_linux_test_guard_server(srv_dir.0.clone(), "child", child_path.clone());
    let _scope = TestGuardScope::install(srv.client());

    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let (pl, pp, cl, cp) = rt.block_on(async {
        let pl = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let pp = pl.local_addr().unwrap().port();
        let cl = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let cp = cl.local_addr().unwrap().port();
        (pl, pp, cl, cp)
    });

    let parent_ctx = Arc::new(SyncContext {
        db: SyncDb::Isolated(Arc::clone(&parent_db)),
        keys: parent_keys.clone(),
        live_keys: None,
        group_key_path: parent_gk.clone(),
        listen_port: pp,
        on_remote_change: None,
    });
    let child_ctx = Arc::new(SyncContext {
        db: SyncDb::Isolated(Arc::clone(&child_db)),
        keys: child_keys.clone(),
        live_keys: None,
        group_key_path: child_gk.clone(),
        listen_port: cp,
        on_remote_change: None,
    });
    let stop = Arc::new(AtomicBool::new(false));
    let _hp = rt.spawn(run_sync_server(pl, Arc::clone(&parent_ctx), Arc::clone(&stop)));
    let _hc = rt.spawn(run_sync_server(cl, Arc::clone(&child_ctx), Arc::clone(&stop)));

    let t_parent = 2_000_000_000i64;
    let t_child_behind = t_parent - 600;
    let child_addr = format!("127.0.0.1:{cp}");

    // 1. Pai teve conta A antes do re-pareamento, em t_parent - 100 (ainda > t_child_behind!).
    let acc_old = CloudAccount::webdav("https://antiga.exemplo/dav", "pai", "pw-old");
    {
        let _c = ClockAt::set(t_parent - 200);
        crate::sync::cloud::save_cloud_account_for_mode(&parent_db.lock(), &parent_gk, &acc_old, t_parent - 200).unwrap();
        let sess1 = start_pairing_session(&child_db.lock(), &child_keys, std::slice::from_ref(&child_addr), t_child_behind - 200).unwrap();
        let _c2 = ClockAt::set(t_child_behind - 200);
        rt.block_on(pair_with_child_over_tcp(&parent_ctx, &sess1.qr_payload, None, "SenhaPai123", t_parent - 200)).unwrap();
        publish_account_update(&parent_db.lock(), &parent_keys, Some(&acc_old), t_parent - 100).unwrap();
        rt.block_on(unpair_device_over_tcp(&parent_ctx, "DEV-FILHO", Some("SenhaPai123"), t_parent - 50)).unwrap();
    }

    // 2. Pai troca para conta B e re-pareia em t_parent; filho está 10 min atrasado (t_child_behind).
    let acc_b = CloudAccount::webdav("https://atual-b.exemplo/dav", "pai", "pw-b");
    crate::sync::cloud::save_cloud_account_for_mode(&parent_db.lock(), &parent_gk, &acc_b, t_parent - 10).unwrap();
    {
        let _c = ClockAt::set(t_child_behind);
        let sess2 = start_pairing_session(&child_db.lock(), &child_keys, std::slice::from_ref(&child_addr), t_child_behind).unwrap();
        rt.block_on(pair_with_child_over_tcp(&parent_ctx, &sess2.qr_payload, None, "SenhaPai123", t_parent)).unwrap();
    }
    for _ in 0..50 {
        if load_privileged_account(&srv.cloud_account_file()).unwrap() == Some(acc_b.clone()) {
            break;
        }
        rt.block_on(async { tokio::time::sleep(std::time::Duration::from_millis(10)).await });
    }
    assert_eq!(load_privileged_account(&srv.cloud_account_file()).unwrap(), Some(acc_b.clone()));

    // Sincroniza diário antigo (contém acc_old em t_parent - 100 > t_child_behind): NÃO pode voltar para acc_old!
    {
        let _c = ClockAt::set(t_child_behind + 10);
        let _ = rt.block_on(crate::sync::net::sync_with_peer_over_tcp(&parent_ctx, "DEV-FILHO", &child_addr, t_parent + 10));
        let reverted = apply_guardian_account_update(&child_db.lock(), &child_gk, t_child_behind + 10).unwrap();
        assert!(!reverted, "atualização anterior ao re-pareamento não pode sobrescrever conta atual");
        assert_eq!(load_privileged_account(&srv.cloud_account_file()).unwrap(), Some(acc_b));
    }

    // 3. Pai troca para conta C 1 min depois (t_parent + 60); filho com relógio atrasado DEVE aceitar.
    let acc_c = CloudAccount::webdav("https://nova-c.exemplo/dav", "pai", "pw-c");
    {
        let _c = ClockAt::set(t_child_behind + 60);
        assert!(publish_account_update(&parent_db.lock(), &parent_keys, Some(&acc_c), t_parent + 60).unwrap());
        let _ = rt.block_on(crate::sync::net::sync_with_peer_over_tcp(&parent_ctx, "DEV-FILHO", &child_addr, t_parent + 60));
        let _ = apply_guardian_account_update(&child_db.lock(), &child_gk, t_child_behind + 60).unwrap();
        assert_eq!(load_privileged_account(&srv.cloud_account_file()).unwrap(), Some(acc_c));
    }

    stop.store(true, Ordering::SeqCst);
    let _ = std::fs::remove_file(parent_path);
    let _ = std::fs::remove_file(child_path);
}

/// S31-9c: Replay da mesma atualização, revisão antiga após nova, assinatura inválida e não-responsável são ignorados/recusados.
#[cfg(target_os = "linux")]
#[test]
fn adv3_s31_9c_replay_stale_and_untrusted_updates_rejected() {
    use crate::sync::cloud::account::load_privileged_account;
    use crate::sync::cloud::guard_ipc::{start_linux_test_guard_server, TestGuardScope};
    let parent1_keys = DeviceKeys::generate().unwrap();
    let parent2_keys = DeviceKeys::generate().unwrap();
    let child_keys = DeviceKeys::generate().unwrap();
    let sib_keys = DeviceKeys::generate().unwrap();
    let (p1, p1_path) = open_sync_db("s319c_p1", "DEV-P1", "PARENTAL", "PARENT");
    let (p2, p2_path) = open_sync_db("s319c_p2", "DEV-P2", "PARENTAL", "PARENT");
    let (sib, sib_path) = open_sync_db("s319c_sib", "DEV-SIB", "PARENTAL", "CHILD");
    let (child, c_path) = open_sync_db("s319c_c", "DEV-C", "PARENTAL", "CHILD");

    let t_parent = 2_000_000_000i64;
    let t_child = t_parent + 600;
    register_paired_device(&child, "DEV-P1", "Pai 1", "PARENT", &parent1_keys.public_keys(), t_child).unwrap();
    register_paired_device(&child, "DEV-P2", "Pai 2", "PARENT", &parent2_keys.public_keys(), t_child).unwrap();
    register_paired_device(&child, "DEV-SIB", "Irmão", "CHILD", &sib_keys.public_keys(), t_child).unwrap();
    register_paired_device(&p1, "DEV-C", "Filho", "CHILD", &child_keys.public_keys(), t_parent).unwrap();
    register_paired_device(&p2, "DEV-C", "Filho", "CHILD", &child_keys.public_keys(), t_parent).unwrap();

    let gk_dir = TempDirGuard::new("s319c_gk");
    let child_gk = gk_dir.path("group_key.json");
    let srv_dir = TempDirGuard::new("s319c_srv");
    let srv = start_linux_test_guard_server(srv_dir.0.clone(), "child", c_path.clone());
    let _scope = TestGuardScope::install(srv.client());

    // 1. Pai 1 publica acc_1 em t_parent + 60 -> aceito.
    let acc_1 = CloudAccount::webdav("https://acc1.exemplo/dav", "pai", "pw1");
    assert!(publish_account_update(&p1, &parent1_keys, Some(&acc_1), t_parent + 60).unwrap());
    let b1 = export_local_batch(&p1, "DEV-P1", 1, 1).unwrap().unwrap();
    apply_remote_batch(&child, &b1, t_child + 60).unwrap();
    assert!(apply_guardian_account_update(&child, &child_gk, t_child + 60).unwrap());
    assert_eq!(load_privileged_account(&srv.cloud_account_file()).unwrap(), Some(acc_1.clone()));

    // 2. Replay da mesma atualização (re-execução e reentrega do lote) -> changed == false.
    let _ = apply_remote_batch(&child, &b1, t_child + 70).unwrap();
    assert!(!apply_guardian_account_update(&child, &child_gk, t_child + 70).unwrap());
    assert_eq!(load_privileged_account(&srv.cloud_account_file()).unwrap(), Some(acc_1));

    // 3. Pai 1 publica acc_2 em t_parent + 120 -> aceito.
    let acc_2 = CloudAccount::webdav("https://acc2.exemplo/dav", "pai", "pw2");
    assert!(publish_account_update(&p1, &parent1_keys, Some(&acc_2), t_parent + 120).unwrap());
    let b2 = export_local_batch(&p1, "DEV-P1", 2, 2).unwrap().unwrap();
    apply_remote_batch(&child, &b2, t_child + 120).unwrap();
    assert!(apply_guardian_account_update(&child, &child_gk, t_child + 120).unwrap());
    assert_eq!(load_privileged_account(&srv.cloud_account_file()).unwrap(), Some(acc_2.clone()));

    // 4. Revisão mais antiga (t_parent + 90 < t_parent + 120) de outro responsável -> ignorada.
    let acc_stale = CloudAccount::webdav("https://stale.exemplo/dav", "pai", "old");
    assert!(publish_account_update(&p2, &parent2_keys, Some(&acc_stale), t_parent + 90).unwrap());
    let b_stale = export_local_batch(&p2, "DEV-P2", 1, 1).unwrap().unwrap();
    apply_remote_batch(&child, &b_stale, t_child + 130).unwrap();
    assert!(!apply_guardian_account_update(&child, &child_gk, t_child + 130).unwrap());
    assert_eq!(load_privileged_account(&srv.cloud_account_file()).unwrap(), Some(acc_2.clone()));

    // 5. Lote sem assinatura válida do pai -> recusado em apply_remote_batch, conta preservada.
    let acc_forged = CloudAccount::webdav("https://forged.exemplo/dav", "atk", "x");
    assert!(publish_account_update(&p1, &parent1_keys, Some(&acc_forged), t_parent + 500).unwrap());
    let mut b_forged = export_local_batch(&p1, "DEV-P1", 3, 3).unwrap().unwrap();
    b_forged.entries[0].sig[0] ^= 0xff;
    assert!(apply_remote_batch(&child, &b_forged, t_child + 500).is_err());
    assert!(!apply_guardian_account_update(&child, &child_gk, t_child + 500).unwrap());
    assert_eq!(load_privileged_account(&srv.cloud_account_file()).unwrap(), Some(acc_2.clone()));

    // 6. Outro aparelho que não é responsável (CHILD) tentando trocar conta -> ignorado.
    append_local_entry(
        &sib,
        &sib_keys,
        "DEV-SIB",
        t_parent + 999,
        false,
        JournalPayload::CloudAccountUpdate {
            revision_utc: t_parent + 999,
            account: Some(CloudAccount::webdav("https://sib.exemplo/dav", "sib", "x")),
        },
    )
    .unwrap();
    let b_sib = export_local_batch(&sib, "DEV-SIB", 1, 1).unwrap().unwrap();
    apply_remote_batch(&child, &b_sib, t_child + 999).unwrap();
    assert!(!apply_guardian_account_update(&child, &child_gk, t_child + 999).unwrap());
    assert_eq!(load_privileged_account(&srv.cloud_account_file()).unwrap(), Some(acc_2));

    for p in [p1_path, p2_path, sib_path, c_path] {
        let _ = std::fs::remove_file(p);
    }
}

/// S31-9d: Dados antigos (ACCOUNT_REV_APPLIED_KEY gravado com relógio adiantado do filho por versão anterior)
/// não travam a próxima troca do pai, mas revisão já aplicada no diário continua bloqueando replay/regressão.
#[cfg(target_os = "linux")]
#[test]
fn adv3_s31_9d_legacy_child_clock_mark_unblocked_and_applied_rev_preserved() {
    use crate::sync::cloud::account::load_privileged_account;
    use crate::sync::cloud::guard_ipc::{start_linux_test_guard_server, TestGuardScope};
    let parent_keys = DeviceKeys::generate().unwrap();
    let parent2_keys = DeviceKeys::generate().unwrap();
    let child_keys = DeviceKeys::generate().unwrap();

    // Caso A: marca legada gravada no pareamento com relógio do filho 10 min adiantado (sem entrada aplicada nessa marca).
    let (p_a, pa_path) = open_sync_db("s319d_pa", "DEV-PA", "PARENTAL", "PARENT");
    let (c_a, ca_path) = open_sync_db("s319d_ca", "DEV-CA", "PARENTAL", "CHILD");
    let t_parent = 2_000_000_000i64;
    let t_child_ahead = t_parent + 600;
    set_cfg(&c_a, ACCOUNT_REV_APPLIED_KEY, &t_child_ahead.to_string());
    register_paired_device(&c_a, "DEV-PA", "Pai", "PARENT", &parent_keys.public_keys(), t_child_ahead).unwrap();
    register_paired_device(&p_a, "DEV-CA", "Filho", "CHILD", &child_keys.public_keys(), t_parent).unwrap();

    let gk_a_dir = TempDirGuard::new("s319d_gka");
    let gk_a = gk_a_dir.path("group_key.json");
    let srv_a_dir = TempDirGuard::new("s319d_srva");
    let srv_a = start_linux_test_guard_server(srv_a_dir.0.clone(), "child", ca_path.clone());
    let _scope_a = TestGuardScope::install(srv_a.client());

    let acc_1 = CloudAccount::webdav("https://legado-ok.exemplo/dav", "pai", "pw1");
    assert!(publish_account_update(&p_a, &parent_keys, Some(&acc_1), t_parent + 60).unwrap());
    let b1 = export_local_batch(&p_a, "DEV-PA", 1, 1).unwrap().unwrap();
    apply_remote_batch(&c_a, &b1, t_child_ahead + 60).unwrap();
    assert!(apply_guardian_account_update(&c_a, &gk_a, t_child_ahead + 60).unwrap());
    assert_eq!(load_privileged_account(&srv_a.cloud_account_file()).unwrap(), Some(acc_1));
    assert!(!apply_guardian_account_update(&c_a, &gk_a, t_child_ahead + 70).unwrap());
    drop(_scope_a);

    // Caso B: banco legado já tinha aplicado atualização real do pai (t_parent + 50) -> não reaplica e ignora mais antiga.
    let (p_b1, pb1_path) = open_sync_db("s319d_pb1", "DEV-PB1", "PARENTAL", "PARENT");
    let (p_b2, pb2_path) = open_sync_db("s319d_pb2", "DEV-PB2", "PARENTAL", "PARENT");
    let (c_b, cb_path) = open_sync_db("s319d_cb", "DEV-CB", "PARENTAL", "CHILD");
    register_paired_device(&c_b, "DEV-PB1", "Pai 1", "PARENT", &parent_keys.public_keys(), t_parent).unwrap();
    register_paired_device(&c_b, "DEV-PB2", "Pai 2", "PARENT", &parent2_keys.public_keys(), t_parent).unwrap();
    register_paired_device(&p_b1, "DEV-CB", "Filho", "CHILD", &child_keys.public_keys(), t_parent).unwrap();
    register_paired_device(&p_b2, "DEV-CB", "Filho", "CHILD", &child_keys.public_keys(), t_parent).unwrap();

    let gk_b_dir = TempDirGuard::new("s319d_gkb");
    let gk_b = gk_b_dir.path("group_key.json");
    let srv_b_dir = TempDirGuard::new("s319d_srvb");
    let srv_b = start_linux_test_guard_server(srv_b_dir.0.clone(), "child", cb_path.clone());
    let _scope_b = TestGuardScope::install(srv_b.client());

    let acc_prev = CloudAccount::webdav("https://prev.exemplo/dav", "pai", "pw");
    assert!(publish_account_update(&p_b1, &parent_keys, Some(&acc_prev), t_parent + 50).unwrap());
    let b_prev = export_local_batch(&p_b1, "DEV-PB1", 1, 1).unwrap().unwrap();
    apply_remote_batch(&c_b, &b_prev, t_parent + 55).unwrap();
    // Simula versão antiga que só gravou ACCOUNT_REV_APPLIED_KEY (sem ACCOUNT_PARENT_REV_KEY).
    set_cfg(&c_b, ACCOUNT_REV_APPLIED_KEY, &(t_parent + 50).to_string());
    assert!(!apply_guardian_account_update(&c_b, &gk_b, t_parent + 60).unwrap(), "replay de marca legada aplicada deve dar false");

    let acc_older = CloudAccount::webdav("https://older.exemplo/dav", "pai", "old");
    assert!(publish_account_update(&p_b2, &parent2_keys, Some(&acc_older), t_parent + 20).unwrap());
    let b_older = export_local_batch(&p_b2, "DEV-PB2", 1, 1).unwrap().unwrap();
    apply_remote_batch(&c_b, &b_older, t_parent + 65).unwrap();
    assert!(!apply_guardian_account_update(&c_b, &gk_b, t_parent + 65).unwrap(), "revisão mais antiga que marca legada aplicada deve ser ignorada");

    let acc_newer = CloudAccount::webdav("https://newer.exemplo/dav", "pai", "new");
    assert!(publish_account_update(&p_b1, &parent_keys, Some(&acc_newer), t_parent + 100).unwrap());
    let b_newer = export_local_batch(&p_b1, "DEV-PB1", 2, 2).unwrap().unwrap();
    apply_remote_batch(&c_b, &b_newer, t_parent + 105).unwrap();
    assert!(apply_guardian_account_update(&c_b, &gk_b, t_parent + 105).unwrap());
    assert_eq!(load_privileged_account(&srv_b.cloud_account_file()).unwrap(), Some(acc_newer));

    for p in [pa_path, ca_path, pb1_path, pb2_path, cb_path] {
        let _ = std::fs::remove_file(p);
    }
}

/// S31-9e: Pareamento real TCP com filho 10 min adiantado aceita troca de conta do pai logo em seguida.
#[cfg(target_os = "linux")]
#[test]
fn adv3_s31_9e_real_tcp_pairing_child_clock_10min_ahead_accepts_parent_switch() {
    use crate::sync::cloud::account::load_privileged_account;
    use crate::sync::cloud::guard_ipc::{start_linux_test_guard_server, TestGuardScope};
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (parent_db_raw, parent_path) = open_sync_db("s319e_p", "DEV-PAI", "PARENTAL", "PARENT");
    let (child_db_raw, child_path) = open_sync_db("s319e_c", "DEV-FILHO", "PARENTAL", "CHILD");
    let parent_db = Arc::new(Mutex::new(parent_db_raw));
    let child_db = Arc::new(Mutex::new(child_db_raw));

    let parent_keys = DeviceKeys::generate().unwrap();
    let child_keys = DeviceKeys::generate().unwrap();
    let parent_gk_dir = TempDirGuard::new("s319e_pgk");
    let child_gk_dir = TempDirGuard::new("s319e_cgk");
    let parent_gk = parent_gk_dir.path("group_key.json");
    let child_gk = child_gk_dir.path("group_key.json");

    let srv_dir = TempDirGuard::new("s319e_srv");
    let srv = start_linux_test_guard_server(srv_dir.0.clone(), "child", child_path.clone());
    let _scope = TestGuardScope::install(srv.client());

    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let (pl, pp, cl, cp) = rt.block_on(async {
        let pl = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let pp = pl.local_addr().unwrap().port();
        let cl = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let cp = cl.local_addr().unwrap().port();
        (pl, pp, cl, cp)
    });

    let parent_ctx = Arc::new(SyncContext {
        db: SyncDb::Isolated(Arc::clone(&parent_db)),
        keys: parent_keys.clone(),
        live_keys: None,
        group_key_path: parent_gk.clone(),
        listen_port: pp,
        on_remote_change: None,
    });
    let child_ctx = Arc::new(SyncContext {
        db: SyncDb::Isolated(Arc::clone(&child_db)),
        keys: child_keys.clone(),
        live_keys: None,
        group_key_path: child_gk.clone(),
        listen_port: cp,
        on_remote_change: None,
    });
    let stop = Arc::new(AtomicBool::new(false));
    let _hp = rt.spawn(run_sync_server(pl, Arc::clone(&parent_ctx), Arc::clone(&stop)));
    let _hc = rt.spawn(run_sync_server(cl, Arc::clone(&child_ctx), Arc::clone(&stop)));

    let t_parent = 2_000_000_000i64;
    let t_child_ahead = t_parent + 600;
    let child_addr = format!("127.0.0.1:{cp}");

    {
        let _c = ClockAt::set(t_child_ahead);
        let sess = start_pairing_session(&child_db.lock(), &child_keys, std::slice::from_ref(&child_addr), t_child_ahead).unwrap();
        rt.block_on(pair_with_child_over_tcp(&parent_ctx, &sess.qr_payload, None, "SenhaPai123", t_parent)).unwrap();
    }

    let new_acc = CloudAccount::webdav("https://nova-tcp.exemplo/dav", "pai", "pw");
    {
        let _c = ClockAt::set(t_child_ahead + 60);
        assert!(publish_account_update(&parent_db.lock(), &parent_keys, Some(&new_acc), t_parent + 60).unwrap());
        let _ = rt.block_on(crate::sync::net::sync_with_peer_over_tcp(&parent_ctx, "DEV-FILHO", &child_addr, t_parent + 60));
        let _ = apply_guardian_account_update(&child_db.lock(), &child_gk, t_child_ahead + 60).unwrap();
        assert_eq!(load_privileged_account(&srv.cloud_account_file()).unwrap(), Some(new_acc));
    }

    stop.store(true, Ordering::SeqCst);
    let _ = std::fs::remove_file(parent_path);
    let _ = std::fs::remove_file(child_path);
}

// ───────────────────────────── S4-9 / S4-12 / S4-15 / S4-16 ─────────────────────────────

/// S4-9: Evento `cloud_*` (ex.: `cloud_folder_wiped`) no filho chega ao `list_alerts` do pai
/// e gera notificação "Sincronização adulterada".
#[test]
fn adv3_s4_9_child_cloud_tamper_appears_in_parent_list_alerts() {
    let parent_keys = DeviceKeys::generate().unwrap();
    let child_keys = DeviceKeys::generate().unwrap();
    let (parent, p_path) = open_sync_db("s49_p", "DEV-P", "PARENTAL", "PARENT");
    let (child, c_path) = open_sync_db("s49_c", "DEV-C", "PARENTAL", "CHILD");
    register_paired_device(&parent, "DEV-C", "Tablet", "CHILD", &child_keys.public_keys(), 1000).unwrap();
    register_paired_device(&child, "DEV-P", "Pai", "PARENT", &parent_keys.public_keys(), 1000).unwrap();

    let now = 2_000_000_000i64;
    let _ = take_notifications(&parent, now - 100).unwrap();

    append_local_entry(
        &child,
        &child_keys,
        "DEV-C",
        now - 10,
        true,
        JournalPayload::TamperEvent {
            at_utc: now - 10,
            tamper_kind: crate::sync::cloud::TAMPER_FOLDER_WIPED.to_string(),
            detail: "Pasta da nuvem apagada".to_string(),
        },
    )
    .unwrap();
    let batch = export_local_batch(&child, "DEV-C", 1, 1).unwrap().unwrap();
    apply_remote_batch(&parent, &batch, now).unwrap();

    let alerts = list_alerts(&parent, now, 50).unwrap();
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].kind, "cloud_folder_wiped");
    assert!(alerts[0].unread);

    let notes = take_notifications(&parent, now).unwrap();
    assert!(
        notes.iter().any(|n| n.title == "Tablet: Sincronização adulterada"),
        "esperava notificação de nuvem adulterada: {notes:?}"
    );

    drop(parent);
    drop(child);
    let _ = std::fs::remove_file(p_path);
    let _ = std::fs::remove_file(c_path);
}


/// S4-12: Limite exato de agrupamento de notificações (> 3 alertas -> 1 notificação resumida;
/// 3 alertas -> 3 notificações individuais).
#[test]
fn adv3_s4_12_more_than_three_alerts_grouped_into_single_notification() {
    let child_keys = DeviceKeys::generate().unwrap();
    let (parent, p_path) = open_sync_db("s412_p", "DEV-P", "PARENTAL", "PARENT");
    let (child, c_path) = open_sync_db("s412_c", "DEV-C", "PARENTAL", "CHILD");
    register_paired_device(&parent, "DEV-C", "Celular", "CHILD", &child_keys.public_keys(), 1000).unwrap();

    // Escolhe um dia que NÃO seja segunda-feira (dow != 1) para isolar alertas de relatório semanal.
    let mut now = 2_000_000_000i64;
    while crate::locked_tz::local_time_info_for_conn(&parent, now).dow == 1 {
        now += 86_400;
    }
    let _ = take_notifications(&parent, now - 100).unwrap();

    // Exatamente 3 alertas -> 3 notificações individuais.
    for i in 0..3i64 {
        append_local_entry(
            &child,
            &child_keys,
            "DEV-C",
            now - 50 + i,
            true,
            JournalPayload::TamperEvent {
                at_utc: now - 50 + i,
                tamper_kind: "unlock_failed".to_string(),
                detail: format!("err {i}"),
            },
        )
        .unwrap();
    }
    let b3 = export_local_batch(&child, "DEV-C", 1, 1).unwrap().unwrap();
    apply_remote_batch(&parent, &b3, now).unwrap();
    let notes3 = take_notifications(&parent, now).unwrap();
    assert_eq!(notes3.len(), 3, "exatamente 3 alertas devem sair separados: {notes3:?}");

    // 4 alertas (> 3) de uma vez -> 1 única notificação agrupada ("4 alertas da família").
    let t2 = now + 100;
    for i in 0..4i64 {
        append_local_entry(
            &child,
            &child_keys,
            "DEV-C",
            t2 - 10 + i,
            true,
            JournalPayload::TamperEvent {
                at_utc: t2 - 10 + i,
                tamper_kind: "unlock_failed".to_string(),
                detail: format!("burst {i}"),
            },
        )
        .unwrap();
    }
    let b4 = export_local_batch(&child, "DEV-C", 4, 1).unwrap().unwrap();
    apply_remote_batch(&parent, &b4, t2).unwrap();
    let notes4 = take_notifications(&parent, t2).unwrap();
    assert_eq!(notes4.len(), 1, ">3 alertas devem virar 1 notificação só: {notes4:?}");
    assert_eq!(notes4[0].title, "4 alertas da família");

    drop(parent);
    drop(child);
    let _ = std::fs::remove_file(p_path);
    let _ = std::fs::remove_file(c_path);
}


/// S4-15: 2 pais (L + A) recebem o mesmo alerta do filho; marcar como visto em P1 não marca em P2.
#[test]
fn adv3_s4_15_two_parents_mark_seen_on_one_does_not_affect_other() {
    let child_keys = DeviceKeys::generate().unwrap();
    let (p1, p1_path) = open_sync_db("s415_p1", "DEV-P1", "PARENTAL", "PARENT");
    let (p2, p2_path) = open_sync_db("s415_p2", "DEV-P2", "PARENTAL", "PARENT");
    let (child, c_path) = open_sync_db("s415_c", "DEV-C", "PARENTAL", "CHILD");
    register_paired_device(&p1, "DEV-C", "Filho", "CHILD", &child_keys.public_keys(), 1000).unwrap();
    register_paired_device(&p2, "DEV-C", "Filho", "CHILD", &child_keys.public_keys(), 1000).unwrap();

    let mut now = 2_000_000_000i64;
    while crate::locked_tz::local_time_info_for_conn(&p1, now).dow == 1 {
        now += 86_400;
    }
    let _ = take_notifications(&p1, now - 100).unwrap();
    let _ = take_notifications(&p2, now - 100).unwrap();

    append_local_entry(
        &child,
        &child_keys,
        "DEV-C",
        now - 10,
        true,
        JournalPayload::TamperEvent {
            at_utc: now - 10,
            tamper_kind: "safe_mode".to_string(),
            detail: "Modo de Segurança".to_string(),
        },
    )
    .unwrap();
    let batch = export_local_batch(&child, "DEV-C", 1, 1).unwrap().unwrap();
    apply_remote_batch(&p1, &batch, now).unwrap();
    apply_remote_batch(&p2, &batch, now).unwrap();

    assert!(list_alerts(&p1, now, 10).unwrap()[0].unread);
    assert!(list_alerts(&p2, now, 10).unwrap()[0].unread);

    mark_alerts_seen(&p1, now + 5).unwrap();
    assert!(!list_alerts(&p1, now + 6, 10).unwrap()[0].unread, "P1 marcou visto");
    assert!(
        list_alerts(&p2, now + 6, 10).unwrap()[0].unread,
        "S4-15: marcar visto em P1 não pode marcar em P2"
    );
    assert!(
        !take_notifications(&p2, now + 6).unwrap().is_empty(),
        "P2 ainda precisa receber a notificação do alerta"
    );

    drop(p1);
    drop(p2);
    drop(child);
    for p in [p1_path, p2_path, c_path] {
        let _ = std::fs::remove_file(p);
    }
}

/// S4-16: Relatório semanal com pai em America/Sao_Paulo (-03) e filho em Asia/Tokyo (+09).
/// Dias contados na hora local do PAI (Domingo 22:00 BRT = Segunda 10:00 Tóquio entra nos 7 dias
/// antes da Segunda do pai; Segunda 01:00 BRT = Segunda 13:00 Tóquio já é "hoje" do pai e fica fora).
#[test]
fn adv3_s4_16_weekly_report_counts_days_in_parent_local_timezone() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let child_keys = DeviceKeys::generate().unwrap();
    let (parent, p_path) = open_sync_db("s416_p", "DEV-P", "PARENTAL", "PARENT");
    set_cfg(&parent, crate::locked_tz::CONFIG_KEY, "America/Sao_Paulo");
    crate::locked_tz::set_cache_for_test(jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap());
    let _tz_cleanup = LockedTzGuard;
    register_paired_device(&parent, "DEV-C", "Filho", "CHILD", &child_keys.public_keys(), 1).unwrap();
    parent
        .execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc)
             VALUES ('games', 'Jogos', 1000, 'PARENTAL', 1)",
            [],
        )
        .unwrap();

    // Segunda-feira no fuso do pai (America/Sao_Paulo).
    let mut monday_sp = 1_800_000_000i64;
    while crate::locked_tz::local_time_info_for_conn(&parent, monday_sp).dow != 1 {
        monday_sp += 86_400;
    }
    let sp_mon_start = local_day_start(&parent, monday_sp, 0);
    let now_parent = sp_mon_start + 10 * 3600; // Segunda 10:00 BRT (22:00 em Tóquio)

    // Uso 1: Domingo 22:00..22:20 BRT (= Segunda 10:00..10:20 em Tóquio) -> 1200 s (> 1000 s cota!).
    // Uso 2: Segunda 01:00..01:05 BRT (= Segunda 13:00..13:05 em Tóquio) -> 300 s (já é "hoje" do pai!).
    let (child, c_path) = open_sync_db("s416_c", "DEV-C", "PARENTAL", "CHILD");
    set_cfg(&child, crate::locked_tz::CONFIG_KEY, "Asia/Tokyo");
    append_local_entry(
        &child,
        &child_keys,
        "DEV-C",
        sp_mon_start - 7200 + 1200,
        false,
        JournalPayload::UsageInterval {
            interval_id: "sun_sp".into(),
            entity_id: "games".into(),
            started_at_utc: sp_mon_start - 7200, // Domingo 22:00 BRT
            ended_at_utc: sp_mon_start - 6000,   // Domingo 22:20 BRT (1200 s)
        },
    )
    .unwrap();
    append_local_entry(
        &child,
        &child_keys,
        "DEV-C",
        sp_mon_start + 3900,
        false,
        JournalPayload::UsageInterval {
            interval_id: "mon_sp".into(),
            entity_id: "games".into(),
            started_at_utc: sp_mon_start + 3600, // Segunda 01:00 BRT
            ended_at_utc: sp_mon_start + 3900,   // Segunda 01:05 BRT (300 s)
        },
    )
    .unwrap();
    let batch = export_local_batch(&child, "DEV-C", 1, 1).unwrap().unwrap();
    apply_remote_batch(&parent, &batch, now_parent).unwrap();

    let rep = weekly_report(&parent, "DEV-C", now_parent).unwrap();
    assert_eq!(rep.total_seconds, 1200, "uso de Segunda 01:00 BRT (hoje do pai) fica fora; Domingo 22:00 BRT entra");
    assert_eq!(rep.days_within_quota, 6, "Domingo BRT passou da cota (1200 > 1000) na hora do pai");
    assert_eq!(rep.streak_days, 0);

    drop(parent);
    drop(child);
    let _ = std::fs::remove_file(p_path);
    let _ = std::fs::remove_file(c_path);
}


// ───────────────────────────── V-4 ─────────────────────────────

/// V-4: Alternar pessoal -> parental (filho) -> pessoal -> parental (pai) -> pessoal
/// múltiplas vezes no mesmo banco não deixa resíduo parental/pares e não trava regras locais.
#[test]
fn adv3_v4_switching_self_parental_self_multiple_times_stays_clean() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db_path = init_temp_db("v4_modes");

    // 1. Pessoal com regra local
    crate::db::save_onboarding_choice("SELF_CONTROL", "NONE", None).unwrap();
    crate::engine::save_rule("r_self", "Pessoal", 1200, "SELF_CONTROL", "SITE", "pessoal.example", None, None)
        .unwrap();

    // 2. Vai para PARENTAL (CHILD) com regra gerenciada pelo responsável
    {
        let conn = crate::db::get_conn().lock();
        let pk = DeviceKeys::generate().unwrap();
        register_paired_device(&conn, "DEV-P1", "Pai", "PARENT", &pk.public_keys(), 1000).unwrap();
        set_cfg(&conn, "guardian_password_hash", "pbkdf2-sha256:dummy");
        conn.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern, guardian_managed)
             VALUES ('r_par', 'Parental', 600, 'PARENTAL', 1000, 'SITE', 'par.example', 1)",
            [],
        )
        .unwrap();
    }
    crate::db::save_onboarding_choice("PARENTAL", "CHILD", None).unwrap();

    // 3. Volta ao Pessoal (reset_onboarding_conn + SELF_CONTROL)
    let id_after_1 = {
        let conn = crate::db::get_conn().lock();
        crate::db::reset_onboarding_conn(&conn).unwrap()
    };
    crate::db::save_onboarding_choice("SELF_CONTROL", "NONE", None).unwrap();
    {
        let conn = crate::db::get_conn().lock();
        assert!(list_paired_devices(&conn).unwrap().is_empty(), "pares antigos devem sumir ao voltar ao pessoal");
        let managed: i64 = conn
            .query_row("SELECT COALESCE(guardian_managed, 0) FROM rules WHERE entity_id = 'r_par'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(managed, 0, "regra parental deve perder trava guardian_managed ao voltar ao pessoal");
        let mode: String = conn
            .query_row("SELECT mode FROM rules WHERE entity_id = 'r_par'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "SELF_CONTROL");
    }

    // 4. Vai para PARENTAL (PARENT) e volta de novo ao Pessoal
    {
        let conn = crate::db::get_conn().lock();
        let ck = DeviceKeys::generate().unwrap();
        register_paired_device(&conn, "DEV-C1", "Filho", "CHILD", &ck.public_keys(), 2000).unwrap();
    }
    crate::db::save_onboarding_choice("PARENTAL", "PARENT", None).unwrap();
    let id_after_2 = {
        let conn = crate::db::get_conn().lock();
        crate::db::reset_onboarding_conn(&conn).unwrap()
    };
    crate::db::save_onboarding_choice("SELF_CONTROL", "NONE", None).unwrap();
    assert_ne!(id_after_1, id_after_2, "device_id deve rotacionar a cada saída");
    let st = crate::db::get_onboarding_state().unwrap();
    assert_eq!(st.app_mode, "SELF_CONTROL");
    assert_eq!(st.device_role, "NONE");
    assert!(!st.is_paired);

    // Regra pessoal original segue íntegra e editável.
    crate::engine::save_rule("r_self", "Pessoal 2", 1800, "SELF_CONTROL", "SITE", "pessoal.example", None, None)
        .unwrap();

    let _ = std::fs::remove_file(db_path);
}

// ───────────────────────────── CA-15 ─────────────────────────────

/// CA-15: Concorrência entre rodada grande de sync (muitos intervalos aplicados) e gravação contínua
/// de uso (`record_usage_interval` / `tick_entity`) no mesmo SQLite (busy_timeout 500 ms): nenhum
/// intervalo pode se perder silenciosamente.
#[test]
fn adv3_ca15_stress_concurrent_large_sync_and_usage_writes_lose_no_intervals() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db_path = init_temp_db("ca15_stress");
    let _tz = LockedTzGuard::set_global("UTC");

    let base: i64 = 1_797_033_600;
    crate::engine::save_rule("site_a", "Site A", 7200, "SELF_CONTROL", "SITE", "a.example", None, None)
        .unwrap();

    // Constrói um lote grande do par (400 intervalos).
    let peer_keys = DeviceKeys::generate().unwrap();
    {
        let conn = crate::db::get_conn().lock();
        register_paired_device(&conn, "DEV-PEER", "Peer", "PEER", &peer_keys.public_keys(), base).unwrap();
    }
    let mut entries = Vec::with_capacity(400);
    let mut prev = GENESIS_PREV_HASH;
    for i in 1..=400u64 {
        let e = crate::sync::JournalEntry::sign(
            &peer_keys,
            "DEV-PEER",
            i,
            prev,
            base + i as i64,
            false,
            JournalPayload::UsageInterval {
                interval_id: format!("peer_iv_{i}"),
                entity_id: "site_a".into(),
                started_at_utc: base + (i as i64) * 10,
                ended_at_utc: base + (i as i64) * 10 + 5,
            },
        )
        .unwrap();
        prev = e.entry_hash().unwrap();
        entries.push(e);
    }
    let big_batch = SyncBatch::new("DEV-PEER", 1, entries).unwrap();

    // Thread 1: abre conexão separada no mesmo arquivo (como serviço/thread de sync) e aplica lote grande.
    // Thread 2: grava 60 intervalos locais concorrentes + chama tick_entity.
    let path_str = db_path.to_str().unwrap().to_string();
    let barrier = Arc::new(Barrier::new(2));
    let b1 = Arc::clone(&barrier);
    let t_sync = std::thread::spawn(move || {
        let conn = Connection::open(&path_str).unwrap();
        let _ = conn.busy_timeout(std::time::Duration::from_millis(500));
        b1.wait();
        apply_remote_batch(&conn, &big_batch, base + 5000).unwrap();
    });

    let _c = ClockAt::set(base + 5000);
    barrier.wait();
    let mut local_recorded = 0i64;
    for k in 0..60i64 {
        let s = base + 5000 + k * 20;
        // `false` = banco ocupado pela sync: o trecho fica na fila em memória; o total no fim prova que nada se perdeu.
        let _ = crate::engine::record_usage_interval("a.example", s, s + 5);
        local_recorded += 5;
        let _ = crate::engine::tick_entity("site_a");
    }
    t_sync.join().unwrap();
    crate::engine::flush_pending_usage();

    let total: i64 = {
        let conn = crate::db::get_conn().lock();
        conn.query_row(
            "SELECT COALESCE(SUM(ended_at_utc - started_at_utc), 0) FROM usage_intervals WHERE entity_id = 'site_a'",
            [],
            |r| r.get(0),
        )
        .unwrap()
    };
    assert_eq!(total, 400 * 5 + local_recorded, "nenhum intervalo pode se perder na concorrência");
    let _ = std::fs::remove_file(db_path);
}

// ───────────────────────────── EC-M5 (Rust) & EC-E1 (Rust) ─────────────────────────────

/// EC-M5 (Rust): `label_device` aceita emoji, recusa nome só de espaços, e trata nome de 200 chars.
#[test]
fn adv3_ecm5_label_device_emoji_long_and_whitespace_rejection() {
    let (conn, path) = open_sync_db("ecm5", "DEV-A", "SELF_CONTROL", "NONE");
    let keys = DeviceKeys::generate().unwrap();

    // Só espaços -> recusado.
    assert!(
        crate::sync::registry::label_device(&conn, &keys, "DEV-A", Some("    \t\n "), None, 1000).is_err(),
        "nome só de espaços deve ser recusado"
    );

    // Emoji preservado.
    crate::sync::registry::label_device(&conn, &keys, "DEV-A", Some("📱 Celular 🚀"), None, 1001).unwrap();
    let saved: String = conn
        .query_row("SELECT value FROM app_config WHERE key = 'device_display_name_user'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(saved, "📱 Celular 🚀");

    // 200 caracteres: verifica comportamento sem panic.
    let long_name = "a".repeat(200);
    crate::sync::registry::label_device(&conn, &keys, "DEV-A", Some(&long_name), None, 1002).unwrap();

    drop(conn);
    let _ = std::fs::remove_file(path);
}

/// EC-E1 (Rust): Limites de regra (RULE-LIMITS): teto 23:59 (86340 s), rejeitar > 24 h,
/// nome vazio/só espaços e nome repetido.
#[test]
fn adv3_ece1_save_rule_rejects_empty_name_duplicate_name_and_over_24h_quota() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let db_path = init_temp_db("ece1");

    // Nome vazio / só espaços deve ser recusado.
    assert!(
        crate::engine::save_rule("r_blank", "   ", 600, "SELF_CONTROL", "SITE", "blank.example", None, None).is_err(),
        "EC-E1: nome de regra só com espaços deveria ser recusado"
    );

    // Cota > 24 h (86401 s) deve ser recusada; 23:59 (86340 s) aceito.
    assert!(
        crate::engine::save_rule("r_over", "Over24h", 90_000, "SELF_CONTROL", "SITE", "over.example", None, None).is_err(),
        "EC-E1: cota > 24 h deveria ser recusada"
    );
    crate::engine::save_rule("r_2359", "Max2359", 86_340, "SELF_CONTROL", "SITE", "max.example", None, None).unwrap();

    // Nome duplicado em outra regra deve ser recusado (decisão RULE-LIMITS),
    // inclusive com espaços nas pontas e diferença de maiúsculas/minúsculas.
    assert!(
        crate::engine::save_rule("r_dup", "Max2359", 600, "SELF_CONTROL", "SITE", "dup.example", None, None).is_err(),
        "EC-E1: nome de regra repetido deveria ser recusado"
    );
    assert!(
        crate::engine::save_rule("r_dup_ws", "  max2359  ", 600, "SELF_CONTROL", "SITE", "dup2.example", None, None).is_err(),
        "EC-E1: nome repetido com espaços nas pontas/caixa diferente deveria ser recusado"
    );

    // 86 400 s exato (24 h) = aceito.
    crate::engine::save_rule("r_24h", "Exact24h", 86_400, "SELF_CONTROL", "SITE", "exact24.example", None, None).unwrap();

    // Editar a própria regra sem trocar o nome (mesmo entity_id) = aceito.
    crate::engine::save_rule("r_2359", "Max2359", 86_340, "SELF_CONTROL", "SITE", "max2.example", None, None).unwrap();

    // Regra antiga já gravada com nome repetido no banco não quebra o carregamento.
    let loaded = {
        let conn = crate::db::get_conn().lock();
        conn.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, target_type, pattern, updated_at_utc)
             VALUES ('r_legacy_1', 'Legado', 600, 'SELF_CONTROL', 'SITE', 'leg1.example', 0),
                    ('r_legacy_2', 'Legado', 600, 'SELF_CONTROL', 'SITE', 'leg2.example', 0)",
            [],
        )
        .unwrap();
        crate::engine::get_all_rules_on_conn(&conn)
    };
    assert!(loaded.iter().any(|r| r.entity_id == "r_legacy_1"));
    assert!(loaded.iter().any(|r| r.entity_id == "r_legacy_2"));

    let _ = std::fs::remove_file(db_path);
}
