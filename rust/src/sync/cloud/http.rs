//! Cliente HTTP/1.1 mínimo (HTTP e HTTPS) para os transportes de nuvem da S3.
//!
//! Uma requisição por conexão (`Connection: close`), corpo lido até o fim. Suficiente para
//! WebDAV (PROPFIND/MKCOL/PUT/GET) e para as APIs REST dos provedores OAuth.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rustls::pki_types::ServerName;
use rustls::{ClientConfig, RootCertStore};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

use crate::sync::SyncError;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const TOTAL_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_RESPONSE_BYTES: usize = 32 * 1024 * 1024;

static TLS: OnceLock<TlsConnector> = OnceLock::new();

fn tls_connector() -> TlsConnector {
    TLS.get_or_init(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let mut roots = RootCertStore::empty();
        for cert in rustls_native_certs::load_native_certs().certs {
            let _ = roots.add(cert);
        }
        if roots.is_empty() {
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        }
        let mut cfg = ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth();
        cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
        TlsConnector::from(Arc::new(cfg))
    })
    .clone()
}

#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpRequest {
    pub fn new(method: &str, url: impl Into<String>) -> Self {
        Self {
            method: method.to_ascii_uppercase(),
            url: url.into(),
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_string(), value.into()));
        self
    }

    pub fn body(mut self, body: Vec<u8>) -> Self {
        self.body = body;
        self
    }
}

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        let lower = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(k, _)| *k == lower)
            .map(|(_, v)| v.as_str())
    }

    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).to_string()
    }
}

#[derive(Debug, PartialEq, Eq)]
struct ParsedUrl {
    https: bool,
    host: String,
    port: u16,
    path: String,
}

fn parse_url(url: &str) -> Result<ParsedUrl, SyncError> {
    let (https, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(SyncError::Network(format!("URL inválida (use http:// ou https://): {url}")));
    };
    let (host_port, path) = match rest.find(['/', '?']) {
        Some(i) if rest.as_bytes()[i] == b'/' => (&rest[..i], rest[i..].to_string()),
        Some(i) => (&rest[..i], format!("/{}", &rest[i..])),
        None => (rest, "/".to_string()),
    };
    let default_port = if https { 443 } else { 80 };
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => {
            (h.to_string(), p.parse::<u16>().unwrap_or(default_port))
        }
        _ => (host_port.to_string(), default_port),
    };
    let host = host.trim_start_matches('[').trim_end_matches(']').to_string();
    if host.is_empty() {
        return Err(SyncError::Network("URL sem host".into()));
    }
    Ok(ParsedUrl {
        https,
        host,
        port,
        path,
    })
}

fn net_err(what: &str, e: impl std::fmt::Display) -> SyncError {
    SyncError::Network(format!("{what}: {e}"))
}

pub async fn send(req: HttpRequest) -> Result<HttpResponse, SyncError> {
    match tokio::time::timeout(TOTAL_TIMEOUT, send_inner(req)).await {
        Ok(res) => res,
        Err(_) => Err(SyncError::Network("tempo esgotado na requisição à nuvem".into())),
    }
}

async fn send_inner(req: HttpRequest) -> Result<HttpResponse, SyncError> {
    let url = parse_url(&req.url)?;
    let tcp = tokio::time::timeout(
        CONNECT_TIMEOUT,
        TcpStream::connect((url.host.as_str(), url.port)),
    )
    .await
    .map_err(|_| SyncError::Network(format!("timeout ao conectar em {}", url.host)))?
    .map_err(|e| net_err(&format!("falha ao conectar em {}", url.host), e))?;
    let _ = tcp.set_nodelay(true);

    if url.https {
        let name = ServerName::try_from(url.host.clone())
            .map_err(|e| net_err("nome de servidor TLS inválido", e))?;
        let mut tls = tls_connector()
            .connect(name, tcp)
            .await
            .map_err(|e| net_err("falha no TLS", e))?;
        exchange(&mut tls, &url, &req).await
    } else {
        let mut tcp = tcp;
        exchange(&mut tcp, &url, &req).await
    }
}

async fn exchange<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    url: &ParsedUrl,
    req: &HttpRequest,
) -> Result<HttpResponse, SyncError> {
    let default_port = if url.https { 443 } else { 80 };
    let host_header = if url.port == default_port {
        url.host.clone()
    } else {
        format!("{}:{}", url.host, url.port)
    };
    let mut head = format!(
        "{} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nUser-Agent: Chronos-Sync\r\nAccept-Encoding: identity\r\n",
        req.method, url.path, host_header
    );
    let mut has_len = false;
    for (k, v) in &req.headers {
        if k.eq_ignore_ascii_case("content-length") {
            has_len = true;
        }
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    if !has_len && (!req.body.is_empty() || matches!(req.method.as_str(), "PUT" | "POST" | "PATCH"))
    {
        head.push_str(&format!("Content-Length: {}\r\n", req.body.len()));
    }
    head.push_str("\r\n");
    // Cabeçalho e corpo numa escrita só: com TCP_NODELAY, duas escritas viram dois segmentos e um
    // servidor que responde só com o cabeçalho (404/409 do PROPFIND/PUT) fecha com o corpo ainda não
    // lido — o reset que segue apaga a resposta no Windows ("os error 10054").
    let mut wire = head.into_bytes();
    wire.extend_from_slice(&req.body);
    stream
        .write_all(&wire)
        .await
        .map_err(|e| net_err("falha ao enviar requisição", e))?;
    stream
        .flush()
        .await
        .map_err(|e| net_err("falha ao enviar requisição", e))?;

    let mut raw = Vec::with_capacity(8192);
    let mut limited = stream.take(MAX_RESPONSE_BYTES as u64);
    if let Err(e) = limited.read_to_end(&mut raw).await {
        // Servidores TLS podem fechar sem close_notify depois de enviar tudo.
        if raw.is_empty() {
            return Err(net_err("falha ao ler resposta", e));
        }
    }
    parse_response(&raw)
}

fn parse_response(raw: &[u8]) -> Result<HttpResponse, SyncError> {
    let mut headers_buf = [httparse::EMPTY_HEADER; 64];
    let mut resp = httparse::Response::new(&mut headers_buf);
    let head_len = match resp.parse(raw) {
        Ok(httparse::Status::Complete(n)) => n,
        _ => return Err(SyncError::Network("resposta HTTP malformada".into())),
    };
    let status = resp.code.unwrap_or(0);
    let headers: Vec<(String, String)> = resp
        .headers
        .iter()
        .map(|h| {
            (
                h.name.to_ascii_lowercase(),
                String::from_utf8_lossy(h.value).trim().to_string(),
            )
        })
        .collect();
    let mut body = raw[head_len..].to_vec();
    let chunked = headers
        .iter()
        .any(|(k, v)| k == "transfer-encoding" && v.to_ascii_lowercase().contains("chunked"));
    if chunked {
        body = decode_chunked(&body)?;
    } else if let Some(len) = headers
        .iter()
        .find(|(k, _)| k == "content-length")
        .and_then(|(_, v)| v.parse::<usize>().ok())
    {
        body.truncate(len);
    }
    Ok(HttpResponse {
        status,
        headers,
        body,
    })
}

fn decode_chunked(raw: &[u8]) -> Result<Vec<u8>, SyncError> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < raw.len() {
        let Some(rel) = raw[i..].windows(2).position(|w| w == b"\r\n") else {
            break;
        };
        let size_line = String::from_utf8_lossy(&raw[i..i + rel]).to_string();
        let hex = size_line.split(';').next().unwrap_or("").trim();
        let len = usize::from_str_radix(hex, 16)
            .map_err(|_| SyncError::Network("tamanho de chunk HTTP inválido".into()))?;
        i += rel + 2;
        if len == 0 {
            break;
        }
        let end = (i + len).min(raw.len());
        out.extend_from_slice(&raw[i..end]);
        i = end + 2;
    }
    Ok(out)
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Base64 padrão (com `=`); usado no `Authorization: Basic`.
pub fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(B64[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

pub fn base64_decode(raw: &str) -> Result<Vec<u8>, String> {
    let clean = raw.trim().as_bytes();
    if clean.len() % 4 != 0 {
        return Err("base64 inválido (comprimento)".into());
    }
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let mut out = Vec::with_capacity((clean.len() / 4) * 3);
    for chunk in clean.chunks_exact(4) {
        let a = val(chunk[0]).ok_or_else(|| "base64 inválido".to_string())?;
        let b = val(chunk[1]).ok_or_else(|| "base64 inválido".to_string())?;
        let pad2 = chunk[2] == b'=';
        let pad3 = chunk[3] == b'=';
        if pad2 && !pad3 {
            return Err("base64 inválido (padding)".into());
        }
        let c = if pad2 { 0 } else { val(chunk[2]).ok_or_else(|| "base64 inválido".to_string())? };
        let d = if pad3 { 0 } else { val(chunk[3]).ok_or_else(|| "base64 inválido".to_string())? };
        let n = ((a as u32) << 18) | ((b as u32) << 12) | ((c as u32) << 6) | (d as u32);
        out.push(((n >> 16) & 0xFF) as u8);
        if !pad2 {
            out.push(((n >> 8) & 0xFF) as u8);
        }
        if !pad3 {
            out.push((n & 0xFF) as u8);
        }
    }
    Ok(out)
}

/// Base64 URL-safe sem padding (PKCE).
pub fn base64url_encode(data: &[u8]) -> String {
    base64_encode(data)
        .trim_end_matches('=')
        .replace('+', "-")
        .replace('/', "_")
}

/// Percent-encode de um componente (RFC 3986 não reservado).
pub fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if let Some(v) = s
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// `application/x-www-form-urlencoded`.
pub fn form_encode(pairs: &[(&str, &str)]) -> Vec<u8> {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", percent_encode(k), percent_encode(v)))
        .collect::<Vec<_>>()
        .join("&")
        .into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_parsing_defaults_and_ports() {
        let u = parse_url("https://example.com/dav/x").unwrap();
        assert_eq!((u.https, u.host.as_str(), u.port, u.path.as_str()), (true, "example.com", 443, "/dav/x"));
        let u = parse_url("http://127.0.0.1:8080").unwrap();
        assert_eq!((u.https, u.host.as_str(), u.port, u.path.as_str()), (false, "127.0.0.1", 8080, "/"));
        assert!(parse_url("ftp://x").is_err());
    }

    #[test]
    fn base64_and_percent_roundtrip() {
        assert_eq!(base64_encode(b"user:pass"), "dXNlcjpwYXNz");
        assert_eq!(base64_encode(b"a"), "YQ==");
        assert_eq!(base64url_encode(&[0xfb, 0xff]), "-_8");
        assert_eq!(percent_decode(&percent_encode("a b/ç")), "a b/ç");
        assert_eq!(percent_decode("100%"), "100%");
    }

    #[test]
    fn parses_chunked_and_content_length_responses() {
        let r = parse_response(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n").unwrap();
        assert_eq!(r.status, 200);
        assert_eq!(r.body, b"abcde");
        let r = parse_response(b"HTTP/1.1 207 Multi\r\nContent-Length: 2\r\n\r\nabcdef").unwrap();
        assert_eq!(r.body, b"ab");
    }
}
