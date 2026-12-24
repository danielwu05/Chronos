//! OAuth 2 com PKCE para Google Drive, OneDrive e Dropbox (desktop: redirecionamento loopback).
//!
//! Fluxo: `begin` abre uma porta em `127.0.0.1` e devolve a URL de autorização (o app abre no
//! navegador); `finish` espera o redirecionamento, confere o `state`, troca o código por tokens
//! e devolve a conta pronta para o cofre. Os client IDs vêm do build (`account::oauth_clients`).

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::account::{
    oauth_client_for, provider_display_name, provider_unavailable_message, CloudAccount,
    PROVIDER_DROPBOX, PROVIDER_GDRIVE, PROVIDER_ONEDRIVE,
};
use super::backend::token_endpoint;
use super::http::{base64url_encode, form_encode, percent_decode, percent_encode, send, HttpRequest};
use crate::sync::SyncError;

pub const CALLBACK_PATH: &str = "/callback";

#[derive(Debug)]
pub struct OAuthSession {
    pub provider: String,
    pub auth_url: String,
    pub redirect_uri: String,
    verifier: String,
    state: String,
    listener: std::net::TcpListener,
}

fn random_b64url(n: usize) -> Result<String, SyncError> {
    let mut buf = vec![0u8; n];
    getrandom::getrandom(&mut buf).map_err(|e| SyncError::Crypto(format!("CSPRNG: {e}")))?;
    Ok(base64url_encode(&buf))
}

pub fn pkce_challenge(verifier: &str) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes());
    base64url_encode(digest.as_ref())
}

fn authorize_endpoint(provider: &str) -> &'static str {
    match provider {
        PROVIDER_GDRIVE => "https://accounts.google.com/o/oauth2/v2/auth",
        PROVIDER_ONEDRIVE => "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
        PROVIDER_DROPBOX => "https://www.dropbox.com/oauth2/authorize",
        _ => "",
    }
}

fn scope_for(provider: &str) -> &'static str {
    match provider {
        PROVIDER_GDRIVE => "https://www.googleapis.com/auth/drive.appdata",
        PROVIDER_ONEDRIVE => "Files.ReadWrite.AppFolder offline_access",
        PROVIDER_DROPBOX => "files.content.write files.content.read",
        _ => "",
    }
}

/// OneDrive só aceita `localhost` como redirecionamento loopback; os demais usam `127.0.0.1`.
fn redirect_host(provider: &str) -> &'static str {
    if provider == PROVIDER_ONEDRIVE {
        "localhost"
    } else {
        "127.0.0.1"
    }
}

/// Porta do redirecionamento loopback. O Dropbox exige o endereço registrado IDÊNTICO (com porta):
/// usa a porta fixa `DROPBOX_REDIRECT_PORT` (registrar `http://127.0.0.1:53682/callback` no app).
/// Google e Microsoft aceitam qualquer porta no loopback.
pub const DROPBOX_REDIRECT_PORT: u16 = 53682;

fn redirect_port(provider: &str) -> u16 {
    if provider == PROVIDER_DROPBOX {
        DROPBOX_REDIRECT_PORT
    } else {
        0
    }
}

pub fn build_authorize_url(
    provider: &str,
    client_id: &str,
    redirect_uri: &str,
    state: &str,
    challenge: &str,
) -> String {
    let mut url = format!(
        "{}?response_type=code&client_id={}&redirect_uri={}&state={}&code_challenge={}&code_challenge_method=S256",
        authorize_endpoint(provider),
        percent_encode(client_id),
        percent_encode(redirect_uri),
        percent_encode(state),
        percent_encode(challenge),
    );
    let scope = scope_for(provider);
    if !scope.is_empty() {
        url.push_str(&format!("&scope={}", percent_encode(scope)));
    }
    match provider {
        PROVIDER_GDRIVE => url.push_str("&access_type=offline&prompt=consent"),
        PROVIDER_DROPBOX => url.push_str("&token_access_type=offline"),
        _ => {}
    }
    url
}

pub fn begin(provider: &str) -> Result<OAuthSession, SyncError> {
    let client = oauth_client_for(provider)
        .ok_or_else(|| SyncError::ProviderUnavailable(provider_unavailable_message(provider)))?;
    let listener = std::net::TcpListener::bind(format!("127.0.0.1:{}", redirect_port(provider)))
        .map_err(|e| SyncError::Io(format!("não foi possível abrir a porta local do OAuth: {e}")))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| SyncError::Io(e.to_string()))?;
    let port = listener
        .local_addr()
        .map_err(|e| SyncError::Io(e.to_string()))?
        .port();
    let redirect_uri = format!("http://{}:{port}{CALLBACK_PATH}", redirect_host(provider));
    let verifier = random_b64url(64)?;
    let state = random_b64url(16)?;
    let auth_url = build_authorize_url(
        provider,
        &client.client_id,
        &redirect_uri,
        &state,
        &pkce_challenge(&verifier),
    );
    Ok(OAuthSession {
        provider: provider.to_string(),
        auth_url,
        redirect_uri,
        verifier,
        state,
        listener,
    })
}

#[derive(Debug, PartialEq, Eq)]
pub enum CallbackResult {
    Code { code: String, state: String },
    Error(String),
    /// Requisição irrelevante (ex.: `/favicon.ico`).
    Other,
}

pub fn parse_callback_request_line(line: &str) -> CallbackResult {
    let target = line.split_whitespace().nth(1).unwrap_or("");
    let Some((path, query)) = target.split_once('?') else {
        return CallbackResult::Other;
    };
    if path != CALLBACK_PATH {
        return CallbackResult::Other;
    }
    let mut code = None;
    let mut state = String::new();
    let mut error = None;
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let v = percent_decode(&v.replace('+', " "));
        match k {
            "code" => code = Some(v),
            "state" => state = v,
            "error" => error = Some(v),
            _ => {}
        }
    }
    if let Some(e) = error {
        return CallbackResult::Error(e);
    }
    match code {
        Some(code) => CallbackResult::Code { code, state },
        None => CallbackResult::Other,
    }
}

const DONE_PAGE: &str = "<html><head><meta charset=\"utf-8\"><title>Chronos</title></head><body style=\"font-family:sans-serif;text-align:center;margin-top:20vh\"><h2>Conta conectada ao Chronos</h2><p>Pode fechar esta aba e voltar ao aplicativo.</p></body></html>";

async fn wait_for_code(
    listener: TcpListener,
    expected_state: &str,
) -> Result<String, SyncError> {
    loop {
        let (mut sock, _) = listener
            .accept()
            .await
            .map_err(|e| SyncError::Io(e.to_string()))?;
        let mut buf = vec![0u8; 8192];
        let n = tokio::time::timeout(Duration::from_secs(5), sock.read(&mut buf))
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or(0);
        let head = String::from_utf8_lossy(&buf[..n]).to_string();
        let first_line = head.lines().next().unwrap_or("");
        let parsed = parse_callback_request_line(first_line);
        let (status, body) = match &parsed {
            CallbackResult::Code { state, .. } if state == expected_state => ("200 OK", DONE_PAGE),
            _ => ("400 Bad Request", "Chronos: pedido inválido."),
        };
        let resp = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = sock.write_all(resp.as_bytes()).await;
        let _ = sock.shutdown().await;
        match parsed {
            CallbackResult::Code { code, state } if state == expected_state => {
                // O navegador costuma abrir mais conexões logo depois (repetir o pedido, favicon,
                // conexão antecipada): manter a porta respondendo "pode fechar" por um tempo evita
                // o "connection refused" na aba mesmo com o login concluído.
                tokio::spawn(linger_done_page(listener));
                return Ok(code);
            }
            CallbackResult::Code { .. } => continue, // state errado: ignora (possível CSRF)
            CallbackResult::Error(e) => {
                return Err(SyncError::Unauthorized(format!("Autorização recusada: {e}")))
            }
            CallbackResult::Other => continue,
        }
    }
}

async fn linger_done_page(listener: TcpListener) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    while let Ok(Ok((mut sock, _))) = tokio::time::timeout_at(deadline, listener.accept()).await {
        tokio::spawn(async move {
            let mut buf = vec![0u8; 8192];
            let _ = tokio::time::timeout(Duration::from_secs(2), sock.read(&mut buf)).await;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{DONE_PAGE}",
                DONE_PAGE.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.shutdown().await;
        });
    }
}

/// Espera o redirecionamento do navegador e troca o código por tokens.
pub async fn finish(session: OAuthSession, wait: Duration) -> Result<CloudAccount, SyncError> {
    let listener = TcpListener::from_std(session.listener)
        .map_err(|e| SyncError::Io(e.to_string()))?;
    let code = tokio::time::timeout(wait, wait_for_code(listener, &session.state))
        .await
        .map_err(|_| SyncError::Network("Tempo esgotado esperando a autorização no navegador.".into()))??;
    exchange_code(
        token_endpoint(&session.provider),
        &session.provider,
        &code,
        &session.redirect_uri,
        &session.verifier,
    )
    .await
}

pub async fn exchange_code(
    token_url: &str,
    provider: &str,
    code: &str,
    redirect_uri: &str,
    verifier: &str,
) -> Result<CloudAccount, SyncError> {
    exchange_code_with_client(
        token_url,
        provider,
        code,
        redirect_uri,
        verifier,
        oauth_client_for(provider),
    )
    .await
}

pub(crate) async fn exchange_code_with_client(
    token_url: &str,
    provider: &str,
    code: &str,
    redirect_uri: &str,
    verifier: &str,
    client: Option<super::account::OAuthClient>,
) -> Result<CloudAccount, SyncError> {
    let client = client
        .ok_or_else(|| SyncError::ProviderUnavailable(provider_unavailable_message(provider)))?;
    let mut pairs: Vec<(&str, &str)> = vec![
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", redirect_uri),
        ("client_id", &client.client_id),
        ("code_verifier", verifier),
    ];
    if !client.client_secret.is_empty() {
        pairs.push(("client_secret", &client.client_secret));
    }
    let resp = send(
        HttpRequest::new("POST", token_url)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(form_encode(&pairs)),
    )
    .await?;
    if !resp.is_success() {
        return Err(SyncError::Unauthorized(format!(
            "O provedor recusou a autorização (HTTP {}).",
            resp.status
        )));
    }
    let v: serde_json::Value = serde_json::from_slice(&resp.body)
        .map_err(|e| SyncError::Serialization(e.to_string()))?;
    let access = v["access_token"].as_str().unwrap_or("").to_string();
    if access.is_empty() {
        return Err(SyncError::Unauthorized("Resposta sem access_token.".into()));
    }
    Ok(CloudAccount {
        provider: provider.to_string(),
        label: provider_display_name(provider).to_string(),
        access_token: access,
        refresh_token: v["refresh_token"].as_str().unwrap_or("").to_string(),
        expires_at_utc: crate::trusted_time::now_secs() + v["expires_in"].as_i64().unwrap_or(3600),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callback_port_keeps_answering_after_the_code_arrives() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let waiter = tokio::spawn(async move { wait_for_code(listener, "st").await });
            let get = |path: &'static str| async move {
                let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
                s.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes()).await.unwrap();
                let mut out = String::new();
                s.read_to_string(&mut out).await.unwrap();
                out
            };
            let first = get("/callback?code=abc&state=st").await;
            assert!(first.starts_with("HTTP/1.1 200") && first.contains("Conta conectada"), "{first}");
            assert_eq!(waiter.await.unwrap().unwrap(), "abc");
            // O navegador repete/abre outra conexão: a porta ainda responde (sem "connection refused").
            let again = get("/callback?code=abc&state=st").await;
            assert!(again.starts_with("HTTP/1.1 200"), "{again}");
            let favicon = get("/favicon.ico").await;
            assert!(favicon.starts_with("HTTP/1.1 200"), "{favicon}");
        });
    }

    #[test]
    fn pkce_matches_rfc7636_example() {
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn authorize_urls_carry_pkce_and_offline_access() {
        let u = build_authorize_url("gdrive", "cid", "http://127.0.0.1:9/callback", "st", "ch");
        assert!(u.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"));
        assert!(u.contains("code_challenge_method=S256") && u.contains("access_type=offline"));
        assert!(u.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A9%2Fcallback"));
        let d = build_authorize_url("dropbox", "k", "http://127.0.0.1:9/callback", "st", "ch");
        assert!(d.contains("token_access_type=offline"));
        let o = build_authorize_url("onedrive", "k", "http://localhost:9/callback", "st", "ch");
        assert!(o.contains("offline_access"));
    }

    #[test]
    fn callback_parsing() {
        assert_eq!(
            parse_callback_request_line("GET /callback?code=a%2Fb&state=xyz HTTP/1.1"),
            CallbackResult::Code {
                code: "a/b".into(),
                state: "xyz".into()
            }
        );
        assert_eq!(
            parse_callback_request_line("GET /callback?error=access_denied&state=x HTTP/1.1"),
            CallbackResult::Error("access_denied".into())
        );
        assert_eq!(
            parse_callback_request_line("GET /favicon.ico HTTP/1.1"),
            CallbackResult::Other
        );
    }

    #[test]
    fn begin_without_client_id_is_refused() {
        // Provedor sem client ID na config de build (independe do cloud_clients.json local).
        let err = begin("provedor_sem_id").unwrap_err();
        assert!(matches!(err, SyncError::ProviderUnavailable(_)), "{err:?}");
        assert_eq!(
            err.to_string(),
            "Nuvem não está disponível nesta versão do Chronos. Atualize o app ou conecte outra nuvem."
        );
    }

    #[test]
    fn exchange_code_without_client_id_returns_provider_unavailable_message() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let err = rt
            .block_on(exchange_code_with_client(
                "http://127.0.0.1:1/token",
                "gdrive",
                "code",
                "http://127.0.0.1:1/callback",
                "verifier",
                None,
            ))
            .unwrap_err();
        assert!(matches!(err, SyncError::ProviderUnavailable(_)), "{err:?}");
        assert_eq!(
            err.to_string(),
            "Google Drive não está disponível nesta versão do Chronos. Atualize o app ou conecte outra nuvem."
        );
    }
}
