//! Transporte TCP local com Noise (`Noise_XX_25519_ChaChaPoly_BLAKE2s`) e descoberta mDNS.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use ed25519_dalek::{Signature, VerifyingKey};
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::auth::{
    derive_pairing_auth_key, parse_pairing_uri, store_guardian_password_hash,
};
use super::journal::decode_hex_vec;
use super::keys::{DeviceKeys, GroupKeyState};
use super::merge::{
    apply_remote_batch, capture_local_outbox, clear_left_parental_peer_hash, export_local_batch,
    find_paired_device_by_x25519, get_paired_device, is_left_parental_peer_hash,
    list_paired_devices, local_app_mode, local_device_id_from_conn, local_device_role,
    mark_peer_left_parental, prepare_parental_rules_resend, register_paired_device_full,
    remote_journal_head, unpair_device_and_rotate, update_paired_device_addr,
    update_paired_device_sync_status, ApplyReport,
};
use super::packet::{open_batch, seal_batch};
use super::pairing::{
    build_pair_init_request, local_display_name,
    verify_pair_accepted_response, PairInitRequest, PairResponse,
};
use super::SyncError;

pub const NOISE_PATTERN: &str = "Noise_XX_25519_ChaChaPoly_BLAKE2s";
pub const MDNS_SERVICE_TYPE: &str = "_chronos._tcp.local.";
const MAX_NOISE_CHUNK_PLAIN: usize = 48 * 1024;
const MAX_FRAME_LEN: usize = 65535;
const MAX_LOGICAL_MSG_LEN: usize = 8 * 1024 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub enum SyncDb {
    Global,
    Isolated(Arc<Mutex<rusqlite::Connection>>),
}

impl SyncDb {
    pub fn with_conn<F, R>(&self, f: F) -> Result<R, SyncError>
    where
        F: FnOnce(&rusqlite::Connection) -> Result<R, SyncError>,
    {
        match self {
            SyncDb::Global => {
                let mutex = crate::db::try_get_conn()
                    .ok_or_else(|| SyncError::Db("banco de dados não inicializado".into()))?;
                let guard = mutex.lock();
                f(&guard)
            }
            SyncDb::Isolated(mutex) => {
                let guard = mutex.lock();
                f(&guard)
            }
        }
    }

    /// Caminho do arquivo do banco no disco (`None` para bancos em memória ou ainda não abertos).
    pub fn db_path(&self) -> Option<PathBuf> {
        match self {
            SyncDb::Global => crate::db::db_file_path().or_else(|| {
                let mutex = crate::db::try_get_conn()?;
                let guard = mutex.lock();
                guard
                    .path()
                    .map(PathBuf::from)
                    .filter(|p| !p.as_os_str().is_empty())
            }),
            SyncDb::Isolated(mutex) => {
                let guard = mutex.lock();
                guard
                    .path()
                    .map(PathBuf::from)
                    .filter(|p| !p.as_os_str().is_empty())
            }
        }
    }
}

#[derive(Clone)]
pub struct SyncContext {
    pub db: SyncDb,
    pub keys: DeviceKeys,
    pub live_keys: Option<Arc<parking_lot::RwLock<DeviceKeys>>>,
    pub group_key_path: PathBuf,
    pub listen_port: u16,
    pub on_remote_change: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl SyncContext {
    pub fn device_keys(&self) -> DeviceKeys {
        match &self.live_keys {
            Some(lk) => lk.read().clone(),
            None => self.keys.clone(),
        }
    }

    pub(crate) fn notify_remote_applied(&self) {
        if let Some(cb) = &self.on_remote_change {
            cb();
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WireMessage {
    PairInit(PairInitRequest),
    PairResponse(PairResponse),
    SyncHello {
        sender_device_id: String,
        sender_role: String,
        sender_display_name: String,
        sender_platform: String,
        listen_port: u16,
        key_epoch: u64,
        my_local_head_seq: u64,
        your_remote_head_seq: u64,
        sig_hex: String,
    },
    SyncHelloAck {
        sender_device_id: String,
        sender_role: String,
        sender_display_name: String,
        sender_platform: String,
        listen_port: u16,
        key_epoch: u64,
        my_local_head_seq: u64,
        your_remote_head_seq: u64,
        sig_hex: String,
    },
    SyncPacket {
        sealed_packet: Vec<u8>,
    },
    SyncDone,
    SyncAck {
        applied_head_seq: u64,
    },
    UnpairRequest {
        sender_device_id: String,
        at_utc: i64,
        sig_hex: String,
        #[serde(default)]
        reason: Option<String>,
        /// PB-5: responsável saindo; o filho guarda a prova para o Guard aceitar o Anti-Burla desligado.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        release: Option<crate::guardian_release::ReleaseProof>,
    },
    UnpairAck,
    PeerLeftParental,
    Error {
        message: String,
    },
}

fn slice_to_32(bytes: &[u8]) -> Result<[u8; 32], SyncError> {
    if bytes.len() != 32 {
        return Err(SyncError::Crypto(format!(
            "chave de tamanho inesperado: {}",
            bytes.len()
        )));
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(bytes);
    Ok(out)
}

fn hello_signing_bytes(
    handshake_hash: &[u8],
    device_id: &str,
    key_epoch: u64,
    my_local_head_seq: u64,
    your_remote_head_seq: u64,
) -> Vec<u8> {
    let mut msg = Vec::with_capacity(64 + device_id.len());
    msg.extend_from_slice(b"chronos-sync-hello-v1\0");
    msg.extend_from_slice(handshake_hash);
    msg.extend_from_slice(device_id.as_bytes());
    msg.extend_from_slice(&key_epoch.to_be_bytes());
    msg.extend_from_slice(&my_local_head_seq.to_be_bytes());
    msg.extend_from_slice(&your_remote_head_seq.to_be_bytes());
    msg
}

fn unpair_signing_bytes(handshake_hash: &[u8], device_id: &str, at_utc: i64) -> Vec<u8> {
    let mut msg = Vec::with_capacity(48 + device_id.len());
    msg.extend_from_slice(b"chronos-sync-unpair-v1\0");
    msg.extend_from_slice(handshake_hash);
    msg.extend_from_slice(device_id.as_bytes());
    msg.extend_from_slice(&at_utc.to_be_bytes());
    msg
}

async fn write_frame(stream: &mut TcpStream, data: &[u8]) -> Result<(), SyncError> {
    if data.len() > MAX_FRAME_LEN {
        return Err(SyncError::Network(format!(
            "quadro Noise excede limite ({})",
            data.len()
        )));
    }
    let len_bytes = (data.len() as u32).to_be_bytes();
    tokio::time::timeout(IO_TIMEOUT, stream.write_all(&len_bytes))
        .await
        .map_err(|_| SyncError::Network("timeout ao escrever tamanho do quadro".into()))?
        .map_err(|e| SyncError::Network(e.to_string()))?;
    tokio::time::timeout(IO_TIMEOUT, stream.write_all(data))
        .await
        .map_err(|_| SyncError::Network("timeout ao escrever quadro".into()))?
        .map_err(|e| SyncError::Network(e.to_string()))?;
    tokio::time::timeout(IO_TIMEOUT, stream.flush())
        .await
        .map_err(|_| SyncError::Network("timeout no flush".into()))?
        .map_err(|e| SyncError::Network(e.to_string()))?;
    Ok(())
}

async fn read_frame(stream: &mut TcpStream) -> Result<Vec<u8>, SyncError> {
    let mut len_bytes = [0u8; 4];
    tokio::time::timeout(IO_TIMEOUT, stream.read_exact(&mut len_bytes))
        .await
        .map_err(|_| SyncError::Network("timeout ao ler tamanho do quadro".into()))?
        .map_err(|e| SyncError::Network(e.to_string()))?;
    let len = u32::from_be_bytes(len_bytes) as usize;
    if len == 0 || len > MAX_FRAME_LEN {
        return Err(SyncError::Network(format!(
            "tamanho de quadro inválido: {len}"
        )));
    }
    let mut buf = vec![0u8; len];
    tokio::time::timeout(IO_TIMEOUT, stream.read_exact(&mut buf))
        .await
        .map_err(|_| SyncError::Network("timeout ao ler corpo do quadro".into()))?
        .map_err(|e| SyncError::Network(e.to_string()))?;
    Ok(buf)
}

async fn noise_send_message(
    stream: &mut TcpStream,
    transport: &mut snow::TransportState,
    msg: &WireMessage,
) -> Result<(), SyncError> {
    let payload = serde_json::to_vec(msg).map_err(|e| SyncError::Serialization(e.to_string()))?;
    if payload.len() > MAX_LOGICAL_MSG_LEN {
        return Err(SyncError::Network("mensagem excede limite máximo".into()));
    }
    let mut out_buf = vec![0u8; MAX_FRAME_LEN];
    let chunks: Vec<&[u8]> = if payload.is_empty() {
        vec![&[]]
    } else {
        payload.chunks(MAX_NOISE_CHUNK_PLAIN).collect()
    };
    let last_idx = chunks.len() - 1;
    for (idx, chunk) in chunks.into_iter().enumerate() {
        let mut plain = Vec::with_capacity(1 + chunk.len());
        plain.push(if idx == last_idx { 0x01 } else { 0x00 });
        plain.extend_from_slice(chunk);
        let written = transport
            .write_message(&plain, &mut out_buf)
            .map_err(|e| SyncError::Crypto(format!("erro ao cifrar Noise: {e}")))?;
        write_frame(stream, &out_buf[..written]).await?;
    }
    Ok(())
}

async fn noise_recv_message(
    stream: &mut TcpStream,
    transport: &mut snow::TransportState,
) -> Result<WireMessage, SyncError> {
    let mut assembled = Vec::new();
    let mut plain_buf = vec![0u8; MAX_FRAME_LEN];
    loop {
        let frame = read_frame(stream).await?;
        let read_len = transport
            .read_message(&frame, &mut plain_buf)
            .map_err(|e| SyncError::Crypto(format!("erro ao decifrar Noise: {e}")))?;
        if read_len == 0 {
            return Err(SyncError::InvalidPacket("quadro Noise vazio".into()));
        }
        let flag = plain_buf[0];
        let part = &plain_buf[1..read_len];
        if assembled.len().saturating_add(part.len()) > MAX_LOGICAL_MSG_LEN {
            return Err(SyncError::Network("mensagem remota excedeu limite".into()));
        }
        assembled.extend_from_slice(part);
        if flag == 0x01 {
            break;
        }
    }
    serde_json::from_slice(&assembled).map_err(|e| SyncError::Serialization(e.to_string()))
}

fn x25519_secret_bytes(keys: &DeviceKeys) -> [u8; 32] {
    // Re-export via DeviceKeys's diffie_hellman? No: snow needs the raw static private key bytes.
    // Wait: DeviceKeys keeps x25519_secret private — let's expose `pub(crate) fn x25519_secret_bytes(&self)` in keys.rs!
    keys.x25519_secret_bytes()
}

async fn noise_handshake_initiator(
    stream: &mut TcpStream,
    keys: &DeviceKeys,
) -> Result<(snow::TransportState, Vec<u8>, [u8; 32]), SyncError> {
    let params: snow::params::NoiseParams = NOISE_PATTERN
        .parse()
        .map_err(|e| SyncError::Crypto(format!("parâmetros Noise inválidos: {e}")))?;
    let priv_bytes = x25519_secret_bytes(keys);
    let mut hs = snow::Builder::new(params)
        .local_private_key(&priv_bytes)
        .map_err(|e| SyncError::Crypto(format!("chave local Noise inválida: {e}")))?
        .build_initiator()
        .map_err(|e| SyncError::Crypto(format!("falha ao iniciar Noise: {e}")))?;

    let mut buf = vec![0u8; MAX_FRAME_LEN];
    // -> e
    let len = hs
        .write_message(&[], &mut buf)
        .map_err(|e| SyncError::Crypto(e.to_string()))?;
    write_frame(stream, &buf[..len]).await?;

    // <- e, ee, s, es
    let msg2 = read_frame(stream).await?;
    hs.read_message(&msg2, &mut buf)
        .map_err(|e| SyncError::Crypto(format!("falha Noise msg2: {e}")))?;

    // -> s, se
    let len = hs
        .write_message(&[], &mut buf)
        .map_err(|e| SyncError::Crypto(e.to_string()))?;
    write_frame(stream, &buf[..len]).await?;

    let hh = hs.get_handshake_hash().to_vec();
    let remote_static = slice_to_32(
        hs.get_remote_static()
            .ok_or_else(|| SyncError::Crypto("chave estática remota ausente no Noise".into()))?,
    )?;
    let transport = hs
        .into_transport_mode()
        .map_err(|e| SyncError::Crypto(e.to_string()))?;
    Ok((transport, hh, remote_static))
}

async fn noise_handshake_responder(
    stream: &mut TcpStream,
    keys: &DeviceKeys,
) -> Result<(snow::TransportState, Vec<u8>, [u8; 32]), SyncError> {
    let params: snow::params::NoiseParams = NOISE_PATTERN
        .parse()
        .map_err(|e| SyncError::Crypto(format!("parâmetros Noise inválidos: {e}")))?;
    let priv_bytes = x25519_secret_bytes(keys);
    let mut hs = snow::Builder::new(params)
        .local_private_key(&priv_bytes)
        .map_err(|e| SyncError::Crypto(format!("chave local Noise inválida: {e}")))?
        .build_responder()
        .map_err(|e| SyncError::Crypto(format!("falha ao responder Noise: {e}")))?;

    let mut buf = vec![0u8; MAX_FRAME_LEN];
    // <- e
    let msg1 = read_frame(stream).await?;
    hs.read_message(&msg1, &mut buf)
        .map_err(|e| SyncError::Crypto(format!("falha Noise msg1: {e}")))?;

    // -> e, ee, s, es
    let len = hs
        .write_message(&[], &mut buf)
        .map_err(|e| SyncError::Crypto(e.to_string()))?;
    write_frame(stream, &buf[..len]).await?;

    // <- s, se
    let msg3 = read_frame(stream).await?;
    hs.read_message(&msg3, &mut buf)
        .map_err(|e| SyncError::Crypto(format!("falha Noise msg3: {e}")))?;

    let hh = hs.get_handshake_hash().to_vec();
    let remote_static = slice_to_32(
        hs.get_remote_static()
            .ok_or_else(|| SyncError::Crypto("chave estática remota ausente no Noise".into()))?,
    )?;
    let transport = hs
        .into_transport_mode()
        .map_err(|e| SyncError::Crypto(e.to_string()))?;
    Ok((transport, hh, remote_static))
}

fn sign_hello(
    keys: &DeviceKeys,
    handshake_hash: &[u8],
    device_id: &str,
    key_epoch: u64,
    my_local_head_seq: u64,
    your_remote_head_seq: u64,
) -> String {
    let msg = hello_signing_bytes(
        handshake_hash,
        device_id,
        key_epoch,
        my_local_head_seq,
        your_remote_head_seq,
    );
    super::journal::encode_hex(&keys.sign(&msg))
}

fn verify_hello_sig(
    peer_ed25519: &[u8; 32],
    handshake_hash: &[u8],
    device_id: &str,
    key_epoch: u64,
    my_local_head_seq: u64,
    your_remote_head_seq: u64,
    sig_hex: &str,
) -> Result<(), SyncError> {
    let vk = VerifyingKey::from_bytes(peer_ed25519)
        .map_err(|e| SyncError::Crypto(format!("chave Ed25519 inválida: {e}")))?;
    let sig_vec = decode_hex_vec(sig_hex).map_err(SyncError::Serialization)?;
    if sig_vec.len() != 64 {
        return Err(SyncError::Crypto("tamanho de assinatura inválido".into()));
    }
    let mut sig_arr = [0u8; 64];
    sig_arr.copy_from_slice(&sig_vec);
    let msg = hello_signing_bytes(
        handshake_hash,
        device_id,
        key_epoch,
        my_local_head_seq,
        your_remote_head_seq,
    );
    vk.verify_strict(&msg, &Signature::from_bytes(&sig_arr))
        .map_err(|_| SyncError::Unauthorized("assinatura de sessão inválida".into()))
}

fn verify_unpair_sig(
    peer_ed25519: &[u8; 32],
    handshake_hash: &[u8],
    device_id: &str,
    at_utc: i64,
    sig_hex: &str,
) -> Result<(), SyncError> {
    let vk = VerifyingKey::from_bytes(peer_ed25519)
        .map_err(|e| SyncError::Crypto(format!("chave Ed25519 inválida: {e}")))?;
    let sig_vec = decode_hex_vec(sig_hex).map_err(SyncError::Serialization)?;
    if sig_vec.len() != 64 {
        return Err(SyncError::Crypto("tamanho de assinatura inválido".into()));
    }
    let mut sig_arr = [0u8; 64];
    sig_arr.copy_from_slice(&sig_vec);
    let msg = unpair_signing_bytes(handshake_hash, device_id, at_utc);
    vk.verify_strict(&msg, &Signature::from_bytes(&sig_arr))
        .map_err(|_| SyncError::Unauthorized("assinatura de despareamento inválida".into()))
}

/// Servidor TCP: aceita conexões Noise XX para pareamento, sincronização bidirecional ou despareamento.
pub async fn handle_incoming_connection(
    mut stream: TcpStream,
    remote_addr: SocketAddr,
    ctx: Arc<SyncContext>,
) {
    let local_keys = ctx.device_keys();
    let Ok((mut transport, hh, remote_x25519)) =
        noise_handshake_responder(&mut stream, &local_keys).await
    else {
        return;
    };
    let Ok(first_msg) = noise_recv_message(&mut stream, &mut transport).await else {
        return;
    };
    let now_utc = crate::trusted_time::now_secs();
    let remote_ip = remote_addr.ip().to_string();

    match first_msg {
        WireMessage::PairInit(req) => {
            // PARENTAL-GROUP-JOIN: grupo e nuvem ANTIGOS, para deixar o convite dos irmãos antes de trocar para os do pai.
            let old_group = GroupKeyState::load_at(&ctx.group_key_path).ok().flatten();
            let old_backend = super::cloud::resolve_cloud_backend(&ctx.db, &ctx.group_key_path, now_utc)
                .ok()
                .flatten();
            let resp = ctx.db.with_conn(|conn| {
                super::pairing::handle_pair_init_request_ex(
                    conn,
                    &local_keys,
                    &hh,
                    Some(remote_x25519),
                    Some(&remote_ip),
                    &req,
                    &ctx.group_key_path,
                    now_utc,
                    true,
                )
            });
            match resp {
                Ok(r) => {
                    let siblings = match &r {
                        PairResponse::Accepted { group_siblings, .. } => Some(group_siblings.clone()),
                        _ => None,
                    };
                    let _ = noise_send_message(&mut stream, &mut transport, &WireMessage::PairResponse(r)).await;
                    if let Some(siblings) = siblings {
                        if !siblings.is_empty() {
                            if let (Some(g), Some(b)) = (old_group.as_ref(), old_backend.as_ref()) {
                                publish_parental_invite(&ctx, b, g, &local_keys, &req, now_utc).await;
                            }
                        }
                        if let Some(ref account) = req.cloud_account {
                            let _ = super::cloud::save_cloud_account(&ctx.db, &ctx.group_key_path, account, now_utc);
                        }
                        ctx.notify_remote_applied();
                    }
                }
                Err(e) => {
                    let _ = noise_send_message(
                        &mut stream,
                        &mut transport,
                        &WireMessage::Error {
                            message: e.to_string(),
                        },
                    )
                    .await;
                }
            }
        }
        WireMessage::SyncHello {
            sender_device_id,
            sender_role: _,
            sender_display_name: _,
            sender_platform: _,
            listen_port,
            key_epoch: peer_epoch,
            my_local_head_seq: peer_local_head,
            your_remote_head_seq: peer_remote_head_for_me,
            sig_hex,
        } => {
            let prep = ctx.db.with_conn(|conn| {
                let Some(peer) = find_paired_device_by_x25519(conn, &remote_x25519)? else {
                    if is_left_parental_peer_hash(conn, &remote_x25519) {
                        return Ok(Err(true));
                    }
                    return Err(SyncError::UnknownDevice(sender_device_id.clone()));
                };
                if peer.device_id != sender_device_id {
                    return Err(SyncError::DeviceIdMismatch {
                        expected: peer.device_id,
                        got: sender_device_id.clone(),
                    });
                }
                if peer.revoked {
                    return Err(SyncError::RevokedDevice(peer.device_id));
                }
                verify_hello_sig(
                    &peer.ed25519_public,
                    &hh,
                    &sender_device_id,
                    peer_epoch,
                    peer_local_head,
                    peer_remote_head_for_me,
                    &sig_hex,
                )?;
                if peer.peer_addr.is_none() && listen_port > 0 {
                    let _ = update_paired_device_addr(
                        conn,
                        &peer.device_id,
                        &format!("{remote_ip}:{listen_port}"),
                    );
                }
                let _ = super::merge::ensure_local_identity_if_keys_persisted(conn, &local_keys, now_utc, super::service::sync_keys_persisted());
                let local_id = local_device_id_from_conn(conn);
                let _ = capture_local_outbox(conn, &local_keys, &local_id, now_utc);
                let (my_local_head, _) = super::merge::local_journal_head(conn)?;
                let (my_remote_head_for_peer, _) = remote_journal_head(conn, &peer.device_id)?;
                let group_state = GroupKeyState::load_at(&ctx.group_key_path)?
                    .ok_or_else(|| SyncError::Crypto("GroupKey ausente".into()))?;
                if peer_epoch < group_state.key_epoch {
                    return Err(SyncError::StaleKeyEpoch {
                        expected_min: group_state.key_epoch,
                        got: peer_epoch,
                    });
                }
                let batch_opt = export_local_batch(
                    conn,
                    &local_id,
                    peer_remote_head_for_me.saturating_add(1),
                    group_state.key_epoch,
                )?;
                let sealed_opt = batch_opt
                    .as_ref()
                    .map(|b| seal_batch(&group_state.group_key, b))
                    .transpose()?;
                let local_role = local_device_role(conn);
                let ack_sig = sign_hello(
                    &local_keys,
                    &hh,
                    &local_id,
                    group_state.key_epoch,
                    my_local_head,
                    my_remote_head_for_peer,
                );
                Ok(Ok((
                    peer,
                    group_state,
                    local_id,
                    local_role,
                    my_local_head,
                    my_remote_head_for_peer,
                    ack_sig,
                    sealed_opt,
                )))
            });

            let (
                peer,
                group_state,
                local_id,
                local_role,
                my_local_head,
                my_remote_head_for_peer,
                ack_sig,
                sealed_opt,
            ) = match prep {
                Ok(Ok(v)) => v,
                Ok(Err(_left_parental)) => {
                    let _ = noise_send_message(
                        &mut stream,
                        &mut transport,
                        &WireMessage::PeerLeftParental,
                    )
                    .await;
                    return;
                }
                Err(e) => {
                    let _ = noise_send_message(
                        &mut stream,
                        &mut transport,
                        &WireMessage::Error {
                            message: e.to_string(),
                        },
                    )
                    .await;
                    return;
                }
            };

            let ack_msg = WireMessage::SyncHelloAck {
                sender_device_id: local_id,
                sender_role: local_role,
                sender_display_name: local_display_name(),
                sender_platform: std::env::consts::OS.to_string(),
                listen_port: ctx.listen_port,
                key_epoch: group_state.key_epoch,
                my_local_head_seq: my_local_head,
                your_remote_head_seq: my_remote_head_for_peer,
                sig_hex: ack_sig,
            };
            if noise_send_message(&mut stream, &mut transport, &ack_msg)
                .await
                .is_err()
            {
                return;
            }

            // 1. Recebe pacote do iniciador (ou SyncDone)
            let mut applied_anything = false;
            if let Ok(incoming) = noise_recv_message(&mut stream, &mut transport).await {
                match incoming {
                    WireMessage::SyncPacket { sealed_packet } => {
                        let apply_res = ctx.db.with_conn(|conn| {
                            let batch = open_batch(
                                &group_state.group_key,
                                Some(group_state.key_epoch),
                                &sealed_packet,
                            )?;
                            if batch.sender_device_id != peer.device_id {
                                return Err(SyncError::DeviceIdMismatch {
                                    expected: peer.device_id.clone(),
                                    got: batch.sender_device_id,
                                });
                            }
                            let rep = apply_remote_batch(conn, &batch, now_utc)?;
                            let _ = update_paired_device_sync_status(
                                conn,
                                &peer.device_id,
                                "ok",
                                None,
                                Some(now_utc),
                            );
                            let (head_after, _) = remote_journal_head(conn, &peer.device_id)?;
                            Ok((rep, head_after))
                        });
                        match apply_res {
                            Ok((rep, head_after)) => {
                                if rep.applied_entries > 0 {
                                    applied_anything = true;
                                }
                                let _ = noise_send_message(
                                    &mut stream,
                                    &mut transport,
                                    &WireMessage::SyncAck {
                                        applied_head_seq: head_after,
                                    },
                                )
                                .await;
                            }
                            Err(e) => {
                                let _ = ctx.db.with_conn(|conn| {
                                    update_paired_device_sync_status(
                                        conn,
                                        &peer.device_id,
                                        "error",
                                        Some(&e.to_string()),
                                        None,
                                    )
                                });
                                let _ = noise_send_message(
                                    &mut stream,
                                    &mut transport,
                                    &WireMessage::Error {
                                        message: e.to_string(),
                                    },
                                )
                                .await;
                                return;
                            }
                        }
                    }
                    WireMessage::SyncDone => {
                        let _ = ctx.db.with_conn(|conn| {
                            update_paired_device_sync_status(
                                conn,
                                &peer.device_id,
                                "ok",
                                None,
                                Some(now_utc),
                            )
                        });
                    }
                    _ => return,
                }
            }

            // 2. Envia pacote local pendente ao iniciador
            if let Some(sealed_packet) = sealed_opt {
                if noise_send_message(
                    &mut stream,
                    &mut transport,
                    &WireMessage::SyncPacket { sealed_packet },
                )
                .await
                .is_ok()
                {
                    let _ = noise_recv_message(&mut stream, &mut transport).await;
                }
            } else {
                let _ = noise_send_message(&mut stream, &mut transport, &WireMessage::SyncDone).await;
            }

            if applied_anything {
                // S3-1: conta de nuvem nova do responsável entregue nesta sessão.
                let _ = super::cloud::apply_guardian_account(&ctx.db, &ctx.group_key_path, now_utc);
                ctx.notify_remote_applied();
            }
        }
        WireMessage::UnpairRequest {
            sender_device_id,
            at_utc,
            sig_hex,
            reason,
            release,
        } => {
            let res = ctx.db.with_conn(|conn| {
                let Some(peer) = find_paired_device_by_x25519(conn, &remote_x25519)? else {
                    return Err(SyncError::UnknownDevice(sender_device_id.clone()));
                };
                if peer.device_id != sender_device_id {
                    return Err(SyncError::DeviceIdMismatch {
                        expected: peer.device_id,
                        got: sender_device_id.clone(),
                    });
                }
                verify_unpair_sig(&peer.ed25519_public, &hh, &sender_device_id, at_utc, &sig_hex)?;
                if reason.as_deref() == Some("child_left_parental") {
                    let _ = mark_peer_left_parental(conn, &peer.device_id, &ctx.group_key_path)?;
                } else if peer.role.eq_ignore_ascii_case("PARENT") {
                    let now = crate::trusted_time::now_secs();
                    return crate::guardian_release::guardian_left(conn, &peer, &ctx.group_key_path, release.as_ref(), now);
                } else {
                    let _ = unpair_device_and_rotate(conn, &peer.device_id, &ctx.group_key_path)?;
                }
                Ok(false)
            });
            match res {
                Ok(released) => {
                    let _ =
                        noise_send_message(&mut stream, &mut transport, &WireMessage::UnpairAck)
                            .await;
                    if released {
                        crate::guardian_release::finish_release(&ctx, crate::trusted_time::now_secs());
                    }
                    ctx.notify_remote_applied();
                }
                Err(e) => {
                    let _ = noise_send_message(
                        &mut stream,
                        &mut transport,
                        &WireMessage::Error {
                            message: e.to_string(),
                        },
                    )
                    .await;
                }
            }
        }
        _ => {
            let _ = noise_send_message(
                &mut stream,
                &mut transport,
                &WireMessage::Error {
                    message: "mensagem inicial inesperada".into(),
                },
            )
            .await;
        }
    }
}

/// PARENTAL-GROUP-JOIN: convite assinado, cifrado com a chave do grupo antigo, na nuvem antiga (até 20 s; falha só
/// deixa os irmãos pendentes na tela do pai).
async fn publish_parental_invite(
    ctx: &SyncContext,
    old_backend: &super::cloud::backend::CloudBackend,
    old_group: &GroupKeyState,
    local_keys: &DeviceKeys,
    req: &PairInitRequest,
    now_utc: i64,
) {
    let local_id = ctx.db.with_conn(|conn| Ok(local_device_id_from_conn(conn))).unwrap_or_default();
    let invite = super::pgj::ParentalInvite {
        inviter_device_id: local_id.clone(),
        parent_device_id: req.parent_device_id.clone(),
        parent_display_name: req.parent_display_name.clone(),
        parent_platform: req.parent_platform.clone(),
        parent_ed25519_public_hex: super::journal::encode_hex(&req.parent_ed25519_public),
        parent_x25519_public_hex: super::journal::encode_hex(&req.parent_x25519_public),
        group_key_hex: super::journal::encode_hex(&req.group_key_bytes),
        key_epoch: req.key_epoch,
        guardian_password_hash: req.guardian_password_hash.clone(),
        cloud_account: req.cloud_account.clone(),
        created_at_utc: now_utc,
        parent_now_utc: req.parent_now_utc,
    };
    let Ok(blob) = super::pgj::seal_invite(old_group, local_keys, &invite) else { return };
    let file = super::pgj::invite_file(&local_id);
    let put = old_backend.put(super::registry::GROUP_FOLDER, &file, blob);
    let _ = tokio::time::timeout(std::time::Duration::from_secs(20), put).await;
}

pub async fn run_sync_server(
    listener: TcpListener,
    ctx: Arc<SyncContext>,
    shutdown: Arc<AtomicBool>,
) {
    loop {
        if shutdown.load(Ordering::SeqCst) {
            break;
        }
        match tokio::time::timeout(Duration::from_millis(250), listener.accept()).await {
            Ok(Ok((stream, addr))) => {
                let ctx_c = Arc::clone(&ctx);
                tokio::spawn(async move {
                    handle_incoming_connection(stream, addr, ctx_c).await;
                });
            }
            Ok(Err(_)) => {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            Err(_) => continue,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PairClientOutcome {
    pub child_device_id: String,
    pub child_display_name: String,
    pub child_platform: String,
    pub peer_addr: String,
}

/// Executa o pareamento completo do lado do PAI conectando ao FILHO via TCP + Noise XX.
pub async fn pair_with_child_over_tcp(
    ctx: &SyncContext,
    qr_or_code: &str,
    manual_addr: Option<&str>,
    guardian_password: &str,
    now_utc: i64,
) -> Result<PairClientOutcome, SyncError> {
    let trimmed_input = qr_or_code.trim();
    let parsed_uri = if trimmed_input.starts_with("chronos://pair?") {
        Some(parse_pairing_uri(trimmed_input)?)
    } else {
        None
    };

    if let Some(ref uri) = parsed_uri {
        if now_utc > uri.expires_at_utc {
            return Err(SyncError::PairingExpired(
                "QR Code de pareamento expirado (validade de 10 minutos).".into(),
            ));
        }
    }

    let pairing_code = parsed_uri
        .as_ref()
        .map(|u| u.code.as_str())
        .unwrap_or(trimmed_input);

    let mut candidate_addrs: Vec<String> = Vec::new();
    if let Some(m) = manual_addr.map(str::trim).filter(|s| !s.is_empty()) {
        candidate_addrs.push(normalize_host_port(m, ctx.listen_port));
    }
    if let Some(ref uri) = parsed_uri {
        for a in &uri.addresses {
            let norm = normalize_host_port(a, ctx.listen_port);
            if !candidate_addrs.contains(&norm) {
                candidate_addrs.push(norm);
            }
        }
    }
    if candidate_addrs.is_empty() {
        return Err(SyncError::Network(
            "Informe o endereço IP:porta do dispositivo filho ou use o QR Code.".into(),
        ));
    }

    // Garante hash da senha do responsável + GroupKeyState no Pai
    let guardian_hash = ctx.db.with_conn(|conn| {
        if !guardian_password.trim().is_empty() {
            let h = super::auth::hash_guardian_password(guardian_password)?;
            store_guardian_password_hash(conn, &h, now_utc)?;
            Ok(h)
        } else {
            super::auth::load_guardian_password_hash(conn).ok_or_else(|| {
                SyncError::Unauthorized("Defina a senha do responsável antes de parear.".into())
            })
        }
    })?;

    let group_state = match GroupKeyState::load_in_vault_or_at(&ctx.group_key_path)? {
        Some(gs) => gs,
        None => {
            let gs = GroupKeyState::generate_initial()?;
            gs.save_at(&ctx.group_key_path)?;
            gs
        }
    };

    let parent_device_id = ctx.db.with_conn(|conn| Ok(local_device_id_from_conn(conn)))?;
    let parent_display_name = local_display_name();

    let mut conn_errors: Vec<String> = Vec::new();
    for addr_str in &candidate_addrs {
        let Ok(sock_addr) = resolve_socket_addr(addr_str).await else {
            conn_errors.push(format!("Endereço inválido ou não resolvido: {addr_str}"));
            continue;
        };
        let stream = match tokio::time::timeout(Duration::from_secs(4), TcpStream::connect(sock_addr)).await {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => {
                conn_errors.push(format!("Falha ao conectar em {addr_str}: {e}"));
                continue;
            }
            Err(_) => {
                conn_errors.push(format!("Tempo esgotado conectando em {addr_str}"));
                continue;
            }
        };
        let mut stream = stream;
        let local_keys = ctx.device_keys();
        let (mut transport, hh, remote_x25519) =
            noise_handshake_initiator(&mut stream, &local_keys).await?;

        if let Some(ref uri) = parsed_uri {
            if uri.public_keys.x25519_public != remote_x25519 {
                return Err(SyncError::Crypto(
                    "Chave pública do dispositivo não corresponde ao QR Code.".into(),
                ));
            }
        }

        let mut req = build_pair_init_request(
            &local_keys,
            &parent_device_id,
            &parent_display_name,
            ctx.listen_port,
            &hh,
            pairing_code,
            &group_state,
            &guardian_hash,
        )?;
        req.cloud_account = super::cloud::account::load_account(
            &super::cloud::account::account_path(&ctx.group_key_path),
        )
        .ok()
        .flatten();
        req.parent_now_utc = Some(now_utc);
        let client_nonce = req.client_nonce;

        noise_send_message(&mut stream, &mut transport, &WireMessage::PairInit(req)).await?;
        let reply = noise_recv_message(&mut stream, &mut transport).await?;
        let pair_resp = match reply {
            WireMessage::PairResponse(r) => r,
            WireMessage::Error { message } => return Err(SyncError::Network(message)),
            _ => {
                return Err(SyncError::InvalidPacket(
                    "resposta inesperada durante pareamento".into(),
                ))
            }
        };

        let (child_id, child_name, child_plat, child_keys) = verify_pair_accepted_response(
            &hh,
            Some(remote_x25519),
            parsed_uri.as_ref().map(|u| u.device_id.as_str()),
            parsed_uri.as_ref().map(|u| &u.public_keys),
            pairing_code,
            &client_nonce,
            &pair_resp,
        )?;

        ctx.db.with_conn(|conn| {
            register_paired_device_full(
                conn,
                &child_id,
                &child_name,
                "CHILD",
                &child_plat,
                Some(addr_str),
                &child_keys,
                now_utc,
            )?;
            let _ = clear_left_parental_peer_hash(conn, &child_keys.x25519_public);
            // M3-5a: avisa os corresponsáveis (só emite se este aparelho já é responsável).
            let _ = super::family_sync::emit_member_joined(conn, &ctx.device_keys(), &child_id, now_utc);
            // PARENTAL-GROUP-JOIN: os outros aparelhos do filho ficam pendentes até entrarem pela nuvem.
            if let PairResponse::Accepted { group_siblings, .. } = &pair_resp {
                let _ = super::pgj::store_pending_children(conn, &child_id, group_siblings, now_utc);
            }
            prepare_parental_rules_resend(conn, now_utc)?;
            conn.execute(
                "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('is_paired', 'true', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = 'true', updated_at_utc = excluded.updated_at_utc",
                [now_utc],
            )?;
            conn.execute(
                "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('app_mode', 'PARENTAL', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = 'PARENTAL', updated_at_utc = excluded.updated_at_utc",
                [now_utc],
            )?;
            conn.execute(
                "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('device_role', 'PARENT', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = 'PARENT', updated_at_utc = excluded.updated_at_utc",
                [now_utc],
            )?;
            Ok(())
        })?;

        // Troca inicial de lotes imediatamente após parear
        let _ = sync_with_peer_over_tcp(ctx, &child_id, addr_str, now_utc).await;
        return Ok(PairClientOutcome {
            child_device_id: child_id,
            child_display_name: child_name,
            child_platform: child_plat,
            peer_addr: addr_str.clone(),
        });
    }

    if conn_errors.is_empty() {
        Err(SyncError::Network("Não foi possível alcançar o dispositivo filho.".into()))
    } else {
        Err(SyncError::Network(conn_errors.join(" | ")))
    }
}

#[derive(Debug, Clone, Default)]
pub struct PeerSyncOutcome {
    pub sent_entries: usize,
    pub received_report: ApplyReport,
}

/// Troca lotes `SyncBatch` nos dois sentidos com um aparelho pareado via Noise XX.
pub async fn sync_with_peer_over_tcp(
    ctx: &SyncContext,
    peer_device_id: &str,
    addr_str: &str,
    now_utc: i64,
) -> Result<PeerSyncOutcome, SyncError> {
    let sock_addr = resolve_socket_addr(addr_str).await?;
    let mut stream = tokio::time::timeout(Duration::from_secs(4), TcpStream::connect(sock_addr))
        .await
        .map_err(|_| SyncError::Network(format!("timeout ao conectar em {addr_str}")))?
        .map_err(|e| SyncError::Network(format!("falha ao conectar em {addr_str}: {e}")))?;

    let local_keys = ctx.device_keys();
    let (mut transport, hh, remote_x25519) =
        noise_handshake_initiator(&mut stream, &local_keys).await?;

    let (peer, group_state, local_id, local_role, my_local_head, my_remote_head, hello_sig) =
        ctx.db.with_conn(|conn| {
            // VERSION-COMPAT: aplica o que ficou guardado de uma versão anterior do app.
            let _ = super::merge::reprocess_unknown_payloads(conn, now_utc);
            let peer = get_paired_device(conn, peer_device_id)?
                .ok_or_else(|| SyncError::UnknownDevice(peer_device_id.to_string()))?;
            if peer.revoked {
                return Err(SyncError::RevokedDevice(peer.device_id));
            }
            if peer.x25519_public != remote_x25519 {
                return Err(SyncError::Crypto(
                    "chave X25519 remota não confere com o dispositivo pareado".into(),
                ));
            }
            let _ = super::merge::ensure_local_identity_if_keys_persisted(conn, &local_keys, now_utc, super::service::sync_keys_persisted());
            let local_id = local_device_id_from_conn(conn);
            let _ = capture_local_outbox(conn, &local_keys, &local_id, now_utc);
            let (my_local_head, _) = super::merge::local_journal_head(conn)?;
            let (my_remote_head, _) = remote_journal_head(conn, &peer.device_id)?;
            let group_state = GroupKeyState::load_at(&ctx.group_key_path)?
                .ok_or_else(|| SyncError::Crypto("GroupKey ausente".into()))?;
            let local_role = local_device_role(conn);
            let sig = sign_hello(
                &local_keys,
                &hh,
                &local_id,
                group_state.key_epoch,
                my_local_head,
                my_remote_head,
            );
            Ok((
                peer,
                group_state,
                local_id,
                local_role,
                my_local_head,
                my_remote_head,
                sig,
            ))
        })?;

    let hello = WireMessage::SyncHello {
        sender_device_id: local_id.clone(),
        sender_role: local_role,
        sender_display_name: local_display_name(),
        sender_platform: std::env::consts::OS.to_string(),
        listen_port: ctx.listen_port,
        key_epoch: group_state.key_epoch,
        my_local_head_seq: my_local_head,
        your_remote_head_seq: my_remote_head,
        sig_hex: hello_sig,
    };
    noise_send_message(&mut stream, &mut transport, &hello).await?;

    let ack = noise_recv_message(&mut stream, &mut transport).await?;
    let peer_remote_head_for_me = match ack {
        WireMessage::SyncHelloAck {
            sender_device_id,
            key_epoch: ack_epoch,
            my_local_head_seq: ack_local_head,
            your_remote_head_seq: ack_remote_head,
            sig_hex,
            ..
        } => {
            if sender_device_id != peer.device_id {
                return Err(SyncError::DeviceIdMismatch {
                    expected: peer.device_id,
                    got: sender_device_id,
                });
            }
            verify_hello_sig(
                &peer.ed25519_public,
                &hh,
                &sender_device_id,
                ack_epoch,
                ack_local_head,
                ack_remote_head,
                &sig_hex,
            )?;
            ack_remote_head
        }
        WireMessage::PeerLeftParental => {
            let _ = ctx.db.with_conn(|conn| {
                mark_peer_left_parental(conn, &peer.device_id, &ctx.group_key_path)
            });
            ctx.notify_remote_applied();
            return Err(SyncError::RevokedDevice(
                "Este dispositivo saiu do modo parental.".into(),
            ));
        }
        WireMessage::Error { message } => return Err(SyncError::Network(message)),
        _ => {
            return Err(SyncError::InvalidPacket(
                "resposta inesperada ao SyncHello".into(),
            ))
        }
    };

    let mut outcome = PeerSyncOutcome::default();

    // 1. Envia lote local pendente para o par
    let sealed_opt = ctx.db.with_conn(|conn| {
        let batch_opt = export_local_batch(
            conn,
            &local_id,
            peer_remote_head_for_me.saturating_add(1),
            group_state.key_epoch,
        )?;
        match batch_opt {
            Some(batch) => {
                let count = batch.entries.len();
                let sealed = seal_batch(&group_state.group_key, &batch)?;
                Ok(Some((sealed, count)))
            }
            None => Ok(None),
        }
    })?;

    if let Some((sealed_packet, count)) = sealed_opt {
        noise_send_message(
            &mut stream,
            &mut transport,
            &WireMessage::SyncPacket { sealed_packet },
        )
        .await?;
        match noise_recv_message(&mut stream, &mut transport).await? {
            WireMessage::SyncAck { .. } => {
                outcome.sent_entries = count;
            }
            WireMessage::PeerLeftParental => {
            let _ = ctx.db.with_conn(|conn| {
                mark_peer_left_parental(conn, &peer.device_id, &ctx.group_key_path)
            });
            ctx.notify_remote_applied();
            return Err(SyncError::RevokedDevice(
                "Este dispositivo saiu do modo parental.".into(),
            ));
        }
        WireMessage::Error { message } => return Err(SyncError::Network(message)),
            _ => {}
        }
    } else {
        noise_send_message(&mut stream, &mut transport, &WireMessage::SyncDone).await?;
    }

    // 2. Recebe lote pendente do par
    match noise_recv_message(&mut stream, &mut transport).await? {
        WireMessage::SyncPacket { sealed_packet } => {
            let rep = ctx.db.with_conn(|conn| {
                let batch = open_batch(
                    &group_state.group_key,
                    Some(group_state.key_epoch),
                    &sealed_packet,
                )?;
                if batch.sender_device_id != peer.device_id {
                    return Err(SyncError::DeviceIdMismatch {
                        expected: peer.device_id.clone(),
                        got: batch.sender_device_id,
                    });
                }
                let rep = apply_remote_batch(conn, &batch, now_utc)?;
                let _ = update_paired_device_sync_status(
                    conn,
                    &peer.device_id,
                    "ok",
                    None,
                    Some(now_utc),
                );
                let (head_after, _) = remote_journal_head(conn, &peer.device_id)?;
                Ok((rep, head_after))
            })?;
            outcome.received_report = rep.0;
            let _ = noise_send_message(
                &mut stream,
                &mut transport,
                &WireMessage::SyncAck {
                    applied_head_seq: rep.1,
                },
            )
            .await;
            if outcome.received_report.applied_entries > 0 {
                ctx.notify_remote_applied();
            }
        }
        WireMessage::SyncDone => {
            let _ = ctx.db.with_conn(|conn| {
                update_paired_device_sync_status(
                    conn,
                    &peer.device_id,
                    "ok",
                    None,
                    Some(now_utc),
                )
            });
        }
        WireMessage::PeerLeftParental => {
            let _ = ctx.db.with_conn(|conn| {
                mark_peer_left_parental(conn, &peer.device_id, &ctx.group_key_path)
            });
            ctx.notify_remote_applied();
            return Err(SyncError::RevokedDevice(
                "Este dispositivo saiu do modo parental.".into(),
            ));
        }
        WireMessage::Error { message } => return Err(SyncError::Network(message)),
        _ => {}
    }

    Ok(outcome)
}

/// Despareia um aparelho: tenta notificar o par via Noise, remove localmente e rotaciona a GroupKey.
pub async fn unpair_device_over_tcp(
    ctx: &SyncContext,
    target_device_id: &str,
    guardian_password: Option<&str>,
    now_utc: i64,
) -> Result<bool, SyncError> {
    let (peer, local_id) = ctx.db.with_conn(|conn| {
        let role = local_device_role(conn);
        let app_mode = local_app_mode(conn);
        if app_mode.eq_ignore_ascii_case("PARENTAL") && !role.eq_ignore_ascii_case("PARENT") {
            let pass = guardian_password.unwrap_or_default();
            match super::auth::check_guardian_password_rate_limited(conn, pass, now_utc) {
                super::auth::GuardianPasswordCheck::Valid => {}
                super::auth::GuardianPasswordCheck::Invalid { .. } => {
                    return Err(SyncError::Unauthorized(
                        "Senha do responsável incorreta para desparear.".into(),
                    ));
                }
                super::auth::GuardianPasswordCheck::RateLimited { remaining_secs, .. } => {
                    return Err(SyncError::Unauthorized(
                        super::auth::guardian_password_rate_limit_message(remaining_secs),
                    ));
                }
            }
        }
        // M3-5a D4: responsável só sai por conta própria.
        super::family_sync::check_can_unpair(conn, target_device_id).map_err(SyncError::Unauthorized)?;
        let peer = get_paired_device(conn, target_device_id)?
            .ok_or_else(|| SyncError::UnknownDevice(target_device_id.to_string()))?;
        let local_id = local_device_id_from_conn(conn);
        Ok((peer, local_id))
    })?;

    let local_keys = ctx.device_keys();
    let release = peer
        .role
        .eq_ignore_ascii_case("CHILD")
        .then(|| crate::guardian_release::ReleaseProof::sign(&local_keys, &local_id, target_device_id, now_utc));
    let mut notified_peer = false;
    if !peer.revoked {
        if let Some(addr_str) = peer.peer_addr.as_deref() {
            if let Ok(sock_addr) = resolve_socket_addr(addr_str).await {
                if let Ok(Ok(mut stream)) =
                    tokio::time::timeout(Duration::from_secs(2), TcpStream::connect(sock_addr))
                        .await
                {
                    if let Ok((mut transport, hh, remote_x)) =
                        noise_handshake_initiator(&mut stream, &local_keys).await
                    {
                        if remote_x == peer.x25519_public {
                            let sig_msg = unpair_signing_bytes(&hh, &local_id, now_utc);
                            let sig_hex = super::journal::encode_hex(&local_keys.sign(&sig_msg));
                            if noise_send_message(
                                &mut stream,
                                &mut transport,
                                &WireMessage::UnpairRequest {
                                    sender_device_id: local_id,
                                    at_utc: now_utc,
                                    sig_hex,
                                    reason: None,
                                    release: release.clone(),
                                },
                            )
                            .await
                            .is_ok()
                            {
                                if let Ok(WireMessage::UnpairAck) =
                                    noise_recv_message(&mut stream, &mut transport).await
                                {
                                    notified_peer = true;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let mut freed = false;
    ctx.db.with_conn(|conn| {
        if peer.role.eq_ignore_ascii_case("PARENT") {
            freed = crate::guardian_release::guardian_left(conn, &peer, &ctx.group_key_path, None, now_utc)?;
        } else {
            // Outro responsável ainda na família: o filho segue com ele, então ninguém troca a chave do grupo.
            let other_guardian = local_device_role(conn).eq_ignore_ascii_case("PARENT")
                && peer.role.eq_ignore_ascii_case("CHILD")
                && list_paired_devices(conn)?.iter().any(|d| !d.revoked && d.role.eq_ignore_ascii_case("PARENT"));
            if other_guardian {
                super::merge::remove_paired_device(conn, target_device_id)?;
            } else {
                let _ = unpair_device_and_rotate(conn, target_device_id, &ctx.group_key_path)?;
            }
        }
        Ok(())
    })?;
    if let Some(proof) = release.filter(|_| !notified_peer) {
        crate::guardian_release::publish_to_cloud(ctx, &proof, now_utc).await;
    }
    if freed {
        crate::guardian_release::finish_release(ctx, now_utc);
    }
    ctx.notify_remote_applied();
    Ok(notified_peer)
}

/// Avisa os dispositivos Pai pareados que este Filho está saindo do modo parental.
pub async fn notify_child_left_parental_over_tcp(
    ctx: &SyncContext,
    discovered: &BTreeMap<String, DiscoveredPeer>,
    now_utc: i64,
) -> usize {
    let Ok((local_id, is_child, parents)) = ctx.db.with_conn(|conn| {
        let is_child = local_app_mode(conn).eq_ignore_ascii_case("PARENTAL")
            && local_device_role(conn).eq_ignore_ascii_case("CHILD");
        let local_id = local_device_id_from_conn(conn);
        let parents = list_paired_devices(conn)?
            .into_iter()
            .filter(|d| !d.revoked && d.role.eq_ignore_ascii_case("PARENT"))
            .collect::<Vec<_>>();
        Ok((local_id, is_child, parents))
    }) else {
        return 0;
    };
    if !is_child || parents.is_empty() {
        return 0;
    }

    let mut notified = 0usize;
    for parent in parents {
        let mut addrs: Vec<String> = Vec::new();
        if let Some(ref manual) = parent.peer_addr {
            if !manual.trim().is_empty() {
                addrs.push(normalize_host_port(manual, ctx.listen_port));
            }
        }
        if let Some(disc) = discovered.get(&parent.device_id) {
            for a in &disc.addresses {
                let norm = normalize_host_port(a, ctx.listen_port);
                if !addrs.contains(&norm) {
                    addrs.push(norm);
                }
            }
        }
        for addr_str in addrs {
            let Ok(sock_addr) = resolve_socket_addr(&addr_str).await else {
                continue;
            };
            let Ok(Ok(mut stream)) =
                tokio::time::timeout(Duration::from_secs(2), TcpStream::connect(sock_addr)).await
            else {
                continue;
            };
            let local_keys = ctx.device_keys();
            let Ok((mut transport, hh, remote_x)) =
                noise_handshake_initiator(&mut stream, &local_keys).await
            else {
                continue;
            };
            if remote_x != parent.x25519_public {
                continue;
            }
            let sig_msg = unpair_signing_bytes(&hh, &local_id, now_utc);
            let sig_hex = super::journal::encode_hex(&local_keys.sign(&sig_msg));
            if noise_send_message(
                &mut stream,
                &mut transport,
                &WireMessage::UnpairRequest {
                    sender_device_id: local_id.clone(),
                    at_utc: now_utc,
                    sig_hex,
                    reason: Some("child_left_parental".to_string()),
                    release: None,
                },
            )
            .await
            .is_ok()
            {
                if let Ok(WireMessage::UnpairAck) =
                    noise_recv_message(&mut stream, &mut transport).await
                {
                    notified += 1;
                    break;
                }
            }
        }
    }
    notified
}

pub fn normalize_host_port(raw: &str, default_port: u16) -> String {
    let trimmed = raw.trim();
    if trimmed.parse::<SocketAddr>().is_ok() {
        return trimmed.to_string();
    }
    if let Some(host) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        return format!("[{host}]:{default_port}");
    }
    if trimmed.contains(':') {
        trimmed.to_string()
    } else {
        format!("{trimmed}:{default_port}")
    }
}

async fn resolve_socket_addr(addr_str: &str) -> Result<SocketAddr, SyncError> {
    if let Ok(sa) = addr_str.trim().parse::<SocketAddr>() {
        return Ok(sa);
    }
    let mut resolved = tokio::net::lookup_host(addr_str.trim())
        .await
        .map_err(|e| SyncError::Network(format!("falha DNS para '{addr_str}': {e}")))?;
    resolved
        .next()
        .ok_or_else(|| SyncError::Network(format!("endereço não encontrado: {addr_str}")))
}

pub(crate) fn is_excluded_sync_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        // VPN interna de DNS do Chronos no Android (10.215.173.1 / 10.215.173.2)
        || (o[0] == 10 && o[1] == 215 && o[2] == 173)
}

pub fn local_lan_ipv4_addrs() -> Vec<String> {
    let mut addrs = Vec::new();
    if let Ok(ifaces) = if_addrs::get_if_addrs() {
        for iface in ifaces {
            if iface.is_loopback() {
                continue;
            }
            if let IpAddr::V4(ipv4) = iface.ip() {
                if !is_excluded_sync_ipv4(ipv4) {
                    let s = ipv4.to_string();
                    if !addrs.contains(&s) {
                        addrs.push(s);
                    }
                }
            }
        }
    }
    if addrs.is_empty() {
        if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0") {
            if sock.connect("1.1.1.1:80").is_ok() {
                if let Ok(SocketAddr::V4(sa)) = sock.local_addr() {
                    let ip = *sa.ip();
                    if !is_excluded_sync_ipv4(ip) {
                        addrs.push(ip.to_string());
                    }
                }
            }
        }
    }
    if addrs.is_empty() {
        addrs.push("127.0.0.1".to_string());
    }
    addrs
}

#[derive(Debug, Clone)]
pub struct DiscoveredPeer {
    pub device_id: String,
    pub display_name: String,
    pub role: String,
    pub platform: String,
    pub addresses: Vec<String>,
    pub last_seen_utc: i64,
}

pub type DiscoveredPeersMap = Arc<RwLock<BTreeMap<String, DiscoveredPeer>>>;

pub fn start_mdns_discovery(
    device_id: &str,
    display_name: &str,
    role: &str,
    port: u16,
    is_dev: bool,
    peers_out: DiscoveredPeersMap,
    shutdown: Arc<AtomicBool>,
) {
    let device_id = device_id.to_string();
    let display_name = display_name.to_string();
    let role = role.to_string();
    std::thread::spawn(move || {
        let Ok(daemon) = mdns_sd::ServiceDaemon::new() else {
            return;
        };
        let host_label = format!("{}.local.", device_id.to_lowercase().replace(' ', "-"));
        let dev_flag = if is_dev { "1" } else { "0" };
        let props = [
            ("id", device_id.as_str()),
            ("name", display_name.as_str()),
            ("role", role.as_str()),
            ("plat", std::env::consts::OS),
            ("dev", dev_flag),
        ];
        if let Ok(service_info) = mdns_sd::ServiceInfo::new(
            MDNS_SERVICE_TYPE,
            &device_id,
            &host_label,
            "",
            port,
            &props[..],
        ) {
            let service_info = service_info.enable_addr_auto();
            let _ = daemon.register(service_info);
        }

        let Ok(receiver) = daemon.browse(MDNS_SERVICE_TYPE) else {
            let _ = daemon.shutdown();
            return;
        };

        while !shutdown.load(Ordering::SeqCst) {
            match receiver.recv_timeout(Duration::from_millis(500)) {
                Ok(mdns_sd::ServiceEvent::ServiceResolved(resolved)) => {
                    let peer_id = resolved
                        .get_property_val_str("id")
                        .unwrap_or(resolved.get_fullname())
                        .to_string();
                    if peer_id == device_id || peer_id.trim().is_empty() {
                        continue;
                    }
                    let peer_name = resolved
                        .get_property_val_str("name")
                        .unwrap_or(&peer_id)
                        .to_string();
                    let peer_role = resolved
                        .get_property_val_str("role")
                        .unwrap_or("NONE")
                        .to_string();
                    let peer_plat = resolved
                        .get_property_val_str("plat")
                        .unwrap_or("")
                        .to_string();
                    let peer_port = resolved.get_port();
                    let mut addrs: Vec<String> = resolved
                        .get_addresses_v4()
                        .into_iter()
                        .filter(|ip| !is_excluded_sync_ipv4(*ip))
                        .map(|ip| format!("{ip}:{peer_port}"))
                        .collect();
                    if addrs.is_empty() {
                        addrs = resolved
                            .get_addresses()
                            .into_iter()
                            .map(|ip| match ip {
                                mdns_sd::ScopedIp::V4(v4) if !is_excluded_sync_ipv4(*v4.addr()) => {
                                    format!("{}:{peer_port}", v4.addr())
                                }
                                mdns_sd::ScopedIp::V6(v6) => format!("[{}]:{peer_port}", v6.addr()),
                                _ => String::new(),
                            })
                            .filter(|s| !s.is_empty())
                            .collect();
                    }
                    let now = crate::trusted_time::now_secs();
                    peers_out.write().insert(
                        peer_id.clone(),
                        DiscoveredPeer {
                            device_id: peer_id,
                            display_name: peer_name,
                            role: peer_role,
                            platform: peer_plat,
                            addresses: addrs,
                            last_seen_utc: now,
                        },
                    );
                }
                Ok(mdns_sd::ServiceEvent::ServiceRemoved(_, fullname)) => {
                    let prefix = fullname.split('.').next().unwrap_or("");
                    if !prefix.is_empty() {
                        peers_out.write().remove(prefix);
                    }
                }
                Ok(_) => {}
                Err(e) => {
                    if format!("{e:?}").contains("Disconnected") {
                        break;
                    }
                }
            }
        }
        let _ = daemon.shutdown();
    });
}

trait GroupKeyStateExt {
    fn load_in_vault_or_at(path: &PathBuf) -> Result<Option<GroupKeyState>, SyncError>;
}

impl GroupKeyStateExt for GroupKeyState {
    fn load_in_vault_or_at(path: &PathBuf) -> Result<Option<GroupKeyState>, SyncError> {
        GroupKeyState::load_at(path)
    }
}

#[allow(dead_code)]
fn _unused_auth_helper() {
    let _ = derive_pairing_auth_key("");
}
