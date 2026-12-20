//! Diário por aparelho em corrente hash + assinatura Ed25519.

use std::collections::BTreeMap;

use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::keys::DeviceKeys;
use super::SyncError;

/// Hash anterior do primeiro registro (`seq == 1`) de cada aparelho.
pub const GENESIS_PREV_HASH: [u8; 32] = [0u8; 32];

const SIGN_DOMAIN: &[u8] = b"chronos-sync-entry-v1\0";
const HASH_DOMAIN: &[u8] = b"chronos-sync-hash-v1\0";

mod hex32 {
    use super::*;

    pub fn serialize<S: Serializer>(bytes: &[u8; 32], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&encode_hex(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 32], D::Error> {
        let hex_str = String::deserialize(d)?;
        decode_hex_fixed::<32>(&hex_str).map_err(serde::de::Error::custom)
    }
}

pub(crate) mod hex64 {
    use super::*;

    pub fn serialize<S: Serializer>(bytes: &[u8; 64], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&encode_hex(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 64], D::Error> {
        let hex_str = String::deserialize(d)?;
        decode_hex_fixed::<64>(&hex_str).map_err(serde::de::Error::custom)
    }
}

pub(crate) fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub(crate) fn decode_hex_vec(s: &str) -> Result<Vec<u8>, String> {
    if s.len() % 2 != 0 {
        return Err(format!("comprimento hex ímpar: {}", s.len()));
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for i in 0..(bytes.len() / 2) {
        let hi = hex_val(bytes[2 * i])?;
        let lo = hex_val(bytes[2 * i + 1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn decode_hex_fixed<const N: usize>(s: &str) -> Result<[u8; N], String> {
    if s.len() != N * 2 {
        return Err(format!("esperado hex de {} bytes, recebido {} caracteres", N, s.len()));
    }
    let mut out = [0u8; N];
    let bytes = s.as_bytes();
    for i in 0..N {
        let hi = hex_val(bytes[2 * i])?;
        let lo = hex_val(bytes[2 * i + 1])?;
        out[i] = (hi << 4) | lo;
    }
    Ok(out)
}

fn hex_val(b: u8) -> Result<u8, String> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(format!("caractere hexadecimal inválido: {}", b as char)),
    }
}

fn deserialize_device_scope<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<String>>, D::Error> {
    let val = serde_json::Value::deserialize(d)?;
    match val {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::Array(items) => {
            let mut out = Vec::new();
            for item in items {
                let Some(s) = item.as_str() else {
                    // Elemento corrompido na lista -> sinaliza lista vazia/inválida para cair no fallback.
                    return Ok(Some(Vec::new()));
                };
                let trimmed = s.trim();
                if !trimmed.is_empty() && !out.iter().any(|x| x == trimmed) {
                    out.push(trimmed.to_string());
                }
            }
            Ok(Some(out))
        }
        _ => Ok(Some(Vec::new())),
    }
}

/// Estado completo de uma regra/grupo para sincronização.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleSnapshot {
    pub entity_id: String,
    pub display_name: String,
    pub daily_quota_seconds: i64,
    pub is_blocked_completely: bool,
    pub mode: String,
    pub ratchet_locked_until_utc: Option<i64>,
    pub updated_at_utc: i64,
    pub target_type: String,
    pub pattern: Option<String>,
    pub weekend_quota_seconds: Option<i64>,
    pub schedule_json: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_device_scope"
    )]
    pub device_scope: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub scope_seen: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncInstalledApp {
    pub id: String,
    pub name: String,
    pub exec: String,
}

/// Tipos de registro previstos na spec do diário por aparelho.
pub const PAYLOAD_CLOUD_ACCOUNT_UPDATE: &str = "cloud_account_update";
/// VERSION-COMPAT: `payload_type` gravado para registros de tipo desconhecido.
pub const PAYLOAD_UNKNOWN: &str = "unknown";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JournalPayload {
    UsageInterval {
        interval_id: String,
        entity_id: String,
        started_at_utc: i64,
        ended_at_utc: i64,
    },
    RuleUpsert {
        rule: RuleSnapshot,
    },
    RuleDelete {
        entity_id: String,
        deleted_at_utc: i64,
    },
    Attempt {
        entity_id: String,
        target: String,
        attempt_kind: String,
        at_utc: i64,
        detail: Option<String>,
    },
    FocusDiary {
        entry_id: String,
        started_at_utc: i64,
        ended_at_utc: i64,
        focus_secs: i64,
        cycles_completed: u32,
        note: Option<String>,
    },
    TamperEvent {
        at_utc: i64,
        tamper_kind: String,
        detail: String,
    },
    ParentalReport {
        period_start_utc: i64,
        period_end_utc: i64,
        usage_by_entity_secs: BTreeMap<String, i64>,
        attempts_count: u64,
        streak_days: u32,
        rules_changed: u32,
        tamper_count: u32,
    },
    InstalledAppsSnapshot {
        platform: String,
        apps: Vec<SyncInstalledApp>,
    },
    /// S3-1: o responsável conectou, trocou ou desconectou (`None`) a nuvem depois do pareamento.
    /// Só filhos no modo parental aplicam, e só se o autor (assinatura da corrente) for um
    /// responsável pareado; a revisão maior vence.
    CloudAccountUpdate {
        revision_utc: i64,
        account: Option<super::cloud::account::CloudAccount>,
    },
    /// MULTI: nome e/ou tipo de um aparelho do grupo, trocado em qualquer aparelho.
    DeviceLabel {
        device_id: String,
        name: Option<String>,
        device_kind: Option<String>,
        at_utc: i64,
    },
    /// MULTI M3-5: aparelho entrou na família (CHILD ou PARENT). Só aceito de um responsável.
    FamilyMember {
        member: super::family_sync::FamilyMemberInfo,
        at_utc: i64,
    },
    /// MULTI M3-5: aparelho saiu da família. Responsável só sai por conta própria (D4).
    FamilyMemberRemoved {
        device_id: String,
        at_utc: i64,
    },
    /// MULTI M3-5: pessoa criada/renomeada/apagada (entre responsáveis).
    FamilyPerson {
        person: super::family_sync::FamilyPersonInfo,
        #[serde(default)]
        deleted: bool,
        at_utc: i64,
    },
    /// MULTI M3-5: aparelho movido para uma pessoa (`None` = sem pessoa).
    FamilyAssign {
        device_id: String,
        person_id: Option<String>,
        at_utc: i64,
    },
    /// VERSION-COMPAT: `kind` que esta versão não conhece (app mais novo no outro aparelho). A assinatura e a cadeia são
    /// verificadas normalmente sobre o JSON original (`JournalEntry::raw_payload`); o registro fica guardado e é
    /// reprocessado quando o app atualizar. DEVE ser a última variante (fallback do serde).
    /// Regra para tipos novos: campo novo num `kind` existente entra com `#[serde(default)]`.
    #[serde(untagged)]
    Unknown(serde_json::Value),
}

impl JournalPayload {
    pub fn payload_type(&self) -> &'static str {
        match self {
            JournalPayload::UsageInterval { .. } => "usage_interval",
            JournalPayload::RuleUpsert { .. } => "rule_upsert",
            JournalPayload::RuleDelete { .. } => "rule_delete",
            JournalPayload::Attempt { .. } => "attempt",
            JournalPayload::FocusDiary { .. } => "focus_diary",
            JournalPayload::TamperEvent { .. } => "tamper_event",
            JournalPayload::ParentalReport { .. } => "parental_report",
            JournalPayload::InstalledAppsSnapshot { .. } => "installed_apps_snapshot",
            JournalPayload::CloudAccountUpdate { .. } => PAYLOAD_CLOUD_ACCOUNT_UPDATE,
            JournalPayload::DeviceLabel { .. } => "device_label",
            JournalPayload::FamilyMember { .. } => "family_member",
            JournalPayload::FamilyMemberRemoved { .. } => "family_member_removed",
            JournalPayload::FamilyPerson { .. } => "family_person",
            JournalPayload::FamilyAssign { .. } => "family_assign",
            JournalPayload::Unknown(_) => PAYLOAD_UNKNOWN,
        }
    }
}

/// Payload na forma assinada: o JSON original quando existe (tipo/campo desconhecido), senão o serializado.
struct PayloadOut<'a>(&'a JournalPayload, Option<&'a str>);

impl Serialize for PayloadOut<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self.1 {
            Some(raw) => serde_json::value::RawValue::from_string(raw.to_string())
                .map_err(serde::ser::Error::custom)?
                .serialize(s),
            None => self.0.serialize(s),
        }
    }
}

#[derive(Serialize)]
struct UnsignedEntryView<'a> {
    device_id: &'a str,
    seq: u64,
    #[serde(with = "hex32")]
    prev_hash: &'a [u8; 32],
    created_at_utc: i64,
    anti_cheat_active: bool,
    payload: PayloadOut<'a>,
}

#[derive(Serialize)]
struct EntryWireOut<'a> {
    device_id: &'a str,
    seq: u64,
    #[serde(with = "hex32")]
    prev_hash: &'a [u8; 32],
    created_at_utc: i64,
    anti_cheat_active: bool,
    payload: PayloadOut<'a>,
    #[serde(with = "hex64")]
    sig: &'a [u8; 64],
}

#[derive(Deserialize)]
struct EntryWireIn {
    device_id: String,
    seq: u64,
    #[serde(with = "hex32")]
    prev_hash: [u8; 32],
    created_at_utc: i64,
    anti_cheat_active: bool,
    payload: Box<serde_json::value::RawValue>,
    #[serde(with = "hex64")]
    sig: [u8; 64],
}

/// Registro individual na corrente assinada do aparelho.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalEntry {
    pub device_id: String,
    pub seq: u64,
    pub prev_hash: [u8; 32],
    pub created_at_utc: i64,
    /// Estado do Anti-Burla no aparelho de origem no momento da assinatura.
    pub anti_cheat_active: bool,
    pub payload: JournalPayload,
    pub sig: [u8; 64],
    /// VERSION-COMPAT: JSON original do payload quando reserializar `payload` não daria os mesmos bytes
    /// (tipo ou campo que esta versão não conhece). Assinatura, hash e reenvio usam este texto.
    pub raw_payload: Option<String>,
}

impl Serialize for JournalEntry {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        EntryWireOut {
            device_id: &self.device_id,
            seq: self.seq,
            prev_hash: &self.prev_hash,
            created_at_utc: self.created_at_utc,
            anti_cheat_active: self.anti_cheat_active,
            payload: PayloadOut(&self.payload, self.raw_payload.as_deref()),
            sig: &self.sig,
        }
        .serialize(s)
    }
}

impl<'de> Deserialize<'de> for JournalEntry {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let w = EntryWireIn::deserialize(d)?;
        let (payload, raw_payload) =
            JournalEntry::payload_from_json(w.payload.get()).map_err(serde::de::Error::custom)?;
        Ok(Self {
            device_id: w.device_id,
            seq: w.seq,
            prev_hash: w.prev_hash,
            created_at_utc: w.created_at_utc,
            anti_cheat_active: w.anti_cheat_active,
            payload,
            sig: w.sig,
            raw_payload,
        })
    }
}

impl JournalEntry {
    pub fn sign(
        keys: &DeviceKeys,
        device_id: impl Into<String>,
        seq: u64,
        prev_hash: [u8; 32],
        created_at_utc: i64,
        anti_cheat_active: bool,
        payload: JournalPayload,
    ) -> Result<Self, SyncError> {
        let device_id = device_id.into();
        if device_id.trim().is_empty() {
            return Err(SyncError::Serialization("device_id vazio".into()));
        }
        if seq == 0 {
            return Err(SyncError::InvalidSequence { expected: 1, got: 0 });
        }
        if seq == 1 && prev_hash != GENESIS_PREV_HASH {
            return Err(SyncError::PrevHashMismatch {
                seq,
                expected: GENESIS_PREV_HASH,
                got: prev_hash,
            });
        }
        let mut entry = Self {
            device_id,
            seq,
            prev_hash,
            created_at_utc,
            anti_cheat_active,
            payload,
            sig: [0u8; 64],
            raw_payload: None,
        };
        let msg = entry.signing_bytes()?;
        entry.sig = keys.sign(&msg);
        Ok(entry)
    }

    pub fn signing_bytes(&self) -> Result<Vec<u8>, SyncError> {
        let view = UnsignedEntryView {
            device_id: &self.device_id,
            seq: self.seq,
            prev_hash: &self.prev_hash,
            created_at_utc: self.created_at_utc,
            anti_cheat_active: self.anti_cheat_active,
            payload: PayloadOut(&self.payload, self.raw_payload.as_deref()),
        };
        let body = serde_json::to_vec(&view).map_err(|e| SyncError::Serialization(e.to_string()))?;
        let mut buf = Vec::with_capacity(SIGN_DOMAIN.len() + body.len());
        buf.extend_from_slice(SIGN_DOMAIN);
        buf.extend_from_slice(&body);
        Ok(buf)
    }

    /// VERSION-COMPAT: lê o JSON de um payload guardando o texto original se reserializar não der os mesmos bytes.
    pub fn payload_from_json(text: &str) -> Result<(JournalPayload, Option<String>), SyncError> {
        let payload: JournalPayload =
            serde_json::from_str(text).map_err(|e| SyncError::Serialization(e.to_string()))?;
        let again = serde_json::to_string(&payload).map_err(|e| SyncError::Serialization(e.to_string()))?;
        Ok((payload, (again != text).then(|| text.to_string())))
    }

    /// JSON do payload como foi assinado (para gravar em `payload_json`).
    pub fn payload_json(&self) -> Result<String, SyncError> {
        match &self.raw_payload {
            Some(raw) => Ok(raw.clone()),
            None => serde_json::to_string(&self.payload).map_err(|e| SyncError::Serialization(e.to_string())),
        }
    }

    /// Serialização canônica estável do registro completo (incluindo assinatura).
    pub fn canonical_bytes(&self) -> Result<Vec<u8>, SyncError> {
        serde_json::to_vec(self).map_err(|e| SyncError::Serialization(e.to_string()))
    }

    /// Hash BLAKE3 do registro completo (usado como `prev_hash` do próximo `seq`).
    pub fn entry_hash(&self) -> Result<[u8; 32], SyncError> {
        let canonical = self.canonical_bytes()?;
        let mut hasher = blake3::Hasher::new();
        hasher.update(HASH_DOMAIN);
        hasher.update(&canonical);
        Ok(*hasher.finalize().as_bytes())
    }

    pub fn verify_signature(&self, verifying_key: &VerifyingKey) -> Result<(), SyncError> {
        let msg = self.signing_bytes()?;
        let signature = Signature::from_bytes(&self.sig);
        verifying_key.verify_strict(&msg, &signature).map_err(|_| {
            SyncError::InvalidSignature {
                seq: self.seq,
                device_id: self.device_id.clone(),
            }
        })
    }
}

/// Verifica uma fatia contínua da corrente a partir de `(last_seq, last_hash)`.
/// Retorna o novo par `(last_seq, last_hash)` após o último registro.
pub fn verify_chain_from(
    entries: &[JournalEntry],
    expected_device_id: &str,
    verifying_key: &VerifyingKey,
    last_seq: u64,
    last_hash: [u8; 32],
) -> Result<(u64, [u8; 32]), SyncError> {
    let mut cur_seq = last_seq;
    let mut cur_hash = last_hash;

    for entry in entries {
        if entry.device_id != expected_device_id {
            return Err(SyncError::DeviceIdMismatch {
                expected: expected_device_id.to_string(),
                got: entry.device_id.clone(),
            });
        }
        let expected_seq = cur_seq + 1;
        if entry.seq == 0 || entry.seq < expected_seq {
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
        if entry.prev_hash != cur_hash {
            return Err(SyncError::PrevHashMismatch {
                seq: entry.seq,
                expected: cur_hash,
                got: entry.prev_hash,
            });
        }
        entry.verify_signature(verifying_key)?;
        cur_hash = entry.entry_hash()?;
        cur_seq = entry.seq;
    }

    Ok((cur_seq, cur_hash))
}

/// Verifica uma corrente completa desde o gênesis (`seq = 1`, `prev_hash = GENESIS_PREV_HASH`).
pub fn verify_full_chain(
    entries: &[JournalEntry],
    expected_device_id: &str,
    verifying_key: &VerifyingKey,
) -> Result<(u64, [u8; 32]), SyncError> {
    verify_chain_from(entries, expected_device_id, verifying_key, 0, GENESIS_PREV_HASH)
}
