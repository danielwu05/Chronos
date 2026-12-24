//! Núcleo da sincronização entre dispositivos (S1).
//!
//! Provê:
//! - Chaves de aparelho (Ed25519 + X25519) guardadas pelo cofre (`keys`);
//! - Diário por aparelho em corrente hash + assinatura (`journal`);
//! - Pacotes cifrados com chave simétrica do grupo via AEAD (`packet`);
//! - Aplicação de registros remotos com união de intervalos e trava de Anti-Burla (`merge`);
//! - Reserva de tempo proporcional ao uso recente de 7 dias (`reserve`).

pub mod auth;
pub mod cloud;
pub mod guardian;
pub mod journal;
pub mod keys;
pub mod merge;
pub mod net;
pub mod packet;
pub mod pairing;
pub mod family_sync;
pub mod invite;
pub mod people;
pub mod pgj;
pub mod registry;
pub mod reserve;
pub mod service;
pub mod versions;

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncError {
    Crypto(String),
    Io(String),
    Serialization(String),
    Db(String),
    UnknownDevice(String),
    RevokedDevice(String),
    DeviceIdMismatch { expected: String, got: String },
    InvalidSequence { expected: u64, got: u64 },
    MissingSequence { expected: u64, got: u64 },
    PrevHashMismatch { seq: u64, expected: [u8; 32], got: [u8; 32] },
    InvalidSignature { seq: u64, device_id: String },
    Equivocation { seq: u64, device_id: String },
    InvalidPacket(String),
    TruncatedPacket(String),
    StaleKeyEpoch { expected_min: u64, got: u64 },
    LooseningRejected { entity_id: String, reason: String },
    PairingInvalidCode(String),
    PairingExpired(String),
    PairingLockedOut { retry_after_secs: i64 },
    Unauthorized(String),
    /// Refused by the app's own rules; the text goes to the user as is.
    Refused(String),
    ProviderUnavailable(String),
    Network(String),
}

impl fmt::Display for SyncError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SyncError::Crypto(msg) => write!(f, "erro criptográfico: {msg}"),
            SyncError::Io(msg) => write!(f, "erro de E/S: {msg}"),
            SyncError::Serialization(msg) => write!(f, "erro de serialização: {msg}"),
            SyncError::Db(msg) => write!(f, "erro de banco: {msg}"),
            SyncError::UnknownDevice(id) => write!(f, "aparelho desconhecido: {id}"),
            SyncError::RevokedDevice(id) => write!(f, "aparelho revogado: {id}"),
            SyncError::DeviceIdMismatch { expected, got } => {
                write!(f, "device_id divergente: esperado {expected}, recebido {got}")
            }
            SyncError::InvalidSequence { expected, got } => {
                write!(f, "seq inválido: esperado {expected}, recebido {got}")
            }
            SyncError::MissingSequence { expected, got } => {
                write!(f, "seq faltando na corrente: esperado {expected}, recebido {got}")
            }
            SyncError::PrevHashMismatch { seq, .. } => {
                write!(f, "prev_hash inválido no registro seq={seq}")
            }
            SyncError::InvalidSignature { seq, device_id } => {
                write!(f, "assinatura inválida em {device_id} seq={seq}")
            }
            SyncError::Equivocation { seq, device_id } => {
                write!(f, "registro conflitante (equivocação) em {device_id} seq={seq}")
            }
            SyncError::InvalidPacket(msg) => write!(f, "pacote inválido: {msg}"),
            SyncError::TruncatedPacket(msg) => write!(f, "pacote truncado: {msg}"),
            SyncError::StaleKeyEpoch { expected_min, got } => {
                write!(f, "época de chave antiga: mínima {expected_min}, recebida {got}")
            }
            SyncError::LooseningRejected { entity_id, reason } => {
                write!(f, "alteração que afrouxa '{entity_id}' recusada: {reason}")
            }
            SyncError::PairingInvalidCode(msg) => write!(f, "{msg}"),
            SyncError::PairingExpired(msg) => write!(f, "{msg}"),
            SyncError::Refused(msg) => write!(f, "{msg}"),
            SyncError::PairingLockedOut { retry_after_secs } => {
                write!(f, "pareamento bloqueado por {} s após 5 erros", retry_after_secs)
            }
            SyncError::Unauthorized(msg) => write!(f, "{msg}"),
            SyncError::ProviderUnavailable(msg) => write!(f, "{msg}"),
            SyncError::Network(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for SyncError {}

impl From<rusqlite::Error> for SyncError {
    fn from(err: rusqlite::Error) -> Self {
        SyncError::Db(err.to_string())
    }
}

pub use journal::{
    verify_chain_from, verify_full_chain, JournalEntry, JournalPayload, RuleSnapshot,
    GENESIS_PREV_HASH,
};
pub use keys::{DeviceKeys, GroupKey, KeyEnvelopeCipher, PeerPublicKeys};
pub use merge::{
    append_local_entry, apply_pending_intervals_for_entity, apply_remote_batch,
    apply_remote_batch_with_tamper_log, apply_remote_batches, consumed_seconds_for_entity,
    export_local_batch, get_paired_device, is_rule_guardian_managed, is_rule_loosening,
    list_paired_devices, load_rule_snapshot, local_anti_cheat_active, local_journal_head,
    merge_intervals, register_paired_device, remote_journal_head, union_duration_by_entity,
    union_duration_in_window, union_duration_secs, validate_local_child_rule_mutation,
    ApplyReport, PairedDevice, RuleDecision, UsageSpan,
};
pub use packet::{open_batch, seal_batch, SyncBatch, PACKET_MAGIC, PACKET_VERSION};
pub use reserve::{
    compute_group_reserves_from_db, compute_time_reserves, DeviceUsage7d, MIN_RESERVE_SECS,
    RECENT_USAGE_WINDOW_SECS,
};

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_m2;
#[cfg(test)]
mod tests_version_compat;
#[cfg(test)]
mod tests_keys_regen;
#[cfg(test)]
mod adversarial_sync_tests;
#[cfg(test)]
mod tests_auto_fisicos;
