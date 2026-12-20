//! Testes ADVERSARIAIS de nuvem (TESTES-ADV-3) — itens 🤖 de `docs/triagem-release.md`:
//! CA-7, CA-8, S3-i, EC-M1, EC-M4, PB-2 (nuvem).
//! Vermelho = bug real; não conserte o app aqui.

use std::collections::HashSet;
use std::sync::{Arc, Barrier};

use parking_lot::Mutex;
use rusqlite::Connection;

use super::account::CloudAccount;
use super::backend::CloudBackend;
use super::tests::{
    add_rule, add_usage, backend_for, cleanup, dav_file, dav_put, fresh_device, open_db, rt,
    set_config, sync, tamper_kinds_in_local_journal, two_devices, usage_secs, Dev, FakeDav,
    TempDirGuard, NOW,
};
use super::*;
use crate::sync::guardian::{list_alerts, KIND_NO_SIGNAL};
use crate::sync::keys::{DeviceKeys, GroupKeyState};
use crate::sync::merge::{list_paired_devices, register_paired_device};
use crate::sync::net::{SyncContext, SyncDb};
use crate::sync::registry::{cloud_group_membership, create_group, join_group};

fn setup_parent_child_cloud() -> (Dev, Dev) {
    let (p, c) = two_devices();
    set_config(&p, "app_mode", "PARENTAL");
    set_config(&p, "device_role", "PARENT");
    p.db.lock()
        .execute("UPDATE paired_devices SET role = 'CHILD' WHERE device_id = 'DEV-B'", [])
        .unwrap();

    set_config(&c, "app_mode", "PARENTAL");
    set_config(&c, "device_role", "CHILD");
    set_config(&c, "anti_cheat_mode", "CHALLENGE");
    c.db.lock()
        .execute("UPDATE paired_devices SET role = 'PARENT' WHERE device_id = 'DEV-A'", [])
        .unwrap();
    (p, c)
}

/// CA-7: Lote truncado na nuvem (queda de rede no meio do upload/download) NÃO pode virar
/// falso alerta de burla (`cloud_batch_corrupt`) e a leitura deve continuar quando o lote
/// completo voltar.
#[test]
fn adv3_ca7_truncated_batch_distinguishes_network_failure_from_tamper() {
    let (a, b) = two_devices();
    add_rule(&a, "yt", 3600);
    add_usage(&a, "iv_a", "yt", "DEV-A", NOW - 400, NOW - 100);
    add_rule(&b, "yt", 3600);

    let rt = rt();
    rt.block_on(async {
        let dav = FakeDav::start(None).await;
        let be = backend_for(&dav);
        assert!(sync(&a, &be, NOW).await.ok());

        let name = dav.names("DEV-A").remove(0);
        let full_bytes = dav_file(&dav, "DEV-A", &name);
        // Simula transferência truncada pela metade (ex.: queda no meio do PUT/GET).
        let truncated = full_bytes[..full_bytes.len() / 2].to_vec();
        dav_put(&dav, "DEV-A", &name, truncated);

        let out = sync(&b, &be, NOW + 5).await;
        assert_eq!(out.downloaded_entries, 0);
        assert!(
            !out.tamper_kinds.contains(&TAMPER_BATCH_CORRUPT.to_string()),
            "CA-7: lote truncado (falha de rede) gerou falso tamper cloud_batch_corrupt: {:?}",
            out.tamper_kinds
        );
        assert!(
            !tamper_kinds_in_local_journal(&b).contains(&TAMPER_BATCH_CORRUPT.to_string()),
            "CA-7: falso tamper gravado no diário por lote truncado"
        );

        // Quando o lote completo volta à nuvem, B lê normalmente sem ficar travado.
        dav_put(&dav, "DEV-A", &name, full_bytes);
        let out_ok = sync(&b, &be, NOW + 10).await;
        assert!(out_ok.ok(), "{:?}", out_ok.error);
        assert_eq!(usage_secs(&b, "yt"), 300);
    });
    cleanup(&[&a, &b]);
}

/// CA-8: Lote antigo com `StaleKeyEpoch` na pasta do par deve avançar `head` em vez de travar
/// todos os lotes seguintes em "lacuna na nuvem".
#[test]
fn adv3_ca8_stale_key_epoch_advances_head_and_reads_subsequent_batches() {
    let gk_dir_a = Arc::new(TempDirGuard::new("ca8_a"));
    let gk_dir_b = Arc::new(TempDirGuard::new("ca8_b"));
    let gk_a_path = gk_dir_a.path("group_key.json");
    let gk_b_path = gk_dir_b.path("group_key.json");

    let gk_epoch1 = GroupKeyState::generate_initial().unwrap();
    let gk_epoch2 = gk_epoch1.rotated().unwrap();
    assert_eq!(gk_epoch2.key_epoch, 2);

    let ka = DeviceKeys::generate().unwrap();
    let kb = DeviceKeys::generate().unwrap();
    let (ca, pa) = open_db("DEV-A");
    let (cb, pb) = open_db("DEV-B");
    register_paired_device(&ca, "DEV-B", "B", "PEER", &kb.public_keys(), NOW).unwrap();
    register_paired_device(&cb, "DEV-A", "A", "PEER", &ka.public_keys(), NOW).unwrap();

    let mut a = Dev {
        id: "DEV-A",
        db: Arc::new(Mutex::new(ca)),
        ctx: SyncContext {
            db: SyncDb::Isolated(Arc::new(Mutex::new(open_db("DEV-A").0))),
            keys: ka,
            live_keys: None,
            group_key_path: gk_a_path.clone(),
            listen_port: 0,
            on_remote_change: None,
        },
        path: pa,
        _gk_dir: gk_dir_a,
    };
    a.ctx.db = SyncDb::Isolated(Arc::clone(&a.db));

    let mut b = Dev {
        id: "DEV-B",
        db: Arc::new(Mutex::new(cb)),
        ctx: SyncContext {
            db: SyncDb::Isolated(Arc::new(Mutex::new(open_db("DEV-B").0))),
            keys: kb,
            live_keys: None,
            group_key_path: gk_b_path.clone(),
            listen_port: 0,
            on_remote_change: None,
        },
        path: pb,
        _gk_dir: gk_dir_b,
    };
    b.ctx.db = SyncDb::Isolated(Arc::clone(&b.db));

    // Ambos começam em key_epoch = 1; A cria regra + uso (seq 1-2) e sela na época 1.
    gk_epoch1.save_at(&gk_a_path).unwrap();
    add_rule(&a, "yt", 3600);
    add_usage(&a, "iv_old", "yt", "DEV-A", NOW - 1000, NOW - 900);
    add_rule(&b, "yt", 3600);

    let rt = rt();
    rt.block_on(async {
        let dav = FakeDav::start(None).await;
        let be = backend_for(&dav);
        assert!(sync(&a, &be, NOW - 500).await.ok());
        let old_names = dav.names("DEV-A");
        assert_eq!(old_names, vec!["1-2.chronos"]);

        // Chave rotaciona para epoch = 2 nos dois aparelhos (ex.: 3º aparelho removido).
        gk_epoch2.save_at(&gk_a_path).unwrap();
        gk_epoch2.save_at(&gk_b_path).unwrap();

        // A gera novo uso (seq 3) na época 2; na nuvem ainda existe o lote 1-2.chronos da época 1,
        // e A sobe 3-3.chronos na época 2.
        add_usage(&a, "iv_new", "yt", "DEV-A", NOW - 300, NOW - 120);
        {
            let conn = a.db.lock();
            crate::sync::merge::capture_local_outbox(&conn, &a.ctx.keys, "DEV-A", NOW).unwrap();
            let batch3 = crate::sync::merge::export_local_batch_range(&conn, "DEV-A", 3, 3, 2)
                .unwrap()
                .unwrap();
            let sealed3 = crate::sync::packet::seal_batch(&gk_epoch2.group_key, &batch3).unwrap();
            be.put("DEV-A", "3-3.chronos", sealed3).await.unwrap();
        }

        // B sincroniza: precisa pular 1-2 (StaleKeyEpoch) avançando o head e ler 3-3!
        let out_b = sync(&b, &be, NOW + 10).await;
        assert!(
            !out_b.warnings.iter().any(|w| w.contains("lacuna")),
            "CA-8: StaleKeyEpoch não avançou o head e travou em lacuna: {:?}",
            out_b.warnings
        );
        assert_eq!(
            usage_secs(&b, "yt"),
            180,
            "CA-8: lote 3-3 da época nova deveria ter sido aplicado (warnings={:?})",
            out_b.warnings
        );
    });
    cleanup(&[&a, &b]);
}

/// S3-i: Concorrência app + daemon no Linux (duas conexões no mesmo arquivo SQLite + mesmo WebDAV)
/// executando sincronizações simultâneas com Barrier: sem erro HTTP 423 e sem lote duplicado.
#[test]
fn adv3_s3i_concurrent_app_and_daemon_sync_no_423_no_duplicate_batches() {
    let gk_dir = Arc::new(TempDirGuard::new("s3i_gk"));
    let gk_path = gk_dir.path("group_key.json");
    GroupKeyState::generate_initial().unwrap().save_at(&gk_path).unwrap();

    let ka = DeviceKeys::generate().unwrap();
    let kb = DeviceKeys::generate().unwrap();
    let (conn_init, db_path) = open_db("DEV-A");
    conn_init
        .execute_batch("PRAGMA journal_mode = WAL; PRAGMA busy_timeout = 500;")
        .unwrap();
    register_paired_device(&conn_init, "DEV-B", "B", "PEER", &kb.public_keys(), NOW).unwrap();
    conn_init
        .execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern)
             VALUES ('yt', 'yt', 3600, 'SELF_CONTROL', ?1, 'SITE', 'yt')",
            [NOW],
        )
        .unwrap();
    for i in 0..10 {
        conn_init
            .execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                 VALUES (?1, 'yt', 'DEV-A', ?2, ?3, 0)",
                rusqlite::params![format!("iv_{i}"), NOW - 1000 + i * 50, NOW - 980 + i * 50],
            )
            .unwrap();
    }
    drop(conn_init);

    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let url = dav.url();

    let open_ctx = |gk: std::path::PathBuf, keys: DeviceKeys, p: std::path::PathBuf| {
        let c = Connection::open(&p).unwrap();
        c.execute_batch("PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 500;")
            .unwrap();
        SyncContext {
            db: SyncDb::Isolated(Arc::new(Mutex::new(c))),
            keys,
            live_keys: None,
            group_key_path: gk,
            listen_port: 0,
            on_remote_change: None,
        }
    };

    let ctx_app = open_ctx(gk_path.clone(), ka.clone(), db_path.clone());
    let ctx_daemon = open_ctx(gk_path.clone(), ka, db_path.clone());
    let barrier = Arc::new(Barrier::new(2));

    let run_worker = |ctx: SyncContext, bar: Arc<Barrier>, u: String, offset: i64| {
        std::thread::spawn(move || {
            let r = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let be = CloudBackend::new(CloudAccount::webdav(&u, "ana", "pw"), None);
            let mut outs = Vec::new();
            for step in 0..3 {
                bar.wait();
                outs.push(r.block_on(cloud_sync_once(&ctx, &be, &HashSet::new(), NOW + offset + step)));
            }
            outs
        })
    };

    let h1 = run_worker(ctx_app, Arc::clone(&barrier), url.clone(), 0);
    let h2 = run_worker(ctx_daemon, barrier, url, 1);
    let outs1 = h1.join().unwrap();
    let outs2 = h2.join().unwrap();

    for out in outs1.iter().chain(outs2.iter()) {
        assert!(out.ok(), "erro na sincronização concorrente: {:?}", out.error);
        assert!(
            !out.warnings.iter().any(|w| w.contains("423")),
            "HTTP 423 inesperado: {:?}",
            out.warnings
        );
    }
    let names = dav.names("DEV-A");
    // Todos os intervalos (10) + regra (1) = 11 entradas; sem lotes sobrepostos/duplicados.
    let mut covered = HashSet::new();
    for n in &names {
        let (a, b) = parse_batch_name(n).unwrap();
        for s in a..=b {
            assert!(
                covered.insert(s),
                "S3-i: seq {s} duplicado entre lotes concorrentes: {names:?}"
            );
        }
    }
    assert!(covered.len() >= 11, "faltaram entradas nos lotes: {names:?}");
    let _ = std::fs::remove_file(&db_path);
}

/// EC-M1: Filho apaga a pasta/lotes na nuvem (com Anti-Burla ativo); nada afrouxa e o responsável
/// recebe o alerta na aba Família (`list_alerts`).
#[test]
fn adv3_ecm1_child_wipes_cloud_folder_parent_receives_alert_and_quota_never_loosens() {
    let (p, c) = setup_parent_child_cloud();
    p.db.lock()
        .execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern)
             VALUES ('games', 'Jogos', 1800, 'PARENTAL', ?1, 'SITE', 'games.example')",
            [NOW],
        )
        .unwrap();

    let rt = rt();
    rt.block_on(async {
        let dav = FakeDav::start(None).await;
        let be = backend_for(&dav);

        // Pai envia regra -> filho recebe -> filho registra 600 s de uso e sobe.
        assert!(sync(&p, &be, NOW).await.ok());
        assert!(sync(&c, &be, NOW + 5).await.ok());
        add_usage(&c, "iv_c1", "games", "DEV-B", NOW + 10, NOW + 610);
        assert!(sync(&c, &be, NOW + 620).await.ok());
        assert!(sync(&p, &be, NOW + 625).await.ok());
        assert_eq!(usage_secs(&p, "games"), 600);

        // Filho (com credencial em texto/serviço) apaga toda a pasta Chronos/ da nuvem.
        dav.wipe_all();
        assert!(dav.names("DEV-B").is_empty());

        // Filho sincroniza -> detecta apagamento, engaja reserva (AB ativo) e reenvia.
        let out_c = sync(&c, &be, NOW + 700).await;
        assert!(out_c.ok(), "{:?}", out_c.error);
        assert!(out_c.reserve_engaged, "com AB ativo apagamento deve acionar reserva");
        assert!(out_c.tamper_kinds.contains(&TAMPER_FOLDER_WIPED.to_string()));
        assert!(!dav.names("DEV-B").is_empty(), "lotes do filho devem ser reenviados");

        // Pai sincroniza -> recebe o alerta do filho e a cota parental não afrouxa.
        let out_p = sync(&p, &be, NOW + 710).await;
        assert!(out_p.ok(), "{:?}", out_p.error);
        let alerts = list_alerts(&p.db.lock(), NOW + 720, 50).unwrap();
        assert!(
            alerts.iter().any(|a| a.device_id == "DEV-B" && a.kind == TAMPER_FOLDER_WIPED),
            "pai precisa receber alerta do apagamento na nuvem: {alerts:?}"
        );
        let child_quota: i64 = c
            .db
            .lock()
            .query_row("SELECT daily_quota_seconds FROM rules WHERE entity_id = 'games'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(child_quota, 1800, "cota parental no filho nunca afrouxa");
        assert_eq!(usage_secs(&p, "games"), 600, "uso do filho não se perde");
    });
    cleanup(&[&p, &c]);
}

/// EC-M4: Trocar de conta de nuvem (outra pasta/outro grupo): dados dos dois grupos não se misturam.
#[test]
fn adv3_ecm4_switching_cloud_account_does_not_mix_groups() {
    let rt = rt();
    let dav1 = rt.block_on(FakeDav::start(None));
    let dav2 = rt.block_on(FakeDav::start(None));
    let be1 = backend_for(&dav1);
    let be2 = backend_for(&dav2);

    let a = fresh_device("DEV-A");
    let b = fresh_device("DEV-B");
    let c = fresh_device("DEV-C");

    // Grupo 1 (nuvem 1): A + B com regra `grp1_rule` e uso de B.
    rt.block_on(create_group(&a.ctx, &be1, "senha-grupo-1", NOW)).unwrap();
    rt.block_on(join_group(&b.ctx, &be1, "senha-grupo-1", NOW + 1)).unwrap();
    add_rule(&b, "grp1_rule", 1200);
    add_usage(&b, "iv_g1", "grp1_rule", "DEV-B", NOW + 10, NOW + 310);
    assert!(rt.block_on(sync(&b, &be1, NOW + 20)).ok());
    assert!(rt.block_on(sync(&a, &be1, NOW + 25)).ok());
    assert_eq!(usage_secs(&a, "grp1_rule"), 300);

    // Grupo 2 (nuvem 2): C com regra `grp2_rule` e uso de C.
    rt.block_on(create_group(&c.ctx, &be2, "senha-grupo-2", NOW + 30)).unwrap();
    add_rule(&c, "grp2_rule", 2400);
    add_usage(&c, "iv_g2", "grp2_rule", "DEV-C", NOW + 40, NOW + 140);
    assert!(rt.block_on(sync(&c, &be2, NOW + 50)).ok());

    // A desconecta da nuvem 1 e aponta para a nuvem 2: não é membro do grupo 2 nem vaza grupo 1.
    disconnect_account_with_password(&a.db.lock(), &a.ctx.keys, &a.ctx.group_key_path, None, NOW + 60)
        .unwrap();
    let membership = rt.block_on(cloud_group_membership(&a.ctx, &be2)).unwrap();
    assert_eq!(
        membership,
        (true, false),
        "chave do grupo 1 não pode contar como membro do grupo 2"
    );

    // Mesmo tentando sincronizar na nuvem 2 antes de entrar no grupo 2, os dados não se misturam.
    let out_wrong = rt.block_on(sync(&a, &be2, NOW + 65));
    assert_eq!(usage_secs(&a, "grp2_rule"), 0);
    assert!(
        dav2.names("DEV-A").is_empty(),
        "EC-M4: aparelho de outro grupo vazou lotes para a nuvem 2: {:?}",
        dav2.names("DEV-A")
    );
    assert!(
        out_wrong.warnings.is_empty() || usage_secs(&c, "grp1_rule") == 0,
        "grupo 2 não pode receber dados do grupo 1"
    );

    // A entra no grupo 2 com a senha do grupo 2: C (grupo 2) nunca recebe `grp1_rule` nem `DEV-B`.
    rt.block_on(join_group(&a.ctx, &be2, "senha-grupo-2", NOW + 70)).unwrap();
    assert!(rt.block_on(sync(&a, &be2, NOW + 75)).ok());
    assert!(rt.block_on(sync(&c, &be2, NOW + 80)).ok());
    let c_has_g1: i64 = c
        .db
        .lock()
        .query_row("SELECT COUNT(*) FROM rules WHERE entity_id = 'grp1_rule'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(c_has_g1, 0, "EC-M4: regra do grupo 1 vazou para o grupo 2");
    let c_knows_b = list_paired_devices(&c.db.lock())
        .unwrap()
        .iter()
        .any(|d| d.device_id == "DEV-B");
    assert!(!c_knows_b, "EC-M4: aparelho do grupo 1 vazou para o grupo 2");

    cleanup(&[&a, &b, &c]);
}

/// PB-2 (nuvem): Filho fica 24 h sem rede acumulando uso; ao voltar, todo o backlog chega ao pai
/// e não há falso alerta após o pai receber o sync (e sem contar em dobro).
#[test]
fn adv3_pb2_cloud_child_24h_offline_syncs_full_usage_when_reconnected() {
    let (p, c) = setup_parent_child_cloud();
    p.db.lock()
        .execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern)
             VALUES ('yt', 'YouTube', 600, 'PARENTAL', ?1, 'SITE', 'youtube.com')",
            [NOW],
        )
        .unwrap();

    let rt = rt();
    rt.block_on(async {
        let dav = FakeDav::start(None).await;
        let be = backend_for(&dav);

        assert!(sync(&p, &be, NOW).await.ok());
        assert!(sync(&c, &be, NOW + 5).await.ok());
        crate::sync::merge::update_paired_device_sync_status(&p.db.lock(), "DEV-B", "ok", None, Some(NOW + 5))
            .unwrap();

        // Filho offline por > 24 h: acumula 600 s no dia 1 e 300 s no dia 2 (ainda bloqueia localmente).
        add_usage(&c, "pb2_d1", "yt", "DEV-B", NOW + 100, NOW + 700);
        add_usage(&c, "pb2_d2", "yt", "DEV-B", NOW + 86_500, NOW + 86_800);

        // Pai verifica em 25 h: filho sem sinal gera no_signal.
        let t_25h = NOW + 25 * 3600;
        assert!(list_alerts(&p.db.lock(), t_25h, 50)
            .unwrap()
            .iter()
            .any(|a| a.kind == KIND_NO_SIGNAL));

        // Filho volta após 25 h e sincroniza com a nuvem.
        assert!(sync(&c, &be, t_25h).await.ok());
        assert!(sync(&p, &be, t_25h + 5).await.ok());
        // Simula o serviço atualizando o `last_seen_utc` do par após sync bem-sucedido.
        crate::sync::merge::update_paired_device_sync_status(&p.db.lock(), "DEV-B", "ok", None, Some(t_25h + 5))
            .unwrap();

        assert_eq!(usage_secs(&p, "yt"), 900, "uso dos 2 dias offline tem de chegar inteiro ao pai");
        assert!(
            !list_alerts(&p.db.lock(), t_25h + 10, 50)
                .unwrap()
                .iter()
                .any(|a| a.kind == KIND_NO_SIGNAL),
            "após reconexão o alerta de sem sinal deve sumir"
        );

        // Sincronizar de novo não dobra uso.
        assert!(sync(&p, &be, t_25h + 20).await.ok());
        assert_eq!(usage_secs(&p, "yt"), 900);
    });
    cleanup(&[&p, &c]);
}
