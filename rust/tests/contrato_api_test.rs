#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader, Cursor, Write as _};
use std::net::{SocketAddr, TcpListener as StdTcpListener};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use jiff::tz::TimeZone;
use jiff::Timestamp;
use rust_lib_chronos_app::proxy::{CertAuthority, ProxyConfig};
use rust_lib_chronos_app::{db, engine, local_api, locked_tz, pomodoro, profile, proxy, rules_snapshot};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::RootCertStore;
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::{LazyConfigAcceptor, TlsConnector};

static HARNESS_LOCK: Mutex<()> = Mutex::new(());
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

const OFFICIAL_CHROME_ORIGIN: &str = "chrome-extension://jmbcpjljbgjabggbblfajojeahficjgi";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VerdictTable {
    cases: Vec<VerdictCase>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VerdictCase {
    id: String,
    #[serde(default)]
    smoke: bool,
    adult_filter: AdultFilterSeed,
    rules: Vec<RuleSeed>,
    request: RequestSpec,
    expected: ExpectedSpec,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AdultFilterSeed {
    enabled: bool,
    #[serde(default = "default_true")]
    use_domain_list: bool,
    #[serde(default = "default_true")]
    safe_search: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RuleSeed {
    entity_id: String,
    display_name: String,
    target_type: String,
    pattern: String,
    daily_quota_seconds: i64,
    #[serde(default)]
    consumed_seconds: i64,
    #[serde(default)]
    completely_blocked: bool,
    #[serde(default)]
    breath_seconds: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RequestSpec {
    url: String,
    host: String,
    path: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExpectedSpec {
    api_check: serde_json::Value,
    proxy_https: ExpectedProxyHttps,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExpectedProxyHttps {
    action: String,
    status: u16,
    body_contains: Option<String>,
    location_path: Option<String>,
    location_entity_id: Option<String>,
}

#[derive(Debug)]
struct HttpResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl HttpResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn header_values(&self, name: &str) -> Vec<&str> {
        self.headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
            .collect()
    }
}

#[derive(Clone)]
enum OriginBehavior {
    DefaultOk,
    HtmlWithCsp { html: String, csp: String },
}

fn pick_free_port() -> u16 {
    let listener = StdTcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    listener.local_addr().expect("local addr").port()
}

fn load_verdict_cases() -> Vec<VerdictCase> {
    let fixture_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../test_e2e/extensions/fixtures/verdict_cases.json");
    let raw = std::fs::read_to_string(&fixture_path)
        .unwrap_or_else(|e| panic!("failed reading {}: {e}", fixture_path.display()));
    let table: VerdictTable = serde_json::from_str(&raw)
        .unwrap_or_else(|e| panic!("failed parsing {}: {e}", fixture_path.display()));
    table.cases
}

struct LocalHttpsServer {
    addr: SocketAddr,
    ca_pem_path: PathBuf,
    hits: Arc<Mutex<Vec<String>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for LocalHttpsServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn start_local_https_server(
    origin_ca_dir: &Path,
    behavior: OriginBehavior,
) -> LocalHttpsServer {
    let origin_ca = Arc::new(
        CertAuthority::load_or_create(origin_ca_dir).expect("create local origin CA"),
    );
    let ca_pem_path = origin_ca_dir.join("chronos-proxy-ca.crt");
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind local https server");
    let addr = listener.local_addr().expect("local https addr");
    let hits = Arc::new(Mutex::new(Vec::new()));
    let hits_ref = Arc::clone(&hits);

    let task = tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let ca = Arc::clone(&origin_ca);
            let beh = behavior.clone();
            let hits_conn = Arc::clone(&hits_ref);
            tokio::spawn(async move {
                let acceptor = LazyConfigAcceptor::new(rustls::server::Acceptor::default(), tcp);
                let Ok(start) = acceptor.await else {
                    return;
                };
                let sni = start
                    .client_hello()
                    .server_name()
                    .unwrap_or("localhost")
                    .to_string();
                let Ok(server_cfg) = ca.server_config_for_host(&sni) else {
                    return;
                };
                let Ok(mut tls) = start.into_stream(server_cfg).await else {
                    return;
                };
                let mut buf = [0u8; 8192];
                let Ok(n) = tls.read(&mut buf).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                let req_str = String::from_utf8_lossy(&buf[..n]);
                let first_line = req_str.lines().next().unwrap_or("GET / HTTP/1.1");
                let req_path = first_line.split_whitespace().nth(1).unwrap_or("/");
                let host_hdr = req_str
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.trim()
                            .eq_ignore_ascii_case("host")
                            .then(|| v.trim().to_string())
                    })
                    .unwrap_or_else(|| sni.clone());
                hits_conn
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(format!("{host_hdr}{req_path}"));

                let resp = match beh {
                    OriginBehavior::DefaultOk => {
                        let body = format!("OK:{host_hdr}:{req_path}");
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        )
                    }
                    OriginBehavior::HtmlWithCsp { html, csp } => {
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Security-Policy: {csp}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            html.len(),
                            html
                        )
                    }
                };
                let _ = tls.write_all(resp.as_bytes()).await;
                let _ = tls.flush().await;
                let _ = tls.shutdown().await;
            });
        }
    });

    LocalHttpsServer {
        addr,
        ca_pem_path,
        hits,
        task,
    }
}

struct ProxyHarness {
    tmp_dir: PathBuf,
    db_path: PathBuf,
    ca_dir: PathBuf,
    home_dir: PathBuf,
    vault_dir: PathBuf,
    api_port: u16,
    proxy_port: u16,
    child: Child,
    https_server: LocalHttpsServer,
}

impl Drop for ProxyHarness {
    fn drop(&mut self) {
        let pid = self.child.id() as libc::pid_t;
        if pid > 0 {
            unsafe {
                libc::kill(pid, libc::SIGTERM);
            }
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                let _ = std::fs::remove_dir_all(&self.tmp_dir);
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.tmp_dir);
    }
}

fn seed_case_db(
    db_path: &Path,
    home_dir: &Path,
    vault_dir: &Path,
    adult: &AdultFilterSeed,
    rules: &[RuleSeed],
) {
    seed_db_with(db_path, home_dir, vault_dir, || seed_json_case(adult, rules));
}

struct EnvVarRestoreGuard {
    saved: Vec<(&'static str, Option<std::ffi::OsString>)>,
    reset_db: bool,
    prev_dev: Option<bool>,
}

impl EnvVarRestoreGuard {
    fn capture(keys: &[&'static str], reset_db: bool, capture_dev: bool) -> Self {
        let saved = keys.iter().map(|&k| (k, std::env::var_os(k))).collect();
        Self {
            saved,
            reset_db,
            prev_dev: capture_dev.then(profile::is_dev),
        }
    }
}

impl Drop for EnvVarRestoreGuard {
    fn drop(&mut self) {
        if self.reset_db {
            let _ = db::init_db(":memory:");
        }
        if let Some(prev) = self.prev_dev {
            profile::set_dev(prev);
        }
        for (k, val) in self.saved.drain(..) {
            match val {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
    }
}

fn seed_db_with<F: FnOnce()>(db_path: &Path, home_dir: &Path, vault_dir: &Path, f: F) {
    let _db_guard = HARNESS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _env_guard = EnvVarRestoreGuard::capture(
        &["CHRONOS_PROFILE", "HOME", "CHRONOS_VAULT_DIR"],
        true,
        false,
    );

    std::env::set_var("CHRONOS_PROFILE", "dev");
    std::env::set_var("HOME", home_dir);
    std::env::set_var("CHRONOS_VAULT_DIR", vault_dir);
    locked_tz::invalidate_cache();

    db::init_db(db_path.to_str().expect("db path utf-8")).expect("init temp db");
    f();

    {
        let conn = db::get_conn().lock();
        let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }
}

fn seed_json_case(adult: &AdultFilterSeed, rules: &[RuleSeed]) {
    let adult_json = serde_json::json!({
        "enabled": adult.enabled,
        "use_domain_list": adult.use_domain_list,
        "safe_search": adult.safe_search,
    })
    .to_string();
    db::set_config("adult_filter", &adult_json).expect("set adult_filter");

    for r in rules {
        engine::save_rule(
            &r.entity_id,
            &r.display_name,
            r.daily_quota_seconds,
            "SELF_CONTROL",
            &r.target_type,
            &r.pattern,
            None,
            None,
        )
        .expect("seed rule");
        if r.completely_blocked {
            engine::toggle_entity_block(&r.entity_id, true).expect("set blocked");
        }
        if r.breath_seconds > 0 {
            engine::set_rule_breath_seconds(&r.entity_id, r.breath_seconds).expect("set breath");
        }
        if r.consumed_seconds > 0 {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as i64;
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let conn = db::get_conn().lock();
            conn.execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                 VALUES (?1, ?2, 'test_dev', ?3, ?4, 0)",
                rusqlite::params![
                    format!("test_iv_{seq}"),
                    r.entity_id,
                    now - r.consumed_seconds,
                    now
                ],
            )
            .expect("seed usage interval");
        }
    }
}

impl ProxyHarness {
    async fn start(adult: &AdultFilterSeed, rules: &[RuleSeed], host_names: &[&str]) -> Self {
        Self::start_custom(host_names, &[], OriginBehavior::DefaultOk, || {
            seed_json_case(adult, rules);
        })
        .await
    }

    async fn start_with<F: FnOnce()>(
        host_names: &[&str],
        extra_env: &[(&str, &str)],
        seed_fn: F,
    ) -> Self {
        Self::start_custom(host_names, extra_env, OriginBehavior::DefaultOk, seed_fn).await
    }

    async fn start_custom<F: FnOnce()>(
        host_names: &[&str],
        extra_env: &[(&str, &str)],
        behavior: OriginBehavior,
        seed_fn: F,
    ) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let tmp_dir = std::env::temp_dir().join(format!(
            "chronos_contrato_api_{}_{}_{}",
            std::process::id(),
            seq,
            nanos
        ));
        let db_path = tmp_dir.join("chronos.db");
        let ca_dir = tmp_dir.join("ca");
        let origin_ca_dir = tmp_dir.join("origin_ca");
        let home_dir = tmp_dir.join("home");
        let vault_dir = tmp_dir.join("vault");
        let cloud_dir = tmp_dir.join("cloud");
        let xdg_data = tmp_dir.join("xdg_data");
        let xdg_config = tmp_dir.join("xdg_config");
        let xdg_runtime = tmp_dir.join("xdg_runtime");

        for d in [
            &tmp_dir,
            &ca_dir,
            &origin_ca_dir,
            &home_dir,
            &vault_dir,
            &cloud_dir,
            &xdg_data,
            &xdg_config,
            &xdg_runtime,
        ] {
            std::fs::create_dir_all(d).expect("create temp dir");
        }

        seed_db_with(&db_path, &home_dir, &vault_dir, seed_fn);

        let https_server = start_local_https_server(&origin_ca_dir, behavior).await;
        let host_map = host_names
            .iter()
            .map(|h| format!("{}={}", h.to_ascii_lowercase(), https_server.addr))
            .collect::<Vec<_>>()
            .join(",");

        let api_port = pick_free_port();
        let proxy_port = pick_free_port();
        let sync_port = pick_free_port();
        assert_ne!(api_port, 4545);
        assert_ne!(api_port, 5545);
        assert_ne!(proxy_port, 4546);
        assert_ne!(proxy_port, 5546);

        let mut cmd = Command::new(env!("CARGO_BIN_EXE_chronos_proxy"));
        cmd.arg("--db")
            .arg(&db_path)
            .arg("--ca-dir")
            .arg(&ca_dir)
            .env("CHRONOS_PROFILE", "dev")
            .env("CHRONOS_API_BIND", format!("127.0.0.1:{api_port}"))
            .env("CHRONOS_PROXY_BIND", format!("127.0.0.1:{proxy_port}"))
            .env("CHRONOS_SYNC_PORT", sync_port.to_string())
            .env("CHRONOS_TEST_HOST_MAP", &host_map)
            .env("CHRONOS_EXTRA_CA_PEM", &https_server.ca_pem_path)
            .env("CHRONOS_VAULT_DIR", &vault_dir)
            .env("CHRONOS_CLOUD_DIR", &cloud_dir)
            .env("CHRONOS_GUARD_SOCKET", tmp_dir.join("guard.sock"))
            .env("HOME", &home_dir)
            .env("XDG_DATA_HOME", &xdg_data)
            .env("XDG_CONFIG_HOME", &xdg_config)
            .env("XDG_RUNTIME_DIR", &xdg_runtime)
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("DISPLAY")
            .env_remove("HYPRLAND_INSTANCE_SIGNATURE")
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        for (k, v) in extra_env {
            cmd.env(k, v);
        }

        let child = cmd.spawn().expect("spawn chronos_proxy");
        let harness = Self {
            tmp_dir,
            db_path,
            ca_dir,
            home_dir,
            vault_dir,
            api_port,
            proxy_port,
            child,
            https_server,
        };
        harness.wait_ready().await;
        harness
    }

    async fn wait_ready(&self) {
        let ca_crt = self.ca_dir.join("chronos-proxy-ca.crt");
        let deadline = std::time::Instant::now() + Duration::from_secs(12);
        while std::time::Instant::now() < deadline {
            let api_ok = matches!(self.api_request("GET", "/api/ping", &[], None).await, Ok(r) if r.status == 200);
            let proxy_ok = TcpStream::connect(("127.0.0.1", self.proxy_port)).await.is_ok();
            if api_ok && proxy_ok && ca_crt.is_file() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        panic!(
            "chronos_proxy did not become ready on api={} proxy={}",
            self.api_port, self.proxy_port
        );
    }

    async fn api_request(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<&str>,
    ) -> Result<HttpResponse, String> {
        let mut stream = TcpStream::connect(("127.0.0.1", self.api_port))
            .await
            .map_err(|e| e.to_string())?;
        let mut req = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n",
            self.api_port
        );
        for (k, v) in headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        if let Some(b) = body {
            req.push_str(&format!(
                "Content-Type: application/json\r\nContent-Length: {}\r\n",
                b.len()
            ));
        }
        req.push_str("\r\n");
        if let Some(b) = body {
            req.push_str(b);
        }
        stream
            .write_all(req.as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        let mut raw = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut raw))
            .await
            .map_err(|_| "api read timeout".to_string())?
            .map_err(|e| e.to_string())?;
        parse_http_response(&raw)
    }

    async fn api_json_get(&self, path: &str) -> serde_json::Value {
        let resp = self
            .api_request("GET", path, &[], None)
            .await
            .unwrap_or_else(|e| panic!("GET {path} failed: {e}"));
        assert_eq!(resp.status, 200, "GET {path} status: {}", resp.body);
        serde_json::from_str(&resp.body)
            .unwrap_or_else(|e| panic!("GET {path} invalid JSON {}: {e}", resp.body))
    }

    async fn api_json_post(
        &self,
        path: &str,
        origin: Option<&str>,
        body: &str,
    ) -> (u16, serde_json::Value) {
        let mut hdrs = Vec::new();
        if let Some(orig) = origin {
            hdrs.push(("Origin", orig));
        }
        let resp = self
            .api_request("POST", path, &hdrs, Some(body))
            .await
            .unwrap_or_else(|e| panic!("POST {path} failed: {e}"));
        let json = serde_json::from_str(&resp.body)
            .unwrap_or_else(|_| serde_json::json!({ "raw": resp.body }));
        (resp.status, json)
    }

    async fn proxy_https_get(&self, host: &str, path: &str) -> Result<HttpResponse, String> {
        self.proxy_https_request(host, host, path, &[]).await
    }

    async fn proxy_https_request(
        &self,
        connect_host: &str,
        host_header: &str,
        path: &str,
        extra_headers: &[(&str, &str)],
    ) -> Result<HttpResponse, String> {
        let ca_pem = std::fs::read(self.ca_dir.join("chronos-proxy-ca.crt"))
            .map_err(|e| format!("read proxy CA: {e}"))?;
        let origin_ca_pem = std::fs::read(&self.https_server.ca_pem_path)
            .map_err(|e| format!("read origin CA: {e}"))?;
        let mut roots = RootCertStore::empty();
        for pem in [&ca_pem, &origin_ca_pem] {
            let mut cur = Cursor::new(pem);
            for cert in CertificateDer::pem_reader_iter(&mut cur).flatten() {
                roots.add(cert).map_err(|e| format!("add CA cert: {e}"))?;
            }
        }
        let client_cfg = rustls::ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let connector = TlsConnector::from(Arc::new(client_cfg));

        let mut tcp = TcpStream::connect(("127.0.0.1", self.proxy_port))
            .await
            .map_err(|e| format!("connect proxy: {e}"))?;
        let connect_req =
            format!("CONNECT {connect_host}:443 HTTP/1.1\r\nHost: {connect_host}:443\r\n\r\n");
        tcp.write_all(connect_req.as_bytes())
            .await
            .map_err(|e| format!("write CONNECT: {e}"))?;

        let mut head_buf = [0u8; 1024];
        let n = tokio::time::timeout(Duration::from_secs(5), tcp.read(&mut head_buf))
            .await
            .map_err(|_| "CONNECT read timeout".to_string())?
            .map_err(|e| format!("read CONNECT: {e}"))?;
        let connect_resp = String::from_utf8_lossy(&head_buf[..n]);
        if !connect_resp.contains("200") {
            return Err(format!("CONNECT failed: {connect_resp}"));
        }

        let sni_host = connect_host.trim_end_matches('.');
        let server_name = ServerName::try_from(connect_host.to_string())
            .or_else(|_| ServerName::try_from(sni_host.to_string()))
            .map_err(|e| format!("server name: {e}"))?;
        let mut tls = connector
            .connect(server_name, tcp)
            .await
            .map_err(|e| format!("TLS via proxy failed: {e}"))?;

        let mut req = format!(
            "GET {path} HTTP/1.1\r\nHost: {host_header}\r\nAccept: text/html\r\nSec-Fetch-Dest: document\r\nConnection: close\r\n"
        );
        for (k, v) in extra_headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str("\r\n");
        tls.write_all(req.as_bytes())
            .await
            .map_err(|e| format!("write HTTPS req: {e}"))?;
        let mut raw = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), tls.read_to_end(&mut raw))
            .await
            .map_err(|_| "proxy HTTPS read timeout".to_string())?
            .map_err(|e| format!("read HTTPS resp: {e}"))?;
        parse_http_response(&raw)
    }

    fn https_hits(&self) -> Vec<String> {
        self.https_server
            .hits
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    async fn proxy_https_connect_tunnel(
        &self,
        connect_host: &str,
        trust_proxy_ca: bool,
        trust_origin_ca: bool,
    ) -> Result<tokio_rustls::client::TlsStream<TcpStream>, String> {
        let mut roots = RootCertStore::empty();
        if trust_proxy_ca {
            let ca_pem = std::fs::read(self.ca_dir.join("chronos-proxy-ca.crt"))
                .map_err(|e| format!("read proxy CA: {e}"))?;
            let mut cur = Cursor::new(&ca_pem);
            for cert in CertificateDer::pem_reader_iter(&mut cur).flatten() {
                roots.add(cert).map_err(|e| format!("add proxy CA: {e}"))?;
            }
        }
        if trust_origin_ca {
            let origin_ca_pem = std::fs::read(&self.https_server.ca_pem_path)
                .map_err(|e| format!("read origin CA: {e}"))?;
            let mut cur = Cursor::new(&origin_ca_pem);
            for cert in CertificateDer::pem_reader_iter(&mut cur).flatten() {
                roots.add(cert).map_err(|e| format!("add origin CA: {e}"))?;
            }
        }
        let client_cfg = rustls::ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let connector = TlsConnector::from(Arc::new(client_cfg));

        let mut tcp = TcpStream::connect(("127.0.0.1", self.proxy_port))
            .await
            .map_err(|e| format!("connect proxy: {e}"))?;
        let connect_req =
            format!("CONNECT {connect_host}:443 HTTP/1.1\r\nHost: {connect_host}:443\r\n\r\n");
        tcp.write_all(connect_req.as_bytes())
            .await
            .map_err(|e| format!("write CONNECT: {e}"))?;

        let mut head_buf = [0u8; 1024];
        let n = tokio::time::timeout(Duration::from_secs(5), tcp.read(&mut head_buf))
            .await
            .map_err(|_| "CONNECT read timeout".to_string())?
            .map_err(|e| format!("read CONNECT: {e}"))?;
        let connect_resp = String::from_utf8_lossy(&head_buf[..n]);
        if !connect_resp.contains("200") {
            return Err(format!("CONNECT failed: {connect_resp}"));
        }

        let sni_host = connect_host.trim_end_matches('.');
        let server_name = ServerName::try_from(connect_host.to_string())
            .or_else(|_| ServerName::try_from(sni_host.to_string()))
            .map_err(|e| format!("server name: {e}"))?;
        connector
            .connect(server_name, tcp)
            .await
            .map_err(|e| format!("TLS via proxy failed: {e}"))
    }
}

fn current_username() -> String {
    std::env::var("USER")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "unknown".to_string())
}

fn write_vault_state(vault_dir: &Path, state_json: &serde_json::Value) {
    let vault_user_dir = vault_dir.join(current_username());
    std::fs::create_dir_all(&vault_user_dir).expect("create vault user dir");
    std::fs::write(vault_user_dir.join("state.json"), state_json.to_string())
        .expect("write state.json");
}

fn make_temp_test_dir(prefix: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("{prefix}_{}_{}_{}", std::process::id(), seq, nanos));
    std::fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

async fn raw_http_request(
    port: u16,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Result<HttpResponse, String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .map_err(|e| e.to_string())?;
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    if let Some(b) = body {
        req.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            b.len()
        ));
    }
    req.push_str("\r\n");
    if let Some(b) = body {
        req.push_str(b);
    }
    stream
        .write_all(req.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut raw))
        .await
        .map_err(|_| "api read timeout".to_string())?
        .map_err(|e| e.to_string())?;
    parse_http_response(&raw)
}

async fn raw_proxy_https_get(
    proxy_port: u16,
    ca_dir: &Path,
    connect_host: &str,
    path: &str,
) -> Result<HttpResponse, String> {
    let ca_pem = std::fs::read(ca_dir.join("chronos-proxy-ca.crt"))
        .map_err(|e| format!("read proxy CA: {e}"))?;
    let mut roots = RootCertStore::empty();
    let mut cur = Cursor::new(&ca_pem);
    for cert in CertificateDer::pem_reader_iter(&mut cur).flatten() {
        roots.add(cert).map_err(|e| format!("add proxy CA: {e}"))?;
    }
    let client_cfg = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let connector = TlsConnector::from(Arc::new(client_cfg));

    let mut tcp = TcpStream::connect(("127.0.0.1", proxy_port))
        .await
        .map_err(|e| format!("connect proxy: {e}"))?;
    let connect_req =
        format!("CONNECT {connect_host}:443 HTTP/1.1\r\nHost: {connect_host}:443\r\n\r\n");
    tcp.write_all(connect_req.as_bytes())
        .await
        .map_err(|e| format!("write CONNECT: {e}"))?;
    let mut head_buf = [0u8; 1024];
    let n = tokio::time::timeout(Duration::from_secs(5), tcp.read(&mut head_buf))
        .await
        .map_err(|_| "CONNECT read timeout".to_string())?
        .map_err(|e| format!("read CONNECT: {e}"))?;
    let connect_resp = String::from_utf8_lossy(&head_buf[..n]);
    if !connect_resp.contains("200") {
        return Err(format!("CONNECT failed: {connect_resp}"));
    }
    let server_name = ServerName::try_from(connect_host.to_string())
        .map_err(|e| format!("server name: {e}"))?;
    let mut tls = connector
        .connect(server_name, tcp)
        .await
        .map_err(|e| format!("TLS via proxy failed: {e}"))?;
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {connect_host}\r\nAccept: text/html\r\nSec-Fetch-Dest: document\r\nConnection: close\r\n\r\n"
    );
    tls.write_all(req.as_bytes())
        .await
        .map_err(|e| format!("write HTTPS req: {e}"))?;
    let mut raw = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), tls.read_to_end(&mut raw))
        .await
        .map_err(|_| "proxy HTTPS read timeout".to_string())?
        .map_err(|e| format!("read HTTPS resp: {e}"))?;
    parse_http_response(&raw)
}

fn build_minimal_crx3(version: &str) -> Vec<u8> {
    let manifest = format!("{{\"manifest_version\":3,\"name\":\"ChronosTest\",\"version\":\"{version}\"}}");
    let fname = b"manifest.json";
    let mbytes = manifest.as_bytes();
    let mut zip = Vec::new();
    zip.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04]); // local file header
    zip.extend_from_slice(&20u16.to_le_bytes()); // version needed
    zip.extend_from_slice(&0u16.to_le_bytes()); // flags
    zip.extend_from_slice(&0u16.to_le_bytes()); // stored
    zip.extend_from_slice(&0u16.to_le_bytes()); // mtime
    zip.extend_from_slice(&0u16.to_le_bytes()); // mdate
    zip.extend_from_slice(&0u32.to_le_bytes()); // crc32
    zip.extend_from_slice(&(mbytes.len() as u32).to_le_bytes()); // comp_size
    zip.extend_from_slice(&(mbytes.len() as u32).to_le_bytes()); // uncomp_size
    zip.extend_from_slice(&(fname.len() as u16).to_le_bytes()); // name_len
    zip.extend_from_slice(&0u16.to_le_bytes()); // extra_len
    zip.extend_from_slice(fname);
    zip.extend_from_slice(mbytes);

    let mut crx = Vec::new();
    crx.extend_from_slice(b"Cr24");
    crx.extend_from_slice(&3u32.to_le_bytes());
    crx.extend_from_slice(&0u32.to_le_bytes());
    crx.extend_from_slice(&zip);
    crx
}

async fn start_bad_tls_server() -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind bad tls");
    let addr = listener.local_addr().expect("bad tls addr");
    let task = tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 256];
                let _ = tcp.read(&mut buf).await;
                let _ = tcp.write_all(b"HTTP/1.1 400 Bad TLS\r\n\r\n").await;
                let _ = tcp.shutdown().await;
            });
        }
    });
    (addr, task)
}

fn run_degraded_subproc_child() {
    let db_path = std::env::var("CHRONOS_SUBPROC_DB").expect("CHRONOS_SUBPROC_DB");
    rt().block_on(async move {
        let init_res = db::init_db(&db_path);
        assert!(init_res.is_err(), "expected db::init_db to fail in degraded child");
        let loaded = rules_snapshot::load_snapshot_from_vault_for_corrupt_db();
        assert!(loaded, "expected vault snapshot to load in degraded child");

        let api_port = pick_free_port();
        let api_bind = format!("127.0.0.1:{api_port}");
        tokio::spawn(async move {
            let _ = local_api::run_local_api_server(&api_bind).await;
        });

        let mut cfg = ProxyConfig::from_env();
        cfg.bind_addr = "127.0.0.1:0".to_string();
        let proxy_addr = proxy::spawn_proxy_for_test(cfg)
            .await
            .expect("spawn degraded proxy");

        // Wait until local API accepts connections before signaling parent.
        for _ in 0..50 {
            if TcpStream::connect(("127.0.0.1", api_port)).await.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        println!("CHRONOS_SUBPROC_READY {api_port} {}", proxy_addr.port());
        let _ = std::io::stdout().flush();

        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    });
}

struct SubprocGuard {
    child: Child,
}

impl Drop for SubprocGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn spawn_degraded_subproc(
    test_fn_name: &str,
    db_path: &Path,
    ca_dir: &Path,
    home_dir: &Path,
    vault_dir: &Path,
    host_map: &str,
    extra_ca_pem: &Path,
) -> (SubprocGuard, u16, u16) {
    let exe = std::env::current_exe().expect("current_exe");
    let mut child = Command::new(exe)
        .arg("--exact")
        .arg(test_fn_name)
        .arg("--nocapture")
        .env("CHRONOS_SUBPROC_ROLE", "child")
        .env("CHRONOS_SUBPROC_DB", db_path)
        .env("CHRONOS_CA_DIR", ca_dir)
        .env("CHRONOS_VAULT_DIR", vault_dir)
        .env("CHRONOS_PROFILE", "dev")
        .env("CHRONOS_TEST_HOST_MAP", host_map)
        .env("CHRONOS_EXTRA_CA_PEM", extra_ca_pem)
        .env("HOME", home_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn degraded child");

    let stdout = child.stdout.take().expect("child stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let mut ready_ports = None;
    while std::time::Instant::now() < deadline {
        line.clear();
        let n = reader.read_line(&mut line).expect("read child stdout");
        if n == 0 {
            break;
        }
        if let Some(rest) = line.trim().strip_prefix("CHRONOS_SUBPROC_READY ") {
            let parts: Vec<&str> = rest.split_whitespace().collect();
            if parts.len() == 2 {
                let api_p: u16 = parts[0].parse().expect("api port");
                let proxy_p: u16 = parts[1].parse().expect("proxy port");
                ready_ports = Some((api_p, proxy_p));
                break;
            }
        }
    }
    let (api_port, proxy_port) = ready_ports.unwrap_or_else(|| {
        let _ = child.kill();
        panic!("degraded subproc did not print READY; last line={line:?}");
    });
    (SubprocGuard { child }, api_port, proxy_port)
}

fn parse_http_response(raw: &[u8]) -> Result<HttpResponse, String> {
    let text = String::from_utf8_lossy(raw);
    let (head, body) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| format!("malformed HTTP response: {text}"))?;
    let mut lines = head.lines();
    let status_line = lines.next().unwrap_or("");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| format!("invalid status line: {status_line}"))?;
    let headers = lines
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            Some((k.trim().to_string(), v.trim().to_string()))
        })
        .collect();
    Ok(HttpResponse {
        status,
        headers,
        body: body.to_string(),
    })
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio rt")
}

fn seed_site_rule(
    entity_id: &str,
    display_name: &str,
    target_type: &str,
    pattern: &str,
    daily_quota_seconds: i64,
    completely_blocked: bool,
    breath_seconds: i64,
    schedule_json: Option<&str>,
) {
    engine::save_rule(
        entity_id,
        display_name,
        daily_quota_seconds,
        "SELF_CONTROL",
        target_type,
        pattern,
        None,
        schedule_json,
    )
    .expect("seed_site_rule");
    if completely_blocked {
        engine::toggle_entity_block(entity_id, true).expect("toggle block");
    }
    if breath_seconds > 0 {
        engine::set_rule_breath_seconds(entity_id, breath_seconds).expect("set breath");
    }
}

fn seed_usage(entity_id: &str, ended_at_utc: i64, duration_seconds: i64) {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let conn = db::get_conn().lock();
    conn.execute(
        "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
         VALUES (?1, ?2, 'test_dev', ?3, ?4, 0)",
        rusqlite::params![
            format!("test_iv_{seq}"),
            entity_id,
            ended_at_utc - duration_seconds,
            ended_at_utc,
        ],
    )
    .expect("seed usage");
}

fn seed_adult_disabled() {
    db::set_config(
        "adult_filter",
        &serde_json::json!({ "enabled": false, "use_domain_list": false, "safe_search": false })
            .to_string(),
    )
    .expect("disable adult");
}

fn run_verdict_smoke_case(case_id: &str) {
    let case = load_verdict_cases()
        .into_iter()
        .find(|c| c.id == case_id)
        .unwrap_or_else(|| panic!("case {case_id} missing in verdict_cases.json"));
    assert!(case.smoke, "{case_id} must be marked smoke");

    rt().block_on(async {
        let hosts = vec![case.request.host.as_str()];
        let harness = ProxyHarness::start(&case.adult_filter, &case.rules, &hosts).await;

        let check_path = format!("/api/check?url={}", url_encode(&case.request.url));
        let actual_json = harness.api_json_get(&check_path).await;
        if let Some(expected_obj) = case.expected.api_check.as_object() {
            for (k, exp_v) in expected_obj {
                assert_eq!(
                    actual_json.get(k),
                    Some(exp_v),
                    "{}: /api/check field '{k}' mismatch in {actual_json}",
                    case.id
                );
            }
        }

        let proxy_resp = harness
            .proxy_https_get(&case.request.host, &case.request.path)
            .await
            .unwrap_or_else(|e| panic!("{}: proxy HTTPS failed: {e}", case.id));
        assert_eq!(
            proxy_resp.status, case.expected.proxy_https.status,
            "{}: proxy status mismatch: {:?}",
            case.id, proxy_resp
        );

        match case.expected.proxy_https.action.as_str() {
            "allow" => {
                let needle = case
                    .expected
                    .proxy_https
                    .body_contains
                    .as_deref()
                    .expect("bodyContains");
                assert!(
                    proxy_resp.body.contains(needle),
                    "{}: expected body containing {needle:?}, got {:?}",
                    case.id,
                    proxy_resp.body
                );
            }
            "redirect_blocked" => {
                let loc = proxy_resp
                    .header("location")
                    .unwrap_or_else(|| panic!("{}: missing Location header", case.id));
                let exp_path = case
                    .expected
                    .proxy_https
                    .location_path
                    .as_deref()
                    .unwrap_or("/blocked");
                let exp_entity = case
                    .expected
                    .proxy_https
                    .location_entity_id
                    .as_deref()
                    .expect("locationEntityId");
                assert!(loc.contains(exp_path), "{}: Location={loc}", case.id);
                assert!(
                    loc.contains(&format!("entityId={exp_entity}")),
                    "{}: Location={loc} missing entityId={exp_entity}",
                    case.id
                );

                let pq = loc
                    .find("/blocked")
                    .map(|idx| &loc[idx..])
                    .unwrap_or("/blocked");
                let blocked_page = harness
                    .api_request("GET", pq, &[], None)
                    .await
                    .unwrap_or_else(|e| panic!("{}: GET {pq} failed: {e}", case.id));
                assert_eq!(blocked_page.status, 200, "{}: /blocked status", case.id);
                assert!(
                    blocked_page.body.contains("<html") || blocked_page.body.contains("<!DOCTYPE"),
                    "{}: /blocked did not return HTML",
                    case.id
                );
            }
            other => panic!("unsupported proxyHttps action {other}"),
        }
    });
}

fn day_start_and_hm_in_tz(tz_name: &str, now_secs: i64) -> (i64, i32, i32, i32) {
    let tz = TimeZone::get(tz_name).expect("valid iana tz");
    let ts = Timestamp::from_second(now_secs).expect("ts");
    let zdt = ts.to_zoned_datetime(tz.clone());
    let day_start_zoned = zdt
        .date()
        .at(0, 0, 0, 0)
        .to_zoned_datetime(tz)
        .expect("midnight in tz");
    let iso_day = zdt.weekday().to_monday_one_offset() as i32;
    (
        day_start_zoned.timestamp().as_second(),
        zdt.hour() as i32,
        zdt.minute() as i32,
        iso_day,
    )
}

fn fmt_hhmm(mins_from_midnight: i32) -> String {
    let m = mins_from_midnight.rem_euclid(24 * 60);
    format!("{:02}:{:02}", m / 60, m % 60)
}

// ===========================================================================
// Smoke cases (MINI-ETAPA 1)
// ===========================================================================

#[test]
fn smoke_01_allow_site_rule_through_proxy_and_api() {
    run_verdict_smoke_case("SMOKE-ALLOW");
}

#[test]
fn smoke_02_block_total_site_rule_redirects_to_blocked() {
    run_verdict_smoke_case("SMOKE-BLOCK-TOTAL");
}

#[test]
fn smoke_03_adult_filter_blocks_known_domain() {
    run_verdict_smoke_case("SMOKE-ADULT-BLOCK");
}

// ===========================================================================
// Port fix verification (MINI-ETAPA 2a)
// ===========================================================================

#[test]
fn port_fix_a_release_binary_ignores_env() {
    assert!(!profile::allow_port_env_for(false, false, false, "none"));
    assert!(!profile::allow_port_env_for(false, false, true, "none"));
    assert_eq!(
        profile::resolve_port_for(
            "linux",
            4545,
            5545,
            false,
            false,
            false,
            "none",
            Some("127.0.0.1:19999"),
            Some("19998"),
        ),
        4545
    );
    assert_eq!(
        profile::resolve_bind_addr_for(
            "linux",
            4546,
            5546,
            false,
            false,
            false,
            "none",
            Some("127.0.0.1:19999"),
            None,
        ),
        "127.0.0.1:4546"
    );
}

#[test]
fn port_fix_b_ab_active_in_vault_ignores_env_even_with_dev_profile() {
    if std::env::var("CHRONOS_PORT_FIX_B_CHILD").as_deref() != Ok("1") {
        let exe = std::env::current_exe().expect("current_exe");
        let output = Command::new(exe)
            .arg("--exact")
            .arg("port_fix_b_ab_active_in_vault_ignores_env_even_with_dev_profile")
            .arg("--nocapture")
            .env("CHRONOS_PORT_FIX_B_CHILD", "1")
            .output()
            .expect("spawn port_fix_b child");
        assert!(
            output.status.success(),
            "port_fix_b child failed (status={:?}):\nstdout={}\nstderr={}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    let _guard = HARNESS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _env_guard = EnvVarRestoreGuard::capture(
        &[
            "CHRONOS_VAULT_DIR",
            "CHRONOS_PROFILE",
            "CHRONOS_API_BIND",
            "CHRONOS_PROXY_BIND",
            "CHRONOS_SYNC_PORT",
        ],
        false,
        true,
    );
    let tmp = std::env::temp_dir().join(format!(
        "chronos_port_ab_{}_{}",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let user = std::env::var("USER")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "unknown".to_string());
    let vault_user_dir = tmp.join(&user);
    std::fs::create_dir_all(&vault_user_dir).expect("create vault user dir");
    std::fs::write(
        vault_user_dir.join("state.json"),
        serde_json::json!({
            "snapshot": {
                "config": {
                    "anti_cheat_mode": "CHALLENGE"
                }
            }
        })
        .to_string(),
    )
    .expect("write state.json");

    std::env::set_var("CHRONOS_VAULT_DIR", &tmp);
    std::env::set_var("CHRONOS_PROFILE", "dev");
    std::env::set_var("CHRONOS_API_BIND", "127.0.0.1:19991");
    std::env::set_var("CHRONOS_PROXY_BIND", "127.0.0.1:19992");
    std::env::set_var("CHRONOS_SYNC_PORT", "19993");

    // (a) Dev + AB ativo + env setada -> ignora env, mantem portas padrao DEV (5545/5546/5548)
    profile::set_dev(true);
    assert_eq!(profile::api_port(), 5545);
    assert_eq!(profile::api_bind_addr(), "127.0.0.1:5545");
    assert_eq!(profile::proxy_port(), 5546);
    assert_eq!(profile::proxy_bind_addr(), "127.0.0.1:5546");
    assert_eq!(profile::sync_port(), 5548);

    // (b) Release + AB ativo + env setada -> ignora env, mantem portas padrao RELEASE (4545/4546/4548)
    profile::set_dev(false);
    assert_eq!(profile::api_port(), 4545);
    assert_eq!(profile::api_bind_addr(), "127.0.0.1:4545");
    assert_eq!(profile::proxy_port(), 4546);
    assert_eq!(profile::proxy_bind_addr(), "127.0.0.1:4546");
    assert_eq!(profile::sync_port(), 4548);

    drop(_env_guard);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn port_fix_c_ephemeral_ports_propagate_to_pac_and_redirect_location() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&["portcheck.local"], &[], || {
            seed_adult_disabled();
            seed_site_rule(
                "r_portcheck",
                "Port Check",
                "SITE",
                "portcheck.local",
                1800,
                true,
                0,
                None,
            );
        })
        .await;

        let status = harness.api_json_get("/api/status").await;
        assert_eq!(status["port"], harness.api_port);

        let pac = harness
            .api_request("GET", "/proxy.pac", &[], None)
            .await
            .expect("GET /proxy.pac");
        assert!(
            pac.body
                .contains(&format!("PROXY 127.0.0.1:{}; DIRECT", harness.proxy_port)),
            "PAC did not use ephemeral proxy port {}: {}",
            harness.proxy_port,
            pac.body
        );

        let redir = harness
            .proxy_https_get("portcheck.local", "/")
            .await
            .expect("proxy redir");
        assert_eq!(redir.status, 302);
        let loc = redir.header("location").expect("Location header");
        assert!(
            loc.starts_with(&format!("http://127.0.0.1:{}/blocked", harness.api_port)),
            "302 Location should use ephemeral api_port {}, got {loc}",
            harness.api_port
        );
    });
}

// ===========================================================================
// Verdicts: V-* (24 cases)
// ===========================================================================

#[test]
fn v_site_allow() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&["allow.local"], &[], || {
            seed_adult_disabled();
            seed_site_rule("v_allow", "Allow", "SITE", "allow.local", 1800, false, 0, None);
        })
        .await;

        let j = harness
            .api_json_get("/api/check?url=https%3A%2F%2Fallow.local%2Fpage")
            .await;
        assert_eq!(j["blocked"], false);
        assert_eq!(j["entityId"], "v_allow");
        assert_eq!(j["remainingSeconds"], 1800);

        let p = harness.proxy_https_get("allow.local", "/page").await.unwrap();
        assert_eq!(p.status, 200);
        assert!(p.body.contains("OK:allow.local:/page"));
    });
}

#[test]
fn v_site_total() {
    rt().block_on(async {
        let harness =
            ProxyHarness::start_with(&["blocked.local", "sub.blocked.local"], &[], || {
                seed_adult_disabled();
                seed_site_rule(
                    "v_total",
                    "Blocked Total",
                    "SITE",
                    "blocked.local",
                    1800,
                    true,
                    0,
                    None,
                );
            })
            .await;

        for u in [
            "https://blocked.local/",
            "https://sub.blocked.local/watch",
            "https://blocked.local:443/x",
        ] {
            let j = harness
                .api_json_get(&format!("/api/check?url={}", url_encode(u)))
                .await;
            assert_eq!(j["blocked"], true, "url={u} json={j}");
            assert_eq!(j["entityId"], "v_total");
        }

        for (h, path) in [("blocked.local", "/"), ("sub.blocked.local", "/watch")] {
            let p = harness.proxy_https_get(h, path).await.unwrap();
            assert_eq!(p.status, 302, "host={h}");
            let loc = p.header("location").expect("Location");
            assert!(loc.contains("/blocked") && loc.contains("entityId=v_total"), "{loc}");
        }
    });
}

#[test]
fn v_site_boundary() {
    rt().block_on(async {
        let harness =
            ProxyHarness::start_with(&["notexample.com", "example.com.evil.org"], &[], || {
                seed_adult_disabled();
                seed_site_rule(
                    "v_boundary",
                    "Example",
                    "SITE",
                    "example.com",
                    1800,
                    true,
                    0,
                    None,
                );
            })
            .await;

        for host in ["notexample.com", "example.com.evil.org"] {
            let u = format!("https://{host}/");
            let j = harness
                .api_json_get(&format!("/api/check?url={}", url_encode(&u)))
                .await;
            assert_eq!(j["blocked"], false, "host={host} json={j}");
            assert_eq!(j["matched"], false, "host={host} json={j}");

            let p = harness.proxy_https_get(host, "/").await.unwrap();
            assert_eq!(p.status, 200, "host={host}");
            assert!(p.body.contains(&format!("OK:{host}:/")));
        }
    });
}

#[test]
fn v_quota_zero() {
    rt().block_on(async {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let harness = ProxyHarness::start_with(&["quota.local"], &[], || {
            seed_adult_disabled();
            seed_site_rule("v_quota", "Quota", "SITE", "quota.local", 600, false, 0, None);
            seed_usage("v_quota", now, 600);
        })
        .await;

        let j = harness
            .api_json_get("/api/check?url=https%3A%2F%2Fquota.local%2F")
            .await;
        assert_eq!(j["blocked"], true);
        assert_eq!(j["remainingSeconds"], 0);

        let p = harness.proxy_https_get("quota.local", "/").await.unwrap();
        assert_eq!(p.status, 302);
        assert!(p.header("location").unwrap().contains("/blocked"));
    });
}

#[test]
fn v_keyword() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&["news.local"], &[], || {
            seed_adult_disabled();
            seed_site_rule("v_kw", "Jogos KW", "KEYWORD", "jogos", 1800, true, 0, None);
        })
        .await;

        let blocked_url = "https://news.local/a?q=jogos";
        let j = harness
            .api_json_get(&format!("/api/check?url={}", url_encode(blocked_url)))
            .await;
        assert_eq!(j["blocked"], true);
        assert_eq!(j["entityId"], "v_kw");

        let p = harness
            .proxy_https_get("news.local", "/a?q=jogos")
            .await
            .unwrap();
        assert_eq!(
            p.status, 302,
            "BUG NOVO [V-KEYWORD]: proxy.rs:681,758 pula MITM para host que nao contem a palavra-chave ('news.local' vs 'jogos'), devolvendo {} direto",
            p.status
        );
        assert!(p.header("location").unwrap().contains("entityId=v_kw"));

        let clean_p = harness.proxy_https_get("news.local", "/economia").await.unwrap();
        assert_eq!(clean_p.status, 200);
    });
}

#[test]
fn v_keyword_no_keyword_tunnels() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&["news.local", "blocked.local"], &[], || {
            seed_adult_disabled();
            seed_site_rule("v_site_only", "Blocked", "SITE", "blocked.local", 1800, true, 0, None);
        })
        .await;

        assert!(
            harness
                .proxy_https_connect_tunnel("news.local", false, true)
                .await
                .is_ok(),
            "sem KEYWORD ativa, host fora de regras deve passar em túnel direto (origin CA)"
        );
    });
}

#[test]
fn v_keyword_inactive_schedule_tunnels() {
    rt().block_on(async {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        let (_, _, _, iso_day) = day_start_and_hm_in_tz("UTC", now);
        let other_day = if iso_day == 7 { 1 } else { iso_day + 1 };
        let sched = serde_json::json!({
            "days": [other_day],
            "time_window_enabled": true,
            "time_window_start": "00:00",
            "time_window_end": "23:59",
            "time_window_mode": "BLOCK_INSIDE"
        })
        .to_string();

        let harness = ProxyHarness::start_with(&["news.local"], &[("TZ", "UTC")], || {
            seed_adult_disabled();
            db::set_config("tz_locked", "UTC").unwrap();
            seed_site_rule("v_kw_off", "Jogos KW", "KEYWORD", "jogos", 1800, true, 0, Some(&sched));
        })
        .await;

        assert!(
            harness
                .proxy_https_connect_tunnel("news.local", false, true)
                .await
                .is_ok(),
            "KEYWORD inativa por horário/dia não deve forçar MITM"
        );
        let p = harness.proxy_https_get("news.local", "/a?q=jogos").await.unwrap();
        assert_eq!(p.status, 200);
    });
}

#[test]
fn v_keyword_pinned_bank_bypass_preserved() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&["news.local", "bank.local"], &[], || {
            seed_adult_disabled();
            seed_site_rule("v_kw_pin", "Jogos KW", "KEYWORD", "jogos", 1800, true, 0, None);
        })
        .await;

        // 1ª tentativa em bank.local rejeitando CA do proxy: falha e registra em pinned_bypass.
        let first = harness
            .proxy_https_connect_tunnel("bank.local", false, true)
            .await;
        assert!(first.is_err(), "1ª conexão com pin rejeita proxy CA");

        // 2ª tentativa: pinned_bypass permite túnel direto sem interferência da KEYWORD.
        let second = harness
            .proxy_https_connect_tunnel("bank.local", false, true)
            .await;
        assert!(second.is_ok(), "2ª conexão em host pinned deve tunelar direto: {:?}", second.err());

        // Host normal continua interceptado e bloqueia ?q=jogos.
        let p = harness.proxy_https_get("news.local", "/a?q=jogos").await.unwrap();
        assert_eq!(p.status, 302);
        assert!(p.header("location").unwrap().contains("entityId=v_kw_pin"));
    });
}

#[test]
fn v_group_site() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&["a.local", "b.local"], &[], || {
            seed_adult_disabled();
            seed_site_rule(
                "v_grp",
                "Grupo Sites",
                "SITE_GROUP",
                "a.local,b.local",
                1800,
                true,
                0,
                None,
            );
        })
        .await;

        for host in ["a.local", "b.local"] {
            let j = harness
                .api_json_get(&format!("/api/check?url=https%3A%2F%2F{host}%2F"))
                .await;
            assert_eq!(j["blocked"], true, "{host}");
            assert_eq!(j["entityId"], "v_grp", "{host}");

            let p = harness.proxy_https_get(host, "/").await.unwrap();
            assert_eq!(p.status, 302, "{host}");
            assert!(p.header("location").unwrap().contains("entityId=v_grp"));
        }
    });
}

#[test]
fn v_app_known_domains() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&["www.youtube.com", "youtu.be"], &[], || {
            seed_adult_disabled();
            seed_site_rule(
                "v_app_yt",
                "YouTube Group",
                "GROUP",
                r#"{"apps":[{"name":"YouTube","exec":"youtube"}],"sites":[]}"#,
                1800,
                true,
                0,
                None,
            );
        })
        .await;

        for host in ["www.youtube.com", "youtu.be"] {
            let j = harness
                .api_json_get(&format!("/api/check?url=https%3A%2F%2F{host}%2Fwatch"))
                .await;
            assert_eq!(j["blocked"], true, "{host}: {j}");
            assert_eq!(j["entityId"], "v_app_yt", "{host}");

            let p = harness.proxy_https_get(host, "/watch").await.unwrap();
            assert_eq!(p.status, 302, "{host}");
            assert!(p.header("location").unwrap().contains("entityId=v_app_yt"));
        }
    });
}

#[test]
fn v_whitelist_override() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&["override.local"], &[], || {
            seed_adult_disabled();
            seed_site_rule(
                "v_wl_site",
                "Blocked Site",
                "SITE",
                "override.local",
                1800,
                true,
                0,
                None,
            );
            seed_site_rule(
                "v_wl_kw",
                "Blocked KW",
                "KEYWORD",
                "segredo",
                1800,
                true,
                0,
                None,
            );
            db::save_whitelist_group("wl_main", "Permitidos", "override.local")
                .expect("save whitelist");
        })
        .await;

        let j = harness
            .api_json_get("/api/check?url=https%3A%2F%2Foverride.local%2Fsegredo")
            .await;
        assert_eq!(j["blocked"], false, "{j}");
        assert_eq!(j["whitelisted"], true, "{j}");

        let p = harness
            .proxy_https_get("override.local", "/segredo")
            .await
            .unwrap();
        assert_eq!(p.status, 200);
        assert!(p.body.contains("OK:override.local:/segredo"));
    });
}

#[test]
fn v_self_guard() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&[], &[], || {
            seed_adult_disabled();
            // Regra keyword generica que bateria em /blocked se nao houvesse self_guard
            seed_site_rule("v_sg", "Blocked KW", "KEYWORD", "blocked", 1800, true, 0, None);
        })
        .await;

        for target in [
            format!("http://127.0.0.1:{}/blocked?entity=x", harness.api_port),
            format!("http://localhost:{}/", harness.api_port),
        ] {
            let j = harness
                .api_json_get(&format!("/api/check?url={}", url_encode(&target)))
                .await;
            assert_eq!(
                j["blocked"], false,
                "BUG NOVO [V-SELF-GUARD]: self_guard.rs:10,168 fixa CHRONOS_PORTS em [4545/5545...] e ignora api_port dinamica: target={target} json={j}"
            );
            assert_eq!(j["matched"], false, "target={target} json={j}");
        }

        let blocked_page = harness
            .api_request("GET", "/blocked?entity=v_sg", &[], None)
            .await
            .unwrap();
        assert_eq!(blocked_page.status, 200);
    });
}

#[test]
fn v_norm_case_pct() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&["www.blocked.local", "blocked.local"], &[], || {
            seed_adult_disabled();
            seed_site_rule(
                "v_norm_case",
                "Blocked Case",
                "SITE",
                "blocked.local",
                1800,
                true,
                0,
                None,
            );
        })
        .await;

        let u = "HTTPS://WWW.BLOCKED.LOCAL/Path%20With%20Space";
        let j = harness
            .api_json_get(&format!("/api/check?url={}", url_encode(u)))
            .await;
        assert_eq!(j["blocked"], true, "{j}");
        assert_eq!(j["entityId"], "v_norm_case");

        let p = harness
            .proxy_https_request("WWW.BLOCKED.LOCAL", "WWW.BLOCKED.LOCAL", "/Path%20With%20Space", &[])
            .await
            .unwrap();
        assert_eq!(p.status, 302);
        assert!(p.header("location").unwrap().contains("entityId=v_norm_case"));
    });
}

#[test]
fn v_norm_trailing_dot() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(
            &["dotrule.local", "dotrule.local.", "dotwl.local", "dotwl.local."],
            &[],
            || {
                db::set_config(
                    "adult_filter",
                    &serde_json::json!({ "enabled": true, "use_domain_list": true, "safe_search": false })
                        .to_string(),
                )
                .unwrap();
                seed_site_rule(
                    "v_dot_rule",
                    "Dot Rule",
                    "SITE",
                    "dotrule.local",
                    1800,
                    true,
                    0,
                    None,
                );
                seed_site_rule(
                    "v_dot_wl_rule",
                    "Dot WL Rule",
                    "SITE",
                    "dotwl.local",
                    1800,
                    true,
                    0,
                    None,
                );
                db::save_whitelist_group("wl_dot", "WL Dot", "dotwl.local").unwrap();
            },
        )
        .await;

        let j_rule = harness
            .api_json_get("/api/check?url=https%3A%2F%2Fdotrule.local.%2F")
            .await;
        assert_eq!(j_rule["blocked"], true, "rule trailing dot: {j_rule}");

        let j_adult = harness
            .api_json_get("/api/check?url=https%3A%2F%2Fpornhub.com.%2F")
            .await;
        assert_eq!(j_adult["blocked"], true, "adult trailing dot: {j_adult}");
        assert_eq!(j_adult["entityId"], "adult_filter");

        let j_wl = harness
            .api_json_get("/api/check?url=https%3A%2F%2Fdotwl.local.%2F")
            .await;
        assert_eq!(j_wl["blocked"], false, "whitelist trailing dot: {j_wl}");
        assert_eq!(j_wl["whitelisted"], true);

        let p_rule = harness
            .proxy_https_request("dotrule.local.", "dotrule.local.", "/", &[])
            .await
            .unwrap();
        assert_eq!(p_rule.status, 302, "proxy CONNECT dotrule.local.:443");

        let p_wl = harness
            .proxy_https_request("dotwl.local.", "dotwl.local.", "/", &[])
            .await
            .unwrap();
        assert_eq!(p_wl.status, 200, "proxy CONNECT dotwl.local.:443");
    });
}

#[test]
fn v_sched_outside() {
    rt().block_on(async {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        let (_, cur_h, cur_m, iso_day) = day_start_and_hm_in_tz("UTC", now);
        let cur_mins = cur_h * 60 + cur_m;
        let start = cur_mins + 120;
        let end = cur_mins + 180;
        let sched = serde_json::json!({
            "days": [iso_day],
            "time_window_enabled": true,
            "time_window_start": fmt_hhmm(start),
            "time_window_end": fmt_hhmm(end),
            "time_window_mode": "ALLOW_INSIDE"
        })
        .to_string();

        let harness = ProxyHarness::start_with(&["schedout.local"], &[("TZ", "UTC")], || {
            seed_adult_disabled();
            db::set_config("tz_locked", "UTC").unwrap();
            seed_site_rule(
                "v_sched_out",
                "Sched Out",
                "SITE",
                "schedout.local",
                1800,
                false,
                0,
                Some(&sched),
            );
        })
        .await;

        let j = harness
            .api_json_get("/api/check?url=https%3A%2F%2Fschedout.local%2F")
            .await;
        assert_eq!(j["blocked"], true, "{j}");

        let p = harness.proxy_https_get("schedout.local", "/").await.unwrap();
        assert_eq!(p.status, 302);
    });
}

fn build_inside_allow_schedule(cur_h: i32, cur_m: i32, iso_day: i32) -> String {
    let cur_mins = cur_h * 60 + cur_m;
    let start = cur_mins - 60;
    let end = cur_mins + 60;
    let prev_iso_day = if iso_day == 1 { 7 } else { iso_day - 1 };
    let days = if start < 0 {
        vec![prev_iso_day, iso_day]
    } else {
        vec![iso_day]
    };
    serde_json::json!({
        "days": days,
        "time_window_enabled": true,
        "time_window_start": fmt_hhmm(start),
        "time_window_end": fmt_hhmm(end),
        "time_window_mode": "ALLOW_INSIDE"
    })
    .to_string()
}

#[test]
fn v_sched_inside() {
    for (h, m) in [(0, 1), (0, 59), (12, 0), (23, 59)] {
        let sched = build_inside_allow_schedule(h, m, 1);
        assert_eq!(
            engine::evaluate_schedule_window(Some(&sched), h, m, 1),
            (true, false),
            "simulated {h:02}:{m:02} must be inside ALLOW_INSIDE window: {sched}"
        );
    }

    rt().block_on(async {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        let (_, cur_h, cur_m, iso_day) = day_start_and_hm_in_tz("UTC", now);
        let sched = build_inside_allow_schedule(cur_h, cur_m, iso_day);

        let harness = ProxyHarness::start_with(&["schedin.local"], &[("TZ", "UTC")], || {
            seed_adult_disabled();
            db::set_config("tz_locked", "UTC").unwrap();
            seed_site_rule(
                "v_sched_in",
                "Sched In",
                "SITE",
                "schedin.local",
                1800,
                false,
                0,
                Some(&sched),
            );
        })
        .await;

        let j = harness
            .api_json_get("/api/check?url=https%3A%2F%2Fschedin.local%2F")
            .await;
        assert_eq!(j["blocked"], false, "{j}");

        let p = harness.proxy_https_get("schedin.local", "/").await.unwrap();
        assert_eq!(p.status, 200);
    });
}

#[test]
fn v_sched_overnight() {
    let sched = serde_json::json!({
        "days": [1, 2, 3, 4, 5, 6, 7],
        "time_window_enabled": true,
        "time_window_start": "22:00",
        "time_window_end": "06:00",
        "time_window_mode": "ALLOW_INSIDE"
    })
    .to_string();

    // Before 00:00 (23:30 allowed), after 00:00 (02:15 allowed), outside (12:00 blocked)
    assert_eq!(engine::evaluate_schedule_window(Some(&sched), 23, 30, 1), (true, false));
    assert_eq!(engine::evaluate_schedule_window(Some(&sched), 2, 15, 2), (true, false));
    assert_eq!(engine::evaluate_schedule_window(Some(&sched), 12, 0, 2), (true, true));
    assert_eq!(engine::evaluate_schedule_window(Some(&sched), 6, 0, 2), (true, true));

    // Also prove live proxy + API inside and outside 22:00-06:00 using IANA zones right now
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
    let zones = [
        "Etc/GMT+12",
        "Pacific/Honolulu",
        "America/Los_Angeles",
        "America/Sao_Paulo",
        "UTC",
        "Europe/Berlin",
        "Asia/Kolkata",
        "Asia/Tokyo",
        "Pacific/Auckland",
        "Pacific/Kiritimati",
    ];
    let night_tz = zones
        .iter()
        .copied()
        .find(|z| {
            let (_, h, _, _) = day_start_and_hm_in_tz(z, now);
            h >= 22 || h < 6
        })
        .expect("always a timezone in 22:00-06:00");
    let day_tz = zones
        .iter()
        .copied()
        .find(|z| {
            let (_, h, _, _) = day_start_and_hm_in_tz(z, now);
            (7..=20).contains(&h)
        })
        .expect("always a timezone in 07:00-20:59");

    rt().block_on(async {
        let h_night = ProxyHarness::start_with(&["night.local"], &[("TZ", night_tz)], || {
            seed_adult_disabled();
            db::set_config("tz_locked", night_tz).unwrap();
            seed_site_rule(
                "v_night",
                "Night",
                "SITE",
                "night.local",
                1800,
                false,
                0,
                Some(&sched),
            );
        })
        .await;
        let j_n = h_night
            .api_json_get("/api/check?url=https%3A%2F%2Fnight.local%2F")
            .await;
        assert_eq!(j_n["blocked"], false, "night_tz={night_tz} {j_n}");
        assert_eq!(h_night.proxy_https_get("night.local", "/").await.unwrap().status, 200);

        let h_day = ProxyHarness::start_with(&["night.local"], &[("TZ", day_tz)], || {
            seed_adult_disabled();
            db::set_config("tz_locked", day_tz).unwrap();
            seed_site_rule(
                "v_night",
                "Night",
                "SITE",
                "night.local",
                1800,
                false,
                0,
                Some(&sched),
            );
        })
        .await;
        let j_d = h_day
            .api_json_get("/api/check?url=https%3A%2F%2Fnight.local%2F")
            .await;
        assert_eq!(j_d["blocked"], true, "day_tz={day_tz} {j_d}");
        assert_eq!(h_day.proxy_https_get("night.local", "/").await.unwrap().status, 302);
    });
}

/// Janelas de ±60 min em volta da hora de cada fuso, todos os dias: o teste vale em qualquer horário, até
/// na virada de minuto, hora ou dia. Os fusos ficam a 12 h um do outro, então uma nunca encosta na outra.
fn tz_sched_windows(lk: (i32, i32, i32), os: (i32, i32)) -> (String, String) {
    let build = |h: i32, m: i32| {
        serde_json::json!({
            "days": [1, 2, 3, 4, 5, 6, 7],
            "time_window_enabled": true,
            "time_window_start": fmt_hhmm(h * 60 + m - 60),
            "time_window_end": fmt_hhmm(h * 60 + m + 60),
            "time_window_mode": "ALLOW_INSIDE"
        })
        .to_string()
    };
    (build(lk.0, lk.1), build(os.0, os.1))
}

#[test]
fn v_tz_sched_windows_hold_at_any_minute() {
    // Montadas em `t`, as janelas valem até 5 min depois (a subida do serviço cabe aí com folga).
    for t in 0..24 * 60 {
        let at = |m: i32| (m.rem_euclid(1440) / 60, m.rem_euclid(1440) % 60);
        let ((h, m), os) = (at(t), at(t + 720));
        let (allow, os_only) = tz_sched_windows((h, m, 1), os);
        for later in 0..=5 {
            let (h2, m2) = at(t + later);
            let dow = if t + later >= 1440 { 2 } else { 1 };
            assert_eq!(engine::evaluate_schedule_window(Some(&allow), h2, m2, dow), (true, false), "{h}:{m} +{later} min");
            assert_eq!(engine::evaluate_schedule_window(Some(&os_only), h2, m2, dow), (true, true), "{h}:{m} +{later} min");
        }
    }
}

#[test]
fn v_tz_sched_locked() {
    rt().block_on(async {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        let locked = "America/Sao_Paulo";
        let os_tz = "Asia/Tokyo"; // 12h ahead of BRT
        let (_, lk_h, lk_m, lk_day) = day_start_and_hm_in_tz(locked, now);
        let (_, os_h, os_m, _) = day_start_and_hm_in_tz(os_tz, now);
        let (sched_locked_allow, sched_os_only) = tz_sched_windows((lk_h, lk_m, lk_day), (os_h, os_m));

        let harness = ProxyHarness::start_with(
            &["tzallow.local", "tzblock.local"],
            &[("TZ", os_tz)],
            || {
                seed_adult_disabled();
                db::set_config("tz_locked", locked).unwrap();
                seed_site_rule(
                    "v_tz_allow",
                    "TZ Allow",
                    "SITE",
                    "tzallow.local",
                    1800,
                    false,
                    0,
                    Some(&sched_locked_allow),
                );
                seed_site_rule(
                    "v_tz_block",
                    "TZ Block",
                    "SITE",
                    "tzblock.local",
                    1800,
                    false,
                    0,
                    Some(&sched_os_only),
                );
            },
        )
        .await;

        let j_allow = harness
            .api_json_get("/api/check?url=https%3A%2F%2Ftzallow.local%2F")
            .await;
        assert_eq!(j_allow["blocked"], false, "{j_allow}");
        assert_eq!(harness.proxy_https_get("tzallow.local", "/").await.unwrap().status, 200);

        let j_block = harness
            .api_json_get("/api/check?url=https%3A%2F%2Ftzblock.local%2F")
            .await;
        assert_eq!(j_block["blocked"], true, "{j_block}");
        assert_eq!(harness.proxy_https_get("tzblock.local", "/").await.unwrap().status, 302);
    });
}

#[test]
fn v_tz_today_bounds() {
    rt().block_on(async {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        let candidates = [
            "Etc/GMT+12",
            "Pacific/Honolulu",
            "America/Sao_Paulo",
            "UTC",
            "Asia/Tokyo",
            "Pacific/Kiritimati",
        ];

        // Find pair (os_tz, locked_tz) where os_day_start < locked_day_start (interval in [os, locked) is today in OS, yesterday in locked)
        let mut pair_ahead = None;
        // Find pair (os_tz, locked_tz) where locked_day_start < os_day_start (interval in [locked, os) is today in locked, yesterday in OS)
        let mut pair_behind = None;

        for &z_os in &candidates {
            let (os_start, _, _, _) = day_start_and_hm_in_tz(z_os, now);
            for &z_lk in &candidates {
                let (lk_start, _, _, _) = day_start_and_hm_in_tz(z_lk, now);
                if lk_start - os_start >= 3600 && now - lk_start >= 120 {
                    pair_ahead = Some((z_os, os_start, z_lk, lk_start));
                }
                if os_start - lk_start >= 3600 && now - os_start >= 120 {
                    pair_behind = Some((z_os, os_start, z_lk, lk_start));
                }
            }
        }

        if let Some((os_tz, os_start, lk_tz, lk_start)) = pair_ahead {
            let ts_os_only = os_start + 600; // today in OS, yesterday in locked
            assert!(ts_os_only < lk_start);
            let ts_locked_today = lk_start + 60;
            let harness = ProxyHarness::start_with(&["tzahead.local"], &[("TZ", os_tz)], || {
                seed_adult_disabled();
                db::set_config("tz_locked", lk_tz).unwrap();
                seed_site_rule(
                    "v_tz_ahead",
                    "TZ Ahead",
                    "SITE",
                    "tzahead.local",
                    600,
                    false,
                    0,
                    None,
                );
                seed_usage("v_tz_ahead", ts_os_only + 500, 500);
                seed_usage("v_tz_ahead", ts_locked_today + 60, 60);
                let conn = db::get_conn().lock();
                conn.execute(
                    "INSERT INTO open_attempts (id, entity, rule_id, kind, ts_utc, device_id)
                     VALUES ('att_os_only', 'tzahead.local', 'v_tz_ahead', 'blocked', ?1, 'dev1')",
                    [ts_os_only],
                )
                .unwrap();
            })
            .await;

            let j = harness
                .api_json_get("/api/check?url=https%3A%2F%2Ftzahead.local%2F")
                .await;
            assert_eq!(j["blocked"], false, "pair=({os_tz},{lk_tz}) {j}");
            assert_eq!(j["remainingSeconds"], 540, "only 60s counted: {j}");

            let blocked_html = harness
                .api_request("GET", "/blocked?entity=v_tz_ahead", &[], None)
                .await
                .unwrap()
                .body;
            assert!(
                blocked_html.contains("1× hoje"),
                "yesterday attempt in locked_tz must not count; html={blocked_html}"
            );
        }

        let (os_tz, os_start, lk_tz, lk_start) =
            pair_behind.expect("always a pair with locked_start < os_start");
        let ts_locked_only = lk_start + 600; // today in locked, yesterday in OS
        assert!(ts_locked_only < os_start);
        let harness = ProxyHarness::start_with(&["tzbehind.local"], &[("TZ", os_tz)], || {
            seed_adult_disabled();
            db::set_config("tz_locked", lk_tz).unwrap();
            seed_site_rule(
                "v_tz_behind",
                "TZ Behind",
                "SITE",
                "tzbehind.local",
                600,
                false,
                0,
                None,
            );
            seed_usage("v_tz_behind", ts_locked_only + 600, 600);
            let conn = db::get_conn().lock();
            conn.execute(
                "INSERT INTO open_attempts (id, entity, rule_id, kind, ts_utc, device_id)
                 VALUES ('att_lk_only', 'tzbehind.local', 'v_tz_behind', 'blocked', ?1, 'dev1')",
                [ts_locked_only],
            )
            .unwrap();
        })
        .await;

        let j = harness
            .api_json_get("/api/check?url=https%3A%2F%2Ftzbehind.local%2F")
            .await;
        assert_eq!(j["blocked"], true, "pair=({os_tz},{lk_tz}) {j}");
        assert_eq!(j["remainingSeconds"], 0, "{j}");

        let blocked_html = harness
            .api_request("GET", "/blocked?entity=v_tz_behind", &[], None)
            .await
            .unwrap()
            .body;
        assert!(
            blocked_html.contains("2× hoje"),
            "seeded today attempt + /blocked hit = 2x hoje; html={blocked_html}"
        );
    });
}

#[test]
fn v_pomo_focus() {
    rt().block_on(async {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        let harness = ProxyHarness::start_with(&["pomo.local"], &[], || {
            seed_adult_disabled();
            seed_site_rule("v_pomo", "Pomo Site", "SITE", "pomo.local", 1800, false, 0, None);
            pomodoro::start(
                pomodoro::PomodoroConfig {
                    focus_secs: 1500,
                    break_secs: 300,
                    cycles: 1,
                },
                now,
            )
            .expect("start pomodoro");
        })
        .await;

        let j = harness
            .api_json_get("/api/check?url=https%3A%2F%2Fpomo.local%2F")
            .await;
        assert_eq!(j["blocked"], true, "{j}");
        assert_eq!(j["blockReason"], "focus", "{j}");
        assert!(j["focusEndsAt"].as_i64().unwrap_or(0) > now, "{j}");

        let p = harness.proxy_https_get("pomo.local", "/").await.unwrap();
        assert_eq!(p.status, 302);
        assert!(p.header("location").unwrap().contains("entityId=v_pomo"));
    });
}

#[test]
fn v_breath_api_req() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&["breath.local"], &[], || {
            seed_adult_disabled();
            seed_site_rule("v_breath", "Breath", "SITE", "breath.local", 1800, false, 10, None);
        })
        .await;

        let j = harness
            .api_json_get("/api/check?url=https%3A%2F%2Fbreath.local%2F")
            .await;
        assert_eq!(j["blocked"], false, "{j}");
        assert_eq!(j["requiresBreath"], true, "{j}");
        assert_eq!(j["breathSeconds"], 10, "{j}");
    });
}

#[test]
fn v_breath_proxy_l_known_red_bug_breath_proxy_l() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&["breath.local"], &[], || {
            seed_adult_disabled();
            seed_site_rule("v_breath_p", "Breath", "SITE", "breath.local", 1800, false, 10, None);
        })
        .await;

        let p = harness.proxy_https_get("breath.local", "/").await.unwrap();
        assert_eq!(
            p.status, 302,
            "BUG CONHECIDO [BREATH-PROXY-L]: proxy HTTPS devolveu {} direto em vez de 302 para respiro",
            p.status
        );
    });
}

#[test]
fn v_adult_domain() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&["pornhub.com"], &[], || {
            db::set_config(
                "adult_filter",
                &serde_json::json!({ "enabled": true, "use_domain_list": true, "safe_search": true })
                    .to_string(),
            )
            .unwrap();
        })
        .await;

        let j = harness
            .api_json_get("/api/check?url=https%3A%2F%2Fpornhub.com%2F")
            .await;
        assert_eq!(j["blocked"], true, "{j}");
        assert_eq!(j["entityId"], "adult_filter");
        assert_eq!(j["targetType"], "ADULT");

        let p = harness.proxy_https_get("pornhub.com", "/").await.unwrap();
        assert_eq!(p.status, 302);
        assert!(p.header("location").unwrap().contains("entityId=adult_filter"));
    });
}

#[test]
fn v_adult_allowlist() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(
            &["porn.com", "m.porn.com", "youporn.com", "pornhub.com"],
            &[],
            || {
                db::set_config(
                    "adult_filter",
                    &serde_json::json!({
                        "enabled": true,
                        "use_domain_list": true,
                        "safe_search": false,
                        "allowlist": ["porn.com", "pornhub.com"]
                    })
                    .to_string(),
                )
                .unwrap();
                // Explicit SITE rule on pornhub.com must still enforce despite adult allowlist
                seed_site_rule(
                    "v_explicit_ph",
                    "PH Site Rule",
                    "SITE",
                    "pornhub.com",
                    1800,
                    true,
                    0,
                    None,
                );
            },
        )
        .await;

        for host in ["porn.com", "m.porn.com"] {
            let j = harness
                .api_json_get(&format!("/api/check?url=https%3A%2F%2F{host}%2F"))
                .await;
            assert_eq!(j["blocked"], false, "allowlisted {host}: {j}");
            let p = harness.proxy_https_get(host, "/").await.unwrap();
            assert_eq!(p.status, 200, "allowlisted {host}");
        }

        // False suffix: youporn.com ends with porn.com without dot boundary -> still blocked by adult_filter
        let j_suffix = harness
            .api_json_get("/api/check?url=https%3A%2F%2Fyouporn.com%2F")
            .await;
        assert_eq!(j_suffix["blocked"], true, "false suffix: {j_suffix}");
        assert_eq!(j_suffix["entityId"], "adult_filter");
        assert_eq!(harness.proxy_https_get("youporn.com", "/").await.unwrap().status, 302);

        // Explicit SITE rule on pornhub.com still applies even though pornhub.com is in adult allowlist
        let j_site = harness
            .api_json_get("/api/check?url=https%3A%2F%2Fpornhub.com%2F")
            .await;
        assert_eq!(j_site["blocked"], true, "{j_site}");
        assert_eq!(j_site["entityId"], "v_explicit_ph");
        let p_site = harness.proxy_https_get("pornhub.com", "/").await.unwrap();
        assert_eq!(p_site.status, 302);
        assert!(p_site.header("location").unwrap().contains("entityId=v_explicit_ph"));
    });
}

#[test]
fn v_adult_beats_whitelist() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&["pornhub.com"], &[], || {
            db::set_config(
                "adult_filter",
                &serde_json::json!({ "enabled": true, "use_domain_list": true, "safe_search": false })
                    .to_string(),
            )
            .unwrap();
            db::save_whitelist_group("wl_adult", "WL Adult", "pornhub.com").unwrap();
        })
        .await;

        let j = harness
            .api_json_get("/api/check?url=https%3A%2F%2Fpornhub.com%2F")
            .await;
        assert_eq!(j["blocked"], true, "adult must beat productivity whitelist: {j}");
        assert_eq!(j["entityId"], "adult_filter");

        let p = harness.proxy_https_get("pornhub.com", "/").await.unwrap();
        assert_eq!(p.status, 302);
        assert!(p.header("location").unwrap().contains("entityId=adult_filter"));
    });
}

#[test]
fn v_safesearch_redir() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(
            &["www.google.com", "www.bing.com", "duckduckgo.com"],
            &[],
            || {
                db::set_config(
                    "adult_filter",
                    &serde_json::json!({ "enabled": true, "use_domain_list": true, "safe_search": true })
                        .to_string(),
                )
                .unwrap();
            },
        )
        .await;

        for (host, path, expected_param) in [
            ("www.google.com", "/search?q=linux", "safe=active"),
            ("www.bing.com", "/search?q=linux", "adlt=strict"),
            ("duckduckgo.com", "/?q=linux", "kp=1"),
        ] {
            let full = format!("https://{host}{path}");
            let j = harness
                .api_json_get(&format!("/api/check?url={}", url_encode(&full)))
                .await;
            assert_eq!(j["blocked"], false, "{host}: {j}");
            let redir = j["safeSearchRedirect"]
                .as_str()
                .unwrap_or_else(|| panic!("{host}: missing safeSearchRedirect in {j}"));
            assert!(redir.contains(expected_param), "{host}: {redir}");

            let p = harness.proxy_https_get(host, path).await.unwrap();
            assert_eq!(p.status, 302, "{host}");
            let loc = p.header("location").expect("Location");
            assert!(loc.contains(expected_param), "{host}: {loc}");
        }
    });
}

#[test]
fn v_yt_focus_shorts() {
    rt().block_on(async {
        let origin_html = "<!DOCTYPE html><html><head><title>Watch</title></head><body><h1>Watch</h1></body></html>".to_string();
        let origin_csp = "script-src 'self'; style-src 'self'".to_string();
        let harness = ProxyHarness::start_custom(
            &["www.youtube.com"],
            &[],
            OriginBehavior::HtmlWithCsp {
                html: origin_html,
                csp: origin_csp,
            },
            || {
                seed_adult_disabled();
                let mut f = db::FocusFilters::default();
                f.yt_block_shorts = true;
                f.yt_block_comments = true;
                assert!(db::set_focus_filters(&f));
            },
        )
        .await;

        let shorts = harness
            .proxy_https_get("www.youtube.com", "/shorts/abc")
            .await
            .unwrap();
        assert_eq!(shorts.status, 302);
        let loc = shorts.header("location").expect("Location");
        assert_eq!(loc, "https://www.youtube.com/");

        let watch = harness
            .proxy_https_get("www.youtube.com", "/watch?v=abc")
            .await
            .unwrap();
        assert_eq!(watch.status, 200);
        assert!(
            watch.body.contains("#comments, ytd-comments { display: none !important; }"),
            "missing injected comments CSS"
        );
        assert!(
            watch.body.contains("nonce=\"chronos_"),
            "missing injected script/style nonce"
        );
        let csp = watch
            .header("content-security-policy")
            .expect("patched CSP header");
        assert!(csp.contains("'nonce-chronos_"), "CSP missing nonce: {csp}");
    });
}

// ===========================================================================
// Breath: B-* (5 cases)
// ===========================================================================

#[test]
fn b_breath_start_early() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&[], &[], || {
            seed_adult_disabled();
            seed_site_rule("b_early", "Early", "SITE", "early.local", 1800, false, 10, None);
        })
        .await;

        let (st_s, js_s) = harness
            .api_json_post(
                "/api/breath/start",
                Some(OFFICIAL_CHROME_ORIGIN),
                r#"{"entityId":"b_early"}"#,
            )
            .await;
        assert_eq!(st_s, 200);
        assert_eq!(js_s["success"], true);

        let (st_c, js_c) = harness
            .api_json_post(
                "/api/breath/complete",
                Some(OFFICIAL_CHROME_ORIGIN),
                r#"{"entityId":"b_early"}"#,
            )
            .await;
        assert_eq!(st_c, 200);
        assert_eq!(js_c["success"], false, "early complete must fail: {js_c}");

        let check = harness
            .api_json_get("/api/check?url=https%3A%2F%2Fearly.local%2F")
            .await;
        assert_eq!(check["requiresBreath"], true);
    });
}

#[test]
fn b_breath_complete_ok() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&[], &[], || {
            seed_adult_disabled();
            // breath_seconds=5 (smallest normalized non-zero step)
            seed_site_rule("b_ok", "OK", "SITE", "bok.local", 1800, false, 5, None);
        })
        .await;

        let (_, js_s) = harness
            .api_json_post(
                "/api/breath/start",
                Some(OFFICIAL_CHROME_ORIGIN),
                r#"{"entityId":"b_ok"}"#,
            )
            .await;
        assert_eq!(js_s["success"], true);

        tokio::time::sleep(Duration::from_millis(5200)).await;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        let (st_c, js_c) = harness
            .api_json_post(
                "/api/breath/complete",
                Some(OFFICIAL_CHROME_ORIGIN),
                r#"{"entityId":"b_ok"}"#,
            )
            .await;
        assert_eq!(st_c, 200);
        assert_eq!(js_c["success"], true, "{js_c}");
        let grace_until = js_c["graceUntil"].as_i64().unwrap_or(0);
        assert!(grace_until > now, "{js_c}");

        let check = harness
            .api_json_get("/api/check?url=https%3A%2F%2Fbok.local%2F")
            .await;
        assert_eq!(check["requiresBreath"], false, "{check}");
        assert_eq!(check["breathGraceUntil"], grace_until);
    });
}

#[test]
fn b_breath_giveup() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&[], &[], || {
            seed_adult_disabled();
            seed_site_rule("b_giveup", "GiveUp", "SITE", "giveup.local", 1800, false, 10, None);
        })
        .await;

        let (_, js_s) = harness
            .api_json_post(
                "/api/breath/start",
                Some(OFFICIAL_CHROME_ORIGIN),
                r#"{"entityId":"b_giveup"}"#,
            )
            .await;
        assert_eq!(js_s["success"], true);

        let (st_g, js_g) = harness
            .api_json_post(
                "/api/breath/give-up",
                Some(OFFICIAL_CHROME_ORIGIN),
                r#"{"entityId":"b_giveup","entity":"giveup.local"}"#,
            )
            .await;
        assert_eq!(st_g, 200);
        assert_eq!(js_g["success"], true, "{js_g}");

        let check = harness
            .api_json_get("/api/check?url=https%3A%2F%2Fgiveup.local%2F")
            .await;
        assert_eq!(check["requiresBreath"], true);
        assert!(check["breathGraceUntil"].is_null());

        let conn = rusqlite::Connection::open(&harness.db_path).expect("open db");
        let cnt: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM open_attempts WHERE rule_id = 'b_giveup' AND kind = 'gave_up'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(cnt, 1);
    });
}

#[test]
fn b_breath_cross_rule() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&[], &[], || {
            seed_adult_disabled();
            seed_site_rule("rule_a", "Rule A", "SITE", "a.local", 1800, false, 5, None);
            seed_site_rule("rule_b", "Rule B", "SITE", "b.local", 1800, false, 5, None);
        })
        .await;

        let (_, js_s) = harness
            .api_json_post(
                "/api/breath/start",
                Some(OFFICIAL_CHROME_ORIGIN),
                r#"{"entityId":"rule_a"}"#,
            )
            .await;
        assert_eq!(js_s["success"], true);

        // Immediate complete with whitespace/case on rule_a must still fail
        let (_, js_imm) = harness
            .api_json_post(
                "/api/breath/complete",
                Some(OFFICIAL_CHROME_ORIGIN),
                r#"{"entityId":"  RULE_A  "}"#,
            )
            .await;
        assert_eq!(js_imm["success"], false);

        tokio::time::sleep(Duration::from_millis(5200)).await;

        // Completing rule_b (or padded case variant) using rule_a's start must fail
        for target_id in ["rule_b", "  RULE_B  "] {
            let (_, js_cross) = harness
                .api_json_post(
                    "/api/breath/complete",
                    Some(OFFICIAL_CHROME_ORIGIN),
                    &serde_json::json!({ "entityId": target_id }).to_string(),
                )
                .await;
            assert_eq!(js_cross["success"], false, "target={target_id} {js_cross}");
        }

        let check_b = harness
            .api_json_get("/api/check?url=https%3A%2F%2Fb.local%2F")
            .await;
        assert_eq!(check_b["requiresBreath"], true);
    });
}

#[test]
fn b_breath_grace_expired() {
    rt().block_on(async {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        let harness = ProxyHarness::start_with(&[], &[], || {
            seed_adult_disabled();
            seed_site_rule("b_exp", "Expired", "SITE", "expired.local", 1800, false, 10, None);
            let conn = db::get_conn().lock();
            conn.execute(
                "INSERT INTO breath_grace (entity_id, granted_until_utc) VALUES ('b_exp', ?1)",
                [now - 5],
            )
            .unwrap();
        })
        .await;

        let check = harness
            .api_json_get("/api/check?url=https%3A%2F%2Fexpired.local%2F")
            .await;
        assert_eq!(check["requiresBreath"], true, "{check}");
        assert!(check["breathGraceUntil"].is_null(), "{check}");

        let (_, js_c) = harness
            .api_json_post(
                "/api/breath/complete",
                Some(OFFICIAL_CHROME_ORIGIN),
                r#"{"entityId":"b_exp"}"#,
            )
            .await;
        assert_eq!(js_c["success"], false, "complete without new start must fail");
    });
}

// ===========================================================================
// Emergency tokens: T-* (3 cases)
// ===========================================================================

#[test]
fn t_token_use_ok() {
    rt().block_on(async {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        let harness = ProxyHarness::start_with(&["tok.local"], &[], || {
            seed_adult_disabled();
            seed_site_rule("t_tok_ok", "Tok OK", "SITE", "tok.local", 600, false, 0, None);
            seed_usage("t_tok_ok", now, 600);
            let conn = db::get_conn().lock();
            conn.execute(
                "UPDATE emergency_tokens SET remaining_tokens = 2, leisure_locked_until_utc = 0 WHERE id = 1",
                [],
            )
            .unwrap();
        })
        .await;

        let before = harness
            .api_json_get("/api/check?url=https%3A%2F%2Ftok.local%2F")
            .await;
        assert_eq!(before["blocked"], true);
        assert_eq!(harness.proxy_https_get("tok.local", "/").await.unwrap().status, 302);

        let (st, res) = harness
            .api_json_post(
                "/api/emergency-token",
                Some(OFFICIAL_CHROME_ORIGIN),
                r#"{"entityId":"t_tok_ok"}"#,
            )
            .await;
        assert_eq!(st, 200);
        assert_eq!(res["success"], true, "{res}");

        let after = harness
            .api_json_get("/api/check?url=https%3A%2F%2Ftok.local%2F")
            .await;
        assert_eq!(after["blocked"], false, "{after}");
        assert_eq!(after["emergencyTokensRemaining"], 1);
        assert_eq!(harness.proxy_https_get("tok.local", "/").await.unwrap().status, 200);
    });
}

#[test]
fn t_token_exhausted() {
    rt().block_on(async {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        let harness = ProxyHarness::start_with(&[], &[], || {
            seed_adult_disabled();
            seed_site_rule("t_ex1", "Ex 1", "SITE", "ex1.local", 600, false, 0, None);
            seed_site_rule("t_ex2", "Ex 2", "SITE", "ex2.local", 600, false, 0, None);
            seed_usage("t_ex1", now, 600);
            seed_usage("t_ex2", now, 600);
            let conn = db::get_conn().lock();
            conn.execute(
                "UPDATE emergency_tokens SET remaining_tokens = 1, leisure_locked_until_utc = 0 WHERE id = 1",
                [],
            )
            .unwrap();
        })
        .await;

        let (_, first) = harness
            .api_json_post(
                "/api/emergency-token",
                Some(OFFICIAL_CHROME_ORIGIN),
                r#"{"entityId":"t_ex1"}"#,
            )
            .await;
        assert_eq!(first["success"], true);

        let (st2, second) = harness
            .api_json_post(
                "/api/emergency-token",
                Some(OFFICIAL_CHROME_ORIGIN),
                r#"{"entityId":"t_ex2"}"#,
            )
            .await;
        assert_eq!(st2, 200);
        assert_eq!(second["success"], false, "{second}");

        let check2 = harness
            .api_json_get("/api/check?url=https%3A%2F%2Fex2.local%2F")
            .await;
        assert_eq!(check2["blocked"], true);
        assert_eq!(check2["emergencyTokensRemaining"], 0);

        let conn = rusqlite::Connection::open(&harness.db_path).expect("open db");
        let rem: i64 = conn
            .query_row("SELECT remaining_tokens FROM emergency_tokens WHERE id = 1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rem, 0, "token balance must never go negative");
    });
}

#[test]
fn t_token_guardian_refuse() {
    rt().block_on(async {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        let harness = ProxyHarness::start_with(&[], &[], || {
            seed_adult_disabled();
            db::set_primary_language("pt-BR").unwrap();
            db::set_config("app_mode", "PARENTAL").unwrap();
            db::set_config("device_role", "CHILD").unwrap();
            seed_site_rule("t_guard", "Parental Rule", "SITE", "guard.local", 600, false, 0, None);
            seed_usage("t_guard", now, 600);
            let conn = db::get_conn().lock();
            conn.execute("UPDATE rules SET guardian_managed = 1 WHERE entity_id = 't_guard'", [])
                .unwrap();
            conn.execute(
                "UPDATE emergency_tokens SET remaining_tokens = 2, leisure_locked_until_utc = 0 WHERE id = 1",
                [],
            )
            .unwrap();
        })
        .await;

        let (st, res) = harness
            .api_json_post(
                "/api/emergency-token",
                Some(OFFICIAL_CHROME_ORIGIN),
                r#"{"entityId":"t_guard"}"#,
            )
            .await;
        assert_eq!(st, 200);
        assert_eq!(res["success"], false, "{res}");

        let html = harness
            .api_request("GET", "/blocked?entityId=t_guard", &[], None)
            .await
            .unwrap()
            .body;
        assert!(!html.contains("id=\"btn-token\""), "token button must be hidden");
        assert!(html.contains("Regras do responsável"), "missing guardian notice");
    });
}

// ===========================================================================
// Security & CORS: S-* (4 cases)
// ===========================================================================

#[test]
fn s_origin_allow() {
    rt().block_on(async {
        let custom_id = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let harness = ProxyHarness::start_with(&[], &[], || {
            seed_adult_disabled();
        })
        .await;

        let dev_data_dir = harness.home_dir.join(".local/share/chronos-dev");
        std::fs::create_dir_all(&dev_data_dir).unwrap();
        std::fs::write(
            dev_data_dir.join("registered_chrome_extension_ids.json"),
            serde_json::json!([custom_id]).to_string(),
        )
        .unwrap();

        let custom_chrome_origin = format!("chrome-extension://{custom_id}");
        let api_origin = format!("http://127.0.0.1:{}", harness.api_port);
        for origin in [
            OFFICIAL_CHROME_ORIGIN,
            custom_chrome_origin.as_str(),
            "moz-extension://test-addon-1234",
            api_origin.as_str(),
        ] {
            let resp = harness
                .api_request("GET", "/api/ping", &[("Origin", origin)], None)
                .await
                .unwrap();
            assert_eq!(resp.status, 200, "origin={origin}");
            let allow = resp
                .header("access-control-allow-origin")
                .unwrap_or_else(|| panic!("missing Allow-Origin for {origin}"));
            assert_eq!(allow, origin, "must echo exact Origin, never *");
            assert_ne!(allow, "*");
        }
    });
}

#[test]
fn s_origin_forbidden() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&[], &[], || {
            seed_adult_disabled();
        })
        .await;

        let bad_origins = [
            "https://evil.example",
            "null",
            "http://127.0.0.1:4545",
            "chrome-extension://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        ];

        for origin in bad_origins {
            for (method, path, body) in [
                ("GET", "/api/ping", None),
                ("POST", "/api/attempt", Some(r#"{"entityId":"x"}"#)),
                ("OPTIONS", "/api/check", None),
            ] {
                let resp = harness
                    .api_request(method, path, &[("Origin", origin)], body)
                    .await
                    .unwrap();
                assert_eq!(resp.status, 403, "{method} {path} origin={origin}");
                assert!(
                    resp.header("access-control-allow-origin").is_none(),
                    "{method} {path} origin={origin} leaked Allow-Origin"
                );
            }
        }

        // Duplicate Origin header must also be 403
        let valid_origin = format!("http://127.0.0.1:{}", harness.api_port);
        for (method, path) in [("GET", "/api/ping"), ("OPTIONS", "/api/check")] {
            let resp = harness
                .api_request(
                    method,
                    path,
                    &[("Origin", &valid_origin), ("Origin", &valid_origin)],
                    None,
                )
                .await
                .unwrap();
            assert_eq!(resp.status, 403, "duplicate Origin on {method} {path}");
        }
    });
}

#[test]
fn s_cors_preflight() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&[], &[], || {
            seed_adult_disabled();
        })
        .await;

        for path in ["/api/check", "/api/emergency-token"] {
            let resp = harness
                .api_request("OPTIONS", path, &[("Origin", OFFICIAL_CHROME_ORIGIN)], None)
                .await
                .unwrap();
            assert_eq!(resp.status, 204, "OPTIONS {path}");
            assert_eq!(
                resp.header("access-control-allow-origin"),
                Some(OFFICIAL_CHROME_ORIGIN)
            );
            let methods = resp
                .header("access-control-allow-methods")
                .expect("Allow-Methods");
            assert!(methods.contains("GET") && methods.contains("POST") && methods.contains("OPTIONS"));
            let hdrs = resp
                .header("access-control-allow-headers")
                .expect("Allow-Headers");
            assert!(hdrs.contains("X-Chronos-Token"), "{hdrs}");
        }
    });
}

#[test]
fn s_ca1_no_origin_known_red_bug_ca_1() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&[], &[], || {
            seed_adult_disabled();
            seed_site_rule("ca1_rule", "CA1", "SITE", "ca1.local", 1800, false, 5, None);
        })
        .await;

        let resp = harness
            .api_request(
                "POST",
                "/api/breath/complete",
                &[],
                Some(r#"{"entityId":"ca1_rule"}"#),
            )
            .await
            .unwrap();
        assert_eq!(
            resp.status, 403,
            "BUG CONHECIDO [CA-1]: POST /api/breath/complete sem header Origin retornou {}, esperado 403 Forbidden",
            resp.status
        );
    });
}

// ===========================================================================
// PAC & Blocked page: P-* (4 cases)
// ===========================================================================

#[test]
fn p_pac_ab_off() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&[], &[], || {
            seed_adult_disabled();
            db::set_config("anti_cheat_mode", "OFF").unwrap();
        })
        .await;

        let resp = harness.api_request("GET", "/proxy.pac", &[], None).await.unwrap();
        assert_eq!(resp.status, 200);
        let ct = resp.header("content-type").unwrap_or("");
        assert!(ct.contains("application/x-ns-proxy-autoconfig"), "{ct}");
        assert!(
            resp.body
                .contains(&format!("PROXY 127.0.0.1:{}; DIRECT", harness.proxy_port)),
            "{}",
            resp.body
        );
        assert!(resp.body.contains("return \"DIRECT\";"), "{}", resp.body);
    });
}

#[test]
fn p_pac_ab_on() {
    rt().block_on(async {
        for mode in ["CHALLENGE", "NUKE"] {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
            let harness = ProxyHarness::start_with(&[], &[], || {
                seed_adult_disabled();
                db::set_config("anti_cheat_mode", mode).unwrap();
                if mode == "NUKE" {
                    db::set_config("anti_cheat_nuke_until_utc", &(now + 3600).to_string()).unwrap();
                }
            })
            .await;

            let resp = harness.api_request("GET", "/proxy.pac", &[], None).await.unwrap();
            assert_eq!(resp.status, 200, "mode={mode}");
            assert!(
                resp.body
                    .contains(&format!("PROXY 127.0.0.1:{}", harness.proxy_port)),
                "mode={mode}: {}",
                resp.body
            );
            assert!(
                !resp.body.contains("; DIRECT"),
                "mode={mode} must NOT allow DIRECT fallback: {}",
                resp.body
            );
        }
    });
}

#[test]
fn p_blocked_xss_escape() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&[], &[], || {
            seed_adult_disabled();
            seed_site_rule("p_xss", "XSS Rule", "SITE", "xss.local", 1800, false, 0, None);
        })
        .await;

        let q = format!(
            "/blocked?entity=p_xss&url={}&site={}&rule={}",
            url_encode("<script>alert(1)</script>"),
            url_encode("\"><svg>"),
            url_encode("<b>R</b>")
        );
        let resp = harness.api_request("GET", &q, &[], None).await.unwrap();
        assert_eq!(resp.status, 200);
        assert!(resp.header("content-type").unwrap_or("").contains("text/html"));
        assert!(
            !resp.body.contains("<script>alert(1)</script>"),
            "BUG NOVO [P-BLOCKED-XSS-ESCAPE]: local_api.rs:1596-1598 usa serde_json::to_string direto dentro de <script>, vazando tag <script> sem escapar '<'/'>'"
        );
        assert!(!resp.body.contains("\"><svg>"), "raw <svg> leaked");
        assert!(!resp.body.contains("<b>R</b>"), "raw <b>R</b> leaked");
        assert!(resp.body.contains("&quot;&gt;&lt;svg&gt;"), "escaped site missing");

        let conn = rusqlite::Connection::open(&harness.db_path).expect("open db");
        let cnt: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM open_attempts WHERE rule_id = 'p_xss'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(cnt >= 1, "expected /blocked to record attempt");
    });
}

#[test]
fn p_blocked_modes() {
    rt().block_on(async {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        let harness = ProxyHarness::start_with(&[], &[], || {
            seed_adult_disabled();
            db::set_primary_language("pt-BR").unwrap();
            db::set_config("app_mode", "PARENTAL").unwrap();
            db::set_config("device_role", "CHILD").unwrap();
            seed_site_rule("pm_total", "Total", "SITE", "total.local", 1800, true, 0, None);
            seed_site_rule("pm_parent", "Parent", "SITE", "parent.local", 600, false, 0, None);
            seed_site_rule("pm_quota", "Quota", "SITE", "quota.local", 600, false, 0, None);
            seed_usage("pm_parent", now, 600);
            seed_usage("pm_quota", now, 600);
            let conn = db::get_conn().lock();
            conn.execute("UPDATE rules SET guardian_managed = 1 WHERE entity_id = 'pm_parent'", [])
                .unwrap();
            conn.execute(
                "UPDATE emergency_tokens SET remaining_tokens = 2, leisure_locked_until_utc = 0 WHERE id = 1",
                [],
            )
            .unwrap();
        })
        .await;

        let total = harness
            .api_request("GET", "/blocked?entity=pm_total", &[], None)
            .await
            .unwrap()
            .body;
        assert!(total.contains("Bloqueio Total"));
        assert!(!total.contains("id=\"btn-token\""));

        let parental = harness
            .api_request("GET", "/blocked?entity=pm_parent", &[], None)
            .await
            .unwrap()
            .body;
        assert!(parental.contains("Regras do responsável"));
        assert!(!parental.contains("id=\"btn-token\""));

        let focus = harness
            .api_request("GET", "/blocked?entity=pm_quota&reason=focus", &[], None)
            .await
            .unwrap()
            .body;
        assert!(focus.contains("Modo Foco (Pomodoro)"));
        assert!(!focus.contains("id=\"btn-token\""));

        let adult = harness
            .api_request("GET", "/blocked?entity=adult_filter&site=pornhub.com", &[], None)
            .await
            .unwrap()
            .body;
        assert!(adult.contains("Conteúdo Adulto Bloqueado"));
        assert!(!adult.contains("id=\"btn-token\""));

        let quota = harness
            .api_request("GET", "/blocked?entity=pm_quota", &[], None)
            .await
            .unwrap()
            .body;
        assert!(quota.contains("id=\"btn-token\""), "token button must show for own depleted rule");
    });
}

// ===========================================================================
// Dynamic rules: D-* (3 cases, MINI-ETAPA 2b)
// ===========================================================================

#[test]
fn d_rule_create_live() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(
            &["novo.local", "unruled.local", "pass.local"],
            &[],
            || {
                seed_adult_disabled();
                let mut f = db::get_focus_filters();
                f.global_grayscale = false;
                assert!(db::set_focus_filters(&f));
            },
        )
        .await;

        // 1. Host sem regra -> liberado; cria regra bloqueada -> bloqueia sem restart.
        let before = harness
            .api_json_get("/api/check?url=https%3A%2F%2Fnovo.local%2F")
            .await;
        assert_eq!(before["blocked"], false);
        assert_eq!(before["matched"], false);
        let p_before = harness.proxy_https_get("novo.local", "/").await.unwrap();
        assert_eq!(p_before.status, 200);

        seed_db_with(&harness.db_path, &harness.home_dir, &harness.vault_dir, || {
            seed_site_rule("d_novo", "Novo", "SITE", "novo.local", 1800, true, 0, None);
        });
        let after = harness
            .api_json_get("/api/check?url=https%3A%2F%2Fnovo.local%2F")
            .await;
        assert_eq!(after["blocked"], true);
        assert_eq!(after["entityId"], "d_novo");
        let p_after = harness.proxy_https_get("novo.local", "/").await.unwrap();
        assert_eq!(p_after.status, 302);
        assert!(p_after.header("location").unwrap_or("").contains("/blocked"));

        // 2. Host ja em pinned_bypass (global_grayscale=true + falha TLS cliente) -> cria regra -> passa a bloquear.
        seed_db_with(&harness.db_path, &harness.home_dir, &harness.vault_dir, || {
            let mut f = db::get_focus_filters();
            f.global_grayscale = true;
            assert!(db::set_focus_filters(&f));
        });
        let untrusted = harness
            .proxy_https_connect_tunnel("unruled.local", false, false)
            .await;
        assert!(untrusted.is_err(), "untrusted client must fail TLS handshake");

        let log_path = harness
            .home_dir
            .join(".local/share/chronos-dev/proxy-errors.log");
        for _ in 0..40 {
            if std::fs::read_to_string(&log_path)
                .is_ok_and(|s| s.contains("unruled.local"))
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        // Confirma que entrou em pinned_bypass (cliente confiando SO na CA de origem passa direto).
        let mut bypassed = harness
            .proxy_https_connect_tunnel("unruled.local", false, true)
            .await
            .expect("unruled host should now be in pinned_bypass");
        bypassed
            .write_all(b"GET /bypass HTTP/1.1\r\nHost: unruled.local\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut raw_bypass = Vec::new();
        bypassed.read_to_end(&mut raw_bypass).await.unwrap();
        let bypass_resp = parse_http_response(&raw_bypass).unwrap();
        assert_eq!(bypass_resp.status, 200);
        assert!(bypass_resp.body.contains("OK:unruled.local:/bypass"));

        // Cria regra bloqueada p/ unruled.local -> supera pinned_bypass imediatamente.
        seed_db_with(&harness.db_path, &harness.home_dir, &harness.vault_dir, || {
            seed_site_rule(
                "d_unruled",
                "Unruled",
                "SITE",
                "unruled.local",
                1800,
                true,
                0,
                None,
            );
            let mut f = db::get_focus_filters();
            f.global_grayscale = false;
            assert!(db::set_focus_filters(&f));
        });
        let u_check = harness
            .api_json_get("/api/check?url=https%3A%2F%2Funruled.local%2F")
            .await;
        assert_eq!(u_check["blocked"], true);
        let u_proxy = harness.proxy_https_get("unruled.local", "/").await.unwrap();
        assert_eq!(u_proxy.status, 302);
        assert!(u_proxy.header("location").unwrap_or("").contains("entityId=d_unruled"));

        // 3. Tunel passthrough aberto -> criar regra bloqueada derruba o tunel em <= 350 ms (+ margem de agendamento).
        let mut tunnel = harness
            .proxy_https_connect_tunnel("pass.local", false, true)
            .await
            .expect("open passthrough tunnel");
        tunnel
            .write_all(b"GET /keep HTTP/1.1\r\nHost: pass.local\r\nConnection: keep-alive\r\n\r\n")
            .await
            .unwrap();
        let mut head_buf = [0u8; 512];
        let n = tokio::time::timeout(Duration::from_secs(2), tunnel.read(&mut head_buf))
            .await
            .unwrap()
            .unwrap();
        assert!(String::from_utf8_lossy(&head_buf[..n]).contains("200 OK"));

        let t0 = std::time::Instant::now();
        seed_db_with(&harness.db_path, &harness.home_dir, &harness.vault_dir, || {
            seed_site_rule("d_pass", "Pass", "SITE", "pass.local", 1800, true, 0, None);
        });
        let _ = harness
            .api_json_post("/api/nudge", Some(OFFICIAL_CHROME_ORIGIN), "{}")
            .await;
        let mut drop_buf = [0u8; 256];
        let drop_res = tokio::time::timeout(Duration::from_millis(500), tunnel.read(&mut drop_buf)).await;
        let elapsed = t0.elapsed();
        assert!(
            drop_res.is_ok(),
            "passthrough tunnel should close within 350ms after rule creation, took {elapsed:?}"
        );
        assert!(
            elapsed <= Duration::from_millis(500),
            "tunnel drop took {elapsed:?} (> 500ms)"
        );
    });
}

#[test]
fn d_rule_update_live() {
    rt().block_on(async {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        let harness = ProxyHarness::start_with(&["upd.local"], &[], || {
            seed_adult_disabled();
            seed_site_rule("d_upd", "Upd", "SITE", "upd.local", 1800, false, 0, None);
        })
        .await;

        assert_eq!(
            harness.api_json_get("/api/check?url=https%3A%2F%2Fupd.local%2F").await["blocked"],
            false
        );
        assert_eq!(harness.proxy_https_get("upd.local", "/").await.unwrap().status, 200);

        // is_blocked_completely: 0 -> 1
        seed_db_with(&harness.db_path, &harness.home_dir, &harness.vault_dir, || {
            engine::toggle_entity_block("d_upd", true).unwrap();
        });
        assert_eq!(
            harness.api_json_get("/api/check?url=https%3A%2F%2Fupd.local%2F").await["blocked"],
            true
        );
        assert_eq!(harness.proxy_https_get("upd.local", "/").await.unwrap().status, 302);

        // is_blocked_completely: 1 -> 0
        seed_db_with(&harness.db_path, &harness.home_dir, &harness.vault_dir, || {
            engine::toggle_entity_block("d_upd", false).unwrap();
        });
        assert_eq!(
            harness.api_json_get("/api/check?url=https%3A%2F%2Fupd.local%2F").await["blocked"],
            false
        );
        assert_eq!(harness.proxy_https_get("upd.local", "/").await.unwrap().status, 200);

        // Cota zerada -> bloqueia
        seed_db_with(&harness.db_path, &harness.home_dir, &harness.vault_dir, || {
            seed_usage("d_upd", now, 1800);
        });
        let z = harness.api_json_get("/api/check?url=https%3A%2F%2Fupd.local%2F").await;
        assert_eq!(z["blocked"], true);
        assert_eq!(z["remainingSeconds"], 0);
        assert_eq!(harness.proxy_https_get("upd.local", "/").await.unwrap().status, 302);

        // Cota aumentada -> libera imediatamente
        seed_db_with(&harness.db_path, &harness.home_dir, &harness.vault_dir, || {
            seed_site_rule("d_upd", "Upd", "SITE", "upd.local", 3600, false, 0, None);
        });
        let inc = harness.api_json_get("/api/check?url=https%3A%2F%2Fupd.local%2F").await;
        assert_eq!(inc["blocked"], false);
        assert_eq!(inc["remainingSeconds"], 1800);
        assert_eq!(harness.proxy_https_get("upd.local", "/").await.unwrap().status, 200);
    });
}

#[test]
fn d_rule_delete_live() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&["del.local"], &[], || {
            seed_adult_disabled();
            seed_site_rule("d_del", "Del", "SITE", "del.local", 1800, true, 0, None);
        })
        .await;

        assert_eq!(
            harness.api_json_get("/api/check?url=https%3A%2F%2Fdel.local%2F").await["blocked"],
            true
        );
        assert_eq!(harness.proxy_https_get("del.local", "/").await.unwrap().status, 302);

        seed_db_with(&harness.db_path, &harness.home_dir, &harness.vault_dir, || {
            engine::delete_rule("d_del").unwrap();
        });

        let after = harness
            .api_json_get("/api/check?url=https%3A%2F%2Fdel.local%2F")
            .await;
        assert_eq!(after["blocked"], false);
        assert_eq!(after["matched"], false);
        let p = harness.proxy_https_get("del.local", "/").await.unwrap();
        assert_eq!(p.status, 200);
        assert!(p.body.contains("OK:del.local:/"));
    });
}

// ===========================================================================
// Contracts & Auxiliary endpoints: C-* (9 cases, MINI-ETAPA 2b)
// ===========================================================================

#[test]
fn c_subresource_no_redir_known_red_bug_sub_leak() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&["subleak.local"], &[], || {
            seed_adult_disabled();
            seed_site_rule("c_subleak", "Subleak", "SITE", "subleak.local", 1800, true, 0, None);
        })
        .await;

        // Requisicao de sub-recurso (script/XHR, sem Accept: text/html nem Sec-Fetch-Dest: document)
        let mut tls = harness
            .proxy_https_connect_tunnel("subleak.local", true, true)
            .await
            .expect("MITM tunnel");
        let req = "GET /secret.js HTTP/1.1\r\nHost: subleak.local\r\nAccept: */*\r\nSec-Fetch-Dest: script\r\nConnection: close\r\n\r\n";
        tls.write_all(req.as_bytes()).await.unwrap();
        let mut raw = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), tls.read_to_end(&mut raw))
            .await
            .unwrap()
            .unwrap();
        let resp = parse_http_response(&raw).unwrap();

        assert_ne!(resp.status, 302, "sub-resource must not redirect to /blocked HTML");
        let hits = harness.https_hits();
        assert!(
            hits.is_empty() && !resp.body.contains("OK:subleak.local"),
            "BUG CONHECIDO [SUB-LEAK]: sub-recurso para site bloqueado vazou ao servidor local (proxy.rs:2534-2598): status={}, hits={hits:?}, body={:?}",
            resp.status,
            resp.body
        );
    });
}

#[test]
fn c_subresource_blocking_matrix_and_no_attempts() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(
            &[
                "blocked.local",
                "pornhub.com",
                "breath.local",
                "allowed.local",
                "unruled.local",
            ],
            &[],
            || {
                db::set_config(
                    "adult_filter",
                    &serde_json::json!({
                        "enabled": true,
                        "use_domain_list": true,
                        "safe_search": false,
                        "log_attempts": true
                    })
                    .to_string(),
                )
                .unwrap();
                seed_site_rule("r_blocked", "Blocked", "SITE", "blocked.local", 1800, true, 0, None);
                seed_site_rule("r_breath", "Breath", "SITE", "breath.local", 1800, false, 10, None);
                seed_site_rule("r_allowed", "Allowed", "SITE", "allowed.local", 1800, false, 0, None);
            },
        )
        .await;

        let send_raw = |host: &'static str, req: String| {
            let h = &harness;
            async move {
                let mut tls = h
                    .proxy_https_connect_tunnel(host, true, true)
                    .await
                    .expect("tunnel");
                tls.write_all(req.as_bytes()).await.unwrap();
                let mut raw = Vec::new();
                tokio::time::timeout(Duration::from_secs(5), tls.read_to_end(&mut raw))
                    .await
                    .unwrap()
                    .unwrap();
                parse_http_response(&raw).unwrap()
            }
        };

        // (b) Sec-Fetch-Dest: image para host bloqueado -> 403 sem Location, corpo vazio, text/plain
        let r_img = send_raw(
            "blocked.local",
            "GET /banner.png HTTP/1.1\r\nHost: blocked.local\r\nAccept: image/webp,*/*\r\nSec-Fetch-Dest: image\r\nConnection: close\r\n\r\n".to_string(),
        )
        .await;
        assert_eq!(r_img.status, 403, "image subresource must be 403, got {} ({:?})", r_img.status, r_img.body);
        assert!(r_img.header("location").is_none(), "403 must not have Location: {:?}", r_img.headers);
        assert!(
            r_img.header("content-type").is_some_and(|v| v.to_ascii_lowercase().starts_with("text/plain")),
            "403 Content-Type must be text/plain: {:?}",
            r_img.headers
        );
        assert!(r_img.body.is_empty(), "403 body must be empty: {:?}", r_img.body);

        // (c) XHR (X-Requested-With: XMLHttpRequest) mesmo com Accept: text/html -> 403
        let r_xhr = send_raw(
            "blocked.local",
            "GET /api/feed HTTP/1.1\r\nHost: blocked.local\r\nAccept: text/html,application/json\r\nX-Requested-With: XMLHttpRequest\r\nConnection: close\r\n\r\n".to_string(),
        )
        .await;
        assert_eq!(r_xhr.status, 403, "XHR must be 403, got {}", r_xhr.status);
        assert!(r_xhr.header("location").is_none());
        assert!(r_xhr.body.is_empty());

        // Adult sub-resource -> 403 sem Location
        let r_adult = send_raw(
            "pornhub.com",
            "GET /player.js HTTP/1.1\r\nHost: pornhub.com\r\nAccept: */*\r\nSec-Fetch-Dest: script\r\nConnection: close\r\n\r\n".to_string(),
        )
        .await;
        assert_eq!(r_adult.status, 403, "adult subresource must be 403, got {}", r_adult.status);
        assert!(r_adult.header("location").is_none());
        assert!(r_adult.body.is_empty());

        // Pending breath sub-resource -> 403 sem Location
        let r_breath = send_raw(
            "breath.local",
            "GET /widget.js HTTP/1.1\r\nHost: breath.local\r\nAccept: */*\r\nSec-Fetch-Dest: empty\r\nConnection: close\r\n\r\n".to_string(),
        )
        .await;
        assert_eq!(r_breath.status, 403, "pending breath subresource must be 403, got {}", r_breath.status);
        assert!(r_breath.header("location").is_none());
        assert!(r_breath.body.is_empty());

        // (d) sub-recurso para host com regra ativa mas NAO bloqueada -> 200 (passa)
        let r_allowed = send_raw(
            "allowed.local",
            "GET /app.js HTTP/1.1\r\nHost: allowed.local\r\nAccept: */*\r\nSec-Fetch-Dest: script\r\nConnection: close\r\n\r\n".to_string(),
        )
        .await;
        assert_eq!(r_allowed.status, 200);
        assert!(r_allowed.body.contains("OK:allowed.local:/app.js"), "{}", r_allowed.body);

        // (e) sub-recurso para host sem regra -> 200 (passa)
        let r_unruled = send_raw(
            "unruled.local",
            "GET /logo.png HTTP/1.1\r\nHost: unruled.local\r\nAccept: image/*\r\nSec-Fetch-Dest: image\r\nConnection: close\r\n\r\n".to_string(),
        )
        .await;
        assert_eq!(r_unruled.status, 200);
        assert!(r_unruled.body.contains("OK:unruled.local:/logo.png"), "{}", r_unruled.body);

        // (g) 5 sub-recursos bloqueados (ja enviamos 2 acima + mais 3 aqui) nao mudam contador de tentativas
        for (idx, dest) in ["script", "style", "font"].iter().enumerate() {
            let r = send_raw(
                "blocked.local",
                format!("GET /res{idx}.bin HTTP/1.1\r\nHost: blocked.local\r\nAccept: */*\r\nSec-Fetch-Dest: {dest}\r\nConnection: close\r\n\r\n"),
            )
            .await;
            assert_eq!(r.status, 403);
        }

        let hits = harness.https_hits();
        assert!(
            !hits.iter().any(|h| h.starts_with("blocked.local") || h.starts_with("pornhub.com") || h.starts_with("breath.local")),
            "blocked/adult/breath subresources must never hit origin: {hits:?}"
        );

        let (rule_attempts, adult_events): (i64, i64) = {
            let mut counts = (0, 0);
            seed_db_with(&harness.db_path, &harness.home_dir, &harness.vault_dir, || {
                let conn = db::get_conn().lock();
                let r_cnt: i64 = conn
                    .query_row(
                        "SELECT COUNT(*) FROM open_attempts WHERE rule_id IN ('r_blocked', 'r_breath')",
                        [],
                        |row| row.get(0),
                    )
                    .unwrap_or(0);
                let a_cnt: i64 = conn
                    .query_row(
                        "SELECT COUNT(*) FROM adult_block_events",
                        [],
                        |row| row.get(0),
                    )
                    .unwrap_or(0);
                counts = (r_cnt, a_cnt);
            });
            counts
        };
        assert_eq!(rule_attempts, 0, "sub-resources must not increment open_attempts");
        assert_eq!(adult_events, 0, "adult sub-resources must not log adult_block_events");

        // (f) documento para host bloqueado continua 302 /blocked (regressao)
        let r_doc = harness.proxy_https_get("blocked.local", "/page").await.unwrap();
        assert_eq!(r_doc.status, 302);
        let loc = r_doc.header("location").unwrap_or("");
        assert!(loc.contains("/blocked") && loc.contains("entityId=r_blocked"), "doc loc={loc}");
    });
}

#[test]
fn c_subresource_keyword_passes_and_subdomain_blocks() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(
            &["other.local", "sub.subleak.local"],
            &[],
            || {
                seed_adult_disabled();
                seed_site_rule("r_kw_game", "GameKeyword", "KEYWORD", "game", 1800, true, 0, None);
                seed_site_rule("r_dom_subleak", "Subleak", "SITE", "subleak.local", 1800, true, 0, None);
            },
        )
        .await;

        let send_raw = |host: &'static str, req: String| {
            let h = &harness;
            async move {
                let mut tls = h
                    .proxy_https_connect_tunnel(host, true, true)
                    .await
                    .expect("tunnel");
                tls.write_all(req.as_bytes()).await.unwrap();
                let mut raw = Vec::new();
                tokio::time::timeout(Duration::from_secs(5), tls.read_to_end(&mut raw))
                    .await
                    .unwrap()
                    .unwrap();
                parse_http_response(&raw).unwrap()
            }
        };

        // Regra KEYWORD "game" bloqueada NAO deve bloquear sub-recurso de outro site.
        let r_sub_kw = send_raw(
            "other.local",
            "GET /game-engine.js HTTP/1.1\r\nHost: other.local\r\nAccept: */*\r\nSec-Fetch-Dest: script\r\nConnection: close\r\n\r\n".to_string(),
        )
        .await;
        assert_eq!(
            r_sub_kw.status, 200,
            "keyword subresource on unrelated host must pass (200), got {} ({:?})",
            r_sub_kw.status, r_sub_kw.body
        );
        assert!(r_sub_kw.body.contains("OK:other.local:/game-engine.js"), "{}", r_sub_kw.body);

        // Documento continua bloqueado (302 /blocked) pela regra KEYWORD "game".
        let r_doc_kw = harness.proxy_https_get("other.local", "/game").await.unwrap();
        assert_eq!(r_doc_kw.status, 302, "keyword document must remain 302, got {}", r_doc_kw.status);
        let loc = r_doc_kw.header("location").unwrap_or("");
        assert!(loc.contains("/blocked") && loc.contains("entityId=r_kw_game"), "doc loc={loc}");

        // Sub-recurso de subdominio da regra bloqueada (sub.subleak.local) -> 403 sem Location.
        let r_subdom = send_raw(
            "sub.subleak.local",
            "GET /secret.js HTTP/1.1\r\nHost: sub.subleak.local\r\nAccept: */*\r\nSec-Fetch-Dest: script\r\nConnection: close\r\n\r\n".to_string(),
        )
        .await;
        assert_eq!(r_subdom.status, 403, "subdomain subresource must be 403, got {}", r_subdom.status);
        assert!(r_subdom.header("location").is_none());
        assert!(r_subdom.body.is_empty());

        let hits = harness.https_hits();
        assert!(
            hits.iter().any(|h| h == "other.local/game-engine.js"),
            "unrelated subresource must reach origin: {hits:?}"
        );
        assert!(
            !hits.iter().any(|h| h.starts_with("sub.subleak.local")),
            "subdomain blocked subresource must not hit origin: {hits:?}"
        );
    });
}

#[test]
fn c_pinned_bypass_rule() {
    rt().block_on(async {
        let (bad_addr, bad_task) = start_bad_tls_server().await;
        let bad_map_env = format!("upbad.local={bad_addr}");
        let tmp_extra = make_temp_test_dir("chronos_bad_tls_unused");
        drop(tmp_extra);

        let harness = ProxyHarness::start_with(
            &["rulebad.local", "pornhub.com"],
            &[],
            || {
                db::set_config(
                    "adult_filter",
                    &serde_json::json!({
                        "enabled": true,
                        "use_domain_list": true,
                        "safe_search": false
                    })
                    .to_string(),
                )
                .unwrap();
                seed_site_rule("c_rbad", "RuleBad", "SITE", "rulebad.local", 1800, false, 0, None);
                seed_site_rule("c_upbad", "UpBad", "SITE", "upbad.local", 1800, false, 0, None);
            },
        )
        .await;

        // 1. 3 falhas TLS cliente em dominio de REGRA (rulebad.local) e de ADULTO (pornhub.com) -> grava proxy-errors.log e nunca fixa pinned_bypass.
        for _ in 0..3 {
            assert!(
                harness
                    .proxy_https_connect_tunnel("rulebad.local", false, false)
                    .await
                    .is_err()
            );
            assert!(
                harness
                    .proxy_https_connect_tunnel("pornhub.com", false, false)
                    .await
                    .is_err()
            );
        }

        let log_path = harness
            .home_dir
            .join(".local/share/chronos-dev/proxy-errors.log");
        let mut log_text = String::new();
        for _ in 0..40 {
            log_text = std::fs::read_to_string(&log_path).unwrap_or_default();
            if log_text.contains("rulebad.local") && log_text.contains("pornhub.com") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(
            log_text.contains("rulebad.local") && log_text.contains("pornhub.com"),
            "proxy-errors.log must record rule and adult TLS failures, got: {log_text}"
        );

        // 2. Agora bloqueia rulebad.local e valida que tanto REGRA quanto ADULTO seguem devolvendo 302 /blocked.
        seed_db_with(&harness.db_path, &harness.home_dir, &harness.vault_dir, || {
            engine::toggle_entity_block("c_rbad", true).unwrap();
        });
        let r_resp = harness.proxy_https_get("rulebad.local", "/").await.unwrap();
        assert_eq!(r_resp.status, 302);
        assert!(r_resp.header("location").unwrap_or("").contains("entityId=c_rbad"));

        let a_resp = harness.proxy_https_get("pornhub.com", "/").await.unwrap();
        assert_eq!(a_resp.status, 302);
        assert!(a_resp.header("location").unwrap_or("").contains("entityId=adult_filter"));

        // 3. Tambem testa 3 falhas TLS upstream em instancia com upbad.local mapeado a servidor TLS quebrado -> 502 sem pinned_bypass, depois bloqueia -> 302 /blocked.
        let harness_up = ProxyHarness::start_with(
            &[],
            &[("CHRONOS_TEST_HOST_MAP", &bad_map_env)],
            || {
                seed_adult_disabled();
                seed_site_rule("c_upbad2", "UpBad2", "SITE", "upbad.local", 1800, false, 0, None);
            },
        )
        .await;
        for _ in 0..3 {
            let err_resp = harness_up.proxy_https_get("upbad.local", "/").await.unwrap();
            assert_eq!(err_resp.status, 502);
        }
        seed_db_with(&harness_up.db_path, &harness_up.home_dir, &harness_up.vault_dir, || {
            engine::toggle_entity_block("c_upbad2", true).unwrap();
        });
        let up_blocked = harness_up.proxy_https_get("upbad.local", "/").await.unwrap();
        assert_eq!(up_blocked.status, 302);
        assert!(up_blocked.header("location").unwrap_or("").contains("entityId=c_upbad2"));

        bad_task.abort();
    });
}

#[test]
fn c_pinned_bypass_unruled() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&["pinunruled.local"], &[], || {
            seed_adult_disabled();
            let mut f = db::get_focus_filters();
            f.global_grayscale = true;
            assert!(db::set_focus_filters(&f));
        })
        .await;

        assert!(
            harness
                .proxy_https_connect_tunnel("pinunruled.local", false, false)
                .await
                .is_err(),
            "untrusted client must fail TLS handshake on intercepted unruled host"
        );

        let log_path = harness
            .home_dir
            .join(".local/share/chronos-dev/proxy-errors.log");
        for _ in 0..40 {
            if std::fs::read_to_string(&log_path)
                .is_ok_and(|s| s.contains("pinunruled.local"))
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }

        // Proxima conexao CONNECT deve passar direto em tunel passthrough (cliente que NAO confia na CA do proxy, so na CA de origem).
        let mut tls = harness
            .proxy_https_connect_tunnel("pinunruled.local", false, true)
            .await
            .expect("pinned_bypass must pass CONNECT straight to origin");
        tls.write_all(b"GET /direct HTTP/1.1\r\nHost: pinunruled.local\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut raw = Vec::new();
        tls.read_to_end(&mut raw).await.unwrap();
        let resp = parse_http_response(&raw).unwrap();
        assert_eq!(resp.status, 200);
        assert!(resp.body.contains("OK:pinunruled.local:/direct"));
    });
}

#[test]
fn c_attempt_counter() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&[], &[], || {
            seed_adult_disabled();
            seed_site_rule("c_att", "Attempt", "SITE", "attempt.local", 1800, true, 0, None);
        })
        .await;

        let p1 = harness
            .api_request("GET", "/blocked?entity=c_att&site=attempt.local", &[], None)
            .await
            .unwrap();
        assert_eq!(p1.status, 200);
        assert!(p1.body.contains("1×") || p1.body.contains("1&times;") || p1.body.contains(">1"), "{}", p1.body);

        let (st, post_json) = harness
            .api_json_post(
                "/api/attempt",
                Some(OFFICIAL_CHROME_ORIGIN),
                r#"{"entityId":"c_att","entity":"attempt.local","kind":"gave_up"}"#,
            )
            .await;
        assert_eq!(st, 200);
        assert_eq!(post_json["success"], true);
        assert_eq!(post_json["recorded"], true);

        let conn = rusqlite::Connection::open(&harness.db_path).expect("open db");
        let cnt: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM open_attempts WHERE rule_id = 'c_att'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(cnt, 2);

        let p2 = harness
            .api_request("GET", "/blocked?entity=c_att&site=attempt.local", &[], None)
            .await
            .unwrap();
        assert_eq!(p2.status, 200);
        assert!(p2.body.contains("2×") || p2.body.contains("2&times;"), "expected 2x in /blocked: {}", p2.body);
    });
}

#[test]
fn c_attempt_dedup_rapid() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&[], &[], || {
            seed_adult_disabled();
            seed_site_rule("c_dedup", "Dedup", "SITE", "dedup.local", 1800, true, 0, None);
        })
        .await;

        // 3 recargas rapidas de /blocked (< 5s) -> so 1 grava
        for _ in 0..3 {
            let r = harness
                .api_request("GET", "/blocked?entity=c_dedup&site=dedup.local", &[], None)
                .await
                .unwrap();
            assert_eq!(r.status, 200);
        }
        let (st_dup, j_dup) = harness
            .api_json_post(
                "/api/attempt",
                Some(OFFICIAL_CHROME_ORIGIN),
                r#"{"entityId":"c_dedup","entity":"dedup.local","kind":"blocked"}"#,
            )
            .await;
        assert_eq!(st_dup, 200);
        assert_eq!(j_dup["recorded"], false);

        let count_attempts = || -> i64 {
            let conn = rusqlite::Connection::open(&harness.db_path).unwrap();
            conn.query_row(
                "SELECT COUNT(*) FROM open_attempts WHERE rule_id = 'c_dedup'",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(count_attempts(), 1);

        // Kind diferente conta imediatamente
        let (_, j_give) = harness
            .api_json_post(
                "/api/attempt",
                Some(OFFICIAL_CHROME_ORIGIN),
                r#"{"entityId":"c_dedup","entity":"dedup.local","kind":"gave_up"}"#,
            )
            .await;
        assert_eq!(j_give["recorded"], true);
        assert_eq!(count_attempts(), 2);

        // Novo kind ("opened"): 1a grava, 2a rapida nao grava, apos >= 5s volta a contar
        let (_, j_open1) = harness
            .api_json_post(
                "/api/attempt",
                Some(OFFICIAL_CHROME_ORIGIN),
                r#"{"entityId":"c_dedup","entity":"dedup.local","kind":"opened"}"#,
            )
            .await;
        assert_eq!(j_open1["recorded"], true);
        let (_, j_open_dup) = harness
            .api_json_post(
                "/api/attempt",
                Some(OFFICIAL_CHROME_ORIGIN),
                r#"{"entityId":"c_dedup","entity":"dedup.local","kind":"opened"}"#,
            )
            .await;
        assert_eq!(j_open_dup["recorded"], false);
        assert_eq!(count_attempts(), 3);

        tokio::time::sleep(Duration::from_millis(5200)).await;
        let (_, j_open2) = harness
            .api_json_post(
                "/api/attempt",
                Some(OFFICIAL_CHROME_ORIGIN),
                r#"{"entityId":"c_dedup","entity":"dedup.local","kind":"opened"}"#,
            )
            .await;
        assert_eq!(j_open2["recorded"], true);
        assert_eq!(count_attempts(), 4);
    });
}

async fn fetch_crx_raw(api_port: u16) -> (String, Vec<u8>) {
    let mut stream = TcpStream::connect(("127.0.0.1", api_port)).await.unwrap();
    let req = format!(
        "GET /extension/chronos.crx HTTP/1.1\r\nHost: 127.0.0.1:{api_port}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut raw))
        .await
        .unwrap()
        .unwrap();
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let body = raw[split + 4..].to_vec();
    (head, body)
}

#[test]
fn c_ext_update_routes() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&[], &[], || {
            seed_adult_disabled();
        })
        .await;

        // Sem CRX no data_dir: aceita os dois estados da maquina (/usr/local/share/chronos/chronos.crx)
        let system_crx = std::path::Path::new("/usr/local/share/chronos/chronos.crx");
        if system_crx.is_file() {
            let expected_bytes = std::fs::read(system_crx).unwrap();
            let xml_200 = harness
                .api_request("GET", "/extension/update.xml", &[], None)
                .await
                .unwrap();
            assert_eq!(xml_200.status, 200);
            assert!(xml_200.body.contains("<gupdate"), "{}", xml_200.body);
            assert!(
                xml_200
                    .body
                    .contains("appid='jmbcpjljbgjabggbblfajojeahficjgi'"),
                "{}",
                xml_200.body
            );
            assert!(
                xml_200.body.contains(&format!(
                    "codebase='http://127.0.0.1:{}/extension/chronos.crx'",
                    harness.api_port
                )),
                "{}",
                xml_200.body
            );

            let (head, body) = fetch_crx_raw(harness.api_port).await;
            assert!(head.contains("200 OK"), "{head}");
            assert!(head.contains("application/x-chrome-extension"), "{head}");
            assert!(body.starts_with(b"Cr24"), "CRX must start with Cr24");
            assert_eq!(body.len(), expected_bytes.len());
            assert_eq!(body, expected_bytes);
        } else {
            let xml_404 = harness
                .api_request("GET", "/extension/update.xml", &[], None)
                .await
                .unwrap();
            assert_eq!(xml_404.status, 404);
            let crx_404 = harness
                .api_request("GET", "/extension/chronos.crx", &[], None)
                .await
                .unwrap();
            assert_eq!(crx_404.status, 404);
        }

        // Com CRX presente em data_dir
        let data_dir = harness.home_dir.join(".local/share/chronos-dev");
        std::fs::create_dir_all(&data_dir).unwrap();
        let crx_bytes = build_minimal_crx3("9.8.7");
        std::fs::write(data_dir.join("chronos_extension.crx"), &crx_bytes).unwrap();

        let xml_200 = harness
            .api_request("GET", "/extension/update.xml", &[], None)
            .await
            .unwrap();
        assert_eq!(xml_200.status, 200);
        assert!(xml_200.body.contains("<gupdate"), "{}", xml_200.body);
        assert!(
            xml_200
                .body
                .contains("appid='jmbcpjljbgjabggbblfajojeahficjgi'"),
            "{}",
            xml_200.body
        );
        assert!(xml_200.body.contains("version='9.8.7'"), "{}", xml_200.body);
        assert!(
            xml_200.body.contains(&format!(
                "codebase='http://127.0.0.1:{}/extension/chronos.crx'",
                harness.api_port
            )),
            "{}",
            xml_200.body
        );

        // Le bytes crus do CRX (sem perda UTF-8)
        let (head, body) = fetch_crx_raw(harness.api_port).await;
        assert!(head.contains("200 OK"), "{head}");
        assert!(head.contains("application/x-chrome-extension"), "{head}");
        assert!(body.starts_with(b"Cr24"), "CRX must start with Cr24");
        assert_eq!(body, crx_bytes);
    });
}

#[test]
fn c_status_and_sse() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&[], &[], || {
            seed_adult_disabled();
            seed_site_rule("c_sse", "SSE Rule", "SITE", "sse.local", 1800, false, 0, None);
            let mut f = db::get_focus_filters();
            f.yt_block_shorts = true;
            assert!(db::set_focus_filters(&f));
        })
        .await;

        let ping = harness.api_json_get("/api/ping").await;
        assert_eq!(ping["pong"], true);

        let status = harness.api_json_get("/api/status").await;
        assert_eq!(status["antiCheatActive"], false);
        assert_eq!(status["focusFilters"]["ytBlockShorts"], true);
        let sites = status["sites"].as_array().expect("sites array");
        assert!(sites.iter().any(|r| r["entityId"] == "c_sse"));

        // Conecta no stream SSE e valida evento inicial + evento apos POST /api/nudge
        let mut sse = TcpStream::connect(("127.0.0.1", harness.api_port))
            .await
            .unwrap();
        let req = format!(
            "GET /api/events HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: {OFFICIAL_CHROME_ORIGIN}\r\n\r\n",
            harness.api_port
        );
        sse.write_all(req.as_bytes()).await.unwrap();

        let mut buf = Vec::new();
        let mut tmp = [0u8; 2048];
        let mut got_init = false;
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while std::time::Instant::now() < deadline {
            if let Ok(Ok(n)) = tokio::time::timeout(Duration::from_millis(400), sse.read(&mut tmp)).await {
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
                let text = String::from_utf8_lossy(&buf);
                if text.contains("200 OK") && text.contains("event: chronos_update") {
                    got_init = true;
                    break;
                }
            }
        }
        assert!(got_init, "expected initial SSE event, got: {}", String::from_utf8_lossy(&buf));
        let before_len = buf.len();

        let (nudge_st, nudge_json) = harness
            .api_json_post("/api/nudge", Some(OFFICIAL_CHROME_ORIGIN), "{}")
            .await;
        assert_eq!(nudge_st, 200);
        assert_eq!(nudge_json["success"], true);

        let mut got_nudge_event = false;
        let deadline2 = std::time::Instant::now() + Duration::from_secs(3);
        while std::time::Instant::now() < deadline2 {
            if let Ok(Ok(n)) = tokio::time::timeout(Duration::from_millis(500), sse.read(&mut tmp)).await {
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
                let tail = String::from_utf8_lossy(&buf[before_len..]);
                if tail.contains("event: chronos_update") {
                    got_nudge_event = true;
                    break;
                }
            }
        }
        assert!(
            got_nudge_event,
            "expected SSE chronos_update event after /api/nudge, tail={}",
            String::from_utf8_lossy(&buf[before_len..])
        );
    });
}

#[test]
fn c_active_tab_track() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&[], &[], || {
            seed_adult_disabled();
        })
        .await;

        let active_path = rust_lib_chronos_app::detector::WindowInfo::active_tab_file_path();
        let read_active = || -> serde_json::Value {
            let raw = std::fs::read_to_string(&active_path).unwrap_or_else(|_| "{}".to_string());
            serde_json::from_str(&raw).unwrap_or(serde_json::Value::Null)
        };

        let _ = harness
            .api_json_get("/api/check?url=https%3A%2F%2Ffocused.local%2Fwatch&title=FocusedTitle&focused=1")
            .await;
        let j1 = read_active();
        assert_eq!(j1["url"], "https://focused.local/watch");
        assert_eq!(j1["title"], "FocusedTitle");

        let _ = harness
            .api_json_get("/api/check?url=https%3A%2F%2Fbg.local%2F&title=BgTitle&focused=0")
            .await;
        let j2 = read_active();
        assert_ne!(j2["url"], "https://bg.local/");

        let _ = harness
            .api_json_get("/api/check?url=https%3A%2F%2Fblockpage.local%2F&title=BpTitle&from=blockpage")
            .await;
        let j3 = read_active();
        assert_ne!(j3["url"], "https://blockpage.local/");

        let closed = harness.api_json_get("/api/tab_closed").await;
        assert_eq!(closed["success"], true);
        let j4 = read_active();
        assert_eq!(j4["url"], "");
        assert_eq!(j4["timestamp_ms"], 0);
    });
}

#[test]
fn c_focus_filters_ab_lock() {
    rt().block_on(async {
        // 1. AB ativo -> afrouxar filtro protegido (rdBlockNsfw / ytShowOnlyEnabled) retorna 403 antiCheatLocked:true
        let harness_on = ProxyHarness::start_with(&[], &[], || {
            seed_adult_disabled();
            db::set_config("anti_cheat_mode", "CHALLENGE").unwrap();
            let mut f = db::get_focus_filters();
            f.rd_block_nsfw = true;
            assert!(db::set_focus_filters(&f));
        })
        .await;

        let (st_on, j_on) = harness_on
            .api_json_post(
                "/api/focus-filters",
                Some(OFFICIAL_CHROME_ORIGIN),
                r#"{"rdBlockNsfw":false}"#,
            )
            .await;
        assert_eq!(st_on, 403);
        assert_eq!(j_on["success"], false);
        assert_eq!(j_on["antiCheatLocked"], true);
        assert_eq!(
            harness_on.api_json_get("/api/focus-filters").await["focusFilters"]["rdBlockNsfw"],
            true
        );

        // 2. AB desligado -> afrouxar retorna 200 e persiste
        let harness_off = ProxyHarness::start_with(&[], &[], || {
            seed_adult_disabled();
            db::set_config("anti_cheat_mode", "OFF").unwrap();
            let mut f = db::get_focus_filters();
            f.rd_block_nsfw = true;
            assert!(db::set_focus_filters(&f));
        })
        .await;

        let (st_off, j_off) = harness_off
            .api_json_post(
                "/api/focus-filters",
                Some(OFFICIAL_CHROME_ORIGIN),
                r#"{"rdBlockNsfw":false}"#,
            )
            .await;
        assert_eq!(st_off, 200);
        assert_eq!(j_off["success"], true);
        assert_eq!(j_off["antiCheatLocked"], false);
        assert_eq!(
            harness_off.api_json_get("/api/focus-filters").await["focusFilters"]["rdBlockNsfw"],
            false
        );
    });
}

// ===========================================================================
// Robustness & Concurrency: R-* (11 cases, MINI-ETAPA 2b)
// ===========================================================================

#[test]
fn r_malformed_http() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&[], &[], || {
            seed_adult_disabled();
        })
        .await;

        // JSON invalido -> 400
        let (st_bad_json, _) = harness
            .api_json_post("/api/focus-filters", Some(OFFICIAL_CHROME_ORIGIN), "{not json")
            .await;
        assert_eq!(st_bad_json, 400);

        // POST /api/emergency-token {} sem entityId -> 400
        let (st_no_ent, j_no_ent) = harness
            .api_json_post("/api/emergency-token", Some(OFFICIAL_CHROME_ORIGIN), "{}")
            .await;
        assert_eq!(st_no_ent, 400);
        assert_eq!(j_no_ent["success"], false);

        // Metodo errado GET / PUT -> 405
        for method in ["GET", "PUT"] {
            let r = harness
                .api_request(
                    method,
                    "/api/emergency-token",
                    &[("Origin", OFFICIAL_CHROME_ORIGIN)],
                    None,
                )
                .await
                .unwrap();
            assert_eq!(r.status, 405, "{method} /api/emergency-token");
        }

        // Rota inexistente -> 404
        let r404 = harness.api_request("GET", "/nope", &[], None).await.unwrap();
        assert_eq!(r404.status, 404);

        // Corpo > 1 MB -> tratado sem travar/derrubar daemon
        let big_body = "x".repeat(1024 * 1024 + 64);
        let mut s = TcpStream::connect(("127.0.0.1", harness.api_port))
            .await
            .unwrap();
        let hdr = format!(
            "POST /api/focus-filters HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: {OFFICIAL_CHROME_ORIGIN}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            harness.api_port,
            big_body.len()
        );
        let _ = s.write_all(hdr.as_bytes()).await;
        let _ = s.write_all(big_body.as_bytes()).await;
        let mut sink = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(3), s.read_to_end(&mut sink)).await;

        // CONNECT invalido no proxy -> fecha/erro limpo sem derrubar daemon
        for bad_req in [
            "CONNECT :443 HTTP/1.1\r\nHost: :443\r\n\r\n",
            "GARBAGE_NOT_HTTP\r\n\r\n",
        ] {
            let mut ps = TcpStream::connect(("127.0.0.1", harness.proxy_port))
                .await
                .unwrap();
            let _ = ps.write_all(bad_req.as_bytes()).await;
            let mut psink = Vec::new();
            let _ = tokio::time::timeout(Duration::from_secs(3), ps.read_to_end(&mut psink)).await;
        }

        // Daemon segue vivo e saudavel
        let ping = harness.api_json_get("/api/ping").await;
        assert_eq!(ping["pong"], true);
    });
}

#[test]
fn r_db_missing_start() {
    if std::env::var("CHRONOS_SUBPROC_ROLE").as_deref() == Ok("child") {
        run_degraded_subproc_child();
        return;
    }

    rt().block_on(async {
        // 1. Caminho gravavel inexistente -> cria schema limpo e responde 200
        let tmp1 = make_temp_test_dir("chronos_db_miss_ok");
        let db1 = tmp1.join("nested/fresh.db");
        let ca1 = tmp1.join("ca");
        let home1 = tmp1.join("home");
        let vault1 = tmp1.join("vault");
        let api1 = pick_free_port();
        let proxy1 = pick_free_port();
        std::fs::create_dir_all(&ca1).unwrap();
        std::fs::create_dir_all(&home1).unwrap();
        std::fs::create_dir_all(&vault1).unwrap();
        let mut child1 = Command::new(env!("CARGO_BIN_EXE_chronos_proxy"))
            .arg("--db")
            .arg(&db1)
            .arg("--ca-dir")
            .arg(&ca1)
            .env("CHRONOS_PROFILE", "dev")
            .env("CHRONOS_API_BIND", format!("127.0.0.1:{api1}"))
            .env("CHRONOS_PROXY_BIND", format!("127.0.0.1:{proxy1}"))
            .env("CHRONOS_SYNC_PORT", pick_free_port().to_string())
            .env("CHRONOS_VAULT_DIR", &vault1)
            .env("HOME", &home1)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut ok1 = false;
        let dl1 = std::time::Instant::now() + Duration::from_secs(12);
        while std::time::Instant::now() < dl1 {
            if matches!(raw_http_request(api1, "GET", "/api/ping", &[], None).await, Ok(r) if r.status == 200) {
                ok1 = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(ok1, "writable missing DB must start and pass /api/ping");
        assert!(db1.is_file(), "fresh.db must be created");
        let chk1 = raw_http_request(api1, "GET", "/api/check?url=https%3A%2F%2Fany.local%2F", &[], None)
            .await
            .unwrap();
        assert_eq!(chk1.status, 200);
        let _ = child1.kill();
        let _ = child1.wait();
        let _ = std::fs::remove_dir_all(&tmp1);

        // 2. Caminho inacessivel (/dev/null/chronos.db) + AB OFF -> falha aberta sem crash
        let tmp2 = make_temp_test_dir("chronos_db_miss_unwritable_off");
        let ca2 = tmp2.join("ca");
        let home2 = tmp2.join("home");
        let vault2 = tmp2.join("vault");
        let api2 = pick_free_port();
        let proxy2 = pick_free_port();
        std::fs::create_dir_all(&ca2).unwrap();
        std::fs::create_dir_all(&home2).unwrap();
        std::fs::create_dir_all(&vault2).unwrap();
        let mut child2 = Command::new(env!("CARGO_BIN_EXE_chronos_proxy"))
            .arg("--db")
            .arg("/dev/null/chronos.db")
            .arg("--ca-dir")
            .arg(&ca2)
            .env("CHRONOS_PROFILE", "dev")
            .env("CHRONOS_API_BIND", format!("127.0.0.1:{api2}"))
            .env("CHRONOS_PROXY_BIND", format!("127.0.0.1:{proxy2}"))
            .env("CHRONOS_SYNC_PORT", pick_free_port().to_string())
            .env("CHRONOS_VAULT_DIR", &vault2)
            .env("HOME", &home2)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut ok2 = false;
        let dl2 = std::time::Instant::now() + Duration::from_secs(12);
        while std::time::Instant::now() < dl2 {
            if matches!(raw_http_request(api2, "GET", "/api/ping", &[], None).await, Ok(r) if r.status == 200) {
                ok2 = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(ok2, "unwritable DB with AB OFF must still serve /api/ping");
        let chk2: serde_json::Value = serde_json::from_str(
            &raw_http_request(api2, "GET", "/api/check?url=https%3A%2F%2Fany.local%2F", &[], None)
                .await
                .unwrap()
                .body,
        )
        .unwrap();
        assert_eq!(chk2["blocked"], false);
        let _ = child2.kill();
        let _ = child2.wait();
        let _ = std::fs::remove_dir_all(&tmp2);

        // 3. Caminho inacessivel + AB ON no cofre -> modo degradado (falha fechada via cofre)
        let tmp3 = make_temp_test_dir("chronos_db_miss_unwritable_on");
        let ca3 = tmp3.join("ca");
        let origin_ca3 = tmp3.join("origin_ca");
        let home3 = tmp3.join("home");
        let vault3 = tmp3.join("vault");
        std::fs::create_dir_all(&ca3).unwrap();
        std::fs::create_dir_all(&origin_ca3).unwrap();
        std::fs::create_dir_all(&home3).unwrap();
        write_vault_state(
            &vault3,
            &serde_json::json!({
                "snapshot": {
                    "config": { "anti_cheat_mode": "CHALLENGE" },
                    "rules": {
                        "vm_block": {
                            "display_name": "Vault Miss Block",
                            "daily_quota_seconds": 1800,
                            "is_blocked_completely": 1,
                            "mode": "SELF_CONTROL",
                            "updated_at_utc": 1,
                            "target_type": "SITE",
                            "pattern": "missvault.local"
                        }
                    }
                },
                "updated_at": 1
            }),
        );
        let srv3 = start_local_https_server(&origin_ca3, OriginBehavior::DefaultOk).await;
        let (_guard, api3, proxy3) = spawn_degraded_subproc(
            "r_db_missing_start",
            Path::new("/dev/null/chronos.db"),
            &ca3,
            &home3,
            &vault3,
            &format!("missvault.local={}", srv3.addr),
            &srv3.ca_pem_path,
        );
        let ping3 = raw_http_request(api3, "GET", "/api/ping", &[], None).await.unwrap();
        assert_eq!(ping3.status, 200);
        let st3: serde_json::Value = serde_json::from_str(
            &raw_http_request(api3, "GET", "/api/status", &[], None).await.unwrap().body,
        )
        .unwrap();
        assert_eq!(st3["antiCheatActive"], true);
        let chk3: serde_json::Value = serde_json::from_str(
            &raw_http_request(api3, "GET", "/api/check?url=https%3A%2F%2Fmissvault.local%2F", &[], None)
                .await
                .unwrap()
                .body,
        )
        .unwrap();
        assert_eq!(chk3["blocked"], true);
        let p3 = raw_proxy_https_get(proxy3, &ca3, "missvault.local", "/").await.unwrap();
        assert_eq!(p3.status, 302);
        let _ = std::fs::remove_dir_all(&tmp3);
    });
}

#[test]
fn r_db_corrupt_start_ab_off() {
    rt().block_on(async {
        let tmp = make_temp_test_dir("chronos_corrupt_ab_off");
        let db = tmp.join("chronos.db");
        let ca = tmp.join("ca");
        let home = tmp.join("home");
        let vault = tmp.join("vault");
        std::fs::create_dir_all(&ca).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&vault).unwrap();
        std::fs::write(&db, b"CORRUPT_SQLITE_GARBAGE_BYTES_123456").unwrap();

        let api_port = pick_free_port();
        let proxy_port = pick_free_port();
        let mut child = Command::new(env!("CARGO_BIN_EXE_chronos_proxy"))
            .arg("--db")
            .arg(&db)
            .arg("--ca-dir")
            .arg(&ca)
            .env("CHRONOS_PROFILE", "dev")
            .env("CHRONOS_API_BIND", format!("127.0.0.1:{api_port}"))
            .env("CHRONOS_PROXY_BIND", format!("127.0.0.1:{proxy_port}"))
            .env("CHRONOS_SYNC_PORT", pick_free_port().to_string())
            .env("CHRONOS_VAULT_DIR", &vault)
            .env("HOME", &home)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();

        let mut ready = false;
        let dl = std::time::Instant::now() + Duration::from_secs(12);
        while std::time::Instant::now() < dl {
            if matches!(raw_http_request(api_port, "GET", "/api/ping", &[], None).await, Ok(r) if r.status == 200) {
                ready = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(ready, "corrupt DB with AB OFF must start and respond /api/ping 200");
        assert!(child.try_wait().unwrap().is_none());

        let chk: serde_json::Value = serde_json::from_str(
            &raw_http_request(api_port, "GET", "/api/check?url=https%3A%2F%2Fany.local%2F", &[], None)
                .await
                .unwrap()
                .body,
        )
        .unwrap();
        assert_eq!(chk["blocked"], false);
        let st: serde_json::Value = serde_json::from_str(
            &raw_http_request(api_port, "GET", "/api/status", &[], None).await.unwrap().body,
        )
        .unwrap();
        assert_eq!(st["antiCheatActive"], false);
        assert_eq!(st["sites"].as_array().map(|a| a.len()), Some(0));

        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&tmp);
    });
}

#[test]
fn r_db_corrupt_start_ab_on() {
    if std::env::var("CHRONOS_SUBPROC_ROLE").as_deref() == Ok("child") {
        run_degraded_subproc_child();
        return;
    }

    rt().block_on(async {
        let tmp = make_temp_test_dir("chronos_corrupt_ab_on");
        let db = tmp.join("chronos.db");
        let ca = tmp.join("ca");
        let origin_ca = tmp.join("origin_ca");
        let home = tmp.join("home");
        let vault = tmp.join("vault");
        std::fs::create_dir_all(&ca).unwrap();
        std::fs::create_dir_all(&origin_ca).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(&db, b"TRUNCATED_CORRUPT_DB_BYTES").unwrap();

        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        write_vault_state(
            &vault,
            &serde_json::json!({
                "snapshot": {
                    "config": { "anti_cheat_mode": "CHALLENGE" },
                    "rules": {
                        "vault_block": {
                            "display_name": "Vault Block",
                            "daily_quota_seconds": 1800,
                            "is_blocked_completely": 1,
                            "mode": "SELF_CONTROL",
                            "updated_at_utc": now,
                            "target_type": "SITE",
                            "pattern": "vaultblock.local"
                        },
                        "vault_quota": {
                            "display_name": "Vault Quota",
                            "daily_quota_seconds": 1200,
                            "is_blocked_completely": 0,
                            "mode": "SELF_CONTROL",
                            "updated_at_utc": now,
                            "target_type": "SITE",
                            "pattern": "vaultquota.local"
                        }
                    }
                },
                "updated_at": now
            }),
        );

        let srv = start_local_https_server(&origin_ca, OriginBehavior::DefaultOk).await;
        let (_guard, api_port, proxy_port) = spawn_degraded_subproc(
            "r_db_corrupt_start_ab_on",
            &db,
            &ca,
            &home,
            &vault,
            &format!("vaultblock.local={},vaultquota.local={}", srv.addr, srv.addr),
            &srv.ca_pem_path,
        );

        let ping = raw_http_request(api_port, "GET", "/api/ping", &[], None).await.unwrap();
        assert_eq!(ping.status, 200);

        let st: serde_json::Value = serde_json::from_str(
            &raw_http_request(api_port, "GET", "/api/status", &[], None).await.unwrap().body,
        )
        .unwrap();
        assert_eq!(st["antiCheatActive"], true);

        let chk_blk: serde_json::Value = serde_json::from_str(
            &raw_http_request(api_port, "GET", "/api/check?url=https%3A%2F%2Fvaultblock.local%2F", &[], None)
                .await
                .unwrap()
                .body,
        )
        .unwrap();
        assert_eq!(chk_blk["blocked"], true);
        assert_eq!(chk_blk["entityId"], "vault_block");

        let chk_q: serde_json::Value = serde_json::from_str(
            &raw_http_request(api_port, "GET", "/api/check?url=https%3A%2F%2Fvaultquota.local%2F", &[], None)
                .await
                .unwrap()
                .body,
        )
        .unwrap();
        assert_eq!(chk_q["blocked"], false);
        assert_eq!(chk_q["dailyQuotaSeconds"], 600, "degraded mode must halve daily quota");

        let p_blk = raw_proxy_https_get(proxy_port, &ca, "vaultblock.local", "/").await.unwrap();
        assert_eq!(p_blk.status, 302);
        assert!(p_blk.header("location").unwrap_or("").contains("entityId=vault_block"));

        let _ = std::fs::remove_dir_all(&tmp);
    });
}

#[test]
fn r_db_locked_op() {
    rt().block_on(async {
        // 1. Lock na partida (BEGIN EXCLUSIVE > 5s) -> daemon nao trava e recupera ao soltar o lock
        let tmp = make_temp_test_dir("chronos_db_locked_start");
        let db = tmp.join("chronos.db");
        let ca = tmp.join("ca");
        let home = tmp.join("home");
        let vault = tmp.join("vault");
        std::fs::create_dir_all(&ca).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&vault).unwrap();

        seed_db_with(&db, &home, &vault, || {
            seed_adult_disabled();
            seed_site_rule("r_lock", "LockRule", "SITE", "lock.local", 1800, true, 0, None);
        });

        let lock_conn = rusqlite::Connection::open(&db).unwrap();
        lock_conn
            .execute_batch("PRAGMA locking_mode = EXCLUSIVE; BEGIN EXCLUSIVE; INSERT OR REPLACE INTO app_config (key, value, updated_at_utc) VALUES ('ext_lock', '1', 1);")
            .unwrap();

        let api_port = pick_free_port();
        let proxy_port = pick_free_port();
        let mut child = Command::new(env!("CARGO_BIN_EXE_chronos_proxy"))
            .arg("--db")
            .arg(&db)
            .arg("--ca-dir")
            .arg(&ca)
            .env("CHRONOS_PROFILE", "dev")
            .env("CHRONOS_API_BIND", format!("127.0.0.1:{api_port}"))
            .env("CHRONOS_PROXY_BIND", format!("127.0.0.1:{proxy_port}"))
            .env("CHRONOS_SYNC_PORT", pick_free_port().to_string())
            .env("CHRONOS_VAULT_DIR", &vault)
            .env("HOME", &home)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();

        let mut ping_ok = false;
        let dl_lock = std::time::Instant::now() + Duration::from_secs(12);
        while std::time::Instant::now() < dl_lock {
            if matches!(raw_http_request(api_port, "GET", "/api/ping", &[], None).await, Ok(r) if r.status == 200) {
                ping_ok = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(ping_ok, "daemon must respond /api/ping within timeout even when DB was exclusively locked at start");
        // Enquanto lock exclusivo mantido, nao deve travar /api/check (falha aberta sem DB)
        let locked_chk = tokio::time::timeout(
            Duration::from_secs(3),
            raw_http_request(api_port, "GET", "/api/check?url=https%3A%2F%2Flock.local%2F", &[], None),
        )
        .await
        .expect("check must not hang under DB lock")
        .unwrap();
        assert_eq!(locked_chk.status, 200);

        // Solta lock -> daemon recupera conexao DB em ~2s e passa a bloquear
        lock_conn.execute_batch("COMMIT; PRAGMA locking_mode = NORMAL;").unwrap();
        drop(lock_conn);

        let mut recovered = false;
        for _ in 0..40 {
            if let Ok(r) = raw_http_request(api_port, "GET", "/api/check?url=https%3A%2F%2Flock.local%2F", &[], None).await {
                if let Ok(j) = serde_json::from_str::<serde_json::Value>(&r.body) {
                    if j["blocked"] == true {
                        recovered = true;
                        break;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        assert!(recovered, "daemon should recover DB connection and enforce rule after lock release");
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&tmp);

        // 2. Lock durante operacao (AB OFF e AB ON no banco) > 500ms -> nao trava e recupera
        for ab_mode in ["OFF", "CHALLENGE"] {
            let h = ProxyHarness::start_with(&[], &[], || {
                seed_adult_disabled();
                db::set_config("anti_cheat_mode", ab_mode).unwrap();
                seed_site_rule("r_oplock", "OpLock", "SITE", "oplock.local", 1800, true, 0, None);
            })
            .await;

            let op_conn = rusqlite::Connection::open(&h.db_path).unwrap();
            op_conn
                .execute_batch("BEGIN IMMEDIATE; INSERT OR REPLACE INTO app_config (key, value, updated_at_utc) VALUES ('op_lock', '1', 1);")
                .unwrap();

            // Escrita concorrente (/api/attempt) espera no maximo ~100ms e enfileira sem travar o daemon
            let attempt_res = tokio::time::timeout(
                Duration::from_secs(3),
                h.api_json_post(
                    "/api/attempt",
                    Some(OFFICIAL_CHROME_ORIGIN),
                    r#"{"entityId":"r_oplock","entity":"oplock.local","kind":"blocked"}"#,
                ),
            )
            .await
            .expect("POST /api/attempt must not hang beyond timeout");
            assert_eq!(attempt_res.0, 200);
            assert_eq!(h.api_json_get("/api/ping").await["pong"], true);

            op_conn.execute_batch("COMMIT;").unwrap();
            drop(op_conn);

            let (_, after_unlock) = h
                .api_json_post(
                    "/api/attempt",
                    Some(OFFICIAL_CHROME_ORIGIN),
                    r#"{"entityId":"r_oplock","entity":"oplock.local","kind":"gave_up"}"#,
                )
                .await;
            assert_eq!(after_unlock["recorded"], true, "mode={ab_mode} must recover writes after lock release");
        }
    });
}

#[test]
fn r_db_corrupt_runtime() {
    rt().block_on(async {
        for ab_mode in ["OFF", "CHALLENGE"] {
            let mut h = ProxyHarness::start_with(&["rtcorrupt.local"], &[], || {
                seed_adult_disabled();
                db::set_config("anti_cheat_mode", ab_mode).unwrap();
                seed_site_rule(
                    "r_rtcorrupt",
                    "RtCorrupt",
                    "SITE",
                    "rtcorrupt.local",
                    1800,
                    true,
                    0,
                    None,
                );
            })
            .await;

            assert_eq!(
                h.proxy_https_get("rtcorrupt.local", "/").await.unwrap().status,
                302
            );

            // Corrompe o arquivo do banco IN PLACE com o daemon rodando
            {
                let mut f = std::fs::OpenOptions::new()
                    .write(true)
                    .truncate(true)
                    .open(&h.db_path)
                    .unwrap();
                f.write_all(b"RUNTIME_CORRUPTED_SQLITE_HEADER_0000").unwrap();
                f.sync_all().unwrap();
            }
            for suffix in ["-wal", "-shm"] {
                let aux = PathBuf::from(format!("{}{}", h.db_path.display(), suffix));
                if aux.exists() {
                    let _ = std::fs::write(&aux, b"CORRUPT_WAL");
                }
            }

            // Exerce leitura e escrita apos corrupcao -> daemon nao da panic e segue vivo
            let _ = h
                .api_json_post(
                    "/api/attempt",
                    Some(OFFICIAL_CHROME_ORIGIN),
                    r#"{"entityId":"r_rtcorrupt","entity":"rtcorrupt.local","kind":"blocked"}"#,
                )
                .await;
            let chk = h
                .api_request("GET", "/api/check?url=https%3A%2F%2Frtcorrupt.local%2F", &[], None)
                .await
                .unwrap();
            assert_eq!(chk.status, 200, "mode={ab_mode}: /api/check should stay 200");
            let status = h.api_request("GET", "/api/status", &[], None).await.unwrap();
            assert_eq!(status.status, 200, "mode={ab_mode}: /api/status should stay 200");
            let ping = h.api_json_get("/api/ping").await;
            assert_eq!(ping["pong"], true, "mode={ab_mode}: daemon must stay alive");
            assert!(
                h.child.try_wait().unwrap().is_none(),
                "mode={ab_mode}: daemon crashed after runtime DB corruption"
            );
        }
    });
}

#[test]
fn r_api_port_occupied_known_red_bug_api_port_exit() {
    rt().block_on(async {
        // 1. Ocupar proxy_port na partida e liberar apos ~2s -> chronos_proxy retoma bind e sobe
        let tmp1 = make_temp_test_dir("chronos_occ_proxy");
        let db1 = tmp1.join("chronos.db");
        let ca1 = tmp1.join("ca");
        let home1 = tmp1.join("home");
        let vault1 = tmp1.join("vault");
        std::fs::create_dir_all(&ca1).unwrap();
        std::fs::create_dir_all(&home1).unwrap();
        std::fs::create_dir_all(&vault1).unwrap();
        seed_db_with(&db1, &home1, &vault1, || seed_adult_disabled());

        let api1 = pick_free_port();
        let proxy1 = pick_free_port();
        let proxy_holder = StdTcpListener::bind(("127.0.0.1", proxy1)).unwrap();

        let mut child1 = Command::new(env!("CARGO_BIN_EXE_chronos_proxy"))
            .arg("--db")
            .arg(&db1)
            .arg("--ca-dir")
            .arg(&ca1)
            .env("CHRONOS_PROFILE", "dev")
            .env("CHRONOS_API_BIND", format!("127.0.0.1:{api1}"))
            .env("CHRONOS_PROXY_BIND", format!("127.0.0.1:{proxy1}"))
            .env("CHRONOS_SYNC_PORT", pick_free_port().to_string())
            .env("CHRONOS_VAULT_DIR", &vault1)
            .env("HOME", &home1)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();

        tokio::time::sleep(Duration::from_millis(1200)).await;
        drop(proxy_holder);

        let mut proxy_recovered = false;
        for _ in 0..40 {
            let api_ok = matches!(raw_http_request(api1, "GET", "/api/ping", &[], None).await, Ok(r) if r.status == 200);
            let prx_ok = TcpStream::connect(("127.0.0.1", proxy1)).await.is_ok();
            if api_ok && prx_ok {
                proxy_recovered = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        assert!(proxy_recovered, "proxy_port retry loop should bind after port release");
        let _ = child1.kill();
        let _ = child1.wait();
        let _ = std::fs::remove_dir_all(&tmp1);

        // 2. Ocupar api_port na partida e liberar apos ~2s -> esperado retomar bind e responder /api/ping 200
        // (bug conhecido API-PORT-EXIT em chronos_proxy.rs:120-127 da exit(1) imediato).
        let tmp2 = make_temp_test_dir("chronos_occ_api");
        let db2 = tmp2.join("chronos.db");
        let ca2 = tmp2.join("ca");
        let home2 = tmp2.join("home");
        let vault2 = tmp2.join("vault");
        std::fs::create_dir_all(&ca2).unwrap();
        std::fs::create_dir_all(&home2).unwrap();
        std::fs::create_dir_all(&vault2).unwrap();
        seed_db_with(&db2, &home2, &vault2, || seed_adult_disabled());

        let api2 = pick_free_port();
        let proxy2 = pick_free_port();
        let api_holder = StdTcpListener::bind(("127.0.0.1", api2)).unwrap();

        let mut child2 = Command::new(env!("CARGO_BIN_EXE_chronos_proxy"))
            .arg("--db")
            .arg(&db2)
            .arg("--ca-dir")
            .arg(&ca2)
            .env("CHRONOS_PROFILE", "dev")
            .env("CHRONOS_API_BIND", format!("127.0.0.1:{api2}"))
            .env("CHRONOS_PROXY_BIND", format!("127.0.0.1:{proxy2}"))
            .env("CHRONOS_SYNC_PORT", pick_free_port().to_string())
            .env("CHRONOS_VAULT_DIR", &vault2)
            .env("HOME", &home2)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();

        tokio::time::sleep(Duration::from_millis(1500)).await;
        drop(api_holder);

        let mut api_recovered = false;
        for _ in 0..35 {
            if let Ok(Some(exit_st)) = child2.try_wait() {
                let _ = std::fs::remove_dir_all(&tmp2);
                panic!(
                    "BUG CONHECIDO [API-PORT-EXIT]: chronos_proxy abortou com {:?} quando api_port estava ocupada em vez de tentar novamente apos liberacao (chronos_proxy.rs:120-127)",
                    exit_st.code()
                );
            }
            if matches!(raw_http_request(api2, "GET", "/api/ping", &[], None).await, Ok(r) if r.status == 200) {
                api_recovered = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        let _ = child2.kill();
        let _ = child2.wait();
        let _ = std::fs::remove_dir_all(&tmp2);
        assert!(api_recovered, "api_port should recover once released");
    });
}

#[test]
fn r_upstream_refused() {
    rt().block_on(async {
        let closed_port = pick_free_port();
        let host_map_env = format!(
            "closedmitm.local=127.0.0.1:{closed_port},closedpass.local=127.0.0.1:{closed_port}"
        );
        let harness = ProxyHarness::start_with(
            &[],
            &[("CHRONOS_TEST_HOST_MAP", &host_map_env)],
            || {
                seed_adult_disabled();
                let mut f = db::get_focus_filters();
                f.global_grayscale = false;
                assert!(db::set_focus_filters(&f));
                seed_site_rule(
                    "r_upref",
                    "UpRef",
                    "SITE",
                    "closedmitm.local",
                    1800,
                    false,
                    0,
                    None,
                );
            },
        )
        .await;

        let mitm_resp = tokio::time::timeout(
            Duration::from_secs(4),
            harness.proxy_https_get("closedmitm.local", "/"),
        )
        .await
        .expect("MITM upstream refused must not hang")
        .unwrap();
        assert_eq!(mitm_resp.status, 502);

        // Passthrough para porta fechada tambem responde 502 rapido
        let mut tcp = TcpStream::connect(("127.0.0.1", harness.proxy_port))
            .await
            .unwrap();
        tcp.write_all(b"CONNECT closedpass.local:443 HTTP/1.1\r\nHost: closedpass.local:443\r\n\r\n")
            .await
            .unwrap();
        let mut buf = Vec::new();
        tokio::time::timeout(Duration::from_secs(4), tcp.read_to_end(&mut buf))
            .await
            .expect("passthrough upstream refused must not hang")
            .unwrap();
        assert!(String::from_utf8_lossy(&buf).contains("502"));

        let ping = harness.api_json_get("/api/ping").await;
        assert_eq!(ping["pong"], true);
    });
}

#[test]
fn r_concurrent_mix() {
    rt().block_on(async {
        let harness = Arc::new(
            ProxyHarness::start_with(&["mixallow.local", "mixblock.local"], &[], || {
                seed_adult_disabled();
                seed_site_rule("mix_a", "MixA", "SITE", "mixallow.local", 1800, false, 0, None);
                seed_site_rule("mix_b", "MixB", "SITE", "mixblock.local", 1800, true, 0, None);
            })
            .await,
        );

        let mut tasks = Vec::new();
        for i in 0..20usize {
            let h = Arc::clone(&harness);
            tasks.push(tokio::spawn(async move {
                match i % 4 {
                    0 => {
                        let j = h.api_json_get("/api/check?url=https%3A%2F%2Fmixallow.local%2F").await;
                        assert_eq!(j["blocked"], false);
                    }
                    1 => {
                        let j = h.api_json_get("/api/status").await;
                        assert!(j["sites"].is_array());
                    }
                    2 => {
                        let r = h.api_request("GET", "/blocked?entity=mix_b", &[], None).await.unwrap();
                        assert_eq!(r.status, 200);
                    }
                    _ => {
                        let p = h.proxy_https_get("mixblock.local", "/").await.unwrap();
                        assert_eq!(p.status, 302);
                    }
                }
            }));
        }

        for t in tasks {
            tokio::time::timeout(Duration::from_secs(15), t)
                .await
                .expect("concurrent mix timeout")
                .expect("concurrent mix task panic");
        }
        assert_eq!(harness.api_json_get("/api/ping").await["pong"], true);
    });
}

#[test]
fn r_concurrent_token_race() {
    rt().block_on(async {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        let harness = Arc::new(
            ProxyHarness::start_with(&[], &[], || {
                seed_adult_disabled();
                seed_site_rule("r_race", "Race", "SITE", "race.local", 600, false, 0, None);
                seed_usage("r_race", now, 600);
                let conn = db::get_conn().lock();
                conn.execute(
                    "UPDATE emergency_tokens SET remaining_tokens = 1, leisure_locked_until_utc = 0 WHERE id = 1",
                    [],
                )
                .unwrap();
            })
            .await,
        );

        let mut tasks = Vec::new();
        for _ in 0..10 {
            let h = Arc::clone(&harness);
            tasks.push(tokio::spawn(async move {
                h.api_json_post(
                    "/api/emergency-token",
                    Some(OFFICIAL_CHROME_ORIGIN),
                    r#"{"entityId":"r_race"}"#,
                )
                .await
            }));
        }

        let mut successes = 0usize;
        let mut failures = 0usize;
        for t in tasks {
            let (st, j) = tokio::time::timeout(Duration::from_secs(10), t)
                .await
                .expect("token race timeout")
                .expect("token race panic");
            assert_eq!(st, 200);
            if j["success"] == true {
                successes += 1;
            } else {
                failures += 1;
            }
        }
        assert_eq!(successes, 1, "exactly 1 parallel token request must succeed");
        assert_eq!(failures, 9, "remaining 9 parallel token requests must fail");

        let conn = rusqlite::Connection::open(&harness.db_path).unwrap();
        let rem: i64 = conn
            .query_row(
                "SELECT remaining_tokens FROM emergency_tokens WHERE id = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(rem, 0);
    });
}

#[test]
fn r_proxy_shutdown_clean() {
    rt().block_on(async {
        let mut harness = ProxyHarness::start_with(&["shut.local"], &[], || {
            seed_adult_disabled();
            seed_site_rule("r_shut", "Shut", "SITE", "shut.local", 1800, false, 0, None);
        })
        .await;

        assert_eq!(harness.api_json_get("/api/ping").await["pong"], true);
        assert_eq!(harness.proxy_https_get("shut.local", "/").await.unwrap().status, 200);

        let pid = harness.child.id() as libc::pid_t;
        unsafe {
            libc::kill(pid, libc::SIGTERM);
        }

        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut exit_status = None;
        while std::time::Instant::now() < deadline {
            if let Ok(Some(st)) = harness.child.try_wait() {
                exit_status = Some(st);
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let st = exit_status.expect("chronos_proxy must exit promptly on SIGTERM");
        assert_eq!(st.code(), Some(0), "expected clean exit 0 on SIGTERM, got {st:?}");

        // Portas liberadas imediatamente
        assert!(StdTcpListener::bind(("127.0.0.1", harness.api_port)).is_ok());
        assert!(StdTcpListener::bind(("127.0.0.1", harness.proxy_port)).is_ok());
    });
}

// ===========================================================================
// BREATH-PROXY-L + CA-1 additions (MINI 2)
// ===========================================================================

#[test]
fn breath_proxy_l_active_grace_passes_200_and_blocked_or_whitelist_respected() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(
            &["breathok.local", "breathblk.local", "breathwl.local"],
            &[],
            || {
                seed_adult_disabled();
                seed_site_rule("b_ok_flow", "Breath OK", "SITE", "breathok.local", 1800, false, 5, None);
                seed_site_rule("b_blk_prio", "Blocked Breath", "SITE", "breathblk.local", 1800, true, 10, None);
                seed_site_rule("b_wl_rule", "WL Breath", "SITE", "breathwl.local", 1800, false, 10, None);
                db::save_whitelist_group("wl_b", "WL", r#"{"apps":[],"sites":["breathwl.local"]}"#).unwrap();
            },
        )
        .await;

        // 1. No grace -> 302 to /breath?entity=...&name=...&secs=5&url=...
        let p0 = harness.proxy_https_get("breathok.local", "/page").await.unwrap();
        assert_eq!(p0.status, 302, "expected 302 to /breath, got {}", p0.status);
        let loc = p0.header("location").expect("Location header");
        assert!(loc.contains("/breath?"), "{loc}");
        assert!(loc.contains("entity=b_ok_flow"), "{loc}");
        assert!(loc.contains("secs=5"), "{loc}");
        assert!(loc.contains("url=https%3A%2F%2Fbreathok.local%2Fpage"), "{loc}");

        // 2. Blocked rule with breath_seconds > 0 -> 302 to /blocked (priority: blocked > breath)
        let p_blk = harness.proxy_https_get("breathblk.local", "/").await.unwrap();
        assert_eq!(p_blk.status, 302);
        let loc_blk = p_blk.header("location").expect("Location header");
        assert!(loc_blk.contains("/blocked?"), "blocked+breath must go to /blocked: {loc_blk}");

        // 3. Whitelisted rule -> 200 direct
        let p_wl = harness.proxy_https_get("breathwl.local", "/").await.unwrap();
        assert_eq!(p_wl.status, 200, "whitelisted site must bypass breath and return 200");

        // 4. Complete breath flow with valid Origin -> active grace -> 200 direct
        let own_origin = format!("http://127.0.0.1:{}", harness.api_port);
        let (st_s, js_s) = harness
            .api_json_post("/api/breath/start", Some(&own_origin), r#"{"entityId":"b_ok_flow"}"#)
            .await;
        assert_eq!(st_s, 200);
        assert_eq!(js_s["success"], true);

        // Early complete before 5s -> refused
        let (st_early, js_early) = harness
            .api_json_post("/api/breath/complete", Some(&own_origin), r#"{"entityId":"b_ok_flow"}"#)
            .await;
        assert_eq!(st_early, 200);
        assert_eq!(js_early["success"], false, "early complete must fail: {js_early}");

        tokio::time::sleep(Duration::from_millis(5200)).await;
        let (st_c, js_c) = harness
            .api_json_post("/api/breath/complete", Some(&own_origin), r#"{"entityId":"b_ok_flow"}"#)
            .await;
        assert_eq!(st_c, 200);
        assert_eq!(js_c["success"], true, "{js_c}");

        let p1 = harness.proxy_https_get("breathok.local", "/page").await.unwrap();
        assert_eq!(p1.status, 200, "active grace must allow 200 direct");
    });
}

#[test]
fn breath_proxy_l_heartbeat_requires_breath_and_clears_after_grace() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&["hbbreath.local"], &[], || {
            seed_adult_disabled();
            seed_site_rule("hb_rule", "HB Breath", "SITE", "hbbreath.local", 1800, false, 5, None);
        })
        .await;

        async fn post_heartbeat(harness: &ProxyHarness, url: &str) -> serde_json::Value {
            let mut tls = harness
                .proxy_https_connect_tunnel("hbbreath.local", true, true)
                .await
                .unwrap();
            let body = serde_json::json!({ "url": url, "title": "HB" }).to_string();
            let req = format!(
                "POST /__chronos_api__/heartbeat HTTP/1.1\r\nHost: hbbreath.local\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            tls.write_all(req.as_bytes()).await.unwrap();
            let mut raw = Vec::new();
            tokio::time::timeout(Duration::from_secs(5), tls.read_to_end(&mut raw))
                .await
                .unwrap()
                .unwrap();
            let resp = parse_http_response(&raw).unwrap();
            assert_eq!(resp.status, 200, "{}", resp.body);
            serde_json::from_str(&resp.body).unwrap()
        }

        let hb_before = post_heartbeat(&harness, "https://hbbreath.local/spa").await;
        assert_eq!(hb_before["blocked"], false);
        assert_eq!(hb_before["requiresBreath"], true, "{hb_before}");
        let breath_url = hb_before["breathUrl"].as_str().unwrap_or("");
        assert!(breath_url.contains("/breath?"), "{hb_before}");
        assert!(breath_url.contains("entity=hb_rule"), "{hb_before}");

        let own_origin = format!("http://127.0.0.1:{}", harness.api_port);
        let (_, js_s) = harness
            .api_json_post("/api/breath/start", Some(&own_origin), r#"{"entityId":"hb_rule"}"#)
            .await;
        assert_eq!(js_s["success"], true);
        tokio::time::sleep(Duration::from_millis(5200)).await;
        let (_, js_c) = harness
            .api_json_post("/api/breath/complete", Some(&own_origin), r#"{"entityId":"hb_rule"}"#)
            .await;
        assert_eq!(js_c["success"], true);

        let hb_after = post_heartbeat(&harness, "https://hbbreath.local/spa").await;
        assert_eq!(hb_after["requiresBreath"], false, "{hb_after}");
        assert!(hb_after.get("breathUrl").is_none(), "{hb_after}");
    });
}

#[test]
fn breath_page_html_and_giveup_and_ca1_all_routes() {
    rt().block_on(async {
        let harness = ProxyHarness::start_with(&[], &[], || {
            seed_adult_disabled();
            seed_site_rule("bp_page", "Page", "SITE", "bppage.local", 1800, false, 10, None);
        })
        .await;

        // 1. GET /breath escapes </script> in name and strips javascript: URL
        let resp = harness
            .api_request(
                "GET",
                "/breath?entity=bp_page&name=%3C%2Fscript%3E%3Cscript%3Ealert(1)%3C%2Fscript%3E&secs=10&url=javascript%3Aalert(1)",
                &[],
                None,
            )
            .await
            .unwrap();
        assert_eq!(resp.status, 200);
        assert_eq!(
            resp.body.matches("</script>").count(),
            1,
            "injected </script> in name must be escaped: {}",
            resp.body
        );
        assert!(!resp.body.contains("javascript:alert(1)"), "javascript: URL must not appear");
        assert!(resp.body.contains("about:blank"), "Desistir must navigate to about:blank");

        // 2. Give-up with valid own Origin (from /breath page) clears start and keeps requiresBreath=true
        let own_origin = format!("http://127.0.0.1:{}", harness.api_port);
        let (_, js_s) = harness
            .api_json_post("/api/breath/start", Some(&own_origin), r#"{"entityId":"bp_page"}"#)
            .await;
        assert_eq!(js_s["success"], true);
        let (st_g, js_g) = harness
            .api_json_post("/api/breath/give-up", Some(&own_origin), r#"{"entityId":"bp_page","entity":"bppage.local"}"#)
            .await;
        assert_eq!(st_g, 200);
        assert_eq!(js_g["success"], true);
        let chk = harness.api_json_get("/api/check?url=https%3A%2F%2Fbppage.local%2F").await;
        assert_eq!(chk["requiresBreath"], true);

        // 3. CA-1: all breath + token routes without Origin -> 403; with valid Chrome/Firefox/4545 Origin -> accepted
        for (path, body) in [
            ("/api/breath/start", r#"{"entityId":"bp_page"}"#),
            ("/api/breath/complete", r#"{"entityId":"bp_page"}"#),
            ("/api/breath/give-up", r#"{"entityId":"bp_page"}"#),
            ("/api/emergency-token", r#"{"entityId":"bp_page"}"#),
            ("/api/token/use", r#"{"entityId":"bp_page"}"#),
        ] {
            let (st_no, _) = harness.api_json_post(path, None, body).await;
            assert_eq!(st_no, 403, "CA-1: POST {path} without Origin must return 403, got {st_no}");

            for orig in [OFFICIAL_CHROME_ORIGIN, "moz-extension://test-uuid", own_origin.as_str()] {
                let (st_ok, _) = harness.api_json_post(path, Some(orig), body).await;
                assert_ne!(st_ok, 403, "POST {path} with valid Origin {orig} must not return 403");
            }
        }
    });
}


#[test]
fn r_api_port_occupied_proxy_stays_alive_and_logs_tamper() {
    rt().block_on(async {
        let tmp = make_temp_test_dir("chronos_occ_api_proxy_alive");
        let db = tmp.join("chronos.db");
        let ca = tmp.join("ca");
        let home = tmp.join("home");
        let vault = tmp.join("vault");
        std::fs::create_dir_all(&ca).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&vault).unwrap();
        seed_db_with(&db, &home, &vault, || {
            seed_adult_disabled();
            seed_site_rule(
                "r_occ_block",
                "OccBlock",
                "SITE",
                "blocked-occ.local",
                1800,
                false,
                0,
                None,
            );
            engine::toggle_entity_block("r_occ_block", true).unwrap();
        });

        let api_port = pick_free_port();
        let proxy_port = pick_free_port();
        let api_holder = StdTcpListener::bind(("127.0.0.1", api_port)).unwrap();

        let mut child = Command::new(env!("CARGO_BIN_EXE_chronos_proxy"))
            .arg("--db")
            .arg(&db)
            .arg("--ca-dir")
            .arg(&ca)
            .env("CHRONOS_PROFILE", "dev")
            .env("CHRONOS_API_BIND", format!("127.0.0.1:{api_port}"))
            .env("CHRONOS_PROXY_BIND", format!("127.0.0.1:{proxy_port}"))
            .env("CHRONOS_SYNC_PORT", pick_free_port().to_string())
            .env("CHRONOS_VAULT_DIR", &vault)
            .env("HOME", &home)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();

        // 1. Proxy MUST start and serve traffic even while API port is occupied.
        let mut proxy_up = false;
        for _ in 0..40 {
            if let Ok(Some(st)) = child.try_wait() {
                let _ = std::fs::remove_dir_all(&tmp);
                panic!("chronos_proxy exited ({st:?}) while API port was occupied");
            }
            if let Ok(resp) = raw_proxy_https_get(proxy_port, &ca, "blocked-occ.local", "/").await
            {
                assert_eq!(resp.status, 302);
                proxy_up = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(proxy_up, "proxy must stay up and block while API port is busy");

        // 2a. proxy-errors.log records busy port + owner PID immediately; tamper.log stays empty < 15s.
        let err_log_path = home.join(".local/share/chronos-dev/proxy-errors.log");
        let user = rust_lib_chronos_app::vault::current_user();
        let tamper_path = vault.join(&user).join("tamper.log");
        let mut err_ok = false;
        let expected_pid = format!("pid={}", std::process::id());
        for _ in 0..30 {
            let err_txt = std::fs::read_to_string(&err_log_path).unwrap_or_default();
            if err_txt.contains(&api_port.to_string()) && err_txt.contains(&expected_pid) {
                err_ok = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(
            err_ok,
            "expected proxy-errors.log to record busy API port and {expected_pid}; err={:?}",
            std::fs::read_to_string(&err_log_path),
        );
        let early_tamper = std::fs::read_to_string(&tamper_path).unwrap_or_default();
        assert!(
            !early_tamper.contains(rust_lib_chronos_app::api_port_guard::TAMPER_API_PORT_BUSY),
            "tamper.log must NOT log api_port_busy before 15s; tamper={early_tamper:?}"
        );

        // 2b. Once occupied for >= 15s by a non-Chronos owner, tamper.log records api_port_busy once.
        let mut tamper_ok = false;
        for _ in 0..170 {
            let tamper_txt = std::fs::read_to_string(&tamper_path).unwrap_or_default();
            if tamper_txt.contains(rust_lib_chronos_app::api_port_guard::TAMPER_API_PORT_BUSY)
                && tamper_txt.contains(&expected_pid)
            {
                tamper_ok = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(
            tamper_ok,
            "expected tamper.log to record busy API port and {expected_pid} after >=15s; tamper={:?}",
            std::fs::read_to_string(&tamper_path),
        );

        // 3. Releasing api_port lets API come up automatically without interrupting proxy.
        // At t=15s (attempt 5), backoff enters a 16s sleep before attempt 6.
        drop(api_holder);
        let mut api_up = false;
        for _ in 0..140 {
            if matches!(raw_http_request(api_port, "GET", "/api/ping", &[], None).await, Ok(r) if r.status == 200)
            {
                api_up = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        assert!(api_up, "API must recover once port is released");
        let after_resp = raw_proxy_https_get(proxy_port, &ca, "blocked-occ.local", "/")
            .await
            .unwrap();
        assert_eq!(after_resp.status, 302);

        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&tmp);
    });
}

#[test]
fn r_db_locked_attempt_ping_check_and_recovery() {
    rt().block_on(async {
        for ab_mode in ["OFF", "CHALLENGE"] {
            let h = ProxyHarness::start_with(&[], &[], || {
                seed_adult_disabled();
                db::set_config("anti_cheat_mode", ab_mode).unwrap();
                seed_site_rule(
                    "r_lock_api",
                    "LockApi",
                    "SITE",
                    "lockapi.local",
                    1800,
                    true,
                    0,
                    None,
                );
            })
            .await;

            // Confirma /api/check antes do lock e 7. Banco livre -> gravado antes da resposta
            let pre_chk = h.api_json_get("/api/check?url=https%3A%2F%2Flockapi.local%2F").await;
            assert_eq!(pre_chk["blocked"], true);
            let t_free = std::time::Instant::now();
            let (st_free, body_free) = h
                .api_json_post(
                    "/api/attempt",
                    Some(OFFICIAL_CHROME_ORIGIN),
                    r#"{"entityId":"r_lock_api","entity":"free.local","kind":"blocked"}"#,
                )
                .await;
            assert_eq!(st_free, 200);
            assert_eq!(body_free["recorded"], true, "mode={ab_mode} free={body_free}");
            assert!(t_free.elapsed() < Duration::from_millis(500));
            let free_conn = rusqlite::Connection::open(&h.db_path).unwrap();
            let free_cnt: i64 = free_conn
                .query_row(
                    "SELECT COUNT(*) FROM open_attempts WHERE entity = 'free.local'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(free_cnt, 1, "free attempt must be persisted before HTTP response");
            drop(free_conn);

            // Trava escrita no mesmo SQLite por outro processo
            let op_conn = rusqlite::Connection::open(&h.db_path).unwrap();
            op_conn
                .execute_batch(
                    "BEGIN IMMEDIATE; INSERT OR REPLACE INTO app_config (key, value, updated_at_utc) VALUES ('op_lock', '1', 1);",
                )
                .unwrap();

            // 2. Escrita travada: attempt < 500ms, ping < 200ms, check < 500ms com bloqueio certo (concorrente)
            let api_port = h.api_port;
            let f_attempt = tokio::spawn(async move {
                let t0 = std::time::Instant::now();
                let r = raw_http_request(
                    api_port,
                    "POST",
                    "/api/attempt",
                    &[("Origin", OFFICIAL_CHROME_ORIGIN)],
                    Some(r#"{"entityId":"r_lock_api","entity":"ord1.local","kind":"blocked"}"#),
                )
                .await;
                (t0.elapsed(), r)
            });
            let f_ping = tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(50)).await;
                let t0 = std::time::Instant::now();
                let r = raw_http_request(api_port, "GET", "/api/ping", &[], None).await;
                (t0.elapsed(), r)
            });
            let f_check = tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(50)).await;
                let t0 = std::time::Instant::now();
                let r = raw_http_request(
                    api_port,
                    "GET",
                    "/api/check?url=https%3A%2F%2Flockapi.local%2F",
                    &[],
                    None,
                )
                .await;
                (t0.elapsed(), r)
            });
            let (att_elapsed, att_res) = f_attempt.await.unwrap();
            let (ping_elapsed, ping_res) = f_ping.await.unwrap();
            let (chk_elapsed, chk_res) = f_check.await.unwrap();
            eprintln!(
                "[db-lock-measure] mode={ab_mode} attempt={att_elapsed:?} ({att_ok}) ping={ping_elapsed:?} ({ping_ok}) check={chk_elapsed:?} ({chk_ok})",
                att_ok = att_res.is_ok(),
                ping_ok = ping_res.is_ok(),
                chk_ok = chk_res.is_ok(),
            );
            let att_resp = att_res.expect("POST /api/attempt must not timeout");
            assert_eq!(att_resp.status, 200);
            let att_json: serde_json::Value = serde_json::from_str(&att_resp.body).unwrap();
            assert_eq!(att_json["recorded"], true, "mode={ab_mode} ord1={att_json}");
            assert!(
                att_elapsed < Duration::from_millis(500),
                "mode={ab_mode} locked POST /api/attempt took {att_elapsed:?}"
            );
            let ping_resp = ping_res.expect("GET /api/ping must not timeout");
            assert_eq!(ping_resp.status, 200);
            let ping_json: serde_json::Value = serde_json::from_str(&ping_resp.body).unwrap();
            assert_eq!(ping_json["pong"], true);
            assert!(
                ping_elapsed < Duration::from_millis(200),
                "mode={ab_mode} locked GET /api/ping took {ping_elapsed:?}"
            );
            let chk_resp = chk_res.expect("GET /api/check must not timeout");
            assert_eq!(chk_resp.status, 200);
            let chk_json: serde_json::Value = serde_json::from_str(&chk_resp.body).unwrap();
            assert_eq!(chk_json["blocked"], true);
            assert_eq!(chk_json["entityId"], "r_lock_api");
            assert!(
                chk_elapsed < Duration::from_millis(500),
                "mode={ab_mode} locked GET /api/check took {chk_elapsed:?}"
            );

            // 4. Mesma entidade 2x em 1 s com banco travado -> 1 registro, 2a resposta false
            let (st_d1, d1) = h
                .api_json_post(
                    "/api/attempt",
                    Some(OFFICIAL_CHROME_ORIGIN),
                    r#"{"entityId":"r_lock_api","entity":"dup.local","kind":"blocked"}"#,
                )
                .await;
            assert_eq!(st_d1, 200);
            assert_eq!(d1["recorded"], true);
            let (st_d2, d2) = h
                .api_json_post(
                    "/api/attempt",
                    Some(OFFICIAL_CHROME_ORIGIN),
                    r#"{"entityId":"r_lock_api","entity":"dup.local","kind":"blocked"}"#,
                )
                .await;
            assert_eq!(st_d2, 200);
            assert_eq!(d2["recorded"], false, "mode={ab_mode} 2nd dup within 1s must return false");

            // Avança 1.2s ainda travado e manda ord2, espera mais 1.2s antes de destravar
            // para provar ts_utc original (< hora do destravamento).
            tokio::time::sleep(Duration::from_millis(1200)).await;
            let (st_o2, o2) = h
                .api_json_post(
                    "/api/attempt",
                    Some(OFFICIAL_CHROME_ORIGIN),
                    r#"{"entityId":"r_lock_api","entity":"ord2.local","kind":"gave_up"}"#,
                )
                .await;
            assert_eq!(st_o2, 200);
            assert_eq!(o2["recorded"], true);
            tokio::time::sleep(Duration::from_millis(1200)).await;
            let unlock_epoch = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs() as i64;

            // 3. Destravou -> tudo gravado em <= 3s, com a hora original e em ordem
            op_conn.execute_batch("COMMIT;").unwrap();
            drop(op_conn);

            let read_conn = rusqlite::Connection::open(&h.db_path).unwrap();
            let dl = std::time::Instant::now() + Duration::from_secs(3);
            let mut rows: Vec<(String, String, i64)> = Vec::new();
            while std::time::Instant::now() < dl {
                let mut stmt = read_conn
                    .prepare(
                        "SELECT entity, kind, ts_utc FROM open_attempts
                         WHERE entity IN ('ord1.local', 'dup.local', 'ord2.local')
                         ORDER BY rowid ASC",
                    )
                    .unwrap();
                rows = stmt
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                    .unwrap()
                    .flatten()
                    .collect();
                if rows.len() == 3 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            assert_eq!(rows.len(), 3, "mode={ab_mode} expected 3 queued rows flushed <= 3s, got {rows:?}");
            assert_eq!(rows[0].0, "ord1.local");
            assert_eq!(rows[1].0, "dup.local");
            assert_eq!(rows[2].0, "ord2.local");
            assert_eq!(rows[2].1, "gave_up");
            assert!(
                rows[0].2 < rows[2].2,
                "mode={ab_mode} ord1 ts ({}) must precede ord2 ts ({})",
                rows[0].2,
                rows[2].2
            );
            assert!(
                rows[2].2 <= unlock_epoch - 1,
                "mode={ab_mode} ord2 ts ({}) must reflect original request time before unlock ({unlock_epoch})",
                rows[2].2
            );
        }
    });
}

#[test]
fn r_db_locked_20_concurrent_attempts_and_ping_under_blocking_writes() {
    rt().block_on(async {
        let h = ProxyHarness::start_with(&[], &[], || {
            seed_adult_disabled();
            seed_site_rule(
                "r_conc",
                "ConcRule",
                "SITE",
                "conc.local",
                1800,
                true,
                1,
                None,
            );
        })
        .await;

        let op_conn = rusqlite::Connection::open(&h.db_path).unwrap();
        op_conn
            .execute_batch(
                "BEGIN IMMEDIATE; INSERT OR REPLACE INTO app_config (key, value, updated_at_utc) VALUES ('op_lock', '1', 1);",
            )
            .unwrap();

        // 6. 20 pedidos simultâneos travados -> todos < 1 s, nenhum perdido
        let mut futs = Vec::new();
        for i in 0..20 {
            let port = h.api_port;
            futs.push(tokio::spawn(async move {
                let body = format!(r#"{{"entityId":"r_conc","entity":"conc_{i}.local","kind":"blocked"}}"#);
                let t0 = std::time::Instant::now();
                let resp = raw_http_request(
                    port,
                    "POST",
                    "/api/attempt",
                    &[("Origin", OFFICIAL_CHROME_ORIGIN)],
                    Some(&body),
                )
                .await
                .unwrap();
                (i, t0.elapsed(), resp)
            }));
        }
        let mut results = Vec::new();
        for f in futs {
            results.push(f.await.unwrap());
        }
        for (i, elapsed, resp) in results {
            assert_eq!(resp.status, 200, "req {i} failed: {}", resp.body);
            let j: serde_json::Value = serde_json::from_str(&resp.body).unwrap();
            assert_eq!(j["recorded"], true, "req {i} recorded=false: {}", resp.body);
            assert!(
                elapsed < Duration::from_secs(1),
                "concurrent req {i} took {:?} >= 1s",
                elapsed
            );
        }

        // 5 (Passo 1). Mesmo com outra rota gravando e saturando DB_CONN + leituras concorrentes,
        // /api/ping responde < 200 ms.
        let mut blockers = Vec::new();
        for _ in 0..2 {
            let port = h.api_port;
            blockers.push(tokio::spawn(async move {
                let _ = raw_http_request(
                    port,
                    "POST",
                    "/api/emergency-token",
                    &[("Origin", OFFICIAL_CHROME_ORIGIN)],
                    Some(r#"{"entityId":"r_conc"}"#),
                )
                .await;
            }));
        }
        for _ in 0..4 {
            let port = h.api_port;
            blockers.push(tokio::spawn(async move {
                let _ = raw_http_request(
                    port,
                    "GET",
                    "/api/check?url=https%3A%2F%2Fconc.local%2F",
                    &[],
                    None,
                )
                .await;
            }));
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
        let t_ping = std::time::Instant::now();
        let ping_resp = raw_http_request(h.api_port, "GET", "/api/ping", &[], None)
            .await
            .expect("/api/ping must succeed under DB contention");
        let ping_elapsed = t_ping.elapsed();
        assert_eq!(ping_resp.status, 200);
        assert!(
            ping_elapsed < Duration::from_millis(200),
            "/api/ping took {:?} under DB contention",
            ping_elapsed
        );

        op_conn.execute_batch("COMMIT;").unwrap();
        drop(op_conn);
        for b in blockers {
            let _ = b.await;
        }

        let read_conn = rusqlite::Connection::open(&h.db_path).unwrap();
        let dl = std::time::Instant::now() + Duration::from_secs(3);
        let mut count = 0i64;
        while std::time::Instant::now() < dl {
            count = read_conn
                .query_row(
                    "SELECT COUNT(*) FROM open_attempts WHERE entity LIKE 'conc\\_%' ESCAPE '\\'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            if count == 20 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(count, 20, "all 20 concurrent locked attempts must be persisted");
    });
}

/// Outro processo segura a escrita: respiro, ficha e status não podem atrasar a decisão de bloqueio,
/// e ninguém recebe "sucesso" sem ter gravado.
#[test]
fn r_db_locked_breath_token_and_status_do_not_delay_check() {
    rt().block_on(async {
        for ab_mode in ["OFF", "CHALLENGE"] {
            let h = ProxyHarness::start_with(&[], &[], || {
                seed_adult_disabled();
                seed_site_rule("r_blk", "Blk", "SITE", "blk.local", 1800, true, 0, None);
                seed_site_rule("r_br", "Br", "SITE", "br.local", 1800, false, 5, None);
                seed_site_rule("r_new", "New", "SITE", "new.local", 1800, false, 5, None);
                seed_site_rule("r_tok", "Tok", "SITE", "tok.local", 1800, false, 0, None);
                let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
                db::get_conn()
                    .lock()
                    .execute("INSERT INTO breath_starts (entity_id, started_at_utc) VALUES ('r_br', ?1)", [now - 10])
                    .unwrap();
                db::set_config("anti_cheat_mode", ab_mode).unwrap();
            })
            .await;
            let blk = "/api/check?url=https%3A%2F%2Fblk.local%2F";
            assert_eq!(h.api_json_get(blk).await["blocked"], true);

            let op_conn = rusqlite::Connection::open(&h.db_path).unwrap();
            op_conn
                .execute_batch("BEGIN IMMEDIATE; INSERT OR REPLACE INTO app_config (key, value, updated_at_utc) VALUES ('op_lock', '1', 1);")
                .unwrap();

            let api_port = h.api_port;
            let mut slow = Vec::new();
            for (method, path, body) in [
                ("GET", "/api/status?browser=chrome&ver=1.0&reporter=chrome", None),
                ("POST", "/api/breath/start", Some(r#"{"entityId":"r_new"}"#)),
                ("POST", "/api/breath/complete", Some(r#"{"entityId":"r_br","entity":"br.local"}"#)),
                ("POST", "/api/emergency-token", Some(r#"{"entityId":"r_tok"}"#)),
            ] {
                let writer = tokio::spawn(async move {
                    let origin = [("Origin", OFFICIAL_CHROME_ORIGIN)];
                    raw_http_request(api_port, method, path, &origin, body).await
                });
                tokio::time::sleep(Duration::from_millis(60)).await;
                for _ in 0..3 {
                    let t0 = std::time::Instant::now();
                    let chk = raw_http_request(api_port, "GET", blk, &[], None).await;
                    let took = t0.elapsed();
                    eprintln!("[db-lock-measure] mode={ab_mode} {path} -> check={took:?} ok={}", chk.is_ok());
                    let blocked = chk.is_ok_and(|r| r.body.contains(r#""blocked":true"#));
                    if took >= Duration::from_millis(500) || !blocked {
                        slow.push(format!("{path}: {took:?} blocked={blocked}"));
                    }
                }
                let resp = writer.await.unwrap();
                if path != "/api/status?browser=chrome&ver=1.0&reporter=chrome" {
                    if let Ok(r) = resp {
                        let j: serde_json::Value = serde_json::from_str(&r.body).unwrap();
                        assert_eq!(j["success"], false, "mode={ab_mode} {path}: sucesso sem gravar: {j}");
                    }
                }
            }
            assert!(slow.is_empty(), "mode={ab_mode} check lento ou errado: {slow:?}");

            op_conn.execute_batch("ROLLBACK;").unwrap();
            drop(op_conn);
            for (path, body) in [
                ("/api/breath/complete", r#"{"entityId":"r_br","entity":"br.local"}"#),
                ("/api/emergency-token", r#"{"entityId":"r_tok"}"#),
            ] {
                let (_, j) = h.api_json_post(path, Some(OFFICIAL_CHROME_ORIGIN), body).await;
                assert_eq!(j["success"], true, "mode={ab_mode} {path} depois da trava: {j}");
                let (_, j) = h.api_json_post(path, Some(OFFICIAL_CHROME_ORIGIN), body).await;
                assert_eq!(j["success"], false, "mode={ab_mode} {path} não pode valer 2x: {j}");
            }
        }
    });
}

/// Duas regras no mesmo site: vale a mais restritiva em /api/check, no proxy, no heartbeat e em /blocked,
/// qualquer que seja a ordem dos nomes.
#[test]
fn v_two_rules_same_site_strictest_wins_everywhere() {
    rt().block_on(async {
        let h = ProxyHarness::start_with(&["dupblk.local", "dupbr.local", "duptitle.local"], &[], || {
            seed_adult_disabled();
            seed_site_rule("r_a_free", "A Livre", "SITE", "dupblk.local", 1800, false, 0, None);
            seed_site_rule("r_z_blk", "Z Bloqueada", "SITE", "dupblk2.local", 1800, true, 0, None);
            seed_site_rule("r_a_plain", "A Simples", "SITE", "dupbr.local", 600, false, 0, None);
            seed_site_rule("r_z_br", "Z Respiro", "SITE", "dupbr2.local", 1800, false, 10, None);
            // Salvar o repetido é recusado; ele chega por sincronização, regra do responsável ou dado antigo.
            db::get_conn()
                .lock()
                .execute_batch(
                    "UPDATE rules SET pattern = 'dupblk.local' WHERE entity_id = 'r_z_blk';
                     UPDATE rules SET pattern = 'dupbr.local' WHERE entity_id = 'r_z_br';",
                )
                .unwrap();
            seed_site_rule("r_a_title", "A Titulo", "SITE", "duptitle.local", 1800, false, 0, None);
            seed_site_rule("r_z_kw", "Z Palavra", "KEYWORD", "palavraproibida", 1800, true, 0, None);
        })
        .await;

        let j = h.api_json_get("/api/check?url=https%3A%2F%2Fdupblk.local%2F").await;
        assert_eq!((&j["blocked"], &j["entityId"]), (&true.into(), &"r_z_blk".into()), "{j}");
        assert_eq!(h.proxy_https_get("dupblk.local", "/").await.unwrap().status, 302);
        let page = h.api_request("GET", "/blocked?url=https%3A%2F%2Fdupblk.local%2F", &[], None).await.unwrap().body;
        assert!(page.contains("Z Bloqueada"), "/blocked tem de citar a regra que bloqueia");
        // Com `entity` na URL vale a regra indicada.
        let page = h
            .api_request("GET", "/blocked?entity=r_a_free&url=https%3A%2F%2Fdupblk.local%2F", &[], None)
            .await
            .unwrap()
            .body;
        assert!(page.contains("A Livre") && !page.contains("Z Bloqueada"));

        let j = h.api_json_get("/api/check?url=https%3A%2F%2Fdupbr.local%2F").await;
        assert_eq!((&j["requiresBreath"], &j["entityId"]), (&true.into(), &"r_z_br".into()), "{j}");
        let p = h.proxy_https_get("dupbr.local", "/").await.unwrap();
        assert_eq!(p.status, 302);
        assert!(p.header("location").unwrap_or("").contains("/breath?entity=r_z_br"));

        let j = h
            .api_json_get("/api/check?url=https%3A%2F%2Fduptitle.local%2F&title=tem%20palavraproibida%20aqui")
            .await;
        assert_eq!((&j["blocked"], &j["entityId"]), (&true.into(), &"r_z_kw".into()), "{j}");

        // Página já aberta pelo proxy: o título muda e o heartbeat tem de mandar para /blocked.
        let mut tls = h.proxy_https_connect_tunnel("duptitle.local", true, true).await.unwrap();
        let body = r#"{"url":"https://duptitle.local/","title":"tem palavraproibida aqui"}"#;
        let req = format!(
            "POST /__chronos_api__/heartbeat HTTP/1.1\r\nHost: duptitle.local\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        tls.write_all(req.as_bytes()).await.unwrap();
        let mut raw = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), tls.read_to_end(&mut raw)).await.unwrap().unwrap();
        let j: serde_json::Value = serde_json::from_str(&parse_http_response(&raw).unwrap().body).unwrap();
        assert_eq!((&j["blocked"], &j["entityId"]), (&true.into(), &"r_z_kw".into()), "{j}");
    });
}
