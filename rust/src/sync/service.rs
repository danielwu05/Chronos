//! Serviço residente de sincronização local (servidor TCP + mDNS + laço periódico de 60 s).

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use parking_lot::RwLock;
use tokio::net::TcpListener;
use tokio::sync::Notify;

use super::journal::SyncInstalledApp;
use super::keys::{group_key_vault_path, DeviceKeys, GroupKeyState};
use super::merge::{
    capture_local_outbox, list_paired_devices, local_app_mode, local_device_id_from_conn,
    local_device_role, set_local_installed_apps_in_db, update_paired_device_sync_status,
};
use super::net::{
    local_lan_ipv4_addrs, normalize_host_port, notify_child_left_parental_over_tcp,
    pair_with_child_over_tcp, run_sync_server, start_mdns_discovery, sync_with_peer_over_tcp,
    unpair_device_over_tcp, DiscoveredPeer, DiscoveredPeersMap, PairClientOutcome, SyncContext,
    SyncDb,
};
use super::pairing::{
    get_active_pairing_session, local_display_name, start_pairing_session, stop_pairing_session,
    ActivePairingSession,
};
use super::SyncError;

const PERIODIC_SYNC_INTERVAL: Duration = Duration::from_secs(60);
/// Nuvem (S3): a cada 5 min, a cada mudança local e ao abrir o app.
const CLOUD_SYNC_INTERVAL_SECS: i64 = 300;

/// SYNC-2b: rodada curta enquanto um grupo compartilhado (escopo com > 1 aparelho) tem uso recente.
const SHARED_USAGE_CLOUD_INTERVAL_SECS: i64 = 60;
/// Janela de "uso recente" (local ou recebido de outro aparelho) que mantém a rodada curta.
const SHARED_USAGE_RECENT_SECS: i64 = 120;

/// SYNC-2b: intervalo da rodada da nuvem. 60 s enquanto alguma regra com escopo de mais de um
/// aparelho teve uso (de qualquer aparelho) nos últimos 120 s; 300 s no resto do tempo.
/// Regra antiga sem escopo conta como compartilhada só se houver par ativo (não revogado).
pub(crate) fn cloud_sync_interval_secs(conn: &rusqlite::Connection, now_utc: i64) -> i64 {
    if shared_usage_recent(conn, now_utc) {
        SHARED_USAGE_CLOUD_INTERVAL_SECS
    } else {
        CLOUD_SYNC_INTERVAL_SECS
    }
}

fn shared_usage_recent(conn: &rusqlite::Connection, now_utc: i64) -> bool {
    let entities: Vec<String> = match conn.prepare(
        "SELECT DISTINCT entity_id FROM usage_intervals WHERE ended_at_utc >= ?1",
    ) {
        Ok(mut stmt) => stmt
            .query_map([now_utc - SHARED_USAGE_RECENT_SECS], |r| r.get::<_, String>(0))
            .map(|rows| rows.filter_map(Result::ok).collect())
            .unwrap_or_default(),
        Err(_) => return false,
    };
    if entities.is_empty() {
        return false;
    }
    let has_active_peer = || {
        conn.query_row(
            "SELECT COUNT(*) FROM paired_devices WHERE revoked = 0",
            [],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n > 0)
        .unwrap_or(false)
    };
    entities.iter().any(|eid| match super::merge::load_rule_device_scope(conn, eid) {
        Ok(Some(scope)) => scope.len() > 1,
        Ok(None) => has_active_peer(),
        Err(_) => false,
    })
}

#[derive(Debug, Clone, Default)]
pub struct SyncRunSummary {
    pub peers_synced: usize,
    pub peers_failed: usize,
    pub sent_entries: usize,
    pub received_entries: usize,
    pub cloud_synced: bool,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SyncServiceStatus {
    pub server_listening: bool,
    pub port: u16,
    pub local_addresses: Vec<String>,
    pub last_sync_utc: i64,
}

struct SyncRuntime {
    rt: tokio::runtime::Runtime,
    ctx: Arc<SyncContext>,
    live_keys: Arc<RwLock<DeviceKeys>>,
    discovered_peers: DiscoveredPeersMap,
    notify: Arc<Notify>,
    server_listening: AtomicBool,
    last_sync_utc: AtomicI64,
    last_cloud_sync_utc: AtomicI64,
    cloud_due: AtomicBool,
    /// Uma rodada da nuvem por vez neste processo.
    cloud_lock: tokio::sync::Mutex<()>,
    shutdown: Arc<AtomicBool>,
}

/// Trava entre processos (app + daemon no desktop rodam o mesmo laço): arquivo criado com
/// `create_new`; um arquivo com mais de 2 min é considerado abandonado (processo morto).
struct CloudFileLock(std::path::PathBuf);

impl CloudFileLock {
    const STALE_SECS: u64 = 120;

    fn acquire(path: std::path::PathBuf) -> Option<Self> {
        for _ in 0..2 {
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(_) => return Some(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let stale = std::fs::metadata(&path)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_none_or(|age| age.as_secs() > Self::STALE_SECS);
                    if !stale {
                        return None;
                    }
                    let _ = std::fs::remove_file(&path);
                }
                Err(_) => return None,
            }
        }
        None
    }
}

impl Drop for CloudFileLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

static SYNC_RUNTIME: OnceLock<Arc<SyncRuntime>> = OnceLock::new();
#[cfg(not(target_os = "android"))]
static DESKTOP_APPS_PUBLISHED: AtomicBool = AtomicBool::new(false);

fn on_remote_state_applied() {
    if crate::db::try_get_conn().is_some() {
        let _ = crate::db::bump_state_revision();
    }
    crate::local_api::notify_state_changed();
}

/// M35-KEYS-REGEN: as chaves em uso vieram do cofre (não são as temporárias de quando o cofre não abriu).
static SYNC_KEYS_PERSISTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn sync_keys_persisted() -> bool {
    SYNC_KEYS_PERSISTED.load(Ordering::SeqCst)
}

fn build_sync_runtime() -> Arc<SyncRuntime> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("chronos-sync")
        .enable_all()
        .build()
        .expect("chronos sync tokio runtime");

    let keys = match DeviceKeys::load_or_create_in_vault() {
        Ok(k) => {
            SYNC_KEYS_PERSISTED.store(true, Ordering::SeqCst);
            k
        }
        Err(_) => DeviceKeys::generate().expect("ephemeral sync keys"),
    };
    let live_keys = Arc::new(RwLock::new(keys.clone()));
    let port = crate::profile::sync_port();
    let ctx = Arc::new(SyncContext {
        db: SyncDb::Global,
        keys,
        live_keys: Some(Arc::clone(&live_keys)),
        group_key_path: group_key_vault_path(),
        listen_port: port,
        on_remote_change: Some(Arc::new(on_remote_state_applied)),
    });
    let discovered_peers: DiscoveredPeersMap = Arc::new(RwLock::new(BTreeMap::new()));
    let notify = Arc::new(Notify::new());
    let shutdown = Arc::new(AtomicBool::new(false));
    let runtime = Arc::new(SyncRuntime {
        rt,
        ctx,
        live_keys,
        discovered_peers,
        notify,
        server_listening: AtomicBool::new(false),
        last_sync_utc: AtomicI64::new(0),
        last_cloud_sync_utc: AtomicI64::new(0),
        cloud_due: AtomicBool::new(true),
        cloud_lock: tokio::sync::Mutex::new(()),
        shutdown,
    });

    let rt_ref = Arc::clone(&runtime);
    runtime.rt.spawn(async move {
        let bind_addr = format!("0.0.0.0:{}", rt_ref.ctx.listen_port);
        match TcpListener::bind(&bind_addr).await {
            Ok(listener) => {
                rt_ref.server_listening.store(true, Ordering::SeqCst);
                let srv_ctx = Arc::clone(&rt_ref.ctx);
                let srv_stop = Arc::clone(&rt_ref.shutdown);
                tokio::spawn(async move {
                    run_sync_server(listener, srv_ctx, srv_stop).await;
                });
            }
            Err(e) => {
                // Em Linux com daemon chronos_proxy já ativo, o daemon é quem segura a porta.
                if e.kind() != std::io::ErrorKind::AddrInUse {
                    eprintln!("chronos sync: falha ao abrir porta {bind_addr}: {e}");
                }
            }
        }

        if let Ok((dev_id, role)) = rt_ref.ctx.db.with_conn(|conn| {
            Ok((
                local_device_id_from_conn(conn),
                local_device_role(conn),
            ))
        }) {
            if rt_ref.server_listening.load(Ordering::SeqCst) {
                start_mdns_discovery(
                    &dev_id,
                    &local_display_name(),
                    &role,
                    rt_ref.ctx.listen_port,
                    crate::profile::is_dev(),
                    Arc::clone(&rt_ref.discovered_peers),
                    Arc::clone(&rt_ref.shutdown),
                );
            }
        }

        // Sincroniza imediatamente ao abrir o app/serviço e depois a cada 60 s ou mudança local.
        let _ = sync_all_peers_async(&rt_ref).await;
        loop {
            if rt_ref.shutdown.load(Ordering::SeqCst) {
                break;
            }
            let _ = tokio::time::timeout(
                crate::profile::scale_duration(PERIODIC_SYNC_INTERVAL),
                rt_ref.notify.notified(),
            )
            .await;
            if rt_ref.shutdown.load(Ordering::SeqCst) {
                break;
            }
            let _ = sync_all_peers_async(&rt_ref).await;
        }
    });

    runtime
}

fn get_or_init_runtime() -> &'static Arc<SyncRuntime> {
    SYNC_RUNTIME.get_or_init(build_sync_runtime)
}

pub fn ensure_sync_running() {
    if cfg!(test) {
        return;
    }
    let _ = get_or_init_runtime();
}

fn refresh_keys_from_vault(runtime: &SyncRuntime) {
    if cfg!(test) || !matches!(runtime.ctx.db, SyncDb::Global) {
        return;
    }
    if let Ok(disk_keys) = DeviceKeys::load_or_create_in_vault() {
        SYNC_KEYS_PERSISTED.store(true, Ordering::SeqCst);
        let mut guard = runtime.live_keys.write();
        if guard.ed25519_public_bytes() != disk_keys.ed25519_public_bytes() {
            *guard = disk_keys;
            runtime.last_cloud_sync_utc.store(0, Ordering::SeqCst);
            runtime.cloud_due.store(true, Ordering::SeqCst);
        }
    }
}

/// Atualiza em memória as chaves do aparelho lidas do cofre (ex.: após reset de identidade).
pub fn reload_device_keys() {
    if let Some(rt) = SYNC_RUNTIME.get() {
        refresh_keys_from_vault(rt);
    }
}

pub fn notify_local_change() {
    if let Some(rt) = SYNC_RUNTIME.get() {
        rt.cloud_due.store(true, Ordering::SeqCst);
        rt.notify.notify_one();
    }
}

async fn sync_all_peers_async(runtime: &Arc<SyncRuntime>) -> SyncRunSummary {
    let mut summary = SyncRunSummary::default();
    if crate::db::try_get_conn().is_none() {
        return summary;
    }
    refresh_keys_from_vault(runtime);

    let now_utc = crate::trusted_time::now_secs();
    #[cfg(not(target_os = "android"))]
    {
        if !DESKTOP_APPS_PUBLISHED.load(Ordering::SeqCst) {
            let is_child = runtime
                .ctx
                .db
                .with_conn(|conn| {
                    Ok(local_app_mode(conn).eq_ignore_ascii_case("PARENTAL")
                        && local_device_role(conn).eq_ignore_ascii_case("CHILD"))
                })
                .unwrap_or(false);
            if is_child {
                if let Ok(apps) = tokio::task::spawn_blocking(crate::engine::list_installed_desktop_apps).await {
                    let sync_apps: Vec<SyncInstalledApp> = apps
                        .into_iter()
                        .map(|a| SyncInstalledApp {
                            id: a.id,
                            name: a.name,
                            exec: a.exec,
                        })
                        .collect();
                    let _ = runtime.ctx.db.with_conn(|conn| {
                        set_local_installed_apps_in_db(conn, &sync_apps, now_utc)
                    });
                    DESKTOP_APPS_PUBLISHED.store(true, Ordering::SeqCst);
                }
            }
        }
    }
    // S4 (filho parental): eventos de burla do log local e "serviço parado" entram no diário.
    let tamper_events = crate::vault::read_tamper_events(&crate::vault::current_user(), 500);
    let clocks = super::guardian::read_clocks();
    let keys = runtime.ctx.device_keys();
    let peers_res = runtime.ctx.db.with_conn(|conn| {
        // M35-KEYS-REGEN: antes de qualquer entrada nova (eventos de burla, pulso) entrar no diário.
        let _ = super::merge::ensure_local_identity_if_keys_persisted(conn, &keys, now_utc, sync_keys_persisted());
        let local_id = local_device_id_from_conn(conn);
        let _ = super::guardian::forward_local_tamper_events(conn, &keys, &tamper_events, now_utc);
        if let Some(c) = clocks {
            let _ = super::guardian::record_heartbeat(conn, &keys, c, now_utc);
        }
        let _ = capture_local_outbox(conn, &keys, &local_id, now_utc);
        let peers = list_paired_devices(conn)?;
        Ok(peers.into_iter().filter(|p| !p.revoked).collect::<Vec<_>>())
    });

    let Ok(peers) = peers_res else {
        return summary;
    };
    let has_peers = !peers.is_empty();
    let mut lan_synced: HashSet<String> = HashSet::new();

    let mdns_snapshot = runtime.discovered_peers.read().clone();
    for peer in peers {
        let mut addrs = Vec::new();
        if let Some(ref manual) = peer.peer_addr {
            if !manual.trim().is_empty() {
                addrs.push(normalize_host_port(manual, runtime.ctx.listen_port));
            }
        }
        if let Some(discovered) = mdns_snapshot.get(&peer.device_id) {
            for a in &discovered.addresses {
                let norm = normalize_host_port(a, runtime.ctx.listen_port);
                if !addrs.contains(&norm) {
                    addrs.push(norm);
                }
            }
        }

        if addrs.is_empty() {
            summary.peers_failed += 1;
            let msg = "endereço do par desconhecido".to_string();
            let _ = runtime.ctx.db.with_conn(|conn| {
                update_paired_device_sync_status(conn, &peer.device_id, "offline", Some(&msg), None)
            });
            summary.last_error = Some(msg);
            continue;
        }

        let mut synced_ok = false;
        let mut peer_left = false;
        let mut last_err = None;
        for addr in &addrs {
            match sync_with_peer_over_tcp(&runtime.ctx, &peer.device_id, addr, now_utc).await {
                Ok(out) => {
                    synced_ok = true;
                    lan_synced.insert(peer.device_id.clone());
                    summary.peers_synced += 1;
                    summary.sent_entries += out.sent_entries;
                    summary.received_entries += out.received_report.applied_entries;
                    break;
                }
                Err(SyncError::RevokedDevice(msg)) => {
                    // The child answered PeerLeftParental: `mark_peer_left_parental` already set
                    // last_sync_status = 'left_parental'. Don't overwrite it with "offline" (S2-7).
                    peer_left = true;
                    last_err = Some(msg);
                    break;
                }
                Err(e) => {
                    last_err = Some(e.to_string());
                }
            }
        }

        if peer_left {
            summary.peers_failed += 1;
            summary.last_error = last_err;
        } else if !synced_ok {
            summary.peers_failed += 1;
            if let Some(ref err) = last_err {
                let _ = runtime.ctx.db.with_conn(|conn| {
                    update_paired_device_sync_status(
                        conn,
                        &peer.device_id,
                        "offline",
                        Some(err),
                        None,
                    )
                });
                summary.last_error = Some(err.clone());
            }
        }
    }

    // S3-1: conta de nuvem nova do responsável (chegou pela rede local) vale já nesta rodada.
    if apply_account_update(runtime, now_utc) {
        runtime.cloud_due.store(true, Ordering::SeqCst);
    }
    let mut cloud = cloud_round(runtime, &lan_synced, now_utc, &mut summary).await;
    // Chegou pela nuvem antiga: troca e sincroniza de novo, já na nuvem nova (ou para, se `None`).
    if apply_account_update(runtime, now_utc) {
        runtime.cloud_due.store(true, Ordering::SeqCst);
        if let Some(again) = cloud_round(runtime, &lan_synced, now_utc, &mut summary).await {
            cloud = Some(again);
        }
    }
    let cloud_ok = cloud.as_ref().is_some_and(|o| o.ok());
    let tighten = cloud.as_ref().is_some_and(|o| o.reserve_engaged);

    if summary.peers_synced > 0 || cloud_ok {
        runtime.last_sync_utc.store(now_utc, Ordering::SeqCst);
    }
    // Reserva de tempo: os tetos só são refeitos quando a troca com os outros aparelhos deu certo
    // nesta rodada (ou para apertar após apagamento). Sem sincronizar, o teto fica congelado e o
    // aparelho só gasta a própria parte da cota.
    if has_peers && (summary.peers_synced > 0 || cloud_ok || tighten) {
        refresh_caps(runtime, now_utc, tighten).await;
    }
    summary
}

fn apply_account_update(runtime: &Arc<SyncRuntime>, now_utc: i64) -> bool {
    let changed = runtime
        .ctx
        .db
        .with_conn(|conn| {
            super::cloud::apply_guardian_account_update(conn, &runtime.ctx.group_key_path, now_utc)
        })
        .unwrap_or(false);
    if changed {
        on_remote_state_applied();
    }
    changed
}

async fn cloud_round(
    runtime: &Arc<SyncRuntime>,
    lan_synced: &HashSet<String>,
    now_utc: i64,
    summary: &mut SyncRunSummary,
) -> Option<super::cloud::CloudSyncOutcome> {
    use super::cloud::account::account_path;
    let path = account_path(&runtime.ctx.group_key_path);
    let last = runtime.last_cloud_sync_utc.load(Ordering::SeqCst);
    let (interval, needs_migration) = runtime
        .ctx
        .db
        .with_conn(|conn| {
            Ok((
                cloud_sync_interval_secs(conn, now_utc),
                super::cloud::requires_privileged_cloud_storage(conn, now_utc) && path.exists(),
            ))
        })
        .unwrap_or((CLOUD_SYNC_INTERVAL_SECS, false));
    let due = needs_migration
        || runtime.cloud_due.swap(false, Ordering::SeqCst)
        || now_utc - last >= crate::profile::scale_secs(interval);
    if !due {
        return None;
    }
    // Uma rodada por vez neste processo: espera a anterior (ex.: "Sincronizar agora" durante a
    // rodada automática) em vez de pular e perder o pedido.
    let _round = runtime.cloud_lock.lock().await;
    let Some(_file_lock) = CloudFileLock::acquire(path.with_file_name("cloud_sync.lock")) else {
        // Outro processo (app/daemon) está sincronizando com a nuvem agora: tenta na próxima.
        runtime.cloud_due.store(true, Ordering::SeqCst);
        return None;
    };
    let out = super::cloud::sync_with_cloud_for_mode(&runtime.ctx, lan_synced, now_utc).await;
    family_invite_round(runtime, now_utc).await;
    let has_cloud = out.error.is_some()
        || out.uploaded_batches > 0
        || out.reuploaded_batches > 0
        || out.downloaded_entries > 0
        || out.new_devices > 0
        || !out.tamper_kinds.is_empty()
        || runtime
            .ctx
            .db
            .with_conn(|conn| {
                Ok(super::cloud::resolve_cloud_status_for_mode(
                    conn,
                    &runtime.ctx.group_key_path,
                    now_utc,
                )
                .ok()
                .flatten()
                .is_some())
            })
            .unwrap_or(false);
    if !has_cloud {
        return None;
    }
    runtime.last_cloud_sync_utc.store(now_utc, Ordering::SeqCst);
    if out.ok() {
        summary.cloud_synced = true;
        summary.sent_entries += out.uploaded_entries;
        summary.received_entries += out.downloaded_entries;
        if out.downloaded_entries > 0 {
            on_remote_state_applied();
        }
    } else if let Some(ref e) = out.error {
        summary.last_error = Some(e.clone());
    }
    Some(out)
}

async fn refresh_caps(runtime: &Arc<SyncRuntime>, now_utc: i64, tighten: bool) {
    // Feriados pegam a trava do banco: calcula as cotas ANTES de pegar a conexão (S2-1).
    let quotas = tokio::task::spawn_blocking(move || crate::engine::reserve_base_quotas(now_utc))
        .await
        .unwrap_or_default();
    let _ = runtime.ctx.db.with_conn(|conn| {
        let local_id = local_device_id_from_conn(conn);
        let (day_start, day_end, _) = crate::db::local_day_bounds_and_date(conn, now_utc);
        super::reserve::refresh_reserve_caps(
            conn,
            &local_id,
            now_utc,
            day_start,
            day_end,
            tighten,
            &|e: &str| quotas.get(e).copied(),
        )
    });
}

/// MULTI: estado do grupo de aparelhos nesta nuvem: `(nuvem conectada, já no grupo, nuvem tem grupo)`.
pub fn cloud_group_status() -> Result<(bool, bool, bool), SyncError> {
    let rt = get_or_init_runtime();
    let now = crate::trusted_time::now_secs();
    let Some(backend) = rt
        .ctx
        .db
        .with_conn(|conn| super::cloud::resolve_cloud_backend_for_mode(conn, &rt.ctx.group_key_path, now))?
    else {
        return Ok((false, false, false));
    };
    let has_local_key = super::keys::GroupKeyState::load_at(&rt.ctx.group_key_path)?.is_some();
    let (has, member) = block_on_with_timeout(
        &rt.rt,
        Duration::from_secs(20),
        super::registry::cloud_group_membership(&rt.ctx, &backend),
    )
    .map_err(|_| SyncError::Network("a nuvem não respondeu".into()))??;
    // Nuvem sem grupo: quem já tem chave "está no grupo" e a tela oferece recriá-lo aqui.
    let joined = if has { member } else { has_local_key };
    Ok((true, joined, has))
}

fn group_backend(rt: &Arc<SyncRuntime>) -> Result<super::cloud::backend::CloudBackend, SyncError> {
    let now = crate::trusted_time::now_secs();
    rt.ctx
        .db
        .with_conn(|conn| {
            super::cloud::resolve_cloud_backend_for_mode(conn, &rt.ctx.group_key_path, now)
        })?
        .ok_or_else(|| {
            SyncError::Unauthorized(
                "Conecte uma nuvem primeiro (Configurações → Sincronização pela nuvem).".into(),
            )
        })
}

/// MULTI: cria o grupo de aparelhos nesta nuvem (primeiro aparelho) e sincroniza.
pub fn create_cloud_group(password: &str) -> Result<(), SyncError> {
    let rt = get_or_init_runtime();
    refresh_keys_from_vault(rt);
    let backend = group_backend(rt)?;
    let now = crate::trusted_time::now_secs();
    rt.rt.block_on(super::registry::create_group(&rt.ctx, &backend, password, now))?;
    let _ = sync_now();
    Ok(())
}

/// MULTI: entra no grupo desta nuvem com a senha da sincronização e sincroniza. Devolve quantos
/// aparelhos novos apareceram.
pub fn join_cloud_group(password: &str) -> Result<usize, SyncError> {
    let rt = get_or_init_runtime();
    refresh_keys_from_vault(rt);
    let backend = group_backend(rt)?;
    let now = crate::trusted_time::now_secs();
    let added = rt.rt.block_on(super::registry::join_group(&rt.ctx, &backend, password, now))?;
    let _ = sync_now();
    Ok(added)
}

/// Força uma rodada da nuvem na próxima sincronização (ex.: conta recém-conectada).
pub fn mark_cloud_due() {
    if let Some(rt) = SYNC_RUNTIME.get() {
        rt.cloud_due.store(true, Ordering::SeqCst);
        rt.notify.notify_one();
    }
}

/// Executa uma função assíncrona da nuvem no runtime de sincronização.
pub fn block_on_sync<F: std::future::Future>(fut: F) -> F::Output {
    let rt = get_or_init_runtime();
    rt.rt.block_on(fut)
}

/// MULTI M3-4: convites da Família (pai: respostas + pedidos; filho: resposta do responsável).
async fn family_invite_round(runtime: &Arc<SyncRuntime>, now_utc: i64) {
    let _ = super::invite::child_round(&runtime.ctx, now_utc).await;
    let backend = runtime
        .ctx
        .db
        .with_conn(|conn| super::cloud::resolve_cloud_backend_for_mode(conn, &runtime.ctx.group_key_path, now_utc))
        .ok()
        .flatten();
    if let Some(b) = backend {
        let _ = super::invite::parent_round(&runtime.ctx, &b, now_utc).await;
    }
}

/// MULTI M3-4 (pai): gera o convite (link + código). A conta da nuvem vai cifrada no link.
pub fn create_family_invite(
    person_id: Option<&str>,
    role: &str,
    guardian_password: &str,
) -> Result<super::invite::CreatedInvite, super::invite::InviteError> {
    use super::invite::InviteError;
    let rt = get_or_init_runtime();
    refresh_keys_from_vault(rt);
    let now_utc = crate::trusted_time::now_secs();
    let ctx = &rt.ctx;
    let account = super::cloud::account::load_account(&super::cloud::account::account_path(&ctx.group_key_path))
        .ok()
        .flatten();
    let Some(account) = account else {
        let connected = ctx
            .db
            .with_conn(|c| super::cloud::resolve_cloud_backend_for_mode(c, &ctx.group_key_path, now_utc))
            .ok()
            .flatten()
            .is_some();
        if !connected {
            return Err(InviteError::Other("Conecte uma nuvem (Configurações → Sincronização) antes de convidar.".into()));
        }
        // M3-4b (D5): a conta só existe no Guard (Anti-Burla). Com a senha do responsável, o Guard põe a conta no
        // link deste convite; a senha é só CONFERIDA (não troca a guardada).
        if guardian_password.trim().is_empty() {
            return Err(InviteError::NeedsPasswordForGuardCloud);
        }
        if GroupKeyState::load_at(&ctx.group_key_path)?.is_none() {
            GroupKeyState::generate_initial()?.save_at(&ctx.group_key_path)?;
        }
        let keys = ctx.device_keys();
        let guard = super::cloud::guard_ipc::default_guard_client();
        let seal = |payload: &super::invite::InvitePayload, code: &str| {
            let json = serde_json::to_string(payload).map_err(|e| InviteError::Other(e.to_string()))?;
            guard
                .invite_link(guardian_password, &json, code)
                .map_err(|e| InviteError::Other(SyncError::from(e).to_string()))
        };
        return ctx
            .db
            .with_conn(|c| Ok(super::invite::create_invite_sealed_by(c, &keys, person_id, role, now_utc, &seal)))?;
    };
    let has_hash = ctx.db.with_conn(|conn| {
        if !guardian_password.trim().is_empty() {
            let h = super::auth::hash_guardian_password(guardian_password)?;
            super::auth::store_guardian_password_hash(conn, &h, now_utc)?;
            return Ok(true);
        }
        Ok(super::auth::load_guardian_password_hash(conn).is_some())
    })?;
    if !has_hash {
        return Err(InviteError::NeedsGuardianPassword);
    }
    if GroupKeyState::load_at(&ctx.group_key_path)?.is_none() {
        GroupKeyState::generate_initial()?.save_at(&ctx.group_key_path)?;
    }
    let keys = ctx.device_keys();
    let out = ctx.db.with_conn(|c| Ok(super::invite::create_invite(c, &keys, &account, person_id, role, now_utc)))??;
    Ok(out)
}

/// MULTI M3-4 (pai): busca pedidos na nuvem agora e lista os que esperam aprovação.
pub fn family_join_requests() -> Vec<super::invite::JoinRequestView> {
    let rt = get_or_init_runtime();
    let now_utc = crate::trusted_time::now_secs();
    rt.rt.block_on(family_invite_round(rt, now_utc));
    rt.ctx.db.with_conn(|c| Ok(super::invite::pending_requests(c, now_utc))).unwrap_or_default()
}

/// MULTI M3-4 (pai): aprova ou recusa; a resposta vai para a nuvem já (ou na próxima rodada, se falhar).
pub fn answer_family_join_request(
    invite_id: &str,
    approve: bool,
    name: &str,
) -> Result<(), super::invite::InviteError> {
    let rt = get_or_init_runtime();
    refresh_keys_from_vault(rt);
    let now_utc = crate::trusted_time::now_secs();
    let ctx = &rt.ctx;
    let group = GroupKeyState::load_at(&ctx.group_key_path)?
        .ok_or_else(|| SyncError::Unauthorized("Chave do grupo não encontrada.".into()))?;
    let keys = ctx.device_keys();
    ctx.db.with_conn(|c| {
        let hash = super::auth::load_guardian_password_hash(c).unwrap_or_default();
        Ok(super::invite::parent_answer(c, &keys, &group, &hash, invite_id, approve, name, now_utc))
    })??;
    rt.rt.block_on(family_invite_round(rt, now_utc));
    if approve {
        notify_local_change();
    }
    Ok(())
}

/// MULTI M3-4 (filho): abre o convite e manda o pedido para o responsável.
pub fn accept_family_invite(
    link: &str,
    code: &str,
    own_guardian_password: Option<&str>,
) -> Result<super::invite::ChildPending, super::invite::InviteError> {
    let rt = get_or_init_runtime();
    refresh_keys_from_vault(rt);
    let now_utc = crate::trusted_time::now_secs();
    rt.rt.block_on(super::invite::child_submit(&rt.ctx, link, code, own_guardian_password, now_utc))
}

/// MULTI M3-4 (filho): estado do pedido; procura a resposta na nuvem do responsável.
pub fn family_invite_status() -> (Option<super::invite::ChildPending>, Option<super::invite::ChildOutcome>) {
    let rt = get_or_init_runtime();
    let now_utc = crate::trusted_time::now_secs();
    let out = rt.rt.block_on(super::invite::child_round(&rt.ctx, now_utc));
    let pending = rt.ctx.db.with_conn(|c| Ok(super::invite::child_pending(c))).ok().flatten();
    if matches!(out, Some(super::invite::ChildOutcome::Joined(_))) {
        mark_cloud_due();
    }
    (pending, out)
}

pub fn cancel_family_invite() {
    let rt = get_or_init_runtime();
    let _ = rt.ctx.db.with_conn(|c| {
        super::invite::child_cancel(c);
        Ok(())
    });
}

pub fn sync_now() -> Result<SyncRunSummary, SyncError> {
    let rt = get_or_init_runtime();
    rt.cloud_due.store(true, Ordering::SeqCst);
    Ok(rt.rt.block_on(sync_all_peers_async(rt)))
}

pub fn start_child_pairing() -> Result<ActivePairingSession, SyncError> {
    let rt = get_or_init_runtime();
    refresh_keys_from_vault(rt);
    let now_utc = crate::trusted_time::now_secs();
    let port = rt.ctx.listen_port;
    let addresses: Vec<String> = local_lan_ipv4_addrs()
        .into_iter()
        .map(|ip| format!("{ip}:{port}"))
        .collect();
    let keys = rt.ctx.device_keys();
    rt.ctx.db.with_conn(|conn| {
        if let Some(existing) = get_active_pairing_session(conn, now_utc) {
            return Ok(existing);
        }
        start_pairing_session(conn, &keys, &addresses, now_utc)
    })
}

pub fn regenerate_child_pairing() -> Result<ActivePairingSession, SyncError> {
    let rt = get_or_init_runtime();
    refresh_keys_from_vault(rt);
    let now_utc = crate::trusted_time::now_secs();
    let port = rt.ctx.listen_port;
    let addresses: Vec<String> = local_lan_ipv4_addrs()
        .into_iter()
        .map(|ip| format!("{ip}:{port}"))
        .collect();
    let keys = rt.ctx.device_keys();
    rt.ctx
        .db
        .with_conn(|conn| start_pairing_session(conn, &keys, &addresses, now_utc))
}

pub fn stop_child_pairing() -> Result<(), SyncError> {
    let rt = get_or_init_runtime();
    let now_utc = crate::trusted_time::now_secs();
    rt.ctx
        .db
        .with_conn(|conn| stop_pairing_session(conn, now_utc))
}

pub fn pair_with_child(
    qr_or_code: &str,
    manual_addr: Option<&str>,
    guardian_password: &str,
) -> Result<PairClientOutcome, SyncError> {
    let rt = get_or_init_runtime();
    let now_utc = crate::trusted_time::now_secs();
    rt.rt.block_on(pair_with_child_over_tcp(
        &rt.ctx,
        qr_or_code,
        manual_addr,
        guardian_password,
        now_utc,
    ))
}

pub fn unpair_device(
    target_device_id: &str,
    guardian_password: Option<&str>,
) -> Result<bool, SyncError> {
    let rt = get_or_init_runtime();
    let now_utc = crate::trusted_time::now_secs();
    rt.rt.block_on(unpair_device_over_tcp(
        &rt.ctx,
        target_device_id,
        guardian_password,
        now_utc,
    ))
}

pub fn notify_leaving_parental_mode() {
    if cfg!(test) || crate::db::try_get_conn().is_none() {
        return;
    }
    let rt = get_or_init_runtime();
    let now_utc = crate::trusted_time::now_secs();
    let discovered = rt.discovered_peers.read().clone();
    let _ = block_on_with_timeout(
        &rt.rt,
        Duration::from_secs(3),
        notify_child_left_parental_over_tcp(&rt.ctx, &discovered, now_utc),
    );
}

/// Runs `fut` on `rt` with a timeout. The timer MUST be created inside the runtime:
/// `tokio::time::timeout` built outside it panics with "there is no reactor running" (S2-15).
fn block_on_with_timeout<F: std::future::Future>(
    rt: &tokio::runtime::Runtime,
    dur: Duration,
    fut: F,
) -> Result<F::Output, tokio::time::error::Elapsed> {
    rt.block_on(async move { tokio::time::timeout(dur, fut).await })
}

pub fn list_discovered_peers() -> Vec<DiscoveredPeer> {
    let Some(rt) = SYNC_RUNTIME.get() else {
        return Vec::new();
    };
    rt.discovered_peers.read().values().cloned().collect()
}

pub fn sync_status_snapshot() -> SyncServiceStatus {
    let port = crate::profile::sync_port();
    let local_addresses: Vec<String> = local_lan_ipv4_addrs()
        .into_iter()
        .map(|ip| format!("{ip}:{port}"))
        .collect();
    if let Some(rt) = SYNC_RUNTIME.get() {
        SyncServiceStatus {
            server_listening: rt.server_listening.load(Ordering::SeqCst),
            port: rt.ctx.listen_port,
            local_addresses,
            last_sync_utc: rt.last_sync_utc.load(Ordering::SeqCst),
        }
    } else {
        SyncServiceStatus {
            server_listening: false,
            port,
            local_addresses,
            last_sync_utc: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// S2-15: called from a plain (non-Tokio) thread, like the FRB worker that runs
    /// `reset_onboarding_state`. Must time out cleanly instead of panicking.
    #[test]
    fn block_on_with_timeout_from_plain_thread_does_not_panic() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let res = std::thread::spawn(move || {
            block_on_with_timeout(&rt, Duration::from_millis(50), std::future::pending::<()>())
        })
        .join()
        .expect("must not panic");
        assert!(res.is_err(), "pending future must hit the timeout");
    }
}
