//! Autenticação do responsável (PBKDF2-HMAC-SHA256) e códigos/URIs de pareamento (S2).

use std::num::NonZeroU32;

use ring::pbkdf2;
use rusqlite::{Connection, OptionalExtension};

use super::journal::{decode_hex_vec, encode_hex};
use super::keys::PeerPublicKeys;
use super::SyncError;

const PBKDF2_ITERATIONS: u32 = 100_000;
const SALT_LEN: usize = 16;
const HASH_LEN: usize = 32;
pub const GUARDIAN_PASSWORD_HASH_KEY: &str = "guardian_password_hash";
pub const CFG_GPW_FAILED_COUNT: &str = "guardian_pw_failed_count";
pub const CFG_GPW_LOCKED_UNTIL: &str = "guardian_pw_locked_until_utc";
const GPW_LOCKOUT_THRESHOLD: i64 = 10;
const GPW_LOCKOUT_BASE_SECS: i64 = 15 * 60;
const GPW_LOCKOUT_MAX_SECS: i64 = 60 * 60;

/// Lista de 22 palavras distintas e sem acentos para representar bijectivamente
/// qualquer PIN de 8 dígitos (`0..100_000_000 < 22^6 = 113_379_904`).
const WORDLIST_22: [&str; 22] = [
    "agua", "azul", "barco", "brisa", "casa", "chama", "chuva", "corvo",
    "estrela", "ferro", "folha", "fonte", "forte", "lago", "livro", "lua",
    "monte", "nuvem", "pedra", "ponte", "sol", "vento",
];

pub fn hash_guardian_password(password: &str) -> Result<String, SyncError> {
    let clean = password.trim();
    if clean.len() < 4 {
        return Err(SyncError::Unauthorized(
            "a senha do responsável deve ter pelo menos 4 caracteres".into(),
        ));
    }
    let mut salt = [0u8; SALT_LEN];
    getrandom::getrandom(&mut salt)
        .map_err(|e| SyncError::Crypto(format!("falha ao gerar salt PBKDF2: {e}")))?;
    let mut out = [0u8; HASH_LEN];
    let iters = NonZeroU32::new(PBKDF2_ITERATIONS).expect("non-zero iterations");
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        iters,
        &salt,
        clean.as_bytes(),
        &mut out,
    );
    Ok(format!(
        "pbkdf2-sha256:{}:{}:{}",
        PBKDF2_ITERATIONS,
        encode_hex(&salt),
        encode_hex(&out)
    ))
}

pub fn verify_guardian_password_hash(stored_hash: &str, candidate: &str) -> bool {
    let clean = candidate.trim();
    if clean.is_empty() {
        return false;
    }
    let parts: Vec<&str> = stored_hash.trim().split(':').collect();
    if parts.len() != 4 || parts[0] != "pbkdf2-sha256" {
        return false;
    }
    let Ok(iters_raw) = parts[1].parse::<u32>() else {
        return false;
    };
    let Some(iters) = NonZeroU32::new(iters_raw) else {
        return false;
    };
    let Ok(salt) = decode_hex_vec(parts[2]) else {
        return false;
    };
    let Ok(expected) = decode_hex_vec(parts[3]) else {
        return false;
    };
    if salt.is_empty() || expected.is_empty() {
        return false;
    }
    pbkdf2::verify(
        pbkdf2::PBKDF2_HMAC_SHA256,
        iters,
        &salt,
        clean.as_bytes(),
        &expected,
    )
    .is_ok()
}

pub fn store_guardian_password_hash(
    conn: &Connection,
    password_hash: &str,
    now_utc: i64,
) -> Result<(), SyncError> {
    if !password_hash.starts_with("pbkdf2-sha256:") {
        return Err(SyncError::Serialization(
            "hash da senha do responsável inválido".into(),
        ));
    }
    conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
        rusqlite::params![GUARDIAN_PASSWORD_HASH_KEY, password_hash, now_utc],
    )?;
    Ok(())
}

pub fn store_parent_guardian_password_hash(
    conn: &Connection,
    parent_device_id: &str,
    password_hash: &str,
) -> Result<(), SyncError> {
    if !password_hash.starts_with("pbkdf2-sha256:") {
        return Err(SyncError::Serialization(
            "hash da senha do responsável inválido".into(),
        ));
    }
    conn.execute(
        "UPDATE paired_devices SET guardian_password_hash = ?1 WHERE device_id = ?2",
        rusqlite::params![password_hash, parent_device_id],
    )?;
    Ok(())
}

pub fn load_guardian_password_hash(conn: &Connection) -> Option<String> {
    conn.query_row(
        "SELECT value FROM app_config WHERE key = ?1",
        [GUARDIAN_PASSWORD_HASH_KEY],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .map(|s| s.trim().to_string())
    .filter(|s| !s.is_empty())
}

pub fn verify_stored_guardian_password(conn: &Connection, candidate: &str) -> bool {
    let per_parent_hashes: Vec<String> = conn
        .prepare(
            "SELECT guardian_password_hash FROM paired_devices
             WHERE UPPER(role) = 'PARENT'
               AND revoked = 0
               AND guardian_password_hash IS NOT NULL
               AND TRIM(guardian_password_hash) != ''",
        )
        .ok()
        .and_then(|mut stmt| {
            stmt.query_map([], |r| r.get::<_, String>(0))
                .ok()
                .map(|rows| rows.filter_map(Result::ok).collect())
        })
        .unwrap_or_default();

    if !per_parent_hashes.is_empty() {
        if per_parent_hashes.iter().any(|h| verify_guardian_password_hash(h, candidate)) {
            return true;
        }
        // M3-4b/M3-5: no aparelho de RESPONSÁVEL (com corresponsável pareado) a própria senha também vale.
        let local_is_parent = super::merge::local_device_role(conn).eq_ignore_ascii_case("PARENT");
        if !local_is_parent {
            return false;
        }
    }

    let Some(stored_hash) = load_guardian_password_hash(conn) else {
        return false;
    };
    verify_guardian_password_hash(&stored_hash, candidate)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardianPasswordCheck {
    Valid,
    Invalid { failed_count: i64 },
    RateLimited { remaining_secs: i64, just_locked: bool },
}

fn read_cfg_i64(conn: &Connection, key: &str) -> i64 {
    conn.query_row("SELECT value FROM app_config WHERE key = ?1", [key], |r| {
        r.get::<_, String>(0)
    })
    .ok()
    .and_then(|v| v.trim().parse::<i64>().ok())
    .unwrap_or(0)
}

fn write_cfg(conn: &Connection, key: &str, value: &str, now_utc: i64) {
    let _ = conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
        rusqlite::params![key, value, now_utc],
    );
}

pub fn guardian_password_lockout_remaining_secs(conn: &Connection, now_utc: i64) -> i64 {
    let remaining = read_cfg_i64(conn, CFG_GPW_LOCKED_UNTIL).saturating_sub(now_utc).max(0);
    if remaining > GPW_LOCKOUT_MAX_SECS {
        // Gravado com o relógio adiantado: a espera máxima passa a contar de agora (nunca zera).
        write_cfg(conn, CFG_GPW_LOCKED_UNTIL, &now_utc.saturating_add(GPW_LOCKOUT_MAX_SECS).to_string(), now_utc);
        return GPW_LOCKOUT_MAX_SECS;
    }
    remaining
}

pub fn guardian_password_rate_limit_message(remaining_secs: i64) -> String {
    let mins = ((remaining_secs.max(1) + 59) / 60).max(1);
    format!("Muitas tentativas incorretas. Aguarde {mins} min para tentar novamente.")
}

/// Verifica a senha do responsável com bloqueio progressivo contra força bruta:
/// após 10 erros seguidos bloqueia por 15 min, dobrando a cada novo bloco de 10 (teto 1 h),
/// usando o relógio confiável (`now_utc`) e persistindo no banco. Acerto zera o contador.
pub fn check_guardian_password_rate_limited(
    conn: &Connection,
    candidate: &str,
    now_utc: i64,
) -> GuardianPasswordCheck {
    let remaining = guardian_password_lockout_remaining_secs(conn, now_utc);
    if remaining > 0 {
        return GuardianPasswordCheck::RateLimited {
            remaining_secs: remaining,
            just_locked: false,
        };
    }

    if verify_stored_guardian_password(conn, candidate) {
        if read_cfg_i64(conn, CFG_GPW_FAILED_COUNT) != 0
            || read_cfg_i64(conn, CFG_GPW_LOCKED_UNTIL) != 0
        {
            write_cfg(conn, CFG_GPW_FAILED_COUNT, "0", now_utc);
            write_cfg(conn, CFG_GPW_LOCKED_UNTIL, "0", now_utc);
        }
        return GuardianPasswordCheck::Valid;
    }

    let next_count = read_cfg_i64(conn, CFG_GPW_FAILED_COUNT).saturating_add(1);
    write_cfg(conn, CFG_GPW_FAILED_COUNT, &next_count.to_string(), now_utc);

    if next_count >= GPW_LOCKOUT_THRESHOLD && next_count % GPW_LOCKOUT_THRESHOLD == 0 {
        let tier = ((next_count / GPW_LOCKOUT_THRESHOLD) - 1).min(2) as u32;
        let lockout_secs = (GPW_LOCKOUT_BASE_SECS << tier).min(GPW_LOCKOUT_MAX_SECS);
        let locked_until = now_utc.saturating_add(lockout_secs);
        write_cfg(conn, CFG_GPW_LOCKED_UNTIL, &locked_until.to_string(), now_utc);
        return GuardianPasswordCheck::RateLimited {
            remaining_secs: lockout_secs,
            just_locked: true,
        };
    }

    GuardianPasswordCheck::Invalid {
        failed_count: next_count,
    }
}

/// Gera um PIN aleatório de 8 dígitos (`"00000000"`..`"99999999"`) via CSPRNG sem viés.
pub fn generate_pairing_pin_8() -> Result<String, SyncError> {
    const LIMIT: u32 = 100_000_000;
    const REJECT_ABOVE: u32 = (u32::MAX / LIMIT) * LIMIT;
    loop {
        let mut buf = [0u8; 4];
        getrandom::getrandom(&mut buf)
            .map_err(|e| SyncError::Crypto(format!("falha no CSPRNG do PIN: {e}")))?;
        let val = u32::from_be_bytes(buf);
        if val < REJECT_ABOVE {
            return Ok(format!("{:08}", val % LIMIT));
        }
    }
}

pub fn format_pairing_pin(pin8: &str) -> String {
    let digits: String = pin8.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() == 8 {
        format!("{}-{}", &digits[..4], &digits[4..])
    } else {
        pin8.to_string()
    }
}

/// Converte um PIN de 8 dígitos para 6 palavras da lista `WORDLIST_22` (mapeamento 1-para-1).
pub fn pin_to_words(pin8: &str) -> Result<String, SyncError> {
    let digits: String = pin8.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() != 8 {
        return Err(SyncError::Serialization(
            "PIN de pareamento deve ter 8 dígitos".into(),
        ));
    }
    let mut n: u32 = digits
        .parse()
        .map_err(|_| SyncError::Serialization("PIN inválido".into()))?;
    let mut words = Vec::with_capacity(6);
    for _ in 0..6 {
        let idx = (n % 22) as usize;
        words.push(WORDLIST_22[idx]);
        n /= 22;
    }
    words.reverse();
    Ok(words.join("-"))
}

/// Converte 6 palavras da `WORDLIST_22` de volta para o PIN canônico de 8 dígitos.
pub fn words_to_pin(raw: &str) -> Option<String> {
    let tokens: Vec<String> = raw
        .split(|c: char| !c.is_ascii_alphabetic())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase())
        .collect();
    if tokens.len() != 6 {
        return None;
    }
    let mut n: u64 = 0;
    for tok in tokens {
        let pos = WORDLIST_22.iter().position(|&w| w == tok)?;
        n = n * 22 + (pos as u64);
    }
    if n >= 100_000_000 {
        return None;
    }
    Some(format!("{:08}", n))
}

/// Normaliza código digitado pelo usuário (8 dígitos com/sem hífen OU 6 palavras) para
/// a forma canônica de 8 dígitos.
pub fn normalize_pairing_code(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(pin) = words_to_pin(trimmed) {
        return Some(pin);
    }
    let digits: String = trimmed.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() == 8 {
        return Some(digits);
    }
    None
}

pub fn derive_pairing_auth_key(canonical_secret: &str) -> [u8; 32] {
    blake3::derive_key("chronos-pair-auth-v2", canonical_secret.trim().as_bytes())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPairingUri {
    pub device_id: String,
    pub display_name: String,
    pub platform: String,
    pub public_keys: PeerPublicKeys,
    pub addresses: Vec<String>,
    pub code: String,
    pub expires_at_utc: i64,
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push_str(&format!("{b:02X}"));
        }
    }
    out
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(v) = u8::from_str_radix(hex, 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn build_pairing_uri(
    device_id: &str,
    display_name: &str,
    platform: &str,
    public_keys: &PeerPublicKeys,
    addresses: &[String],
    canonical_code: &str,
    expires_at_utc: i64,
) -> String {
    format!(
        "chronos://pair?v=2&id={}&role=CHILD&mode=PARENTAL&name={}&plat={}&ed={}&x={}&addrs={}&code={}&exp={}",
        percent_encode(device_id),
        percent_encode(display_name),
        percent_encode(platform),
        encode_hex(&public_keys.ed25519_public),
        encode_hex(&public_keys.x25519_public),
        percent_encode(&addresses.join(",")),
        percent_encode(canonical_code),
        expires_at_utc,
    )
}

pub fn parse_pairing_uri(raw: &str) -> Result<ParsedPairingUri, SyncError> {
    let trimmed = raw.trim();
    let query = trimmed
        .strip_prefix("chronos://pair?")
        .ok_or_else(|| SyncError::Serialization("URI de pareamento inválido".into()))?;

    let mut version = String::new();
    let mut device_id = String::new();
    let mut display_name = String::new();
    let mut platform = String::new();
    let mut ed_hex = String::new();
    let mut x_hex = String::new();
    let mut addrs_raw = String::new();
    let mut code_raw = String::new();
    let mut exp_raw = String::new();

    for part in query.split('&') {
        if let Some((k, v)) = part.split_once('=') {
            let val = percent_decode(v);
            match k {
                "v" => version = val,
                "id" => device_id = val,
                "name" => display_name = val,
                "plat" => platform = val,
                "ed" => ed_hex = val,
                "x" => x_hex = val,
                "addrs" => addrs_raw = val,
                "code" => code_raw = val,
                "exp" => exp_raw = val,
                _ => {}
            }
        }
    }

    if version != "2" || device_id.trim().is_empty() {
        return Err(SyncError::Serialization(
            "QR de pareamento desatualizado ou incompleto".into(),
        ));
    }

    let ed_vec = decode_hex_vec(&ed_hex)
        .map_err(|_| SyncError::Serialization("chave Ed25519 inválida no QR".into()))?;
    let x_vec = decode_hex_vec(&x_hex)
        .map_err(|_| SyncError::Serialization("chave X25519 inválida no QR".into()))?;
    if ed_vec.len() != 32 || x_vec.len() != 32 {
        return Err(SyncError::Serialization(
            "tamanho de chave pública inválido no QR".into(),
        ));
    }
    let mut ed25519_public = [0u8; 32];
    let mut x25519_public = [0u8; 32];
    ed25519_public.copy_from_slice(&ed_vec);
    x25519_public.copy_from_slice(&x_vec);
    let public_keys = PeerPublicKeys {
        ed25519_public,
        x25519_public,
    };
    public_keys.verifying_key()?;

    let code = normalize_pairing_code(&code_raw)
        .ok_or_else(|| SyncError::Serialization("código de pareamento inválido no QR".into()))?;
    let expires_at_utc = exp_raw
        .parse::<i64>()
        .map_err(|_| SyncError::Serialization("expiração inválida no QR".into()))?;
    let addresses: Vec<String> = addrs_raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();

    Ok(ParsedPairingUri {
        device_id,
        display_name,
        platform,
        public_keys,
        addresses,
        code,
        expires_at_utc,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guardian_password_rate_limit_progressive_persists_and_resets() {
        let path = std::env::temp_dir().join(format!(
            "chronos_gpw_limit_{}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);

        let conn = Connection::open(&path).unwrap();
        conn.execute(
            "CREATE TABLE app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_utc INTEGER NOT NULL)",
            [],
        )
        .unwrap();
        let hash = hash_guardian_password("segredo-1234").unwrap();
        store_guardian_password_hash(&conn, &hash, 1000).unwrap();

        let t0 = 1_800_000_000i64;
        for i in 1..=9 {
            assert_eq!(
                check_guardian_password_rate_limited(&conn, "errada", t0 + i),
                GuardianPasswordCheck::Invalid { failed_count: i }
            );
        }
        // 10th error locks for 15 min (900 s)
        assert_eq!(
            check_guardian_password_rate_limited(&conn, "errada", t0 + 10),
            GuardianPasswordCheck::RateLimited {
                remaining_secs: 900,
                just_locked: true
            }
        );
        drop(conn);

        // Survives reopen; rolling clock backwards doesn't bypass
        let conn = Connection::open(&path).unwrap();
        assert!(matches!(
            check_guardian_password_rate_limited(&conn, "segredo-1234", t0 + 100),
            GuardianPasswordCheck::RateLimited { just_locked: false, .. }
        ));
        assert!(matches!(
            check_guardian_password_rate_limited(&conn, "segredo-1234", t0 - 5000),
            GuardianPasswordCheck::RateLimited { just_locked: false, .. }
        ));

        // After 15 min, wrong password block #2 (10 more errors) locks for 30 min (1800 s)
        let t1 = t0 + 10 + 900;
        for i in 1..=9 {
            assert_eq!(
                check_guardian_password_rate_limited(&conn, "errada", t1 + i),
                GuardianPasswordCheck::Invalid {
                    failed_count: 10 + i
                }
            );
        }
        assert_eq!(
            check_guardian_password_rate_limited(&conn, "errada", t1 + 10),
            GuardianPasswordCheck::RateLimited {
                remaining_secs: 1800,
                just_locked: true
            }
        );

        // Block #3 -> 60 min (3600 s cap), Block #4 -> still 3600 s
        let t2 = t1 + 10 + 1800;
        for i in 1..=9 {
            let _ = check_guardian_password_rate_limited(&conn, "errada", t2 + i);
        }
        assert_eq!(
            check_guardian_password_rate_limited(&conn, "errada", t2 + 10),
            GuardianPasswordCheck::RateLimited {
                remaining_secs: 3600,
                just_locked: true
            }
        );
        let t3 = t2 + 10 + 3600;
        for i in 1..=9 {
            let _ = check_guardian_password_rate_limited(&conn, "errada", t3 + i);
        }
        assert_eq!(
            check_guardian_password_rate_limited(&conn, "errada", t3 + 10),
            GuardianPasswordCheck::RateLimited {
                remaining_secs: 3600,
                just_locked: true
            }
        );

        // After lockout expires, right password succeeds and resets counter
        let t4 = t3 + 10 + 3600;
        assert_eq!(
            check_guardian_password_rate_limited(&conn, "segredo-1234", t4),
            GuardianPasswordCheck::Valid
        );
        assert_eq!(
            check_guardian_password_rate_limited(&conn, "errada", t4 + 1),
            GuardianPasswordCheck::Invalid { failed_count: 1 }
        );

        drop(conn);
        let _ = std::fs::remove_file(&path);
    }
}
