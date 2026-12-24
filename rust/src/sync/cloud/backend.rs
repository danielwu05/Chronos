//! Operações de arquivo na nuvem do usuário: WebDAV, Google Drive (`appDataFolder`), OneDrive
//! (`special/approot`) e Dropbox (app folder).
//!
//! Camada mínima por aparelho: `list`, `put` e `get` de arquivos `<seq_inicial>-<seq_final>.chronos`
//! dentro da "pasta" do aparelho. WebDAV usa `Chronos/<device_id>/<arquivo>`; os provedores OAuth já
//! são pastas privadas do app (`<device_id>/<arquivo>`); o Drive não tem caminhos no appDataFolder,
//! então lá o nome é `<device_id>__<arquivo>`.

use std::path::PathBuf;
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::account::{
    load_account, oauth_client_for, provider_unavailable_message, save_account, CloudAccount, PROVIDER_DROPBOX,
    PROVIDER_GDRIVE, PROVIDER_ONEDRIVE, PROVIDER_WEBDAV,
};
use super::guard_ipc::CloudGuardClient;
use super::http::{
    base64_encode, form_encode, percent_decode, percent_encode, send, HttpRequest, HttpResponse,
};
use crate::sync::SyncError;

pub const ROOT_DIR: &str = "Chronos";
pub const BATCH_EXT: &str = ".chronos";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListOutcome {
    /// `false` quando a pasta do aparelho não existe (WebDAV 404 / Dropbox `not_found`) ou, nos
    /// provedores sem pastas reais, quando não há nenhum arquivo.
    pub exists: bool,
    pub names: Vec<String>,
}

/// Endereços das APIs (sobrescrevíveis em testes).
#[derive(Debug, Clone)]
pub struct Endpoints {
    pub drive_api: String,
    pub drive_upload: String,
    pub graph_approot: String,
    pub dropbox_api: String,
    pub dropbox_content: String,
    /// Endereço de renovação do token; vazio = o do provedor (`token_endpoint`).
    pub token_url: String,
    /// Client OAuth fixo (testes); `None` = o da config de build.
    pub client: Option<super::account::OAuthClient>,
    /// Em testes, força "build sem client ID" mesmo quando `cloud_clients.json` existe no disco.
    pub disable_embedded_client: bool,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            drive_api: "https://www.googleapis.com".into(),
            drive_upload: "https://www.googleapis.com".into(),
            graph_approot: "https://graph.microsoft.com/v1.0/me/drive/special/approot".into(),
            dropbox_api: "https://api.dropboxapi.com".into(),
            dropbox_content: "https://content.dropboxapi.com".into(),
            token_url: String::new(),
            client: None,
            disable_embedded_client: false,
        }
    }
}

pub fn token_endpoint(provider: &str) -> &'static str {
    match provider {
        PROVIDER_GDRIVE => "https://oauth2.googleapis.com/token",
        PROVIDER_ONEDRIVE => "https://login.microsoftonline.com/common/oauth2/v2.0/token",
        PROVIDER_DROPBOX => "https://api.dropboxapi.com/oauth2/token",
        _ => "",
    }
}

pub type AccountSaveHook = Arc<dyn Fn(&CloudAccount) -> Result<(), SyncError> + Send + Sync>;

pub struct CloudBackend {
    account: Mutex<CloudAccount>,
    account_path: Option<PathBuf>,
    save_hook: Option<AccountSaveHook>,
    guard: Option<Arc<dyn CloudGuardClient>>,
    endpoints: Endpoints,
}

/// O Drive também responde 403 para cota cheia e excesso de pedidos: não é credencial recusada.
fn is_quota_or_rate_limit(resp: &HttpResponse) -> bool {
    let body = resp.text();
    ["storageQuotaExceeded", "ateLimitExceeded", "dailyLimitExceeded"]
        .iter()
        .any(|reason| body.contains(reason))
}

fn status_error(what: &str, resp: &HttpResponse) -> SyncError {
    match resp.status {
        403 if is_quota_or_rate_limit(resp) => SyncError::Network(format!(
            "{what}: a nuvem está sem espaço ou recebeu pedidos demais (HTTP 403)"
        )),
        401 | 403 => SyncError::Unauthorized(format!(
            "A nuvem recusou o acesso ({what}): credenciais inválidas ou revogadas."
        )),
        s => SyncError::Network(format!("{what}: HTTP {s}")),
    }
}

impl CloudBackend {
    pub fn new(account: CloudAccount, account_path: Option<PathBuf>) -> Self {
        Self::with_endpoints(account, account_path, Endpoints::default())
    }

    pub fn with_endpoints(
        account: CloudAccount,
        account_path: Option<PathBuf>,
        endpoints: Endpoints,
    ) -> Self {
        Self {
            account: Mutex::new(account),
            account_path,
            save_hook: None,
            guard: None,
            endpoints,
        }
    }

    pub fn with_save_hook(account: CloudAccount, save_hook: AccountSaveHook) -> Self {
        Self {
            account: Mutex::new(account),
            account_path: None,
            save_hook: Some(save_hook),
            guard: None,
            endpoints: Endpoints::default(),
        }
    }

    pub fn from_guard(guard: Arc<dyn CloudGuardClient>, provider: String) -> Self {
        Self {
            account: Mutex::new(CloudAccount {
                provider,
                ..Default::default()
            }),
            account_path: None,
            save_hook: None,
            guard: Some(guard),
            endpoints: Endpoints::default(),
        }
    }

    pub fn provider(&self) -> String {
        self.account.lock().provider.clone()
    }

    pub fn account_snapshot(&self) -> CloudAccount {
        self.account.lock().clone()
    }

    // ───────────────────────────── API pública ─────────────────────────────

    /// Confere credenciais e cria a pasta raiz (primeira conexão).
    pub async fn probe(&self) -> Result<(), SyncError> {
        if let Some(ref g) = self.guard {
            let guard = Arc::clone(g);
            return tokio::task::spawn_blocking(move || guard.probe().map_err(SyncError::from))
                .await
                .map_err(|e| SyncError::Network(e.to_string()))?;
        }
        match self.provider().as_str() {
            PROVIDER_WEBDAV => self.webdav_mkcol(&self.webdav_url(&[ROOT_DIR])).await,
            PROVIDER_GDRIVE => self.gdrive_list("probe__").await.map(|_| ()),
            PROVIDER_ONEDRIVE => self.onedrive_list("probe").await.map(|_| ()),
            PROVIDER_DROPBOX => self.dropbox_list("probe").await.map(|_| ()),
            other => Err(SyncError::Network(format!("provedor desconhecido: {other}"))),
        }
    }

    pub async fn list(&self, device_id: &str) -> Result<ListOutcome, SyncError> {
        if let Some(ref g) = self.guard {
            let guard = Arc::clone(g);
            let dev = device_id.to_string();
            return tokio::task::spawn_blocking(move || guard.list(&dev).map_err(SyncError::from))
                .await
                .map_err(|e| SyncError::Network(e.to_string()))?;
        }
        match self.provider().as_str() {
            PROVIDER_WEBDAV => self.webdav_list(device_id).await,
            PROVIDER_GDRIVE => self.gdrive_list(&format!("{device_id}__")).await,
            PROVIDER_ONEDRIVE => self.onedrive_list(device_id).await,
            PROVIDER_DROPBOX => self.dropbox_list(device_id).await,
            other => Err(SyncError::Network(format!("provedor desconhecido: {other}"))),
        }
    }

    pub async fn put(&self, device_id: &str, name: &str, data: Vec<u8>) -> Result<(), SyncError> {
        if let Some(ref g) = self.guard {
            let guard = Arc::clone(g);
            let dev = device_id.to_string();
            let file_name = name.to_string();
            return tokio::task::spawn_blocking(move || {
                guard.put(&dev, &file_name, &data).map_err(SyncError::from)
            })
            .await
            .map_err(|e| SyncError::Network(e.to_string()))?;
        }
        match self.provider().as_str() {
            PROVIDER_WEBDAV => self.webdav_put(device_id, name, data).await,
            PROVIDER_GDRIVE => self.gdrive_put(&format!("{device_id}__{name}"), data).await,
            PROVIDER_ONEDRIVE => self.onedrive_put(device_id, name, data).await,
            PROVIDER_DROPBOX => self.dropbox_put(device_id, name, data).await,
            other => Err(SyncError::Network(format!("provedor desconhecido: {other}"))),
        }
    }

    pub async fn get(&self, device_id: &str, name: &str) -> Result<Vec<u8>, SyncError> {
        if let Some(ref g) = self.guard {
            let guard = Arc::clone(g);
            let dev = device_id.to_string();
            let file_name = name.to_string();
            return tokio::task::spawn_blocking(move || {
                guard.get(&dev, &file_name).map_err(SyncError::from)
            })
            .await
            .map_err(|e| SyncError::Network(e.to_string()))?;
        }
        match self.provider().as_str() {
            PROVIDER_WEBDAV => self.webdav_get(device_id, name).await,
            PROVIDER_GDRIVE => self.gdrive_get(&format!("{device_id}__{name}")).await,
            PROVIDER_ONEDRIVE => self.onedrive_get(device_id, name).await,
            PROVIDER_DROPBOX => self.dropbox_get(device_id, name).await,
            other => Err(SyncError::Network(format!("provedor desconhecido: {other}"))),
        }
    }

    // ───────────────────────────── WebDAV ─────────────────────────────

    fn webdav_url(&self, segments: &[&str]) -> String {
        let base = self.account.lock().webdav_url.trim_end_matches('/').to_string();
        let mut url = base;
        for s in segments {
            url.push('/');
            url.push_str(&percent_encode(s));
        }
        url
    }

    fn webdav_auth(&self) -> String {
        let a = self.account.lock();
        format!(
            "Basic {}",
            base64_encode(format!("{}:{}", a.username, a.password).as_bytes())
        )
    }

    async fn webdav_mkcol(&self, url: &str) -> Result<(), SyncError> {
        let resp = send(HttpRequest::new("MKCOL", url).header("Authorization", self.webdav_auth()))
            .await?;
        match resp.status {
            // 405: já existe. Alguns servidores respondem 301/200 para coleção existente.
            200 | 201 | 204 | 301 | 405 => Ok(()),
            401 | 403 => Err(status_error("MKCOL", &resp)),
            409 => Err(SyncError::Network(
                "A pasta pai não existe no servidor WebDAV (confira a URL).".into(),
            )),
            s if (200..300).contains(&s) => Ok(()),
            _ => Err(status_error("MKCOL", &resp)),
        }
    }

    async fn webdav_list(&self, device_id: &str) -> Result<ListOutcome, SyncError> {
        let url = format!("{}/", self.webdav_url(&[ROOT_DIR, device_id]));
        let body = br#"<?xml version="1.0" encoding="utf-8"?><d:propfind xmlns:d="DAV:"><d:prop><d:getcontentlength/></d:prop></d:propfind>"#;
        let resp = send(
            HttpRequest::new("PROPFIND", url)
                .header("Authorization", self.webdav_auth())
                .header("Depth", "1")
                .header("Content-Type", "application/xml")
                .body(body.to_vec()),
        )
        .await?;
        match resp.status {
            404 => Ok(ListOutcome::default()),
            200 | 207 => Ok(ListOutcome {
                exists: true,
                names: batch_names_from_propfind(&resp.text()),
            }),
            _ => Err(status_error("PROPFIND", &resp)),
        }
    }

    async fn webdav_put(&self, device_id: &str, name: &str, data: Vec<u8>) -> Result<(), SyncError> {
        let auth = self.webdav_auth();
        for attempt in 0..2 {
            let sent = send(
                HttpRequest::new("PUT", self.webdav_url(&[ROOT_DIR, device_id, name]))
                    .header("Authorization", auth.clone())
                    .header("Content-Type", "application/octet-stream")
                    .body(data.clone()),
            )
            .await;
            let resp = match sent {
                Ok(r) => r,
                // Servidor que recusa o PUT (pasta ausente) sem ler o corpo e fecha a conexão: no
                // Windows o reset do TCP descarta o 409 e só sobra "connection reset" (os error
                // 10054). Trata como pasta ausente uma vez: recria e tenta de novo.
                Err(SyncError::Network(_)) if attempt == 0 => {
                    self.webdav_mkcol(&self.webdav_url(&[ROOT_DIR])).await?;
                    self.webdav_mkcol(&self.webdav_url(&[ROOT_DIR, device_id])).await?;
                    continue;
                }
                Err(e) => return Err(e),
            };
            match resp.status {
                200 | 201 | 204 => return Ok(()),
                // Pasta do aparelho (ou a raiz) apagada: recria e tenta de novo.
                404 | 409 if attempt == 0 => {
                    self.webdav_mkcol(&self.webdav_url(&[ROOT_DIR])).await?;
                    self.webdav_mkcol(&self.webdav_url(&[ROOT_DIR, device_id]))
                        .await?;
                }
                _ => return Err(status_error("PUT", &resp)),
            }
        }
        Err(SyncError::Network("PUT: falha ao recriar a pasta do aparelho".into()))
    }

    async fn webdav_get(&self, device_id: &str, name: &str) -> Result<Vec<u8>, SyncError> {
        let resp = send(
            HttpRequest::new("GET", self.webdav_url(&[ROOT_DIR, device_id, name]))
                .header("Authorization", self.webdav_auth()),
        )
        .await?;
        if resp.is_success() {
            Ok(resp.body)
        } else {
            Err(status_error("GET", &resp))
        }
    }

    // ───────────────────────────── OAuth (token) ─────────────────────────────

    /// `rejected`: token que o provedor acabou de recusar (401) apesar de parecer válido pelo relógio
    /// deste aparelho; não é reaproveitado.
    async fn bearer(&self, rejected: Option<&str>) -> Result<String, SyncError> {
        let (provider, refresh, expires, access) = {
            let a = self.account.lock();
            (
                a.provider.clone(),
                a.refresh_token.clone(),
                a.expires_at_utc,
                a.access_token.clone(),
            )
        };
        let now = crate::trusted_time::now_secs();
        if !access.is_empty()
            && rejected != Some(access.as_str())
            && (expires == 0 || expires - 60 > now)
        {
            return Ok(access);
        }
        if refresh.is_empty() {
            return Err(SyncError::Unauthorized(
                "Sessão da nuvem expirada: conecte a conta de novo.".into(),
            ));
        }
        let client = self
            .endpoints
            .client
            .clone()
            .or_else(|| {
                (!self.endpoints.disable_embedded_client)
                    .then(|| oauth_client_for(&provider))
                    .flatten()
            })
            .ok_or_else(|| {
                SyncError::ProviderUnavailable(provider_unavailable_message(&provider))
            })?;
        let mut pairs: Vec<(&str, &str)> = vec![
            ("grant_type", "refresh_token"),
            ("refresh_token", &refresh),
            ("client_id", &client.client_id),
        ];
        if !client.client_secret.is_empty() {
            pairs.push(("client_secret", &client.client_secret));
        }
        let token_url = if self.endpoints.token_url.is_empty() {
            token_endpoint(&provider).to_string()
        } else {
            self.endpoints.token_url.clone()
        };
        let resp = send(
            HttpRequest::new("POST", token_url)
                .header("Content-Type", "application/x-www-form-urlencoded")
                .body(form_encode(&pairs)),
        )
        .await?;
        if !resp.is_success() {
            // invalid_grant = token revogado pelo usuário no provedor.
            // 408/429 = falha passageira do provedor.
            return Err(if (400..500).contains(&resp.status) && !matches!(resp.status, 408 | 429) {
                SyncError::Unauthorized("Acesso à nuvem revogado: conecte a conta de novo.".into())
            } else {
                status_error("renovação do token", &resp)
            });
        }
        let v: serde_json::Value = serde_json::from_slice(&resp.body)
            .map_err(|e| SyncError::Serialization(e.to_string()))?;
        let token = v["access_token"].as_str().unwrap_or("").to_string();
        if token.is_empty() {
            return Err(SyncError::Unauthorized("Resposta de token sem access_token.".into()));
        }
        let expires_in = v["expires_in"].as_i64().unwrap_or(3600);
        let snapshot = {
            let mut a = self.account.lock();
            a.access_token = token.clone();
            a.expires_at_utc = now + expires_in;
            if let Some(r) = v["refresh_token"].as_str().filter(|r| !r.is_empty()) {
                a.refresh_token = r.to_string();
            }
            a.clone()
        };
        if let Some(ref hook) = self.save_hook {
            let _ = hook(&snapshot);
        } else if let Some(path) = &self.account_path {
            // A conta pode ter sido desconectada ou trocada durante a rodada: só grava por cima da mesma.
            let still_same = matches!(load_account(path), Ok(Some(disk))
                if disk.provider == provider && disk.refresh_token == refresh);
            if still_same {
                let _ = save_account(path, &snapshot);
            }
        }
        Ok(token)
    }

    /// Requisição autenticada que segue redirecionamentos (OneDrive responde 302 no download).
    async fn api(&self, req: HttpRequest) -> Result<HttpResponse, SyncError> {
        let token = self.bearer(None).await?;
        let mut resp = send(req.clone().header("Authorization", format!("Bearer {token}"))).await?;
        if resp.status == 401 && !self.account.lock().refresh_token.is_empty() {
            match self.bearer(Some(&token)).await {
                Ok(fresh) => {
                    resp = send(req.header("Authorization", format!("Bearer {fresh}"))).await?;
                }
                // Sem client ID para renovar: vale a recusa original.
                Err(SyncError::ProviderUnavailable(_)) => {}
                Err(e) => return Err(e),
            }
        }
        for _ in 0..3 {
            if !matches!(resp.status, 301 | 302 | 303 | 307 | 308) {
                break;
            }
            let Some(loc) = resp.header("location").map(str::to_string) else {
                break;
            };
            // O link pré-assinado do download não aceita (nem precisa de) o cabeçalho Authorization.
            let next = HttpRequest::new("GET", loc);
            resp = send(next).await?;
        }
        Ok(resp)
    }

    // ───────────────────────────── Google Drive ─────────────────────────────

    async fn gdrive_find(&self, name: &str) -> Result<Option<String>, SyncError> {
        let q = format!("name = '{}' and trashed = false", name.replace('\'', "\\'"));
        let url = format!(
            "{}/drive/v3/files?spaces=appDataFolder&pageSize=10&fields={}&q={}",
            self.endpoints.drive_api,
            percent_encode("files(id,name)"),
            percent_encode(&q)
        );
        let resp = self.api(HttpRequest::new("GET", url)).await?;
        if !resp.is_success() {
            return Err(status_error("Drive: buscar arquivo", &resp));
        }
        let v: serde_json::Value = serde_json::from_slice(&resp.body)
            .map_err(|e| SyncError::Serialization(e.to_string()))?;
        Ok(v["files"][0]["id"].as_str().map(str::to_string))
    }

    async fn gdrive_list(&self, prefix: &str) -> Result<ListOutcome, SyncError> {
        let mut names = Vec::new();
        let mut page: Option<String> = None;
        loop {
            // `name contains` no Drive casa por palavras (não por prefixo literal do nome): lista a
            // appDataFolder inteira (só arquivos do Chronos) e filtra o prefixo aqui.
            let q = "trashed = false";
            let mut url = format!(
                "{}/drive/v3/files?spaces=appDataFolder&pageSize=1000&fields={}&q={}",
                self.endpoints.drive_api,
                percent_encode("nextPageToken,files(name)"),
                percent_encode(q)
            );
            if let Some(p) = &page {
                url.push_str(&format!("&pageToken={}", percent_encode(p)));
            }
            let resp = self.api(HttpRequest::new("GET", url)).await?;
            if !resp.is_success() {
                return Err(status_error("Drive: listar", &resp));
            }
            let v: serde_json::Value = serde_json::from_slice(&resp.body)
                .map_err(|e| SyncError::Serialization(e.to_string()))?;
            for f in v["files"].as_array().into_iter().flatten() {
                if let Some(n) = f["name"].as_str().and_then(|n| n.strip_prefix(prefix)) {
                    if n.ends_with(BATCH_EXT) {
                        names.push(n.to_string());
                    }
                }
            }
            match v["nextPageToken"].as_str() {
                Some(t) if !t.is_empty() => page = Some(t.to_string()),
                _ => break,
            }
        }
        Ok(ListOutcome {
            exists: !names.is_empty(),
            names,
        })
    }

    async fn gdrive_put(&self, flat_name: &str, data: Vec<u8>) -> Result<(), SyncError> {
        let resp = if let Some(id) = self.gdrive_find(flat_name).await? {
            self.api(
                HttpRequest::new(
                    "PATCH",
                    format!(
                        "{}/upload/drive/v3/files/{id}?uploadType=media",
                        self.endpoints.drive_upload
                    ),
                )
                .header("Content-Type", "application/octet-stream")
                .body(data),
            )
            .await?
        } else {
            let boundary = "chronos-boundary-7d1f";
            let meta = json!({"name": flat_name, "parents": ["appDataFolder"]}).to_string();
            let mut body = format!(
                "--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{meta}\r\n--{boundary}\r\nContent-Type: application/octet-stream\r\n\r\n"
            )
            .into_bytes();
            body.extend_from_slice(&data);
            body.extend_from_slice(format!("\r\n--{boundary}--").as_bytes());
            self.api(
                HttpRequest::new(
                    "POST",
                    format!(
                        "{}/upload/drive/v3/files?uploadType=multipart",
                        self.endpoints.drive_upload
                    ),
                )
                .header("Content-Type", format!("multipart/related; boundary={boundary}"))
                .body(body),
            )
            .await?
        };
        if resp.is_success() {
            Ok(())
        } else {
            Err(status_error("Drive: enviar", &resp))
        }
    }

    async fn gdrive_get(&self, flat_name: &str) -> Result<Vec<u8>, SyncError> {
        let id = self
            .gdrive_find(flat_name)
            .await?
            .ok_or_else(|| SyncError::Network(format!("Drive: {flat_name} não encontrado")))?;
        let resp = self
            .api(HttpRequest::new(
                "GET",
                format!("{}/drive/v3/files/{id}?alt=media", self.endpoints.drive_api),
            ))
            .await?;
        if resp.is_success() {
            Ok(resp.body)
        } else {
            Err(status_error("Drive: baixar", &resp))
        }
    }

    // ───────────────────────────── OneDrive ─────────────────────────────

    async fn onedrive_list(&self, device_id: &str) -> Result<ListOutcome, SyncError> {
        let mut names = Vec::new();
        let mut url = format!(
            "{}:/{}:/children?$select=name&$top=1000",
            self.endpoints.graph_approot,
            percent_encode(device_id)
        );
        loop {
            let resp = self.api(HttpRequest::new("GET", url.clone())).await?;
            if resp.status == 404 {
                return Ok(ListOutcome::default());
            }
            if !resp.is_success() {
                return Err(status_error("OneDrive: listar", &resp));
            }
            let v: serde_json::Value = serde_json::from_slice(&resp.body)
                .map_err(|e| SyncError::Serialization(e.to_string()))?;
            for f in v["value"].as_array().into_iter().flatten() {
                if let Some(n) = f["name"].as_str().filter(|n| n.ends_with(BATCH_EXT)) {
                    names.push(n.to_string());
                }
            }
            match v["@odata.nextLink"].as_str() {
                Some(next) if !next.is_empty() => url = next.to_string(),
                _ => break,
            }
        }
        Ok(ListOutcome {
            exists: true,
            names,
        })
    }

    async fn onedrive_put(&self, device_id: &str, name: &str, data: Vec<u8>) -> Result<(), SyncError> {
        let resp = self
            .api(
                HttpRequest::new(
                    "PUT",
                    format!(
                        "{}:/{}/{}:/content",
                        self.endpoints.graph_approot,
                        percent_encode(device_id),
                        percent_encode(name)
                    ),
                )
                .header("Content-Type", "application/octet-stream")
                .body(data),
            )
            .await?;
        if resp.is_success() {
            Ok(())
        } else {
            Err(status_error("OneDrive: enviar", &resp))
        }
    }

    async fn onedrive_get(&self, device_id: &str, name: &str) -> Result<Vec<u8>, SyncError> {
        let resp = self
            .api(HttpRequest::new(
                "GET",
                format!(
                    "{}:/{}/{}:/content",
                    self.endpoints.graph_approot,
                    percent_encode(device_id),
                    percent_encode(name)
                ),
            ))
            .await?;
        if resp.is_success() {
            Ok(resp.body)
        } else {
            Err(status_error("OneDrive: baixar", &resp))
        }
    }

    // ───────────────────────────── Dropbox ─────────────────────────────

    async fn dropbox_rpc(
        &self,
        endpoint: &str,
        body: serde_json::Value,
    ) -> Result<HttpResponse, SyncError> {
        self.api(
            HttpRequest::new("POST", format!("{}/2/{endpoint}", self.endpoints.dropbox_api))
                .header("Content-Type", "application/json")
                .body(body.to_string().into_bytes()),
        )
        .await
    }

    async fn dropbox_list(&self, device_id: &str) -> Result<ListOutcome, SyncError> {
        let mut names = Vec::new();
        let mut resp = self
            .dropbox_rpc(
                "files/list_folder",
                json!({"path": format!("/{device_id}"), "limit": 2000}),
            )
            .await?;
        loop {
            if resp.status == 409 {
                // path/not_found: pasta ainda não existe.
                return Ok(ListOutcome::default());
            }
            if !resp.is_success() {
                return Err(status_error("Dropbox: listar", &resp));
            }
            let v: serde_json::Value = serde_json::from_slice(&resp.body)
                .map_err(|e| SyncError::Serialization(e.to_string()))?;
            for e in v["entries"].as_array().into_iter().flatten() {
                if let Some(n) = e["name"].as_str().filter(|n| n.ends_with(BATCH_EXT)) {
                    names.push(n.to_string());
                }
            }
            if v["has_more"].as_bool().unwrap_or(false) {
                let cursor = v["cursor"].as_str().unwrap_or("").to_string();
                resp = self
                    .dropbox_rpc("files/list_folder/continue", json!({"cursor": cursor}))
                    .await?;
            } else {
                break;
            }
        }
        Ok(ListOutcome {
            exists: true,
            names,
        })
    }

    async fn dropbox_put(&self, device_id: &str, name: &str, data: Vec<u8>) -> Result<(), SyncError> {
        let arg = json!({"path": format!("/{device_id}/{name}"), "mode": "overwrite", "mute": true});
        let resp = self
            .api(
                HttpRequest::new(
                    "POST",
                    format!("{}/2/files/upload", self.endpoints.dropbox_content),
                )
                .header("Dropbox-API-Arg", arg.to_string())
                .header("Content-Type", "application/octet-stream")
                .body(data),
            )
            .await?;
        if resp.is_success() {
            Ok(())
        } else {
            Err(status_error("Dropbox: enviar", &resp))
        }
    }

    async fn dropbox_get(&self, device_id: &str, name: &str) -> Result<Vec<u8>, SyncError> {
        let arg = json!({"path": format!("/{device_id}/{name}")});
        let resp = self
            .api(
                HttpRequest::new(
                    "POST",
                    format!("{}/2/files/download", self.endpoints.dropbox_content),
                )
                .header("Dropbox-API-Arg", arg.to_string()),
            )
            .await?;
        if resp.is_success() {
            Ok(resp.body)
        } else {
            Err(status_error("Dropbox: baixar", &resp))
        }
    }
}

/// Extrai os nomes `*.chronos` (último segmento de cada `<href>`) de uma resposta PROPFIND.
pub fn batch_names_from_propfind(xml: &str) -> Vec<String> {
    let lower = xml.to_ascii_lowercase();
    let mut names = Vec::new();
    let mut from = 0usize;
    while let Some(rel) = lower[from..].find("href>") {
        let end_tag = from + rel + "href>".len();
        // Confere que é uma abertura (`<href>` / `<d:href>`), não o fechamento `</d:href>`.
        let open_ok = lower[..from + rel]
            .rsplit('<')
            .next()
            .is_some_and(|prefix| !prefix.starts_with('/') && !prefix.contains('>'));
        let close = lower[end_tag..].find('<').map(|i| end_tag + i).unwrap_or(lower.len());
        if open_ok {
            let href = xml[end_tag..close].trim();
            let decoded = percent_decode(href);
            if !decoded.ends_with('/') {
                if let Some(last) = decoded.rsplit('/').next() {
                    if last.ends_with(BATCH_EXT) {
                        names.push(last.to_string());
                    }
                }
            }
        }
        from = close.max(end_tag);
    }
    names.sort();
    names.dedup();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn propfind_parser_handles_namespaces_encoding_and_dirs() {
        let xml = r#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:">
 <d:response><d:href>/dav/Chronos/DEV-A/</d:href></d:response>
 <d:response><d:href>/dav/Chronos/DEV-A/1-4.chronos</d:href></d:response>
 <D:response><D:href>http://h/dav/Chronos/DEV-A/5-9.chronos</D:href></D:response>
 <response><href>/dav/Chronos/DEV-A/notas%20x.txt</href></response>
 <response><href>/dav/Chronos/DEV-A/10-12.chronos</href></response>
</d:multistatus>"#;
        assert_eq!(
            batch_names_from_propfind(xml),
            vec!["1-4.chronos", "10-12.chronos", "5-9.chronos"]
        );
    }
}
