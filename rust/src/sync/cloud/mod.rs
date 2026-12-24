//! Transporte de nuvem do usuário (S3): mesmo `SyncBatch` cifrado com a `GroupKey`, um arquivo por
//! lote em `<pasta do aparelho>/<seq_inicial>-<seq_final>.chronos`.
//!
//! - Cada aparelho grava os próprios lotes e lê os dos pareados (aplicação idempotente).
//! - **Proteção contra apagar:** o aparelho lembra quais lotes já enviou (e quais viu dos outros).
//!   Lote sumido → evento de tamper no diário + reenvio a partir do banco local (cópia mestra);
//!   com Anti-Burla ativo o aparelho cai para a reserva de tempo (`reserve_engaged`).
//!   Token/credencial revogado depois de funcionar também conta como apagamento.
//! - Desconectar a conta sob Anti-Burla (ou como filho no modo parental) é recusado.

pub mod account;
pub mod backend;
pub mod guard_ipc;
pub mod http;
pub mod oauth;

#[cfg(test)]
pub(crate) mod tests;
#[cfg(test)]
mod adversarial_cloud_tests;

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use self::account::account_path;
use self::backend::{CloudBackend, BATCH_EXT};
use super::journal::JournalPayload;
use super::keys::{DeviceKeys, GroupKeyState};
use super::merge::{
    append_local_entry, apply_remote_batch_after_stale_epoch, capture_local_outbox,
    export_local_batch_range, export_remote_batch_range, list_paired_devices,
    local_anti_cheat_active, local_app_mode, local_device_id_from_conn, local_device_role,
    local_journal_head, record_tamper_kind, remote_journal_head, update_paired_device_sync_status,
    PairedDevice,
};
use super::net::{SyncContext, SyncDb};
use super::packet::{open_batch, seal_batch, SyncBatch};
use super::SyncError;

pub const STATE_KEY: &str = "cloud_sync_state";

pub const TAMPER_FOLDER_WIPED: &str = "cloud_folder_wiped";
pub const TAMPER_BATCH_MISSING: &str = "cloud_batch_missing";
pub const TAMPER_TOKEN_REVOKED: &str = "cloud_token_revoked";
pub const TAMPER_DISCONNECTED: &str = "cloud_disconnected";
pub const TAMPER_BATCH_CORRUPT: &str = "cloud_batch_corrupt";
pub const TAMPER_CREDENTIAL_CORRUPT: &str = "cloud_credential_corrupt";
pub const TAMPER_STALE_EPOCH_SKIP: &str = "cloud_stale_epoch_skip";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnBatchDigest {
    pub len: usize,
    pub sha256_hex: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudState {
    #[serde(default)]
    pub key_epoch: u64,
    /// A conta já respondeu com sucesso uma vez: recusas posteriores (401/403) = acesso revogado.
    #[serde(default)]
    pub verified: bool,
    /// Faixas `(seq_inicial, seq_final)` dos lotes próprios já enviados.
    #[serde(default)]
    pub own_uploaded: Vec<(u64, u64)>,
    /// Tamanho e SHA-256 dos próprios lotes enviados (para detectar adulteração/truncamento na nuvem).
    #[serde(default)]
    pub own_digests: BTreeMap<String, OwnBatchDigest>,
    /// Faixas já vistas na pasta de cada aparelho pareado.
    #[serde(default)]
    pub seen: BTreeMap<String, Vec<(u64, u64)>>,
    #[serde(default)]
    pub last_sync_utc: i64,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub last_warnings: Vec<String>,
    #[serde(default)]
    pub tamper_count: u32,
    #[serde(default)]
    pub last_tamper_utc: i64,
    /// M35-STALE-SPAM: faixas de época antiga já alertadas ("aparelho:início-fim"). Sem lote legível depois a cabeça não
    /// avança e a faixa é relida toda rodada: alerta (tamper) só na primeira vez; o aviso da rodada continua.
    #[serde(default)]
    pub reported_stale: std::collections::BTreeSet<String>,
    /// Lotes sumidos já alertados ("aparelho:início-fim") que ainda não voltaram à nuvem: alerta uma vez
    /// por sumiço, não a cada rodada; sai daqui quando o lote volta.
    #[serde(default)]
    pub reported_missing: std::collections::BTreeSet<String>,
    /// Evita repetir `cloud_token_revoked` a cada rodada enquanto a conta seguir revogada;
    /// volta a `false` quando a conta voltar a responder.
    #[serde(default)]
    pub token_revoked_reported: bool,
}

pub fn load_state(conn: &Connection) -> CloudState {
    conn.query_row(
        "SELECT value FROM app_config WHERE key = ?1",
        [STATE_KEY],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .and_then(|raw| serde_json::from_str(&raw).ok())
    .unwrap_or_default()
}

pub fn save_state(conn: &Connection, state: &CloudState, now_utc: i64) -> Result<(), SyncError> {
    let json = serde_json::to_string(state).map_err(|e| SyncError::Serialization(e.to_string()))?;
    conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
        rusqlite::params![STATE_KEY, json, now_utc],
    )?;
    Ok(())
}

/// Muda a cada `clear_state` (conta trocada/desconectada): uma rodada que começou antes não pode regravar
/// o estado da nuvem antiga sobre a conta nova.
const STATE_GEN_KEY: &str = "cloud_sync_state_gen";

fn state_generation(conn: &Connection) -> i64 {
    conn.query_row(
        "SELECT CAST(value AS INTEGER) FROM app_config WHERE key = ?1",
        [STATE_GEN_KEY],
        |r| r.get(0),
    )
    .unwrap_or(0)
}

/// Grava o estado só se ninguém o limpou desde `generation` (comparação e gravação numa instrução só,
/// porque app e daemon usam o mesmo banco).
fn save_state_if_current(
    conn: &Connection,
    state: &CloudState,
    generation: i64,
    now_utc: i64,
) -> Result<bool, SyncError> {
    let json = serde_json::to_string(state).map_err(|e| SyncError::Serialization(e.to_string()))?;
    let n = conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc)
         SELECT ?1, ?2, ?3
         WHERE COALESCE((SELECT CAST(value AS INTEGER) FROM app_config WHERE key = ?4), 0) = ?5
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
        rusqlite::params![STATE_KEY, json, now_utc, STATE_GEN_KEY, generation],
    )?;
    Ok(n > 0)
}

pub fn clear_state(conn: &Connection) {
    let _ = conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, '1', 0)
         ON CONFLICT(key) DO UPDATE SET value = CAST(CAST(value AS INTEGER) + 1 AS TEXT)",
        [STATE_GEN_KEY],
    );
    let _ = conn.execute("DELETE FROM app_config WHERE key = ?1", [STATE_KEY]);
    super::registry::clear_cloud_group_devices(conn);
}

pub fn batch_name(a: u64, b: u64) -> String {
    format!("{a}-{b}{BATCH_EXT}")
}

pub fn parse_batch_name(name: &str) -> Option<(u64, u64)> {
    let stem = name.strip_suffix(BATCH_EXT)?;
    let (a, b) = stem.split_once('-')?;
    let (a, b) = (a.parse::<u64>().ok()?, b.parse::<u64>().ok()?);
    (a >= 1 && b >= a).then_some((a, b))
}

#[derive(Debug, Clone, Default)]
pub struct CloudSyncOutcome {
    /// MULTI: aparelhos que entraram no grupo nesta rodada (pelo registro na nuvem).
    pub new_devices: usize,
    pub uploaded_batches: usize,
    pub uploaded_entries: usize,
    pub reuploaded_batches: usize,
    pub downloaded_entries: usize,
    /// Tipos de tamper detectados nesta rodada (`cloud_*`).
    pub tamper_kinds: Vec<String>,
    /// Apagamento detectado com Anti-Burla ativo → o chamador deve apertar os tetos de reserva.
    pub reserve_engaged: bool,
    /// Erros não fatais (um aparelho/arquivo), em texto para a tela.
    pub warnings: Vec<String>,
    /// Erro fatal da rodada (rede, credencial...).
    pub error: Option<String>,
    /// A rodada falhou por credencial recusada/revogada.
    pub unauthorized: bool,
    /// Outro processo segurou a trava da nuvem além do limite de espera; rodada pulada sem erro.
    pub skipped_busy: bool,
}

impl CloudSyncOutcome {
    pub fn ok(&self) -> bool {
        self.error.is_none()
    }
}

fn record_cloud_tamper(
    ctx: &SyncContext,
    local_id: &str,
    now_utc: i64,
    kind: &str,
    detail: &str,
    state: &mut CloudState,
    out: &mut CloudSyncOutcome,
) {
    let keys = ctx.device_keys();
    let ac = ctx
        .db
        .with_conn(|conn| {
            let ac = local_anti_cheat_active(conn, now_utc);
            let _ = append_local_entry(
                conn,
                &keys,
                local_id,
                now_utc,
                ac,
                JournalPayload::TamperEvent {
                    at_utc: now_utc,
                    tamper_kind: kind.to_string(),
                    detail: detail.to_string(),
                },
            );
            record_tamper_kind(conn, None, now_utc, kind, detail);
            Ok(ac)
        })
        .unwrap_or(false);
    state.tamper_count += 1;
    state.last_tamper_utc = now_utc;
    out.tamper_kinds.push(kind.to_string());
    if ac {
        out.reserve_engaged = true;
    }
}

/// Lote já alertado que continua sumido: sem alerta novo, mas a reserva de tempo vale em toda rodada.
fn engage_reserve_under_anti_cheat(ctx: &SyncContext, now_utc: i64, out: &mut CloudSyncOutcome) {
    if ctx.db.with_conn(|conn| Ok(local_anti_cheat_active(conn, now_utc))).unwrap_or(false) {
        out.reserve_engaged = true;
    }
}

fn missing_key(device_id: &str, a: u64, b: u64) -> String {
    format!("{device_id}:{a}-{b}")
}

/// Anota os lotes sumidos; `true` se algum ainda não tinha sido alertado.
fn mark_missing(state: &mut CloudState, device_id: &str, ranges: &[(u64, u64)]) -> bool {
    let mut new = false;
    for (a, b) in ranges {
        new |= state.reported_missing.insert(missing_key(device_id, *a, *b));
    }
    new
}

fn describe_ranges(ranges: &[(u64, u64)]) -> String {
    ranges
        .iter()
        .take(5)
        .map(|(a, b)| format!("{a}-{b}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Limite de espera quando outro processo segura a trava da nuvem: cobre uma rodada lenta
/// (`http::TOTAL_TIMEOUT = 60 s`) com folga sem prender o laço periódico (`60 s`) indefinidamente.
pub const CLOUD_LOCK_WAIT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(90);

/// Caminho da trava de SO ao lado do banco (`<banco>.cloud_sync.lock`): app e daemon já precisam
/// de escrita nessa pasta para o SQLite/WAL, e bancos distintos no mesmo diretório não colidem.
pub fn cloud_lock_path_for_db(db_path: &Path) -> std::path::PathBuf {
    let file_name = db_path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .unwrap_or("chronos.db");
    db_path.with_file_name(format!("{file_name}.cloud_sync.lock"))
}

struct CloudOsLock {
    // Nunca apagar o arquivo no Drop: evita a corrida unlink/recreate em inodes distintos.
    // O kernel libera o flock/LockFileEx automaticamente ao fechar o descritor ou morrer o processo.
    _file: std::fs::File,
}

#[cfg(unix)]
fn ensure_db_owner_can_access_lock(lock_file: &std::fs::File, db_path: &Path) {
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::io::AsRawFd;
    if unsafe { libc::geteuid() } != 0 {
        return;
    }
    let meta = std::fs::metadata(db_path).or_else(|_| {
        db_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))
            .and_then(std::fs::metadata)
    });
    if let Ok(m) = meta {
        let uid = m.uid();
        let gid = m.gid();
        if uid != 0 {
            let _ = unsafe { libc::fchown(lock_file.as_raw_fd(), uid, gid) };
        }
    }
}

fn open_cloud_lock_file(lock_path: &Path, db_path: &Path) -> std::io::Result<std::fs::File> {
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let file = opts.open(lock_path)?;
    #[cfg(unix)]
    ensure_db_owner_can_access_lock(&file, db_path);
    #[cfg(not(unix))]
    let _ = db_path;
    Ok(file)
}

async fn acquire_cloud_lock(
    ctx: &SyncContext,
    wait_timeout: std::time::Duration,
) -> Result<Option<Option<CloudOsLock>>, String> {
    let Some(db_path) = ctx.db.db_path() else {
        // Banco em memória (testes unitários): sem arquivo no disco nem concorrência entre processos.
        return Ok(Some(None));
    };
    let lock_path = cloud_lock_path_for_db(&db_path);
    let file = open_cloud_lock_file(&lock_path, &db_path).map_err(|e| {
        format!(
            "não foi possível abrir/criar trava da nuvem ({}): {e}",
            lock_path.display()
        )
    })?;
    let deadline = tokio::time::Instant::now() + wait_timeout;
    let mut backoff = std::time::Duration::from_millis(10);
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Some(Some(CloudOsLock { _file: file }))),
            Err(std::fs::TryLockError::WouldBlock) => {
                let now = tokio::time::Instant::now();
                if now >= deadline {
                    return Ok(None);
                }
                let sleep_for = backoff.min(deadline - now);
                tokio::time::sleep(sleep_for).await;
                backoff = (backoff * 2).min(std::time::Duration::from_millis(200));
            }
            Err(std::fs::TryLockError::Error(e)) => {
                return Err(format!(
                    "falha ao travar arquivo de sincronização ({}): {e}",
                    lock_path.display()
                ));
            }
        }
    }
}

/// Uma rodada de sincronização pela nuvem: envia o que falta, confere apagamentos e aplica os
/// lotes novos dos pareados. `skip_download`: aparelhos que acabaram de sincronizar pela rede
/// local (a rede local tem preferência; o envio à nuvem continua para quem está fora da rede).
pub async fn cloud_sync_once(
    ctx: &SyncContext,
    backend: &CloudBackend,
    skip_download: &HashSet<String>,
    now_utc: i64,
) -> CloudSyncOutcome {
    cloud_sync_once_with_lock_timeout(
        ctx,
        backend,
        skip_download,
        now_utc,
        CLOUD_LOCK_WAIT_TIMEOUT,
    )
    .await
}

pub(crate) async fn cloud_sync_once_with_lock_timeout(
    ctx: &SyncContext,
    backend: &CloudBackend,
    skip_download: &HashSet<String>,
    now_utc: i64,
    lock_wait_timeout: std::time::Duration,
) -> CloudSyncOutcome {
    let generation = ctx.db.with_conn(|c| Ok(state_generation(c))).unwrap_or(0);
    let _os_lock = match acquire_cloud_lock(ctx, lock_wait_timeout).await {
        Ok(Some(guard)) => guard,
        Ok(None) => {
            return CloudSyncOutcome {
                skipped_busy: true,
                ..Default::default()
            };
        }
        Err(msg) => {
            return CloudSyncOutcome {
                error: Some(msg),
                ..Default::default()
            };
        }
    };

    // Conta trocada enquanto esperava a trava: `backend` é da conta antiga; a próxima rodada usa a nova.
    if ctx.db.with_conn(|c| Ok(state_generation(c))).unwrap_or(generation) != generation {
        return CloudSyncOutcome {
            skipped_busy: true,
            ..Default::default()
        };
    }

    let mut out = CloudSyncOutcome::default();
    // M35-KEYS-REGEN: antes de registrar o aparelho e de ler `own_uploaded` (o aparelho novo recomeça em seq 1).
    let keys = ctx.device_keys();
    let _ = ctx
        .db
        .with_conn(|c| super::merge::ensure_local_identity_if_keys_persisted(c, &keys, now_utc, super::service::sync_keys_persisted()));
    let mut state = ctx.db.with_conn(|c| Ok(load_state(c))).unwrap_or_default();

    let res = run_cloud_sync(ctx, backend, skip_download, now_utc, &mut state, &mut out).await;

    if let Err(e) = res {
        if matches!(e, SyncError::Unauthorized(_)) {
            out.unauthorized = true;
            if state.verified && !state.token_revoked_reported {
                let local_id = ctx
                    .db
                    .with_conn(|c| Ok(local_device_id_from_conn(c)))
                    .unwrap_or_default();
                record_cloud_tamper(
                    ctx,
                    &local_id,
                    now_utc,
                    TAMPER_TOKEN_REVOKED,
                    "A nuvem recusou as credenciais deste aparelho (token revogado ou conta alterada).",
                    &mut state,
                    &mut out,
                );
                state.token_revoked_reported = true;
            }
        }
        out.error = Some(e.to_string());
    }

    if out.error.is_none() {
        state.last_sync_utc = now_utc;
    }
    state.last_error = out.error.clone();
    state.last_warnings = out.warnings.iter().take(5).cloned().collect();
    let _ = ctx.db.with_conn(|c| save_state_if_current(c, &state, generation, now_utc));
    if out.downloaded_entries > 0 {
        if let Some(cb) = &ctx.on_remote_change {
            cb();
        }
    }
    out
}

async fn run_cloud_sync(
    ctx: &SyncContext,
    backend: &CloudBackend,
    skip_download: &HashSet<String>,
    now_utc: i64,
    state: &mut CloudState,
    out: &mut CloudSyncOutcome,
) -> Result<(), SyncError> {
    // Antes do registro: quem saiu já trocou a chave do grupo e este aparelho não o leria mais.
    if crate::guardian_release::drop_guardian_cloud(ctx, now_utc)
        || crate::guardian_release::check_cloud(ctx, backend, now_utc).await
    {
        return Ok(());
    }
    let Some(group) = GroupKeyState::load_at(&ctx.group_key_path)? else {
        // Ainda sem grupo (nenhum pareamento): nada a trocar.
        return Ok(());
    };
    // MULTI: publica o próprio registro e traz aparelhos novos do grupo antes de listar os pares.
    match super::registry::refresh_registry_checked(ctx, backend, now_utc).await {
        Ok((_added, true)) => {
            state.token_revoked_reported = false;
            out.warnings.push(
                "Esta nuvem já pertence a outro grupo de aparelhos; entre no grupo com a senha antes de sincronizar."
                    .into(),
            );
            return Ok(());
        }
        Ok((added, false)) => out.new_devices += added,
        Err(e @ (SyncError::Unauthorized(_) | SyncError::ProviderUnavailable(_))) => return Err(e),
        Err(e) => out.warnings.push(format!("registro de aparelhos: {e}")),
    }
    let keys = ctx.device_keys();
    let (local_id, peers, label_before) = ctx.db.with_conn(|conn| {
        let local_id = local_device_id_from_conn(conn);
        let _ = capture_local_outbox(conn, &keys, &local_id, now_utc);
        // VERSION-COMPAT: registros guardados sem entender (versão anterior do app) que agora esta versão conhece.
        let _ = super::merge::reprocess_unknown_payloads(conn, now_utc);
        let prev_ids: HashSet<String> = super::registry::previous_device_ids(conn)
            .into_iter()
            .collect();
        let peers: Vec<_> = list_paired_devices(conn)?
            .into_iter()
            .filter(|p| !p.revoked && p.device_id != local_id && !prev_ids.contains(&p.device_id))
            .collect();
        let label_at = super::registry::local_label_at(conn);
        Ok((local_id, peers, label_at))
    })?;

    // Rotação de chave: os arquivos antigos ficaram ilegíveis; reenvia a corrente com a chave nova.
    if state.key_epoch != group.key_epoch {
        state.key_epoch = group.key_epoch;
        state.own_uploaded.clear();
        state.own_digests.clear();
        state.seen.clear();
        state.reported_missing.clear();
    }

    // 1. Pasta própria: lotes sumidos, truncados ou adulterados → registra e reenvia.
    let own = backend.list(&local_id).await?;
    state.verified = true;
    state.token_revoked_reported = false;
    let own_names: BTreeSet<&str> = own.names.iter().map(String::as_str).collect();
    let missing: Vec<(u64, u64)> = state
        .own_uploaded
        .iter()
        .copied()
        .filter(|(a, b)| !own_names.contains(batch_name(*a, *b).as_str()))
        .collect();
    if !missing.is_empty() {
        let kind = if own.names.is_empty() {
            TAMPER_FOLDER_WIPED
        } else {
            TAMPER_BATCH_MISSING
        };
        let detail = format!(
            "{} lote(s) deste aparelho sumiram da nuvem (seq {}); reenviando.",
            missing.len(),
            describe_ranges(&missing)
        );
        if mark_missing(state, &local_id, &missing) {
            record_cloud_tamper(ctx, &local_id, now_utc, kind, &detail, state, out);
        } else {
            engage_reserve_under_anti_cheat(ctx, now_utc, out);
        }
        for (a, b) in &missing {
            let (_, digest) = upload_own_range(ctx, backend, &group, &local_id, *a, *b).await?;
            state.reported_missing.remove(&missing_key(&local_id, *a, *b));
            state.own_digests.insert(batch_name(*a, *b), digest);
            out.reuploaded_batches += 1;
        }
    }

    let present_own: Vec<(u64, u64)> = state
        .own_uploaded
        .iter()
        .copied()
        .filter(|(a, b)| own_names.contains(batch_name(*a, *b).as_str()))
        .collect();
    for (a, b) in present_own {
        let name = batch_name(a, b);
        let bytes = match backend.get(&local_id, &name).await {
            Ok(bytes) => bytes,
            Err(e @ (SyncError::Unauthorized(_) | SyncError::ProviderUnavailable(_))) => {
                return Err(e)
            }
            Err(SyncError::Network(m)) if m.contains("404") => {
                let detail = format!("Lote {name} deste aparelho sumiu da nuvem; reenviando.");
                record_cloud_tamper(ctx, &local_id, now_utc, TAMPER_BATCH_MISSING, &detail, state, out);
                let (_, digest) = upload_own_range(ctx, backend, &group, &local_id, a, b).await?;
                state.own_digests.insert(name, digest);
                out.reuploaded_batches += 1;
                continue;
            }
            Err(e) => {
                out.warnings.push(format!("ao conferir lote {name}: {e}"));
                continue;
            }
        };
        let actual_digest = batch_digest(&bytes);
        let digest_ok = state
            .own_digests
            .get(&name)
            .is_some_and(|exp| *exp == actual_digest);
        if digest_ok {
            continue;
        }
        let open_res = open_batch(&group.group_key, Some(group.key_epoch), &bytes);
        if state.own_digests.get(&name).is_none() {
            if let Ok(ref batch) = open_res {
                if batch.sender_device_id == local_id
                    && batch.seq_start == a
                    && batch.seq_end == b
                {
                    state.own_digests.insert(name, actual_digest);
                    continue;
                }
            }
        }
        if matches!(open_res, Err(SyncError::TruncatedPacket(_))) {
            out.warnings.push(format!(
                "Lote próprio {name} incompleto na nuvem; reenviando."
            ));
        } else {
            let detail = format!(
                "Lote {name} deste aparelho foi adulterado na nuvem; reenviando."
            );
            record_cloud_tamper(ctx, &local_id, now_utc, TAMPER_BATCH_CORRUPT, &detail, state, out);
            out.warnings.push(detail);
        }
        let (_, digest) = upload_own_range(ctx, backend, &group, &local_id, a, b).await?;
        state.own_digests.insert(name, digest);
        out.reuploaded_batches += 1;
    }

    // 2. Lote novo (tudo que o diário local tem além do que já foi enviado).
    let uploaded_head = state.own_uploaded.iter().map(|r| r.1).max().unwrap_or(0);
    let local_head = ctx.db.with_conn(|c| local_journal_head(c).map(|h| h.0))?;
    if local_head > uploaded_head {
        let (count, digest) =
            upload_own_range(ctx, backend, &group, &local_id, uploaded_head + 1, local_head)
                .await?;
        state.own_uploaded.push((uploaded_head + 1, local_head));
        state
            .own_digests
            .insert(batch_name(uploaded_head + 1, local_head), digest);
        out.uploaded_batches += 1;
        out.uploaded_entries += count;
    }

    // 3. Pastas dos pareados: confere apagamento (reenvia de nossa cópia) e aplica o que é novo.
    for peer in peers {
        let listing = match backend.list(&peer.device_id).await {
            Ok(l) => l,
            Err(e @ (SyncError::Unauthorized(_) | SyncError::ProviderUnavailable(_))) => {
                return Err(e)
            }
            Err(e) => {
                out.warnings.push(format!("{}: {e}", peer.device_id));
                continue;
            }
        };
        let mut ranges: Vec<(u64, u64, String)> = Vec::new();
        for n in &listing.names {
            match parse_batch_name(n) {
                Some((a, b)) => ranges.push((a, b, n.clone())),
                None => out.warnings.push(format!(
                    "{}: arquivo com nome mal formado na nuvem ignorado ({n}).",
                    peer.device_id
                )),
            }
        }
        ranges.sort();

        let present: BTreeSet<&str> = listing.names.iter().map(String::as_str).collect();
        let seen = state.seen.entry(peer.device_id.clone()).or_default();
        let vanished: Vec<(u64, u64)> = seen
            .iter()
            .copied()
            .filter(|(a, b)| !present.contains(batch_name(*a, *b).as_str()))
            .collect();
        for (a, b, _) in &ranges {
            if !seen.contains(&(*a, *b)) {
                seen.push((*a, *b));
            }
            state.reported_missing.remove(&missing_key(&peer.device_id, *a, *b));
        }
        if !vanished.is_empty() {
            let kind = if listing.names.is_empty() {
                TAMPER_FOLDER_WIPED
            } else {
                TAMPER_BATCH_MISSING
            };
            let detail = format!(
                "{} lote(s) do aparelho {} sumiram da nuvem (seq {}); reenviando da cópia local.",
                vanished.len(),
                peer.device_id,
                describe_ranges(&vanished)
            );
            if mark_missing(state, &peer.device_id, &vanished) {
                record_cloud_tamper(ctx, &local_id, now_utc, kind, &detail, state, out);
            } else {
                engage_reserve_under_anti_cheat(ctx, now_utc, out);
            }
            for (a, b) in &vanished {
                let sealed = ctx.db.with_conn(|conn| {
                    match export_remote_batch_range(conn, &peer.device_id, *a, *b, group.key_epoch)? {
                        Some(batch) => Ok(Some(seal_batch(&group.group_key, &batch)?)),
                        None => Ok(None),
                    }
                })?;
                match sealed {
                    Some(bytes) => {
                        backend
                            .put(&peer.device_id, &batch_name(*a, *b), bytes)
                            .await?;
                        state.reported_missing.remove(&missing_key(&peer.device_id, *a, *b));
                        out.reuploaded_batches += 1;
                    }
                    None => out.warnings.push(format!(
                        "{}: sem cópia local do lote {a}-{b}; outro aparelho precisa reenviá-lo.",
                        peer.device_id
                    )),
                }
            }
        }

        if skip_download.contains(&peer.device_id) {
            continue;
        }
        let applied_from_peer = sync_peer_batches(
            ctx,
            backend,
            &group,
            &local_id,
            &peer,
            &ranges,
            now_utc,
            state,
            out,
        )
        .await?;
        if applied_from_peer > 0 {
            out.downloaded_entries += applied_from_peer;
            let _ = ctx.db.with_conn(|conn| {
                update_paired_device_sync_status(conn, &peer.device_id, "ok", None, None)
            });
        }
    }
    if out.downloaded_entries > 0 {
        let label_after = ctx
            .db
            .with_conn(|conn| Ok(super::registry::local_label_at(conn)))
            .unwrap_or(label_before);
        if label_after != label_before {
            let _ = super::registry::publish_own_record(ctx, backend, &group, now_utc).await;
        }
    }
    Ok(())
}

enum FetchedBatch {
    Readable(SyncBatch),
    Stale,
    Truncated(String),
    Corrupt(String),
    GetError(String),
    OtherError(String),
}

async fn fetch_peer_batch(
    backend: &CloudBackend,
    group: &GroupKeyState,
    peer_id: &str,
    a: u64,
    b: u64,
    name: &str,
) -> Result<FetchedBatch, SyncError> {
    let bytes = match backend.get(peer_id, name).await {
        Ok(b) => b,
        Err(e @ (SyncError::Unauthorized(_) | SyncError::ProviderUnavailable(_))) => return Err(e),
        Err(e) => return Ok(FetchedBatch::GetError(e.to_string())),
    };
    match open_batch(&group.group_key, Some(group.key_epoch), &bytes) {
        Ok(batch) => {
            if batch.sender_device_id != peer_id {
                return Ok(FetchedBatch::OtherError(
                    SyncError::DeviceIdMismatch {
                        expected: peer_id.to_string(),
                        got: batch.sender_device_id,
                    }
                    .to_string(),
                ));
            }
            if batch.seq_start != a || batch.seq_end != b {
                return Ok(FetchedBatch::Corrupt(format!(
                    "intervalo do lote {name} ({a}-{b}) difere do conteúdo ({}-{})",
                    batch.seq_start, batch.seq_end
                )));
            }
            Ok(FetchedBatch::Readable(batch))
        }
        Err(SyncError::StaleKeyEpoch { .. }) => Ok(FetchedBatch::Stale),
        Err(SyncError::TruncatedPacket(msg)) => Ok(FetchedBatch::Truncated(msg)),
        Err(e @ (SyncError::Crypto(_) | SyncError::InvalidPacket(_))) => {
            Ok(FetchedBatch::Corrupt(e.to_string()))
        }
        Err(e) => Ok(FetchedBatch::OtherError(e.to_string())),
    }
}

fn flush_stale_skip(
    ctx: &SyncContext,
    local_id: &str,
    peer_id: &str,
    range: (u64, u64),
    now_utc: i64,
    state: &mut CloudState,
    out: &mut CloudSyncOutcome,
) {
    let detail = format!(
        "{peer_id}: lote(s) de época de chave antiga pulados na nuvem (seq {}-{}).",
        range.0, range.1
    );
    if state.reported_stale.insert(format!("{peer_id}:{}-{}", range.0, range.1)) {
        record_cloud_tamper(
            ctx,
            local_id,
            now_utc,
            TAMPER_STALE_EPOCH_SKIP,
            &detail,
            state,
            out,
        );
    }
    out.warnings.push(detail);
}

fn emit_peer_batch_error(
    ctx: &SyncContext,
    local_id: &str,
    peer: &PairedDevice,
    name: &str,
    fetched: &FetchedBatch,
    now_utc: i64,
    state: &mut CloudState,
    out: &mut CloudSyncOutcome,
) {
    match fetched {
        FetchedBatch::Truncated(msg) => out.warnings.push(format!(
            "{}: lote {name} incompleto na nuvem ({msg}); aguardando reenvio.",
            peer.device_id
        )),
        FetchedBatch::Corrupt(err) => {
            let detail = format!(
                "Lote {name} de {} corrompido ou alterado na nuvem: {err}",
                peer.device_id
            );
            record_cloud_tamper(
                ctx,
                local_id,
                now_utc,
                TAMPER_BATCH_CORRUPT,
                &detail,
                state,
                out,
            );
            out.warnings.push(detail);
        }
        FetchedBatch::GetError(err) => out.warnings.push(format!("{}: {err}", peer.device_id)),
        FetchedBatch::OtherError(err) => {
            out.warnings.push(format!("{}: {name}: {err}", peer.device_id))
        }
        FetchedBatch::Readable(_) | FetchedBatch::Stale => {}
    }
}

#[allow(clippy::too_many_arguments)]
async fn sync_peer_batches(
    ctx: &SyncContext,
    backend: &CloudBackend,
    group: &GroupKeyState,
    local_id: &str,
    peer: &PairedDevice,
    ranges: &[(u64, u64, String)],
    now_utc: i64,
    state: &mut CloudState,
    out: &mut CloudSyncOutcome,
) -> Result<usize, SyncError> {
    let initial_head = ctx
        .db
        .with_conn(|c| remote_journal_head(c, &peer.device_id).map(|h| h.0))?;
    let mut head = initial_head;
    let mut stale_skip_until: Option<u64> = None;
    let mut pending_skip: Option<(u64, u64)> = None;
    let mut applied_from_peer = 0usize;

    let n = ranges.len();
    let mut cache: Vec<Option<FetchedBatch>> = (0..n).map(|_| None).collect();
    let mut consumed = vec![false; n];

    loop {
        let mut frontier = Vec::new();
        let mut next_gap: Option<u64> = None;
        for (idx, (a, b, _)) in ranges.iter().enumerate() {
            if consumed[idx] {
                continue;
            }
            if *b <= head {
                consumed[idx] = true;
                continue;
            }
            if *a <= head + 1 {
                frontier.push(idx);
            } else {
                next_gap = Some(next_gap.map_or(*a, |prev| prev.min(*a)));
            }
        }

        if frontier.is_empty() {
            if let Some(skip_range) = pending_skip.take() {
                flush_stale_skip(ctx, local_id, &peer.device_id, skip_range, now_utc, state, out);
            }
            if let Some(a) = next_gap {
                out.warnings.push(format!(
                    "{}: lacuna na nuvem (faltam seq {}-{}); aguardando reenvio.",
                    peer.device_id,
                    head + 1,
                    a - 1
                ));
            }
            break;
        }

        // Prioridade 1: qualquer arquivo na fronteira que decodifica na época atual.
        let mut readable_idx: Option<usize> = None;
        for &idx in &frontier {
            if cache[idx].is_none() {
                let (a, b, ref name) = ranges[idx];
                cache[idx] = Some(
                    fetch_peer_batch(backend, group, &peer.device_id, a, b, name).await?,
                );
            }
            if matches!(cache[idx], Some(FetchedBatch::Readable(_))) {
                readable_idx = Some(idx);
                break;
            }
        }

        if let Some(idx) = readable_idx {
            if let Some(skip_range) = pending_skip.take() {
                flush_stale_skip(ctx, local_id, &peer.device_id, skip_range, now_utc, state, out);
            }
            let Some(FetchedBatch::Readable(ref batch)) = cache[idx] else {
                unreachable!()
            };
            let (_, _, ref name) = ranges[idx];
            let applied = ctx.db.with_conn(|conn| {
                apply_remote_batch_after_stale_epoch(conn, batch, stale_skip_until, now_utc)
            });
            match applied {
                Ok(rep) => {
                    out.warnings.extend(rep.warnings);
                    applied_from_peer += rep.applied_entries;
                    head = head.max(batch.seq_end);
                    stale_skip_until = None;
                    consumed[idx] = true;
                    continue;
                }
                Err(SyncError::Equivocation { .. }) => {
                    let peer_label = if peer.display_name.trim().is_empty()
                        || peer.display_name == peer.device_id
                    {
                        peer.device_id.clone()
                    } else {
                        format!("{} ({})", peer.display_name, peer.device_id)
                    };
                    out.warnings.push(format!(
                        "O histórico de {peer_label} ficou conflitante; peça para ele sair e entrar de novo no grupo."
                    ));
                    break;
                }
                Err(e) => {
                    out.warnings.push(format!("{}: {name}: {e}", peer.device_id));
                    break;
                }
            }
        }

        // Prioridade 2: erro não-stale (truncado/corrompido/rede) na fronteira nunca é pulado.
        if let Some(&err_idx) = frontier
            .iter()
            .find(|&&idx| !matches!(cache[idx], Some(FetchedBatch::Stale)))
        {
            if let Some(skip_range) = pending_skip.take() {
                flush_stale_skip(ctx, local_id, &peer.device_id, skip_range, now_utc, state, out);
            }
            let (_, _, ref name) = ranges[err_idx];
            if let Some(ref fetched) = cache[err_idx] {
                emit_peer_batch_error(ctx, local_id, peer, name, fetched, now_utc, state, out);
            }
            break;
        }

        // Todos na fronteira são StaleKeyEpoch: inspeciona o resto para não engolir sobrepostos e
        // limitar o pulo ao maior seq legível conhecido + 1.
        let stale_idx = frontier[0];
        let (_, b, _) = ranges[stale_idx];
        let skip_from = head + 1;

        for (j, (aj, bj, name_j)) in ranges.iter().enumerate() {
            if j == stale_idx || consumed[j] || *bj <= head {
                continue;
            }
            if cache[j].is_none() {
                cache[j] = Some(
                    fetch_peer_batch(backend, group, &peer.device_id, *aj, *bj, name_j).await?,
                );
            }
        }

        let mut max_readable_seq = initial_head.max(head);
        let mut earliest_non_stale_start: Option<u64> = None;
        for (j, (aj, bj, _)) in ranges.iter().enumerate() {
            if let Some(FetchedBatch::Readable(ref batch)) = cache[j] {
                max_readable_seq = max_readable_seq.max(batch.seq_end);
            }
            if j != stale_idx
                && !consumed[j]
                && *bj > head
                && *aj <= b
                && !matches!(cache[j], Some(FetchedBatch::Stale))
            {
                let start_j = match cache[j] {
                    Some(FetchedBatch::Readable(ref batch)) => batch.seq_start,
                    _ => *aj,
                };
                earliest_non_stale_start =
                    Some(earliest_non_stale_start.map_or(start_j, |prev| prev.min(start_j)));
            }
        }

        let mut skip_end = b.min(max_readable_seq.saturating_add(1));
        if let Some(next_start) = earliest_non_stale_start {
            if next_start > skip_from {
                skip_end = skip_end.min(next_start - 1);
            }
        }
        consumed[stale_idx] = true;
        if skip_end >= skip_from {
            head = head.max(skip_end);
            stale_skip_until = Some(stale_skip_until.map_or(skip_end, |prev| prev.max(skip_end)));
            pending_skip = match pending_skip {
                Some((prev_a, prev_b)) if skip_from <= prev_b + 1 => {
                    Some((prev_a.min(skip_from), prev_b.max(skip_end)))
                }
                Some(prev) => {
                    flush_stale_skip(ctx, local_id, &peer.device_id, prev, now_utc, state, out);
                    Some((skip_from, skip_end))
                }
                None => Some((skip_from, skip_end)),
            };
        }
    }

    Ok(applied_from_peer)
}

fn batch_digest(bytes: &[u8]) -> OwnBatchDigest {
    let digest = ring::digest::digest(&ring::digest::SHA256, bytes);
    OwnBatchDigest {
        len: bytes.len(),
        sha256_hex: super::journal::encode_hex(digest.as_ref()),
    }
}

async fn upload_own_range(
    ctx: &SyncContext,
    backend: &CloudBackend,
    group: &GroupKeyState,
    local_id: &str,
    a: u64,
    b: u64,
) -> Result<(usize, OwnBatchDigest), SyncError> {
    let (sealed, count) = ctx.db.with_conn(|conn| {
        let batch = export_local_batch_range(conn, local_id, a, b, group.key_epoch)?
            .ok_or_else(|| SyncError::InvalidPacket(format!("diário local sem seq {a}-{b}")))?;
        let count = batch.entries.len();
        Ok((seal_batch(&group.group_key, &batch)?, count))
    })?;
    let digest = batch_digest(&sealed);
    backend.put(local_id, &batch_name(a, b), sealed).await?;
    Ok((count, digest))
}

/// Recusas de desconectar (Anti-Burla ativo; filho no modo parental sem senha do responsável).
pub fn check_disconnect_allowed(conn: &Connection, now_utc: i64) -> Result<(), SyncError> {
    check_disconnect_allowed_with_auth(conn, None, now_utc)
}

pub fn check_disconnect_allowed_with_auth(
    conn: &Connection,
    guardian_password: Option<&str>,
    now_utc: i64,
) -> Result<(), SyncError> {
    if is_parental_child(conn) {
        let Some(pw) = guardian_password.map(str::trim).filter(|s| !s.is_empty()) else {
            return Err(SyncError::LooseningRejected {
                entity_id: "cloud_account".into(),
                reason: "Modo parental: só o responsável pode desconectar a nuvem.".into(),
            });
        };
        match super::auth::check_guardian_password_rate_limited(conn, pw, now_utc) {
            super::auth::GuardianPasswordCheck::Valid => {}
            super::auth::GuardianPasswordCheck::Invalid { .. } => {
                return Err(SyncError::Unauthorized(
                    "Senha do responsável incorreta para desconectar a nuvem.".into(),
                ));
            }
            super::auth::GuardianPasswordCheck::RateLimited { remaining_secs, .. } => {
                return Err(SyncError::Unauthorized(
                    super::auth::guardian_password_rate_limit_message(remaining_secs),
                ));
            }
        }
        return Ok(());
    }
    if local_anti_cheat_active(conn, now_utc) {
        return Err(SyncError::LooseningRejected {
            entity_id: "cloud_account".into(),
            reason: "Anti-Burla ativo: não é possível desconectar a nuvem agora.".into(),
        });
    }
    Ok(())
}

fn is_parental_child(conn: &Connection) -> bool {
    local_app_mode(conn).eq_ignore_ascii_case("PARENTAL")
        && local_device_role(conn).eq_ignore_ascii_case("CHILD")
}

pub fn requires_privileged_cloud_storage_for(
    is_android: bool,
    is_child: bool,
    anti_cheat_active: bool,
) -> bool {
    !is_android && (is_child || anti_cheat_active)
}

pub fn requires_privileged_cloud_storage(conn: &Connection, now_utc: i64) -> bool {
    requires_privileged_cloud_storage_for(
        cfg!(target_os = "android"),
        is_parental_child(conn),
        local_anti_cheat_active(conn, now_utc),
    )
}

/// Uma operação de conta por vez neste processo. Vale para quem NÃO está com a trava do banco: nunca pegar com ela presa.
static ACCOUNT_OP: parking_lot::Mutex<()> = parking_lot::const_mutex(());

fn save_account_to(privileged: bool, group_key_path: &Path, account: &account::CloudAccount) -> Result<(), SyncError> {
    let user_path = account_path(group_key_path);
    if !privileged {
        return account::save_account(&user_path, account);
    }
    guard_ipc::default_guard_client()
        .set_account(account)
        .map_err(SyncError::from)?;
    account::clear_account(&user_path)?;
    Ok(())
}

/// Versão para quem já está com a trava do banco (transações de pareamento). Fora disso, [`save_cloud_account`].
pub fn save_cloud_account_for_mode(
    conn: &Connection,
    group_key_path: &Path,
    account: &account::CloudAccount,
    now_utc: i64,
) -> Result<(), SyncError> {
    save_account_to(requires_privileged_cloud_storage(conn, now_utc), group_key_path, account)
}

/// O Guard pode demorar a responder: lê do banco se a conta fica no serviço, SOLTA a trava e só então fala com ele
/// (com a trava presa, bloqueio e telas esperariam junto). Se o modo mudar no meio, a próxima rodada migra a conta.
fn privileged_storage(db: &SyncDb, now_utc: i64) -> Result<bool, SyncError> {
    db.with_conn(|conn| Ok(requires_privileged_cloud_storage(conn, now_utc)))
}

pub fn save_cloud_account(
    db: &SyncDb,
    group_key_path: &Path,
    account: &account::CloudAccount,
    now_utc: i64,
) -> Result<(), SyncError> {
    let _op = ACCOUNT_OP.lock();
    save_account_to(privileged_storage(db, now_utc)?, group_key_path, account)
}

/// Leva a conta do arquivo do usuário para o serviço (só quando ele é quem guarda a conta).
fn migrate_user_account(group_key_path: &Path) -> Result<(), SyncError> {
    let user_path = account_path(group_key_path);
    if !user_path.exists() {
        return Ok(());
    }
    let guard = guard_ipc::default_guard_client();
    if guard.status().map_err(SyncError::from)?.connected {
        return account::clear_account(&user_path);
    }
    let Some(acc) = account::load_account(&user_path)? else {
        return Ok(());
    };
    guard.set_account(&acc).map_err(SyncError::from)?;
    // Trocada no meio (outro processo): a nova fica e migra na próxima rodada.
    if account::load_account(&user_path)?.is_none_or(|disk| disk == acc) {
        account::clear_account(&user_path)?;
    }
    Ok(())
}

fn cloud_status_from(privileged: bool, group_key_path: &Path) -> Result<Option<account::CloudAccountSummary>, SyncError> {
    if !privileged {
        if let Some(acc) = account::load_account(&account_path(group_key_path))? {
            return Ok(Some(acc.summary()));
        }
        if !cfg!(target_os = "android") {
            if let Ok(summary) = guard_ipc::default_guard_client().status() {
                if summary.connected {
                    return Ok(Some(summary));
                }
            }
        }
        return Ok(None);
    }
    migrate_user_account(group_key_path)?;
    let summary = guard_ipc::default_guard_client()
        .status()
        .map_err(SyncError::from)?;
    Ok(summary.connected.then_some(summary))
}

#[cfg(test)]
pub fn resolve_cloud_status_for_mode(
    conn: &Connection,
    group_key_path: &Path,
    now_utc: i64,
) -> Result<Option<account::CloudAccountSummary>, SyncError> {
    cloud_status_from(requires_privileged_cloud_storage(conn, now_utc), group_key_path)
}

pub fn resolve_cloud_status(
    db: &SyncDb,
    group_key_path: &Path,
    now_utc: i64,
) -> Result<Option<account::CloudAccountSummary>, SyncError> {
    let _op = ACCOUNT_OP.lock();
    cloud_status_from(privileged_storage(db, now_utc)?, group_key_path)
}

pub fn resolve_cloud_backend(
    db: &SyncDb,
    group_key_path: &Path,
    now_utc: i64,
) -> Result<Option<CloudBackend>, SyncError> {
    let _op = ACCOUNT_OP.lock();
    if !privileged_storage(db, now_utc)? {
        let user_path = account_path(group_key_path);
        if let Some(acc) = account::load_account(&user_path)? {
            return Ok(Some(CloudBackend::new(acc, Some(user_path))));
        }
        if !cfg!(target_os = "android") {
            let guard = guard_ipc::default_guard_client();
            if let Ok(summary) = guard.status() {
                if summary.connected {
                    return Ok(Some(CloudBackend::from_guard(guard, summary.provider)));
                }
            }
        }
        return Ok(None);
    }
    migrate_user_account(group_key_path)?;
    let guard = guard_ipc::default_guard_client();
    let summary = guard.status().map_err(SyncError::from)?;
    Ok(summary
        .connected
        .then(|| CloudBackend::from_guard(guard, summary.provider)))
}

pub async fn sync_with_cloud_for_mode(
    ctx: &SyncContext,
    skip_download: &HashSet<String>,
    now_utc: i64,
) -> CloudSyncOutcome {
    let resolved = resolve_cloud_backend(&ctx.db, &ctx.group_key_path, now_utc);
    match resolved {
        Ok(Some(backend)) => cloud_sync_once(ctx, &backend, skip_download, now_utc).await,
        Ok(None) => CloudSyncOutcome::default(),
        Err(SyncError::Crypto(msg)) => {
            let mut out = CloudSyncOutcome::default();
            let mut state = ctx.db.with_conn(|c| Ok(load_state(c))).unwrap_or_default();
            let local_id = ctx
                .db
                .with_conn(|c| Ok(local_device_id_from_conn(c)))
                .unwrap_or_default();
            let detail = format!("Credencial da nuvem no serviço corrompida ou alterada: {msg}");
            record_cloud_tamper(
                ctx,
                &local_id,
                now_utc,
                TAMPER_CREDENTIAL_CORRUPT,
                &detail,
                &mut state,
                &mut out,
            );
            state.last_error = Some(detail.clone());
            out.error = Some(detail);
            let _ = ctx.db.with_conn(|c| save_state(c, &state, now_utc));
            out
        }
        Err(e) => {
            let msg = match e {
                SyncError::Network(m)
                | SyncError::Unauthorized(m)
                | SyncError::ProviderUnavailable(m) => m,
                other => other.to_string(),
            };
            let mut state = ctx.db.with_conn(|c| Ok(load_state(c))).unwrap_or_default();
            state.last_error = Some(msg.clone());
            let _ = ctx.db.with_conn(|c| save_state(c, &state, now_utc));
            CloudSyncOutcome {
                error: Some(msg),
                ..Default::default()
            }
        }
    }
}

/// Revisão da última conta do responsável aplicada neste filho (S3-1).
/// Em versões anteriores, o pareamento gravava aqui o relógio do filho; por isso a fonte
/// autoritativa vinda do responsável fica em [`ACCOUNT_PARENT_REV_KEY`].
pub const ACCOUNT_REV_APPLIED_KEY: &str = "cloud_account_rev_applied";

/// Revisão/marca vinda exclusivamente do responsável (S3-1 / S31-9): relógio ou revisão do pai
/// recebida no pareamento ou na última atualização aplicada. Nunca recebe o relógio do filho.
pub const ACCOUNT_PARENT_REV_KEY: &str = "cloud_account_parent_rev";

fn upsert_cfg(conn: &Connection, key: &str, value: &str, now_utc: i64) -> Result<(), SyncError> {
    conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
        rusqlite::params![key, value, now_utc],
    )?;
    Ok(())
}

/// Registra a marca inicial de revisão de conta vinda do responsável ao parear (`Some(parent_utc)`),
/// ou limpa marcas antigas quando o pareamento veio de versão anterior sem hora do pai (`None`).
pub fn record_pairing_account_revision(
    conn: &Connection,
    parent_now_utc: Option<i64>,
    now_utc: i64,
) -> Result<(), SyncError> {
    match parent_now_utc {
        Some(rev) => {
            upsert_cfg(conn, ACCOUNT_PARENT_REV_KEY, &rev.to_string(), now_utc)?;
            upsert_cfg(conn, ACCOUNT_REV_APPLIED_KEY, &rev.to_string(), now_utc)?;
        }
        None => {
            conn.execute(
                "DELETE FROM app_config WHERE key IN (?1, ?2)",
                [ACCOUNT_PARENT_REV_KEY, ACCOUNT_REV_APPLIED_KEY],
            )?;
        }
    }
    Ok(())
}

/// S3-1 (lado do responsável): registra no diário a conta nova (ou `None` ao desconectar) para os
/// filhos já pareados. Vai pela rede local e pela nuvem como qualquer entrada assinada. Devolve
/// `true` se havia filho pareado (a entrada foi gravada).
pub fn publish_account_update(
    conn: &Connection,
    keys: &DeviceKeys,
    account: Option<&account::CloudAccount>,
    now_utc: i64,
) -> Result<bool, SyncError> {
    if is_parental_child(conn) {
        return Ok(false);
    }
    let has_children = list_paired_devices(conn)?
        .iter()
        .any(|p| !p.revoked && p.role.eq_ignore_ascii_case("CHILD"));
    if !has_children {
        return Ok(false);
    }
    let local_id = local_device_id_from_conn(conn);
    append_local_entry(
        conn,
        keys,
        &local_id,
        now_utc,
        local_anti_cheat_active(conn, now_utc),
        JournalPayload::CloudAccountUpdate {
            revision_utc: now_utc,
            account: account.cloned(),
        },
    )?;
    Ok(true)
}

/// S3-1 (lado do filho): aplica a conta mais recente publicada por um responsável pareado, se for
/// mais nova que a última aplicada (ou que o pareamento). Devolve `true` se a conta mudou.
///
/// Lê a revisão pendente, solta a trava do banco, grava a conta (Guard ou arquivo) e só então anota a revisão, se ela
/// ainda for a pendente.
pub fn apply_guardian_account(db: &SyncDb, group_key_path: &Path, now_utc: i64) -> Result<bool, SyncError> {
    let _op = ACCOUNT_OP.lock();
    let pending = db.with_conn(|conn| {
        Ok(pending_guardian_account(conn)?.map(|p| (p, requires_privileged_cloud_storage(conn, now_utc))))
    })?;
    let Some(((rev, new_account), privileged)) = pending else {
        return Ok(false);
    };
    deliver_guardian_account(privileged, group_key_path, new_account.as_ref())?;
    db.with_conn(|conn| commit_guardian_account(conn, rev, now_utc))
}

/// O mesmo para quem já tem a conexão na mão (testes).
#[cfg(test)]
pub fn apply_guardian_account_update(conn: &Connection, group_key_path: &Path, now_utc: i64) -> Result<bool, SyncError> {
    let Some((rev, new_account)) = pending_guardian_account(conn)? else {
        return Ok(false);
    };
    let privileged = requires_privileged_cloud_storage(conn, now_utc);
    deliver_guardian_account(privileged, group_key_path, new_account.as_ref())?;
    commit_guardian_account(conn, rev, now_utc)
}

fn deliver_guardian_account(
    privileged: bool,
    group_key_path: &Path,
    account: Option<&account::CloudAccount>,
) -> Result<(), SyncError> {
    if let Some(acc) = account {
        return save_account_to(privileged, group_key_path, acc);
    }
    if !cfg!(target_os = "android") {
        match guard_ipc::default_guard_client().disconnect(None, true) {
            Ok(()) | Err(guard_ipc::GuardClientError::ServiceAbsent(_)) => {}
            Err(e) => return Err(e.into()),
        }
    }
    account::clear_account(&account_path(group_key_path))
}

fn commit_guardian_account(conn: &Connection, rev: i64, now_utc: i64) -> Result<bool, SyncError> {
    // Já anotada por outro processo, ou o aparelho deixou de ser filho: não mexe no estado de agora. Se chegou uma
    // revisão ainda mais nova, anota esta e a próxima chamada aplica a outra.
    if pending_guardian_account(conn)?.is_none_or(|(pending, _)| pending < rev) {
        return Ok(false);
    }
    clear_state(conn);
    upsert_cfg(conn, ACCOUNT_PARENT_REV_KEY, &rev.to_string(), now_utc)?;
    upsert_cfg(conn, ACCOUNT_REV_APPLIED_KEY, &rev.to_string(), now_utc)?;
    Ok(true)
}

/// Contas publicadas pelos responsáveis ativos deste filho: `(revisão, conta)`. "Desconectei" (`None`) só entra se a última
/// conta enviada veio do MESMO responsável: quem desliga a própria nuvem não corta o filho da conta de outro responsável.
fn guardian_account_updates(conn: &Connection) -> Result<Vec<(i64, Option<account::CloudAccount>)>, SyncError> {
    let mut stmt = conn.prepare(
        "SELECT r.device_id, r.payload_json FROM sync_journal_remote r
         JOIN paired_devices d ON d.device_id = r.device_id
         WHERE r.payload_type = ?1 AND r.applied = 1 AND d.revoked = 0
           AND UPPER(d.role) = 'PARENT'",
    )?;
    let rows = stmt.query_map([super::journal::PAYLOAD_CLOUD_ACCOUNT_UPDATE], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    let all: Vec<(String, i64, Option<account::CloudAccount>)> = rows
        .flatten()
        .filter_map(|(from, raw)| match serde_json::from_str::<JournalPayload>(&raw) {
            Ok(JournalPayload::CloudAccountUpdate { revision_utc, account }) => Some((from, revision_utc, account)),
            _ => None,
        })
        .collect();
    let sent: Vec<(String, i64)> = all.iter().filter(|(_, _, a)| a.is_some()).map(|(f, r, _)| (f.clone(), *r)).collect();
    Ok(all
        .into_iter()
        .filter(|(from, rev, account)| {
            account.is_some()
                || sent.iter().filter(|(_, r)| r < rev).max_by_key(|(_, r)| *r).is_some_and(|(owner, _)| owner == from)
        })
        .map(|(_, rev, account)| (rev, account))
        .collect())
}

/// Guard: a última ordem dos responsáveis é mesmo "desconectar"?
pub(crate) fn guardian_ordered_disconnect(conn: &Connection) -> bool {
    guardian_account_updates(conn)
        .ok()
        .and_then(|u| u.into_iter().max_by_key(|(rev, _)| *rev))
        .is_some_and(|(_, account)| account.is_none())
}

/// Conta mais recente publicada por um responsável e ainda não aplicada neste filho: `(revisão, conta)`.
fn pending_guardian_account(conn: &Connection) -> Result<Option<(i64, Option<account::CloudAccount>)>, SyncError> {
    if !is_parental_child(conn) {
        return Ok(None);
    }
    let parent_rev: Option<i64> = conn
        .query_row(
            "SELECT value FROM app_config WHERE key = ?1",
            [ACCOUNT_PARENT_REV_KEY],
            |r| r.get::<_, String>(0),
        )
        .optional()?
        .and_then(|v| v.parse().ok());
    let updates = guardian_account_updates(conn)?;
    let applied_rev: i64 = match parent_rev {
        Some(rev) => rev,
        None => {
            // Compatibilidade com versões antigas que gravavam só `ACCOUNT_REV_APPLIED_KEY`:
            // só considera a marca legada se ela corresponder a uma atualização real do responsável
            // já aplicada no diário; se veio do relógio do filho no pareamento, não trava trocas.
            let legacy_rev: i64 = conn
                .query_row(
                    "SELECT value FROM app_config WHERE key = ?1",
                    [ACCOUNT_REV_APPLIED_KEY],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            if legacy_rev > 0 && updates.iter().any(|(r, _)| *r == legacy_rev) {
                legacy_rev
            } else {
                0
            }
        }
    };
    let mut best: Option<(i64, Option<account::CloudAccount>)> = None;
    for (revision_utc, account) in updates {
        if revision_utc > applied_rev && best.as_ref().is_none_or(|(r, _)| revision_utc > *r) {
            best = Some((revision_utc, account));
        }
    }
    Ok(best)
}

/// Desconectar a conta de nuvem. Recusado com Anti-Burla ativo e, como filho no modo parental,
/// sempre (afrouxa a proteção). Fora disso, registra um evento de tamper informativo para os
/// aparelhos pareados e apaga conta + estado local (os dados na nuvem ficam intactos).
pub fn disconnect_account(
    conn: &Connection,
    keys: &DeviceKeys,
    group_key_path: &Path,
    now_utc: i64,
) -> Result<(), SyncError> {
    disconnect_account_with_password(conn, keys, group_key_path, None, now_utc)
}

pub fn disconnect_account_with_password(
    conn: &Connection,
    keys: &DeviceKeys,
    group_key_path: &Path,
    guardian_password: Option<&str>,
    now_utc: i64,
) -> Result<(), SyncError> {
    check_disconnect_allowed_with_auth(conn, guardian_password, now_utc)?;
    if requires_privileged_cloud_storage(conn, now_utc) {
        guard_ipc::default_guard_client()
            .disconnect(guardian_password, false)
            .map_err(SyncError::from)?;
    } else if !cfg!(target_os = "android") {
        let _ = guard_ipc::default_guard_client().disconnect(None, false);
    }
    let has_peers = list_paired_devices(conn)?.iter().any(|p| !p.revoked);
    if has_peers {
        let local_id = local_device_id_from_conn(conn);
        let detail = "Conta de nuvem desconectada neste aparelho.";
        let _ = append_local_entry(
            conn,
            keys,
            &local_id,
            now_utc,
            false,
            JournalPayload::TamperEvent {
                at_utc: now_utc,
                tamper_kind: TAMPER_DISCONNECTED.to_string(),
                detail: detail.to_string(),
            },
        );
        record_tamper_kind(conn, None, now_utc, TAMPER_DISCONNECTED, detail);
    }
    account::clear_account(&account_path(group_key_path))?;
    clear_state(conn);
    Ok(())
}
