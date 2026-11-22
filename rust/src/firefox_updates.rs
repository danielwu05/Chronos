//! Firefox extension updates through the app (like Chromium's local update.xml).
//!
//! Firefox only updates a signed add-on through the manifest `update_url`, which must be
//! HTTPS. The daemon serves it on https://127.0.0.1:4547 with a certificate issued by the
//! Chronos CA (Firefox trusts it through the guard's `Certificates` policy):
//!   /extension/firefox-updates.json   update manifest (version + link)
//!   /extension/chronos.xpi            the Mozilla-signed XPI
//! Only signed XPIs are offered (unsigned ones cannot be installed by Firefox release).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;

pub const FIREFOX_ADDON_ID: &str = "chronos-focus@chronos.local";
pub const UPDATE_PORT: u16 = 4547;
const IO_TIMEOUT: Duration = Duration::from_secs(10);

fn default_signed_xpi_candidates() -> Vec<PathBuf> {
    let data = crate::profile::data_dir();
    vec![
        data.join("chronos-signed.xpi"),
        data.join("guard/build/chronos.xpi"),
        PathBuf::from("/usr/local/share/chronos/chronos.xpi"),
    ]
}

/// Picks the highest-versioned Mozilla-signed XPI whose `manifest.json` version is readable.
/// Both the update manifest and the `/extension/chronos.xpi` download route derive from this
/// function so the announced version always matches the signed XPI actually served.
fn signed_xpi_from(candidates: &[PathBuf]) -> Option<(PathBuf, String)> {
    candidates
        .iter()
        .filter(|p| p.is_file() && xpi_is_signed(p))
        .filter_map(|p| xpi_manifest_version(p).map(|v| (p.clone(), v)))
        .max_by_key(|(_, v)| crate::local_api::version_sort_key_pub(v))
}

pub fn xpi_is_signed(path: &std::path::Path) -> bool {
    std::fs::read(path)
        .map(|b| b.windows(20).any(|w| w == b"META-INF/mozilla.rsa"))
        .unwrap_or(false)
}

pub fn xpi_manifest_version(path: &std::path::Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let manifest = crate::local_api::read_zip_entry_pub(&bytes, "manifest.json")?;
    let parsed: serde_json::Value = serde_json::from_slice(&manifest).ok()?;
    parsed.get("version")?.as_str().map(str::to_string)
}

/// Version of the signed XPI the app can deliver to Firefox (None = nothing to offer).
pub fn latest_firefox_version() -> Option<String> {
    signed_xpi_from(&default_signed_xpi_candidates()).map(|(_, v)| v)
}

pub fn update_manifest_json_for(candidates: &[PathBuf]) -> serde_json::Value {
    update_manifest_json_with_port(candidates, UPDATE_PORT)
}

fn update_manifest_json_with_port(candidates: &[PathBuf], port: u16) -> serde_json::Value {
    let updates: Vec<serde_json::Value> = signed_xpi_from(candidates)
        .map(|(_, v)| {
            vec![serde_json::json!({
                "version": v,
                "update_link": format!("https://127.0.0.1:{port}/extension/chronos.xpi"),
            })]
        })
        .unwrap_or_default();
    serde_json::json!({ "addons": { FIREFOX_ADDON_ID: { "updates": updates } } })
}

pub fn update_manifest_json() -> serde_json::Value {
    update_manifest_json_for(&default_signed_xpi_candidates())
}

pub async fn run_firefox_update_server(ca_dir: PathBuf) -> Result<(), String> {
    let ca = crate::proxy::CertAuthority::load_or_create(&ca_dir)?;
    let tls = ca.server_config_for_host("127.0.0.1")?;
    let acceptor = tokio_rustls::TlsAcceptor::from(tls);
    let bind = format!("127.0.0.1:{UPDATE_PORT}");
    let listener = TcpListener::bind(&bind)
        .await
        .map_err(|e| format!("Failed binding Firefox update server on {bind}: {e}"))?;
    let candidates: Arc<[PathBuf]> = Arc::from(default_signed_xpi_candidates());
    serve_firefox_update_listener(listener, acceptor, candidates, UPDATE_PORT).await;
    Ok(())
}

async fn serve_firefox_update_listener(
    listener: TcpListener,
    acceptor: tokio_rustls::TlsAcceptor,
    candidates: Arc<[PathBuf]>,
    advertised_port: u16,
) {
    loop {
        let Ok((tcp, _)) = listener.accept().await else {
            continue;
        };
        let acceptor = acceptor.clone();
        let candidates = Arc::clone(&candidates);
        tokio::spawn(async move {
            let Ok(Ok(mut stream)) = tokio::time::timeout(IO_TIMEOUT, acceptor.accept(tcp)).await else {
                return;
            };
            let Ok(Ok(Some(req))) =
                tokio::time::timeout(IO_TIMEOUT, crate::proxy::read_http_head(&mut stream)).await
            else {
                return;
            };
            let path = req.target_or_reason.split('?').next().unwrap_or("").to_string();
            eprintln!("chronos firefox update: GET {}", req.target_or_reason);
            let _ = match path.as_str() {
                "/extension/firefox-updates.json" => {
                    let body = update_manifest_json_with_port(&candidates, advertised_port).to_string();
                    crate::proxy::send_simple_response(
                        &mut stream,
                        "200 OK",
                        "application/json",
                        &[],
                        body.as_bytes(),
                    )
                    .await
                }
                "/extension/chronos.xpi" => match signed_xpi_from(&candidates).and_then(|(p, _)| std::fs::read(p).ok()) {
                    Some(bytes) => {
                        crate::proxy::send_simple_response(
                            &mut stream,
                            "200 OK",
                            "application/x-xpinstall",
                            &[],
                            &bytes,
                        )
                        .await
                    }
                    None => {
                        crate::proxy::send_simple_response(
                            &mut stream,
                            "404 Not Found",
                            "text/plain",
                            &[],
                            b"no signed xpi",
                        )
                        .await
                    }
                },
                _ => {
                    crate::proxy::send_simple_response(&mut stream, "404 Not Found", "text/plain", &[], b"")
                        .await
                }
            };
            let _ = stream.shutdown().await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tokio::io::AsyncReadExt;

    fn make_test_xpi(path: &std::path::Path, version: &str, signed: bool, use_data_descriptor: bool) {
        let manifest = serde_json::json!({
            "manifest_version": 2,
            "name": "Chronos Test",
            "version": version,
            "browser_specific_settings": {
                "gecko": {
                    "id": FIREFOX_ADDON_ID,
                    "update_url": "https://127.0.0.1:4547/extension/firefox-updates.json"
                }
            }
        })
        .to_string();

        let mut entries: Vec<(&str, Vec<u8>)> = vec![("manifest.json", manifest.into_bytes())];
        if signed {
            entries.push(("META-INF/mozilla.rsa", b"PKCS7_SIGNED_STUB".to_vec()));
        }

        let mut out = Vec::new();
        let mut cd = Vec::new();
        for (name, data) in &entries {
            let offset = out.len() as u32;
            let flags: u16 = if use_data_descriptor { 0x08 } else { 0x00 };
            let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
            enc.write_all(data).unwrap();
            let comp = enc.finish().unwrap();
            let comp_len = comp.len() as u32;
            let uncomp_len = data.len() as u32;

            // Local file header
            out.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04]);
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&flags.to_le_bytes());
            out.extend_from_slice(&8u16.to_le_bytes()); // deflate
            out.extend_from_slice(&0u32.to_le_bytes()); // time/date
            out.extend_from_slice(&0u32.to_le_bytes()); // crc
            if use_data_descriptor {
                out.extend_from_slice(&0u32.to_le_bytes());
                out.extend_from_slice(&0u32.to_le_bytes());
            } else {
                out.extend_from_slice(&comp_len.to_le_bytes());
                out.extend_from_slice(&uncomp_len.to_le_bytes());
            }
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&comp);
            if use_data_descriptor {
                out.extend_from_slice(&[0x50, 0x4b, 0x07, 0x08]);
                out.extend_from_slice(&0u32.to_le_bytes());
                out.extend_from_slice(&comp_len.to_le_bytes());
                out.extend_from_slice(&uncomp_len.to_le_bytes());
            }

            // Central directory header
            cd.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02]);
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&flags.to_le_bytes());
            cd.extend_from_slice(&8u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&comp_len.to_le_bytes());
            cd.extend_from_slice(&uncomp_len.to_le_bytes());
            cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&offset.to_le_bytes());
            cd.extend_from_slice(name.as_bytes());
        }
        let cd_offset = out.len() as u32;
        let cd_size = cd.len() as u32;
        out.extend_from_slice(&cd);
        // EOCD
        out.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        std::fs::write(path, out).unwrap();
    }

    #[test]
    fn manifest_has_addon_and_no_unsigned_updates() {
        let m = update_manifest_json();
        assert!(m["addons"][FIREFOX_ADDON_ID]["updates"].is_array());
        let tmp = std::env::temp_dir().join(format!("chronos_unsigned_{}.xpi", std::process::id()));
        std::fs::write(&tmp, b"PK\x03\x04 not signed").unwrap();
        assert!(!xpi_is_signed(&tmp));
        let _ = std::fs::remove_file(tmp);
        // A real signed XPI on this machine (if any) exposes its version.
        let dev = crate::profile::data_dir().join("chronos-signed.xpi");
        if dev.is_file() {
            assert!(xpi_manifest_version(&dev).is_some(), "version readable from signed XPI (data descriptors)");
        }
    }

    #[test]
    fn manifest_ignores_newer_unsigned_and_matches_served_signed_xpi_over_tls() {
        let dir = std::env::temp_dir().join(format!("chronos_ff_srv_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let old_signed = dir.join("old_signed.xpi");
        let new_signed = dir.join("new_signed.xpi");
        let newer_unsigned = dir.join("newer_unsigned.xpi");
        make_test_xpi(&old_signed, "1.1.142.29919989", true, true);
        make_test_xpi(&new_signed, "1.1.147.1", true, true);
        make_test_xpi(&newer_unsigned, "1.1.148", false, false);

        // Even with a newer unsigned XPI (e.g. reload with CHRONOS_SKIP_FIREFOX_SIGN=1),
        // update manifest only announces the newest signed XPI.
        let candidates = vec![old_signed.clone(), new_signed.clone(), newer_unsigned.clone()];
        let manifest = update_manifest_json_for(&candidates);
        let updates = manifest["addons"][FIREFOX_ADDON_ID]["updates"].as_array().unwrap();
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0]["version"], "1.1.147.1");
        assert_eq!(
            updates[0]["update_link"],
            format!("https://127.0.0.1:{UPDATE_PORT}/extension/chronos.xpi")
        );

        // Only unsigned XPIs -> empty updates list.
        let unsigned_only = update_manifest_json_for(&[newer_unsigned]);
        assert!(unsigned_only["addons"][FIREFOX_ADDON_ID]["updates"]
            .as_array()
            .unwrap()
            .is_empty());

        // End-to-end TLS server check: responds fast and announced version == served XPI version.
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let ca_dir = dir.join("ca");
            let ca = crate::proxy::CertAuthority::load_or_create(&ca_dir).unwrap();
            let tls_cfg = ca.server_config_for_host("127.0.0.1").unwrap();
            let acceptor = tokio_rustls::TlsAcceptor::from(tls_cfg);
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();

            let srv = tokio::spawn(serve_firefox_update_listener(
                listener,
                acceptor,
                Arc::from(candidates),
                port,
            ));

            let ca_pem = std::fs::read(ca_dir.join("chronos-proxy-ca.crt")).unwrap();
            let mut roots = rustls::RootCertStore::empty();
            let mut cur = std::io::Cursor::new(&ca_pem);
            use rustls_pki_types::pem::PemObject;
            for c in rustls_pki_types::CertificateDer::pem_reader_iter(&mut cur).filter_map(Result::ok) {
                roots.add(c).unwrap();
            }
            let client_cfg = rustls::ClientConfig::builder()
                .with_root_certificates(roots)
                .with_no_client_auth();
            let connector = tokio_rustls::TlsConnector::from(Arc::new(client_cfg));

            async fn https_get(
                connector: &tokio_rustls::TlsConnector,
                port: u16,
                path: &str,
            ) -> (String, Vec<u8>) {
                let tcp = tokio::time::timeout(
                    Duration::from_secs(2),
                    tokio::net::TcpStream::connect(("127.0.0.1", port)),
                )
                .await
                .unwrap()
                .unwrap();
                let sni = rustls_pki_types::ServerName::try_from("127.0.0.1").unwrap();
                let mut tls = tokio::time::timeout(Duration::from_secs(2), connector.connect(sni, tcp))
                    .await
                    .unwrap()
                    .unwrap();
                let req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
                tls.write_all(req.as_bytes()).await.unwrap();
                let mut raw = Vec::new();
                tokio::time::timeout(Duration::from_secs(2), tls.read_to_end(&mut raw))
                    .await
                    .unwrap()
                    .unwrap();
                let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
                let head = String::from_utf8_lossy(&raw[..split]).to_string();
                let body = raw[split + 4..].to_vec();
                (head, body)
            }

            let (m_head, m_body) = https_get(&connector, port, "/extension/firefox-updates.json").await;
            assert!(m_head.starts_with("HTTP/1.1 200 OK"), "{m_head}");
            let parsed: serde_json::Value = serde_json::from_slice(&m_body).unwrap();
            let entry = &parsed["addons"][FIREFOX_ADDON_ID]["updates"][0];
            let announced_ver = entry["version"].as_str().unwrap();
            let update_link = entry["update_link"].as_str().unwrap();
            assert_eq!(announced_ver, "1.1.147.1");
            assert_eq!(update_link, format!("https://127.0.0.1:{port}/extension/chronos.xpi"));

            let (x_head, x_body) = https_get(&connector, port, "/extension/chronos.xpi").await;
            assert!(x_head.starts_with("HTTP/1.1 200 OK"), "{x_head}");
            assert!(x_body.windows(20).any(|w| w == b"META-INF/mozilla.rsa"));
            let xpi_manifest = crate::local_api::read_zip_entry_pub(&x_body, "manifest.json").unwrap();
            let xpi_json: serde_json::Value = serde_json::from_slice(&xpi_manifest).unwrap();
            assert_eq!(xpi_json["version"].as_str(), Some(announced_ver));

            srv.abort();
        });

        let _ = std::fs::remove_dir_all(&dir);
    }
}
