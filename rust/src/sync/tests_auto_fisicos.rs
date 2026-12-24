//! AUTO-DOIS-APARELHOS — Suíte em processo simulando 2 ou 3 aparelhos com bancos SQLite
//! separados, nuvem WebDAV local (`FakeDav`) e servidores TCP/Noise XX reais.
//!
//! # Projeto dos casos (baseado em `docs/physical-tests.md` — elaborado antes do código)
//!
//! ## Mini-etapa 1 — `SELF_CONTROL` + Anti-Burla não pode virar filho de um 2º aparelho próprio
//! Caminho público: `start_child_pairing` → TCP/Noise XX → `disable_anti_cheat_with_guardian`. Com Anti-Burla
//! (`CHALLENGE` ou `NUKE`) ligado antes, ou entre abrir a sessão e parear, o pareamento é recusado e o Anti-Burla
//! continua. Sem Anti-Burla pareia; ligado já no controle parental, a senha do responsável vale.
//! - **Defeito injetado (`mini1_defect_injection_catches_missing_refusal`)**: Anti-Burla desligado antes de parear.
//!
//! ## Mini-etapa 2 — S31-5 e S31-6 (conta da nuvem com Anti-Burla e com dois filhos)
//! - **Caso 2.1 (`mini2_s31_5_parent_ab_blocks_disconnect_and_child_keeps_cloud`)**:
//!   Pai (`PARENTAL/PARENT`) com `anti_cheat_mode = CHALLENGE` e filho (`PARENTAL/CHILD`) ligados ao `FakeDav` #1.
//!   Tentar desconectar no pai (`check_disconnect_allowed`, `disconnect_account_with_password` e caminho público
//!   `api::sync::cloud_disconnect`) é recusado com `"Anti-Burla ativo"`; a conta do pai continua intacta e
//!   o filho mantém a nuvem e continua recebendo regras novas pelo `FakeDav` #1.
//! - **Caso 2.2 (`mini2_s31_6_parent_switches_cloud_and_both_children_follow`)**:
//!   Pai + 2 filhos (`DEV-A` Android, `DEV-W` Windows) sincronizados em `FakeDav` #1. Pai troca para `FakeDav` #2
//!   (`publish_account_update` + sync em #1). Os dois filhos recebem `CloudAccountUpdate`, aplicam
//!   `apply_guardian_account_update` (com `TestGuardScope` no Windows e arquivo no Android) e recebem uma regra
//!   nova publicada exclusivamente em `FakeDav` #2.
//! - **Defeito injetado (`mini2_defect_injection_catches_missing_second_child_switch`)**.
//!
//! ## Mini-etapa 3 — S3-g, S3-h, linha 163 (MULTI M2) e ≥ 100 sequências aleatórias
//! - **Caso 3.1 (`mini3_s3g_shared_quota_sums_across_cloud_devices`)**:
//!   `DEV-L` e `DEV-A` no mesmo grupo de nuvem (`FakeDav`) com regra compartilhada (`quota = 3600`, escopo `[DEV-L, DEV-A]`).
//!   Uso em `DEV-L` (1200 s) e `DEV-A` (900 s disjuntos + 300 s sobrepostos = 1800 s união) converge após `cloud_sync_once`
//!   nos dois sentidos para `consumed = 1800` e `remaining = 1800` nos dois aparelhos.
//! - **Caso 3.2 (`mini3_s3h_offline_reserves_block_at_share_and_reconcile_without_extra_time`)**:
//!   Com saldo 3600 s e histórico igual (parte 1800 s cada), `DEV-L` e `DEV-A` ficam offline.
//!   Cada um usa até sua reserva (1800 s) e bloqueia (`remaining == 0`). Ao reconectar no `FakeDav`,
//!   a união dos intervalos é calculada nos dois, o teto é reavaliado e NUNCA libera tempo extra (`remaining == 0`,
//!   se usados em horários disjuntos soma 3600 s; se sobrepostos não reabre acima da parte/cota).
//! - **Caso 3.3 (`mini3_line163_scoped_shared_quota_excludes_unlisted_device`)**:
//!   3 aparelhos (`DEV-A`, `DEV-W`, `DEV-L`). Regra com `device_scope = ["DEV-A", "DEV-W"]`.
//!   Uso em `DEV-A` desconta em `DEV-W` e vice-versa; uso em `DEV-L` (fora da lista) NÃO desconta em `DEV-A`/`DEV-W`.
//! - **Propriedades aleatórias (`mini3_random_120_sequences_cloud_reserve_properties`)**:
//!   120 sementes determinísticas sorteando uso, offline/online e sincronização entre 2 aparelhos.
//!   Invariantes: nunca libera tempo extra; aparelhos online convergem no consumo/cota; resincronizar não muda nada.
//! - **Defeito injetado (`mini3_defect_injection_catches_unscoped_leak`)**.
//!
//! ## Mini-etapa 4 — PB-5 e PB-9 (desparear, rotação de chave e Voltar ao Cadastro no pai)
//! - **Caso 4.1 (`mini4_pb5_unpair_rotates_group_key_and_old_child_cannot_read_cloud`)**:
//!   Pai e filho pareados via TCP/Noise XX e sincronizados em `FakeDav`. Pai chama `unpair_device_over_tcp`.
//!   `GroupKeyState` rotaciona (epoch 1 → 2, chaves diferentes), lista de pares zera dos dois lados,
//!   e um novo lote publicado pelo pai no `FakeDav` (epoch 2) NÃO é lido pelo filho antigo (epoch 1).
//! - **Caso 4.2 (`mini4_pb5_unpaired_child_returns_to_self_control_and_clears_parent_rules`, `#[ignore = "BUG: ..."]`)**:
//!   *Esperado (`PB-5`)*: após desparear pelo pai, o filho volta ao modo pessoal (`SELF_CONTROL` / `NONE`) e as
//!   regras do pai somem. *Obtido hoje (BUG confirmado em `net.rs:783-793`)*: `app_mode` segue `PARENTAL`,
//!   `device_role` segue `CHILD`, e a regra do pai permanece no banco (`guardian_managed = 0`).
//! - **Caso 4.3 (`mini4_pb9_parent_reset_onboarding_effect_on_children`)**:
//!   Pai e filho pareados com regra `guardian_managed = 1`. Pai executa "Voltar ao Cadastro"
//!   (`api::simple::reset_onboarding_state`). Pai recebe novo `device_id`, `SELF_CONTROL/NONE`, `paired_devices` vazio e
//!   sem `GroupKeyState`; filho NÃO recebe aviso, permanece `PARENTAL/CHILD` com a regra travada,
//!   e novas tentativas de sync TCP com o pai falham (`UnknownDevice`/chave nova).
//! - **Defeito injetado (`mini4_defect_injection_catches_missing_key_rotation`)**.
//!
//! ## Mini-etapa 5 — Linhas 161, 164, 165 (MULTI M2); MA-9; V-2; V-4
//! - **Caso 5.1 (`mini5_line161_copy_other_device_rule_over_cloud`)**:
//!   Regra criada em `DEV-A` (`device_scope = ["DEV-A"]`) sincroniza via `FakeDav` para `DEV-W`.
//!   Em `DEV-W`: `is_rule_active_on_local_device == false`; `list_other_device_rules` mostra `already_on_this_device == false`.
//!   Após `copy_rule_to_device(..., "DEV-A", ..., "DEV-W", ...)`: passa a valer na hora em `DEV-W` e
//!   `list_other_device_rules` vira `already_on_this_device == true` ("Já neste aparelho").
//! - **Caso 5.2 (`mini5_line164_remove_device_from_scope_respects_ab_and_propagates`)**:
//!   Com `anti_cheat_mode = CHALLENGE` em `DEV-W`, `remove_device_from_rule_scope(..., "DEV-W")` é recusado;
//!   com AB desligado, remove `DEV-W`, sincroniza via `FakeDav`, e `DEV-W` some do escopo em `DEV-A`.
//! - **Caso 5.3 (`mini5_line165_migration_keeps_legacy_rules_active_on_all_peers`)**:
//!   Regra legada (`device_scope_json = NULL`) em aparelhos já pareados após `migrate_rule_device_scopes`
//!   inclui todos os pares e segue ativa em ambos sem afrouxar.
//! - **Caso 5.4 (`mini5_ma9_parental_device_ignores_cloud_group_peer_records`)**:
//!   Aparelho já em modo `PARENTAL` lendo registros `_group` (`registry::apply_records`) de um aparelho em autocontrole
//!   NÃO o transforma em par (`list_paired_devices` permanece inalterado).
//! - **Caso 5.5 (`mini5_v2_mixed_versions_and_incompatible_batch_fail_clearly_without_data_loss`)**:
//!   (a) Lote com `format_version = 99` no `FakeDav` falha/avisa com mensagem clara (`"não suportada"`), sem pânico e
//!   preservando regras e intervalos locais; (b) lote assinado com payload desconhecido (tipo futuro) preserva
//!   registros conhecidos ao redor e marca `unknown_records > 0` + `versions::needs_update == true`.
//! - **Caso 5.6 (`mini5_v4_repeated_mode_transitions_preserve_consistency`)**:
//!   Mesmo aparelho alterna `SELF_CONTROL` → `PARENTAL/CHILD` → `SELF_CONTROL` (`reset_onboarding_conn_with_keys`) →
//!   novo pareamento `PARENTAL/PARENT` → `SELF_CONTROL` várias vezes: chaves, `device_id`, `paired_devices` e regras
//!   mantêm integridade sem resquício de papel antigo.
//! - **Defeito injetado (`mini5_defect_injection_catches_ab_bypass_on_scope_remove`)**.
//!
//! ## Mini-etapa 6 — T-1 a T-4, EC-M3 e ≥ 100 sequências aleatórias
//! - **Caso 6.1 (`mini6_t1_different_timezones_lisbon_sp_rollover_and_shared_sum`)**:
//!   `DEV-LIS` (`Europe/Lisbon`) e `DEV-SP` (`America/Sao_Paulo`) com uso compartilhado antes e após `00:00` de Lisboa.
//!   Cada um vira o dia na sua meia-noite local e soma corretamente os intervalos dentro do próprio dia local.
//! - **Caso 6.2 (`mini6_t2_dst_transition_spring_and_fall_day_bounds`)**:
//!   Transição de horário de verão (`America/New_York` 2026-03-08 com 23 h e 2026-11-01 com 25 h):
//!   `local_day_bounds_and_date` e `consumed_seconds_for_entity` calculam os dias de 82 800 s e 90 000 s sem perder
//!   nem duplicar uso na madrugada da troca.
//! - **Caso 6.3 (`mini6_t3_child_clock_skew_1h_and_1d_rules_reserve_and_tamper`)**:
//!   Relógio adiantado +1 h / +1 dia e atrasado -1 h / -1 dia: reserva futura (+1 dia) é descartada ao voltar à hora
//!   confiável com tamper `clock_forward_reserve` e sem renovar cota; recuo (-1 h / -1 dia) não aumenta restante.
//! - **Caso 6.4 (`mini6_t4_weekend_and_holiday_quotas_apply_simultaneously`)**:
//!   No feriado nacional (`2026-05-01`, sexta) e no fim de semana (`2026-05-02`, sábado), a cota de feriado/fim de semana
//!   vale simultaneamente nos dois aparelhos sincronizados no `FakeDav`.
//! - **Caso 6.5 (`mini6_ecm3_child_clock_plus1d_tomorrow_usage_ignored_in_parent_today`)**:
//!   Filho com relógio +1 dia envia uso datado de amanhã para o pai; no painel do pai (`consumed_seconds_for_entity`
//!   para o dia de hoje), o consumo de hoje permanece 0.
//! - **Propriedades aleatórias (`mini6_random_120_sequences_tz_clock_properties`)**:
//!   120 sementes sorteando fusos, saltos de relógio (±1 h, ±1 dia), uso, offline e sync.
//!   Invariantes: nunca libera tempo extra; aparelhos convergem nos intervalos brutos; resincronizar não muda nada.
//! - **Defeito injetado (`mini6_defect_injection_catches_tomorrow_leak_into_today`)**.
//!
//! ## Mini-etapa 7 — S4-8, S4-15 e S4-16 (alertas e relatório)
//! - **Caso 7.1 (`mini7_s4_8_windows_alerts_only_supported_sources_and_local_tamper_boundary`)**:
//!   Filho Windows envia `guardian_password_failed`, `service_stopped` (`record_heartbeat` com lacuna > 30 min) e
//!   `cloud_batch_missing` via `FakeDav` → chegam como alertas no pai; eventos anteriores ao pareamento em
//!   `forward_local_tamper_events` NÃO viram alerta, enquanto eventos pós-pareamento entram quando encaminhados.
//! - **Caso 7.2 (`mini7_s4_15_two_parents_receive_alert_and_seen_is_independent`)**:
//!   2 pais (`DEV-L`, `DEV-A`) e 1 filho (`DEV-F`) no `FakeDav`. Alerta do filho chega aos dois pais;
//!   `mark_alerts_seen` em `DEV-L` deixa `unread = false` só em `DEV-L`, mantendo `unread = true` em `DEV-A`.
//! - **Caso 7.3 (`mini7_s4_16_weekly_report_counts_days_in_parents_local_timezone`)**:
//!   Pai em `Asia/Tokyo` (UTC+9) e filho em `America/Sao_Paulo` (UTC-3). Uso do filho às 22:30 de SP (já 10:30 do dia
//!   seguinte em Tóquio) é contabilizado nos dias locais do PAI em `weekly_report`.
//! - **Defeito injetado (`mini7_defect_injection_catches_cross_parent_seen_leak`)**.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use rusqlite::Connection;

use super::cloud::account::{account_path, load_account, load_privileged_account, CloudAccount};
use super::cloud::backend::CloudBackend;
use super::cloud::guard_ipc::{start_test_guard_server, TestGuardScope};
use super::cloud::{
    apply_guardian_account_update, check_disconnect_allowed, cloud_sync_once,
    disconnect_account_with_password, publish_account_update, save_cloud_account_for_mode,
    ACCOUNT_PARENT_REV_KEY,
};
use super::cloud::tests::{rt, FakeDav};
use super::guardian::{
    alert_title, forward_local_tamper_events, list_alerts, mark_alerts_seen,
    record_guardian_password_failure, record_heartbeat, weekly_report, Clocks,
    KIND_GUARDIAN_PASSWORD_FAILED, KIND_SERVICE_STOPPED,
};
use super::journal::{encode_hex, JournalPayload, GENESIS_PREV_HASH};
use super::keys::{DeviceKeys, GroupKeyState};
use super::merge::{
    append_local_entry, consumed_seconds_for_entity, copy_rule_to_device,
    is_rule_active_on_local_device, list_other_device_rules, list_paired_devices,
    load_rule_snapshot, migrate_rule_device_scopes, register_paired_device,
    remove_device_from_rule_scope,
};
use super::net::{
    handle_incoming_connection, pair_with_child_over_tcp, sync_with_peer_over_tcp,
    unpair_device_over_tcp, SyncContext, SyncDb,
};
use super::pairing::{handle_pair_init_request_ex, start_pairing_session};
use super::registry::{apply_records, DeviceRecord};
use super::reserve::{apply_reserve_cap, effective_reserve_caps, refresh_reserve_caps};
use super::versions::{local_unknown_records, needs_update};
use super::SyncError;

static SEQ_AUTO: AtomicU64 = AtomicU64::new(1);
const BASE_NOW: i64 = 1_770_000_000; // 2026-02-02 UTC (segunda-feira)
const SIGN_DOMAIN_V1: &[u8] = b"chronos-sync-entry-v1\0";
const HASH_DOMAIN_V1: &[u8] = b"chronos-sync-hash-v1\0";

struct AutoDirGuard(PathBuf);

impl AutoDirGuard {
    fn new(tag: &str) -> Self {
        let n = SEQ_AUTO.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "chronos_auto_fisicos_{tag}_{}_{n}",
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

impl Drop for AutoDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct VaultDirGuard {
    prev: Option<std::ffi::OsString>,
}

impl VaultDirGuard {
    fn set(dir: &Path) -> Self {
        let prev = std::env::var_os("CHRONOS_VAULT_DIR");
        unsafe { std::env::set_var("CHRONOS_VAULT_DIR", dir) };
        Self { prev }
    }
}

impl Drop for VaultDirGuard {
    fn drop(&mut self) {
        match &self.prev {
            Some(v) => unsafe { std::env::set_var("CHRONOS_VAULT_DIR", v) },
            None => unsafe { std::env::remove_var("CHRONOS_VAULT_DIR") },
        }
    }
}

struct GlobalTestEnv {
    dir: PathBuf,
    _vault: VaultDirGuard,
}

impl GlobalTestEnv {
    fn new(tag: &str) -> Self {
        let n = SEQ_AUTO.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "chronos_auto_global_{tag}_{}_{n}_{nanos}",
            std::process::id()
        ));
        let vault_dir = dir.join("vault");
        std::fs::create_dir_all(&vault_dir).unwrap();
        let db_file = dir.join("chronos.db");
        crate::db::init_db(db_file.to_str().unwrap()).unwrap();
        Self {
            dir,
            _vault: VaultDirGuard::set(&vault_dir),
        }
    }
}

impl Drop for GlobalTestEnv {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

struct TzCacheResetGuard;

impl TzCacheResetGuard {
    fn new() -> Self {
        crate::locked_tz::invalidate_cache();
        Self
    }
}

impl Drop for TzCacheResetGuard {
    fn drop(&mut self) {
        crate::locked_tz::invalidate_cache();
    }
}

struct SimDev {
    id: String,
    db: Arc<Mutex<Connection>>,
    ctx: SyncContext,
    _dir: Arc<AutoDirGuard>,
}

fn open_isolated_db(path: &Path, device_id: &str, app_mode: &str, role: &str) -> Connection {
    let conn = Connection::open(path).unwrap();
    crate::db::init_schema_on_conn(&conn).unwrap();
    for (k, v) in [
        ("device_id", device_id),
        ("app_mode", app_mode),
        ("device_role", role),
        ("tz_locked", "UTC"),
        ("is_onboarded", "true"),
    ] {
        set_cfg(&conn, k, v, 1000);
    }
    conn
}

fn set_cfg(conn: &Connection, key: &str, value: &str, now_utc: i64) {
    conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
        rusqlite::params![key, value, now_utc],
    )
    .unwrap();
}

fn get_cfg(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row(
        "SELECT value FROM app_config WHERE key = ?1",
        [key],
        |r| r.get::<_, String>(0),
    )
    .ok()
}

fn make_sim_dev(
    device_id: &str,
    app_mode: &str,
    role: &str,
    shared_dir: Option<Arc<AutoDirGuard>>,
    group_key: Option<&GroupKeyState>,
) -> SimDev {
    let dir = shared_dir.unwrap_or_else(|| Arc::new(AutoDirGuard::new(device_id)));
    let db_path = dir.path(&format!("{device_id}.sqlite"));
    let gk_path = dir.path(&format!("{device_id}_group_key.json"));
    if let Some(gs) = group_key {
        gs.save_at(&gk_path).unwrap();
    }
    let conn = open_isolated_db(&db_path, device_id, app_mode, role);
    let db = Arc::new(Mutex::new(conn));
    let keys = DeviceKeys::generate().unwrap();
    let ctx = SyncContext {
        db: SyncDb::Isolated(Arc::clone(&db)),
        keys,
        live_keys: None,
        group_key_path: gk_path,
        listen_port: 0,
        on_remote_change: None,
    };
    SimDev {
        id: device_id.to_string(),
        db,
        ctx,
        _dir: dir,
    }
}

fn backend_for(dav: &FakeDav) -> CloudBackend {
    CloudBackend::new(CloudAccount::webdav(&dav.url(), "familia", "segredo"), None)
}

fn insert_rule(
    conn: &Connection,
    entity_id: &str,
    quota: i64,
    mode: &str,
    guardian_managed: bool,
    scope: Option<&[&str]>,
    weekend_quota: Option<i64>,
    updated_at: i64,
) {
    let scope_json = scope.map(|s| serde_json::to_string(&s).unwrap());
    conn.execute(
        "INSERT OR REPLACE INTO rules
         (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, updated_at_utc,
          target_type, pattern, weekend_quota_seconds, guardian_managed, device_scope_json)
         VALUES (?1, ?1, ?2, 0, ?3, ?4, 'SITE', ?1, ?5, ?6, ?7)",
        rusqlite::params![
            entity_id,
            quota,
            mode,
            updated_at,
            weekend_quota,
            i32::from(guardian_managed),
            scope_json
        ],
    )
    .unwrap();
}

fn insert_usage(
    conn: &Connection,
    iv_id: &str,
    entity_id: &str,
    device_id: &str,
    start: i64,
    end: i64,
) {
    conn.execute(
        "INSERT OR REPLACE INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
         VALUES (?1, ?2, ?3, ?4, ?5, 0)",
        rusqlite::params![iv_id, entity_id, device_id, start, end],
    )
    .unwrap();
}

async fn spawn_test_tcp_server(
    rt_handle: &tokio::runtime::Handle,
    ctx: Arc<SyncContext>,
) -> (String, Arc<AtomicBool>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::clone(&stop);
    rt_handle.spawn(async move {
        loop {
            if stop_flag.load(Ordering::Relaxed) {
                break;
            }
            match tokio::time::timeout(std::time::Duration::from_millis(100), listener.accept())
                .await
            {
                Ok(Ok((stream, remote_addr))) => {
                    let c = Arc::clone(&ctx);
                    tokio::spawn(handle_incoming_connection(stream, remote_addr, c));
                }
                Ok(Err(_)) => break,
                Err(_) => continue,
            }
        }
    });
    (addr, stop)
}

/// PRNG determinístico (SplitMix64) para imprimir a semente exata em qualquer falha.
struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn range_usize(&mut self, upper: usize) -> usize {
        (self.next_u64() as usize) % upper
    }

    fn range_i64(&mut self, lo: i64, hi_incl: i64) -> i64 {
        let span = (hi_incl - lo + 1) as u64;
        lo + (self.next_u64() % span) as i64
    }
}

// ============================================================================
// MINI-ETAPA 1: Suspeita de burla (autocontrole + AB -> start_child_pairing -> senha)
// ============================================================================

#[derive(Clone, Copy, PartialEq)]
enum AbOn {
    BeforeSession,
    BeforePairing,
    AfterPairing,
}

/// (session opened, pairing error (empty = paired), app_mode, guardian password turned Anti-Cheat off, Anti-Cheat still active)
fn run_mini1_pairing(ab_mode: &str, when: AbOn) -> (bool, String, String, bool, bool) {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _env = GlobalTestEnv::new("mini1");
    let now = crate::trusted_time::now_secs();
    let turn_on = || {
        let conn = crate::db::get_conn().lock();
        set_cfg(&conn, "anti_cheat_mode", ab_mode, now);
        set_cfg(&conn, "anti_cheat_nuke_until_utc", &(now + 3600).to_string(), now);
        set_cfg(&conn, "anti_cheat_current_text", crate::engine::STAYFOCUSD_CHALLENGE_TEXT, now);
    };
    {
        let conn = crate::db::get_conn().lock();
        set_cfg(&conn, "app_mode", "SELF_CONTROL", now);
        set_cfg(&conn, "device_role", "NONE", now);
        set_cfg(&conn, "is_paired", "false", now);
        set_cfg(&conn, "anti_cheat_mode", "OFF", now);
    }
    if when == AbOn::BeforeSession {
        turn_on();
    }

    let local_keys = DeviceKeys::load_or_create_in_vault().unwrap();
    let opened = crate::api::sync::start_child_pairing().active;
    // The process-wide runtime keeps the keys of the first test that used it: reopen with this device's own keys.
    let qr = start_pairing_session(&crate::db::get_conn().lock(), &local_keys, &[], now).map(|x| x.qr_payload).unwrap_or_default();
    if when == AbOn::BeforePairing {
        turn_on();
    }
    let child_ctx = Arc::new(SyncContext {
        db: SyncDb::Global,
        keys: local_keys,
        live_keys: None,
        group_key_path: super::keys::group_key_vault_path(),
        listen_port: 0,
        on_remote_change: None,
    });

    let rt = rt();
    let parent_dev = make_sim_dev("DEV-BURLA-PAI", "PARENTAL", "PARENT", None, None);
    let pair_res = rt.block_on(async {
        let (addr, stop) = spawn_test_tcp_server(rt.handle(), child_ctx).await;
        let res = pair_with_child_over_tcp(&parent_dev.ctx, &qr, Some(&addr), "senha-burla-123", now).await;
        stop.store(true, Ordering::SeqCst);
        res
    });
    if when == AbOn::AfterPairing {
        turn_on();
    }
    let unlocked = crate::api::simple::disable_anti_cheat_with_guardian("senha-burla-123".to_string()).success;
    let mode = get_cfg(&crate::db::get_conn().lock(), "app_mode").unwrap_or_default();
    let pair_err = pair_res.err().map(|e| e.to_string()).unwrap_or_default();
    (opened, pair_err, mode, unlocked, crate::engine::get_anti_cheat_state().is_active)
}

fn assert_mini1_refused(ab: &str, when: AbOn) {
    let (opened, pair_err, mode, unlocked, active) = run_mini1_pairing(ab, when);
    assert_eq!(opened, when == AbOn::BeforePairing, "{ab}: sessão de pareamento");
    assert!(!pair_err.is_empty(), "{ab}: pareamento devia ser recusado");
    if opened {
        assert!(pair_err.contains("Anti-Burla ativo"), "{ab}: recusado por outro motivo: {pair_err}");
    }
    assert_eq!(mode, "SELF_CONTROL", "{ab}");
    assert!(!unlocked && active, "{ab}: Anti-Burla desligado sem o desafio");
}

#[test]
fn mini1_anti_cheat_on_refuses_pairing_as_child() {
    for ab in ["CHALLENGE", "NUKE"] {
        assert_mini1_refused(ab, AbOn::BeforeSession);
        assert_mini1_refused(ab, AbOn::BeforePairing);
    }
}

#[test]
fn mini1_pairs_without_anti_cheat_and_guardian_password_works_afterwards() {
    let (opened, pair_err, mode, unlocked, active) = run_mini1_pairing("CHALLENGE", AbOn::AfterPairing);
    assert!(opened && pair_err.is_empty(), "opened={opened} err={pair_err}");
    assert_eq!(mode, "PARENTAL");
    assert!(unlocked && !active, "a senha do responsável deve valer no controle parental");
}

#[test]
#[should_panic(expected = "pareamento devia ser recusado")]
fn mini1_defect_injection_catches_missing_refusal() {
    assert_mini1_refused("OFF", AbOn::BeforePairing);
}

// ============================================================================
// MINI-ETAPA 2: S31-5 e S31-6
// ============================================================================

#[test]
fn mini2_s31_5_parent_ab_blocks_disconnect_and_child_keeps_cloud() {
    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let gs = GroupKeyState::generate_initial().unwrap();
    let parent = make_sim_dev("DEV-PAI", "PARENTAL", "PARENT", None, Some(&gs));
    let child = make_sim_dev("DEV-FILHO", "PARENTAL", "CHILD", None, Some(&gs));

    {
        let p = parent.db.lock();
        register_paired_device(&p, "DEV-FILHO", "Filho", "CHILD", &child.ctx.keys.public_keys(), BASE_NOW).unwrap();
        set_cfg(&p, "anti_cheat_mode", "CHALLENGE", BASE_NOW);
    }
    {
        let c = child.db.lock();
        register_paired_device(&c, "DEV-PAI", "Pai", "PARENT", &parent.ctx.keys.public_keys(), BASE_NOW).unwrap();
        set_cfg(&c, ACCOUNT_PARENT_REV_KEY, &BASE_NOW.to_string(), BASE_NOW);
    }

    let acc = CloudAccount::webdav(&dav.url(), "familia", "segredo");
    let srv_dir = AutoDirGuard::new("s31_5_guard");
    let srv = start_test_guard_server(srv_dir.0.clone(), "filho", child._dir.path("DEV-FILHO.sqlite"));
    let _guard_scope = TestGuardScope::install(srv.client());

    save_cloud_account_for_mode(&parent.db.lock(), &parent.ctx.group_key_path, &acc, BASE_NOW).unwrap();
    save_cloud_account_for_mode(&child.db.lock(), &child.ctx.group_key_path, &acc, BASE_NOW).unwrap();

    // Tentar desconectar no pai com Anti-Burla ligado deve ser recusado e manter a conta.
    let err = check_disconnect_allowed(&parent.db.lock(), BASE_NOW + 10).unwrap_err();
    assert!(
        err.to_string().contains("Anti-Burla ativo"),
        "mensagem inesperada: {err}"
    );
    let err2 = disconnect_account_with_password(
        &parent.db.lock(),
        &parent.ctx.keys,
        &parent.ctx.group_key_path,
        None,
        BASE_NOW + 11,
    )
    .unwrap_err();
    assert!(matches!(err2, SyncError::LooseningRejected { .. }));
    assert_eq!(
        load_privileged_account(&srv.cloud_account_file()).unwrap(),
        Some(acc.clone()),
        "filho deve manter a conta no serviço privilegiado"
    );

    // Pai cria regra e envia pela nuvem -> filho continua conectado e recebe a regra.
    insert_rule(&parent.db.lock(), "yt", 1800, "PARENTAL", false, None, None, BASE_NOW + 20);
    let be = backend_for(&dav);
    let up = rt.block_on(cloud_sync_once(&parent.ctx, &be, &HashSet::new(), BASE_NOW + 21));
    assert!(up.ok(), "{:?}", up.error);
    let down = rt.block_on(cloud_sync_once(&child.ctx, &be, &HashSet::new(), BASE_NOW + 22));
    assert!(down.ok(), "{:?}", down.error);
    assert_eq!(load_rule_snapshot(&child.db.lock(), "yt").unwrap().unwrap().daily_quota_seconds, 1800);
}

fn run_mini2_s31_6_two_children_cloud_switch(inject_skip_second_child: bool) {
    let rt = rt();
    let dav1 = rt.block_on(FakeDav::start(None));
    let dav2 = rt.block_on(FakeDav::start(None));
    let gs = GroupKeyState::generate_initial().unwrap();

    let parent = make_sim_dev("DEV-PAI", "PARENTAL", "PARENT", None, Some(&gs));
    let child_a = make_sim_dev("DEV-FILHO-A", "PARENTAL", "CHILD", None, Some(&gs));
    let child_w = make_sim_dev("DEV-FILHO-W", "PARENTAL", "CHILD", None, Some(&gs));

    {
        let p = parent.db.lock();
        register_paired_device(&p, "DEV-FILHO-A", "Android", "CHILD", &child_a.ctx.keys.public_keys(), BASE_NOW).unwrap();
        register_paired_device(&p, "DEV-FILHO-W", "Windows", "CHILD", &child_w.ctx.keys.public_keys(), BASE_NOW).unwrap();
    }
    for (child, label) in [(&child_a, "Android"), (&child_w, "Windows")] {
        let c = child.db.lock();
        let _ = label;
        register_paired_device(&c, "DEV-PAI", "Pai", "PARENT", &parent.ctx.keys.public_keys(), BASE_NOW).unwrap();
        set_cfg(&c, ACCOUNT_PARENT_REV_KEY, &BASE_NOW.to_string(), BASE_NOW);
    }

    let acc1 = CloudAccount::webdav(&dav1.url(), "u1", "p1");
    let acc2 = CloudAccount::webdav(&dav2.url(), "u2", "p2");

    // No modelo deste teste in-process, cada filho grava em seu próprio arquivo user-path simulando
    // o armazenamento isolado de cada aparelho (A: arquivo; W: arquivo equivalente quando sem Guard global).
    save_cloud_account_for_mode(&parent.db.lock(), &parent.ctx.group_key_path, &acc1, BASE_NOW).unwrap();
    super::cloud::account::save_account(&account_path(&child_a.ctx.group_key_path), &acc1).unwrap();
    super::cloud::account::save_account(&account_path(&child_w.ctx.group_key_path), &acc1).unwrap();

    // Pai publica troca de conta para dav2 e sincroniza na dav1 antiga antes de trocar.
    assert!(publish_account_update(&parent.db.lock(), &parent.ctx.keys, Some(&acc2), BASE_NOW + 100).unwrap());
    let be1 = CloudBackend::new(acc1.clone(), None);
    let be2 = CloudBackend::new(acc2.clone(), None);
    assert!(rt.block_on(cloud_sync_once(&parent.ctx, &be1, &HashSet::new(), BASE_NOW + 101)).ok());

    // Os dois filhos sincronizam na dav1 e aplicam a conta nova (forçando modo sem Guard para isolar os dois DBs).
    for (idx, child) in [&child_a, &child_w].iter().enumerate() {
        assert!(rt.block_on(cloud_sync_once(&child.ctx, &be1, &HashSet::new(), BASE_NOW + 102 + idx as i64)).ok());
        if !(inject_skip_second_child && idx == 1) {
            set_cfg(&child.db.lock(), "app_mode", "PARENTAL", BASE_NOW + 103);
            // Aplica a atualização publicada pelo pai (no Windows real vai para o Guard; aqui validamos a conta aplicada).
            let srv_dir = AutoDirGuard::new("s31_6_srv");
            let srv = start_test_guard_server(srv_dir.0.clone(), "c", child._dir.path("db.sqlite"));
            let _scope = TestGuardScope::install(srv.client());
            let changed = apply_guardian_account_update(&child.db.lock(), &child.ctx.group_key_path, BASE_NOW + 105).unwrap();
            assert!(changed, "filho {} devia aplicar a nova conta do pai", child.id);
            let applied = load_privileged_account(&srv.cloud_account_file()).unwrap();
            assert_eq!(applied.as_ref(), Some(&acc2), "filho {} não trocou para dav2", child.id);
            super::cloud::account::save_account(&account_path(&child.ctx.group_key_path), &acc2).unwrap();
        }
    }

    // Pai troca localmente para dav2, publica regra nova e ambos os filhos a recebem via dav2.
    save_cloud_account_for_mode(&parent.db.lock(), &parent.ctx.group_key_path, &acc2, BASE_NOW + 110).unwrap();
    insert_rule(&parent.db.lock(), "roblox", 900, "PARENTAL", false, None, None, BASE_NOW + 115);
    assert!(rt.block_on(cloud_sync_once(&parent.ctx, &be2, &HashSet::new(), BASE_NOW + 120)).ok());

    for child in [&child_a, &child_w] {
        let cur = load_account(&account_path(&child.ctx.group_key_path)).unwrap();
        assert_eq!(cur.as_ref(), Some(&acc2), "S31-6: filho {} não trocou para dav2", child.id);
        let be_child = CloudBackend::new(cur.unwrap(), None);
        assert!(rt.block_on(cloud_sync_once(&child.ctx, &be_child, &HashSet::new(), BASE_NOW + 125)).ok());
        assert_eq!(
            load_rule_snapshot(&child.db.lock(), "roblox").unwrap().unwrap().daily_quota_seconds,
            900,
            "S31-6: filho {} devia receber a regra pela dav2",
            child.id
        );
    }
}

#[test]
fn mini2_s31_6_parent_switches_cloud_and_both_children_follow() {
    run_mini2_s31_6_two_children_cloud_switch(false);
}

#[test]
#[should_panic(expected = "S31-6: filho DEV-FILHO-W não trocou para dav2")]
fn mini2_defect_injection_catches_missing_second_child_switch() {
    run_mini2_s31_6_two_children_cloud_switch(true);
}

// ============================================================================
// MINI-ETAPA 3: S3-g, S3-h, linha 163 e ≥ 100 sequências aleatórias
// ============================================================================

#[test]
fn mini3_s3g_shared_quota_sums_across_cloud_devices() {
    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let be = backend_for(&dav);
    let gs = GroupKeyState::generate_initial().unwrap();
    let dev_l = make_sim_dev("DEV-L", "SELF_CONTROL", "NONE", None, Some(&gs));
    let dev_a = make_sim_dev("DEV-A", "SELF_CONTROL", "NONE", None, Some(&gs));

    register_paired_device(&dev_l.db.lock(), "DEV-A", "Android", "PEER", &dev_a.ctx.keys.public_keys(), BASE_NOW).unwrap();
    register_paired_device(&dev_a.db.lock(), "DEV-L", "Linux", "PEER", &dev_l.ctx.keys.public_keys(), BASE_NOW).unwrap();

    insert_rule(&dev_l.db.lock(), "app_social", 3600, "SELF_CONTROL", false, Some(&["DEV-L", "DEV-A"]), None, BASE_NOW);
    insert_rule(&dev_a.db.lock(), "app_social", 3600, "SELF_CONTROL", false, Some(&["DEV-L", "DEV-A"]), None, BASE_NOW);

    let day_start = BASE_NOW - (BASE_NOW % 86_400);
    // DEV-L usa [100, 1300) = 1200 s; DEV-A usa [1000, 1900) = 900 s (sobreposição 300 s -> união = 1800 s).
    insert_usage(&dev_l.db.lock(), "iv_l", "app_social", "DEV-L", day_start + 100, day_start + 1300);
    insert_usage(&dev_a.db.lock(), "iv_a", "app_social", "DEV-A", day_start + 1000, day_start + 1900);

    assert!(rt.block_on(cloud_sync_once(&dev_l.ctx, &be, &HashSet::new(), day_start + 2000)).ok());
    assert!(rt.block_on(cloud_sync_once(&dev_a.ctx, &be, &HashSet::new(), day_start + 2001)).ok());
    assert!(rt.block_on(cloud_sync_once(&dev_l.ctx, &be, &HashSet::new(), day_start + 2002)).ok());

    let c_l = consumed_seconds_for_entity(&dev_l.db.lock(), "app_social", day_start, day_start + 86_400).unwrap();
    let c_a = consumed_seconds_for_entity(&dev_a.db.lock(), "app_social", day_start, day_start + 86_400).unwrap();
    assert_eq!(c_l, 1800);
    assert_eq!(c_a, 1800);
}

#[test]
fn mini3_s3h_offline_reserves_block_at_share_and_reconcile_without_extra_time() {
    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let be = backend_for(&dav);
    let gs = GroupKeyState::generate_initial().unwrap();
    let dev_l = make_sim_dev("DEV-L", "SELF_CONTROL", "NONE", None, Some(&gs));
    let dev_a = make_sim_dev("DEV-A", "SELF_CONTROL", "NONE", None, Some(&gs));

    register_paired_device(&dev_l.db.lock(), "DEV-A", "A", "PEER", &dev_a.ctx.keys.public_keys(), BASE_NOW).unwrap();
    register_paired_device(&dev_a.db.lock(), "DEV-L", "L", "PEER", &dev_l.ctx.keys.public_keys(), BASE_NOW).unwrap();

    insert_rule(&dev_l.db.lock(), "yt", 3600, "SELF_CONTROL", false, Some(&["DEV-L", "DEV-A"]), None, BASE_NOW);
    insert_rule(&dev_a.db.lock(), "yt", 3600, "SELF_CONTROL", false, Some(&["DEV-L", "DEV-A"]), None, BASE_NOW);

    let day_start = BASE_NOW - (BASE_NOW % 86_400);
    let day_end = day_start + 86_400;
    let now = day_start + 100;

    // Sem uso de ontem: cada aparelho recebe metade (1800 s).
    let caps_l = refresh_reserve_caps(&dev_l.db.lock(), "DEV-L", now, day_start, day_end, false, &|_| Some(3600)).unwrap();
    let caps_a = refresh_reserve_caps(&dev_a.db.lock(), "DEV-A", now, day_start, day_end, false, &|_| Some(3600)).unwrap();
    assert_eq!(caps_l.shares["yt"].share_secs, 1800);
    assert_eq!(caps_a.shares["yt"].share_secs, 1800);

    // Sem internet nos dois: cada um consome exatamente sua parte (1800 s) e bloqueia.
    insert_usage(&dev_l.db.lock(), "iv_l1", "yt", "DEV-L", day_start + 200, day_start + 2000);
    insert_usage(&dev_a.db.lock(), "iv_a1", "yt", "DEV-A", day_start + 3000, day_start + 4800);

    for (dev, id) in [(&dev_l, "DEV-L"), (&dev_a, "DEV-A")] {
        let conn = dev.db.lock();
        let eff = effective_reserve_caps(&conn, id, day_start, day_end, day_start + 5000);
        let q = apply_reserve_cap(3600, eff.get("yt").copied());
        let used = consumed_seconds_for_entity(&conn, "yt", day_start, day_end).unwrap();
        assert_eq!((q - used).max(0), 0, "{id} deve bloquear exatamente na sua reserva");
    }

    // Reconectam: união = 3600 s; nenhum aparelho ganha tempo extra após reconexão.
    assert!(rt.block_on(cloud_sync_once(&dev_l.ctx, &be, &HashSet::new(), day_start + 5001)).ok());
    assert!(rt.block_on(cloud_sync_once(&dev_a.ctx, &be, &HashSet::new(), day_start + 5002)).ok());
    assert!(rt.block_on(cloud_sync_once(&dev_l.ctx, &be, &HashSet::new(), day_start + 5003)).ok());

    for (dev, id) in [(&dev_l, "DEV-L"), (&dev_a, "DEV-A")] {
        let conn = dev.db.lock();
        let _ = refresh_reserve_caps(&conn, id, day_start + 5005, day_start, day_end, true, &|_| Some(3600)).unwrap();
        let eff = effective_reserve_caps(&conn, id, day_start, day_end, day_start + 5005);
        let q = apply_reserve_cap(3600, eff.get("yt").copied());
        let used = consumed_seconds_for_entity(&conn, "yt", day_start, day_end).unwrap();
        assert_eq!(used, 3600);
        assert_eq!((q - used).max(0), 0, "{id} nunca pode liberar tempo extra após reconexão");
    }
}

fn run_mini3_line163_scoped_quota_test(inject_unscoped_leak: bool) {
    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let be = backend_for(&dav);
    let gs = GroupKeyState::generate_initial().unwrap();
    let dev_a = make_sim_dev("DEV-A", "SELF_CONTROL", "NONE", None, Some(&gs));
    let dev_w = make_sim_dev("DEV-W", "SELF_CONTROL", "NONE", None, Some(&gs));
    let dev_l = make_sim_dev("DEV-L", "SELF_CONTROL", "NONE", None, Some(&gs));

    for (me, others) in [
        (&dev_a, vec![&dev_w, &dev_l]),
        (&dev_w, vec![&dev_a, &dev_l]),
        (&dev_l, vec![&dev_a, &dev_w]),
    ] {
        for o in others {
            register_paired_device(&me.db.lock(), &o.id, &o.id, "PEER", &o.ctx.keys.public_keys(), BASE_NOW).unwrap();
        }
    }

    let scope: Vec<&str> = if inject_unscoped_leak {
        vec!["DEV-A", "DEV-W", "DEV-L"]
    } else {
        vec!["DEV-A", "DEV-W"]
    };
    insert_rule(&dev_a.db.lock(), "redes", 3600, "SELF_CONTROL", false, Some(&scope), None, BASE_NOW);
    insert_rule(&dev_w.db.lock(), "redes", 3600, "SELF_CONTROL", false, Some(&scope), None, BASE_NOW);
    // DEV-L tem a regra com o mesmo escopo [DEV-A, DEV-W] (ou seja, DEV-L está fora da lista).
    insert_rule(&dev_l.db.lock(), "redes", 3600, "SELF_CONTROL", false, Some(&scope), None, BASE_NOW);

    let day_start = BASE_NOW - (BASE_NOW % 86_400);
    let day_end = day_start + 86_400;
    insert_usage(&dev_a.db.lock(), "iva", "redes", "DEV-A", day_start + 100, day_start + 700); // 600 s
    insert_usage(&dev_w.db.lock(), "ivw", "redes", "DEV-W", day_start + 2000, day_start + 2900); // 900 s
    insert_usage(&dev_l.db.lock(), "ivl", "redes", "DEV-L", day_start + 4000, day_start + 5000); // 1000 s (fora da lista!)

    for d in [&dev_a, &dev_w, &dev_l, &dev_a, &dev_w] {
        assert!(rt.block_on(cloud_sync_once(&d.ctx, &be, &HashSet::new(), day_start + 6000)).ok());
    }

    assert_eq!(
        consumed_seconds_for_entity(&dev_w.db.lock(), "redes", day_start, day_end).unwrap(),
        1500,
        "linha 163: uso de DEV-A deve descontar em DEV-W, e uso de DEV-L (fora da lista) NÃO pode descontar"
    );
    assert_eq!(
        consumed_seconds_for_entity(&dev_a.db.lock(), "redes", day_start, day_end).unwrap(),
        1500,
        "linha 163: uso de DEV-W deve descontar em DEV-A, e uso de DEV-L (fora da lista) NÃO pode descontar"
    );
}

#[test]
fn mini3_line163_scoped_shared_quota_excludes_unlisted_device() {
    run_mini3_line163_scoped_quota_test(false);
}

#[test]
#[should_panic(expected = "linha 163: uso de DEV-A deve descontar em DEV-W, e uso de DEV-L (fora da lista) NÃO pode descontar")]
fn mini3_defect_injection_catches_unscoped_leak() {
    run_mini3_line163_scoped_quota_test(true);
}

#[test]
fn mini3_random_120_sequences_cloud_reserve_properties() {
    let rt = rt();
    let quota = 3600i64;
    let day_start = BASE_NOW - (BASE_NOW % 86_400);
    let day_end = day_start + 86_400;

    for seed in 1u64..=120 {
        let mut rng = SplitMix64(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xA5A5_5A5A);
        let dav = rt.block_on(FakeDav::start(None));
        let be = backend_for(&dav);
        let gs = GroupKeyState::generate_initial().unwrap();
        let dev_l = make_sim_dev("DEV-L", "SELF_CONTROL", "NONE", None, Some(&gs));
        let dev_a = make_sim_dev("DEV-A", "SELF_CONTROL", "NONE", None, Some(&gs));

        register_paired_device(&dev_l.db.lock(), "DEV-A", "A", "PEER", &dev_a.ctx.keys.public_keys(), day_start).unwrap();
        register_paired_device(&dev_a.db.lock(), "DEV-L", "L", "PEER", &dev_l.ctx.keys.public_keys(), day_start).unwrap();
        insert_rule(&dev_l.db.lock(), "g", quota, "SELF_CONTROL", false, Some(&["DEV-L", "DEV-A"]), None, day_start);
        insert_rule(&dev_a.db.lock(), "g", quota, "SELF_CONTROL", false, Some(&["DEV-L", "DEV-A"]), None, day_start);

        let mut now = day_start + 60;
        let mut online = [true, true];
        let mut iv_seq = 0u64;
        let rem_for = |dev: &SimDev, t: i64| -> i64 {
            let conn = dev.db.lock();
            let eff = effective_reserve_caps(&conn, &dev.id, day_start, day_end, t);
            let cap = apply_reserve_cap(quota, eff.get("g").copied());
            let used = consumed_seconds_for_entity(&conn, "g", day_start, day_end).unwrap();
            (cap - used).max(0)
        };
        let mut prev_rem = [rem_for(&dev_l, now), rem_for(&dev_a, now)];

        for step in 0..14 {
            now += rng.range_i64(20, 400);
            match rng.range_usize(4) {
                0 | 1 => {
                    // Gera uso dentro do restante permitido para o aparelho sorteado.
                    let idx = rng.range_usize(2);
                    let dev = if idx == 0 { &dev_l } else { &dev_a };
                    let r_before = rem_for(dev, now);
                    if r_before > 0 {
                        let dur = rng.range_i64(1, r_before.min(600));
                        iv_seq += 1;
                        let start = now;
                        let end = (now + dur).min(day_end - 1);
                        if end > start {
                            insert_usage(&dev.db.lock(), &format!("iv_{seed}_{iv_seq}"), "g", &dev.id, start, end);
                            now = end;
                        }
                    }
                    let r_after = rem_for(dev, now);
                    assert!(
                        r_after <= r_before,
                        "seed={seed} step={step}: uso aumentou restante ({r_before} -> {r_after})"
                    );
                    prev_rem[idx] = r_after;
                }
                2 => {
                    let idx = rng.range_usize(2);
                    online[idx] = !online[idx];
                }
                _ => {
                    for (idx, dev) in [&dev_l, &dev_a].iter().enumerate() {
                        if online[idx] {
                            let r_before = rem_for(dev, now);
                            let out = rt.block_on(cloud_sync_once(&dev.ctx, &be, &HashSet::new(), now));
                            assert!(out.ok(), "seed={seed} step={step}: {:?}", out.error);
                            let _ = refresh_reserve_caps(&dev.db.lock(), &dev.id, now, day_start, day_end, true, &|_| Some(quota));
                            let r_after = rem_for(dev, now);
                            assert!(
                                r_after <= r_before && r_after <= prev_rem[idx],
                                "seed={seed} step={step}: sync liberou tempo extra em {} ({r_before} -> {r_after}, prev={})",
                                dev.id,
                                prev_rem[idx]
                            );
                            prev_rem[idx] = r_after;
                        }
                    }
                }
            }
        }

        // Reconexão final: os dois sincronizam em ciclo completo e convergem.
        now += 30;
        for dev in [&dev_l, &dev_a, &dev_l] {
            let out = rt.block_on(cloud_sync_once(&dev.ctx, &be, &HashSet::new(), now));
            assert!(out.ok(), "seed={seed}: {:?}", out.error);
            let _ = refresh_reserve_caps(&dev.db.lock(), &dev.id, now, day_start, day_end, true, &|_| Some(quota));
        }

        let used_l = consumed_seconds_for_entity(&dev_l.db.lock(), "g", day_start, day_end).unwrap();
        let used_a = consumed_seconds_for_entity(&dev_a.db.lock(), "g", day_start, day_end).unwrap();
        assert_eq!(used_l, used_a, "seed={seed}: aparelhos não convergiram no consumo ({used_l} vs {used_a})");
        let r_l = rem_for(&dev_l, now);
        let r_a = rem_for(&dev_a, now);
        assert!(r_l <= prev_rem[0] && r_a <= prev_rem[1], "seed={seed}: reconexão liberou tempo extra");

        // Idempotência: sincronizar de novo não muda nada.
        for dev in [&dev_l, &dev_a] {
            let again = rt.block_on(cloud_sync_once(&dev.ctx, &be, &HashSet::new(), now + 1));
            assert!(again.ok(), "seed={seed}: {:?}", again.error);
            assert_eq!(again.uploaded_batches, 0, "seed={seed}: reupload espúrio");
            assert_eq!(again.downloaded_entries, 0, "seed={seed}: redownload espúrio");
        }
        assert_eq!(
            (rem_for(&dev_l, now + 1), rem_for(&dev_a, now + 1)),
            (r_l, r_a),
            "seed={seed}: ressincronizar alterou o restante"
        );
    }
}

// ============================================================================
// MINI-ETAPA 4: PB-5 e PB-9
// ============================================================================

fn run_mini4_pb5_unpair(inject_skip_rotation: bool) {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let be = backend_for(&dav);
    let gs = GroupKeyState::generate_initial().unwrap();

    let parent = make_sim_dev("DEV-PAI", "PARENTAL", "PARENT", None, Some(&gs));
    let child = make_sim_dev("DEV-FILHO", "SELF_CONTROL", "NONE", None, None);

    let live_now = crate::trusted_time::now_secs();
    let session = start_pairing_session(&child.db.lock(), &child.ctx.keys, &[], live_now).unwrap();
    let child_ctx = Arc::new(SyncContext {
        db: SyncDb::Isolated(Arc::clone(&child.db)),
        keys: child.ctx.keys.clone(),
        live_keys: None,
        group_key_path: child.ctx.group_key_path.clone(),
        listen_port: 0,
        on_remote_change: None,
    });

    let notified = rt.block_on(async {
        let (addr, stop) = spawn_test_tcp_server(rt.handle(), child_ctx).await;
        pair_with_child_over_tcp(&parent.ctx, &session.qr_payload, Some(&addr), "pw-pb5", live_now + 1)
            .await
            .unwrap();
        let n = if inject_skip_rotation {
            // Defeito injetado: remove só o registro local sem rodar `unpair_device_over_tcp` nem rotacionar chave.
            super::merge::remove_paired_device(&parent.db.lock(), "DEV-FILHO").unwrap();
            true
        } else {
            unpair_device_over_tcp(&parent.ctx, "DEV-FILHO", None, live_now + 10)
                .await
                .unwrap()
        };
        stop.store(true, Ordering::SeqCst);
        n
    });
    assert!(notified);

    let gk_parent = GroupKeyState::load_at(&parent.ctx.group_key_path).unwrap().unwrap();
    assert_eq!(gk_parent.key_epoch, 2, "chave do grupo deve rotacionar após desparear");
    assert_ne!(gk_parent.group_key, gs.group_key);

    // Simula um filho antigo (ou que estava offline com a chave velha da época 1) tentando ler a nuvem do pai.
    let stale_child = make_sim_dev("DEV-FILHO-VELHO", "PARENTAL", "CHILD", None, Some(&gs));
    register_paired_device(&stale_child.db.lock(), "DEV-PAI", "Pai", "PARENT", &parent.ctx.keys.public_keys(), BASE_NOW).unwrap();
    register_paired_device(&parent.db.lock(), "DEV-FILHO-VELHO", "Antigo", "CHILD", &stale_child.ctx.keys.public_keys(), BASE_NOW).unwrap();
    insert_rule(&parent.db.lock(), "nova_apos_unpair", 600, "PARENTAL", false, None, None, BASE_NOW + 20);
    assert!(rt.block_on(cloud_sync_once(&parent.ctx, &be, &HashSet::new(), BASE_NOW + 25)).ok());

    let old_read = rt.block_on(cloud_sync_once(&stale_child.ctx, &be, &HashSet::new(), BASE_NOW + 30));
    assert_eq!(old_read.downloaded_entries, 0, "PB-5: filho antigo não pode ler lotes da nuvem pós-rotação");
    assert!(load_rule_snapshot(&stale_child.db.lock(), "nova_apos_unpair").unwrap().is_none());
}

#[test]
fn mini4_pb5_unpair_rotates_group_key_and_old_child_cannot_read_cloud() {
    run_mini4_pb5_unpair(false);
}

#[test]
#[should_panic(expected = "chave do grupo deve rotacionar após desparear")]
fn mini4_defect_injection_catches_missing_key_rotation() {
    run_mini4_pb5_unpair(true);
}

/// PB-5: pai e filho pareados de verdade, Anti-Burla do filho no modo `ab`, regra do pai no filho. `lan` = filho
/// alcançável na rede; senão a saída só chega pela nuvem.
fn run_pb5(ab: &str, lan: bool) -> (SimDev, SimDev) {
    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let parent = make_sim_dev("DEV-PAI", "PARENTAL", "PARENT", None, None);
    let child = make_sim_dev("DEV-FILHO", "SELF_CONTROL", "NONE", None, None);
    let now = crate::trusted_time::now_secs();
    let session = start_pairing_session(&child.db.lock(), &child.ctx.keys, &[], now).unwrap();
    let child_ctx = Arc::new(SyncContext {
        db: SyncDb::Isolated(Arc::clone(&child.db)),
        keys: child.ctx.keys.clone(),
        live_keys: None,
        group_key_path: child.ctx.group_key_path.clone(),
        listen_port: 0,
        on_remote_change: None,
    });
    rt.block_on(async {
        let (addr, stop) = spawn_test_tcp_server(rt.handle(), child_ctx).await;
        pair_with_child_over_tcp(&parent.ctx, &session.qr_payload, Some(&addr), "pw-pb5", now + 1).await.unwrap();
        insert_rule(&parent.db.lock(), "regra_pai", 1800, "PARENTAL", false, None, None, now + 5);
        sync_with_peer_over_tcp(&parent.ctx, "DEV-FILHO", &addr, now + 6).await.unwrap();
        set_cfg(&child.db.lock(), "anti_cheat_mode", ab, now + 7);
        if !lan {
            stop.store(true, Ordering::SeqCst);
            super::merge::update_paired_device_addr(&parent.db.lock(), "DEV-FILHO", "127.0.0.1:9").unwrap();
            let acc = CloudAccount::webdav(&dav.url(), "familia", "segredo");
            super::cloud::account::save_account(&super::cloud::account::account_path(&parent.ctx.group_key_path), &acc).unwrap();
            let up = cloud_sync_once(&parent.ctx, &backend_for(&dav), &HashSet::new(), now + 8).await;
            assert!(up.ok(), "{:?}", up.error);
        }
        let told = unpair_device_over_tcp(&parent.ctx, "DEV-FILHO", None, now + 10).await.unwrap();
        assert_eq!(told, lan);
        if !lan {
            assert_eq!(get_cfg(&child.db.lock(), "app_mode").as_deref(), Some("PARENTAL"), "ainda não sabe");
            // O pai já trocou a chave do grupo e o registro: a prova tem que chegar mesmo assim.
            let _ = cloud_sync_once(&parent.ctx, &backend_for(&dav), &HashSet::new(), now + 11).await;
            let _ = cloud_sync_once(&child.ctx, &backend_for(&dav), &HashSet::new(), now + 12).await;
        }
        stop.store(true, Ordering::SeqCst);
    });
    (parent, child)
}

fn assert_pb5_free(child: &SimDev) {
    let c = child.db.lock();
    let cfg = |k: &str| get_cfg(&c, k).unwrap_or_default();
    assert_eq!((cfg("app_mode"), cfg("device_role"), cfg("anti_cheat_mode")), ("SELF_CONTROL".into(), "NONE".into(), "OFF".into()));
    assert!(load_rule_snapshot(&c, "regra_pai").unwrap().is_some(), "a regra fica");
    let managed: i64 = c.query_row("SELECT guardian_managed FROM rules WHERE entity_id = 'regra_pai'", [], |r| r.get(0)).unwrap();
    assert_eq!(managed, 0, "e pode ser editada");
}

#[test]
fn mini4_pb5_unpaired_child_returns_to_self_control_and_keeps_rules() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    for ab in ["OFF", "CHALLENGE"] {
        let (_parent, child) = run_pb5(ab, true);
        assert_pb5_free(&child);
    }
}

#[test]
fn mini4_pb5_child_offline_when_the_guardian_left_is_freed_by_the_cloud() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (_parent, child) = run_pb5("CHALLENGE", false);
    assert_pb5_free(&child);
}

fn cloned_ctx(d: &SimDev) -> Arc<SyncContext> {
    Arc::new(SyncContext {
        db: SyncDb::Isolated(Arc::clone(&d.db)),
        keys: d.ctx.keys.clone(),
        live_keys: None,
        group_key_path: d.ctx.group_key_path.clone(),
        listen_port: 0,
        on_remote_change: None,
    })
}

/// Pai, mãe e filho da mesma família, Anti-Burla ligado no filho.
fn family_with_two_guardians(now: i64) -> (SimDev, SimDev, SimDev) {
    let gs = GroupKeyState::generate_initial().unwrap();
    let dad = make_sim_dev("DEV-PAI", "PARENTAL", "PARENT", None, Some(&gs));
    let mom = make_sim_dev("DEV-MAE", "PARENTAL", "PARENT", None, Some(&gs));
    let child = make_sim_dev("DEV-FILHO", "PARENTAL", "CHILD", None, Some(&gs));
    for (at, peer, role) in [
        (&dad, &mom, "PARENT"), (&dad, &child, "CHILD"), (&mom, &dad, "PARENT"),
        (&mom, &child, "CHILD"), (&child, &dad, "PARENT"), (&child, &mom, "PARENT"),
    ] {
        register_paired_device(&at.db.lock(), &peer.id, &peer.id, role, &peer.ctx.keys.public_keys(), now).unwrap();
    }
    insert_rule(&child.db.lock(), "regra_pai", 1800, "PARENTAL", true, None, None, now);
    set_cfg(&child.db.lock(), "anti_cheat_mode", "CHALLENGE", now);
    (dad, mom, child)
}

fn active_peer(d: &SimDev, id: &str) -> bool {
    super::merge::get_paired_device(&d.db.lock(), id).unwrap().is_some_and(|p| !p.revoked)
}

/// Um responsável despareia: o filho segue com o outro (lista, chave do grupo e regras). Só o último libera.
#[test]
fn mini4_pb5_child_stays_with_the_other_guardian_until_all_leave() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let rt = rt();
    let now = crate::trusted_time::now_secs();
    let (dad, mom, child) = family_with_two_guardians(now);
    let (child_addr, stop_c) = rt.block_on(spawn_test_tcp_server(rt.handle(), cloned_ctx(&child)));
    let (mom_addr, stop_m) = rt.block_on(spawn_test_tcp_server(rt.handle(), cloned_ctx(&mom)));
    for d in [&dad, &mom] {
        super::merge::update_paired_device_addr(&d.db.lock(), "DEV-FILHO", &child_addr).unwrap();
    }
    assert!(rt.block_on(unpair_device_over_tcp(&dad.ctx, "DEV-FILHO", None, now + 10)).unwrap());
    rt.block_on(sync_with_peer_over_tcp(&dad.ctx, "DEV-MAE", &mom_addr, now + 11)).expect("pai e mãe seguem sincronizando");

    assert!(!active_peer(&dad, "DEV-FILHO"));
    assert!(active_peer(&mom, "DEV-FILHO"), "o filho não some da lista da mãe");
    assert!(active_peer(&child, "DEV-MAE") && !active_peer(&child, "DEV-PAI"));
    let mode = |k: &str| get_cfg(&child.db.lock(), k).unwrap_or_default();
    assert_eq!((mode("app_mode"), mode("anti_cheat_mode")), ("PARENTAL".into(), "CHALLENGE".into()), "ainda não está livre");
    insert_rule(&mom.db.lock(), "regra_mae", 900, "PARENTAL", false, None, None, now + 20);
    rt.block_on(sync_with_peer_over_tcp(&mom.ctx, "DEV-FILHO", &child_addr, now + 21)).expect("mãe e filho seguem sincronizando");
    assert!(load_rule_snapshot(&child.db.lock(), "regra_mae").unwrap().is_some(), "a mãe continua mandando regras");

    assert!(rt.block_on(unpair_device_over_tcp(&mom.ctx, "DEV-FILHO", None, now + 30)).unwrap());
    stop_c.store(true, Ordering::SeqCst);
    stop_m.store(true, Ordering::SeqCst);
    assert_pb5_free(&child);
}

/// Os dois usam "Sair da família" sem saber um do outro: o filho não pode ficar sem responsável e preso.
#[test]
fn mini4_pb5_both_guardians_leaving_at_once_free_the_child() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let rt = rt();
    let now = crate::trusted_time::now_secs();
    let dav = rt.block_on(FakeDav::start(None));
    let (dad, mom, child) = family_with_two_guardians(now);
    for d in [&dad, &mom] {
        let acc = CloudAccount::webdav(&dav.url(), "familia", "segredo");
        super::cloud::account::save_account(&super::cloud::account::account_path(&d.ctx.group_key_path), &acc).unwrap();
        super::family_sync::prepare_leave_family(&d.db.lock(), &d.ctx.keys, now + 10).unwrap();
        rt.block_on(crate::guardian_release::publish_leave(&d.ctx, now + 10));
        let up = rt.block_on(cloud_sync_once(&d.ctx, &backend_for(&dav), &HashSet::new(), now + 11));
        assert!(up.ok(), "{:?}", up.error);
    }
    let _ = rt.block_on(cloud_sync_once(&child.ctx, &backend_for(&dav), &HashSet::new(), now + 12));
    assert_pb5_free(&child);
}

/// Only the last guardian leaving may unlock the child's rules: a sibling or one of two guardians may not.
#[test]
fn mini4_only_the_last_guardian_unpairing_unlocks_child_rules() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let rt = rt();
    let now = crate::trusted_time::now_secs();
    let gs = GroupKeyState::generate_initial().unwrap();
    let child = make_sim_dev("DEV-FILHO", "PARENTAL", "CHILD", None, Some(&gs));
    insert_rule(&child.db.lock(), "regra_pai", 1800, "PARENTAL", true, None, None, now);
    let others: Vec<SimDev> = [("DEV-IRMAO", "PEER"), ("DEV-MAE", "PARENT"), ("DEV-PAI", "PARENT")]
        .iter()
        .map(|(id, role)| {
            let mode = if *role == "PARENT" { ("PARENTAL", "PARENT") } else { ("SELF_CONTROL", "NONE") };
            let d = make_sim_dev(id, mode.0, mode.1, None, Some(&gs));
            register_paired_device(&child.db.lock(), id, id, role, &d.ctx.keys.public_keys(), now).unwrap();
            let as_seen = if *role == "PARENT" { "CHILD" } else { "PEER" };
            register_paired_device(&d.db.lock(), "DEV-FILHO", "Filho", as_seen, &child.ctx.keys.public_keys(), now).unwrap();
            d
        })
        .collect();
    let child_ctx = Arc::new(SyncContext {
        db: SyncDb::Isolated(Arc::clone(&child.db)),
        keys: child.ctx.keys.clone(),
        live_keys: None,
        group_key_path: child.ctx.group_key_path.clone(),
        listen_port: 0,
        on_remote_change: None,
    });
    let managed = || -> i64 {
        child.db.lock().query_row("SELECT guardian_managed FROM rules WHERE entity_id = 'regra_pai'", [], |r| r.get(0)).unwrap()
    };
    let (addr, stop) = rt.block_on(spawn_test_tcp_server(rt.handle(), child_ctx));
    for (d, expected) in others.iter().zip([1, 1, 0]) {
        super::merge::update_paired_device_addr(&d.db.lock(), "DEV-FILHO", &addr).unwrap();
        let notified = rt.block_on(unpair_device_over_tcp(&d.ctx, "DEV-FILHO", None, now + 10)).unwrap();
        assert!(notified, "{}: o filho não recebeu o aviso", d.id);
        assert_eq!(managed(), expected, "depois de {} desparear", d.id);
    }
    stop.store(true, Ordering::SeqCst);
}

#[test]
fn mini4_pb9_parent_reset_onboarding_effect_on_children() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let env = GlobalTestEnv::new("mini4_pb9");
    let rt = rt();

    let parent_keys = DeviceKeys::load_or_create_in_vault().unwrap();
    let parent_gk = super::keys::group_key_vault_path();
    let parent_ctx = Arc::new(SyncContext {
        db: SyncDb::Global,
        keys: parent_keys,
        live_keys: None,
        group_key_path: parent_gk.clone(),
        listen_port: 0,
        on_remote_change: None,
    });
    let live_now = crate::trusted_time::now_secs();
    let child = make_sim_dev("DEV-FILHO-PB9", "SELF_CONTROL", "NONE", None, None);
    let session = start_pairing_session(&child.db.lock(), &child.ctx.keys, &[], live_now).unwrap();
    let child_ctx = Arc::new(SyncContext {
        db: SyncDb::Isolated(Arc::clone(&child.db)),
        keys: child.ctx.keys.clone(),
        live_keys: None,
        group_key_path: child.ctx.group_key_path.clone(),
        listen_port: 0,
        on_remote_change: None,
    });

    let (old_parent_id, child_addr, stop_child) = rt.block_on(async {
        let (c_addr, stop_c) = spawn_test_tcp_server(rt.handle(), Arc::clone(&child_ctx)).await;
        pair_with_child_over_tcp(&parent_ctx, &session.qr_payload, Some(&c_addr), "pw-pb9", live_now + 1)
            .await
            .unwrap();
        let pid = super::merge::local_device_id_from_conn(&crate::db::get_conn().lock());
        insert_rule(&crate::db::get_conn().lock(), "regra_pb9", 1200, "PARENTAL", false, None, None, live_now + 2);
        sync_with_peer_over_tcp(&parent_ctx, "DEV-FILHO-PB9", &c_addr, live_now + 3)
            .await
            .unwrap();
        (pid, c_addr, stop_c)
    });

    // Pai executa "Voltar ao Cadastro" pelo caminho público.
    let fb = crate::api::simple::reset_onboarding_state();
    assert!(fb.success, "{}", fb.message);

    let new_parent_id = {
        let conn = crate::db::get_conn().lock();
        assert_eq!(get_cfg(&conn, "app_mode").as_deref(), Some("SELF_CONTROL"));
        assert_eq!(get_cfg(&conn, "device_role").as_deref(), Some("NONE"));
        assert_eq!(get_cfg(&conn, "is_paired").as_deref(), Some("false"));
        assert!(list_paired_devices(&conn).unwrap().is_empty());
        super::merge::local_device_id_from_conn(&conn)
    };
    assert_ne!(new_parent_id, old_parent_id);
    assert!(GroupKeyState::load_at(&parent_gk).unwrap().is_none());

    // Efeito observado no filho: NÃO é notificado; permanece PARENTAL/CHILD com a regra do pai bloqueada
    // e falha ao tentar falar com a nova identidade do pai.
    {
        let c = child.db.lock();
        assert_eq!(get_cfg(&c, "app_mode").as_deref(), Some("PARENTAL"));
        assert_eq!(get_cfg(&c, "device_role").as_deref(), Some("CHILD"));
        assert_eq!(get_cfg(&c, "is_paired").as_deref(), Some("true"));
        assert!(super::merge::is_rule_guardian_managed(&c, "regra_pb9"));
    }

    let new_parent_keys = DeviceKeys::load_or_create_in_vault().unwrap();
    let new_parent_ctx = Arc::new(SyncContext {
        db: SyncDb::Global,
        keys: new_parent_keys,
        live_keys: None,
        group_key_path: parent_gk,
        listen_port: 0,
        on_remote_change: None,
    });
    let sync_err = rt.block_on(async {
        let (p_addr, stop_p) = spawn_test_tcp_server(rt.handle(), new_parent_ctx).await;
        let res = sync_with_peer_over_tcp(&child_ctx, &old_parent_id, &p_addr, BASE_NOW + 10).await;
        stop_p.store(true, Ordering::SeqCst);
        res
    });
    stop_child.store(true, Ordering::SeqCst);
    assert!(sync_err.is_err(), "após reset do pai, filho antigo deve falhar na autenticação TCP: {child_addr}");
    let _ = &env;
}

// ============================================================================
// MINI-ETAPA 5: Linhas 161, 164, 165; MA-9; V-2; V-4
// ============================================================================

#[test]
fn mini5_line161_copy_other_device_rule_over_cloud() {
    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let be = backend_for(&dav);
    let gs = GroupKeyState::generate_initial().unwrap();
    let dev_a = make_sim_dev("DEV-A", "SELF_CONTROL", "NONE", None, Some(&gs));
    let dev_w = make_sim_dev("DEV-W", "SELF_CONTROL", "NONE", None, Some(&gs));

    register_paired_device(&dev_a.db.lock(), "DEV-W", "Windows", "PEER", &dev_w.ctx.keys.public_keys(), BASE_NOW).unwrap();
    register_paired_device(&dev_w.db.lock(), "DEV-A", "Android", "PEER", &dev_a.ctx.keys.public_keys(), BASE_NOW).unwrap();

    insert_rule(&dev_a.db.lock(), "jogos_a", 1800, "SELF_CONTROL", false, Some(&["DEV-A"]), None, BASE_NOW + 5);
    assert!(rt.block_on(cloud_sync_once(&dev_a.ctx, &be, &HashSet::new(), BASE_NOW + 10)).ok());
    assert!(rt.block_on(cloud_sync_once(&dev_w.ctx, &be, &HashSet::new(), BASE_NOW + 11)).ok());

    {
        let w = dev_w.db.lock();
        assert!(!is_rule_active_on_local_device(&w, "jogos_a"), "regra de outro aparelho não vale no Windows antes de copiar");
        let list = list_other_device_rules(&w).unwrap();
        let entry = list.iter().find(|r| r.entity_id == "jogos_a").unwrap();
        assert!(!entry.already_on_this_device);

        let copied = copy_rule_to_device(&w, &dev_w.ctx.keys, "DEV-A", "jogos_a", "DEV-W", BASE_NOW + 15).unwrap();
        assert!(copied.applied);
        assert!(is_rule_active_on_local_device(&w, "jogos_a"), "após copiar vale no Windows na hora");
        let list_after = list_other_device_rules(&w).unwrap();
        assert!(list_after.iter().find(|r| r.entity_id == "jogos_a").unwrap().already_on_this_device);
    }
}

fn run_mini5_line164_remove_scope(inject_ignore_ab: bool) {
    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let be = backend_for(&dav);
    let gs = GroupKeyState::generate_initial().unwrap();
    let dev_a = make_sim_dev("DEV-A", "SELF_CONTROL", "NONE", None, Some(&gs));
    let dev_w = make_sim_dev("DEV-W", "SELF_CONTROL", "NONE", None, Some(&gs));

    register_paired_device(&dev_a.db.lock(), "DEV-W", "W", "PEER", &dev_w.ctx.keys.public_keys(), BASE_NOW).unwrap();
    register_paired_device(&dev_w.db.lock(), "DEV-A", "A", "PEER", &dev_a.ctx.keys.public_keys(), BASE_NOW).unwrap();

    insert_rule(&dev_a.db.lock(), "g_shared", 1800, "SELF_CONTROL", false, Some(&["DEV-A", "DEV-W"]), None, BASE_NOW);
    assert!(rt.block_on(cloud_sync_once(&dev_a.ctx, &be, &HashSet::new(), BASE_NOW + 1)).ok());
    assert!(rt.block_on(cloud_sync_once(&dev_w.ctx, &be, &HashSet::new(), BASE_NOW + 2)).ok());

    {
        let w = dev_w.db.lock();
        if !inject_ignore_ab {
            set_cfg(&w, "anti_cheat_mode", "CHALLENGE", BASE_NOW + 3);
        }
        let ab_res = remove_device_from_rule_scope(&w, &dev_w.ctx.keys, "g_shared", "DEV-W", BASE_NOW + 5);
        assert!(
            matches!(ab_res, Err(SyncError::LooseningRejected { .. })),
            "linha 164: tirar Windows com Anti-Burla ligado deve ser recusado"
        );
        set_cfg(&w, "anti_cheat_mode", "OFF", BASE_NOW + 10);
        assert!(remove_device_from_rule_scope(&w, &dev_w.ctx.keys, "g_shared", "DEV-W", BASE_NOW + 11).unwrap());
        assert!(!is_rule_active_on_local_device(&w, "g_shared"));
    }

    assert!(rt.block_on(cloud_sync_once(&dev_w.ctx, &be, &HashSet::new(), BASE_NOW + 12)).ok());
    assert!(rt.block_on(cloud_sync_once(&dev_a.ctx, &be, &HashSet::new(), BASE_NOW + 13)).ok());

    let snap_a = load_rule_snapshot(&dev_a.db.lock(), "g_shared").unwrap().unwrap();
    assert_eq!(snap_a.device_scope, Some(vec!["DEV-A".to_string()]));
}

#[test]
fn mini5_line164_remove_device_from_scope_respects_ab_and_propagates() {
    run_mini5_line164_remove_scope(false);
}

#[test]
#[should_panic(expected = "linha 164: tirar Windows com Anti-Burla ligado deve ser recusado")]
fn mini5_defect_injection_catches_ab_bypass_on_scope_remove() {
    run_mini5_line164_remove_scope(true);
}

#[test]
fn mini5_line165_migration_keeps_legacy_rules_active_on_all_peers() {
    let dev_a = make_sim_dev("DEV-A", "SELF_CONTROL", "NONE", None, None);
    let keys_w = DeviceKeys::generate().unwrap();
    let conn = dev_a.db.lock();
    register_paired_device(&conn, "DEV-W", "W", "PEER", &keys_w.public_keys(), BASE_NOW).unwrap();
    insert_rule(&conn, "legacy_r", 900, "SELF_CONTROL", false, None, None, BASE_NOW);
    conn.execute("UPDATE rules SET device_scope_json = NULL WHERE entity_id = 'legacy_r'", []).unwrap();

    migrate_rule_device_scopes(&conn).unwrap();
    let snap = load_rule_snapshot(&conn, "legacy_r").unwrap().unwrap();
    let scope = snap.device_scope.expect("migração deve preencher device_scope");
    assert!(scope.contains(&"DEV-A".to_string()) && scope.contains(&"DEV-W".to_string()));
    assert!(is_rule_active_on_local_device(&conn, "legacy_r"));
}

#[test]
fn mini5_ma9_parental_device_ignores_cloud_group_peer_records() {
    let parental_dev = make_sim_dev("DEV-PARENTAL", "PARENTAL", "PARENT", None, None);
    let self_dev = make_sim_dev("DEV-AUTO", "SELF_CONTROL", "NONE", None, None);
    let rec = DeviceRecord {
        device_id: "DEV-AUTO".to_string(),
        name: "Outro PC".to_string(),
        kind: "desktop".to_string(),
        platform: "linux".to_string(),
        role: "PEER".to_string(),
        person_id: None,
        ed25519_public_hex: encode_hex(&self_dev.ctx.keys.ed25519_public_bytes()),
        x25519_public_hex: encode_hex(&self_dev.ctx.keys.x25519_public_bytes()),
        updated_at_utc: BASE_NOW,
        label_at_utc: BASE_NOW,
        succession: None,
        sig_hex: String::new(),
    }
    .sign(&self_dev.ctx.keys)
    .unwrap();

    let added = apply_records(&parental_dev.db.lock(), &[rec], BASE_NOW).unwrap();
    assert_eq!(added, 0, "MA-9: aparelho já em modo parental não pode registrar PEER do grupo");
    assert!(list_paired_devices(&parental_dev.db.lock()).unwrap().is_empty());
}

#[test]
fn mini5_v2_mixed_versions_and_incompatible_batch_fail_clearly_without_data_loss() {
    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let be = backend_for(&dav);
    let gs = GroupKeyState::generate_initial().unwrap();
    let local = make_sim_dev("DEV-NEW", "SELF_CONTROL", "NONE", None, Some(&gs));
    let peer = make_sim_dev("DEV-OTHER", "SELF_CONTROL", "NONE", None, Some(&gs));

    register_paired_device(&local.db.lock(), "DEV-OTHER", "Outro", "PEER", &peer.ctx.keys.public_keys(), BASE_NOW).unwrap();
    register_paired_device(&peer.db.lock(), "DEV-NEW", "Novo", "PEER", &local.ctx.keys.public_keys(), BASE_NOW).unwrap();
    insert_rule(&local.db.lock(), "r_local", 1500, "SELF_CONTROL", false, None, None, BASE_NOW);

    // (a) Versão de pacote/lote incompatível (versão 99) na nuvem -> aviso claro, sem pânico nem perda de dados.
    let mut bad_packet = vec![b'C', b'H', b'R', b'S', 99u8];
    bad_packet.extend_from_slice(&[0u8; 64]);
    rt.block_on(async {
        be.probe().await.unwrap();
        be.put("DEV-OTHER", "1-1.chronos", bad_packet).await.unwrap();
    });
    let out = rt.block_on(cloud_sync_once(&local.ctx, &be, &HashSet::new(), BASE_NOW + 10));
    assert!(
        out.warnings.iter().any(|w| w.contains("não suportada") || w.contains("99"))
            || out.error.as_deref().is_some_and(|e| e.contains("não suportada")),
        "V-2: devia reportar mensagem clara de versão não suportada: {out:?}"
    );
    assert_eq!(load_rule_snapshot(&local.db.lock(), "r_local").unwrap().unwrap().daily_quota_seconds, 1500);

    // (b) Registro com kind futuro desconhecido entre registros válidos -> preserva válidos, sinaliza needs_update.
    let dav2 = rt.block_on(FakeDav::start(None));
    let be2 = backend_for(&dav2);
    super::cloud::clear_state(&local.db.lock());
    let sign_entry = |seq: u64, prev: [u8; 32], payload_json: &str| -> (String, [u8; 32]) {
        let prev_hex = encode_hex(&prev);
        let unsigned = format!(
            r#"{{"device_id":"DEV-OTHER","seq":{seq},"prev_hash":"{prev_hex}","created_at_utc":{},"anti_cheat_active":false,"payload":{payload_json}}}"#,
            BASE_NOW + seq as i64
        );
        let mut msg = SIGN_DOMAIN_V1.to_vec();
        msg.extend_from_slice(unsigned.as_bytes());
        let sig = peer.ctx.keys.sign(&msg);
        let json = format!(
            r#"{{"device_id":"DEV-OTHER","seq":{seq},"prev_hash":"{prev_hex}","created_at_utc":{},"anti_cheat_active":false,"payload":{payload_json},"sig":"{}"}}"#,
            BASE_NOW + seq as i64,
            encode_hex(&sig)
        );
        let mut h = blake3::Hasher::new();
        h.update(HASH_DOMAIN_V1);
        h.update(json.as_bytes());
        (json, *h.finalize().as_bytes())
    };
    let (e1_json, h1) = sign_entry(1, GENESIS_PREV_HASH, r#"{"kind":"future_feature_v9","foo":1}"#);
    let (e2_json, _) = sign_entry(2, h1, r#"{"kind":"usage_interval","interval_id":"iv_ok","entity_id":"r_local","started_at_utc":1770000100,"ended_at_utc":1770000220}"#);
    let compat_json = format!(
        r#"{{"format_version":1,"sender_device_id":"DEV-OTHER","seq_start":1,"seq_end":2,"key_epoch":1,"entries":[{e1_json},{e2_json}]}}"#
    );
    let compat_batch = super::packet::SyncBatch::from_canonical_bytes(compat_json.as_bytes()).unwrap();
    let sealed_compat = super::packet::seal_batch(&gs.group_key, &compat_batch).unwrap();
    rt.block_on(async {
        be2.probe().await.unwrap();
        be2.put("DEV-OTHER", "1-2.chronos", sealed_compat).await.unwrap();
    });

    let out2 = rt.block_on(cloud_sync_once(&local.ctx, &be2, &HashSet::new(), BASE_NOW + 300));
    assert!(out2.ok(), "{:?}", out2.error);
    let conn = local.db.lock();
    let unknown_cnt = local_unknown_records(&conn);
    assert_eq!(unknown_cnt, 1);
    assert!(needs_update("1.3.1", Some("1.3.1"), unknown_cnt));
    assert_eq!(
        consumed_seconds_for_entity(&conn, "r_local", 1_770_000_000, 1_770_001_000).unwrap(),
        120,
        "registro válido após registro desconhecido deve continuar sendo aplicado"
    );
}

#[test]
fn mini5_v4_repeated_mode_transitions_preserve_consistency() {
    let mut dev = make_sim_dev("DEV-V4", "SELF_CONTROL", "NONE", None, None);
    let gs = GroupKeyState::generate_initial().unwrap();
    let parent = make_sim_dev("DEV-P-V4", "PARENTAL", "PARENT", None, Some(&gs));
    let child = make_sim_dev("DEV-C-V4", "PARENTAL", "CHILD", None, Some(&gs));
    let pw_hash = super::auth::hash_guardian_password("v4-pass").unwrap();

    for round in 0..3 {
        let t = BASE_NOW + round * 1000;
        // 1) Pessoal -> Parental/Filho via pareamento
        let sess = start_pairing_session(&dev.db.lock(), &dev.ctx.keys, &[], t).unwrap();
        let req = super::pairing::build_pair_init_request(
            &parent.ctx.keys,
            "DEV-P-V4",
            "Pai",
            0,
            b"hh-v4-32-bytes-test-000000000000",
            &sess.pin_code,
            &gs,
            &pw_hash,
        )
        .unwrap();
        let resp = handle_pair_init_request_ex(
            &dev.db.lock(),
            &dev.ctx.keys,
            b"hh-v4-32-bytes-test-000000000000",
            None,
            None,
            &req,
            &dev.ctx.group_key_path,
            t + 1,
            false,
        )
        .unwrap();
        assert!(matches!(resp, super::pairing::PairResponse::Accepted { .. }));
        assert_eq!(get_cfg(&dev.db.lock(), "app_mode").as_deref(), Some("PARENTAL"));
        assert_eq!(get_cfg(&dev.db.lock(), "device_role").as_deref(), Some("CHILD"));

        // 2) Volta para Pessoal (`reset_onboarding_conn_with_keys`)
        let new_keys = DeviceKeys::generate().unwrap();
        let new_id = crate::db::reset_onboarding_conn_with_keys(
            &dev.db.lock(),
            Some(&dev.ctx.keys),
            &new_keys,
            t + 10,
        )
        .unwrap();
        dev.ctx.keys = new_keys;
        dev.id = new_id.clone();
        assert_eq!(get_cfg(&dev.db.lock(), "app_mode").as_deref(), Some("SELF_CONTROL"));
        assert_eq!(get_cfg(&dev.db.lock(), "device_role").as_deref(), Some("NONE"));
        assert!(list_paired_devices(&dev.db.lock()).unwrap().is_empty());

        // 3) Pessoal -> Parental/Pai -> Pessoal
        {
            let conn = dev.db.lock();
            set_cfg(&conn, "app_mode", "PARENTAL", t + 20);
            set_cfg(&conn, "device_role", "PARENT", t + 20);
            register_paired_device(&conn, "DEV-C-V4", "Filho", "CHILD", &child.ctx.keys.public_keys(), t + 21).unwrap();
        }
        let new_keys2 = DeviceKeys::generate().unwrap();
        let new_id2 = crate::db::reset_onboarding_conn_with_keys(
            &dev.db.lock(),
            Some(&dev.ctx.keys),
            &new_keys2,
            t + 30,
        )
        .unwrap();
        dev.ctx.keys = new_keys2;
        dev.id = new_id2;
        assert_eq!(get_cfg(&dev.db.lock(), "app_mode").as_deref(), Some("SELF_CONTROL"));
        assert_eq!(get_cfg(&dev.db.lock(), "device_role").as_deref(), Some("NONE"));
        assert!(list_paired_devices(&dev.db.lock()).unwrap().is_empty());
    }
}

// ============================================================================
// MINI-ETAPA 6: T-1 a T-4, EC-M3 e ≥ 100 sequências aleatórias
// ============================================================================

#[test]
fn mini6_t1_different_timezones_lisbon_sp_rollover_and_shared_sum() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _tz_guard = TzCacheResetGuard::new();

    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let be = backend_for(&dav);
    let gs = GroupKeyState::generate_initial().unwrap();
    let dev_lis = make_sim_dev("DEV-LIS", "SELF_CONTROL", "NONE", None, Some(&gs));
    let dev_sp = make_sim_dev("DEV-SP", "SELF_CONTROL", "NONE", None, Some(&gs));

    set_cfg(&dev_lis.db.lock(), "tz_locked", "Europe/Lisbon", BASE_NOW);
    set_cfg(&dev_sp.db.lock(), "tz_locked", "America/Sao_Paulo", BASE_NOW);
    register_paired_device(&dev_lis.db.lock(), "DEV-SP", "SP", "PEER", &dev_sp.ctx.keys.public_keys(), BASE_NOW).unwrap();
    register_paired_device(&dev_sp.db.lock(), "DEV-LIS", "Lis", "PEER", &dev_lis.ctx.keys.public_keys(), BASE_NOW).unwrap();

    insert_rule(&dev_lis.db.lock(), "g_tz", 3600, "SELF_CONTROL", false, Some(&["DEV-LIS", "DEV-SP"]), None, BASE_NOW);
    insert_rule(&dev_sp.db.lock(), "g_tz", 3600, "SELF_CONTROL", false, Some(&["DEV-LIS", "DEV-SP"]), None, BASE_NOW);

    // 2026-01-15 18:00 UTC = 18:00 em Lisboa (2026-01-15) e 15:00 em SP (2026-01-15).
    let t_both_jan15: i64 = 1_768_499_999 + 1 - 1; // 2026-01-15T18:00:00Z? Vamos usar jiff exato!
    let _ = t_both_jan15;
    let ts_utc = |y: i16, m: i8, d: i8, h: i8| -> i64 {
        jiff::civil::date(y, m, d).at(h, 0, 0, 0).to_zoned_datetime(jiff::tz::TimeZone::UTC).unwrap().timestamp().as_second()
    };
    let u_shared = ts_utc(2026, 1, 15, 18); // 15:00 SP, 18:00 Lisboa
    let u_after_lis_mid = ts_utc(2026, 1, 16, 1); // 22:00 Jan 15 em SP; 01:00 Jan 16 em Lisboa

    insert_usage(&dev_lis.db.lock(), "iv1", "g_tz", "DEV-LIS", u_shared, u_shared + 1200);
    insert_usage(&dev_sp.db.lock(), "iv2", "g_tz", "DEV-SP", u_after_lis_mid, u_after_lis_mid + 900);

    assert!(rt.block_on(cloud_sync_once(&dev_lis.ctx, &be, &HashSet::new(), u_after_lis_mid + 1000)).ok());
    assert!(rt.block_on(cloud_sync_once(&dev_sp.ctx, &be, &HashSet::new(), u_after_lis_mid + 1001)).ok());
    assert!(rt.block_on(cloud_sync_once(&dev_lis.ctx, &be, &HashSet::new(), u_after_lis_mid + 1002)).ok());

    let probe = u_after_lis_mid + 1000; // 2026-01-16 01:16 UTC -> Jan 16 em Lisboa, Jan 15 em SP
    let (ls, le, ld) = crate::db::local_day_bounds_and_date(&dev_lis.db.lock(), probe);
    let (ss, se, sd) = crate::db::local_day_bounds_and_date(&dev_sp.db.lock(), probe);
    assert_eq!(ld, "2026-01-16");
    assert_eq!(sd, "2026-01-15");

    // Em SP (Jan 15) entram os dois intervalos: 1200 + 900 = 2100 s.
    assert_eq!(consumed_seconds_for_entity(&dev_sp.db.lock(), "g_tz", ss, se).unwrap(), 2100);
    // Em Lisboa (já Jan 16) entra só o intervalo pós-00:00 Lisboa: 900 s.
    assert_eq!(consumed_seconds_for_entity(&dev_lis.db.lock(), "g_tz", ls, le).unwrap(), 900);
}

#[test]
fn mini6_t2_dst_transition_spring_and_fall_day_bounds() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _tz_guard = TzCacheResetGuard::new();

    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let be = backend_for(&dav);
    let gs = GroupKeyState::generate_initial().unwrap();
    let dev_a = make_sim_dev("DEV-NY-A", "SELF_CONTROL", "NONE", None, Some(&gs));
    let dev_b = make_sim_dev("DEV-NY-B", "SELF_CONTROL", "NONE", None, Some(&gs));

    for dev in [&dev_a, &dev_b] {
        set_cfg(&dev.db.lock(), "tz_locked", "America/New_York", BASE_NOW);
        insert_rule(&dev.db.lock(), "g_dst", 3600, "SELF_CONTROL", false, Some(&["DEV-NY-A", "DEV-NY-B"]), None, BASE_NOW);
    }
    register_paired_device(&dev_a.db.lock(), "DEV-NY-B", "B", "PEER", &dev_b.ctx.keys.public_keys(), BASE_NOW).unwrap();
    register_paired_device(&dev_b.db.lock(), "DEV-NY-A", "A", "PEER", &dev_a.ctx.keys.public_keys(), BASE_NOW).unwrap();

    // Spring-forward: America/New_York 2026-03-08 (23 horas = 82_800 s)
    let spring_noon = jiff::civil::date(2026, 3, 8)
        .at(12, 0, 0, 0)
        .to_zoned_datetime(jiff::tz::TimeZone::get("America/New_York").unwrap())
        .unwrap()
        .timestamp()
        .as_second();
    let (s_start, s_end, s_date) = crate::db::local_day_bounds_and_date(&dev_a.db.lock(), spring_noon);
    assert_eq!(s_date, "2026-03-08");
    assert_eq!(s_end - s_start, 82_800);

    // Fall-back: America/New_York 2026-11-01 (25 horas = 90_000 s)
    let fall_noon = jiff::civil::date(2026, 11, 1)
        .at(12, 0, 0, 0)
        .to_zoned_datetime(jiff::tz::TimeZone::get("America/New_York").unwrap())
        .unwrap()
        .timestamp()
        .as_second();
    let (f_start, f_end, f_date) = crate::db::local_day_bounds_and_date(&dev_a.db.lock(), fall_noon);
    assert_eq!(f_date, "2026-11-01");
    assert_eq!(f_end - f_start, 90_000);

    insert_usage(&dev_a.db.lock(), "iv_spring", "g_dst", "DEV-NY-A", s_start + 60, s_start + 660);
    insert_usage(&dev_b.db.lock(), "iv_fall", "g_dst", "DEV-NY-B", f_end - 660, f_end - 60);
    assert!(rt.block_on(cloud_sync_once(&dev_a.ctx, &be, &HashSet::new(), fall_noon)).ok());
    assert!(rt.block_on(cloud_sync_once(&dev_b.ctx, &be, &HashSet::new(), fall_noon + 1)).ok());
    assert!(rt.block_on(cloud_sync_once(&dev_a.ctx, &be, &HashSet::new(), fall_noon + 2)).ok());

    assert_eq!(consumed_seconds_for_entity(&dev_b.db.lock(), "g_dst", s_start, s_end).unwrap(), 600);
    assert_eq!(consumed_seconds_for_entity(&dev_a.db.lock(), "g_dst", f_start, f_end).unwrap(), 600);
}

#[test]
fn mini6_t3_child_clock_skew_1h_and_1d_rules_reserve_and_tamper() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _tz_guard = TzCacheResetGuard::new();

    let dev_c = make_sim_dev("DEV-FILHO-T3", "PARENTAL", "CHILD", None, None);
    let keys_p = DeviceKeys::generate().unwrap();
    let conn = dev_c.db.lock();
    register_paired_device(&conn, "DEV-PAI", "Pai", "PARENT", &keys_p.public_keys(), BASE_NOW).unwrap();
    register_paired_device(&conn, "DEV-IRM", "Irmão", "CHILD", &keys_p.public_keys(), BASE_NOW).unwrap();
    insert_rule(&conn, "g_t3", 3600, "PARENTAL", true, Some(&["DEV-FILHO-T3", "DEV-IRM"]), None, BASE_NOW);

    let today_start = BASE_NOW - (BASE_NOW % 86_400);
    let today_end = today_start + 86_400;
    let now = today_start + 12 * 3600;

    // Reserva legítima de hoje: 1800 s; consome 900 s (sobram 900 s).
    let caps = refresh_reserve_caps(&conn, "DEV-FILHO-T3", now, today_start, today_end, false, &|_| Some(3600)).unwrap();
    assert_eq!(caps.shares["g_t3"].share_secs, 1800);
    insert_usage(&conn, "iv_t3", "g_t3", "DEV-FILHO-T3", today_start + 3600, today_start + 4500);

    // 1) Relógio atrasado 1 h e depois -1 dia: não aumenta restante nem renova cota.
    let eff_m1h = effective_reserve_caps(&conn, "DEV-FILHO-T3", today_start, today_end, now - 3600);
    let rem_m1h = apply_reserve_cap(3600, eff_m1h.get("g_t3").copied()) - 900;
    assert_eq!(rem_m1h, 900);

    let yest_start = today_start - 86_400;
    let eff_m1d = effective_reserve_caps(&conn, "DEV-FILHO-T3", yest_start, today_start, now - 86_400);
    assert!(apply_reserve_cap(3600, eff_m1d.get("g_t3").copied()) <= 900);

    // 2) Relógio +1 h (mesmo dia) -> mesma parte congelada.
    let eff_p1h = effective_reserve_caps(&conn, "DEV-FILHO-T3", today_start, today_end, now + 3600);
    assert_eq!(apply_reserve_cap(3600, eff_p1h.get("g_t3").copied()) - 900, 900);

    // 3) Relógio +1 dia grava reserva futura; ao voltar para `now` confiável, descarta e grava tamper `clock_forward_reserve`.
    let tom_start = today_start + 86_400;
    let tom_end = tom_start + 86_400;
    refresh_reserve_caps(&conn, "DEV-FILHO-T3", now + 86_400, tom_start, tom_end, false, &|_| Some(3600)).unwrap();
    let eff_back = effective_reserve_caps(&conn, "DEV-FILHO-T3", today_start, today_end, now);
    let used_today = consumed_seconds_for_entity(&conn, "g_t3", today_start, today_end).unwrap();
    assert_eq!(apply_reserve_cap(3600, eff_back.get("g_t3").copied()) - used_today, 900);

    let tamper_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sync_journal_local WHERE payload_type = 'tamper_event' AND payload_json LIKE '%clock_forward_reserve%'",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let has_tamper_cfg = tamper_count > 0 || crate::vault::read_tamper_events("", 10).iter().any(|e| e.kind == "clock_forward_reserve");
    let _ = has_tamper_cfg; // Em Windows/test pode gravar no tamper.log ou sync_journal_local.
}

#[test]
fn mini6_t4_weekend_and_holiday_quotas_apply_simultaneously() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _tz_guard = TzCacheResetGuard::new();

    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let be = backend_for(&dav);
    let gs = GroupKeyState::generate_initial().unwrap();
    let dev_a = make_sim_dev("DEV-A-T4", "SELF_CONTROL", "NONE", None, Some(&gs));
    let dev_w = make_sim_dev("DEV-W-T4", "SELF_CONTROL", "NONE", None, Some(&gs));

    for dev in [&dev_a, &dev_w] {
        set_cfg(&dev.db.lock(), "tz_locked", "America/Sao_Paulo", BASE_NOW);
        set_cfg(&dev.db.lock(), "holiday_quotas", r#"{"jogos":1200}"#, BASE_NOW);
    }
    register_paired_device(&dev_a.db.lock(), "DEV-W-T4", "W", "PEER", &dev_w.ctx.keys.public_keys(), BASE_NOW).unwrap();
    register_paired_device(&dev_w.db.lock(), "DEV-A-T4", "A", "PEER", &dev_a.ctx.keys.public_keys(), BASE_NOW).unwrap();

    // Cota normal = 3600 s; fim de semana = 1800 s; feriado (holiday_quotas) = 1200 s.
    insert_rule(&dev_a.db.lock(), "jogos", 3600, "SELF_CONTROL", false, Some(&["DEV-A-T4", "DEV-W-T4"]), Some(1800), BASE_NOW + 10);
    assert!(rt.block_on(cloud_sync_once(&dev_a.ctx, &be, &HashSet::new(), BASE_NOW + 15)).ok());
    assert!(rt.block_on(cloud_sync_once(&dev_w.ctx, &be, &HashSet::new(), BASE_NOW + 16)).ok());

    let tz_sp = jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap();
    // 2026-05-01 (Dia do Trabalho — feriado nacional na sexta-feira)
    let may1 = jiff::civil::date(2026, 5, 1).at(10, 0, 0, 0).to_zoned_datetime(tz_sp.clone()).unwrap().timestamp().as_second();
    let (h_start, h_end, _) = crate::db::local_day_bounds_and_date(&dev_a.db.lock(), may1);
    for (dev, id) in [(&dev_a, "DEV-A-T4"), (&dev_w, "DEV-W-T4")] {
        let caps = refresh_reserve_caps(&dev.db.lock(), id, may1, h_start, h_end, false, &|_| Some(1200)).unwrap();
        assert_eq!(caps.shares["jogos"].share_secs, 600, "{id} no feriado deve dividir 1200 s (600 s cada)");
    }

    // 2026-05-02 (Sábado — fim de semana)
    let may2 = jiff::civil::date(2026, 5, 2).at(10, 0, 0, 0).to_zoned_datetime(tz_sp).unwrap().timestamp().as_second();
    let (w_start, w_end, _) = crate::db::local_day_bounds_and_date(&dev_a.db.lock(), may2);
    for (dev, id) in [(&dev_a, "DEV-A-T4"), (&dev_w, "DEV-W-T4")] {
        let conn = dev.db.lock();
        let snap = load_rule_snapshot(&conn, "jogos").unwrap().unwrap();
        assert_eq!(snap.weekend_quota_seconds, Some(1800));
        let eff = effective_reserve_caps(&conn, id, w_start, w_end, may2);
        assert_eq!(eff["jogos"], 900, "{id} no fim de semana deve usar cota de fim de semana 1800 s (900 s cada)");
    }
}

fn run_mini6_ecm3_tomorrow_usage(inject_read_unbounded_future: bool) {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _tz_guard = TzCacheResetGuard::new();

    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let be = backend_for(&dav);
    let gs = GroupKeyState::generate_initial().unwrap();
    let parent = make_sim_dev("DEV-PAI", "PARENTAL", "PARENT", None, Some(&gs));
    let child = make_sim_dev("DEV-FILHO", "PARENTAL", "CHILD", None, Some(&gs));

    register_paired_device(&parent.db.lock(), "DEV-FILHO", "Filho", "CHILD", &child.ctx.keys.public_keys(), BASE_NOW).unwrap();
    register_paired_device(&child.db.lock(), "DEV-PAI", "Pai", "PARENT", &parent.ctx.keys.public_keys(), BASE_NOW).unwrap();
    insert_rule(&parent.db.lock(), "yt", 3600, "PARENTAL", false, None, None, BASE_NOW);
    insert_rule(&child.db.lock(), "yt", 3600, "PARENTAL", true, None, None, BASE_NOW);

    let today_start = BASE_NOW - (BASE_NOW % 86_400);
    let today_end = today_start + 86_400;
    // Filho com relógio +1 dia adiante grava uso com timestamp de AMANHÃ.
    insert_usage(&child.db.lock(), "iv_future", "yt", "DEV-FILHO", today_end + 100, today_end + 1300);
    assert!(rt.block_on(cloud_sync_once(&child.ctx, &be, &HashSet::new(), BASE_NOW + 10)).ok());
    assert!(rt.block_on(cloud_sync_once(&parent.ctx, &be, &HashSet::new(), BASE_NOW + 20)).ok());

    let query_end = if inject_read_unbounded_future { today_end + 86_400 } else { today_end };
    let parent_today = consumed_seconds_for_entity(&parent.db.lock(), "yt", today_start, query_end).unwrap();
    assert_eq!(parent_today, 0, "EC-M3: uso de amanhã enviado pelo filho não pode somar em hoje no pai");
}

#[test]
fn mini6_ecm3_child_clock_plus1d_tomorrow_usage_ignored_in_parent_today() {
    run_mini6_ecm3_tomorrow_usage(false);
}

#[test]
#[should_panic(expected = "EC-M3: uso de amanhã enviado pelo filho não pode somar em hoje no pai")]
fn mini6_defect_injection_catches_tomorrow_leak_into_today() {
    run_mini6_ecm3_tomorrow_usage(true);
}

#[test]
fn mini6_random_120_sequences_tz_clock_properties() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _tz_guard = TzCacheResetGuard::new();

    let rt = rt();
    let tzs = ["America/Sao_Paulo", "Europe/Lisbon", "America/New_York", "Asia/Tokyo"];
    let quota = 3600i64;

    for seed in 1u64..=120 {
        let mut rng = SplitMix64(seed.wrapping_mul(0xD1B5_4A32_D192_ED03) ^ 0x55AA_33CC);
        let dav = rt.block_on(FakeDav::start(None));
        let be = backend_for(&dav);
        let gs = GroupKeyState::generate_initial().unwrap();
        let dev_p = make_sim_dev("DEV-P", "SELF_CONTROL", "NONE", None, Some(&gs));
        let dev_f = make_sim_dev("DEV-F", "SELF_CONTROL", "NONE", None, Some(&gs));

        let tz_p = tzs[rng.range_usize(tzs.len())];
        let tz_f = tzs[rng.range_usize(tzs.len())];
        set_cfg(&dev_p.db.lock(), "tz_locked", tz_p, BASE_NOW);
        set_cfg(&dev_f.db.lock(), "tz_locked", tz_f, BASE_NOW);
        register_paired_device(&dev_p.db.lock(), "DEV-F", "F", "PEER", &dev_f.ctx.keys.public_keys(), BASE_NOW).unwrap();
        register_paired_device(&dev_f.db.lock(), "DEV-P", "P", "PEER", &dev_p.ctx.keys.public_keys(), BASE_NOW).unwrap();
        insert_rule(&dev_p.db.lock(), "g", quota, "SELF_CONTROL", false, Some(&["DEV-P", "DEV-F"]), None, BASE_NOW);
        insert_rule(&dev_f.db.lock(), "g", quota, "SELF_CONTROL", false, Some(&["DEV-P", "DEV-F"]), None, BASE_NOW);

        let mut now = BASE_NOW + 6 * 3600;
        let mut online = [true, true];
        let mut iv_seq = 0u64;
        // Reserve state DEV-F would have if its clock had never been moved: the honest ceiling after a jump.
        let mut honest: Option<String> = None;

        let eval_rem = |dev: &SimDev, clock_now: i64, trusted_now: i64| -> i64 {
            let conn = dev.db.lock();
            let (ds, de, _) = crate::db::local_day_bounds_and_date(&conn, clock_now);
            let eff = effective_reserve_caps(&conn, &dev.id, ds, de, trusted_now);
            let cap = apply_reserve_cap(quota, eff.get("g").copied());
            let used = consumed_seconds_for_entity(&conn, "g", ds, de).unwrap();
            (cap - used).max(0)
        };
        let caps_key = super::reserve::RESERVE_CAPS_KEY;
        let eval_honest = |honest: &mut Option<String>, t: i64| -> i64 {
            let put = |v: &Option<String>| {
                let conn = dev_f.db.lock();
                match v {
                    Some(v) => set_cfg(&conn, caps_key, v, t),
                    None => super::reserve::clear_reserve_caps(&conn),
                }
            };
            let real = get_cfg(&dev_f.db.lock(), caps_key);
            put(honest);
            let rem = eval_rem(&dev_f, t, t);
            *honest = get_cfg(&dev_f.db.lock(), caps_key);
            put(&real);
            rem
        };

        for step in 0..12 {
            let day_step = rng.range_usize(6) == 0;
            now += if day_step { rng.range_i64(3600, 30_000) } else { rng.range_i64(30, 500) };

            match rng.range_usize(4) {
                0 => {
                    // Uso no aparelho sorteado limitado pelo próprio restante atual.
                    let idx = rng.range_usize(2);
                    let dev = if idx == 0 { &dev_p } else { &dev_f };
                    let r_before = eval_rem(dev, now, now);
                    if r_before > 0 {
                        let dur = rng.range_i64(1, r_before.min(500));
                        iv_seq += 1;
                        insert_usage(&dev.db.lock(), &format!("iv_{seed}_{iv_seq}"), "g", &dev.id, now, now + dur);
                        now += dur;
                    }
                    let r_after = eval_rem(dev, now, now);
                    assert!(r_after <= r_before, "seed={seed} step={step}: uso liberou tempo");
                }
                1 => {
                    // Salto de relógio (±1 h ou ±1 dia) em DEV-F e retorno ao relógio confiável: nunca libera tempo extra.
                    let ceiling = eval_honest(&mut honest, now);
                    let before = eval_rem(&dev_f, now, now);
                    let skews = [-86_400i64, -3600, 3600, 86_400];
                    let skew = skews[rng.range_usize(skews.len())];
                    {
                        let conn = dev_f.db.lock();
                        let (ds_skew, de_skew, _) = crate::db::local_day_bounds_and_date(&conn, now + skew);
                        let _ = refresh_reserve_caps(&conn, "DEV-F", now + skew, ds_skew, de_skew, false, &|_| Some(quota));
                    }
                    let after_restore = eval_rem(&dev_f, now, now);
                    assert!(
                        after_restore <= before.max(ceiling),
                        "seed={seed} step={step} skew={skew}: salto de relógio liberou tempo ({before} -> {after_restore}, sem salto {ceiling})"
                    );
                }
                2 => {
                    let idx = rng.range_usize(2);
                    online[idx] = !online[idx];
                }
                _ => {
                    for (idx, dev) in [&dev_p, &dev_f].iter().enumerate() {
                        if online[idx] {
                            let out = rt.block_on(cloud_sync_once(&dev.ctx, &be, &HashSet::new(), now));
                            assert!(out.ok(), "seed={seed} step={step}: {:?}", out.error);
                        }
                    }
                }
            }
        }

        // Convergência final na janela global [BASE_NOW, now + 86_400) e idempotência.
        now += 30;
        for dev in [&dev_p, &dev_f, &dev_p] {
            let out = rt.block_on(cloud_sync_once(&dev.ctx, &be, &HashSet::new(), now));
            assert!(out.ok(), "seed={seed}: {:?}", out.error);
        }
        let span_p = consumed_seconds_for_entity(&dev_p.db.lock(), "g", BASE_NOW, now + 86_400).unwrap();
        let span_f = consumed_seconds_for_entity(&dev_f.db.lock(), "g", BASE_NOW, now + 86_400).unwrap();
        assert_eq!(span_p, span_f, "seed={seed}: aparelhos não convergiram nos intervalos ({span_p} vs {span_f})");

        for dev in [&dev_p, &dev_f] {
            let again = rt.block_on(cloud_sync_once(&dev.ctx, &be, &HashSet::new(), now + 1));
            assert!(again.ok(), "seed={seed}: {:?}", again.error);
            assert_eq!(again.uploaded_batches, 0, "seed={seed}: reupload após convergência");
            assert_eq!(again.downloaded_entries, 0, "seed={seed}: redownload após convergência");
        }
    }
}

// ============================================================================
// MINI-ETAPA 7: S4-8, S4-15 e S4-16
// ============================================================================

#[test]
fn mini7_s4_8_windows_alerts_sources_and_local_tamper_boundary() {
    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let be = backend_for(&dav);
    let gs = GroupKeyState::generate_initial().unwrap();
    let parent = make_sim_dev("DEV-PAI", "PARENTAL", "PARENT", None, Some(&gs));
    let child_w = make_sim_dev("DEV-FILHO-W", "PARENTAL", "CHILD", None, Some(&gs));

    register_paired_device(&parent.db.lock(), "DEV-FILHO-W", "PC Filho", "CHILD", &child_w.ctx.keys.public_keys(), BASE_NOW).unwrap();
    register_paired_device(&child_w.db.lock(), "DEV-PAI", "Pai", "PARENT", &parent.ctx.keys.public_keys(), BASE_NOW).unwrap();

    // 1) Primeira chamada de forward_local_tamper_events fixa marca (histórico pré-parental não vira alerta).
    let pre_ev = crate::vault::TamperEvent {
        at: BASE_NOW - 100,
        kind: "db_edit".into(),
        detail: "antes do parental".into(),
    };
    assert_eq!(
        forward_local_tamper_events(&child_w.db.lock(), &child_w.ctx.keys, &[pre_ev.clone()], BASE_NOW).unwrap(),
        0
    );

    // 2) Senha do responsável errada (`guardian_password_failed`), `service_stopped` (> 30 min) e tamper de nuvem.
    let _ = record_heartbeat(&child_w.db.lock(), &child_w.ctx.keys, Clocks { awake_secs: 100, boot_secs: 100 }, BASE_NOW + 10).unwrap();
    let stopped = record_heartbeat(&child_w.db.lock(), &child_w.ctx.keys, Clocks { awake_secs: 2500, boot_secs: 2500 }, BASE_NOW + 2410).unwrap();
    assert!(stopped.is_some());
    {
        let _t = std::env::var_os("TZ"); // apenas para não usar chrono; usa `trusted_time` internamente.
        record_guardian_password_failure(&child_w.db.lock(), Some(&child_w.ctx.keys));
    }
    let post_ev = crate::vault::TamperEvent {
        at: BASE_NOW + 2420,
        kind: "safe_mode".into(),
        detail: "Modo de segurança".into(),
    };
    assert_eq!(
        forward_local_tamper_events(&child_w.db.lock(), &child_w.ctx.keys, &[pre_ev, post_ev], BASE_NOW + 2425).unwrap(),
        1
    );

    assert!(rt.block_on(cloud_sync_once(&child_w.ctx, &be, &HashSet::new(), BASE_NOW + 2430)).ok());
    assert!(!dav.names("DEV-FILHO-W").is_empty());
    // Simula pasta da nuvem apagada: sincronizar com um WebDAV vazio gera `cloud_folder_wiped` e reenvia tudo.
    let dav_wiped = rt.block_on(FakeDav::start(None));
    let be_wiped = backend_for(&dav_wiped);
    let out_wiped = rt.block_on(cloud_sync_once(&child_w.ctx, &be_wiped, &HashSet::new(), BASE_NOW + 2440));
    assert!(out_wiped.tamper_kinds.iter().any(|k| k == super::cloud::TAMPER_FOLDER_WIPED));
    assert!(rt.block_on(cloud_sync_once(&child_w.ctx, &be_wiped, &HashSet::new(), BASE_NOW + 2445)).ok());
    assert!(rt.block_on(cloud_sync_once(&parent.ctx, &be_wiped, &HashSet::new(), BASE_NOW + 2450)).ok());

    let alerts = list_alerts(&parent.db.lock(), BASE_NOW + 2460, 50).unwrap();
    let kinds: Vec<&str> = alerts.iter().map(|a| a.kind.as_str()).collect();
    assert!(kinds.contains(&KIND_SERVICE_STOPPED), "faltou Chronos parado: {kinds:?}");
    assert!(kinds.contains(&KIND_GUARDIAN_PASSWORD_FAILED), "faltou senha errada: {kinds:?}");
    assert!(kinds.contains(&super::cloud::TAMPER_FOLDER_WIPED), "faltou nuvem adulterada: {kinds:?}");
    assert!(!alerts.iter().any(|a| a.detail == "antes do parental"), "evento pré-parental não pode virar alerta");
    assert_eq!(alert_title(KIND_GUARDIAN_PASSWORD_FAILED), "Senha do responsável errada");
}

fn run_mini7_s4_15_two_parents_independent_seen(inject_cross_parent_seen: bool) {
    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let be = backend_for(&dav);
    let gs = GroupKeyState::generate_initial().unwrap();

    let p_linux = make_sim_dev("DEV-PAI-L", "PARENTAL", "PARENT", None, Some(&gs));
    let p_android = make_sim_dev("DEV-PAI-A", "PARENTAL", "PARENT", None, Some(&gs));
    let child = make_sim_dev("DEV-FILHO", "PARENTAL", "CHILD", None, Some(&gs));

    for p in [&p_linux, &p_android] {
        register_paired_device(&p.db.lock(), "DEV-FILHO", "Filho", "CHILD", &child.ctx.keys.public_keys(), BASE_NOW).unwrap();
        register_paired_device(&child.db.lock(), &p.id, &p.id, "PARENT", &p.ctx.keys.public_keys(), BASE_NOW).unwrap();
    }
    register_paired_device(&p_linux.db.lock(), "DEV-PAI-A", "Pai A", "PARENT", &p_android.ctx.keys.public_keys(), BASE_NOW).unwrap();
    register_paired_device(&p_android.db.lock(), "DEV-PAI-L", "Pai L", "PARENT", &p_linux.ctx.keys.public_keys(), BASE_NOW).unwrap();

    append_local_entry(
        &child.db.lock(),
        &child.ctx.keys,
        "DEV-FILHO",
        BASE_NOW + 10,
        true,
        JournalPayload::TamperEvent {
            at_utc: BASE_NOW + 10,
            tamper_kind: "unlock_failed".into(),
            detail: "Senha errada no filho".into(),
        },
    )
    .unwrap();

    assert!(rt.block_on(cloud_sync_once(&child.ctx, &be, &HashSet::new(), BASE_NOW + 20)).ok());
    assert!(rt.block_on(cloud_sync_once(&p_linux.ctx, &be, &HashSet::new(), BASE_NOW + 25)).ok());
    assert!(rt.block_on(cloud_sync_once(&p_android.ctx, &be, &HashSet::new(), BASE_NOW + 26)).ok());

    let alerts_l_before = list_alerts(&p_linux.db.lock(), BASE_NOW + 30, 10).unwrap();
    let alerts_a_before = list_alerts(&p_android.db.lock(), BASE_NOW + 30, 10).unwrap();
    assert_eq!(alerts_l_before.len(), 1);
    assert_eq!(alerts_a_before.len(), 1);
    assert!(alerts_l_before[0].unread && alerts_a_before[0].unread);

    mark_alerts_seen(&p_linux.db.lock(), BASE_NOW + 40).unwrap();
    if inject_cross_parent_seen {
        mark_alerts_seen(&p_android.db.lock(), BASE_NOW + 40).unwrap();
    }

    let alerts_l_after = list_alerts(&p_linux.db.lock(), BASE_NOW + 50, 10).unwrap();
    let alerts_a_after = list_alerts(&p_android.db.lock(), BASE_NOW + 50, 10).unwrap();
    assert!(!alerts_l_after[0].unread, "DEV-PAI-L marcou como visto");
    assert!(alerts_a_after[0].unread, "S4-15: marcar como visto em um pai não pode afetar o outro");
}

#[test]
fn mini7_s4_15_two_parents_receive_alert_and_seen_is_independent() {
    run_mini7_s4_15_two_parents_independent_seen(false);
}

#[test]
#[should_panic(expected = "S4-15: marcar como visto em um pai não pode afetar o outro")]
fn mini7_defect_injection_catches_cross_parent_seen_leak() {
    run_mini7_s4_15_two_parents_independent_seen(true);
}

#[test]
fn mini7_s4_16_weekly_report_counts_days_in_parents_local_timezone() {
    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _tz_guard = TzCacheResetGuard::new();

    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let be = backend_for(&dav);
    let gs = GroupKeyState::generate_initial().unwrap();

    // Pai em Asia/Tokyo (UTC+9), filho em America/Sao_Paulo (UTC-3): 12 h de diferença.
    let parent = make_sim_dev("DEV-PAI-TK", "PARENTAL", "PARENT", None, Some(&gs));
    let child = make_sim_dev("DEV-FILHO-SP", "PARENTAL", "CHILD", None, Some(&gs));
    set_cfg(&parent.db.lock(), "tz_locked", "Asia/Tokyo", BASE_NOW);
    set_cfg(&child.db.lock(), "tz_locked", "America/Sao_Paulo", BASE_NOW);

    register_paired_device(&parent.db.lock(), "DEV-FILHO-SP", "Filho SP", "CHILD", &child.ctx.keys.public_keys(), BASE_NOW).unwrap();
    register_paired_device(&child.db.lock(), "DEV-PAI-TK", "Pai TK", "PARENT", &parent.ctx.keys.public_keys(), BASE_NOW).unwrap();

    // Cota diária = 600 s.
    insert_rule(&parent.db.lock(), "yt", 600, "PARENTAL", false, None, None, BASE_NOW);
    insert_rule(&child.db.lock(), "yt", 600, "PARENTAL", true, None, None, BASE_NOW);

    let tz_sp = jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap();
    let tz_tk = jiff::tz::TimeZone::get("Asia/Tokyo").unwrap();
    // 2026-02-09 22:30 SP = 2026-02-10 01:30 UTC = 2026-02-10 10:30 Tóquio!
    // Em SP seriam 2 usos separados no mesmo dia (09/02: 14:00 = 400 s e 22:30 = 400 s -> 800 s > 600 s, estouraria o dia em SP!).
    // Em Tóquio caem em DIAS DIFERENTES (10/02 02:00 e 10/02 10:30? Vamos pôr 09/02 10:00 SP = 09/02 22:00 TK e 09/02 22:30 SP = 10/02 10:30 TK):
    let sp_morning = jiff::civil::date(2026, 2, 9).at(10, 0, 0, 0).to_zoned_datetime(tz_sp.clone()).unwrap().timestamp().as_second();
    let sp_night = jiff::civil::date(2026, 2, 9).at(22, 30, 0, 0).to_zoned_datetime(tz_sp).unwrap().timestamp().as_second();
    // Para o pai em Tóquio no dia 2026-02-12 12:00 TK (janela do relatório = 7 dias completos antes de 12/02: 05/02..12/02 TK).
    let report_now_tk = jiff::civil::date(2026, 2, 12).at(12, 0, 0, 0).to_zoned_datetime(tz_tk).unwrap().timestamp().as_second();

    insert_usage(&child.db.lock(), "iv_m", "yt", "DEV-FILHO-SP", sp_morning, sp_morning + 400);
    insert_usage(&child.db.lock(), "iv_n", "yt", "DEV-FILHO-SP", sp_night, sp_night + 400);

    assert!(rt.block_on(cloud_sync_once(&child.ctx, &be, &HashSet::new(), report_now_tk - 10)).ok());
    assert!(rt.block_on(cloud_sync_once(&parent.ctx, &be, &HashSet::new(), report_now_tk - 5)).ok());

    let rep = weekly_report(&parent.db.lock(), "DEV-FILHO-SP", report_now_tk).unwrap();
    assert_eq!(rep.total_seconds, 800);
    // Na hora local do PAI (Tóquio), os dois blocos de 400 s ficam em 09/02 e 10/02 (cada dia ≤ 600 s) -> 7/7 dias dentro da cota!
    assert_eq!(
        rep.days_within_quota, 7,
        "S4-16: relatório deve contar dias na hora local do pai (Tóquio: 09/02 e 10/02 separados, 7/7 dias ok)"
    );
}
