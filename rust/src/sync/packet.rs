//! Pacote cifrado (AEAD XChaCha20-Poly1305) com lote de registros e serialização estável.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};

use super::journal::JournalEntry;
use super::keys::GroupKey;
use super::SyncError;

pub const PACKET_MAGIC: [u8; 4] = *b"CHRS";
pub const PACKET_VERSION_V1: u8 = 1;
pub const PACKET_VERSION: u8 = 2;
pub const BATCH_FORMAT_VERSION: u32 = 1;

const HEADER_LEN_V1: usize = 4 + 1 + 8; // magic (4) + version (1) + key_epoch (8)
const HEADER_LEN_V2: usize = 4 + 1 + 8 + 4 + 8; // + total_len (4) + header_mac (8)
const HEADER_LEN: usize = HEADER_LEN_V1;
const NONCE_LEN: usize = 24;
const TAG_LEN: usize = 16;

/// Lote em texto claro de registros contíguos de um único aparelho.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncBatch {
    pub format_version: u32,
    pub sender_device_id: String,
    pub seq_start: u64,
    pub seq_end: u64,
    pub key_epoch: u64,
    pub entries: Vec<JournalEntry>,
}

impl SyncBatch {
    pub fn new(
        sender_device_id: impl Into<String>,
        key_epoch: u64,
        entries: Vec<JournalEntry>,
    ) -> Result<Self, SyncError> {
        let sender_device_id = sender_device_id.into();
        if entries.is_empty() {
            return Err(SyncError::InvalidPacket("lote vazio".into()));
        }
        let seq_start = entries[0].seq;
        let seq_end = entries[entries.len() - 1].seq;
        let batch = Self {
            format_version: BATCH_FORMAT_VERSION,
            sender_device_id,
            seq_start,
            seq_end,
            key_epoch,
            entries,
        };
        batch.validate()?;
        Ok(batch)
    }

    pub fn validate(&self) -> Result<(), SyncError> {
        if self.format_version != BATCH_FORMAT_VERSION {
            return Err(SyncError::InvalidPacket(format!(
                "versão de lote não suportada: {}",
                self.format_version
            )));
        }
        if self.sender_device_id.trim().is_empty() {
            return Err(SyncError::InvalidPacket("sender_device_id vazio".into()));
        }
        if self.key_epoch == 0 {
            return Err(SyncError::InvalidPacket("key_epoch deve ser >= 1".into()));
        }
        if self.entries.is_empty() {
            return Err(SyncError::InvalidPacket("lote sem registros".into()));
        }
        if self.seq_start == 0 || self.seq_end < self.seq_start {
            return Err(SyncError::InvalidSequence {
                expected: 1,
                got: self.seq_start,
            });
        }
        let expected_len = (self.seq_end - self.seq_start + 1) as usize;
        if self.entries.len() != expected_len {
            return Err(SyncError::MissingSequence {
                expected: self.seq_start,
                got: self.entries[0].seq,
            });
        }
        for (idx, entry) in self.entries.iter().enumerate() {
            if entry.device_id != self.sender_device_id {
                return Err(SyncError::DeviceIdMismatch {
                    expected: self.sender_device_id.clone(),
                    got: entry.device_id.clone(),
                });
            }
            let expected_seq = self.seq_start + idx as u64;
            if entry.seq < expected_seq {
                return Err(SyncError::InvalidSequence {
                    expected: expected_seq,
                    got: entry.seq,
                });
            }
            if entry.seq > expected_seq {
                return Err(SyncError::MissingSequence {
                    expected: expected_seq,
                    got: entry.seq,
                });
            }
        }
        Ok(())
    }

    /// Serialização canônica estável do lote.
    pub fn to_canonical_bytes(&self) -> Result<Vec<u8>, SyncError> {
        self.validate()?;
        serde_json::to_vec(self).map_err(|e| SyncError::Serialization(e.to_string()))
    }

    pub fn from_canonical_bytes(bytes: &[u8]) -> Result<Self, SyncError> {
        let batch: Self =
            serde_json::from_slice(bytes).map_err(|e| SyncError::Serialization(e.to_string()))?;
        batch.validate()?;
        Ok(batch)
    }
}

fn build_header(key_epoch: u64) -> [u8; HEADER_LEN] {
    let mut header = [0u8; HEADER_LEN];
    header[..4].copy_from_slice(&PACKET_MAGIC);
    header[4] = PACKET_VERSION_V1;
    header[5..13].copy_from_slice(&key_epoch.to_be_bytes());
    header
}

fn compute_header_mac(group_key: &GroupKey, prefix: &[u8]) -> [u8; 8] {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, group_key.as_bytes());
    let tag = ring::hmac::sign(&key, prefix);
    let mut out = [0u8; 8];
    out.copy_from_slice(&tag.as_ref()[..8]);
    out
}

fn build_header_v2(group_key: &GroupKey, key_epoch: u64, total_len: usize) -> Result<[u8; HEADER_LEN_V2], SyncError> {
    let total_u32 = u32::try_from(total_len)
        .map_err(|_| SyncError::InvalidPacket("lote excede 4 GiB".into()))?;
    let mut header = [0u8; HEADER_LEN_V2];
    header[..4].copy_from_slice(&PACKET_MAGIC);
    header[4] = PACKET_VERSION;
    header[5..13].copy_from_slice(&key_epoch.to_be_bytes());
    header[13..17].copy_from_slice(&total_u32.to_be_bytes());
    let mac = compute_header_mac(group_key, &header[..17]);
    header[17..25].copy_from_slice(&mac);
    Ok(header)
}

/// Cifra um lote de registros com a chave simétrica do grupo (XChaCha20-Poly1305).
///
/// Formato binário estável v2:
/// `[magic "CHRS" (4)] [version 2 (1)] [key_epoch BE (8)] [total_len BE (4)] [header_mac (8)] [nonce (24)] [ciphertext + tag]`
/// O cabeçalho de 25 bytes é autenticado como AAD e o tamanho declarado é autenticado por HMAC.
pub fn seal_batch(group_key: &GroupKey, batch: &SyncBatch) -> Result<Vec<u8>, SyncError> {
    let mut nonce_bytes = [0u8; NONCE_LEN];
    getrandom::getrandom(&mut nonce_bytes)
        .map_err(|e| SyncError::Crypto(format!("falha ao gerar nonce: {e}")))?;
    seal_batch_with_nonce(group_key, batch, &nonce_bytes)
}

pub(crate) fn seal_batch_with_nonce(
    group_key: &GroupKey,
    batch: &SyncBatch,
    nonce_bytes: &[u8; NONCE_LEN],
) -> Result<Vec<u8>, SyncError> {
    let plaintext = batch.to_canonical_bytes()?;
    let total_len = HEADER_LEN_V2 + NONCE_LEN + plaintext.len() + TAG_LEN;
    let header = build_header_v2(group_key, batch.key_epoch, total_len)?;
    let cipher = XChaCha20Poly1305::new_from_slice(group_key.as_bytes())
        .map_err(|e| SyncError::Crypto(format!("chave de grupo inválida: {e}")))?;
    let nonce = XNonce::from_slice(nonce_bytes);
    let ciphertext = cipher
        .encrypt(
            nonce,
            Payload {
                msg: &plaintext,
                aad: &header,
            },
        )
        .map_err(|e| SyncError::Crypto(format!("falha ao cifrar pacote: {e}")))?;

    let mut out = Vec::with_capacity(HEADER_LEN_V2 + NONCE_LEN + ciphertext.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(nonce_bytes);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Decifra e valida um pacote cifrado com a chave simétrica do grupo.
pub fn open_batch(
    group_key: &GroupKey,
    expected_min_epoch: Option<u64>,
    packet: &[u8],
) -> Result<SyncBatch, SyncError> {
    if packet.len() < 4 {
        if PACKET_MAGIC.starts_with(packet) {
            return Err(SyncError::TruncatedPacket("cabeçalho incompleto".into()));
        }
        return Err(SyncError::InvalidPacket("magic inválido".into()));
    }
    if packet[..4] != PACKET_MAGIC {
        return Err(SyncError::InvalidPacket("magic inválido".into()));
    }
    if packet.len() < 5 {
        return Err(SyncError::TruncatedPacket("versão ausente".into()));
    }
    let version = packet[4];
    let (header_len, header_epoch) = match version {
        PACKET_VERSION_V1 => {
            if packet.len() < HEADER_LEN_V1 {
                return Err(SyncError::TruncatedPacket("cabeçalho v1 truncado".into()));
            }
            let mut epoch_bytes = [0u8; 8];
            epoch_bytes.copy_from_slice(&packet[5..13]);
            let epoch = u64::from_be_bytes(epoch_bytes);
            if packet.len() < HEADER_LEN_V1 + NONCE_LEN + TAG_LEN {
                return Err(SyncError::TruncatedPacket("pacote v1 truncado".into()));
            }
            if let Some(min_epoch) = expected_min_epoch {
                if epoch < min_epoch {
                    return Err(SyncError::StaleKeyEpoch {
                        expected_min: min_epoch,
                        got: epoch,
                    });
                }
            }
            (HEADER_LEN_V1, epoch)
        }
        PACKET_VERSION => {
            if packet.len() < HEADER_LEN_V1 {
                return Err(SyncError::TruncatedPacket("cabeçalho v2 truncado".into()));
            }
            let mut epoch_bytes = [0u8; 8];
            epoch_bytes.copy_from_slice(&packet[5..13]);
            let epoch = u64::from_be_bytes(epoch_bytes);
            if packet.len() < HEADER_LEN_V2 + NONCE_LEN + TAG_LEN {
                return Err(SyncError::TruncatedPacket("pacote v2 truncado".into()));
            }
            if let Some(min_epoch) = expected_min_epoch {
                if epoch < min_epoch {
                    return Err(SyncError::StaleKeyEpoch {
                        expected_min: min_epoch,
                        got: epoch,
                    });
                }
            }
            let expected_mac = compute_header_mac(group_key, &packet[..17]);
            let mac_diff = packet[17..25]
                .iter()
                .zip(expected_mac.iter())
                .fold(0u8, |acc, (x, y)| acc | (x ^ y));
            if mac_diff != 0 {
                return Err(SyncError::Crypto("cabeçalho adulterado ou chave errada".into()));
            }
            let mut len_bytes = [0u8; 4];
            len_bytes.copy_from_slice(&packet[13..17]);
            let declared_len = u32::from_be_bytes(len_bytes) as usize;
            if declared_len < HEADER_LEN_V2 + NONCE_LEN + TAG_LEN {
                return Err(SyncError::InvalidPacket("tamanho declarado inválido".into()));
            }
            if packet.len() < declared_len {
                return Err(SyncError::TruncatedPacket(format!(
                    "{} de {} bytes",
                    packet.len(),
                    declared_len
                )));
            }
            if packet.len() > declared_len {
                return Err(SyncError::InvalidPacket(format!(
                    "pacote maior que o declarado ({} > {})",
                    packet.len(),
                    declared_len
                )));
            }
            (HEADER_LEN_V2, epoch)
        }
        other => {
            return Err(SyncError::InvalidPacket(format!(
                "versão de pacote não suportada: {other}"
            )));
        }
    };

    let header = &packet[..header_len];
    let nonce = XNonce::from_slice(&packet[header_len..header_len + NONCE_LEN]);
    let ciphertext = &packet[header_len + NONCE_LEN..];

    let cipher = XChaCha20Poly1305::new_from_slice(group_key.as_bytes())
        .map_err(|e| SyncError::Crypto(format!("chave de grupo inválida: {e}")))?;
    let plaintext = cipher
        .decrypt(
            nonce,
            Payload {
                msg: ciphertext,
                aad: header,
            },
        )
        .map_err(|_| SyncError::Crypto("falha na autenticação/decifragem AEAD".into()))?;

    let batch = SyncBatch::from_canonical_bytes(&plaintext)?;
    if batch.key_epoch != header_epoch {
        return Err(SyncError::InvalidPacket(format!(
            "key_epoch do cabeçalho ({header_epoch}) difere do lote ({})",
            batch.key_epoch
        )));
    }
    Ok(batch)
}

/// Magic de blobs genéricos do grupo (registro de aparelhos, MULTI): distinto dos lotes para um
/// arquivo não poder ser aceito no lugar do outro.
pub const BLOB_MAGIC: [u8; 4] = *b"CHRB";

/// Cifra bytes quaisquer com a chave do grupo (mesmo formato do lote, magic `CHRB`).
pub fn seal_blob(group_key: &GroupKey, key_epoch: u64, plaintext: &[u8]) -> Result<Vec<u8>, SyncError> {
    let mut nonce_bytes = [0u8; NONCE_LEN];
    getrandom::getrandom(&mut nonce_bytes)
        .map_err(|e| SyncError::Crypto(format!("falha ao gerar nonce: {e}")))?;
    let mut header = build_header(key_epoch);
    header[..4].copy_from_slice(&BLOB_MAGIC);
    let cipher = XChaCha20Poly1305::new_from_slice(group_key.as_bytes())
        .map_err(|e| SyncError::Crypto(format!("chave de grupo inválida: {e}")))?;
    let ciphertext = cipher
        .encrypt(XNonce::from_slice(&nonce_bytes), Payload { msg: plaintext, aad: &header })
        .map_err(|e| SyncError::Crypto(format!("falha ao cifrar: {e}")))?;
    let mut out = Vec::with_capacity(HEADER_LEN + NONCE_LEN + ciphertext.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Decifra um blob de [`seal_blob`]; devolve `(key_epoch, bytes)`.
pub fn open_blob(group_key: &GroupKey, packet: &[u8]) -> Result<(u64, Vec<u8>), SyncError> {
    if packet.len() < HEADER_LEN + NONCE_LEN + TAG_LEN || packet[..4] != BLOB_MAGIC {
        return Err(SyncError::InvalidPacket("blob inválido".into()));
    }
    if packet[4] != PACKET_VERSION_V1 {
        return Err(SyncError::InvalidPacket(format!("versão de blob não suportada: {}", packet[4])));
    }
    let mut epoch_bytes = [0u8; 8];
    epoch_bytes.copy_from_slice(&packet[5..13]);
    let header = &packet[..HEADER_LEN];
    let cipher = XChaCha20Poly1305::new_from_slice(group_key.as_bytes())
        .map_err(|e| SyncError::Crypto(format!("chave de grupo inválida: {e}")))?;
    let plaintext = cipher
        .decrypt(
            XNonce::from_slice(&packet[HEADER_LEN..HEADER_LEN + NONCE_LEN]),
            Payload { msg: &packet[HEADER_LEN + NONCE_LEN..], aad: header },
        )
        .map_err(|_| SyncError::Crypto("falha na autenticação/decifragem AEAD".into()))?;
    Ok((u64::from_be_bytes(epoch_bytes), plaintext))
}
