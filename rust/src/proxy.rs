//! Selective TLS/HTTP filtering proxy (`127.0.0.1:4546`) for Chronos Focus.
//!
//! Only target distraction hosts, user-configured rule domains, and (when Global
//! Detox is enabled) general non-pinned HTML hosts are TLS-intercepted using an
//! automatically generated local Root CA (`~/.local/share/chronos/ca/`). Everything
//! else — CDNs, video streams, auth providers, certificate-pinned sites, and OCSP
//! responders — is spliced via raw TCP passthrough with zero TLS inspection.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Once};
use std::time::{SystemTime, UNIX_EPOCH};

use flate2::read::{DeflateDecoder, GzDecoder};
use openssl::asn1::{Asn1Integer, Asn1Time};
use openssl::bn::BigNum;
use openssl::hash::MessageDigest;
use openssl::nid::Nid;
use openssl::pkey::{PKey, Private};
use openssl::rsa::Rsa;
use openssl::x509::extension::{
    AuthorityKeyIdentifier, BasicConstraints, ExtendedKeyUsage, KeyUsage, SubjectAlternativeName,
    SubjectKeyIdentifier,
};
use openssl::x509::{X509Builder, X509NameBuilder, X509};
use parking_lot::{Mutex, RwLock};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName};
use rustls::{ClientConfig, RootCertStore, ServerConfig};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::{TlsAcceptor, TlsConnector};

use crate::{db, engine, steam_api};

pub const PROXY_DEFAULT_PORT: u16 = 4546;
const MAX_HTML_BODY_BYTES: usize = 8 * 1024 * 1024;
const FOCUS_CORE_JS: &str = include_str!("../../chronos_extension/focus_filters_core.js");
const FOCUS_HUD_PANEL_JS: &str = include_str!("../../chronos_extension/focus_hud_panel.js");
const FOCUS_I18N_JS: &str = include_str!("../../chronos_extension/i18n.js");

static CRYPTO_INIT: Once = Once::new();
static PROXY_STARTED: AtomicBool = AtomicBool::new(false);

fn ensure_crypto_provider() {
    CRYPTO_INIT.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// Domains whose main HTML responses hold feed/shorts/comments UI that Chronos filters.
const CORE_DISTRACTION_DOMAINS: &[&str] = &[
    "youtube.com",
    "youtu.be",
    "youtube-nocookie.com",
    "instagram.com",
    "tiktok.com",
    "reddit.com",
    "x.com",
    "twitter.com",
    "linkedin.com",
];

/// Game store and launcher community domains filtered when Launcher Filters are active.
const LAUNCHER_STORE_DOMAINS: &[&str] = &[
    "store.steampowered.com",
    "steamcommunity.com",
    "store.epicgames.com",
    "gog.com",
    "itch.io",
    "lutris.net",
];

/// Domains always spliced directly without MITM (video streaming, CDNs, auth, PKI, browser services).
const ALWAYS_PASSTHROUGH_SUFFIXES: &[&str] = &[
    "localhost",
    "127.0.0.1",
    "::1",
    "mozilla.org",
    "mozilla.com",
    "mozilla.net",
    "firefox.com",
    "accounts.google.com",
    "clients1.google.com",
    "clients2.google.com",
    "clients4.google.com",
    "update.googleapis.com",
    "safebrowsing.googleapis.com",
    "pki.goog",
    "googlevideo.com",
    "ytimg.com",
    "ggpht.com",
    "gstatic.com",
    // Google APIs / map tiles / user content: never top-level pages, and intercepting
    // them breaks Maps/Street View streams.
    "googleapis.com",
    "googleusercontent.com",
    "google-analytics.com",
    "googletagmanager.com",
    "doubleclick.net",
    "cdninstagram.com",
    "fbcdn.net",
    "tiktokcdn.com",
    "tiktokv.com",
    "twimg.com",
    "redd.it",
    "redditstatic.com",
    "redditmedia.com",
    "licdn.com",
    "digicert.com",
    "letsencrypt.org",
    "sectigo.com",
    "globalsign.com",
    "steamloopback.host",
    "login.steampowered.com",
    "api.steampowered.com",
    "checkout.steampowered.com",
    "steam-chat.com",
    "steamserver.net",
    "steamcontent.com",
    "steamusercontent.com",
    "steamstatic.com",
    "akamaihd.net",
    "media.steampowered.com",
    "valvesoftware.com",
    "valve.net",
    "cloudfront.net",
    "epicgames-download1.akamaized.net",
    "gog-statics.com",
    "img.itch.zone",
];

const PROXY_ERROR_LOG_MAX_BYTES: u64 = 256 * 1024;
const PROXY_ERROR_MAX_LINE_BYTES: usize = 1024;
static PROXY_ERROR_LOG_LOCK: Mutex<()> = Mutex::new(());

fn normalize_proxy_host(host: &str) -> String {
    host.trim().trim_end_matches('.').to_ascii_lowercase()
}

fn default_proxy_error_log_path() -> PathBuf {
    crate::profile::data_dir().join("proxy-errors.log")
}

fn sanitize_proxy_error_line(message: &str) -> String {
    let mut out = String::with_capacity(message.len().min(PROXY_ERROR_MAX_LINE_BYTES));
    for ch in message.chars() {
        let mapped = if matches!(ch, '\r' | '\n' | '\0') { ' ' } else { ch };
        if out.len() + mapped.len_utf8() > PROXY_ERROR_MAX_LINE_BYTES {
            break;
        }
        out.push(mapped);
    }
    out.trim().to_string()
}

/// Appends one error line to `path`, rotating to `<path>.1` at `PROXY_ERROR_LOG_MAX_BYTES`.
pub(crate) fn append_proxy_error_line_to(path: &Path, message: &str) {
    use std::io::Write;
    let clean = sanitize_proxy_error_line(message);
    if clean.is_empty() {
        return;
    }
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let line = format!("{ts} {clean}\n");
    let bytes = line.as_bytes();

    let _guard = PROXY_ERROR_LOG_LOCK.lock();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(meta) = std::fs::metadata(path) {
        if meta.len() >= PROXY_ERROR_LOG_MAX_BYTES
            || meta.len().saturating_add(bytes.len() as u64) > PROXY_ERROR_LOG_MAX_BYTES
        {
            let mut rotated_os = path.as_os_str().to_os_string();
            rotated_os.push(".1");
            let rotated = PathBuf::from(rotated_os);
            let _ = std::fs::remove_file(&rotated);
            let _ = std::fs::rename(path, &rotated);
        }
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(bytes);
    }
}

fn host_matches_suffix(host: &str, suffix: &str) -> bool {
    let h = normalize_proxy_host(host);
    let s = normalize_proxy_host(suffix);
    h == s || h.ends_with(&format!(".{s}"))
}

pub(crate) fn known_domains_for_app(app_lower: &str) -> &'static [&'static str] {
    engine::known_domains_for_app(app_lower)
}

/// Configuration for the proxy runtime (defaults come from user environment).
#[derive(Clone, Debug)]
pub struct ProxyConfig {
    pub bind_addr: String,
    pub ca_dir: PathBuf,
    pub host_map: HashMap<String, String>,
    pub extra_upstream_ca_pem: Option<Vec<u8>>,
}

impl ProxyConfig {
    pub fn from_env() -> Self {
        let ca_dir = if let Ok(custom) = std::env::var("CHRONOS_CA_DIR") {
            PathBuf::from(custom)
        } else {
            let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
            PathBuf::from(home).join(".local/share/chronos/ca")
        };

        let mut host_map = HashMap::new();
        if let Ok(raw_map) = std::env::var("CHRONOS_TEST_HOST_MAP") {
            for entry in raw_map.split(',') {
                if let Some((k, v)) = entry.split_once('=') {
                    let key = k.trim().to_ascii_lowercase();
                    let val = v.trim().to_string();
                    if !key.is_empty() && !val.is_empty() {
                        host_map.insert(key, val);
                    }
                }
            }
        }

        let extra_upstream_ca_pem = std::env::var("CHRONOS_EXTRA_CA_PEM")
            .ok()
            .and_then(|p| std::fs::read(p).ok());

        let bind_addr = crate::profile::proxy_bind_addr();

        Self {
            bind_addr,
            ca_dir,
            host_map,
            extra_upstream_ca_pem,
        }
    }
}

/// Manages the local Root CA and mints short-lived SNI leaf certificates on demand.
pub struct CertAuthority {
    material: RwLock<Arc<CaMaterial>>,
    ca_dir: PathBuf,
    /// (última checagem, carimbo do disco: mtime+tamanho do crt e da chave).
    disk_check: Mutex<(Option<std::time::Instant>, Option<CaDiskStamp>)>,
    leaf_key: PKey<Private>,
    leaf_key_pkcs8: Vec<u8>,
    cache: Mutex<HashMap<String, Arc<ServerConfig>>>,
}

struct CaMaterial {
    ca_cert: X509,
    ca_cert_der: Vec<u8>,
    ca_key: PKey<Private>,
}

type CaDiskStamp = (Option<SystemTime>, u64, Option<SystemTime>, u64);

/// L-FILE-06: intervalo mínimo entre checagens da CA no disco (o cofre pode restaurá-la depois que o proxy subiu).
const CA_DISK_CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);

fn ca_disk_stamp(ca_dir: &Path) -> Option<CaDiskStamp> {
    let c = std::fs::metadata(ca_dir.join("chronos-proxy-ca.crt")).ok()?;
    let k = std::fs::metadata(ca_dir.join("chronos-proxy-ca.key")).ok()?;
    Some((c.modified().ok(), c.len(), k.modified().ok(), k.len()))
}

/// Lê um par crt/chave do disco; só devolve se a chave privada corresponde ao certificado.
fn read_consistent_ca_pair(ca_dir: &Path) -> Option<(X509, PKey<Private>)> {
    let crt = std::fs::read(ca_dir.join("chronos-proxy-ca.crt")).ok()?;
    let key = std::fs::read(ca_dir.join("chronos-proxy-ca.key")).ok()?;
    let cert = X509::from_pem(&crt).ok()?;
    let key = PKey::private_key_from_pem(&key).ok()?;
    let pubk = cert.public_key().ok()?;
    pubk.public_eq(&key).then_some((cert, key))
}

impl CertAuthority {
    /// Loads existing CA material from `ca_dir` or generates and persists a fresh Root CA.
    pub fn load_or_create(ca_dir: &Path) -> Result<Self, String> {
        ensure_crypto_provider();
        std::fs::create_dir_all(ca_dir)
            .map_err(|e| format!("Failed creating CA directory {:?}: {e}", ca_dir))?;

        let crt_path = ca_dir.join("chronos-proxy-ca.crt");
        let key_path = ca_dir.join("chronos-proxy-ca.key");

        let (ca_cert, ca_key) = match (std::fs::read(&crt_path), std::fs::read(&key_path)) {
            (Ok(crt_bytes), Ok(key_bytes)) => {
                match (X509::from_pem(&crt_bytes), PKey::private_key_from_pem(&key_bytes)) {
                    (Ok(cert), Ok(key)) => (cert, key),
                    _ => Self::generate_and_save_ca(&crt_path, &key_path)?,
                }
            }
            _ => Self::generate_and_save_ca(&crt_path, &key_path)?,
        };

        let ca_cert_der = ca_cert
            .to_der()
            .map_err(|e| format!("Failed encoding CA DER: {e}"))?;

        let leaf_rsa = Rsa::generate(2048).map_err(|e| format!("Leaf RSA gen failed: {e}"))?;
        let leaf_key =
            PKey::from_rsa(leaf_rsa).map_err(|e| format!("Leaf PKey wrap failed: {e}"))?;
        let leaf_key_pkcs8 = leaf_key
            .private_key_to_pkcs8()
            .map_err(|e| format!("Leaf PKCS8 failed: {e}"))?;

        let stamp = ca_disk_stamp(ca_dir);
        Ok(Self {
            material: RwLock::new(Arc::new(CaMaterial { ca_cert, ca_cert_der, ca_key })),
            ca_dir: ca_dir.to_path_buf(),
            disk_check: Mutex::new((Some(std::time::Instant::now()), stamp)),
            leaf_key,
            leaf_key_pkcs8,
            cache: Mutex::new(HashMap::new()),
        })
    }

    fn generate_and_save_ca(crt_path: &Path, key_path: &Path) -> Result<(X509, PKey<Private>), String> {
        let rsa = Rsa::generate(2048).map_err(|e| format!("CA RSA gen failed: {e}"))?;
        let key = PKey::from_rsa(rsa).map_err(|e| format!("CA PKey failed: {e}"))?;

        let mut name_builder = X509NameBuilder::new().map_err(|e| e.to_string())?;
        name_builder
            .append_entry_by_nid(Nid::ORGANIZATIONNAME, "Chronos Focus")
            .map_err(|e| e.to_string())?;
        name_builder
            .append_entry_by_nid(Nid::COMMONNAME, "Chronos Local Focus CA")
            .map_err(|e| e.to_string())?;
        let name = name_builder.build();

        let mut serial_bn = BigNum::new().map_err(|e| e.to_string())?;
        serial_bn
            .rand(64, openssl::bn::MsbOption::MAYBE_ZERO, false)
            .map_err(|e| e.to_string())?;
        let serial = Asn1Integer::from_bn(&serial_bn).map_err(|e| e.to_string())?;

        let not_before = Asn1Time::days_from_now(0).map_err(|e| e.to_string())?;
        let not_after = Asn1Time::days_from_now(3650).map_err(|e| e.to_string())?;

        let mut builder = X509Builder::new().map_err(|e| e.to_string())?;
        builder.set_version(2).map_err(|e| e.to_string())?;
        builder.set_serial_number(&serial).map_err(|e| e.to_string())?;
        builder.set_subject_name(&name).map_err(|e| e.to_string())?;
        builder.set_issuer_name(&name).map_err(|e| e.to_string())?;
        builder.set_pubkey(&key).map_err(|e| e.to_string())?;
        builder.set_not_before(&not_before).map_err(|e| e.to_string())?;
        builder.set_not_after(&not_after).map_err(|e| e.to_string())?;

        let bc = BasicConstraints::new()
            .critical()
            .ca()
            .pathlen(0)
            .build()
            .map_err(|e| e.to_string())?;
        builder.append_extension(bc).map_err(|e| e.to_string())?;

        let ku = KeyUsage::new()
            .critical()
            .key_cert_sign()
            .crl_sign()
            .build()
            .map_err(|e| e.to_string())?;
        builder.append_extension(ku).map_err(|e| e.to_string())?;

        let ski = {
            let ctx = builder.x509v3_context(None, None);
            SubjectKeyIdentifier::new()
                .build(&ctx)
                .map_err(|e| e.to_string())?
        };
        builder.append_extension(ski).map_err(|e| e.to_string())?;

        builder
            .sign(&key, MessageDigest::sha256())
            .map_err(|e| e.to_string())?;
        let cert = builder.build();

        let crt_pem = cert.to_pem().map_err(|e| e.to_string())?;
        let key_pem = key.private_key_to_pem_pkcs8().map_err(|e| e.to_string())?;

        std::fs::write(crt_path, &crt_pem)
            .map_err(|e| format!("Failed writing CA cert {:?}: {e}", crt_path))?;
        std::fs::write(key_path, &key_pem)
            .map_err(|e| format!("Failed writing CA key {:?}: {e}", key_path))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(crt_path, std::fs::Permissions::from_mode(0o644));
            let _ = std::fs::set_permissions(key_path, std::fs::Permissions::from_mode(0o600));
        }

        Ok((cert, key))
    }

    /// DER da CA em uso agora.
    pub fn current_ca_der(&self) -> Vec<u8> {
        self.material.read().ca_cert_der.clone()
    }

    #[cfg(test)]
    fn force_disk_check_for_test(&self) {
        self.disk_check.lock().0 = None;
    }

    #[cfg(test)]
    fn leaf_cache_len(&self) -> usize {
        self.cache.lock().len()
    }

    /// L-FILE-06: se a CA no disco mudou (ex.: o cofre a restaurou depois que o proxy subiu) e o par é
    /// consistente, passa a usá-la e descarta as folhas da CA antiga. Par inconsistente/ausente → mantém a atual.
    fn refresh_ca_from_disk_if_changed(&self) {
        {
            let mut chk = self.disk_check.lock();
            if chk.0.is_some_and(|t| t.elapsed() < CA_DISK_CHECK_INTERVAL) {
                return;
            }
            chk.0 = Some(std::time::Instant::now());
            let stamp = ca_disk_stamp(&self.ca_dir);
            if stamp.is_none() || stamp == chk.1 {
                return;
            }
            chk.1 = stamp;
        };
        let Some((cert, key)) = read_consistent_ca_pair(&self.ca_dir) else {
            return;
        };
        let Ok(der) = cert.to_der() else {
            return;
        };
        if der == self.material.read().ca_cert_der {
            return;
        }
        *self.material.write() = Arc::new(CaMaterial { ca_cert: cert, ca_cert_der: der, ca_key: key });
        self.cache.lock().clear();
        eprintln!("chronos proxy: CA do disco mudou; recarregada sem reiniciar");
    }

    pub fn server_config_for_host(&self, host: &str) -> Result<Arc<ServerConfig>, String> {
        let norm = host.trim().trim_end_matches('.').to_ascii_lowercase();
        if norm.is_empty() {
            return Err("Empty TLS host".to_string());
        }
        self.refresh_ca_from_disk_if_changed();
        {
            let guard = self.cache.lock();
            if let Some(cfg) = guard.get(&norm) {
                return Ok(Arc::clone(cfg));
            }
        }

        let mat = Arc::clone(&self.material.read());
        let leaf_der = self.mint_leaf_der(&mat, &norm)?;
        let certs = vec![
            CertificateDer::from(leaf_der),
            CertificateDer::from(mat.ca_cert_der.clone()),
        ];
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(self.leaf_key_pkcs8.clone()));

        let mut cfg = ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .map_err(|e| format!("rustls ServerConfig build error for {norm}: {e}"))?;
        cfg.alpn_protocols = vec![b"http/1.1".to_vec()];

        let arc = Arc::new(cfg);
        let mut guard = self.cache.lock();
        guard.insert(norm, Arc::clone(&arc));
        Ok(arc)
    }

    fn mint_leaf_der(&self, mat: &CaMaterial, host: &str) -> Result<Vec<u8>, String> {
        let mut name_builder = X509NameBuilder::new().map_err(|e| e.to_string())?;
        name_builder
            .append_entry_by_nid(Nid::COMMONNAME, host)
            .map_err(|e| e.to_string())?;
        let subject_name = name_builder.build();

        let mut serial_bn = BigNum::new().map_err(|e| e.to_string())?;
        serial_bn
            .rand(64, openssl::bn::MsbOption::MAYBE_ZERO, false)
            .map_err(|e| e.to_string())?;
        let serial = Asn1Integer::from_bn(&serial_bn).map_err(|e| e.to_string())?;

        let not_before = Asn1Time::from_unix(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as i64
                - 86400,
        )
        .map_err(|e| e.to_string())?;
        let not_after = Asn1Time::days_from_now(90).map_err(|e| e.to_string())?;

        let mut builder = X509Builder::new().map_err(|e| e.to_string())?;
        builder.set_version(2).map_err(|e| e.to_string())?;
        builder.set_serial_number(&serial).map_err(|e| e.to_string())?;
        builder
            .set_subject_name(&subject_name)
            .map_err(|e| e.to_string())?;
        builder
            .set_issuer_name(mat.ca_cert.subject_name())
            .map_err(|e| e.to_string())?;
        builder
            .set_pubkey(&self.leaf_key)
            .map_err(|e| e.to_string())?;
        builder
            .set_not_before(&not_before)
            .map_err(|e| e.to_string())?;
        builder
            .set_not_after(&not_after)
            .map_err(|e| e.to_string())?;

        let bc = BasicConstraints::new()
            .build()
            .map_err(|e| e.to_string())?;
        builder.append_extension(bc).map_err(|e| e.to_string())?;

        let ku = KeyUsage::new()
            .critical()
            .digital_signature()
            .key_encipherment()
            .build()
            .map_err(|e| e.to_string())?;
        builder.append_extension(ku).map_err(|e| e.to_string())?;

        let eku = ExtendedKeyUsage::new()
            .server_auth()
            .build()
            .map_err(|e| e.to_string())?;
        builder.append_extension(eku).map_err(|e| e.to_string())?;

        let (san_ext, aki_ext, ski_ext) = {
            let ctx = builder.x509v3_context(Some(&mat.ca_cert), None);
            let mut san = SubjectAlternativeName::new();
            if host.parse::<std::net::IpAddr>().is_ok() {
                san.ip(host);
            } else {
                san.dns(host);
                let labels: Vec<&str> = host.split('.').collect();
                if labels.len() >= 3 {
                    let parent = labels[1..].join(".");
                    san.dns(&parent);
                    san.dns(&format!("*.{parent}"));
                } else {
                    san.dns(&format!("*.{host}"));
                }
            }
            let san_ext = san.build(&ctx).map_err(|e| e.to_string())?;
            let aki_ext = AuthorityKeyIdentifier::new()
                .keyid(true)
                .issuer(false)
                .build(&ctx)
                .map_err(|e| e.to_string())?;
            let ski_ext = SubjectKeyIdentifier::new()
                .build(&ctx)
                .map_err(|e| e.to_string())?;
            (san_ext, aki_ext, ski_ext)
        };
        builder.append_extension(san_ext).map_err(|e| e.to_string())?;
        builder.append_extension(ski_ext).map_err(|e| e.to_string())?;
        builder.append_extension(aki_ext).map_err(|e| e.to_string())?;

        builder
            .sign(&mat.ca_key, MessageDigest::sha256())
            .map_err(|e| e.to_string())?;
        builder.build().to_der().map_err(|e| e.to_string())
    }
}

const SUBRESOURCE_RULES_CACHE_TTL: std::time::Duration = std::time::Duration::from_millis(1500);

struct CachedProxyPolicy {
    fetched_at: std::time::Instant,
    site_rules: Arc<Vec<engine::SiteStatusItem>>,
    adult_settings: crate::adult::AdultFilterSettings,
}

struct ProxyState {
    config: ProxyConfig,
    ca: CertAuthority,
    upstream_tls: TlsConnector,
    pinned_bypass: RwLock<HashSet<String>>,
    error_log_path: PathBuf,
    policy_cache: Mutex<Option<CachedProxyPolicy>>,
}

impl ProxyState {
    fn new(config: ProxyConfig) -> Result<Self, String> {
        Self::new_with_error_log(config, default_proxy_error_log_path())
    }

    fn new_with_error_log(config: ProxyConfig, error_log_path: PathBuf) -> Result<Self, String> {
        ensure_crypto_provider();
        let ca = CertAuthority::load_or_create(&config.ca_dir)?;
        let mut root_store = RootCertStore::empty();
        for cert in rustls_native_certs::load_native_certs().certs {
            let _ = root_store.add(cert);
        }
        if let Some(ref pem_bytes) = config.extra_upstream_ca_pem {
            let mut cursor = std::io::Cursor::new(pem_bytes);
            for cert in rustls_pki_types::CertificateDer::pem_reader_iter(&mut cursor)
                .filter_map(Result::ok)
            {
                let _ = root_store.add(cert);
            }
        }
        let mut client_cfg = ClientConfig::builder()
            .with_root_certificates(root_store)
            .with_no_client_auth();
        client_cfg.alpn_protocols = vec![b"http/1.1".to_vec()];

        Ok(Self {
            config,
            ca,
            upstream_tls: TlsConnector::from(Arc::new(client_cfg)),
            pinned_bypass: RwLock::new(HashSet::new()),
            error_log_path,
            policy_cache: Mutex::new(None),
        })
    }

    fn refresh_policy(&self) -> (Arc<Vec<engine::SiteStatusItem>>, crate::adult::AdultFilterSettings) {
        let rules = Arc::new(engine::get_all_site_rules_status());
        let adult = crate::adult::settings();
        *self.policy_cache.lock() = Some(CachedProxyPolicy {
            fetched_at: std::time::Instant::now(),
            site_rules: Arc::clone(&rules),
            adult_settings: adult.clone(),
        });
        (rules, adult)
    }

    fn cached_policy(&self) -> (Arc<Vec<engine::SiteStatusItem>>, crate::adult::AdultFilterSettings) {
        {
            let guard = self.policy_cache.lock();
            if let Some(entry) = guard.as_ref() {
                if entry.fetched_at.elapsed() <= SUBRESOURCE_RULES_CACHE_TTL {
                    return (Arc::clone(&entry.site_rules), entry.adult_settings.clone());
                }
            }
        }
        self.refresh_policy()
    }

    fn resolve_upstream_addr(&self, host: &str, port: u16) -> String {
        let clean = host.trim().trim_matches(['[', ']']);
        let lower = clean.to_ascii_lowercase();
        if let Some(mapped) = self.config.host_map.get(&lower) {
            return mapped.clone();
        }
        if clean.contains(':') {
            format!("[{clean}]:{port}")
        } else {
            format!("{clean}:{port}")
        }
    }
}

async fn serve_client_connection(stream: TcpStream, state: Arc<ProxyState>) {
    let log_path = state.error_log_path.clone();
    if let Err(err) = handle_client(stream, state).await {
        append_proxy_error_line_to(&log_path, &err);
    }
}

/// Runs the Chronos filtering proxy listener until terminated.
pub async fn run_proxy_server(config: ProxyConfig) -> Result<(), String> {
    let state = Arc::new(ProxyState::new(config.clone())?);
    let listener = TcpListener::bind(&config.bind_addr)
        .await
        .map_err(|e| format!("Failed binding proxy on {}: {e}", config.bind_addr))?;
    loop {
        let Ok((stream, _addr)) = listener.accept().await else {
            continue;
        };
        let state_ref = Arc::clone(&state);
        tokio::spawn(async move {
            serve_client_connection(stream, state_ref).await;
        });
    }
}

/// Ensures the background Chronos filtering proxy daemon is bound and running.
/// Safe to call multiple times from `setup_database` or initialization hooks.
pub fn ensure_proxy_running() {
    // With the background daemon installed as a service, the app must never bind the
    // proxy port itself: while the daemon restarts it could grab 4546 first and keep the
    // daemon (and the extension update server on 4545) from starting at all.
    if daemon_service_installed() {
        return;
    }
    if PROXY_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::Builder::new()
        .name("chronos-proxy".to_string())
        .spawn(move || {
            let rt = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(_) => {
                    PROXY_STARTED.store(false, Ordering::SeqCst);
                    return;
                }
            };
            let config = ProxyConfig::from_env();
            rt.block_on(async move {
                if run_proxy_server(config).await.is_err() {
                    PROXY_STARTED.store(false, Ordering::SeqCst);
                }
            });
        })
        .ok();
}

/// Whether the `chronos_proxy` systemd user service of this profile is installed.
fn daemon_service_installed() -> bool {
    let unit = if crate::profile::is_dev() { "chronos-proxy-dev.service" } else { "chronos-proxy.service" };
    let config = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var("HOME").ok().map(|h| std::path::PathBuf::from(h).join(".config")));
    config.is_some_and(|c| c.join("systemd/user").join(unit).is_file())
}

pub fn is_proxy_running() -> bool {
    PROXY_STARTED.load(Ordering::SeqCst)
}

/// Starts a bindable proxy instance on `config.bind_addr` (returning bound address for tests).
pub async fn spawn_proxy_for_test(config: ProxyConfig) -> Result<std::net::SocketAddr, String> {
    let log_path = config.ca_dir.join("proxy-errors.log");
    let state = Arc::new(ProxyState::new_with_error_log(config.clone(), log_path)?);
    let listener = TcpListener::bind(&config.bind_addr)
        .await
        .map_err(|e| format!("Bind failed: {e}"))?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                continue;
            };
            let st = Arc::clone(&state);
            tokio::spawn(async move {
                serve_client_connection(stream, st).await;
            });
        }
    });
    Ok(addr)
}

/// Collects all site/domain/app-known-domain patterns configured in rules (`SITE`, `KEYWORD`, `SITE_GROUP`, `GROUP`).
pub(crate) fn extract_rule_patterns(item: &engine::SiteStatusItem) -> Vec<String> {
    engine::extract_web_patterns_from_items(&item.pattern, &item.entity_id, &item.target_type)
}

/// Checks whether [target] or [title] matches any user-configured whitelist group.
pub(crate) fn is_whitelisted_target(target: &str, title: &str) -> bool {
    engine::is_whitelisted_target(target, title)
}

fn host_matches_site_rules(clean_host: &str, site_rules: &[engine::SiteStatusItem]) -> bool {
    if clean_host.is_empty() {
        return false;
    }
    for rule in site_rules {
        if !rule.is_active_day || rule.is_whitelisted {
            continue;
        }
        for pat in extract_rule_patterns(rule) {
            if engine::is_site_domain_pattern(&pat) {
                if engine::matches_site_or_keyword(&pat, "", clean_host, "") {
                    return true;
                }
            } else if !pat.is_empty() && clean_host.contains(&pat) {
                return true;
            }
        }
    }
    false
}

/// Returns `true` if any active rule defines a non-domain keyword pattern,
/// meaning path/query/title must be inspected via TLS MITM (except passthrough
/// and pinned-bypassed hosts).
fn has_active_keyword_rule(site_rules: &[engine::SiteStatusItem]) -> bool {
    site_rules.iter().any(|rule| {
        if !rule.is_active_day || rule.is_whitelisted {
            return false;
        }
        if !rule.is_blocked && rule.breath_seconds <= 0 && rule.daily_quota_seconds >= 86400 {
            return false;
        }
        extract_rule_patterns(rule)
            .into_iter()
            .any(|pat| !pat.is_empty() && !engine::is_site_domain_pattern(&pat))
    })
}

pub(crate) fn is_never_pinned_bypass_host(host_lower: &str) -> bool {
    let clean = normalize_proxy_host(host_lower);
    CORE_DISTRACTION_DOMAINS
        .iter()
        .any(|s| host_matches_suffix(&clean, s))
        || LAUNCHER_STORE_DOMAINS
            .iter()
            .any(|s| host_matches_suffix(&clean, s))
}

pub(crate) fn is_never_pinned_bypass_for(
    host: &str,
    site_rules: &[engine::SiteStatusItem],
) -> bool {
    let clean = normalize_proxy_host(host);
    if clean.is_empty() {
        return true;
    }
    is_never_pinned_bypass_host(&clean)
        || crate::adult::should_intercept_host(&clean)
        || host_matches_site_rules(&clean, site_rules)
}

/// Determines whether a host should undergo selective TLS interception.
pub fn should_intercept_host(
    host: &str,
    filters: &db::FocusFilters,
    site_rules: &[engine::SiteStatusItem],
    pinned_bypass: &HashSet<String>,
) -> bool {
    let clean = normalize_proxy_host(host);
    if clean.is_empty() || crate::self_guard::is_chronos_target(&clean) {
        return false;
    }
    if ALWAYS_PASSTHROUGH_SUFFIXES
        .iter()
        .any(|s| host_matches_suffix(&clean, s))
    {
        return false;
    }
    if clean.starts_with("ocsp.") || clean.starts_with("crl.") {
        return false;
    }
    // Google Maps tile/imagery hosts (khms0.google.com, mt1.google.com, ...).
    if let Some(first) = clean.strip_suffix(".google.com") {
        if ["khms", "khm", "mt", "kh"].iter().any(|p| {
            first.strip_prefix(p).is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
        }) {
            return false;
        }
    }
    if CORE_DISTRACTION_DOMAINS
        .iter()
        .any(|s| host_matches_suffix(&clean, s))
    {
        return true;
    }
    if crate::adult::should_intercept_host(&clean) {
        return true;
    }
    let has_launcher_rules = filters.launcher_filter_enabled
        && (!filters.launcher_blocked_tags.is_empty() || !filters.launcher_blocked_names.is_empty());
    if has_launcher_rules
        && LAUNCHER_STORE_DOMAINS
            .iter()
            .any(|s| host_matches_suffix(&clean, s))
    {
        return true;
    }
    if host_matches_site_rules(&clean, site_rules) {
        return true;
    }
    if pinned_bypass.contains(&clean) {
        return false;
    }
    if has_active_keyword_rule(site_rules) {
        return true;
    }
    // Detox-only interception (CSS on every page) skips Google: intercepting
    // www.google.com breaks Maps/Street View rendering.
    if is_google_web_host(&clean) {
        return false;
    }
    filters.global_grayscale || filters.global_block_notifications
}

/// google.com / google.com.br / maps.google.* (Search, Maps, Street View pages).
fn is_google_web_host(host: &str) -> bool {
    let h = host.strip_prefix("www.").unwrap_or(host);
    let h = h.strip_prefix("maps.").unwrap_or(h);
    let Some(suffix) = h.strip_prefix("google.") else {
        return false;
    };
    let country = |s: &str| s.len() == 2 && s.bytes().all(|b| b.is_ascii_alphabetic());
    // google.com, google.pt, google.com.br, google.co.uk — nunca google.com.evil.net.
    match suffix.split_once('.') {
        None => suffix == "com" || suffix == "cat" || country(suffix),
        Some((second, last)) => matches!(second, "com" | "co") && country(last),
    }
}

pub(crate) fn find_matching_rule<'a>(
    target: &str,
    title: &str,
    site_rules: &'a [engine::SiteStatusItem],
) -> Option<&'a engine::SiteStatusItem> {
    engine::find_matching_rule(target, title, site_rules)
}

pub(crate) fn find_blocked_rule<'a>(
    full_url: &str,
    site_rules: &'a [engine::SiteStatusItem],
) -> Option<&'a engine::SiteStatusItem> {
    engine::find_blocked_rule(full_url, site_rules)
}

pub(crate) fn find_pending_breath_rule<'a>(
    target: &str,
    title: &str,
    site_rules: &'a [engine::SiteStatusItem],
    now_utc: i64,
) -> Option<&'a engine::SiteStatusItem> {
    if is_whitelisted_target(target, title) {
        return None;
    }
    let matched = find_matching_rule(target, title, site_rules)?;
    if matched.is_blocked || matched.breath_seconds <= 0 {
        return None;
    }
    if crate::attempts::breath_grace_until_at(&matched.entity_id, now_utc).is_some() {
        return None;
    }
    Some(matched)
}

pub(crate) fn build_breath_redirect_url(matched: &engine::SiteStatusItem, target_url: &str) -> String {
    let name = if matched.display_name.trim().is_empty() {
        matched.entity_id.as_str()
    } else {
        matched.display_name.as_str()
    };
    format!(
        "{}/breath?entity={}&name={}&secs={}&url={}",
        crate::profile::api_base(),
        urlencoding_component(&matched.entity_id),
        urlencoding_component(name),
        matched.breath_seconds,
        urlencoding_component(target_url),
    )
}

/// Host sem porta nem ponto final ("x.com." é o mesmo site).
fn focus_host(host: &str) -> String {
    normalize_proxy_host(host.split(':').next().unwrap_or(host))
}

/// Segmento inteiro: "/reels" e "/reels/…", não o perfil "/reelsbrasil" (igual a `pathIn` das extensões).
fn path_in_segment(path_lower: &str, segment: &str) -> bool {
    path_lower.strip_prefix(segment).is_some_and(|rest| {
        !rest.starts_with(|c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    })
}

/// Computes URL-level redirects matching `focus_filters_core.js` `getRedirectTarget`.
pub fn check_focus_redirect(host: &str, path_and_query: &str, f: &db::FocusFilters) -> Option<String> {
    let h = focus_host(host);
    let path = path_and_query.split('?').next().unwrap_or(path_and_query).to_ascii_lowercase();

    if host_matches_suffix(&h, "youtube.com") || host_matches_suffix(&h, "youtu.be") {
        if f.yt_block_shorts && path_in_segment(&path, "/shorts") {
            return Some(format!("https://{host}/"));
        }
        if f.yt_block_playables && path_in_segment(&path, "/playables") {
            return Some(format!("https://{host}/"));
        }
        if f.yt_educational_mode && (path == "/feed/trending" || path == "/feed/explore") {
            return Some(format!("https://{host}/"));
        }
    }
    if host_matches_suffix(&h, "instagram.com") {
        if f.ig_block_reels && (path_in_segment(&path, "/reels") || path.starts_with("/reel/")) {
            return Some(format!("https://{host}/"));
        }
        if f.ig_block_feed && path_in_segment(&path, "/explore") {
            return Some(format!("https://{host}/"));
        }
    }
    None
}

pub(crate) fn focus_filters_json_value(f: &db::FocusFilters) -> serde_json::Value {
    crate::local_api::focus_filters_json_value(f)
}

/// Builds initial critical `<style>` CSS mirroring `focus_filters_core.js` so HTML
/// already renders filtered on first byte before scripts execute (zero FOUC).
pub fn build_initial_css(host: &str, f: &db::FocusFilters) -> String {
    let h = focus_host(host);
    let mut css = String::new();

    if f.global_grayscale {
        css.push_str(
            ":root.chronos-grayscale, html.chronos-grayscale { filter: grayscale(100%) !important; -webkit-filter: grayscale(100%) !important; }\n\
             html.chronos-grayscale :fullscreen, html.chronos-grayscale video { filter: grayscale(100%) !important; -webkit-filter: grayscale(100%) !important; }\n",
        );
    }

    if f.global_block_notifications {
        css.push_str(
            "ytd-notification-topbar-button-renderer, .notification-badge-count, [aria-label*=\"notificações não lidas\" i], [aria-label*=\"unread notifications\" i] { display: none !important; visibility: hidden !important; }\n",
        );
    }

    if host_matches_suffix(&h, "youtube.com") || host_matches_suffix(&h, "youtu.be") {
        if f.yt_block_shorts {
            css.push_str(
                "ytd-rich-section-renderer:has(a[href*=\"/shorts/\"]), ytd-rich-shelf-renderer[is-shorts], ytd-reel-shelf-renderer, grid-shelf-view-model:has(a[href*=\"/shorts/\"]), ytd-rich-item-renderer:has(a[href*=\"/shorts/\"]), yt-lockup-view-model:has(a[href*=\"/shorts/\"]), ytm-shorts-lockup-view-model, ytm-shorts-lockup-view-model-v2, ytd-guide-entry-renderer:has(a:is([href=\"/shorts\"], [href^=\"/shorts/\"], [href^=\"/shorts?\"])), ytd-mini-guide-entry-renderer:has(a:is([href=\"/shorts\"], [href^=\"/shorts/\"], [href^=\"/shorts?\"])), ytd-video-renderer:has(a[href*=\"/shorts/\"]), ytd-grid-video-renderer:has(a[href*=\"/shorts/\"]), yt-tab-shape[tab-title=\"Shorts\"], a:is([href=\"/shorts\"], [href^=\"/shorts/\"], [href^=\"/shorts?\"]) { display: none !important; }\n",
            );
        }
        if f.yt_block_playables {
            css.push_str(
                "ytd-rich-section-renderer:has(a[href*=\"/playables\"]), ytd-rich-shelf-renderer:has(a[href*=\"/playables\"]), grid-shelf-view-model:has(a[href*=\"/playables\"]), ytd-shelf-renderer:has(a[href*=\"/playables\"]), ytd-mini-game-card-view-model, yt-mini-game-card-view-model, ytd-rich-item-renderer:has(a[href*=\"/playables\"]), ytd-video-renderer:has(a[href*=\"/playables\"]), ytd-guide-entry-renderer:has(a[href^=\"/playables\"]), ytd-mini-guide-entry-renderer:has(a[href^=\"/playables\"]), a[href^=\"/playables\"] { display: none !important; }\n",
            );
        }
        if f.yt_educational_mode {
            css.push_str(
                "ytd-browse[page-subtype=\"home\"] #contents.ytd-rich-grid-renderer, ytd-browse[page-subtype=\"home\"] ytd-rich-grid-renderer, #chips-wrapper.ytd-feed-filter-chip-bar-renderer, ytd-feed-filter-chip-bar-renderer { display: none !important; }\n",
            );
        }
        if f.yt_block_sidebar {
            css.push_str(
                "#related, ytd-watch-next-secondary-results-renderer, #secondary-inner #related, .ytp-endscreen-content, .ytp-ce-element, .html5-endscreen { display: none !important; }\n",
            );
        }
        if f.yt_block_comments {
            css.push_str("#comments, ytd-comments { display: none !important; }\n");
        }
    } else if host_matches_suffix(&h, "instagram.com") {
        if f.ig_block_reels {
            css.push_str("a:is([href=\"/reels\"], [href^=\"/reels/\"], [href^=\"/reels?\"]), a[href*=\"/reels/\"], a[href*=\"/reel/\"], nav a[href=\"/reels/\"], article:has(a[href*=\"/reel/\"]) { display: none !important; }\n");
        }
        if f.ig_block_feed {
            css.push_str("main div[role=\"feed\"], main[role=\"main\"] article, a:is([href=\"/explore\"], [href^=\"/explore?\"]), a[href*=\"/explore/\"] { display: none !important; }\n");
        }
        if f.ig_block_comments {
            css.push_str("ul._a9ym, article section + div ul { display: none !important; }\n");
        }
    } else if host_matches_suffix(&h, "tiktok.com") && f.tt_block_feed {
        css.push_str("[data-e2e=\"recommend-list-item-container\"], [data-e2e=\"feed-container\"], [data-e2e=\"recommend-list-container\"], [data-e2e=\"feed-video\"], [data-e2e=\"browse-video\"], #main-content-homepage_hot, #main-content-homepage_follow, #main-content-homepage_friends, #column-list-container, div[class*=\"DivItemContainer\"], div[class*=\"DivFeedWrapper\"] { display: none !important; }\n");
    } else if host_matches_suffix(&h, "reddit.com") {
        if f.rd_block_feed {
            css.push_str("shreddit-feed, div[data-testid=\"frontpage-feed\"] { display: none !important; }\n");
        }
        if f.rd_block_comments {
            css.push_str("shreddit-comment-tree, #comment-tree, .commentarea { display: none !important; }\n");
        }
    } else if host_matches_suffix(&h, "x.com") || host_matches_suffix(&h, "twitter.com") {
        if f.tw_block_feed {
            css.push_str("[aria-label=\"Timeline: Your Home Timeline\"], [aria-label=\"Timeline: Página Inicial\"], [data-testid=\"primaryColumn\"] section[role=\"region\"] { display: none !important; }\n");
        }
        if f.tw_block_trends {
            css.push_str("[data-testid=\"sidebarColumn\"] [aria-label=\"Timeline: Trending now\"], [data-testid=\"trend\"] { display: none !important; }\n");
        }
    } else if host_matches_suffix(&h, "linkedin.com") && f.li_block_feed {
        css.push_str(".feed-shared-update-v2, [data-id^=\"urn:li:activity\"], [data-view-name=\"feed-full-update\"], [data-testid=\"mainFeed\"], main.scaffold-layout__main div[data-finite-scroll-hotkey-context=\"FEED\"] { display: none !important; }\n");
    }

    css
}

/// Generates a random hex nonce string safe for HTML attributes and CSP directives.
fn generate_nonce() -> String {
    let mut bn = BigNum::new().unwrap_or_else(|_| BigNum::from_u32(42).unwrap());
    let _ = bn.rand(96, openssl::bn::MsbOption::MAYBE_ZERO, false);
    format!("chronos_{}", bn.to_hex_str().map(|s| s.to_string()).unwrap_or_else(|_| "nonce".into()))
}

fn csp_allows_inline_without_nonce(tokens: &[String]) -> bool {
    let mut has_unsafe_inline = false;
    let mut has_nonce_or_hash_or_dynamic = false;
    for tok in tokens {
        let lower = tok.to_ascii_lowercase();
        if lower == "'unsafe-inline'" {
            has_unsafe_inline = true;
        } else if lower.starts_with("'nonce-")
            || lower.starts_with("'sha256-")
            || lower.starts_with("'sha384-")
            || lower.starts_with("'sha512-")
            || lower == "'strict-dynamic'"
        {
            has_nonce_or_hash_or_dynamic = true;
        }
    }
    has_unsafe_inline && !has_nonce_or_hash_or_dynamic
}

fn find_directive_idx(dirs: &[(String, Vec<String>)], target: &str) -> Option<usize> {
    dirs.iter().position(|(n, _)| n.eq_ignore_ascii_case(target))
}

fn ensure_nonce_for_csp_kind(
    dirs: &mut Vec<(String, Vec<String>)>,
    specific_elem: &str,
    specific: &str,
    nonce_tok: &str,
) {
    let default_idx = find_directive_idx(dirs, "default-src");
    let specific_idx =
        find_directive_idx(dirs, specific_elem).or_else(|| find_directive_idx(dirs, specific));
    let Some(eff_idx) = specific_idx.or(default_idx) else {
        return;
    };
    if csp_allows_inline_without_nonce(&dirs[eff_idx].1) {
        return;
    }
    if specific_idx.is_none() {
        let mut tokens: Vec<String> = dirs[eff_idx]
            .1
            .iter()
            .filter(|t| !t.eq_ignore_ascii_case("'none'"))
            .cloned()
            .collect();
        tokens.push(nonce_tok.to_string());
        dirs.push((specific.to_string(), tokens));
    } else {
        let tokens = &mut dirs[eff_idx].1;
        tokens.retain(|t| !t.eq_ignore_ascii_case("'none'"));
        if !tokens.iter().any(|t| t == nonce_tok) {
            tokens.push(nonce_tok.to_string());
        }
    }
}

/// Injects `'nonce-<nonce>'` (and `'self'` to `connect-src`) into a CSP header value
/// without ever invalidating an existing `'unsafe-inline'` directive on host pages.
pub fn patch_csp_header(csp: &str, nonce: &str) -> String {
    let nonce_tok = format!("'nonce-{nonce}'");
    csp.split(',')
        .map(|policy| {
            let mut dirs: Vec<(String, Vec<String>)> = policy
                .split(';')
                .filter_map(|d| {
                    let trimmed = d.trim();
                    if trimmed.is_empty() {
                        return None;
                    }
                    let mut parts = trimmed.split_whitespace();
                    let name = parts.next()?.to_string();
                    let tokens = parts.map(|s| s.to_string()).collect::<Vec<_>>();
                    Some((name, tokens))
                })
                .collect();

            ensure_nonce_for_csp_kind(&mut dirs, "script-src-elem", "script-src", &nonce_tok);
            ensure_nonce_for_csp_kind(&mut dirs, "style-src-elem", "style-src", &nonce_tok);

            if let Some(c_idx) = find_directive_idx(&dirs, "connect-src") {
                let tokens = &mut dirs[c_idx].1;
                tokens.retain(|t| !t.eq_ignore_ascii_case("'none'"));
                if !tokens
                    .iter()
                    .any(|t| t.eq_ignore_ascii_case("'self'") || t == "*")
                {
                    tokens.push("'self'".to_string());
                }
            } else if let Some(d_idx) = find_directive_idx(&dirs, "default-src") {
                let needs_connect = !dirs[d_idx]
                    .1
                    .iter()
                    .any(|t| t.eq_ignore_ascii_case("'self'") || t == "*");
                if needs_connect {
                    let mut tokens: Vec<String> = dirs[d_idx]
                        .1
                        .iter()
                        .filter(|t| !t.eq_ignore_ascii_case("'none'"))
                        .cloned()
                        .collect();
                    tokens.push("'self'".to_string());
                    dirs.push(("connect-src".to_string(), tokens));
                }
            }

            dirs.into_iter()
                .map(|(name, tokens)| {
                    if tokens.is_empty() {
                        name
                    } else {
                        format!("{name} {}", tokens.join(" "))
                    }
                })
                .collect::<Vec<_>>()
                .join("; ")
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Injects initial CSS + shared `focus_filters_core.js` runtime safely into an HTML page.
/// A complete page (has `<html>`, `<head>` or `<body>` near the start) rather than a fragment.
pub fn is_full_html_document(html: &str) -> bool {
    let head: String = html.chars().take(4096).collect::<String>().to_ascii_lowercase();
    head.contains("<!doctype html") || head.contains("<html") || head.contains("<head") || head.contains("<body")
}

pub fn inject_html(html: &str, host: &str, filters: &db::FocusFilters, nonce: &str) -> String {
    inject_html_with_extra_css(html, host, filters, nonce, "")
}

pub fn inject_html_with_extra_css(
    html: &str,
    host: &str,
    filters: &db::FocusFilters,
    nonce: &str,
    extra_css: &str,
) -> String {
    let mut initial_css = build_initial_css(host, filters);
    if !extra_css.is_empty() {
        initial_css.push_str(extra_css);
    }
    let safe_core_js = FOCUS_CORE_JS.replace("</", "<\\/");
    let safe_panel_js = FOCUS_HUD_PANEL_JS.replace("</", "<\\/");
    let safe_i18n_js = FOCUS_I18N_JS.replace("</", "<\\/");
    let filters_json = serde_json::to_string(&focus_filters_json_value(filters))
        .unwrap_or_else(|_| "{}".to_string())
        .replace("</", "<\\/");
    let (primary_lang, steam_lang) = (
        db::get_primary_language(),
        db::get_steam_language_and_country().0,
    );
    let tag_display_map_json = serde_json::to_string(&steam_api::translate_tags_for_display(
        &filters.launcher_blocked_tags,
        steam_lang,
    ))
    .unwrap_or_else(|_| "{}".to_string())
    .replace("</", "<\\/");
    let ac_active_js = if db::try_get_conn().is_some() && crate::engine::get_anti_cheat_state().is_active {
        "true"
    } else {
        "false"
    };
    let primary_lang_json = serde_json::to_string(&primary_lang)
        .unwrap_or_else(|_| "\"pt-BR\"".to_string())
        .replace("</", "<\\/");

    let runtime_js = format!(
        r#"(function() {{
  if (window.__chronosProxyRuntime) return;
  window.__chronosProxyRuntime = true;
  try {{
    {safe_core_js}
    {safe_i18n_js}
    {safe_panel_js}
    var core = window.ChronosFocusCore;
    // The page pill was replaced by the desktop pill (desktop_pill.rs).
    var hudFactory = null;
    if (!core) return;
    var host = (window.location.hostname || '').toLowerCase();
    var currentFilters = {filters_json};
    var currentTagDisplayMap = {tag_display_map_json};
    var currentPrimaryLanguage = {primary_lang_json};
    if (window.ChronosI18n) window.ChronosI18n.setLang(currentPrimaryLanguage);
    var currentAntiCheatActive = {ac_active_js};
    var sseConnected = false;
    var styleId = 'chronos-focus-css';
    var hud = null;
    function ensureStyle() {{
      var el = document.getElementById(styleId);
      if (!el) {{
        el = document.createElement('style');
        el.id = styleId;
        el.setAttribute('nonce', '{nonce}');
        (document.head || document.documentElement).appendChild(el);
      }}
      return el;
    }}
    function launcherFilterOpts() {{
      return {{
        document: document,
        location: window.location,
        url: window.location.href,
        host: host,
        tagDisplayMap: currentTagDisplayMap,
        primaryLanguage: currentPrimaryLanguage,
        resolveItems: function(items, done, metaOpts) {{
          fetch('/__chronos_api__/launchers/resolve', {{
            method: 'POST',
            headers: {{ 'Content-Type': 'application/json' }},
            body: JSON.stringify({{ items: items }}),
            cache: 'no-store',
            credentials: 'omit',
            keepalive: Boolean(metaOpts && metaOpts.keepalive)
          }})
            .then(function(r) {{ return r.ok ? r.json() : {{ success: false, results: [] }}; }})
            .then(function(d) {{ done(d); }})
            .catch(function() {{ done({{ success: false, results: [] }}); }});
        }},
        onBlockPage: function(info) {{
          var target = '/__chronos_api__/launchers/blocked?site=' +
            encodeURIComponent((info && info.title) || document.title || host) +
            '&reason=' + encodeURIComponent((info && info.reason) || 'Filtro de launcher ativo') +
            '&url=' + encodeURIComponent(window.location.href);
          window.location.replace(target);
        }}
      }};
    }}
    function applyAll(nextFilters, nextTagMap, nextLang, nextAntiCheatActive) {{
      currentFilters = core.normalizeFilters(nextFilters || currentFilters);
      if (nextTagMap && typeof nextTagMap === 'object') currentTagDisplayMap = nextTagMap;
      if (typeof nextLang === 'string' && nextLang) currentPrimaryLanguage = nextLang;
      if (typeof nextAntiCheatActive === 'boolean') currentAntiCheatActive = nextAntiCheatActive;
      var curPath = window.location.pathname || '/';
      core.syncHtmlAttributes(currentFilters, host, curPath, document.documentElement);
      var redirectUrl = core.getRedirectTarget(currentFilters, host, curPath, window.location.origin);
      if (redirectUrl && redirectUrl !== window.location.href) {{
        window.location.replace(redirectUrl);
        return;
      }}
      var css = core.buildFocusCss(currentFilters, host, curPath);
      var st = ensureStyle();
      if (st.textContent !== css) st.textContent = css;
      if (typeof core.pauseBlockedMedia === 'function') {{
        core.pauseBlockedMedia(currentFilters, host, curPath, document);
      }}
      if (window.ChronosLauncherDomFilter) {{
        window.ChronosLauncherDomFilter.apply(currentFilters, launcherFilterOpts());
      }}
      if (window.ChronosYoutubeTypeFilter) {{
        window.ChronosYoutubeTypeFilter.apply(currentFilters, {{
          document: document,
          location: window.location,
          classifyItems: function(items, done) {{
            fetch('/__chronos_api__/youtube/classify', {{
              method: 'POST',
              headers: {{ 'Content-Type': 'application/json' }},
              body: JSON.stringify({{ items: items }}),
              cache: 'no-store',
              credentials: 'omit'
            }})
              .then(function(r) {{ return r.ok ? r.json() : {{ success: false, results: [] }}; }})
              .then(function(d) {{ done(d); }})
              .catch(function() {{ done({{ success: false, results: [] }}); }});
          }},
          skipShort: function() {{
            var b = document.querySelector('#navigation-button-down button');
            if (b) {{ b.click(); return; }}
            document.dispatchEvent(new KeyboardEvent('keydown', {{ key: 'ArrowDown', code: 'ArrowDown', keyCode: 40, bubbles: true }}));
          }}
        }});
      }}
      if (hud) hud.syncFilters(currentFilters, currentTagDisplayMap, currentPrimaryLanguage, currentAntiCheatActive);
    }}
    applyAll(currentFilters, currentTagDisplayMap, currentPrimaryLanguage, currentAntiCheatActive);

    if (hudFactory) {{
      hud = hudFactory.create({{
        source: 'proxy',
        nonce: '{nonce}',
        antiCheatActive: currentAntiCheatActive,
        getAntiCheatActive: function() {{ return currentAntiCheatActive; }},
        getHost: function() {{ return (window.location.hostname || '').toLowerCase(); }},
        getInitialFilters: function() {{ return currentFilters; }},
        getTagDisplayMap: function() {{ return currentTagDisplayMap; }},
        getPrimaryLanguage: function() {{ return currentPrimaryLanguage; }},
        onApplyFilters: function(f) {{ applyAll(f, currentTagDisplayMap, currentPrimaryLanguage, currentAntiCheatActive); }},
        onSaveFilters: function(nextFilters, done) {{
          fetch('/__chronos_api__/focus-filters', {{
            method: 'POST',
            headers: {{ 'Content-Type': 'application/json' }},
            body: JSON.stringify(nextFilters),
            cache: 'no-store',
            credentials: 'omit'
          }})
            .then(function(r) {{ return r.json().catch(function() {{ return null; }}); }})
            .then(function(d) {{
              if (d && typeof d.antiCheatActive === 'boolean') {{
                currentAntiCheatActive = d.antiCheatActive;
              }} else if (d && d.antiCheatLocked) {{
                currentAntiCheatActive = true;
              }}
              if (d && d.success && d.focusFilters) {{
                done({{
                  success: true,
                  antiCheatActive: currentAntiCheatActive,
                  filters: d.focusFilters,
                  tagDisplayMap: d.tagDisplayMap || null,
                  primaryLanguage: d.primaryLanguage || null
                }});
              }} else {{
                done({{
                  success: false,
                  antiCheatActive: currentAntiCheatActive,
                  antiCheatLocked: Boolean(d && d.antiCheatLocked),
                  message: (d && d.message) || 'Falha ao salvar filtros',
                  filters: (d && d.focusFilters) || null,
                  tagDisplayMap: (d && d.tagDisplayMap) || null,
                  primaryLanguage: (d && d.primaryLanguage) || null
                }});
              }}
            }})
            .catch(function() {{
              done({{ success: false }});
            }});
        }},
        onRequestStatus: function(done) {{
          fetch('/__chronos_api__/status', {{ cache: 'no-store', credentials: 'omit' }})
            .then(function(r) {{ return r.ok ? r.json() : null; }})
            .then(function(d) {{
              if (!d) {{
                done(null);
                return;
              }}
              if (d.tagDisplayMap) currentTagDisplayMap = d.tagDisplayMap;
              if (d.primaryLanguage) currentPrimaryLanguage = d.primaryLanguage;
              done({{
                isConnected: true,
                antiCheatActive: Boolean(d.antiCheatActive),
                focusFilters: d.focusFilters,
                tagDisplayMap: d.tagDisplayMap || currentTagDisplayMap,
                primaryLanguage: d.primaryLanguage || currentPrimaryLanguage,
                sites: d.sites
              }});
            }})
            .catch(function() {{
              done(null);
            }});
        }},
        onFetchPopularTags: function(done) {{
          fetch('/__chronos_api__/launchers/tags', {{ cache: 'no-store', credentials: 'omit' }})
            .then(function(r) {{ return r.ok ? r.json() : null; }})
            .then(function(d) {{ done(d); }})
            .catch(function() {{ done(null); }});
        }},
        onSearchLauncherAutocomplete: function(kind, query, done) {{
          var url = '/__chronos_api__/launchers/autocomplete?kind=' +
            encodeURIComponent(kind || 'tag') +
            '&q=' + encodeURIComponent(query || '');
          fetch(url, {{ cache: 'no-store', credentials: 'omit' }})
            .then(function(r) {{ return r.ok ? r.json() : null; }})
            .then(function(d) {{ done(d); }})
            .catch(function() {{ done(null); }});
        }}
      }});
    }}

    function pollFilters() {{
      if (document.hidden) return;
      if (hud && (hud.isSaving() || Date.now() < hud.getSuppressPollUntil())) return;
      fetch('/__chronos_api__/focus-filters', {{ cache: 'no-store', credentials: 'omit' }})
        .then(function(r) {{ return r.ok ? r.json() : null; }})
        .then(function(d) {{
          if (!d || (!d.focusFilters && typeof d.antiCheatActive !== 'boolean')) return;
          if (hud && (hud.isSaving() || Date.now() < hud.getSuppressPollUntil())) return;
          applyAll(d.focusFilters || currentFilters, d.tagDisplayMap, d.primaryLanguage, d.antiCheatActive);
        }})
        .catch(function() {{}});
      if (hud) hud.pollIfPanelOpen();
    }}
    function startSse() {{
      if (typeof EventSource === 'undefined') return;
      try {{
        var es = new EventSource('/__chronos_api__/events');
        es.onopen = function() {{ sseConnected = true; }};
        es.addEventListener('chronos_update', function(ev) {{
          try {{
            var d = JSON.parse(ev.data || '{{}}');
            if (!d || (!d.focusFilters && typeof d.antiCheatActive !== 'boolean')) return;
            if (hud && (hud.isSaving() || Date.now() < hud.getSuppressPollUntil())) return;
            applyAll(d.focusFilters || currentFilters, d.tagDisplayMap, d.primaryLanguage, d.antiCheatActive);
            if (hud) hud.pollIfPanelOpen();
          }} catch (_) {{}}
        }});
        es.onerror = function() {{ sseConnected = false; }};
      }} catch (_) {{ sseConnected = false; }}
    }}
    startSse();
    function sendHeartbeat() {{
      if (document.hidden) return;
      fetch('/__chronos_api__/heartbeat', {{
        method: 'POST',
        headers: {{ 'Content-Type': 'application/json' }},
        body: JSON.stringify({{ url: window.location.href, title: document.title || '' }}),
        keepalive: true
      }}).then(function(r) {{ return r.ok ? r.json() : null; }})
        .then(function(d) {{
          if (!d) return;
          if (d.blocked && d.blockedUrl) {{
            window.location.replace(d.blockedUrl);
            return;
          }}
          if (d.requiresBreath && d.breathUrl) {{
            window.location.replace(d.breathUrl);
            return;
          }}
          if (hud) {{
            hud.updateRule(d.matched && d.rule ? d.rule : null);
          }}
        }})
        .catch(function() {{}});
    }}
    var origPush = history.pushState;
    history.pushState = function() {{
      var res = origPush.apply(this, arguments);
      setTimeout(function() {{ applyAll(currentFilters); sendHeartbeat(); }}, 40);
      return res;
    }};
    var origReplace = history.replaceState;
    history.replaceState = function() {{
      var res = origReplace.apply(this, arguments);
      setTimeout(function() {{ applyAll(currentFilters); sendHeartbeat(); }}, 40);
      return res;
    }};
    window.addEventListener('popstate', function() {{ setTimeout(function() {{ applyAll(currentFilters); sendHeartbeat(); }}, 40); }}, true);
    window.addEventListener('yt-navigate-finish', function() {{ setTimeout(function() {{ applyAll(currentFilters); sendHeartbeat(); }}, 50); }}, true);
    var rafPending = false;
    var observer = new MutationObserver(function() {{
      if (rafPending) return;
      rafPending = true;
      requestAnimationFrame(function() {{
        rafPending = false;
        core.syncHtmlAttributes(currentFilters, host, window.location.pathname || '/', document.documentElement);
        if (typeof core.pauseBlockedMedia === 'function') {{
          core.pauseBlockedMedia(currentFilters, host, window.location.pathname || '/', document);
        }}
        if (window.ChronosLauncherDomFilter) {{
          window.ChronosLauncherDomFilter.apply(currentFilters, launcherFilterOpts());
        }}
        if (hud) hud.ensureMounted();
      }});
    }});
    if (document.documentElement) {{
      observer.observe(document.documentElement, {{ childList: true, subtree: true }});
    }}
    if (document.readyState === 'loading') {{
      document.addEventListener('DOMContentLoaded', function() {{
        if (window.ChronosLauncherDomFilter) {{
          window.ChronosLauncherDomFilter.apply(currentFilters, launcherFilterOpts());
        }}
        if (hud) hud.ensureMounted();
        sendHeartbeat();
      }}, {{ once: true }});
    }} else {{
      if (window.ChronosLauncherDomFilter) {{
        window.ChronosLauncherDomFilter.apply(currentFilters, launcherFilterOpts());
      }}
      if (hud) hud.ensureMounted();
      sendHeartbeat();
    }}
    setInterval(function() {{
      if (!sseConnected) pollFilters();
    }}, 2500);
    setInterval(pollFilters, 8000);
    setInterval(function() {{
      sendHeartbeat();
      if (!document.hidden) {{
        if (typeof core.pauseBlockedMedia === 'function') {{
          core.pauseBlockedMedia(currentFilters, host, window.location.pathname || '/', document);
        }}
        if (window.ChronosLauncherDomFilter) {{
          window.ChronosLauncherDomFilter.apply(currentFilters, launcherFilterOpts());
        }}
      }}
    }}, 1500);
  }} catch (_) {{}}
}})();"#,
    );

    let injection = format!(
        "<style id=\"chronos-focus-css\" nonce=\"{nonce}\">{initial_css}</style><script nonce=\"{nonce}\">{runtime_js}</script>"
    );

    if let Some(pos) = find_head_close_pos(html) {
        let mut out = String::with_capacity(html.len() + injection.len());
        out.push_str(&html[..pos]);
        out.push_str(&injection);
        out.push_str(&html[pos..]);
        out
    } else {
        format!("{injection}{html}")
    }
}

fn find_head_close_pos(html: &str) -> Option<usize> {
    let lower = html.to_ascii_lowercase();
    let mut search_from = 0;
    while let Some(idx) = lower[search_from..].find("<head") {
        let start = search_from + idx;
        let after = start + 5;
        let next_byte = lower.as_bytes().get(after).copied();
        if matches!(next_byte, Some(b'>') | Some(b' ') | Some(b'\t') | Some(b'\r') | Some(b'\n')) {
            if let Some(gt_rel) = lower[after..].find('>') {
                return Some(after + gt_rel + 1);
            }
        }
        search_from = after;
    }
    None
}

pub(crate) struct ParsedHttpHead {
    pub(crate) method_or_status: String,
    pub(crate) target_or_reason: String,
    pub(crate) is_request: bool,
    pub(crate) status_code: u16,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body_start: Vec<u8>,
}

pub(crate) async fn read_http_head<R: AsyncRead + Unpin>(stream: &mut R) -> Result<Option<ParsedHttpHead>, String> {
    let mut buf = Vec::with_capacity(4096);
    let mut temp = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = find_double_crlf(&buf) {
            break pos;
        }
        if buf.len() > 64 * 1024 {
            return Err("HTTP header too large".to_string());
        }
        let n = stream.read(&mut temp).await.map_err(|e| e.to_string())?;
        if n == 0 {
            if buf.is_empty() {
                return Ok(None);
            }
            return Err("Unexpected EOF before header end".to_string());
        }
        buf.extend_from_slice(&temp[..n]);
    };

    let head_bytes = &buf[..header_end];
    let body_start = buf[header_end..].to_vec();
    let mut headers_arr = [httparse::EMPTY_HEADER; 128];

    // Distinguish request vs response lines cleanly.
    if head_bytes.starts_with(b"HTTP/") {
        let mut res = httparse::Response::new(&mut headers_arr);
        match res.parse(head_bytes) {
            Ok(httparse::Status::Complete(_)) => {
                let headers = res
                    .headers
                    .iter()
                    .map(|h| (h.name.to_string(), String::from_utf8_lossy(h.value).to_string()))
                    .collect();
                Ok(Some(ParsedHttpHead {
                    method_or_status: format!("HTTP/1.{}", res.version.unwrap_or(1)),
                    target_or_reason: res.reason.unwrap_or("").to_string(),
                    is_request: false,
                    status_code: res.code.unwrap_or(200),
                    headers,
                    body_start,
                }))
            }
            _ => Err("Invalid HTTP response head".to_string()),
        }
    } else {
        let mut req = httparse::Request::new(&mut headers_arr);
        match req.parse(head_bytes) {
            Ok(httparse::Status::Complete(_)) => {
                let headers = req
                    .headers
                    .iter()
                    .map(|h| (h.name.to_string(), String::from_utf8_lossy(h.value).to_string()))
                    .collect();
                Ok(Some(ParsedHttpHead {
                    method_or_status: req.method.unwrap_or("GET").to_string(),
                    target_or_reason: req.path.unwrap_or("/").to_string(),
                    is_request: true,
                    status_code: 0,
                    headers,
                    body_start,
                }))
            }
            _ => Err("Invalid HTTP request head".to_string()),
        }
    }
}

fn find_double_crlf(data: &[u8]) -> Option<usize> {
    data.windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|i| i + 4)
}

pub(crate) fn get_header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

pub(crate) async fn read_body_bytes<R: AsyncRead + Unpin>(
    stream: &mut R,
    initial: &[u8],
    headers: &[(String, String)],
    allow_eof: bool,
    max_bytes: usize,
) -> Result<(Vec<u8>, Vec<u8>), String> {
    let is_chunked = get_header(headers, "transfer-encoding")
        .map(|v| v.to_ascii_lowercase().contains("chunked"))
        .unwrap_or(false);
    let content_len: Option<usize> = get_header(headers, "content-length")
        .and_then(|v| v.trim().parse::<usize>().ok());

    if is_chunked {
        return read_chunked_body(stream, initial, max_bytes).await;
    }

    if let Some(len) = content_len {
        if len > max_bytes {
            return Err("Body exceeds cap".to_string());
        }
        let mut out = Vec::with_capacity(len);
        let take = std::cmp::min(len, initial.len());
        out.extend_from_slice(&initial[..take]);
        let leftover = initial[take..].to_vec();
        while out.len() < len {
            let mut chunk = vec![0u8; std::cmp::min(16384, len - out.len())];
            let n = stream.read(&mut chunk).await.map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            out.extend_from_slice(&chunk[..n]);
        }
        return Ok((out, leftover));
    }

    if !allow_eof {
        return Ok((Vec::new(), initial.to_vec()));
    }

    let mut out = Vec::new();
    out.extend_from_slice(initial);
    let mut temp = [0u8; 8192];
    loop {
        let n = match stream.read(&mut temp).await {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e.to_string()),
        };
        if out.len() + n > max_bytes {
            return Err("EOF body exceeds cap".to_string());
        }
        out.extend_from_slice(&temp[..n]);
    }
    Ok((out, Vec::new()))
}

async fn read_chunked_body<R: AsyncRead + Unpin>(
    stream: &mut R,
    initial: &[u8],
    max_bytes: usize,
) -> Result<(Vec<u8>, Vec<u8>), String> {
    let mut raw = initial.to_vec();
    let mut out = Vec::new();
    let mut temp = [0u8; 8192];

    loop {
        let crlf_pos = loop {
            if let Some(pos) = raw.windows(2).position(|w| w == b"\r\n") {
                break pos;
            }
            let n = stream.read(&mut temp).await.map_err(|e| e.to_string())?;
            if n == 0 {
                return Err("EOF reading chunk size".to_string());
            }
            raw.extend_from_slice(&temp[..n]);
        };

        let size_line = String::from_utf8_lossy(&raw[..crlf_pos]).to_string();
        raw.drain(..crlf_pos + 2);
        let hex_part = size_line.split(';').next().unwrap_or("0").trim();
        let chunk_len = usize::from_str_radix(hex_part, 16)
            .map_err(|_| format!("Invalid chunk hex size: {hex_part}"))?;

        if chunk_len == 0 {
            // Drain trailer CRLF.
            while raw.len() < 2 {
                let n = stream.read(&mut temp).await.map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&temp[..n]);
            }
            if raw.starts_with(b"\r\n") {
                raw.drain(..2);
            }
            break;
        }

        if out.len() + chunk_len > max_bytes {
            return Err("Chunked body exceeds cap".to_string());
        }
        while raw.len() < chunk_len + 2 {
            let n = stream.read(&mut temp).await.map_err(|e| e.to_string())?;
            if n == 0 {
                return Err("EOF inside chunk data".to_string());
            }
            raw.extend_from_slice(&temp[..n]);
        }
        out.extend_from_slice(&raw[..chunk_len]);
        raw.drain(..chunk_len + 2);
    }

    Ok((out, raw))
}

fn is_navigation_document_request(headers: &[(String, String)]) -> bool {
    if get_header(headers, "x-requested-with")
        .is_some_and(|v| v.eq_ignore_ascii_case("xmlhttprequest"))
    {
        return false;
    }
    if let Some(dest) = get_header(headers, "sec-fetch-dest") {
        if dest.eq_ignore_ascii_case("document") {
            return true;
        }
        if !dest.eq_ignore_ascii_case("iframe") {
            return false;
        }
    }
    get_header(headers, "accept")
        .map(|a| a.to_ascii_lowercase().contains("text/html"))
        .unwrap_or(false)
}

pub(crate) fn update_active_tab_from_proxy(url: &str, title: &str) {
    let clean_url = url.trim();
    if clean_url.is_empty() || clean_url.contains(&crate::profile::api_host()) {
        return;
    }
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;

    // Preserve a fresher browser-extension heartbeat (< 1500ms old) if one already exists.
    if let Ok(existing) = std::fs::read_to_string("/tmp/chronos_active_tab.json") {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&existing) {
            let ts = v.get("timestamp_ms").and_then(|t| t.as_i64()).unwrap_or(0);
            let source = v.get("source").and_then(|s| s.as_str()).unwrap_or("extension");
            if source != "proxy" && (now_ms - ts).abs() < 1500 {
                return;
            }
        }
    }

    crate::local_api::record_focused_browser_tab(clean_url, title, "proxy");
}

pub(crate) fn urlencoding_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub(crate) async fn send_simple_response<W: AsyncWrite + Unpin>(
    stream: &mut W,
    status: &str,
    content_type: &str,
    extra_headers: &[(&str, &str)],
    body: &[u8],
) -> Result<(), String> {
    let mut head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nCache-Control: no-store\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (k, v) in extra_headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("Connection: close\r\n\r\n");
    stream
        .write_all(head.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    if !body.is_empty() {
        stream.write_all(body).await.map_err(|e| e.to_string())?;
    }
    stream.flush().await.map_err(|e| e.to_string())?;
    Ok(())
}

async fn connect_upstream_tls(
    state: &ProxyState,
    host: &str,
    port: u16,
) -> Result<tokio_rustls::client::TlsStream<TcpStream>, String> {
    let upstream_addr = state.resolve_upstream_addr(host, port);
    let tcp_up = tokio::time::timeout(
        std::time::Duration::from_secs(12),
        TcpStream::connect(&upstream_addr),
    )
    .await
    .map_err(|_| format!("Upstream connect timeout ({upstream_addr})"))?
    .map_err(|e| format!("Upstream connect failed ({upstream_addr}): {e}"))?;

    let server_name =
        ServerName::try_from(host.to_string()).map_err(|_| format!("Invalid SNI host: {host}"))?;
    tokio::time::timeout(
        std::time::Duration::from_secs(12),
        state.upstream_tls.connect(server_name, tcp_up),
    )
    .await
    .map_err(|_| format!("Upstream TLS handshake timeout ({host})"))?
    .map_err(|e| format!("Upstream TLS handshake failed ({host}): {e}"))
}

enum LazyUpstream<U> {
    Connected(U),
    LazyHttps {
        state: Arc<ProxyState>,
        host: String,
        port: u16,
    },
    None,
}

async fn send_bad_gateway<W: AsyncWrite + Unpin>(client: &mut W, detail: &str) {
    let msg = format!("502 Bad Gateway: {detail}\n");
    let _ = send_simple_response(
        client,
        "502 Bad Gateway",
        "text/plain; charset=utf-8",
        &[],
        msg.as_bytes(),
    )
    .await;
}

fn is_always_passthrough_host(host: &str) -> bool {
    let clean = normalize_proxy_host(host);
    ALWAYS_PASSTHROUGH_SUFFIXES
        .iter()
        .any(|s| host_matches_suffix(&clean, s))
        || clean.starts_with("ocsp.")
        || clean.starts_with("crl.")
}

async fn wait_until_host_should_intercept(
    state: &ProxyState,
    host: &str,
    mut rx: tokio::sync::broadcast::Receiver<i64>,
    mut last_rev: i64,
) {
    // Re-check immediately in case state changed while establishing the passthrough TCP connection.
    {
        let filters = db::get_focus_filters();
        let rules = engine::get_all_site_rules_status();
        let bypass_guard = state.pinned_bypass.read();
        if should_intercept_host(host, &filters, &rules, &bypass_guard) {
            return;
        }
    }

    loop {
        let check_now = match tokio::time::timeout(
            std::time::Duration::from_millis(350),
            rx.recv(),
        )
        .await
        {
            Ok(Ok(_)) | Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => true,
            Ok(Err(tokio::sync::broadcast::error::RecvError::Closed)) => {
                tokio::time::sleep(std::time::Duration::from_millis(350)).await;
                let rev = db::get_state_revision();
                if rev != last_rev {
                    last_rev = rev;
                    true
                } else {
                    false
                }
            }
            Err(_) => {
                let rev = db::get_state_revision();
                if rev != last_rev {
                    last_rev = rev;
                    true
                } else {
                    false
                }
            }
        };

        if check_now {
            last_rev = db::get_state_revision();
            let filters = db::get_focus_filters();
            let rules = engine::get_all_site_rules_status();
            let bypass_guard = state.pinned_bypass.read();
            if should_intercept_host(host, &filters, &rules, &bypass_guard) {
                return;
            }
        }
    }
}

/// Splices a passthrough CONNECT tunnel until EOF or until a state/filter change
/// requires TLS interception for `host` (e.g. re-enabling the Steam/launcher filter).
async fn splice_passthrough_until_intercepted(
    mut client: TcpStream,
    mut upstream: TcpStream,
    state: Arc<ProxyState>,
    host: String,
    port: u16,
) {
    if port != 443 || is_always_passthrough_host(&host) {
        let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
        return;
    }
    let rx = crate::local_api::subscribe_state_events();
    let last_rev = db::get_state_revision();
    let done = Arc::new(tokio::sync::Notify::new());
    let done_copy = Arc::clone(&done);
    let mut copy_task = tokio::spawn(async move {
        let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
        done_copy.notify_one();
    });
    let done_watch = Arc::clone(&done);
    let mut watch_task = tokio::spawn(async move {
        wait_until_host_should_intercept(&state, &host, rx, last_rev).await;
        done_watch.notify_one();
    });
    done.notified().await;
    copy_task.abort();
    watch_task.abort();
    let _ = (&mut copy_task).await;
    let _ = (&mut watch_task).await;
}

async fn handle_client(mut client: TcpStream, state: Arc<ProxyState>) -> Result<(), String> {
    let Some(req) = read_http_head(&mut client).await? else {
        return Ok(());
    };
    if !req.is_request {
        return Ok(());
    }

    if req.method_or_status.eq_ignore_ascii_case("CONNECT") {
        let (host, port) = parse_host_port(&req.target_or_reason, 443);
        let upstream_addr = state.resolve_upstream_addr(&host, port);

        let filters = db::get_focus_filters();
        let (rules, _) = state.refresh_policy();
        let intercept = {
            let bypass_guard = state.pinned_bypass.read();
            port == 443 && should_intercept_host(&host, &filters, &rules, &bypass_guard)
        };

        if !intercept {
            let Ok(Ok(upstream)) = tokio::time::timeout(
                std::time::Duration::from_secs(12),
                TcpStream::connect(&upstream_addr),
            )
            .await
            else {
                send_bad_gateway(&mut client, &format!("Passthrough unreachable: {upstream_addr}")).await;
                return Ok(());
            };
            client
                .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await
                .map_err(|e| e.to_string())?;
            client.flush().await.map_err(|e| e.to_string())?;
            splice_passthrough_until_intercepted(client, upstream, state, host, port).await;
            return Ok(());
        }

        client
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .await
            .map_err(|e| e.to_string())?;
        client.flush().await.map_err(|e| e.to_string())?;

        let server_cfg = state.ca.server_config_for_host(&host)?;
        let acceptor = TlsAcceptor::from(server_cfg);
        let client_tls = match acceptor.accept(client).await {
            Ok(s) => s,
            Err(err) => {
                // If an unexpected non-filtered site rejects our CA (e.g. pinning), auto-bypass it cleanly.
                // Never poison core distraction, launcher store, adult, or active site-rule hosts.
                let clean_host = normalize_proxy_host(&host);
                if !clean_host.is_empty() && !is_never_pinned_bypass_for(&clean_host, &rules) {
                    state.pinned_bypass.write().insert(clean_host.clone());
                }
                let log_host = if clean_host.is_empty() { host.as_str() } else { clean_host.as_str() };
                return Err(format!("Client TLS handshake failed for {log_host}: {err}"));
            }
        };

        let upstream = LazyUpstream::LazyHttps {
            state: Arc::clone(&state),
            host: host.clone(),
            port,
        };
        return proxy_http_loop_lazy(client_tls, upstream, &host, "https", true, &state).await;
    }

    // Plain HTTP proxy request (e.g. GET http://example.com/... or HEAD https://github.com/...)
    let (is_https, host, port, origin_path) =
        parse_plain_proxy_target(&req.target_or_reason, &req.headers);

    if is_https {
        let mut upstream = match connect_upstream_tls(&state, &host, port).await {
            Ok(u) => u,
            Err(err) => {
                send_bad_gateway(&mut client, &err).await;
                return Ok(());
            }
        };
        if let Err(err) = process_single_http_exchange_conn(
            &mut client,
            &mut upstream,
            req,
            &host,
            "https",
            &origin_path,
            &state,
        )
        .await
        {
            send_bad_gateway(&mut client, &err).await;
        }
        return Ok(());
    }

    let upstream_addr = state.resolve_upstream_addr(&host, port);
    let mut upstream = match tokio::time::timeout(
        std::time::Duration::from_secs(12),
        TcpStream::connect(&upstream_addr),
    )
    .await
    {
        Ok(Ok(u)) => u,
        Ok(Err(e)) => {
            send_bad_gateway(&mut client, &format!("Plain HTTP connect failed ({upstream_addr}): {e}")).await;
            return Ok(());
        }
        Err(_) => {
            send_bad_gateway(&mut client, &format!("Plain HTTP connect timeout ({upstream_addr})")).await;
            return Ok(());
        }
    };

    if let Err(err) = process_single_http_exchange_conn(
        &mut client,
        &mut upstream,
        req,
        &host,
        "http",
        &origin_path,
        &state,
    )
    .await
    {
        send_bad_gateway(&mut client, &err).await;
    }
    Ok(())
}

fn parse_plain_proxy_target(
    full_target: &str,
    headers: &[(String, String)],
) -> (bool, String, u16, String) {
    let split_abs = |rest: &str, default_port: u16| -> (String, u16, String) {
        let (hp, p) = match rest.find('/') {
            Some(idx) => (&rest[..idx], &rest[idx..]),
            None => (rest, "/"),
        };
        let (h, po) = parse_host_port(hp, default_port);
        (h, po, p.to_string())
    };
    if full_target.len() >= 8 && full_target[..8].eq_ignore_ascii_case("https://") {
        let (h, po, p) = split_abs(&full_target[8..], 443);
        (true, h, po, p)
    } else if full_target.len() >= 7 && full_target[..7].eq_ignore_ascii_case("http://") {
        let (h, po, p) = split_abs(&full_target[7..], 80);
        (false, h, po, p)
    } else {
        let host_hdr = get_header(headers, "host").unwrap_or("127.0.0.1");
        let (h, po) = parse_host_port(host_hdr, 80);
        (false, h, po, full_target.to_string())
    }
}

fn parse_host_port(authority: &str, default_port: u16) -> (String, u16) {
    let clean = authority.trim();
    if let Some((h, p)) = clean.rsplit_once(':') {
        if let Ok(port) = p.parse::<u16>() {
            return (h.trim_matches(['[', ']']).to_string(), port);
        }
    }
    (clean.trim_matches(['[', ']']).to_string(), default_port)
}

async fn proxy_http_loop_lazy<C>(
    mut client: C,
    mut upstream: LazyUpstream<tokio_rustls::client::TlsStream<TcpStream>>,
    host: &str,
    scheme: &str,
    _close_after: bool,
    state: &ProxyState,
) -> Result<(), String>
where
    C: AsyncRead + AsyncWrite + Unpin,
{
    loop {
        let Some(req) = read_http_head(&mut client).await? else {
            let _ = client.shutdown().await;
            return Ok(());
        };
        if !req.is_request {
            let _ = client.shutdown().await;
            return Ok(());
        }
        let path = req.target_or_reason.clone();
        let req_body = read_client_request_body(&mut client, &req).await?;

        if let Some(keep) =
            try_handle_local_or_block_exchange(&mut client, &req, &req_body, host, scheme, &path, state)
                .await?
        {
            if !keep {
                let _ = client.shutdown().await;
                return Ok(());
            }
            continue;
        }

        // Abre upstream apenas quando a requisição precisa ser encaminhada ao servidor de origem.
        let mut up_tls = match std::mem::replace(&mut upstream, LazyUpstream::None) {
            LazyUpstream::Connected(s) => s,
            LazyUpstream::LazyHttps {
                state,
                host: up_host,
                port,
            } => match connect_upstream_tls(&state, &up_host, port).await {
                Ok(s) => s,
                Err(err) => {
                    send_bad_gateway(&mut client, &err).await;
                    let _ = client.shutdown().await;
                    return Ok(());
                }
            },
            LazyUpstream::None => {
                send_bad_gateway(&mut client, "Upstream session closed").await;
                let _ = client.shutdown().await;
                return Ok(());
            }
        };

        let result = forward_http_exchange_on_stream(
            &mut client,
            &mut up_tls,
            req,
            req_body,
            host,
            &path,
        )
        .await;

        match result {
            Ok(false) => {
                let _ = client.shutdown().await;
                let _ = up_tls.shutdown().await;
                return Ok(());
            }
            Ok(true) => {
                upstream = LazyUpstream::Connected(up_tls);
            }
            Err(err) => {
                send_bad_gateway(&mut client, &err).await;
                let _ = client.shutdown().await;
                let _ = up_tls.shutdown().await;
                return Ok(());
            }
        }
    }
}

async fn process_single_http_exchange_conn<C, U>(
    client: &mut C,
    upstream: &mut U,
    req: ParsedHttpHead,
    host: &str,
    scheme: &str,
    origin_path: &str,
    state: &ProxyState,
) -> Result<(), String>
where
    C: AsyncRead + AsyncWrite + Unpin,
    U: AsyncRead + AsyncWrite + Unpin,
{
    let req_body = read_client_request_body(client, &req).await?;
    if let Some(_keep) =
        try_handle_local_or_block_exchange(client, &req, &req_body, host, scheme, origin_path, state)
            .await?
    {
        return Ok(());
    }
    forward_http_exchange_on_stream(client, upstream, req, req_body, host, origin_path).await?;
    Ok(())
}

/// Extracts `(app_id, title_hint, url_tags)` when `origin_path` on `host` points to a single
/// game's store/community/guide/discussion/artwork/agecheck page, tag hub, or search query.
#[cfg(test)]
pub(crate) fn extract_single_game_hint_from_url(
    host: &str,
    origin_path: &str,
) -> Option<(Option<i64>, String, Vec<String>)> {
    let clean_host = host.trim().to_ascii_lowercase();
    let is_launcher_host = LAUNCHER_STORE_DOMAINS
        .iter()
        .any(|s| host_matches_suffix(&clean_host, s));
    if !is_launcher_host {
        return None;
    }

    steam_api::extract_launcher_url_hint(&clean_host, origin_path)
        .map(|(app_id, title_hint, url_tags, _is_search)| (app_id, title_hint, url_tags))
}

async fn check_launcher_page_block(
    host: &str,
    origin_path: &str,
    filters: &db::FocusFilters,
) -> Option<(String, String)> {
    if !filters.launcher_filter_enabled
        || (filters.launcher_blocked_tags.is_empty() && filters.launcher_blocked_names.is_empty())
    {
        return None;
    }
    let clean_host = host.trim().to_ascii_lowercase();
    if !LAUNCHER_STORE_DOMAINS
        .iter()
        .any(|s| host_matches_suffix(&clean_host, s))
    {
        return None;
    }
    let (app_id, title_hint, mut url_tags, is_search) =
        steam_api::extract_launcher_url_hint(&clean_host, origin_path)?;

    if is_search && !title_hint.is_empty() && !steam_api::is_generic_storefront_title(&title_hint) {
        url_tags.push(title_hint.clone());
    }

    if let Some((kind, term)) =
        steam_api::match_game_against_filters(&title_hint, &url_tags, None, filters)
    {
        let display = if !title_hint.is_empty() {
            title_hint
        } else if !url_tags.is_empty() {
            url_tags[0].clone()
        } else {
            host.to_string()
        };
        let reason = if kind == "NOME" {
            format!("Bloqueado pelo filtro de nome \"{term}\"")
        } else {
            let (_, steam_lang) = db::get_steam_language_and_country();
            let disp = steam_api::display_name_for_canonical_tag(&term, steam_lang);
            format!("Bloqueado pela tag \"{disp}\"")
        };
        return Some((display, reason));
    }

    // For search queries (?term=...), avoid false-blocking unrelated searches via #1 storesearch hit;
    // cards inside search results are still filtered individually via DOM + /api/launchers/resolve.
    if app_id.is_none() && (is_search || title_hint.is_empty() || steam_api::is_generic_storefront_title(&title_hint)) {
        return None;
    }

    let resolution = match tokio::time::timeout(
        std::time::Duration::from_millis(4500),
        steam_api::resolve_game_metadata_with_status_async(app_id, &title_hint),
    )
    .await
    {
        Ok(res) => res,
        Err(_) => steam_api::MetadataResolution {
            metadata: None,
            transient_error: true,
        },
    };
    let decision = steam_api::decide_app_block(
        &title_hint,
        &url_tags,
        &resolution,
        filters,
        "Steam API",
    );
    if decision.blocked {
        let display = resolution
            .metadata
            .as_ref()
            .map(|m| m.title.clone())
            .filter(|t| !t.is_empty())
            .or_else(|| (!title_hint.is_empty()).then_some(title_hint))
            .or_else(|| app_id.map(|id| format!("App {id}")))
            .unwrap_or_else(|| host.to_string());
        return Some((display, decision.reason));
    }

    None
}

async fn read_client_request_body<C: AsyncRead + Unpin>(
    client: &mut C,
    req: &ParsedHttpHead,
) -> Result<Vec<u8>, String> {
    if !req.body_start.is_empty()
        || get_header(&req.headers, "content-length").is_some()
        || get_header(&req.headers, "transfer-encoding")
            .map(|v| v.to_ascii_lowercase().contains("chunked"))
            .unwrap_or(false)
    {
        let (body, _) =
            read_body_bytes(client, &req.body_start, &req.headers, false, 16 * 1024 * 1024).await?;
        Ok(body)
    } else {
        Ok(Vec::new())
    }
}

/// Trata rotas virtuais `/__chronos_api__/*`, redirecionamentos de foco e páginas bloqueadas.
/// Retorna `Ok(Some(false))` quando a resposta já foi enviada ao cliente e `Ok(None)` para encaminhar upstream.
async fn try_handle_local_or_block_exchange<C: AsyncRead + AsyncWrite + Unpin>(
    client: &mut C,
    req: &ParsedHttpHead,
    req_body: &[u8],
    host: &str,
    scheme: &str,
    origin_path: &str,
    state: &ProxyState,
) -> Result<Option<bool>, String> {

    // 1. Virtual Same-Origin API: focus filters GET/POST sync
    if origin_path.starts_with("/__chronos_api__/focus-filters") {
        if req.method_or_status.eq_ignore_ascii_case("POST") {
            if let Ok(serde_json::Value::Object(obj)) =
                serde_json::from_slice::<serde_json::Value>(&req_body)
            {
                if let Some(lang_val) = obj
                    .get("primaryLanguage")
                    .or_else(|| obj.get("language"))
                    .and_then(|v| v.as_str())
                {
                    let _ = db::set_primary_language(lang_val);
                }
                let (ok, anti_cheat_locked, message, updated) =
                    crate::local_api::apply_focus_filters_update(&obj);
                let status = if anti_cheat_locked {
                    "403 Forbidden"
                } else {
                    "200 OK"
                };
                let mut payload = crate::local_api::build_focus_filters_envelope(&updated);
                if let Some(map) = payload.as_object_mut() {
                    map.insert("success".to_string(), serde_json::json!(ok));
                    map.insert(
                        "antiCheatLocked".to_string(),
                        serde_json::json!(anti_cheat_locked),
                    );
                    map.insert("message".to_string(), serde_json::json!(message));
                }
                send_simple_response(
                    client,
                    status,
                    "application/json; charset=utf-8",
                    &[],
                    payload.to_string().as_bytes(),
                )
                .await?;
                return Ok(Some(false));
            }
            send_simple_response(
                client,
                "400 Bad Request",
                "application/json; charset=utf-8",
                &[],
                br#"{"success":false,"error":"Invalid JSON"}"#,
            )
            .await?;
            return Ok(Some(false));
        }

        let filters = db::get_focus_filters();
        let mut payload = crate::local_api::build_focus_filters_envelope(&filters);
        if let Some(map) = payload.as_object_mut() {
            map.insert("success".to_string(), serde_json::json!(true));
        }
        send_simple_response(
            client,
            "200 OK",
            "application/json; charset=utf-8",
            &[],
            payload.to_string().as_bytes(),
        )
        .await?;
        return Ok(Some(false));
    }

    if origin_path.starts_with("/__chronos_api__/events") {
        crate::local_api::write_sse_stream(client).await?;
        return Ok(Some(false));
    }

    // 1a0. Virtual Same-Origin API: YouTube video type classification ("mostrar apenas")
    if origin_path.starts_with("/__chronos_api__/youtube/classify") {
        let payload = crate::youtube::handle_classify_payload(req_body).await;
        send_simple_response(
            client,
            "200 OK",
            "application/json; charset=utf-8",
            &[],
            payload.to_string().as_bytes(),
        )
        .await?;
        return Ok(Some(false));
    }

    // 1a. Virtual Same-Origin API: Steam API game metadata & tag resolution + autocomplete + blocked page
    if origin_path.starts_with("/__chronos_api__/launchers/resolve") {
        match crate::local_api::handle_launchers_resolve_payload(req_body).await {
            Ok(payload) => {
                send_simple_response(
                    client,
                    "200 OK",
                    "application/json; charset=utf-8",
                    &[],
                    payload.to_string().as_bytes(),
                )
                .await?;
            }
            Err(_) => {
                send_simple_response(
                    client,
                    "400 Bad Request",
                    "application/json; charset=utf-8",
                    &[],
                    br#"{"success":false,"error":"Invalid JSON"}"#,
                )
                .await?;
            }
        }
        return Ok(Some(false));
    }

    if origin_path.starts_with("/__chronos_api__/launchers/tags") {
        let (_, query) = crate::local_api::split_path_and_query(origin_path);
        let payload = crate::local_api::handle_launchers_tags_payload_for_lang(
            query.get("lang").map(String::as_str),
        )
        .await;
        send_simple_response(
            client,
            "200 OK",
            "application/json; charset=utf-8",
            &[],
            payload.to_string().as_bytes(),
        )
        .await?;
        return Ok(Some(false));
    }

    if origin_path.starts_with("/__chronos_api__/launchers/autocomplete") {
        let (_, query) = crate::local_api::split_path_and_query(origin_path);
        let kind = query.get("kind").map(String::as_str).unwrap_or("tag");
        let q = query.get("q").map(String::as_str).unwrap_or("");
        let req_lang = query.get("lang").map(String::as_str);
        let payload =
            crate::local_api::handle_launchers_autocomplete_payload(kind, q, req_lang).await;
        send_simple_response(
            client,
            "200 OK",
            "application/json; charset=utf-8",
            &[],
            payload.to_string().as_bytes(),
        )
        .await?;
        return Ok(Some(false));
    }

    if origin_path.starts_with("/__chronos_api__/launchers/blocked") {
        let (_, query) = crate::local_api::split_path_and_query(origin_path);
        let site = query
            .get("site")
            .map(String::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("Jogo / Conteúdo Filtrado");
        let reason = query
            .get("reason")
            .map(String::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("Bloqueado pelos filtros de Launchers & Jogos");
        let orig_url = query.get("url").map(String::as_str).unwrap_or("");
        let html = crate::local_api::render_launcher_blocked_html(site, reason, orig_url, true);
        send_simple_response(
            client,
            "200 OK",
            "text/html; charset=utf-8",
            &[],
            html.as_bytes(),
        )
        .await?;
        return Ok(Some(false));
    }

    // 1b. Virtual Same-Origin API: live status & site quotas for the inline HUD panel
    if origin_path.starts_with("/__chronos_api__/status") {
        let payload = crate::local_api::build_status_payload();
        send_simple_response(
            client,
            "200 OK",
            "application/json; charset=utf-8",
            &[],
            payload.to_string().as_bytes(),
        )
        .await?;
        return Ok(Some(false));
    }

    // 2. Virtual Same-Origin API: tab heartbeat + rule check
    if origin_path.starts_with("/__chronos_api__/heartbeat") {
        if let Ok(v) = serde_json::from_slice::<serde_json::Value>(req_body) {
            let url = v.get("url").and_then(|s| s.as_str()).unwrap_or("");
            let title = v.get("title").and_then(|s| s.as_str()).unwrap_or("");
            update_active_tab_from_proxy(url, title);
            crate::youtube::warm_classification(url).await;
            if let Some(hit) = crate::adult::check(url, title) {
                let blocked_url = format!(
                    "{}/blocked?url={}&entityId=adult_filter&name={}&reason={}",
                    crate::profile::api_base(),
                    urlencoding_component(url),
                    urlencoding_component("Conteúdo adulto"),
                    urlencoding_component(&crate::adult::blocked_reason(&hit))
                );
                let json = serde_json::json!({"blocked": true, "entityId": "adult_filter", "blockedUrl": blocked_url});
                send_simple_response(client, "200 OK", "application/json; charset=utf-8", &[], json.to_string().as_bytes())
                    .await?;
                return Ok(Some(false));
            }
            let rules = engine::get_all_site_rules_status();
            // Palavra-chave no título também bloqueia, como no `/api/check`.
            let blocked = find_blocked_rule(url, &rules).or_else(|| {
                find_matching_rule(url, title, &rules)
                    .filter(|rule| rule.is_blocked && !is_whitelisted_target(url, title))
            });
            if let Some(blocked) = blocked {
                let blocked_url = format!(
                    "{}/blocked?url={}&entityId={}&name={}",
                    crate::profile::api_base(),
                    urlencoding_component(url),
                    urlencoding_component(&blocked.entity_id),
                    urlencoding_component(&blocked.display_name)
                );
                let json = serde_json::json!({
                    "blocked": true,
                    "entityId": blocked.entity_id,
                    "blockedUrl": blocked_url
                });
                send_simple_response(
                    client,
                    "200 OK",
                    "application/json; charset=utf-8",
                    &[],
                    json.to_string().as_bytes(),
                )
                .await?;
                return Ok(Some(false));
            }
            if let Some(matched) = find_matching_rule(url, title, &rules) {
                let now = crate::trusted_time::now_secs();
                let requires_breath = !is_whitelisted_target(url, title)
                    && !matched.is_blocked
                    && matched.breath_seconds > 0
                    && crate::attempts::breath_grace_until_at(&matched.entity_id, now).is_none();
                let mut json = serde_json::json!({
                    "blocked": false,
                    "matched": true,
                    "requiresBreath": requires_breath,
                    "rule": {
                        "entityId": matched.entity_id,
                        "displayName": matched.display_name,
                        "remainingSeconds": matched.remaining_seconds,
                        "consumedSeconds": matched.consumed_seconds,
                        "dailyQuotaSeconds": matched.daily_quota_seconds,
                        "emergencyTokensRemaining": matched.emergency_tokens_remaining,
                        "targetType": matched.target_type,
                        "pattern": matched.pattern,
                        "isBlocked": matched.is_blocked
                    }
                });
                if requires_breath {
                    if let Some(obj) = json.as_object_mut() {
                        obj.insert(
                            "breathUrl".to_string(),
                            serde_json::json!(build_breath_redirect_url(matched, url)),
                        );
                    }
                }
                send_simple_response(
                    client,
                    "200 OK",
                    "application/json; charset=utf-8",
                    &[],
                    json.to_string().as_bytes(),
                )
                .await?;
                return Ok(Some(false));
            }
        }
        send_simple_response(
            client,
            "200 OK",
            "application/json; charset=utf-8",
            &[],
            br#"{"blocked":false,"matched":false}"#,
        )
        .await?;
        return Ok(Some(false));
    }

    let full_url = format!("{scheme}://{host}{origin_path}");
    if crate::self_guard::is_chronos_target(host) || crate::self_guard::is_chronos_web_url(&full_url) {
        return Ok(None);
    }
    let is_doc = is_navigation_document_request(&req.headers);

    if is_doc {
        crate::youtube::warm_classification(&full_url).await;
        if let Some(hit) = crate::adult::check(&full_url, "") {
            let location = format!(
                "{}/blocked?url={}&entityId=adult_filter&name={}&reason={}",
                    crate::profile::api_base(),
                urlencoding_component(&full_url),
                urlencoding_component("Conteúdo adulto"),
                urlencoding_component(&crate::adult::blocked_reason(&hit))
            );
            send_simple_response(client, "302 Found", "text/plain", &[("Location", &location)], b"").await?;
            return Ok(Some(false));
        }
        if crate::adult::settings().safe_search {
            if let Some(safe) = crate::adult::safe_search_redirect(&full_url) {
                if crate::adult::settings().enabled {
                    send_simple_response(client, "302 Found", "text/plain", &[("Location", &safe)], b"").await?;
                    return Ok(Some(false));
                }
            }
        }
        let (rules, _) = state.refresh_policy();
        if let Some(blocked) = find_blocked_rule(&full_url, &rules) {
            let location = format!(
                "{}/blocked?url={}&entityId={}&name={}",
                    crate::profile::api_base(),
                urlencoding_component(&full_url),
                urlencoding_component(&blocked.entity_id),
                urlencoding_component(&blocked.display_name)
            );
            send_simple_response(client, "302 Found", "text/plain", &[("Location", &location)], b"")
                .await?;
            return Ok(Some(false));
        }

        let now = crate::trusted_time::now_secs();
        if let Some(breath_rule) = find_pending_breath_rule(&full_url, "", &rules, now) {
            let location = build_breath_redirect_url(breath_rule, &full_url);
            send_simple_response(client, "302 Found", "text/plain", &[("Location", &location)], b"")
                .await?;
            return Ok(Some(false));
        }

        let filters = db::get_focus_filters();
        if let Some(redir) = check_focus_redirect(host, origin_path, &filters) {
            if redir != full_url {
                send_simple_response(client, "302 Found", "text/plain", &[("Location", &redir)], b"")
                    .await?;
                return Ok(Some(false));
            }
        }

        if let Some((title, reason)) =
            check_launcher_page_block(host, origin_path, &filters).await
        {
            let html = crate::local_api::render_launcher_blocked_html(&title, &reason, &full_url, true);
            send_simple_response(
                client,
                "200 OK",
                "text/html; charset=utf-8",
                &[],
                html.as_bytes(),
            )
            .await?;
            return Ok(Some(false));
        }

        update_active_tab_from_proxy(&full_url, host);
    } else {
        let (rules, adult_settings) = state.cached_policy();
        let now = crate::trusted_time::now_secs();
        if should_block_subresource(&full_url, &adult_settings, &rules, now) {
            send_simple_response(client, "403 Forbidden", "text/plain", &[], b"").await?;
            return Ok(Some(false));
        }
    }

    Ok(None)
}

fn extract_subresource_host(full_url: &str) -> String {
    let lower = full_url.trim().to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .unwrap_or(&lower);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit_once('@').map(|(_, h)| h).unwrap_or(authority);
    let host = if host_port.starts_with('[') {
        host_port
            .split(']')
            .next()
            .unwrap_or(host_port)
            .trim_start_matches('[')
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    normalize_proxy_host(host)
}

fn rule_domain_matches_host(rule: &engine::SiteStatusItem, clean_host: &str) -> bool {
    if !rule.is_active_day || rule.is_whitelisted || clean_host.is_empty() {
        return false;
    }
    extract_rule_patterns(rule).into_iter().any(|pat| {
        engine::is_site_domain_pattern(&pat)
            && engine::matches_site_or_keyword(&pat, "", clean_host, "")
    })
}

pub(crate) fn should_block_subresource(
    full_url: &str,
    adult_settings: &crate::adult::AdultFilterSettings,
    site_rules: &[engine::SiteStatusItem],
    now_utc: i64,
) -> bool {
    if adult_settings.enabled
        && crate::adult::check_with_loaded_domains(adult_settings, full_url, "").is_some()
    {
        return true;
    }
    let clean_host = extract_subresource_host(full_url);
    if clean_host.is_empty() {
        return false;
    }
    // Pre-check in memory so unrelated sub-resources avoid SQLite whitelist lookups.
    // Non-domain (KEYWORD) patterns remain document-only (is_doc) and never block sub-resources.
    let has_blocked_domain = site_rules
        .iter()
        .any(|rule| rule.is_blocked && rule_domain_matches_host(rule, &clean_host));
    let mut breath_candidates = site_rules
        .iter()
        .filter(|rule| !rule.is_blocked && rule.breath_seconds > 0 && rule_domain_matches_host(rule, &clean_host))
        .peekable();
    if !has_blocked_domain && breath_candidates.peek().is_none() {
        return false;
    }
    if is_whitelisted_target(full_url, "") {
        return false;
    }
    if has_blocked_domain {
        return true;
    }
    breath_candidates
        .any(|rule| crate::attempts::breath_grace_until_at(&rule.entity_id, now_utc).is_none())
}

fn decode_body_bytes(raw_body: Vec<u8>, encoding: &str) -> Vec<u8> {
    let mut out = Vec::new();
    if encoding.contains("gzip") {
        GzDecoder::new(&raw_body[..]).read_to_end(&mut out).unwrap_or(0);
    } else if encoding.contains("deflate") {
        DeflateDecoder::new(&raw_body[..]).read_to_end(&mut out).unwrap_or(0);
    } else {
        return raw_body;
    }
    if out.is_empty() {
        raw_body
    } else {
        out
    }
}

fn has_launcher_rules(filters: &db::FocusFilters) -> bool {
    filters.launcher_filter_enabled
        && (!filters.launcher_blocked_tags.is_empty() || !filters.launcher_blocked_names.is_empty())
}

fn is_steam_store_host(host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    host_matches_suffix(&h, "store.steampowered.com") || host_matches_suffix(&h, "steamcommunity.com")
}

fn is_steam_store_json_request(host: &str, origin_path: &str) -> bool {
    if !is_steam_store_host(host) {
        return false;
    }
    let path_only = origin_path
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    !path_only.starts_with("/__chronos_api__/") && !path_only.starts_with("/api/appdetails")
}

const STEAM_PROXY_FILTER_BUDGET_MS: u64 = 3500;

fn extract_appids_from_html_text(html: &str, limit: usize) -> Vec<i64> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let lower = html.to_ascii_lowercase();

    for attr in ["data-ds-appid=\"", "data-ds-appid='"] {
        let quote = if attr.ends_with('"') { '"' } else { '\'' };
        let mut cur = 0usize;
        while out.len() < limit {
            let Some(rel) = lower[cur..].find(attr) else {
                break;
            };
            let start = cur + rel + attr.len();
            let Some(end_rel) = lower[start..].find(quote) else {
                break;
            };
            for part in html[start..start + end_rel].split([',', ';', ' ']) {
                if let Ok(id) = part.trim().parse::<i64>() {
                    if id > 0 && seen.insert(id) {
                        out.push(id);
                        if out.len() >= limit {
                            return out;
                        }
                    }
                }
            }
            cur = start + end_rel + 1;
        }
    }

    let mut cur = 0usize;
    while out.len() < limit {
        let Some(rel) = lower[cur..].find("/app/") else {
            break;
        };
        let start = cur + rel + 5;
        let digits: String = lower[start..].chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(id) = digits.parse::<i64>() {
            if id > 0 && seen.insert(id) {
                out.push(id);
            }
        }
        cur = start + digits.len().max(1);
    }

    out
}

fn json_val_as_appid(v: &serde_json::Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
        .filter(|&n| n > 0)
}

fn json_item_inline_tagids(obj: &serde_json::Map<String, serde_json::Value>) -> Vec<i64> {
    let mut out = Vec::new();
    if let Some(arr) = obj.get("tagids").and_then(|v| v.as_array()) {
        for el in arr {
            if let Some(id) = json_val_as_appid(el) {
                out.push(id);
            }
        }
    }
    if let Some(arr) = obj.get("tags").and_then(|v| v.as_array()) {
        for el in arr {
            if let Some(id) = el.as_i64().or_else(|| el.get("tagid").and_then(json_val_as_appid)) {
                if id > 0 {
                    out.push(id);
                }
            }
        }
    }
    out
}

fn is_steam_game_json_object(obj: &serde_json::Map<String, serde_json::Value>, in_array: bool) -> bool {
    if obj.get("appid").and_then(json_val_as_appid).is_some() {
        return true;
    }
    if in_array && obj.get("id").and_then(json_val_as_appid).is_some() {
        return obj.contains_key("name")
            || obj.contains_key("title")
            || obj.contains_key("tiny_image")
            || obj.contains_key("header_image")
            || obj.contains_key("large_capsule_image")
            || obj.contains_key("capsule_image")
            || obj.contains_key("type")
            || obj.contains_key("discounted");
    }
    false
}

fn is_steam_appid_array_key(key: &str) -> bool {
    matches!(
        key.to_ascii_lowercase().as_str(),
        "appids" | "rgappids" | "recommended_apps" | "featured_apps" | "rgrecommendedapps"
    )
}

#[derive(Default)]
struct SteamJsonCandidates {
    app_ids: Vec<i64>,
    seen_app_ids: HashSet<i64>,
    inline_tags_by_appid: HashMap<i64, Vec<i64>>,
    titles_by_appid: HashMap<i64, String>,
    title_only: Vec<String>,
}

impl SteamJsonCandidates {
    fn push_appid(&mut self, id: i64, title: &str, inline_tags: Vec<i64>) {
        if id <= 0 {
            return;
        }
        if self.seen_app_ids.insert(id) && self.app_ids.len() < 160 {
            self.app_ids.push(id);
        }
        if !title.is_empty() {
            self.titles_by_appid.entry(id).or_insert_with(|| title.to_string());
        }
        if !inline_tags.is_empty() {
            self.inline_tags_by_appid.entry(id).or_default().extend(inline_tags);
        }
    }
}

fn collect_steam_json_candidates(
    val: &serde_json::Value,
    parent_key: Option<&str>,
    in_array: bool,
    out: &mut SteamJsonCandidates,
) {
    match val {
        serde_json::Value::Array(arr) => {
            if parent_key.is_some_and(is_steam_appid_array_key) {
                for el in arr {
                    if let Some(id) = json_val_as_appid(el) {
                        out.push_appid(id, "", Vec::new());
                    }
                }
                return;
            }
            for el in arr {
                collect_steam_json_candidates(el, parent_key, true, out);
            }
        }
        serde_json::Value::Object(map) => {
            if is_steam_game_json_object(map, in_array) {
                let id = map
                    .get("appid")
                    .or_else(|| map.get("id"))
                    .and_then(json_val_as_appid)
                    .unwrap_or(0);
                let title = map
                    .get("name")
                    .or_else(|| map.get("title"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                let inline_tags = json_item_inline_tagids(map);
                out.push_appid(id, title, inline_tags);
                return;
            }
            if let Some(pk) = parent_key {
                let pk_lower = pk.to_ascii_lowercase();
                if pk_lower == "rgappdata" || pk_lower == "apps" {
                    for (k, v) in map {
                        if let Ok(id) = k.trim().parse::<i64>() {
                            if id > 0 {
                                let title = v
                                    .get("name")
                                    .or_else(|| v.get("title"))
                                    .and_then(|t| t.as_str())
                                    .unwrap_or("")
                                    .trim();
                                let inline_tags = v
                                    .as_object()
                                    .map(json_item_inline_tagids)
                                    .unwrap_or_default();
                                out.push_appid(id, title, inline_tags);
                            }
                        }
                    }
                    return;
                }
            }
            if in_array {
                if let Some(title) = map
                    .get("name")
                    .or_else(|| map.get("title"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if parent_key.is_some_and(|k| {
                        matches!(
                            k.to_ascii_lowercase().as_str(),
                            "items" | "store_items" | "results" | "recommendations"
                        )
                    }) {
                        out.title_only.push(title.to_string());
                    }
                }
            }
            for (k, v) in map {
                let kl = k.to_ascii_lowercase();
                if (kl == "results_html" || kl == "html") && v.is_string() {
                    if let Some(html) = v.as_str() {
                        for id in extract_appids_from_html_text(html, 120) {
                            out.push_appid(id, "", Vec::new());
                        }
                    }
                } else {
                    collect_steam_json_candidates(v, Some(k), false, out);
                }
            }
        }
        _ => {}
    }
}

async fn resolve_blocked_appids_and_titles(
    candidates: &SteamJsonCandidates,
    filters: &db::FocusFilters,
) -> (HashSet<i64>, HashSet<String>) {
    let mut blocked_ids = HashSet::new();
    let mut blocked_titles = HashSet::new();
    if !has_launcher_rules(filters) {
        return (blocked_ids, blocked_titles);
    }

    let batch_res = if candidates.app_ids.is_empty() {
        steam_api::BatchMetadataResult::default()
    } else {
        match tokio::time::timeout(
            std::time::Duration::from_millis(STEAM_PROXY_FILTER_BUDGET_MS),
            steam_api::fetch_batch_by_appids_with_status_async(&candidates.app_ids),
        )
        .await
        {
            Ok(res) => res,
            Err(_) => {
                let mut res = steam_api::BatchMetadataResult::default();
                for &id in &candidates.app_ids {
                    if let Some(cached) = steam_api::lookup_cached_only(Some(id), "")
                        .filter(|m| !m.all_filter_terms().is_empty() && !steam_api::is_dom_learned_only(m))
                    {
                        res.found.insert(id, cached);
                    } else {
                        res.failed_ids.insert(id);
                    }
                }
                res
            }
        }
    };

    for &id in &candidates.app_ids {
        let title = candidates
            .titles_by_appid
            .get(&id)
            .map(String::as_str)
            .unwrap_or("");
        let inline_ids = candidates
            .inline_tags_by_appid
            .get(&id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let site_tags = steam_api::lookup_tag_names_by_ids(inline_ids, &[]);
        let resolution = steam_api::MetadataResolution {
            metadata: batch_res.found.get(&id).cloned(),
            transient_error: batch_res.failed_ids.contains(&id),
        };
        if steam_api::decide_app_block(title, &site_tags, &resolution, filters, "Steam API").blocked {
            blocked_ids.insert(id);
        }
    }

    let mut unique_titles = Vec::new();
    let mut seen_t = HashSet::new();
    for raw in &candidates.title_only {
        let norm = steam_api::normalize_match_text(raw);
        if !norm.is_empty() && seen_t.insert(norm) && unique_titles.len() < 24 {
            unique_titles.push(raw.clone());
        }
    }
    if !unique_titles.is_empty() {
        let mut join_set = tokio::task::JoinSet::new();
        for t in unique_titles {
            join_set.spawn(async move {
                let res = steam_api::resolve_game_metadata_with_status_async(None, &t).await;
                (t, res)
            });
        }
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(2500);
        while let Ok(Some(joined)) = tokio::time::timeout_at(deadline, join_set.join_next()).await {
            if let Ok((t, res)) = joined {
                if steam_api::decide_app_block(&t, &[], &res, filters, "Steam API").blocked {
                    blocked_titles.insert(steam_api::normalize_match_text(&t));
                }
            }
        }
        join_set.abort_all();
    }

    (blocked_ids, blocked_titles)
}

fn find_balanced_closing_tag_end(lower: &str, tag_name: &str, after_open_gt: usize) -> Option<usize> {
    let open_needle = format!("<{tag_name}");
    let close_needle = format!("</{tag_name}>");
    let mut depth = 1usize;
    let mut pos = after_open_gt;
    while pos < lower.len() {
        let next_close = lower[pos..].find(&close_needle).map(|d| pos + d)?;
        let next_open = if tag_name != "a" {
            lower[pos..next_close].find(&open_needle).and_then(|d| {
                let abs = pos + d;
                let after = lower.as_bytes().get(abs + open_needle.len()).copied();
                matches!(after, Some(b'>') | Some(b' ') | Some(b'\t') | Some(b'\r') | Some(b'\n')).then_some(abs)
            })
        } else {
            None
        };
        if let Some(open_pos) = next_open {
            depth += 1;
            pos = open_pos + open_needle.len();
        } else {
            depth -= 1;
            let end = next_close + close_needle.len();
            if depth == 0 {
                return Some(end);
            }
            pos = end;
        }
    }
    None
}

fn strip_blocked_apps_from_html_fragment(html: &str, blocked_ids: &HashSet<i64>) -> (String, usize) {
    if blocked_ids.is_empty() || html.is_empty() {
        return (html.to_string(), 0);
    }
    let mut cur = html.to_string();
    let mut removed = 0usize;

    for &id in blocked_ids {
        let app_attr_dq = format!("data-ds-appid=\"{id}\"");
        let app_attr_sq = format!("data-ds-appid='{id}'");
        let href_slash = format!("/app/{id}/");
        let href_qs = format!("/app/{id}?");

        loop {
            let lower = cur.to_ascii_lowercase();
            let hit = lower
                .find(&app_attr_dq)
                .or_else(|| lower.find(&app_attr_sq))
                .or_else(|| lower.find(&href_slash))
                .or_else(|| lower.find(&href_qs));
            let Some(pos) = hit else {
                break;
            };
            let Some(open_lt) = cur[..pos].rfind('<') else {
                break;
            };
            let Some(open_gt_rel) = cur[open_lt..].find('>') else {
                break;
            };
            let open_gt = open_lt + open_gt_rel + 1;
            let tag_name = cur[open_lt + 1..open_gt]
                .split(|c: char| c.is_whitespace() || c == '>' || c == '/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if !matches!(tag_name.as_str(), "a" | "div" | "tr" | "li") {
                break;
            }
            let Some(close_end) = find_balanced_closing_tag_end(&lower, &tag_name, open_gt) else {
                break;
            };
            cur.replace_range(open_lt..close_end, "");
            removed += 1;
        }
    }

    (cur, removed)
}

fn prune_steam_json_value(
    val: &mut serde_json::Value,
    parent_key: Option<&str>,
    in_array: bool,
    blocked_ids: &HashSet<i64>,
    blocked_titles: &HashSet<String>,
) -> usize {
    match val {
        serde_json::Value::Array(arr) => {
            if parent_key.is_some_and(is_steam_appid_array_key) {
                let before = arr.len();
                arr.retain(|el| !json_val_as_appid(el).is_some_and(|id| blocked_ids.contains(&id)));
                return before - arr.len();
            }
            let before = arr.len();
            arr.retain(|el| {
                let Some(map) = el.as_object() else {
                    return true;
                };
                if is_steam_game_json_object(map, true) {
                    let id = map
                        .get("appid")
                        .or_else(|| map.get("id"))
                        .and_then(json_val_as_appid)
                        .unwrap_or(0);
                    return !blocked_ids.contains(&id);
                }
                if let Some(title) = map
                    .get("name")
                    .or_else(|| map.get("title"))
                    .and_then(|v| v.as_str())
                {
                    let norm = steam_api::normalize_match_text(title);
                    if !norm.is_empty() && blocked_titles.contains(&norm) {
                        return false;
                    }
                }
                true
            });
            let mut removed = before - arr.len();
            for el in arr.iter_mut() {
                removed += prune_steam_json_value(el, parent_key, true, blocked_ids, blocked_titles);
            }
            removed
        }
        serde_json::Value::Object(map) => {
            if is_steam_game_json_object(map, in_array) {
                return 0;
            }
            if let Some(pk) = parent_key {
                let pk_lower = pk.to_ascii_lowercase();
                if pk_lower == "rgappdata" || pk_lower == "apps" {
                    let before = map.len();
                    map.retain(|k, _| {
                        k.trim()
                            .parse::<i64>()
                            .ok()
                            .is_none_or(|id| !blocked_ids.contains(&id))
                    });
                    return before - map.len();
                }
            }
            let mut removed = 0usize;
            let keys: Vec<String> = map.keys().cloned().collect();
            for k in keys {
                let kl = k.to_ascii_lowercase();
                if kl == "results_html" || kl == "html" {
                    if let Some(serde_json::Value::String(s)) = map.get_mut(&k) {
                        let (cleaned, r) = strip_blocked_apps_from_html_fragment(s, blocked_ids);
                        if r > 0 {
                            *s = cleaned;
                            removed += r;
                        }
                    }
                } else if let Some(child) = map.get_mut(&k) {
                    removed += prune_steam_json_value(child, Some(&k), false, blocked_ids, blocked_titles);
                }
            }
            if removed > 0 {
                for count_key in ["total", "total_count", "num_found"] {
                    if let Some(c) = map.get(count_key).and_then(|v| v.as_i64()) {
                        map.insert(
                            count_key.to_string(),
                            serde_json::json!((c - removed as i64).max(0)),
                        );
                    }
                }
            }
            removed
        }
        _ => 0,
    }
}

/// Filters blocked or unverified-on-error apps out of Steam Store vitrine, recommendation,
/// tag-hub, and search JSON payloads using the unified `decide_app_block` rules.
pub(crate) async fn filter_steam_store_json(
    body: &[u8],
    filters: &db::FocusFilters,
) -> Option<Vec<u8>> {
    if !has_launcher_rules(filters) {
        return None;
    }
    let mut parsed: serde_json::Value = serde_json::from_slice(body).ok()?;
    let mut candidates = SteamJsonCandidates::default();
    collect_steam_json_candidates(&parsed, None, false, &mut candidates);
    if candidates.app_ids.is_empty() && candidates.title_only.is_empty() {
        return None;
    }

    let (blocked_ids, blocked_titles) =
        resolve_blocked_appids_and_titles(&candidates, filters).await;
    if blocked_ids.is_empty() && blocked_titles.is_empty() {
        return None;
    }

    let removed = prune_steam_json_value(&mut parsed, None, false, &blocked_ids, &blocked_titles);
    if removed == 0 {
        return None;
    }
    serde_json::to_vec(&parsed).ok()
}

pub(crate) async fn filter_steam_html_fragment(
    html: &str,
    filters: &db::FocusFilters,
) -> Option<String> {
    if !has_launcher_rules(filters) {
        return None;
    }
    let app_ids = extract_appids_from_html_text(html, 120);
    if app_ids.is_empty() {
        return None;
    }
    let mut candidates = SteamJsonCandidates::default();
    for id in app_ids {
        candidates.push_appid(id, "", Vec::new());
    }
    let (blocked_ids, _) = resolve_blocked_appids_and_titles(&candidates, filters).await;
    if blocked_ids.is_empty() {
        return None;
    }
    let (cleaned, removed) = strip_blocked_apps_from_html_fragment(html, &blocked_ids);
    (removed > 0).then_some(cleaned)
}

async fn build_steam_ssr_hide_css(html: &str, filters: &db::FocusFilters) -> String {
    if !has_launcher_rules(filters) {
        return String::new();
    }
    let app_ids = extract_appids_from_html_text(html, 120);
    if app_ids.is_empty() {
        return String::new();
    }
    let mut candidates = SteamJsonCandidates::default();
    for id in app_ids {
        candidates.push_appid(id, "", Vec::new());
    }
    let (blocked_ids, _) = resolve_blocked_appids_and_titles(&candidates, filters).await;
    if blocked_ids.is_empty() {
        return String::new();
    }
    let mut selectors = Vec::with_capacity(blocked_ids.len() * 4);
    for id in blocked_ids {
        selectors.push(format!("[data-ds-appid=\"{id}\"]"));
        selectors.push(format!("a[href*=\"/app/{id}/\"]"));
        selectors.push(format!("a[href*=\"/app/{id}?\"]"));
        selectors.push(format!("a[href$=\"/app/{id}\"]"));
    }
    format!("{} {{ display: none !important; }}", selectors.join(", "))
}

fn check_steam_html_single_game_block(
    host: &str,
    origin_path: &str,
    html: &str,
    filters: &db::FocusFilters,
) -> Option<(String, String)> {
    if !has_launcher_rules(filters) || !is_steam_store_host(host) {
        return None;
    }
    let lower_path = origin_path.to_ascii_lowercase();
    let is_single_detail = lower_path.contains("/app/")
        || lower_path.contains("/agecheck/app/")
        || lower_path.contains("/sharedfiles/filedetails")
        || lower_path.contains("/workshop/filedetails");
    if !is_single_detail {
        return None;
    }
    let app_id = steam_api::extract_steam_appid_from_url(origin_path)
        .or_else(|| extract_appids_from_html_text(html, 1).into_iter().next())?;
    let parsed_meta = steam_api::parse_steam_app_page_tags_html(app_id, html.as_bytes());
    let title = parsed_meta
        .as_ref()
        .map(|m| m.title.clone())
        .unwrap_or_else(|| format!("App {app_id}"));
    let site_tags = parsed_meta
        .as_ref()
        .map(|m| m.all_filter_terms())
        .unwrap_or_default();
    let resolution = steam_api::MetadataResolution {
        metadata: parsed_meta,
        transient_error: false,
    };
    let decision = steam_api::decide_app_block(&title, &site_tags, &resolution, filters, "Página");
    decision.blocked.then_some((title, decision.reason))
}

/// `GET https://lutris.net/api/games?search=...` is what the Lutris desktop client uses
/// for its online game search (`lutris/api.py::search_games`).
fn is_lutris_api_games_request(host: &str, origin_path: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    if !host_matches_suffix(&h, "lutris.net") {
        return false;
    }
    let path_only = origin_path.split(['?', '#']).next().unwrap_or("");
    let p = path_only.trim_end_matches('/');
    p.eq_ignore_ascii_case("/api/games")
}

const LUTRIS_API_RESOLVE_BUDGET_MS: u64 = 2500;

/// Removes Lutris API search results whose title or Steam metadata match the active
/// launcher filters. Unknown Steam AppIDs are batch-resolved within a short budget;
/// anything still unresolved is resolved in the background for the next search.
/// Returns `None` when the payload is not a Lutris games listing or nothing changed.
pub(crate) async fn filter_lutris_api_games_json(
    body: &[u8],
    filters: &db::FocusFilters,
) -> Option<Vec<u8>> {
    if !filters.launcher_filter_enabled
        || (filters.launcher_blocked_tags.is_empty() && filters.launcher_blocked_names.is_empty())
    {
        return None;
    }
    let mut parsed: serde_json::Value = serde_json::from_slice(body).ok()?;
    let results = parsed.get_mut("results")?.as_array_mut()?;

    let steam_appid_of = |item: &serde_json::Value| -> Option<i64> {
        item.get("provider_games")?
            .as_array()?
            .iter()
            .filter(|pg| {
                pg.get("service")
                    .and_then(|s| s.as_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case("steam"))
            })
            .find_map(|pg| {
                pg.get("slug")
                    .and_then(|s| s.as_str())
                    .and_then(|s| s.trim().parse::<i64>().ok())
                    .filter(|&n| n > 0)
            })
    };

    let entries: Vec<(String, Option<i64>)> = results
        .iter()
        .map(|item| {
            let name = item
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            (name, steam_appid_of(item))
        })
        .collect();

    let mut metas: Vec<Option<steam_api::GameMetadata>> = entries
        .iter()
        .map(|(name, app_id)| {
            steam_api::lookup_cached_only(*app_id, name)
                .filter(|m| !m.all_filter_terms().is_empty() && !steam_api::is_dom_learned_only(m))
        })
        .collect();

    let missing_ids: Vec<i64> = entries
        .iter()
        .zip(&metas)
        .filter(|(_, m)| m.is_none())
        .filter_map(|((_, id), _)| *id)
        .collect();
    if !missing_ids.is_empty() {
        if let Ok(batch) = tokio::time::timeout(
            std::time::Duration::from_millis(LUTRIS_API_RESOLVE_BUDGET_MS),
            steam_api::fetch_batch_by_appids_async(&missing_ids),
        )
        .await
        {
            for ((_, id), meta) in entries.iter().zip(metas.iter_mut()) {
                if meta.is_none() {
                    if let Some(found) = id.and_then(|i| batch.get(&i).cloned()) {
                        *meta = Some(found);
                    }
                }
            }
        }
    }

    for ((name, app_id), meta) in entries.iter().zip(&metas) {
        if meta.is_none() && !name.is_empty() && !steam_api::is_generic_storefront_title(name) {
            let (n, id) = (name.clone(), *app_id);
            tokio::spawn(async move {
                let _ = steam_api::resolve_game_metadata_async(id, &n).await;
            });
        }
    }

    let before = results.len();
    let mut idx = 0usize;
    results.retain(|_| {
        let (name, _) = &entries[idx];
        let keep = steam_api::match_game_against_filters(name, &[], metas[idx].as_ref(), filters).is_none();
        idx += 1;
        keep
    });
    let removed = before - results.len();
    if removed == 0 {
        return None;
    }
    if let Some(count) = parsed.get("count").and_then(|c| c.as_i64()) {
        parsed["count"] = serde_json::json!((count - removed as i64).max(0));
    }
    serde_json::to_vec(&parsed).ok()
}

async fn forward_http_exchange_on_stream<C, U>(
    client: &mut C,
    upstream: &mut U,
    req: ParsedHttpHead,
    req_body: Vec<u8>,
    host: &str,
    origin_path: &str,
) -> Result<bool, String>
where
    C: AsyncRead + AsyncWrite + Unpin,
    U: AsyncRead + AsyncWrite + Unpin,
{
    let is_upgrade = get_header(&req.headers, "upgrade").is_some();

    // 3. Forward request upstream
    let mut up_req = format!("{} {} HTTP/1.1\r\n", req.method_or_status, origin_path);
    let mut has_host = false;
    for (k, v) in &req.headers {
        let kl = k.to_ascii_lowercase();
        if kl == "proxy-connection"
            || kl == "accept-encoding"
            || kl == "if-none-match"
            || kl == "if-modified-since"
            || kl == "content-length"
            || kl == "transfer-encoding"
            || kl == "expect"
            || (kl == "connection" && !is_upgrade)
        {
            continue;
        }
        if kl == "host" {
            has_host = true;
        }
        up_req.push_str(&format!("{k}: {v}\r\n"));
    }
    if !has_host {
        up_req.push_str(&format!("Host: {host}\r\n"));
    }
    up_req.push_str("Accept-Encoding: gzip, deflate, identity\r\n");
    if !req_body.is_empty()
        || matches!(
            req.method_or_status.to_ascii_uppercase().as_str(),
            "POST" | "PUT" | "PATCH"
        )
    {
        up_req.push_str(&format!("Content-Length: {}\r\n", req_body.len()));
    }
    if !is_upgrade {
        up_req.push_str("Connection: close\r\n");
    }
    up_req.push_str("\r\n");

    upstream
        .write_all(up_req.as_bytes())
        .await
        .map_err(|e| format!("Upstream write error: {e}"))?;
    if !req_body.is_empty() {
        upstream
            .write_all(&req_body)
            .await
            .map_err(|e| format!("Upstream body write error: {e}"))?;
    }
    upstream
        .flush()
        .await
        .map_err(|e| format!("Upstream flush error: {e}"))?;

    // 4. Read upstream HTTP response head (nunca fecha em silêncio com 0 bytes!)
    let res = read_http_head(upstream)
        .await
        .map_err(|e| format!("Upstream response read error: {e}"))?
        .ok_or_else(|| "Upstream closed connection without response (prevents ERR_EMPTY_RESPONSE)".to_string())?;

    if res.status_code == 101 {
        let mut raw_head = format!(
            "{} {} {}\r\n",
            res.method_or_status, res.status_code, res.target_or_reason
        );
        for (k, v) in &res.headers {
            raw_head.push_str(&format!("{k}: {v}\r\n"));
        }
        raw_head.push_str("\r\n");
        client
            .write_all(raw_head.as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        if !res.body_start.is_empty() {
            client
                .write_all(&res.body_start)
                .await
                .map_err(|e| e.to_string())?;
        }
        client.flush().await.map_err(|e| e.to_string())?;
        let _ = tokio::io::copy_bidirectional(client, upstream).await;
        return Ok(false);
    }

    let is_head_req = req.method_or_status.eq_ignore_ascii_case("HEAD");
    let has_no_body = is_head_req
        || res.status_code == 204
        || res.status_code == 304
        || (res.status_code >= 100 && res.status_code < 200);

    let content_type = get_header(&res.headers, "content-type")
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_html = res.status_code == 200 && !is_head_req && content_type.contains("text/html");
    let is_json = res.status_code == 200 && !is_head_req && content_type.contains("json");
    let is_lutris_api_games = is_json && is_lutris_api_games_request(host, origin_path);
    let is_steam_json = is_json && is_steam_store_json_request(host, origin_path);
    let active_filters_for_json = if is_lutris_api_games || is_steam_json {
        let f = db::get_focus_filters();
        has_launcher_rules(&f).then_some(f)
    } else {
        None
    };

    if let Some(filters) = active_filters_for_json {
        let (raw_body, _) =
            read_body_bytes(upstream, &res.body_start, &res.headers, true, MAX_HTML_BODY_BYTES).await?;
        let encoding = get_header(&res.headers, "content-encoding")
            .unwrap_or("")
            .to_ascii_lowercase();
        let decoded = decode_body_bytes(raw_body, &encoding);
        let out_body = if is_lutris_api_games {
            filter_lutris_api_games_json(&decoded, &filters)
                .await
                .unwrap_or(decoded)
        } else {
            filter_steam_store_json(&decoded, &filters)
                .await
                .unwrap_or(decoded)
        };

        let mut out_head = format!(
            "{} {} {}\r\n",
            res.method_or_status, res.status_code, res.target_or_reason
        );
        for (k, v) in &res.headers {
            let kl = k.to_ascii_lowercase();
            if matches!(
                kl.as_str(),
                "content-length" | "content-encoding" | "transfer-encoding" | "connection" | "etag" | "alt-svc" | "cache-control"
            ) {
                continue;
            }
            out_head.push_str(&format!("{k}: {v}\r\n"));
        }
        out_head.push_str("Cache-Control: no-store, max-age=0\r\n");
        out_head.push_str(&format!("Content-Length: {}\r\n", out_body.len()));
        out_head.push_str("Connection: close\r\n\r\n");
        client
            .write_all(out_head.as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        client.write_all(&out_body).await.map_err(|e| e.to_string())?;
        client.flush().await.map_err(|e| e.to_string())?;
        return Ok(false);
    }

    if has_no_body || !is_html || crate::self_guard::is_chronos_target(host) {
        // Stream non-HTML responses untouched so videos/binaries never buffer needlessly.
        let mut raw_head = format!(
            "{} {} {}\r\n",
            res.method_or_status, res.status_code, res.target_or_reason
        );
        for (k, v) in &res.headers {
            if k.eq_ignore_ascii_case("connection") || k.eq_ignore_ascii_case("alt-svc") {
                continue;
            }
            raw_head.push_str(&format!("{k}: {v}\r\n"));
        }
        raw_head.push_str("Connection: close\r\n\r\n");
        client
            .write_all(raw_head.as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        if !has_no_body {
            if !res.body_start.is_empty() {
                client
                    .write_all(&res.body_start)
                    .await
                    .map_err(|e| e.to_string())?;
            }
            let _ = tokio::io::copy(upstream, client).await;
        }
        client.flush().await.map_err(|e| e.to_string())?;
        return Ok(false);
    }

    // 5. Buffer, decode, and inject HTML response
    let (raw_body, _) =
        read_body_bytes(upstream, &res.body_start, &res.headers, true, MAX_HTML_BODY_BYTES).await?;
    let encoding = get_header(&res.headers, "content-encoding")
        .unwrap_or("")
        .to_ascii_lowercase();
    let decoded_bytes = decode_body_bytes(raw_body, &encoding);

    let html_str = String::from_utf8_lossy(&decoded_bytes);
    let filters = db::get_focus_filters();
    if let Some((title, reason)) =
        check_steam_html_single_game_block(host, origin_path, &html_str, &filters)
    {
        let full_url = format!("https://{host}{origin_path}");
        let blocked_html = crate::local_api::render_launcher_blocked_html(&title, &reason, &full_url, true);
        send_simple_response(
            client,
            "200 OK",
            "text/html; charset=utf-8",
            &[("Cache-Control", "no-store, max-age=0")],
            blocked_html.as_bytes(),
        )
        .await?;
        return Ok(false);
    }

    let nonce = generate_nonce();
    // Only full documents get the runtime: AJAX HTML fragments (Steam store search,
    // infinite scroll) are executed by jQuery and would each mount another pill.
    let injected_html = if is_full_html_document(&html_str) {
        let extra_css = if is_steam_store_host(host) && has_launcher_rules(&filters) {
            build_steam_ssr_hide_css(&html_str, &filters).await
        } else {
            String::new()
        };
        inject_html_with_extra_css(&html_str, host, &filters, &nonce, &extra_css)
    } else if is_steam_store_host(host) && has_launcher_rules(&filters) {
        filter_steam_html_fragment(&html_str, &filters)
            .await
            .unwrap_or_else(|| html_str.to_string())
    } else {
        html_str.to_string()
    };
    let injected_bytes = injected_html.as_bytes();

    let mut out_head = format!(
        "{} {} {}\r\n",
        res.method_or_status, res.status_code, res.target_or_reason
    );
    for (k, v) in &res.headers {
        let kl = k.to_ascii_lowercase();
        if kl == "content-length"
            || kl == "content-encoding"
            || kl == "transfer-encoding"
            || kl == "connection"
            || kl == "etag"
            || kl == "cache-control"
            || kl == "alt-svc"
        {
            continue;
        }
        if kl == "content-security-policy" {
            let patched = patch_csp_header(v, &nonce);
            out_head.push_str(&format!("{k}: {patched}\r\n"));
            continue;
        }
        out_head.push_str(&format!("{k}: {v}\r\n"));
    }
    out_head.push_str("Cache-Control: no-store, max-age=0\r\n");
    out_head.push_str(&format!("Content-Length: {}\r\n", injected_bytes.len()));
    out_head.push_str("Connection: close\r\n\r\n");

    client
        .write_all(out_head.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    client
        .write_all(injected_bytes)
        .await
        .map_err(|e| e.to_string())?;
    client.flush().await.map_err(|e| e.to_string())?;
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// L-FILE-06 (Claude 14/12): proxy subiu antes do cofre restaurar a CA → gerou CA nova só na memória; o cofre gravou
    /// de volta a CA confiada e o proxy seguiu assinando com a outra (UnknownCA em todo HTTPS até reiniciar).
    #[test]
    fn ca_restored_on_disk_after_start_is_picked_up_without_restart() {
        let base = std::env::temp_dir().join(format!("chronos_ca_reload_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let running_dir = base.join("running");
        let trusted_dir = base.join("trusted");
        let other_dir = base.join("other");
        let ca = CertAuthority::load_or_create(&running_dir).unwrap();
        let trusted = CertAuthority::load_or_create(&trusted_dir).unwrap();
        let other = CertAuthority::load_or_create(&other_dir).unwrap();
        assert_ne!(ca.current_ca_der(), trusted.current_ca_der());
        let _ = ca.server_config_for_host("cached.example").unwrap();

        // (a) par válido restaurado no disco → passa a valer (sem reiniciar), cache de folhas limpo.
        std::thread::sleep(std::time::Duration::from_millis(20));
        for f in ["chronos-proxy-ca.crt", "chronos-proxy-ca.key"] {
            std::fs::copy(trusted_dir.join(f), running_dir.join(f)).unwrap();
        }
        ca.force_disk_check_for_test();
        let _ = ca.server_config_for_host("cached.example").unwrap();
        assert_eq!(ca.current_ca_der(), trusted.current_ca_der(), "CA restaurada no disco deve ser usada");
        assert!(ca.leaf_cache_len() <= 1, "folhas da CA antiga devem sair do cache");

        // (b) par inconsistente (crt de uma CA, chave de outra) → ignora e mantém a atual.
        std::fs::copy(other_dir.join("chronos-proxy-ca.crt"), running_dir.join("chronos-proxy-ca.crt")).unwrap();
        ca.force_disk_check_for_test();
        let _ = ca.server_config_for_host("x.example").unwrap();
        assert_eq!(ca.current_ca_der(), trusted.current_ca_der(), "par crt/chave inconsistente não pode trocar a CA");

        // (c) arquivos apagados → mantém a CA atual (não gera outra).
        let _ = std::fs::remove_file(running_dir.join("chronos-proxy-ca.crt"));
        ca.force_disk_check_for_test();
        let _ = ca.server_config_for_host("y.example").unwrap();
        assert_eq!(ca.current_ca_der(), trusted.current_ca_der());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_ca_creation_and_leaf_minting() {
        let temp_dir = std::env::temp_dir().join(format!("chronos_ca_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp_dir);

        let ca = CertAuthority::load_or_create(&temp_dir).expect("CA creation failed");
        assert!(temp_dir.join("chronos-proxy-ca.crt").exists());
        assert!(temp_dir.join("chronos-proxy-ca.key").exists());

        // Verify persistence reloads cleanly
        let ca2 = CertAuthority::load_or_create(&temp_dir).expect("CA reload failed");
        assert_eq!(ca.current_ca_der(), ca2.current_ca_der());

        // Mint leaf cert for YouTube
        let cfg = ca2
            .server_config_for_host("www.youtube.com")
            .expect("Leaf server config failed");
        assert_eq!(cfg.alpn_protocols, vec![b"http/1.1".to_vec()]);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_runtime_injected_only_into_full_documents_once() {
        assert!(is_full_html_document("<!DOCTYPE html><html><body>x</body></html>"));
        assert!(is_full_html_document("  <html lang=pt>"));
        assert!(!is_full_html_document("<div class=\"search_result_row\"><script>x()</script></div>"));
        let f = db::FocusFilters::default();
        let out = inject_html("<html><head></head><body></body></html>", "store.steampowered.com", &f, "n1");
        assert!(out.contains("window.__chronosProxyRuntime"), "runtime guards against running twice");
    }

    #[test]
    fn test_maps_and_api_hosts_pass_through_even_with_global_detox() {
        let filters = db::FocusFilters { global_block_notifications: true, ..Default::default() };
        let empty = HashSet::new();
        for h in ["streetviewpixels-pa.googleapis.com", "maps.googleapis.com", "lh3.googleusercontent.com", "khms0.google.com", "mt1.google.com"] {
            assert!(!should_intercept_host(h, &filters, &[], &empty), "{h} must pass through");
        }
        assert!(should_intercept_host("example.com", &filters, &[], &empty), "pages still intercepted for detox");
        for h in ["www.google.com", "www.google.com.br", "maps.google.com", "google.de"] {
            assert!(!should_intercept_host(h, &filters, &[], &empty), "{h}: detox alone must not intercept Google");
        }
    }

    #[test]
    fn test_selective_interception_rules() {
        let mut f = db::FocusFilters::default();
        let pinned = HashSet::new();
        let rules = vec![engine::SiteStatusItem {
            entity_id: "custom-site".to_string(),
            display_name: "Custom Site".to_string(),
            target_type: "SITE".to_string(),
            pattern: "news.ycombinator.com".to_string(),
            daily_quota_seconds: 600,
            consumed_seconds: 0,
            remaining_seconds: 600,
            is_blocked: false,
            emergency_tokens_remaining: 1,
            is_weekend: false,
            weekend_quota_seconds: None,
            breath_seconds: 0,
            is_active_day: true,
            is_whitelisted: false,
        }];

        // Core distraction & rule-matched domains intercepted even with global detox OFF
        assert!(should_intercept_host("www.youtube.com", &f, &rules, &pinned));
        assert!(should_intercept_host("news.ycombinator.com", &f, &rules, &pinned));

        // Video CDNs / Mozilla / Auth always bypassed
        assert!(!should_intercept_host("rr2---sn-4g5e.googlevideo.com", &f, &rules, &pinned));
        assert!(!should_intercept_host("addons.mozilla.org", &f, &rules, &pinned));
        assert!(!should_intercept_host("accounts.google.com", &f, &rules, &pinned));

        // Random site NOT intercepted when Global Detox is OFF
        assert!(!should_intercept_host("example.org", &f, &rules, &pinned));

        // Random site intercepted when global grayscale is ON (while CDNs stay bypassed)
        f.global_grayscale = true;
        assert!(should_intercept_host("example.org", &f, &rules, &pinned));
        assert!(!should_intercept_host("i.ytimg.com", &f, &rules, &pinned));

        // Launcher store domains intercepted only when launcher filters are enabled + have rules
        assert!(!should_intercept_host("store.steampowered.com", &db::FocusFilters::default(), &[], &pinned));
        let mut lf = db::FocusFilters::default();
        lf.launcher_filter_enabled = true;
        lf.launcher_blocked_tags = vec!["RPG".to_string()];
        assert!(should_intercept_host("store.steampowered.com", &lf, &[], &pinned));
        assert!(should_intercept_host("steamcommunity.com", &lf, &[], &pinned));
        assert!(should_intercept_host("store.epicgames.com", &lf, &[], &pinned));
        assert!(should_intercept_host("www.gog.com", &lf, &[], &pinned));
        assert!(should_intercept_host("supergiant.itch.io", &lf, &[], &pinned));
        assert!(!should_intercept_host("login.steampowered.com", &lf, &[], &pinned));
        assert!(!should_intercept_host("shared.fastly.steamstatic.com", &lf, &[], &pinned));

        // URL hints for Steam store/guides/discussions/artwork + Epic/GOG/Itch + search
        assert_eq!(
            extract_single_game_hint_from_url("store.steampowered.com", "/app/730/CounterStrike_2/"),
            Some((Some(730), "CounterStrike 2".to_string(), vec![]))
        );
        assert_eq!(
            extract_single_game_hint_from_url("steamcommunity.com", "/app/730/discussions/"),
            Some((Some(730), "".to_string(), vec![]))
        );
        assert_eq!(
            extract_single_game_hint_from_url("steamcommunity.com", "/sharedfiles/filedetails/?id=1&appid=570"),
            Some((Some(570), "".to_string(), vec![]))
        );
        assert_eq!(
            extract_single_game_hint_from_url("store.epicgames.com", "/en-US/p/hades"),
            Some((None, "hades".to_string(), vec![]))
        );
        assert_eq!(
            extract_single_game_hint_from_url("www.gog.com", "/en/game/hollow_knight"),
            Some((None, "hollow knight".to_string(), vec![]))
        );
        assert_eq!(
            extract_single_game_hint_from_url(
                "store.steampowered.com",
                "/login/?redir=app%2F339800%2FHuniePop%2F&snr=1"
            ),
            Some((Some(339800), "HuniePop".to_string(), vec![]))
        );
        assert!(is_never_pinned_bypass_host("store.steampowered.com"));
        assert!(is_never_pinned_bypass_host("steamcommunity.com"));
        assert!(is_never_pinned_bypass_host("www.youtube.com"));
        assert!(!is_never_pinned_bypass_host("example.org"));

        let tag_page_hit = steam_api::run_async_blocking(async {
            let mut f = db::FocusFilters::default();
            f.launcher_filter_enabled = true;
            f.launcher_blocked_tags = vec!["NSFW".to_string()];
            check_launcher_page_block("store.steampowered.com", "/tags/en/Hentai/", &f).await
        });
        assert!(tag_page_hit.is_some(), "Tag hub /tags/en/Hentai/ must be blocked when NSFW is blocked");

        let search_tag_hit = steam_api::run_async_blocking(async {
            let mut f = db::FocusFilters::default();
            f.launcher_filter_enabled = true;
            f.launcher_blocked_tags = vec!["Hentai".to_string()];
            check_launcher_page_block("store.steampowered.com", "/search/?tags=9130", &f).await
        });
        assert!(search_tag_hit.is_some(), "Steam /search/?tags=9130 must be blocked for Hentai tag");
    }

    #[test]
    fn test_csp_patching_and_html_injection() {
        let csp = "default-src 'self'; script-src 'strict-dynamic' https://www.youtube.com; style-src https://s.ytimg.com; connect-src https://api.youtube.com";
        let patched = patch_csp_header(csp, "chronos_test123");
        assert!(patched.contains("'nonce-chronos_test123'"));
        assert!(patched.contains("connect-src https://api.youtube.com 'self'"));

        // Must NOT inject nonce into default-src/style-src when 'unsafe-inline' is active without nonce
        let csp_inline_styles = "default-src 'self' 'unsafe-inline'; script-src 'self'";
        let patched_inline = patch_csp_header(csp_inline_styles, "chronos_test123");
        assert!(
            patched_inline.contains("default-src 'self' 'unsafe-inline';"),
            "default-src was unexpectedly altered: {patched_inline}"
        );
        assert!(
            patched_inline.contains("script-src 'self' 'nonce-chronos_test123'"),
            "script-src missing nonce: {patched_inline}"
        );

        let csp_yt_style = "default-src 'self'; style-src 'unsafe-inline' https://s.ytimg.com";
        let patched_yt = patch_csp_header(csp_yt_style, "chronos_test123");
        assert!(
            patched_yt.contains("style-src 'unsafe-inline' https://s.ytimg.com"),
            "style-src unsafe-inline was invalidated: {patched_yt}"
        );
        assert!(
            patched_yt.contains("script-src 'self' 'nonce-chronos_test123'"),
            "missing synthesized script-src: {patched_yt}"
        );

        let mut f = db::FocusFilters::default();
        f.yt_block_comments = true;
        f.global_grayscale = true;
        let html = "<!doctype html><html><HEAD lang=\"en\"><title>YT</title></HEAD><body></body></html>";
        let out = inject_html(html, "www.youtube.com", &f, "chronos_test123");
        assert!(out.contains("<style id=\"chronos-focus-css\" nonce=\"chronos_test123\">"));
        assert!(out.contains("ytd-comments"));
        assert!(out.contains("chronos-grayscale"));
        assert!(out.contains("ChronosFocusCore"));
        // Inserted directly after <HEAD lang="en">
        let head_end = out.find("<HEAD lang=\"en\">").unwrap() + "<HEAD lang=\"en\">".len();
        assert!(out[head_end..].starts_with("<style id=\"chronos-focus-css\""));
    }

    #[test]
    fn test_focus_filters_legacy_isolation_in_db() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp_dir = std::env::temp_dir().join(format!("chronos_ff_iso_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let db_path = tmp_dir.join("test.db");
        db::init_db(db_path.to_str().unwrap()).unwrap();

        // Inject dirty legacy booleans directly into SQLite
        {
            let conn = db::get_conn().lock();
            conn.execute(
                "INSERT OR REPLACE INTO app_config (key, value, updated_at_utc) VALUES ('focus_filters', ?1, 0)",
                [r#"{"block_shorts":true,"grayscale_mode":true,"educational_only":true,"block_feed":true,"block_comments":true,"block_notifications":true,"yt_block_shorts":true,"yt_educational_mode":false,"yt_block_sidebar":false,"yt_block_comments":false,"ig_block_reels":true,"ig_block_feed":false,"ig_block_comments":false,"tt_block_feed":true,"rd_block_feed":false,"rd_block_comments":false,"tw_block_feed":false,"tw_block_trends":false,"li_block_feed":false,"global_grayscale":false,"global_block_notifications":false}"#],
            ).unwrap();
        }

        let loaded = db::get_focus_filters();
        assert!(!loaded.block_shorts);
        assert!(!loaded.block_comments);
        assert!(!loaded.block_feed);
        assert!(!loaded.educational_only);
        assert!(!loaded.yt_block_comments);
        assert!(!loaded.yt_educational_mode);
        assert!(!loaded.global_grayscale);
        assert!(!loaded.grayscale_mode);
        assert!(!loaded.global_block_notifications);
        assert!(!loaded.block_notifications);
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn test_youtube_playables_redirect_and_css() {
        let mut f = db::FocusFilters::default();
        assert!(f.yt_block_playables);
        assert_eq!(
            check_focus_redirect("www.youtube.com", "/playables", &f).as_deref(),
            Some("https://www.youtube.com/")
        );
        assert_eq!(
            check_focus_redirect("www.youtube.com", "/playables/abc?foo=1", &f).as_deref(),
            Some("https://www.youtube.com/")
        );
        assert!(build_initial_css("www.youtube.com", &f).contains("/playables"));
        assert_eq!(focus_filters_json_value(&f)["ytBlockPlayables"], serde_json::json!(true));

        f.yt_block_playables = false;
        assert_eq!(check_focus_redirect("www.youtube.com", "/playables", &f), None);
        assert!(!build_initial_css("www.youtube.com", &f).contains("/playables"));
    }

    #[test]
    fn test_proxy_end_to_end_connect_injection_and_redirect() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
        let pid = std::process::id();
        let tmp_dir = std::env::temp_dir().join(format!("chronos_proxy_e2e_{pid}"));
        let db_path = tmp_dir.join("test.db");
        let ca_dir = tmp_dir.join("ca");
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&ca_dir).unwrap();

        db::init_db(db_path.to_str().unwrap()).unwrap();
        let mut f = db::FocusFilters::default();
        f.yt_block_shorts = true;
        f.yt_block_comments = true;
        f.global_grayscale = true;
        db::set_focus_filters(&f);
        engine::save_rule(
            "youtube.com",
            "YouTube",
            3600,
            "SELF_CONTROL",
            "SITE",
            "youtube.com",
            None,
            None,
        )
        .unwrap();

        // Spin up a mock HTTPS origin server with self-signed test cert for www.youtube.com
        let origin_ca = CertAuthority::load_or_create(&tmp_dir.join("origin_ca")).unwrap();
        let origin_cfg = origin_ca.server_config_for_host("www.youtube.com").unwrap();
        let origin_acceptor = TlsAcceptor::from(origin_cfg);
        let origin_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin_addr = origin_listener.local_addr().unwrap();

        tokio::spawn(async move {
            while let Ok((tcp, _)) = origin_listener.accept().await {
                let acc = origin_acceptor.clone();
                tokio::spawn(async move {
                    if let Ok(mut tls) = acc.accept(tcp).await {
                        let mut buf = [0u8; 4096];
                        let _ = tls.read(&mut buf).await;
                        let body = "<html><head><title>YouTube</title></head><body><div id=\"comments\">hi</div></body></html>";
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Security-Policy: script-src 'strict-dynamic'; style-src 'self'\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = tls.write_all(resp.as_bytes()).await;
                        let _ = tls.flush().await;
                        let _ = tls.shutdown().await;
                    }
                });
            }
        });

        let origin_ca_pem = std::fs::read(tmp_dir.join("origin_ca/chronos-proxy-ca.crt")).unwrap();
        let mut host_map = HashMap::new();
        host_map.insert("www.youtube.com".to_string(), origin_addr.to_string());

        let proxy_cfg = ProxyConfig {
            bind_addr: "127.0.0.1:0".to_string(),
            ca_dir: ca_dir.clone(),
            host_map,
            extra_upstream_ca_pem: Some(origin_ca_pem),
        };
        let proxy_addr = spawn_proxy_for_test(proxy_cfg).await.unwrap();

        // Build client TLS connector trusting proxy's generated CA
        let proxy_ca_pem = std::fs::read(ca_dir.join("chronos-proxy-ca.crt")).unwrap();
        let mut root_store = RootCertStore::empty();
        let mut cur = std::io::Cursor::new(&proxy_ca_pem);
        for c in rustls_pki_types::CertificateDer::pem_reader_iter(&mut cur).filter_map(Result::ok) {
            root_store.add(c).unwrap();
        }
        let client_tls_cfg = ClientConfig::builder()
            .with_root_certificates(root_store)
            .with_no_client_auth();
        let client_connector = TlsConnector::from(Arc::new(client_tls_cfg));

        // 1. Test /watch HTML injection + CSP nonce patching
        let mut stream = TcpStream::connect(proxy_addr).await.unwrap();
        stream
            .write_all(b"CONNECT www.youtube.com:443 HTTP/1.1\r\nHost: www.youtube.com:443\r\n\r\n")
            .await
            .unwrap();
        let mut connect_buf = [0u8; 256];
        let n = stream.read(&mut connect_buf).await.unwrap();
        assert!(std::str::from_utf8(&connect_buf[..n]).unwrap().contains("200 Connection Established"));

        let mut tls_stream = client_connector
            .connect(ServerName::try_from("www.youtube.com".to_string()).unwrap(), stream)
            .await
            .unwrap();
        tls_stream
            .write_all(b"GET /watch?v=test HTTP/1.1\r\nHost: www.youtube.com\r\nAccept: text/html\r\n\r\n")
            .await
            .unwrap();
        let mut resp_bytes = Vec::new();
        tls_stream.read_to_end(&mut resp_bytes).await.unwrap();
        let resp_str = String::from_utf8_lossy(&resp_bytes);
        assert!(resp_str.contains("200 OK"));
        assert!(resp_str.contains("'nonce-chronos_"));
        assert!(resp_str.contains("chronos-focus-css"));
        assert!(resp_str.contains("ytd-comments"));
        assert!(resp_str.contains("chronos-grayscale"));

        // 2. Test /shorts/abc focus redirect (302 -> /)
        let mut stream2 = TcpStream::connect(proxy_addr).await.unwrap();
        stream2
            .write_all(b"CONNECT www.youtube.com:443 HTTP/1.1\r\nHost: www.youtube.com:443\r\n\r\n")
            .await
            .unwrap();
        let _ = stream2.read(&mut connect_buf).await.unwrap();
        let mut tls_stream2 = client_connector
            .connect(ServerName::try_from("www.youtube.com".to_string()).unwrap(), stream2)
            .await
            .unwrap();
        tls_stream2
            .write_all(b"GET /shorts/abc HTTP/1.1\r\nHost: www.youtube.com\r\nAccept: text/html\r\n\r\n")
            .await
            .unwrap();
        let mut redir_bytes = Vec::new();
        tls_stream2.read_to_end(&mut redir_bytes).await.unwrap();
        let redir_str = String::from_utf8_lossy(&redir_bytes);
        assert!(redir_str.contains("302 Found"));
        assert!(redir_str.contains("Location: https://www.youtube.com/"));

        // 3. Test virtual /__chronos_api__/focus-filters
        let mut stream3 = TcpStream::connect(proxy_addr).await.unwrap();
        stream3
            .write_all(b"CONNECT www.youtube.com:443 HTTP/1.1\r\nHost: www.youtube.com:443\r\n\r\n")
            .await
            .unwrap();
        let _ = stream3.read(&mut connect_buf).await.unwrap();
        let mut tls_stream3 = client_connector
            .connect(ServerName::try_from("www.youtube.com".to_string()).unwrap(), stream3)
            .await
            .unwrap();
        tls_stream3
            .write_all(b"GET /__chronos_api__/focus-filters HTTP/1.1\r\nHost: www.youtube.com\r\n\r\n")
            .await
            .unwrap();
        let mut api_bytes = Vec::new();
        tls_stream3.read_to_end(&mut api_bytes).await.unwrap();
        let api_str = String::from_utf8_lossy(&api_bytes);
        assert!(api_str.contains("\"ytBlockComments\":true"));
        assert!(api_str.contains("\"globalGrayscale\":true"));
        assert!(resp_str.contains("chronos-focus-hud"));

        // 4. Test virtual /__chronos_api__/heartbeat returning HUD remainingSeconds
        let mut stream4 = TcpStream::connect(proxy_addr).await.unwrap();
        stream4
            .write_all(b"CONNECT www.youtube.com:443 HTTP/1.1\r\nHost: www.youtube.com:443\r\n\r\n")
            .await
            .unwrap();
        let _ = stream4.read(&mut connect_buf).await.unwrap();
        let mut tls_stream4 = client_connector
            .connect(ServerName::try_from("www.youtube.com".to_string()).unwrap(), stream4)
            .await
            .unwrap();
        let hb_body = r#"{"url":"https://www.youtube.com/watch?v=test","title":"YouTube"}"#;
        let hb_req = format!(
            "POST /__chronos_api__/heartbeat HTTP/1.1\r\nHost: www.youtube.com\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            hb_body.len(),
            hb_body
        );
        tls_stream4.write_all(hb_req.as_bytes()).await.unwrap();
        let mut hb_bytes = Vec::new();
        tls_stream4.read_to_end(&mut hb_bytes).await.unwrap();
        let hb_str = String::from_utf8_lossy(&hb_bytes);
        assert!(hb_str.contains("\"matched\":true"));
        assert!(hb_str.contains("\"remainingSeconds\""));
        assert!(hb_str.contains("\"displayName\":\"YouTube\""));

        // 5. Test POST /__chronos_api__/focus-filters persists changes & GET /__chronos_api__/status returns sites
        let mut stream5 = TcpStream::connect(proxy_addr).await.unwrap();
        stream5
            .write_all(b"CONNECT www.youtube.com:443 HTTP/1.1\r\nHost: www.youtube.com:443\r\n\r\n")
            .await
            .unwrap();
        let _ = stream5.read(&mut connect_buf).await.unwrap();
        let mut tls_stream5 = client_connector
            .connect(ServerName::try_from("www.youtube.com".to_string()).unwrap(), stream5)
            .await
            .unwrap();
        let post_filters = r#"{"ytBlockShorts":true,"globalGrayscale":false,"ytEducationalMode":true}"#;
        let post_req = format!(
            "POST /__chronos_api__/focus-filters HTTP/1.1\r\nHost: www.youtube.com\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            post_filters.len(),
            post_filters
        );
        tls_stream5.write_all(post_req.as_bytes()).await.unwrap();
        let mut post_bytes = Vec::new();
        tls_stream5.read_to_end(&mut post_bytes).await.unwrap();
        let post_str = String::from_utf8_lossy(&post_bytes);
        assert!(post_str.contains("\"success\":true"));
        assert!(post_str.contains("\"ytEducationalMode\":true"));
        assert!(post_str.contains("\"globalGrayscale\":false"));
        assert!(db::get_focus_filters().yt_educational_mode);
        assert!(!db::get_focus_filters().global_grayscale);

        let mut stream6 = TcpStream::connect(proxy_addr).await.unwrap();
        stream6
            .write_all(b"CONNECT www.youtube.com:443 HTTP/1.1\r\nHost: www.youtube.com:443\r\n\r\n")
            .await
            .unwrap();
        let _ = stream6.read(&mut connect_buf).await.unwrap();
        let mut tls_stream6 = client_connector
            .connect(ServerName::try_from("www.youtube.com".to_string()).unwrap(), stream6)
            .await
            .unwrap();
        tls_stream6
            .write_all(b"GET /__chronos_api__/status HTTP/1.1\r\nHost: www.youtube.com\r\n\r\n")
            .await
            .unwrap();
        let mut st_bytes = Vec::new();
        tls_stream6.read_to_end(&mut st_bytes).await.unwrap();
        let st_str = String::from_utf8_lossy(&st_bytes);
        assert!(st_str.contains("\"sites\""));
        assert!(st_str.contains("\"entityId\":\"youtube.com\""));
        assert!(st_str.contains("\"primaryLanguage\""));
        assert!(st_str.contains("\"tagDisplayMap\""));

        // 5b. Test virtual /__chronos_api__/launchers/autocomplete?kind=tag returns localized tag suggestions
        let mut stream_ac = TcpStream::connect(proxy_addr).await.unwrap();
        stream_ac
            .write_all(b"CONNECT www.youtube.com:443 HTTP/1.1\r\nHost: www.youtube.com:443\r\n\r\n")
            .await
            .unwrap();
        let _ = stream_ac.read(&mut connect_buf).await.unwrap();
        let mut tls_ac = client_connector
            .connect(ServerName::try_from("www.youtube.com".to_string()).unwrap(), stream_ac)
            .await
            .unwrap();
        tls_ac
            .write_all(b"GET /__chronos_api__/launchers/autocomplete?kind=tag&q=nsfw HTTP/1.1\r\nHost: www.youtube.com\r\n\r\n")
            .await
            .unwrap();
        let mut ac_bytes = Vec::new();
        tls_ac.read_to_end(&mut ac_bytes).await.unwrap();
        let ac_str = String::from_utf8_lossy(&ac_bytes);
        assert!(ac_str.contains("\"canonicalEn\":\"NSFW\""), "Expected canonical NSFW in: {ac_str}");
        assert!(ac_str.contains("Conte"), "Expected localized PT-BR display name in: {ac_str}");

        // 6. Test steamloopback.host & infra hosts never MITM'd even with global_grayscale
        let mut gf = db::FocusFilters::default();
        gf.global_grayscale = true;
        assert!(!should_intercept_host("steamloopback.host", &gf, &[], &HashSet::new()));
        assert!(!should_intercept_host("api.steampowered.com", &gf, &[], &HashSet::new()));
        assert!(should_intercept_host("store.steampowered.com", &gf, &[], &HashSet::new()));

        let _ = std::fs::remove_dir_all(&tmp_dir);
        });
    }

    #[test]
    fn test_proxy_returns_502_instead_of_empty_response_on_upstream_failure() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let pid = std::process::id();
            let tmp_dir = std::env::temp_dir().join(format!("chronos_proxy_502_{pid}"));
            let db_path = tmp_dir.join("test.db");
            let ca_dir = tmp_dir.join("ca");
            let _ = std::fs::remove_dir_all(&tmp_dir);
            std::fs::create_dir_all(&ca_dir).unwrap();

            db::init_db(db_path.to_str().unwrap()).unwrap();
            let mut f = db::FocusFilters::default();
            f.global_grayscale = true;
            db::set_focus_filters(&f);

            // Bind a dead port cleanly by picking ephemeral port and immediately dropping listener
            let dead_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let dead_addr = dead_listener.local_addr().unwrap();
            drop(dead_listener);

            let mut host_map = HashMap::new();
            host_map.insert("store.steampowered.com".to_string(), dead_addr.to_string());
            let proxy_cfg = ProxyConfig {
                bind_addr: "127.0.0.1:0".to_string(),
                ca_dir: ca_dir.clone(),
                host_map,
                extra_upstream_ca_pem: None,
            };
            let proxy_addr = spawn_proxy_for_test(proxy_cfg).await.unwrap();

            let proxy_ca_pem = std::fs::read(ca_dir.join("chronos-proxy-ca.crt")).unwrap();
            let mut root_store = RootCertStore::empty();
            let mut cur = std::io::Cursor::new(&proxy_ca_pem);
            for c in rustls_pki_types::CertificateDer::pem_reader_iter(&mut cur).filter_map(Result::ok) {
                root_store.add(c).unwrap();
            }
            let client_tls_cfg = ClientConfig::builder()
                .with_root_certificates(root_store)
                .with_no_client_auth();
            let client_connector = TlsConnector::from(Arc::new(client_tls_cfg));

            let mut stream = TcpStream::connect(proxy_addr).await.unwrap();
            stream
                .write_all(b"CONNECT store.steampowered.com:443 HTTP/1.1\r\nHost: store.steampowered.com:443\r\n\r\n")
                .await
                .unwrap();
            let mut connect_buf = [0u8; 256];
            let n = stream.read(&mut connect_buf).await.unwrap();
            assert!(std::str::from_utf8(&connect_buf[..n]).unwrap().contains("200 Connection Established"));

            let mut tls_stream = client_connector
                .connect(ServerName::try_from("store.steampowered.com".to_string()).unwrap(), stream)
                .await
                .unwrap();
            tls_stream
                .write_all(b"GET /app/730/ HTTP/1.1\r\nHost: store.steampowered.com\r\n\r\n")
                .await
                .unwrap();
            let mut resp_bytes = Vec::new();
            tls_stream.read_to_end(&mut resp_bytes).await.unwrap();
            let resp_str = String::from_utf8_lossy(&resp_bytes);
            assert!(
                resp_str.contains("502 Bad Gateway"),
                "Expected explicit 502 instead of empty response (-324), got: {resp_str:?}"
            );

            let _ = std::fs::remove_dir_all(&tmp_dir);
        });
    }

    #[test]
    fn test_injected_html_propagates_anti_cheat_state_to_hud() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_proxy_ac_html_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        db::set_primary_language("pt-BR").unwrap();

        let mut filters = db::FocusFilters::default();
        filters.launcher_filter_enabled = true;
        filters.launcher_blocked_tags = vec!["Action".to_string()];
        db::set_focus_filters(&filters);

        engine::enable_anti_cheat("CHALLENGE", None).expect("enable ac");
        let html_active = inject_html(
            "<html><head></head><body><h1>Steam</h1></body></html>",
            "store.steampowered.com",
            &filters,
            "nonce123",
        );
        assert!(html_active.contains("var currentAntiCheatActive = true;"));
        assert!(html_active.contains("getAntiCheatActive: function() { return currentAntiCheatActive; }"));
        assert!(html_active.contains("hud.syncFilters(currentFilters, currentTagDisplayMap, currentPrimaryLanguage, currentAntiCheatActive)"));

        engine::disable_anti_cheat(&engine::current_challenge_text()).expect("disable ac");
        let html_off = inject_html(
            "<html><head></head><body><h1>Steam</h1></body></html>",
            "store.steampowered.com",
            &filters,
            "nonce123",
        );
        assert!(html_off.contains("var currentAntiCheatActive = false;"));

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn test_lutris_api_games_search_json_is_filtered() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_proxy_lutris_api_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        db::set_primary_language("pt-BR").unwrap();

        assert!(is_lutris_api_games_request("lutris.net", "/api/games?search=isaac&with-installers=True"));
        assert!(is_lutris_api_games_request("lutris.net", "/api/games/?search=isaac"));
        assert!(!is_lutris_api_games_request("lutris.net", "/api/games/hades"));
        assert!(!is_lutris_api_games_request("example.com", "/api/games?search=x"));

        let mut filters = db::FocusFilters::default();
        filters.launcher_filter_enabled = true;
        filters.launcher_blocked_tags = vec!["Roguelike".to_string()];
        db::set_focus_filters(&filters);
        steam_api::save_cached_metadata(
            "appid:250900",
            &steam_api::GameMetadata {
                app_id: Some(250900),
                title: "The Binding of Isaac: Rebirth".to_string(),
                tags: vec!["Roguelike".to_string()],
                genres: Vec::new(),
                categories: Vec::new(),
                source: "steam_browse_service".to_string(),
            },
        );
        steam_api::save_cached_metadata(
            &format!("title:{}", steam_api::normalize_match_text("Isaac Asimov Robots")),
            &steam_api::GameMetadata {
                app_id: None,
                title: "Isaac Asimov Robots".to_string(),
                tags: vec!["Puzzle".to_string()],
                genres: Vec::new(),
                categories: Vec::new(),
                source: "gamedb_igdb".to_string(),
            },
        );

        let body = br#"{"count":2,"next":null,"previous":null,"results":[
            {"id":1,"name":"The Binding of Isaac: Rebirth","slug":"the-binding-of-isaac-rebirth",
             "provider_games":[{"name":"x","slug":"250900","service":"steam"}]},
            {"id":2,"name":"Isaac Asimov Robots","slug":"isaac-asimov-robots","provider_games":[]}]}"#;
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let out = rt
            .block_on(filter_lutris_api_games_json(body, &filters))
            .expect("one result filtered");
        let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
        let names: Vec<&str> = v["results"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap()).collect();
        assert_eq!(names, vec!["Isaac Asimov Robots"]);
        assert_eq!(v["count"], 1);

        filters.launcher_blocked_tags = vec!["FPS".to_string()];
        assert!(rt.block_on(filter_lutris_api_games_json(body, &filters)).is_none());
        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn test_lutris_interception_and_multiprovider_page_block_label() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_proxy_lutris_block_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        db::set_primary_language("pt-BR").unwrap();

        let mut filters = db::FocusFilters::default();
        filters.launcher_filter_enabled = true;
        filters.launcher_blocked_tags = vec!["Roguelike".to_string()];
        db::set_focus_filters(&filters);

        assert!(should_intercept_host("lutris.net", &filters, &[], &HashSet::new()));

        steam_api::save_cached_metadata(
            &format!("title:{}", steam_api::normalize_match_text("Mock Lutris Roguelike")),
            &steam_api::GameMetadata {
                app_id: None,
                title: "Mock Lutris Roguelike".to_string(),
                tags: vec!["Roguelike".to_string()],
                genres: Vec::new(),
                categories: Vec::new(),
                source: "itch".to_string(),
            },
        );

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let blocked_reason = check_launcher_page_block(
                "lutris.net",
                "/games/mock-lutris-roguelike",
                &filters,
            )
            .await;
            let (blocked_title, reason) = blocked_reason.expect("expected block reason");
            assert_eq!(blocked_title, "Mock Lutris Roguelike");
            assert!(reason.contains("(Itch.io)"), "got: {reason}");
        });

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn test_steam_tags_unified_blocking_across_all_paths() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_proxy_steam_tags_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        db::set_primary_language("pt-BR").unwrap();

        struct EnvGuard(&'static [&'static str]);
        impl Drop for EnvGuard {
            fn drop(&mut self) {
                for k in self.0 {
                    std::env::remove_var(k);
                }
            }
        }
        let _env_guard = EnvGuard(&[
            "CHRONOS_STEAM_STORE_BASE",
            "CHRONOS_STEAM_API_BASE",
            "CHRONOS_GOG_CATALOG_BASE",
            "CHRONOS_GAMEDB_BASE",
            "CHRONOS_ITCH_BASE",
        ]);

        let mut filters = db::FocusFilters::default();
        filters.launcher_filter_enabled = true;
        filters.launcher_blocked_tags = vec!["Hentai".to_string()];
        db::set_focus_filters(&filters);

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let fail_mode = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let fail_srv = fail_mode.clone();

        rt.block_on(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let base = format!("http://127.0.0.1:{port}");
            std::env::set_var("CHRONOS_STEAM_STORE_BASE", &base);
            std::env::set_var("CHRONOS_STEAM_API_BASE", &base);
            std::env::set_var("CHRONOS_GOG_CATALOG_BASE", &base);
            std::env::set_var("CHRONOS_GAMEDB_BASE", &base);
            std::env::set_var("CHRONOS_ITCH_BASE", &base);

            let srv = tokio::spawn(async move {
                while let Ok((mut sock, _)) = listener.accept().await {
                    let is_fail = fail_srv.load(std::sync::atomic::Ordering::Relaxed);
                    tokio::spawn(async move {
                        let mut buf = [0u8; 4096];
                        let n = sock.read(&mut buf).await.unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let path = req
                            .lines()
                            .next()
                            .and_then(|l| l.split_whitespace().nth(1))
                            .unwrap_or("/");

                        let (status, ct, body): (&str, &str, String) = if is_fail {
                            ("503 Service Unavailable", "text/plain", "down".to_string())
                        } else if path.starts_with("/tagdata/populartags/") {
                            (
                                "200 OK",
                                "application/json",
                                r#"[{"tagid":19,"name":"Action"},{"tagid":1663,"name":"FPS"},{"tagid":9130,"name":"Hentai"}]"#.to_string(),
                            )
                        } else if path.starts_with("/IStoreBrowseService/GetItems/") {
                            let mut items = Vec::new();
                            if path.contains("339800") {
                                items.push(r#"{"appid":339800,"name":"HuniePop","tagids":[9130]}"#);
                            }
                            if path.contains("440") {
                                items.push(r#"{"appid":440,"name":"Team Fortress 2","tagids":[19,1663]}"#);
                            }
                            if path.contains("555111") {
                                items.push(r#"{"appid":555111,"name":"Clean Puzzle","tagids":[19]}"#);
                            }
                            (
                                "200 OK",
                                "application/json",
                                format!(r#"{{"response":{{"store_items":[{}]}}}}"#, items.join(",")),
                            )
                        } else {
                            ("200 OK", "application/json", "{}".to_string())
                        };

                        let resp = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = sock.write_all(resp.as_bytes()).await;
                    });
                }
            });

            // 1. Direct /app/<id> page: blocked app (cold cache!) -> blocked; clean app -> allowed
            let blocked_app = check_launcher_page_block("store.steampowered.com", "/app/339800/", &filters).await;
            assert!(blocked_app.is_some(), "cold-cache /app/339800/ with Hentai tag must be blocked");
            let clean_app = check_launcher_page_block("store.steampowered.com", "/app/440/", &filters).await;
            assert!(clean_app.is_none(), "clean /app/440/ without blocked tag must be allowed");

            // 2. Search & Tag page
            assert!(check_launcher_page_block("store.steampowered.com", "/search/?term=Hentai", &filters).await.is_some());
            assert!(check_launcher_page_block("store.steampowered.com", "/search/?tags=9130", &filters).await.is_some());
            assert!(check_launcher_page_block("store.steampowered.com", "/tags/en/Hentai/", &filters).await.is_some());
            assert!(check_launcher_page_block("store.steampowered.com", "/tags/en/Action/", &filters).await.is_none());

            // 3. Tag page SSR HTML hides blocked appid and keeps clean appid
            let tag_page_html = r#"<html><head></head><body><a data-ds-appid="339800" href="/app/339800/">HuniePop</a><a data-ds-appid="440" href="/app/440/">TF2</a></body></html>"#;
            let ssr_css = build_steam_ssr_hide_css(tag_page_html, &filters).await;
            assert!(ssr_css.contains("339800"), "SSR CSS must hide blocked app: {ssr_css}");
            assert!(!ssr_css.contains("440"), "SSR CSS must not hide clean app: {ssr_css}");

            // 4. Search AJAX HTML fragment removes blocked app and keeps clean app
            let frag = r#"<a class="search_result_row" data-ds-appid="339800" href="https://store.steampowered.com/app/339800/"><span>HuniePop</span></a><a class="search_result_row" data-ds-appid="440" href="https://store.steampowered.com/app/440/"><span>TF2</span></a>"#;
            let filtered_frag = filter_steam_html_fragment(frag, &filters).await.expect("fragment filtered");
            assert!(!filtered_frag.contains("339800"));
            assert!(filtered_frag.contains("440"));

            // 5. Vitrine / Recommendation / Search JSON filters blocked app and keeps clean app
            let vitrine_json = serde_json::json!({
                "large_capsules": [
                    {"id": 339800, "name": "HuniePop"},
                    {"id": 440, "name": "Team Fortress 2"}
                ],
                "specials": {
                    "items": [
                        {"id": 339800, "name": "HuniePop"},
                        {"id": 440, "name": "Team Fortress 2"}
                    ]
                },
                "recommended_apps": [339800, 440],
                "rgAppData": {
                    "339800": {"name": "HuniePop"},
                    "440": {"name": "Team Fortress 2"}
                },
                "results_html": frag
            })
            .to_string();
            let filtered_json_bytes = filter_steam_store_json(vitrine_json.as_bytes(), &filters)
                .await
                .expect("vitrine JSON filtered");
            let v: serde_json::Value = serde_json::from_slice(&filtered_json_bytes).unwrap();
            assert_eq!(v["large_capsules"].as_array().unwrap().len(), 1);
            assert_eq!(v["large_capsules"][0]["id"], 440);
            assert_eq!(v["specials"]["items"].as_array().unwrap().len(), 1);
            assert_eq!(v["specials"]["items"][0]["id"], 440);
            assert_eq!(v["recommended_apps"], serde_json::json!([440]));
            assert!(v["rgAppData"].get("339800").is_none());
            assert!(v["rgAppData"].get("440").is_some());
            assert!(!v["results_html"].as_str().unwrap().contains("339800"));
            assert!(v["results_html"].as_str().unwrap().contains("440"));

            // 6. Tag lookup failing (503) on uncached app 555111 -> FAIL CLOSED across proxy, JSON, and resolve API!
            fail_mode.store(true, std::sync::atomic::Ordering::Relaxed);
            let fail_page = check_launcher_page_block("store.steampowered.com", "/app/555111/", &filters).await;
            assert!(fail_page.is_some(), "uncached /app/555111/ must fail closed when tag lookup fails");

            let fail_json = br#"{"items":[{"id":555111,"name":"Clean Puzzle"},{"id":440,"name":"Team Fortress 2"}]}"#;
            let fail_json_out = filter_steam_store_json(fail_json, &filters)
                .await
                .expect("uncached item on failing lookup must be filtered fail-closed");
            let fj: serde_json::Value = serde_json::from_slice(&fail_json_out).unwrap();
            assert_eq!(fj["items"].as_array().unwrap().len(), 1);
            assert_eq!(fj["items"][0]["id"], 440);

            let resolve_req = serde_json::json!({
                "items": [
                    {"id": "fail-app", "appId": 555111, "url": "https://store.steampowered.com/app/555111/", "title": "", "siteTags": []},
                    {"id": "safe-app", "appId": 440, "url": "https://store.steampowered.com/app/440/", "title": "", "siteTags": []}
                ]
            }).to_string();
            let resolve_resp = crate::local_api::handle_launchers_resolve_payload(resolve_req.as_bytes()).await.unwrap();
            assert_eq!(resolve_resp["results"][0]["blocked"], true);
            assert_eq!(resolve_resp["results"][0]["transientError"], true);
            assert_eq!(resolve_resp["results"][1]["blocked"], false);

            // 7. Once tag lookup recovers, uncached app 555111 is NOT poisoned by miss cache and is now allowed!
            fail_mode.store(false, std::sync::atomic::Ordering::Relaxed);
            let recovered_page = check_launcher_page_block("store.steampowered.com", "/app/555111/", &filters).await;
            assert!(recovered_page.is_none(), "clean app 555111 must be allowed once Steam API recovers");

            // 8. Round 2 mandatory check: enable -> disable -> re-enable via the exact UI/API toggle
            // (`crate::api::simple::set_focus_filters`), including live proxy passthrough CONNECT tunnel!
            let tmp_dir = std::env::temp_dir().join(format!("chronos_steam_toggle_e2e_{}", std::process::id()));
            let ca_dir = tmp_dir.join("ca");
            let _ = std::fs::remove_dir_all(&tmp_dir);
            std::fs::create_dir_all(&ca_dir).unwrap();

            let origin_ca = CertAuthority::load_or_create(&tmp_dir.join("origin_ca")).unwrap();
            let origin_cfg = origin_ca.server_config_for_host("store.steampowered.com").unwrap();
            let origin_acceptor = TlsAcceptor::from(origin_cfg);
            let origin_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let origin_addr = origin_listener.local_addr().unwrap();

            let origin_srv = tokio::spawn(async move {
                while let Ok((tcp, _)) = origin_listener.accept().await {
                    let acc = origin_acceptor.clone();
                    tokio::spawn(async move {
                        if let Ok(mut tls) = acc.accept(tcp).await {
                            loop {
                                let Some(head) = read_http_head(&mut tls).await.ok().flatten() else {
                                    break;
                                };
                                let req_path = head.target_or_reason;
                                let (ct, body) = if req_path.starts_with("/api/featured") {
                                    (
                                        "application/json",
                                        r#"{"large_capsules":[{"id":339800,"name":"HuniePop"},{"id":440,"name":"Team Fortress 2"}]}"#.to_string(),
                                    )
                                } else {
                                    (
                                        "text/html; charset=utf-8",
                                        "<html><head><title>HuniePop on Steam</title></head><body><h1>HuniePop</h1><a class=\"app_tag\">Hentai</a></body></html>".to_string(),
                                    )
                                };
                                let keep_alive = get_header(&head.headers, "connection")
                                    .map(|v| !v.eq_ignore_ascii_case("close"))
                                    .unwrap_or(true);
                                let conn_hdr = if keep_alive { "keep-alive" } else { "close" };
                                let resp = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: {conn_hdr}\r\n\r\n{body}",
                                    body.len()
                                );
                                if tls.write_all(resp.as_bytes()).await.is_err() {
                                    break;
                                }
                                let _ = tls.flush().await;
                                if !keep_alive {
                                    break;
                                }
                            }
                        }
                    });
                }
            });

            let origin_ca_pem = std::fs::read(tmp_dir.join("origin_ca/chronos-proxy-ca.crt")).unwrap();
            let mut host_map = HashMap::new();
            host_map.insert("store.steampowered.com".to_string(), origin_addr.to_string());
            let proxy_cfg = ProxyConfig {
                bind_addr: "127.0.0.1:0".to_string(),
                ca_dir: ca_dir.clone(),
                host_map,
                extra_upstream_ca_pem: Some(origin_ca_pem.clone()),
            };
            let proxy_addr = spawn_proxy_for_test(proxy_cfg).await.unwrap();

            let build_connector = |pem: &[u8]| {
                let mut store = RootCertStore::empty();
                let mut cur = std::io::Cursor::new(pem);
                for c in rustls_pki_types::CertificateDer::pem_reader_iter(&mut cur).filter_map(Result::ok) {
                    store.add(c).unwrap();
                }
                let cfg = ClientConfig::builder()
                    .with_root_certificates(store)
                    .with_no_client_auth();
                TlsConnector::from(Arc::new(cfg))
            };
            let proxy_ca_pem = std::fs::read(ca_dir.join("chronos-proxy-ca.crt")).unwrap();
            let proxy_connector = build_connector(&proxy_ca_pem);
            let origin_connector = build_connector(&origin_ca_pem);

            // 8a. Filter ON -> proxy intercepts and blocks /app/339800/
            let mut stream_on1 = TcpStream::connect(proxy_addr).await.unwrap();
            stream_on1
                .write_all(b"CONNECT store.steampowered.com:443 HTTP/1.1\r\nHost: store.steampowered.com:443\r\n\r\n")
                .await
                .unwrap();
            let mut connect_buf = [0u8; 256];
            let n = stream_on1.read(&mut connect_buf).await.unwrap();
            assert!(std::str::from_utf8(&connect_buf[..n]).unwrap().contains("200 Connection Established"));
            let mut tls_on1 = proxy_connector
                .connect(ServerName::try_from("store.steampowered.com".to_string()).unwrap(), stream_on1)
                .await
                .unwrap();
            tls_on1
                .write_all(b"GET /app/339800/ HTTP/1.1\r\nHost: store.steampowered.com\r\nAccept: text/html\r\n\r\n")
                .await
                .unwrap();
            let mut on1_bytes = Vec::new();
            tls_on1.read_to_end(&mut on1_bytes).await.unwrap();
            let on1_str = String::from_utf8_lossy(&on1_bytes);
            assert!(on1_str.contains("Bloqueado"), "Initial ON state must block /app/339800/: {on1_str}");

            // 8b. Turn OFF via UI API (`set_focus_filters`), open a keep-alive passthrough CONNECT tunnel
            let mut dto_off = crate::api::simple::get_focus_filters();
            dto_off.launcher_filter_enabled = false;
            assert!(crate::api::simple::set_focus_filters(dto_off).success);
            let off_filters = db::get_focus_filters();
            assert!(!off_filters.launcher_filter_enabled);
            assert_eq!(off_filters.launcher_blocked_tags, vec!["Hentai".to_string()]);
            assert!(check_launcher_page_block("store.steampowered.com", "/app/339800/", &off_filters).await.is_none());

            let mut stream_off = TcpStream::connect(proxy_addr).await.unwrap();
            stream_off
                .write_all(b"CONNECT store.steampowered.com:443 HTTP/1.1\r\nHost: store.steampowered.com:443\r\n\r\n")
                .await
                .unwrap();
            let n = stream_off.read(&mut connect_buf).await.unwrap();
            assert!(std::str::from_utf8(&connect_buf[..n]).unwrap().contains("200 Connection Established"));
            // Direct TLS against origin_ca proves raw passthrough while disabled!
            let mut passthrough_tls = origin_connector
                .connect(ServerName::try_from("store.steampowered.com".to_string()).unwrap(), stream_off)
                .await
                .unwrap();
            passthrough_tls
                .write_all(b"GET /app/339800/ HTTP/1.1\r\nHost: store.steampowered.com\r\nConnection: keep-alive\r\n\r\n")
                .await
                .unwrap();
            let head_off = read_http_head(&mut passthrough_tls).await.unwrap().expect("origin head while off");
            assert_eq!(head_off.status_code, 200);
            let (body_off, _) = read_body_bytes(&mut passthrough_tls, &head_off.body_start, &head_off.headers, false, 1024 * 1024)
                .await
                .unwrap();
            assert!(String::from_utf8_lossy(&body_off).contains("HuniePop on Steam"));

            // 8c. Re-enable via UI API (`set_focus_filters`) -> existing passthrough tunnel MUST close,
            // and all paths (direct /app/<id>, search, tag page, SSR, fragment, vitrine JSON) MUST block again!
            let mut dto_on = crate::api::simple::get_focus_filters();
            dto_on.launcher_filter_enabled = true;
            assert!(crate::api::simple::set_focus_filters(dto_on).success);
            let reenabled = db::get_focus_filters();
            assert!(reenabled.launcher_filter_enabled);
            assert_eq!(reenabled.launcher_blocked_tags, vec!["Hentai".to_string()]);

            // Existing keep-alive passthrough tunnel must be severed immediately instead of continuing unblocked!
            let mut probe_buf = [0u8; 256];
            let tunnel_closed = tokio::time::timeout(std::time::Duration::from_secs(2), async {
                match passthrough_tls.read(&mut probe_buf).await {
                    Ok(0) | Err(_) => true,
                    Ok(_) => false,
                }
            })
            .await
            .expect("passthrough tunnel should close promptly after re-enabling filter");
            assert!(tunnel_closed, "Open passthrough CONNECT tunnel must be severed when Steam filter is re-enabled");

            // New CONNECT on the same running proxy immediately intercepts & blocks /app/339800/,
            // search, tag page, and filters vitrine JSON!
            for path_to_block in ["/app/339800/", "/search/?term=Hentai", "/tags/en/Hentai/"] {
                let mut s = TcpStream::connect(proxy_addr).await.unwrap();
                s.write_all(b"CONNECT store.steampowered.com:443 HTTP/1.1\r\nHost: store.steampowered.com:443\r\n\r\n")
                    .await
                    .unwrap();
                let n = s.read(&mut connect_buf).await.unwrap();
                assert!(std::str::from_utf8(&connect_buf[..n]).unwrap().contains("200 Connection Established"));
                let mut t = proxy_connector
                    .connect(ServerName::try_from("store.steampowered.com".to_string()).unwrap(), s)
                    .await
                    .unwrap();
                let req = format!("GET {path_to_block} HTTP/1.1\r\nHost: store.steampowered.com\r\nAccept: text/html\r\n\r\n");
                t.write_all(req.as_bytes()).await.unwrap();
                let mut resp_bytes = Vec::new();
                t.read_to_end(&mut resp_bytes).await.unwrap();
                let resp_str = String::from_utf8_lossy(&resp_bytes);
                assert!(
                    resp_str.contains("Bloqueado"),
                    "After re-enable, {path_to_block} via proxy must be blocked: {resp_str}"
                );
            }

            let mut s_vit = TcpStream::connect(proxy_addr).await.unwrap();
            s_vit
                .write_all(b"CONNECT store.steampowered.com:443 HTTP/1.1\r\nHost: store.steampowered.com:443\r\n\r\n")
                .await
                .unwrap();
            let n = s_vit.read(&mut connect_buf).await.unwrap();
            assert!(std::str::from_utf8(&connect_buf[..n]).unwrap().contains("200 Connection Established"));
            let mut t_vit = proxy_connector
                .connect(ServerName::try_from("store.steampowered.com".to_string()).unwrap(), s_vit)
                .await
                .unwrap();
            t_vit
                .write_all(b"GET /api/featured/ HTTP/1.1\r\nHost: store.steampowered.com\r\n\r\n")
                .await
                .unwrap();
            let mut vit_bytes = Vec::new();
            t_vit.read_to_end(&mut vit_bytes).await.unwrap();
            let vit_str = String::from_utf8_lossy(&vit_bytes);
            assert!(!vit_str.contains("339800"), "After re-enable, vitrine JSON must filter 339800: {vit_str}");
            assert!(vit_str.contains("440"), "After re-enable, vitrine JSON must keep clean 440: {vit_str}");

            // Direct unified function checks after re-enable
            assert!(check_launcher_page_block("store.steampowered.com", "/app/339800/", &reenabled).await.is_some());
            assert!(check_launcher_page_block("store.steampowered.com", "/app/440/", &reenabled).await.is_none());
            assert!(check_launcher_page_block("store.steampowered.com", "/search/?term=Hentai", &reenabled).await.is_some());
            assert!(check_launcher_page_block("store.steampowered.com", "/search/?tags=9130", &reenabled).await.is_some());
            assert!(check_launcher_page_block("store.steampowered.com", "/tags/en/Hentai/", &reenabled).await.is_some());
            assert!(filter_steam_store_json(vitrine_json.as_bytes(), &reenabled).await.is_some());
            let reenabled_resolve = crate::local_api::handle_launchers_resolve_payload(
                serde_json::json!({
                    "items": [
                        {"id": "blocked", "appId": 339800, "url": "https://store.steampowered.com/app/339800/", "title": "", "siteTags": []},
                        {"id": "clean", "appId": 440, "url": "https://store.steampowered.com/app/440/", "title": "", "siteTags": []}
                    ]
                }).to_string().as_bytes()
            ).await.unwrap();
            assert_eq!(reenabled_resolve["results"][0]["blocked"], true);
            assert_eq!(reenabled_resolve["results"][1]["blocked"], false);

            origin_srv.abort();
            let _ = std::fs::remove_dir_all(&tmp_dir);
            srv.abort();
        });

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn match1_strict_domain_matching_in_proxy_and_whitelist() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_match1_proxy_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");
        db::set_primary_language("pt-BR").unwrap();

        db::save_whitelist_group(
            "wl_match1",
            "Dev",
            r#"{"apps":[{"name":"Code","exec":"code"}],"sites":["github.com"],"keywords":["allowkw"]}"#,
        )
        .unwrap();

        // Whitelist: github.com (domain), Code (app), allowkw (keyword)
        assert!(!is_whitelisted_target("https://www.reddit.com/r/pics?r=github.com", ""));
        assert!(!is_whitelisted_target("https://news.ycombinator.com/item?id=1", "Why github.com matters"));
        assert!(is_whitelisted_target("https://gist.github.com/user", ""));
        assert!(is_whitelisted_target("HTTPS://WWW.GITHUB.COM:8443/org/repo", ""));
        assert!(is_whitelisted_target("https://github.com./org/repo", ""));
        assert!(!is_whitelisted_target("https://github.com.evil.io/login", ""));
        assert!(!is_whitelisted_target("https://www.reddit.com/r/code", "Code discussion"));
        assert!(is_whitelisted_target("http://google.com@github.com/user", ""));
        assert!(!is_whitelisted_target("http://github.com@reddit.com/r/all", ""));
        assert!(is_whitelisted_target("https://example.org/page", "Contains allowkw here"));

        let mk_rule = |id: &str, ttype: &str, pat: &str, blocked: bool| engine::SiteStatusItem {
            entity_id: id.to_string(),
            display_name: id.to_string(),
            target_type: ttype.to_string(),
            pattern: pat.to_string(),
            daily_quota_seconds: 600,
            consumed_seconds: if blocked { 600 } else { 0 },
            remaining_seconds: if blocked { 0 } else { 600 },
            is_blocked: blocked,
            emergency_tokens_remaining: 0,
            is_weekend: false,
            weekend_quota_seconds: None,
            breath_seconds: 0,
            is_active_day: true,
            is_whitelisted: false,
        };

        let rules = vec![
            mk_rule("x_rule", "SITE", "x.com", true),
            mk_rule("ex_rule", "SITE", "example.org", true),
            mk_rule("rd_rule", "SITE", "reddit.com", true),
            mk_rule("yt_shorts", "SITE", "youtube.com/shorts", true),
            mk_rule("kw_reels", "KEYWORD", "reels", true),
            mk_rule("idn_rule", "SITE", "münchen.de", true),
            mk_rule("puny_rule", "SITE", "xn--bcher-kva.example", true),
            mk_rule("code_grp", "GROUP", r#"{"apps":[{"name":"Code","exec":"code"}],"sites":[]}"#, true),
        ];

        // x.com must NOT match netflix.com, dropbox.com, box.com
        assert!(find_matching_rule("https://netflix.com/browse", "", &rules).is_none());
        assert!(find_matching_rule("https://dropbox.com/home", "", &rules).is_none());
        assert!(find_matching_rule("https://box.com/files", "", &rules).is_none());
        assert_eq!(
            find_matching_rule("https://x.com/home", "", &rules).map(|r| r.entity_id.as_str()),
            Some("x_rule")
        );
        assert_eq!(
            find_matching_rule("https://M.X.COM:443/home", "", &rules).map(|r| r.entity_id.as_str()),
            Some("x_rule")
        );

        // example.org must NOT match myexample.org (check SITE-only slice; active KEYWORD rules
        // intentionally intercept arbitrary non-pinned hosts to inspect path/query).
        assert!(find_matching_rule("https://myexample.org/test", "", &rules).is_none());
        assert!(find_blocked_rule("https://myexample.org/test", &rules).is_none());
        let site_only = vec![mk_rule("ex_rule", "SITE", "example.org", true)];
        assert!(!should_intercept_host("myexample.org", &db::FocusFilters::default(), &site_only, &HashSet::new()));

        // reddit.com must NOT match title on another site, query, or userinfo@google.com
        assert!(find_matching_rule("https://news.ycombinator.com/", "Discussão sobre reddit.com hoje", &rules).is_none());
        assert!(find_matching_rule("https://www.google.com/search?q=reddit.com", "reddit.com - Google Search", &rules).is_none());
        assert_eq!(
            find_matching_rule("http://google.com@reddit.com/r/rust", "", &rules).map(|r| r.entity_id.as_str()),
            Some("rd_rule")
        );
        assert!(find_matching_rule("http://reddit.com@google.com/search", "", &rules).is_none());

        // youtube.com/shorts matches /shorts/abc, NOT /watch or query
        assert_eq!(
            find_matching_rule("https://www.youtube.com/shorts/abc", "", &rules).map(|r| r.entity_id.as_str()),
            Some("yt_shorts")
        );
        assert!(find_matching_rule("https://www.youtube.com/watch?v=123", "", &rules).is_none());
        assert!(find_matching_rule("https://www.youtube.com/watch?v=123&next=/shorts", "", &rules).is_none());

        // KEYWORD reels matches URL and title
        assert_eq!(
            find_matching_rule("https://www.instagram.com/reels/123", "", &rules).map(|r| r.entity_id.as_str()),
            Some("kw_reels")
        );
        assert_eq!(
            find_matching_rule("https://news.ycombinator.com/", "Melhores Reels da semana", &rules).map(|r| r.entity_id.as_str()),
            Some("kw_reels")
        );

        // App "Code" must NOT match reddit.com/r/code
        assert_eq!(
            find_matching_rule("https://www.reddit.com/r/code", "", &rules).map(|r| r.entity_id.as_str()),
            Some("rd_rule")
        );
        assert!(find_matching_rule("https://leetcode.com/problems", "", &rules).is_none());

        // IDN / punycode both directions
        assert_eq!(
            find_matching_rule("https://xn--mnchen-3ya.de/rathaus", "", &rules).map(|r| r.entity_id.as_str()),
            Some("idn_rule")
        );
        assert_eq!(
            find_matching_rule("https://bücher.example/kat", "", &rules).map(|r| r.entity_id.as_str()),
            Some("puny_rule")
        );

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn self_block_proxy_never_blocks_or_injects_chronos_local_pages() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let db_file = std::env::temp_dir()
                .join(format!("chronos_self_block_proxy_{}.db", std::process::id()))
                .to_string_lossy()
                .into_owned();
            let _ = std::fs::remove_file(&db_file);
            db::init_db(&db_file).expect("init temp db");

            let mut filters = db::FocusFilters::default();
            filters.global_grayscale = true;
            db::set_focus_filters(&filters);

            let rules = vec![engine::SiteStatusItem {
                entity_id: "local_rule".into(),
                display_name: "Local".into(),
                target_type: "SITE".into(),
                pattern: "127.0.0.1,localhost:5545,http://127.0.0.1:5545/blocked".into(),
                daily_quota_seconds: 0,
                consumed_seconds: 0,
                remaining_seconds: 0,
                is_blocked: true,
                emergency_tokens_remaining: 0,
                is_weekend: false,
                weekend_quota_seconds: None,
                breath_seconds: 0,
                is_active_day: true,
                is_whitelisted: false,
            }];

            assert!(!should_intercept_host("127.0.0.1", &filters, &rules, &HashSet::new()));
            assert!(!should_intercept_host("localhost", &filters, &rules, &HashSet::new()));
            assert!(find_matching_rule("http://127.0.0.1:5545/blocked", "", &rules).is_none());
            assert!(find_blocked_rule("http://127.0.0.1:5545/blocked", &rules).is_none());

            // Simula resposta HTML de /blocked passando pelo proxy HTTP (5546) com regra 127.0.0.1 + grayscale ativos.
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let up_addr = listener.local_addr().unwrap();
            let up_task = tokio::spawn(async move {
                let (mut sock, _) = listener.accept().await.unwrap();
                let _ = read_http_head(&mut sock).await;
                let body = b"<html><head><title>Chronos</title></head><body>blocked-ok</body></html>";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
                sock.write_all(body).await.unwrap();
            });

            let temp_ca = std::env::temp_dir().join(format!("chronos_ca_self_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&temp_ca);
            std::fs::create_dir_all(&temp_ca).unwrap();
            let mut host_map = HashMap::new();
            host_map.insert("127.0.0.1".to_string(), up_addr.to_string());
            let cfg = ProxyConfig {
                bind_addr: "127.0.0.1:0".into(),
                ca_dir: temp_ca.clone(),
                host_map,
                extra_upstream_ca_pem: None,
            };
            let proxy_addr = spawn_proxy_for_test(cfg).await.unwrap();

            let mut client = tokio::net::TcpStream::connect(proxy_addr).await.unwrap();
            let req = format!(
                "GET http://127.0.0.1:{}/blocked HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAccept: text/html\r\nConnection: close\r\n\r\n",
                crate::profile::api_port(),
                crate::profile::api_port()
            );
            client.write_all(req.as_bytes()).await.unwrap();
            let mut raw_resp = Vec::new();
            client.read_to_end(&mut raw_resp).await.unwrap();
            let resp_str = String::from_utf8_lossy(&raw_resp);
            assert!(resp_str.starts_with("HTTP/1.1 200"), "não pode redirecionar /blocked: {resp_str}");
            assert!(resp_str.contains("blocked-ok"), "conteúdo de /blocked preservado: {resp_str}");
            assert!(!resp_str.contains("chronos-focus-css"), "proxy não pode injetar CSS/grayscale em /blocked: {resp_str}");

            let _ = up_task.await;
            let _ = std::fs::remove_dir_all(&temp_ca);
            let _ = std::fs::remove_file(&db_file);
        });
    }

    #[test]
    fn ff_proxy_l_pinned_bypass_never_skips_rules_or_adult() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_ff_proxy_l_unit_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");

        let mut filters = db::FocusFilters::default();
        filters.global_grayscale = true;

        let mk_rule = |id: &str, pat: &str| engine::SiteStatusItem {
            entity_id: id.into(),
            display_name: id.into(),
            target_type: "SITE".into(),
            pattern: pat.into(),
            daily_quota_seconds: 0,
            consumed_seconds: 0,
            remaining_seconds: 0,
            is_blocked: true,
            emergency_tokens_remaining: 0,
            is_weekend: false,
            weekend_quota_seconds: None,
            breath_seconds: 0,
            is_active_day: true,
            is_whitelisted: false,
        };

        let rules = vec![mk_rule("ex_rule", "example.com")];
        let mut pinned = HashSet::new();
        pinned.insert("example.com".to_string());
        pinned.insert("www.example.com".to_string());
        pinned.insert("pornhub.com".to_string());
        pinned.insert("bank.example.org".to_string());

        // (a) Active rule host already in pinned_bypass -> must still intercept.
        assert!(
            should_intercept_host("example.com", &filters, &rules, &pinned),
            "active rule host must be intercepted even if present in pinned_bypass"
        );

        // (e) Subdomain of rule host in pinned_bypass -> must still intercept.
        assert!(
            should_intercept_host("www.example.com", &filters, &rules, &pinned),
            "subdomain of active rule host must be intercepted even if present in pinned_bypass"
        );

        // (g) Empty / trailing dot / uppercase normalization.
        assert!(!should_intercept_host("", &filters, &rules, &pinned));
        assert!(!should_intercept_host("   ", &filters, &rules, &pinned));
        assert!(!should_intercept_host(".", &filters, &rules, &pinned));
        assert!(
            should_intercept_host("Example.COM.", &filters, &rules, &pinned),
            "uppercase/trailing-dot host matching rule must normalize and intercept"
        );
        assert!(
            should_intercept_host("  WWW.Example.COM. ", &filters, &rules, &pinned),
            "uppercase/trailing-dot subdomain matching rule must normalize and intercept"
        );

        // (b) Adult host already in pinned_bypass -> must still intercept when adult filter is on.
        let mut adult_on = crate::adult::AdultFilterSettings {
            enabled: true,
            use_domain_list: true,
            safe_search: false,
            log_attempts: false,
            allowlist: Vec::new(),
            dns_protection: false,
            dns_provider: "adguard".to_string(),
            image_ai: false,
            screen_ai: false,
            screen_mode: "cover".to_string(),
            screen_sensitivity: "balanced".to_string(),
            screen_threshold_porn: 0.6,
            screen_threshold_hentai: 0.6,
            screen_threshold_sexy: 0.7,
            screen_threshold_combined: 0.85,
        };
        crate::adult::save_settings(adult_on.clone(), false).expect("enable adult");
        assert!(
            should_intercept_host("pornhub.com", &filters, &[], &pinned),
            "adult host must be intercepted even if present in pinned_bypass"
        );
        adult_on.enabled = false;
        let _ = crate::adult::save_settings(adult_on, false);

        // (c) Host without rule in pinned_bypass -> stays false (legitimate pinning preserved).
        assert!(
            !should_intercept_host("bank.example.org", &filters, &rules, &pinned),
            "non-rule host in pinned_bypass must remain bypassed"
        );

        // (f) After rule is deleted/expired (no longer in active rules), host falls back to pinned_bypass.
        assert!(
            !should_intercept_host("example.com", &filters, &[], &pinned),
            "once rule is removed, host reverts to old pinned_bypass behavior"
        );

        let _ = std::fs::remove_file(&db_file);
    }

    #[test]
    fn ff_proxy_l_tls_failure_does_not_pin_rule_host_but_pins_non_rule_host() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let pid = std::process::id();
            let tmp_dir = std::env::temp_dir().join(format!("chronos_ff_proxy_l_tls_{pid}"));
            let _ = std::fs::remove_dir_all(&tmp_dir);
            let ca_dir = tmp_dir.join("ca");
            let origin_ca_dir = tmp_dir.join("origin_ca");
            std::fs::create_dir_all(&ca_dir).unwrap();
            std::fs::create_dir_all(&origin_ca_dir).unwrap();
            let db_path = tmp_dir.join("test.db");
            db::init_db(db_path.to_str().unwrap()).expect("init temp db");

            let mut filters = db::FocusFilters::default();
            filters.global_grayscale = true;
            db::set_focus_filters(&filters);
            engine::save_rule(
                "example.com",
                "Example",
                0,
                "SELF_CONTROL",
                "SITE",
                "example.com",
                None,
                None,
            )
            .unwrap();

            // Mock origin HTTPS server for non-rule host (bank.example.org) using origin CA.
            let origin_ca = CertAuthority::load_or_create(&origin_ca_dir).unwrap();
            let origin_cfg = origin_ca.server_config_for_host("bank.example.org").unwrap();
            let origin_acceptor = TlsAcceptor::from(origin_cfg);
            let origin_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let origin_addr = origin_listener.local_addr().unwrap();
            tokio::spawn(async move {
                while let Ok((tcp, _)) = origin_listener.accept().await {
                    let acc = origin_acceptor.clone();
                    tokio::spawn(async move {
                        if let Ok(mut tls) = acc.accept(tcp).await {
                            let mut buf = [0u8; 2048];
                            let _ = tls.read(&mut buf).await;
                            let resp = b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\nConnection: close\r\n\r\nORIGIN_OK";
                            let _ = tls.write_all(resp).await;
                            let _ = tls.shutdown().await;
                        }
                    });
                }
            });

            let mut host_map = HashMap::new();
            host_map.insert("bank.example.org".to_string(), origin_addr.to_string());
            let cfg = ProxyConfig {
                bind_addr: "127.0.0.1:0".to_string(),
                ca_dir: ca_dir.clone(),
                host_map,
                extra_upstream_ca_pem: None,
            };
            let error_log_path = tmp_dir.join("proxy-errors.log");
            let state = Arc::new(ProxyState::new_with_error_log(cfg, error_log_path.clone()).unwrap());
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let proxy_addr = listener.local_addr().unwrap();
            let st_loop = Arc::clone(&state);
            tokio::spawn(async move {
                loop {
                    let Ok((stream, _)) = listener.accept().await else {
                        continue;
                    };
                    let st = Arc::clone(&st_loop);
                    tokio::spawn(async move {
                        serve_client_connection(stream, st).await;
                    });
                }
            });

            // Untrusted client (empty root store) -> rejects proxy CA during TLS handshake.
            let untrusted_cfg = ClientConfig::builder()
                .with_root_certificates(RootCertStore::empty())
                .with_no_client_auth();
            let untrusted_tls = TlsConnector::from(Arc::new(untrusted_cfg));

            let connect_and_fail_tls = |host_port: String, sni: String| {
                let utls = untrusted_tls.clone();
                async move {
                    let mut stream = TcpStream::connect(proxy_addr).await.unwrap();
                    let req = format!("CONNECT {host_port} HTTP/1.1\r\nHost: {host_port}\r\n\r\n");
                    stream.write_all(req.as_bytes()).await.unwrap();
                    let mut buf = [0u8; 256];
                    let n = stream.read(&mut buf).await.unwrap();
                    assert!(std::str::from_utf8(&buf[..n]).unwrap().contains("200 Connection Established"));
                    let res = utls.connect(ServerName::try_from(sni).unwrap(), stream).await;
                    assert!(res.is_err(), "untrusted client must fail TLS handshake");
                }
            };

            // (d) + (e) + (g) Rule host (uppercase + trailing dot) & subdomain fail TLS -> must NOT enter pinned_bypass.
            connect_and_fail_tls("Example.COM.:443".into(), "example.com".into()).await;
            connect_and_fail_tls("www.example.com:443".into(), "www.example.com".into()).await;
            for _ in 0..40 {
                if std::fs::read_to_string(&error_log_path)
                    .is_ok_and(|s| s.contains("example.com") && s.contains("www.example.com"))
                {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            {
                let bypass = state.pinned_bypass.read();
                assert!(
                    !bypass.contains("example.com") && !bypass.contains("example.com."),
                    "rule host must NOT enter pinned_bypass after TLS failure: {bypass:?}"
                );
                assert!(
                    !bypass.contains("www.example.com"),
                    "rule subdomain must NOT enter pinned_bypass after TLS failure: {bypass:?}"
                );
            }
            let log_text = std::fs::read_to_string(&error_log_path).expect("proxy-errors.log must exist");
            let log_lines: Vec<&str> = log_text.lines().collect();
            assert!(
                log_lines.iter().any(|l| l.contains("example.com") && l.contains("Client TLS handshake failed")),
                "expected 1-line TLS error log for example.com, got: {log_text}"
            );
            assert!(
                log_lines.iter().any(|l| l.contains("www.example.com") && l.contains("Client TLS handshake failed")),
                "expected 1-line TLS error log for www.example.com, got: {log_text}"
            );

            // Second visit with trusting client MUST still be MITM'd and blocked (/blocked 302).
            let proxy_ca_pem = std::fs::read(ca_dir.join("chronos-proxy-ca.crt")).unwrap();
            let mut proxy_roots = RootCertStore::empty();
            let mut pcur = std::io::Cursor::new(&proxy_ca_pem);
            for c in rustls_pki_types::CertificateDer::pem_reader_iter(&mut pcur).filter_map(Result::ok) {
                proxy_roots.add(c).unwrap();
            }
            let trusting_proxy_tls = TlsConnector::from(Arc::new(
                ClientConfig::builder()
                    .with_root_certificates(proxy_roots)
                    .with_no_client_auth(),
            ));
            let mut s2 = TcpStream::connect(proxy_addr).await.unwrap();
            s2.write_all(b"CONNECT example.com:443 HTTP/1.1\r\nHost: example.com:443\r\n\r\n")
                .await
                .unwrap();
            let mut buf = [0u8; 256];
            let _ = s2.read(&mut buf).await.unwrap();
            let mut tls2 = trusting_proxy_tls
                .connect(ServerName::try_from("example.com".to_string()).unwrap(), s2)
                .await
                .unwrap();
            tls2.write_all(b"GET / HTTP/1.1\r\nHost: example.com\r\nAccept: text/html\r\n\r\n")
                .await
                .unwrap();
            let mut resp = Vec::new();
            tls2.read_to_end(&mut resp).await.unwrap();
            let resp_s = String::from_utf8_lossy(&resp);
            assert!(
                resp_s.contains("302 Found") && resp_s.contains("/blocked"),
                "rule host must still redirect to /blocked after prior TLS failure, got: {resp_s}"
            );

            // (d) Non-rule host fails TLS -> MUST enter pinned_bypass and tunnel on next CONNECT.
            connect_and_fail_tls("bank.example.org:443".into(), "bank.example.org".into()).await;
            for _ in 0..40 {
                if state.pinned_bypass.read().contains("bank.example.org") {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            assert!(
                state.pinned_bypass.read().contains("bank.example.org"),
                "non-rule host should enter pinned_bypass after TLS failure"
            );

            // Next CONNECT for bank.example.org tunnels directly to origin (verified with origin CA, NOT proxy CA).
            let origin_ca_pem = std::fs::read(origin_ca_dir.join("chronos-proxy-ca.crt")).unwrap();
            let mut origin_roots = RootCertStore::empty();
            let mut ocur = std::io::Cursor::new(&origin_ca_pem);
            for c in rustls_pki_types::CertificateDer::pem_reader_iter(&mut ocur).filter_map(Result::ok) {
                origin_roots.add(c).unwrap();
            }
            let origin_client_tls = TlsConnector::from(Arc::new(
                ClientConfig::builder()
                    .with_root_certificates(origin_roots)
                    .with_no_client_auth(),
            ));
            let mut sb = TcpStream::connect(proxy_addr).await.unwrap();
            sb.write_all(b"CONNECT bank.example.org:443 HTTP/1.1\r\nHost: bank.example.org:443\r\n\r\n")
                .await
                .unwrap();
            let _ = sb.read(&mut buf).await.unwrap();
            let mut tls_b = origin_client_tls
                .connect(ServerName::try_from("bank.example.org".to_string()).unwrap(), sb)
                .await
                .expect("tunneled non-rule host must speak directly with origin TLS");
            tls_b
                .write_all(b"GET / HTTP/1.1\r\nHost: bank.example.org\r\n\r\n")
                .await
                .unwrap();
            let mut bresp = Vec::new();
            tls_b.read_to_end(&mut bresp).await.unwrap();
            assert!(String::from_utf8_lossy(&bresp).contains("ORIGIN_OK"));

            // (f) Remove rule for example.com -> now TLS failure CAN pin example.com.
            engine::delete_rule("example.com").unwrap();
            connect_and_fail_tls("example.com:443".into(), "example.com".into()).await;
            for _ in 0..40 {
                if state.pinned_bypass.read().contains("example.com") {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            assert!(
                state.pinned_bypass.read().contains("example.com"),
                "after rule deletion, host may enter pinned_bypass again on TLS failure"
            );

            let _ = std::fs::remove_dir_all(&tmp_dir);
        });
    }

    #[test]
    fn ff_proxy_l_error_log_rotates_and_stays_bounded() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("chronos_proxy_err_rot_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let log_path = dir.join("proxy-errors.log");
        let rotated_path = dir.join("proxy-errors.log.1");

        // (h) Write multiline / large messages until well past 256 KB; must sanitize to 1 line and rotate.
        let payload = "Client TLS handshake failed for example.com:\nline2\r\n".to_string()
            + &"x".repeat(600);
        for _ in 0..600 {
            append_proxy_error_line_to(&log_path, &payload);
        }

        assert!(log_path.exists(), "proxy-errors.log must exist");
        assert!(rotated_path.exists(), "proxy-errors.log.1 must exist after exceeding 256 KB");
        let main_len = std::fs::metadata(&log_path).unwrap().len();
        let rot_len = std::fs::metadata(&rotated_path).unwrap().len();
        assert!(main_len > 0 && main_len <= PROXY_ERROR_LOG_MAX_BYTES, "main log len={main_len}");
        assert!(rot_len > 0 && rot_len <= PROXY_ERROR_LOG_MAX_BYTES, "rotated log len={rot_len}");

        let content = std::fs::read_to_string(&log_path).unwrap();
        for line in content.lines() {
            assert!(line.contains("example.com"));
            assert!(!line.contains('\r'));
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn breath_proxy_l_pending_rule_priority_whitelist_grace_and_heartbeat_js() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_breath_proxy_unit_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");

        engine::save_rule(
            "r_breath",
            "Breath Rule",
            1800,
            "SELF_CONTROL",
            "SITE",
            "breathsite.example",
            None,
            None,
        )
        .unwrap();
        engine::set_rule_breath_seconds("r_breath", 10).unwrap();

        engine::save_rule(
            "r_blocked_breath",
            "Blocked + Breath",
            0,
            "SELF_CONTROL",
            "SITE",
            "blockedbreath.example",
            None,
            None,
        )
        .unwrap();
        engine::set_rule_breath_seconds("r_blocked_breath", 10).unwrap();

        db::save_whitelist_group("wl_u", "WL", r#"{"apps":[],"sites":["allowed.breathsite.example"]}"#).unwrap();

        let rules = engine::get_all_site_rules_status();
        let now = crate::trusted_time::now_secs();

        // 1. Pending breath rule returns redirect URL to /breath
        let pending = find_pending_breath_rule("https://breathsite.example/feed", "", &rules, now)
            .expect("pending breath rule must match");
        assert_eq!(pending.entity_id, "r_breath");
        let redir = build_breath_redirect_url(pending, "https://breathsite.example/feed");
        assert!(redir.contains("/breath?"), "{redir}");
        assert!(redir.contains("entity=r_breath"), "{redir}");
        assert!(redir.contains("secs=10"), "{redir}");
        assert!(redir.contains("url=https%3A%2F%2Fbreathsite.example%2Ffeed"), "{redir}");

        // 2. Blocked + breath rule gives priority to /blocked (find_blocked_rule matches, not breath)
        assert!(find_blocked_rule("https://blockedbreath.example/", &rules).is_some());
        assert!(find_pending_breath_rule("https://blockedbreath.example/", "", &rules, now).is_none());

        // 3. Whitelisted subdomain does NOT trigger breath
        assert!(find_pending_breath_rule("https://allowed.breathsite.example/", "", &rules, now).is_none());

        // 4. Active grace skips breath
        crate::attempts::grant_breath_grace_at("r_breath", now).unwrap();
        assert!(find_pending_breath_rule("https://breathsite.example/feed", "", &rules, now + 10).is_none());

        // 5. Expired grace triggers breath again
        assert!(find_pending_breath_rule("https://breathsite.example/feed", "", &rules, now + 700).is_some());

        // 6. Injected SPA heartbeat script redirects on d.requiresBreath && d.breathUrl
        let injected = inject_html(
            "<html><head></head><body>hi</body></html>",
            "breathsite.example",
            &db::FocusFilters::default(),
            "chronos_test",
        );
        assert!(injected.contains("d.requiresBreath && d.breathUrl"), "{injected}");
        assert!(injected.contains("window.location.replace(d.breathUrl)"), "{injected}");

        let _ = std::fs::remove_file(&db_file);
    }

    #[test]
    fn v_keyword_unit_interception_and_pinned_bypass() {
        let f = db::FocusFilters::default();
        let mut pinned = HashSet::new();
        pinned.insert("bank.example.org".to_string());

        let mk_kw = |id: &str, pat: &str, blocked: bool, active_day: bool, whitelisted: bool| {
            engine::SiteStatusItem {
                entity_id: id.into(),
                display_name: id.into(),
                target_type: "KEYWORD".into(),
                pattern: pat.into(),
                daily_quota_seconds: 1800,
                consumed_seconds: if blocked { 1800 } else { 0 },
                remaining_seconds: if blocked { 0 } else { 1800 },
                is_blocked: blocked,
                emergency_tokens_remaining: 0,
                is_weekend: false,
                weekend_quota_seconds: None,
                breath_seconds: 0,
                is_active_day: active_day,
                is_whitelisted: whitelisted,
            }
        };

        // 1. Sem KEYWORD (só SITE): host arbitrário fica em túnel.
        let site_only = vec![engine::SiteStatusItem {
            entity_id: "s1".into(),
            display_name: "S1".into(),
            target_type: "SITE".into(),
            pattern: "blocked.local".into(),
            daily_quota_seconds: 1800,
            consumed_seconds: 1800,
            remaining_seconds: 0,
            is_blocked: true,
            emergency_tokens_remaining: 0,
            is_weekend: false,
            weekend_quota_seconds: None,
            breath_seconds: 0,
            is_active_day: true,
            is_whitelisted: false,
        }];
        assert!(!should_intercept_host("news.local", &f, &site_only, &pinned));
        assert!(should_intercept_host("blocked.local", &f, &site_only, &pinned));

        // 2. KEYWORD ativa: intercepta hosts comuns e Google Search para ler path/query,
        // mas respeita ALWAYS_PASSTHROUGH_SUFFIXES e pinned_bypass (bancos/apps).
        let kw_active = vec![mk_kw("kw1", "jogos", true, true, false)];
        assert!(should_intercept_host("news.local", &f, &kw_active, &pinned));
        assert!(should_intercept_host("www.google.com", &f, &kw_active, &pinned));
        assert!(!should_intercept_host("bank.example.org", &f, &kw_active, &pinned));
        assert!(!should_intercept_host("accounts.google.com", &f, &kw_active, &pinned));
        assert!(!should_intercept_host("ocsp.digicert.com", &f, &kw_active, &pinned));
        assert!(!is_never_pinned_bypass_for("bank.example.org", &kw_active));
        assert!(is_never_pinned_bypass_for("jogos.example.org", &kw_active));

        // 3. KEYWORD inativa por horário (!is_active_day, fora da janela sem cota) ou whitelisted: túnel continua.
        let kw_inactive_day = vec![mk_kw("kw_off", "jogos", false, false, false)];
        assert!(!should_intercept_host("news.local", &f, &kw_inactive_day, &HashSet::new()));
        let mut kw_outside_window = mk_kw("kw_win_off", "jogos", false, true, false);
        kw_outside_window.daily_quota_seconds = 86400;
        assert!(!should_intercept_host("news.local", &f, &[kw_outside_window], &HashSet::new()));
        let kw_whitelisted = vec![mk_kw("kw_wl", "jogos", false, true, true)];
        assert!(!should_intercept_host("news.local", &f, &kw_whitelisted, &HashSet::new()));
    }

    #[test]
    fn subresource_block_decision_unit() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_subres_unit_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");

        engine::save_rule("r_blk", "Blocked", 1800, "SELF_CONTROL", "SITE", "blocked.example", None, None).unwrap();
        engine::toggle_entity_block("r_blk", true).unwrap();
        engine::save_rule("r_br", "Breath", 1800, "SELF_CONTROL", "SITE", "breath.example", None, None).unwrap();
        engine::set_rule_breath_seconds("r_br", 10).unwrap();
        engine::save_rule("r_ok", "Allowed", 1800, "SELF_CONTROL", "SITE", "allowed.example", None, None).unwrap();
        db::save_whitelist_group("wl_sub", "WL", r#"{"apps":[],"sites":["ok.blocked.example"]}"#).unwrap();

        let rules = engine::get_all_site_rules_status();
        let now = crate::trusted_time::now_secs();
        let mut adult = crate::adult::AdultFilterSettings::default();
        adult.enabled = true;
        adult.use_domain_list = true;
        adult.log_attempts = true;

        assert!(should_block_subresource("https://blocked.example/app.js", &adult, &rules, now));
        assert!(should_block_subresource("https://pornhub.com/thumb.jpg", &adult, &rules, now));
        assert!(should_block_subresource("https://breath.example/widget.js", &adult, &rules, now));
        assert!(!should_block_subresource("https://allowed.example/app.js", &adult, &rules, now));
        assert!(!should_block_subresource("https://ok.blocked.example/app.js", &adult, &rules, now));
        assert!(!should_block_subresource("https://docs.example/main.js", &adult, &rules, now));

        // Adult sub-resource check must not log into adult_block_events.
        let adult_events: i64 = db::get_conn()
            .lock()
            .query_row("SELECT COUNT(*) FROM adult_block_events", [], |r| r.get(0))
            .unwrap_or(0);
        assert_eq!(adult_events, 0);

        // Adult allowlist exempts sub-resource.
        adult.allowlist.push("pornhub.com".to_string());
        assert!(!should_block_subresource("https://pornhub.com/thumb.jpg", &adult, &rules, now));

        // Active breath grace allows sub-resource.
        crate::attempts::grant_breath_grace_at("r_br", now).unwrap();
        assert!(!should_block_subresource("https://breath.example/widget.js", &adult, &rules, now + 5));

        let _ = std::fs::remove_file(&db_file);
    }

    #[test]
    fn subresource_keyword_vs_domain_scope_unit() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir()
            .join(format!("chronos_subres_kw_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");

        engine::save_rule("r_kw_blk", "KwGame", 1800, "SELF_CONTROL", "KEYWORD", "game", None, None).unwrap();
        engine::toggle_entity_block("r_kw_blk", true).unwrap();
        engine::save_rule("r_kw_br", "KwPlay", 1800, "SELF_CONTROL", "KEYWORD", "play", None, None).unwrap();
        engine::set_rule_breath_seconds("r_kw_br", 10).unwrap();
        engine::save_rule("r_dom_blk", "DomBlk", 1800, "SELF_CONTROL", "SITE", "subleak.local", None, None).unwrap();
        engine::toggle_entity_block("r_dom_blk", true).unwrap();
        engine::save_rule(
            "r_grp_mix",
            "GroupMix",
            1800,
            "SELF_CONTROL",
            "SITE_GROUP",
            r#"{"sites":["siteblk.example"],"keywords":["video"]}"#,
            None,
            None,
        )
        .unwrap();
        engine::toggle_entity_block("r_grp_mix", true).unwrap();
        engine::save_rule("r_dom_br", "DomBr", 1800, "SELF_CONTROL", "SITE", "breath.example", None, None).unwrap();
        engine::set_rule_breath_seconds("r_dom_br", 10).unwrap();

        let rules = engine::get_all_site_rules_status();
        let now = crate::trusted_time::now_secs();
        let adult = crate::adult::AdultFilterSettings::default();

        // KEYWORD rules (blocked or breath) must NOT block sub-resources (neither path nor host substring).
        assert!(!should_block_subresource("https://other.local/game-engine.js", &adult, &rules, now));
        assert!(!should_block_subresource("https://game.other.local/bundle.js", &adult, &rules, now));
        assert!(!should_block_subresource("https://other.local/play-widget.js", &adult, &rules, now));
        assert!(!should_block_subresource("https://other.local/video.mp4", &adult, &rules, now));

        // Domain rules block exact host and subdomains, never unrelated suffix lookalikes.
        assert!(should_block_subresource("https://sub.subleak.local/secret.js", &adult, &rules, now));
        assert!(should_block_subresource("https://cdn.siteblk.example/a.js", &adult, &rules, now));
        assert!(!should_block_subresource("https://notsubleak.local/secret.js", &adult, &rules, now));

        // Breath-graced domain rule must not fall through to blocked KEYWORD rule on path.
        crate::attempts::grant_breath_grace_at("r_dom_br", now).unwrap();
        assert!(!should_block_subresource("https://breath.example/game.js", &adult, &rules, now + 5));

        let _ = std::fs::remove_file(&db_file);
    }

    #[test]
    fn proxy_state_policy_cache_ttl_unit() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        assert!(SUBRESOURCE_RULES_CACHE_TTL <= std::time::Duration::from_secs(2));

        let db_file = std::env::temp_dir()
            .join(format!("chronos_subres_cache_{}.db", std::process::id()))
            .to_string_lossy()
            .into_owned();
        let _ = std::fs::remove_file(&db_file);
        db::init_db(&db_file).expect("init temp db");

        let temp_ca = std::env::temp_dir().join(format!("chronos_ca_subres_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp_ca);
        std::fs::create_dir_all(&temp_ca).unwrap();
        let state = ProxyState::new(ProxyConfig {
            bind_addr: "127.0.0.1:0".into(),
            ca_dir: temp_ca.clone(),
            host_map: HashMap::new(),
            extra_upstream_ca_pem: None,
        })
        .expect("ProxyState");

        let (rules1, _) = state.cached_policy();
        let (rules2, _) = state.cached_policy();
        assert!(Arc::ptr_eq(&rules1, &rules2), "subsequent sub-resource check within TTL must hit Arc cache");

        engine::save_rule("r_new", "New", 1800, "SELF_CONTROL", "SITE", "new.example", None, None).unwrap();
        let (rules3, _) = state.refresh_policy();
        assert!(!Arc::ptr_eq(&rules1, &rules3));
        assert!(rules3.iter().any(|r| r.entity_id == "r_new"));

        let _ = std::fs::remove_dir_all(&temp_ca);
        let _ = std::fs::remove_file(&db_file);
    }

    /// Duas regras no mesmo domínio: a 1ª sem respiro não pode esconder o respiro pendente da 2ª.
    #[test]
    fn subresource_waits_for_the_breath_of_any_matching_rule() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::init_db(":memory:").unwrap();
        let mk = |id: &str, breath: i64| engine::SiteStatusItem {
            entity_id: id.into(),
            display_name: id.into(),
            target_type: "SITE".into(),
            pattern: "dupsub.example".into(),
            daily_quota_seconds: 1800,
            consumed_seconds: 0,
            remaining_seconds: 1800,
            is_blocked: false,
            emergency_tokens_remaining: 0,
            is_weekend: false,
            weekend_quota_seconds: None,
            breath_seconds: breath,
            is_active_day: true,
            is_whitelisted: false,
        };
        let rules = [mk("r_plain", 0), mk("r_dup_br", 10)];
        let adult = crate::adult::AdultFilterSettings { enabled: false, ..Default::default() };
        let now = crate::trusted_time::now_secs();
        assert!(should_block_subresource("https://dupsub.example/a.js", &adult, &rules, now));
        crate::attempts::grant_breath_grace_at("r_dup_br", now).unwrap();
        assert!(!should_block_subresource("https://dupsub.example/a.js", &adult, &rules, now));
    }

    /// Mesmos casos de R2-2 em `test_e2e/extensions/enforcement_bugs.test.js`.
    #[test]
    fn focus_filter_applies_only_to_the_real_host_or_subdomain() {
        // Alguns filtros vêm ligados de fábrica: parte de tudo desligado.
        let off = || db::FocusFilters {
            yt_block_shorts: false,
            yt_block_playables: false,
            yt_educational_mode: false,
            yt_block_sidebar: false,
            yt_block_comments: false,
            ig_block_reels: false,
            ig_block_feed: false,
            ig_block_comments: false,
            tt_block_feed: false,
            rd_block_feed: false,
            rd_block_comments: false,
            tw_block_feed: false,
            tw_block_trends: false,
            li_block_feed: false,
            global_grayscale: false,
            global_block_notifications: false,
            ..Default::default()
        };
        let f = |set: fn(&mut db::FocusFilters)| {
            let mut v = off();
            set(&mut v);
            v
        };
        let services: [(&str, db::FocusFilters, &[&str], &[&str]); 7] = [
            ("youtube.com", f(|f| f.yt_block_shorts = true), &["www.youtube.com", "m.youtube.com"], &["notyoutube.com", "youtube.com.evil.net"]),
            ("youtu.be", f(|f| f.yt_block_shorts = true), &["www.youtu.be"], &["youtu.berlin"]),
            ("instagram.com", f(|f| f.ig_block_reels = true), &["www.instagram.com"], &["myinstagram.com"]),
            ("tiktok.com", f(|f| f.tt_block_feed = true), &["www.tiktok.com"], &["nottiktok.com"]),
            ("reddit.com", f(|f| f.rd_block_feed = true), &["old.reddit.com"], &["notreddit.com"]),
            ("x.com", f(|f| f.tw_block_feed = true), &["www.x.com", "mobile.twitter.com", "twitter.com"], &["www.netflix.com", "www.dropbox.com", "phoenix.com", "nottwitter.com"]),
            ("linkedin.com", f(|f| f.li_block_feed = true), &["www.linkedin.com"], &["notlinkedin.com"]),
        ];
        let css = |h: &str, f: &db::FocusFilters| build_initial_css(h, f);
        for (host, filters, yes, no) in &services {
            let (dot, upper) = (format!("{host}."), host.to_uppercase());
            for h in [*host, dot.as_str(), upper.as_str()].iter().chain(yes.iter()) {
                assert_ne!(css(h, filters), "", "{h} deve ser filtrado");
            }
            for h in no.iter() {
                assert_eq!(css(h, filters), "", "{h} não é {host}");
            }
        }
        let ig = f(|f| f.ig_block_reels = true);
        let yt = f(|f| f.yt_block_shorts = true);
        assert_eq!(check_focus_redirect("myinstagram.com", "/reels/", &ig), None);
        assert_eq!(check_focus_redirect("notyoutube.com", "/shorts/a", &yt), None);
        for h in ["www.instagram.com.", "www.instagram.com:443"] {
            assert_eq!(check_focus_redirect(h, "/reels/", &ig), Some(format!("https://{h}/")));
        }
    }

    /// Mesmos casos de R2-3: `/reelsbrasil` e `/explorerio` são perfis, não a área bloqueada.
    #[test]
    fn focus_filter_matches_the_whole_path_segment() {
        let f = db::FocusFilters { ig_block_reels: true, ig_block_feed: true, yt_block_shorts: true, ..Default::default() };
        let ig = |p: &str| check_focus_redirect("www.instagram.com", p, &f).is_some();
        let yt = |p: &str| check_focus_redirect("www.youtube.com", p, &f).is_some();
        for p in ["/reelsbrasil", "/reelsbrasil/", "/reels.br/", "/reels_br/", "/explorerio/", "/explore.rio/", "/reelbrasil/"] {
            assert!(!ig(p), "{p} é um perfil");
        }
        for p in ["/reels", "/reels/", "/reels/C1/", "/REELS/", "/reels?x=1", "/reel/C1/", "/explore", "/explore/", "/explore/tags/a/"] {
            assert!(ig(p), "{p} deve seguir bloqueado");
        }
        assert!(!yt("/shortsbrasil"));
        for p in ["/shorts", "/shorts/", "/shorts/abc", "/SHORTS/abc"] {
            assert!(yt(p), "{p} deve seguir bloqueado");
        }

        let css = build_initial_css("www.instagram.com", &f) + &build_initial_css("www.youtube.com", &f);
        let values = |op: &str| -> Vec<String> {
            css.split(op).skip(1).filter_map(|s| s.split('"').next().map(str::to_string)).collect()
        };
        let (exact, prefix, anywhere) = (values("[href=\""), values("[href^=\""), values("a[href*=\""));
        // `:has(a[href*=…])` esconde o cartão, não o link: aqui só contam os links.
        let hidden = |href: &str| {
            exact.iter().any(|x| x == href)
                || prefix.iter().any(|x| href.starts_with(x.as_str()))
                || anywhere.iter().any(|x| href.contains(x.as_str()))
        };
        for h in ["/reelsbrasil/", "/explorerio/", "/shortsbrasil"] {
            assert!(!hidden(h), "link {h} não deve sumir");
        }
        for h in ["/reels", "/reels/", "/reels?x=1", "/reel/a/", "/explore", "/explore/", "/explore?x=1", "/shorts", "/shorts/a", "/shorts?x=1"] {
            assert!(hidden(h), "link {h} deve sumir");
        }
    }

    #[test]
    fn google_exception_is_only_for_google_domains() {
        for h in ["google.com", "www.google.com", "google.com.br", "maps.google.pt", "www.google.co.uk"] {
            assert!(is_google_web_host(h), "{h}");
        }
        for h in ["google.com.evil.net", "google.example.net", "www.google.example.net", "google.evil.com", "notgoogle.com"] {
            assert!(!is_google_web_host(h), "{h} não é o Google");
        }
    }
}
