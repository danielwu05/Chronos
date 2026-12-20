//! VERSION-COMPAT mini 2: cada aparelho anuncia a versão do app ao grupo.
//!
//! Vai num arquivo próprio `_group/ver-<id>.chronos` (cifrado com a chave do grupo e assinado pelo aparelho) e NÃO no
//! `DeviceRecord`: a 1.3.0 verifica o registro sobre a reserialização, então um campo novo nele faria a 1.3.0 recusar
//! o aparelho novo; ela só lê arquivos `dev-*` e ignora este. A assinatura cobre o TEXTO do corpo, então campos novos
//! no futuro não quebram a verificação.
use std::cmp::Ordering;
use std::collections::BTreeMap;

use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use super::journal::{decode_hex_vec, encode_hex, PAYLOAD_UNKNOWN};
use super::keys::{DeviceKeys, GroupKeyState};
use super::packet::{open_blob, seal_blob};
use super::SyncError;

/// 1 = até 1.3.0 (lote com tipo desconhecido é recusado inteiro); 2 = guarda tipos desconhecidos (VERSION-COMPAT).
pub const SYNC_PROTOCOL: u32 = 2;
const SIGN_DOMAIN: &[u8] = b"chronos-device-version-v1\0";
pub const CFG_DEVICE_VERSIONS: &str = "sync_device_versions";

pub fn local_app_version() -> &'static str {
    env!("CHRONOS_APP_VERSION")
}

pub fn version_file(device_id: &str) -> String {
    format!("ver-{device_id}.chronos")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct DeviceVersionInfo {
    pub device_id: String,
    pub app_version: String,
    #[serde(default)]
    pub protocol: u32,
    /// Registros guardados sem entender (tipo de uma versão mais nova): este aparelho precisa atualizar.
    #[serde(default)]
    pub unknown_records: u64,
    #[serde(default)]
    pub updated_at_utc: i64,
}

#[derive(Serialize, Deserialize)]
struct SignedBody {
    body: String,
    sig: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum PreRank {
    Rc(u64),
    Final,
}

/// Faz o parsing de `"[v]X.Y.Z[-rc.N|-dev][+build]"` (com `allow_short`, aceita `X.Y` → `X.Y.0`).
pub(crate) fn parse_version(v: &str, allow_short: bool) -> Option<([u64; 3], PreRank)> {
    let s = v.trim();
    let s = s.strip_prefix('v').unwrap_or(s);
    let core_and_pre = match s.split_once('+') {
        Some((before, build)) => {
            if build.trim().is_empty() {
                return None;
            }
            before
        }
        None => s,
    };
    let (core, pre) = match core_and_pre.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (core_and_pre, None),
    };
    let rank = match pre {
        None | Some("dev") => PreRank::Final,
        Some(p) => {
            let num = p.strip_prefix("rc.")?;
            if num.is_empty() || !num.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            PreRank::Rc(num.parse().ok()?)
        }
    };
    let mut parts = [0u64; 3];
    let mut count = 0usize;
    for seg in core.split('.') {
        if count >= 3 || seg.is_empty() || !seg.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        parts[count] = seg.parse().ok()?;
        count += 1;
    }
    let min_parts = if allow_short { 2 } else { 3 };
    if count < min_parts {
        return None;
    }
    Some((parts, rank))
}

/// Compara "X.Y.Z" numericamente (1.3.0 < 1.10.0), com suporte a `-rc.N` (< final).
/// `-dev` e `+build` são ignorados; sufixo inválido ou formato incompleto < válido.
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    match (parse_version(a, false), parse_version(b, false)) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => Ordering::Greater,
        (None, Some(_)) => Ordering::Less,
        (None, None) => Ordering::Equal,
    }
}

pub fn local_unknown_records(conn: &Connection) -> u64 {
    conn.query_row(
        "SELECT COUNT(*) FROM sync_journal_remote WHERE payload_type = ?1",
        [PAYLOAD_UNKNOWN],
        |r| r.get::<_, i64>(0),
    )
    .map(|n| n.max(0) as u64)
    .unwrap_or(0)
}

pub fn local_version_info(conn: &Connection, device_id: &str, now_utc: i64) -> DeviceVersionInfo {
    DeviceVersionInfo {
        device_id: device_id.to_string(),
        app_version: local_app_version().to_string(),
        protocol: SYNC_PROTOCOL,
        unknown_records: local_unknown_records(conn),
        updated_at_utc: now_utc,
    }
}

pub fn seal_version(group: &GroupKeyState, keys: &DeviceKeys, info: &DeviceVersionInfo) -> Result<Vec<u8>, SyncError> {
    let body = serde_json::to_string(info).map_err(|e| SyncError::Serialization(e.to_string()))?;
    let mut msg = SIGN_DOMAIN.to_vec();
    msg.extend_from_slice(body.as_bytes());
    let signed = SignedBody { body, sig: encode_hex(&keys.sign(&msg)) };
    let json = serde_json::to_vec(&signed).map_err(|e| SyncError::Serialization(e.to_string()))?;
    seal_blob(&group.group_key, group.key_epoch, &json)
}

/// Abre e confere o anúncio: assinatura da chave já conhecida do aparelho e id igual ao do nome do arquivo.
pub fn open_version(
    group: &GroupKeyState,
    bytes: &[u8],
    expected_device_id: &str,
    verifying_key: &VerifyingKey,
) -> Result<DeviceVersionInfo, SyncError> {
    let (_epoch, plain) = open_blob(&group.group_key, bytes)?;
    let signed: SignedBody = serde_json::from_slice(&plain).map_err(|e| SyncError::InvalidPacket(e.to_string()))?;
    let sig: [u8; 64] = decode_hex_vec(&signed.sig)
        .map_err(SyncError::InvalidPacket)?
        .try_into()
        .map_err(|_| SyncError::InvalidPacket("assinatura com tamanho inválido".into()))?;
    let mut msg = SIGN_DOMAIN.to_vec();
    msg.extend_from_slice(signed.body.as_bytes());
    verifying_key
        .verify(&msg, &Signature::from_bytes(&sig))
        .map_err(|_| SyncError::InvalidSignature { seq: 0, device_id: expected_device_id.to_string() })?;
    let info: DeviceVersionInfo =
        serde_json::from_str(&signed.body).map_err(|e| SyncError::InvalidPacket(e.to_string()))?;
    if info.device_id != expected_device_id {
        return Err(SyncError::DeviceIdMismatch { expected: expected_device_id.to_string(), got: info.device_id });
    }
    Ok(info)
}

pub fn peer_versions(conn: &Connection) -> BTreeMap<String, DeviceVersionInfo> {
    conn.query_row("SELECT value FROM app_config WHERE key = ?1", [CFG_DEVICE_VERSIONS], |r| r.get::<_, String>(0))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Guarda o anúncio de um par (o mais recente por `updated_at_utc` vence; anúncio velho não volta a versão).
pub fn store_peer_version(conn: &Connection, info: &DeviceVersionInfo, now_utc: i64) -> Result<bool, SyncError> {
    let mut all = peer_versions(conn);
    if all.get(&info.device_id).is_some_and(|old| old.updated_at_utc > info.updated_at_utc) {
        return Ok(false);
    }
    all.insert(info.device_id.clone(), info.clone());
    let json = serde_json::to_string(&all).map_err(|e| SyncError::Serialization(e.to_string()))?;
    conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
        rusqlite::params![CFG_DEVICE_VERSIONS, json, now_utc],
    )?;
    Ok(true)
}

/// Versão mais nova entre as conhecidas (este aparelho incluído).
pub fn newest_version<'a>(versions: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    versions
        .into_iter()
        .filter(|v| !v.trim().is_empty())
        .max_by(|a, b| compare_versions(a, b))
}

/// Um aparelho "precisa atualizar" se há outro no grupo com versão mais nova, ou se guarda registros que não entendeu.
pub fn needs_update(own: &str, newest: Option<&str>, unknown_records: u64) -> bool {
    unknown_records > 0 || newest.is_some_and(|n| !own.trim().is_empty() && compare_versions(own, n) == Ordering::Less)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::keys::GroupKey;

    fn group() -> GroupKeyState {
        GroupKeyState { group_key: GroupKey::from_bytes([7u8; 32]), key_epoch: 1 }
    }

    fn mem_conn() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        crate::db::init_schema_on_conn(&c).unwrap();
        c
    }

    #[test]
    fn semver_numeric_compare() {
        assert_eq!(compare_versions("1.3.0", "1.10.0"), Ordering::Less);
        assert_eq!(compare_versions("1.3.0", "1.3.0"), Ordering::Equal);
        assert_eq!(compare_versions("2.0.0", "1.99.99"), Ordering::Greater);
        assert_eq!(compare_versions("v1.3.1", "1.3.0"), Ordering::Greater);
        assert_eq!(compare_versions("1.3.0-dev", "1.3.0"), Ordering::Equal);
        assert_eq!(compare_versions("", "1.0.0"), Ordering::Less);
        assert_eq!(compare_versions("lixo", "1.0.0"), Ordering::Less);
        assert_eq!(compare_versions("1.2", "1.0.0"), Ordering::Less, "incompleto = inválido");
        assert_eq!(compare_versions("1.3.1-rc.1", "1.3.0"), Ordering::Greater);
        assert_eq!(compare_versions("1.3.1-rc.1", "1.3.1"), Ordering::Less);
        assert_eq!(compare_versions("1.3.1", "1.3.1-rc.1"), Ordering::Greater);
        assert_eq!(compare_versions("1.3.1-rc.1", "1.3.1-rc.2"), Ordering::Less);
        assert_eq!(compare_versions("1.3.1-rc.2", "1.3.1-rc.10"), Ordering::Less);
        assert_eq!(compare_versions("1.3.1-rc.1", "1.3.1-rc.1"), Ordering::Equal);
        assert_eq!(compare_versions("1.3.1-rc.1", "1.3.10"), Ordering::Less);
        assert_eq!(compare_versions("1.3.1-beta", "1.3.0"), Ordering::Less, "sufixo inválido < válido");
        assert_eq!(compare_versions("1.3.1-rc", "1.3.1"), Ordering::Less);
        assert_eq!(compare_versions("1.3.1-rc.x", "1.3.1"), Ordering::Less);
    }

    #[test]
    fn needs_update_cases() {
        assert!(!needs_update("1.3.1", Some("1.3.1"), 0), "iguais");
        assert!(needs_update("1.3.0", Some("1.3.1"), 0), "atrás");
        assert!(needs_update("1.3.1-rc.1", Some("1.3.1"), 0), "rc atrás do release final");
        assert!(!needs_update("1.3.1", Some("1.3.1-rc.1"), 0), "final não é mais velho que rc");
        assert!(needs_update("1.3.1-rc.1", Some("1.3.1-rc.2"), 0), "rc.1 atrás de rc.2");
        assert!(!needs_update("1.4.0", Some("1.4.0"), 0));
        assert!(needs_update("1.4.0", Some("1.4.0"), 2), "guarda registros que não entendeu");
        assert!(!needs_update("", Some("1.4.0"), 0), "aparelho antigo que não anuncia: versão desconhecida, sem afirmar");
        assert!(!needs_update("1.3.0", None, 0));
        assert_eq!(newest_version(["1.3.0", "", "1.10.0", "1.9.9"]), Some("1.10.0"));
        assert_eq!(newest_version(["1.3.0", "1.3.1-rc.1", "1.3.1-rc.2"]), Some("1.3.1-rc.2"));
        assert_eq!(newest_version(["1.3.1-rc.2", "1.3.1"]), Some("1.3.1"));
        assert_eq!(newest_version(Vec::<&str>::new()), None);
    }

    #[test]
    fn seal_open_roundtrip_and_forgery() {
        let keys = DeviceKeys::generate().unwrap();
        let other = DeviceKeys::generate().unwrap();
        let info = DeviceVersionInfo {
            device_id: "DEV-A".into(),
            app_version: "1.3.1".into(),
            protocol: SYNC_PROTOCOL,
            unknown_records: 0,
            updated_at_utc: 100,
        };
        let blob = seal_version(&group(), &keys, &info).unwrap();
        let vk = keys.public_keys().verifying_key().unwrap();
        assert_eq!(open_version(&group(), &blob, "DEV-A", &vk).unwrap(), info);
        // chave de outro aparelho: recusado
        let vk_other = other.public_keys().verifying_key().unwrap();
        assert!(matches!(open_version(&group(), &blob, "DEV-A", &vk_other), Err(SyncError::InvalidSignature { .. })));
        // arquivo com nome de outro aparelho: recusado
        assert!(open_version(&group(), &blob, "DEV-B", &vk).is_err());
        // assinado por outro aparelho fingindo ser DEV-A: recusado
        let forged = seal_version(&group(), &other, &info).unwrap();
        assert!(open_version(&group(), &forged, "DEV-A", &vk).is_err());
        // outra chave de grupo: não abre
        let g2 = GroupKeyState { group_key: GroupKey::from_bytes([9u8; 32]), key_epoch: 1 };
        assert!(open_version(&g2, &blob, "DEV-A", &vk).is_err());
    }

    #[test]
    fn future_fields_in_body_still_verify_and_missing_fields_default() {
        let keys = DeviceKeys::generate().unwrap();
        let vk = keys.public_keys().verifying_key().unwrap();
        for body in [
            r#"{"device_id":"DEV-A","app_version":"9.0.0","protocol":7,"unknown_records":0,"updated_at_utc":5,"novo":{"x":[1,2]}}"#,
            r#"{"device_id":"DEV-A","app_version":"1.3.1"}"#,
        ] {
            let mut msg = SIGN_DOMAIN.to_vec();
            msg.extend_from_slice(body.as_bytes());
            let signed = SignedBody { body: body.to_string(), sig: encode_hex(&keys.sign(&msg)) };
            let blob = seal_blob(&group().group_key, 1, &serde_json::to_vec(&signed).unwrap()).unwrap();
            let got = open_version(&group(), &blob, "DEV-A", &vk).unwrap();
            assert_eq!(got.device_id, "DEV-A");
        }
    }

    #[test]
    fn store_keeps_newest_and_counts_unknown() {
        let c = mem_conn();
        let mk = |v: &str, at: i64| DeviceVersionInfo { device_id: "DEV-A".into(), app_version: v.into(), updated_at_utc: at, ..Default::default() };
        assert!(store_peer_version(&c, &mk("1.3.1", 200), 1).unwrap());
        assert!(!store_peer_version(&c, &mk("1.3.0", 100), 2).unwrap(), "anúncio velho não volta a versão");
        assert_eq!(peer_versions(&c)["DEV-A"].app_version, "1.3.1");
        // app_config corrompido: lê vazio, sem pânico
        c.execute("UPDATE app_config SET value = '{lixo' WHERE key = ?1", [CFG_DEVICE_VERSIONS]).unwrap();
        assert!(peer_versions(&c).is_empty());
        assert_eq!(local_unknown_records(&c), 0);
        assert!(!local_app_version().is_empty());
    }
}
