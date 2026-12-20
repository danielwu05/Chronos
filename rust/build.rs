//! Embeds the OAuth client IDs for the cloud sync providers (S3) at build time.
//!
//! Source (first that exists): env `CHRONOS_CLOUD_CLIENTS` (the JSON itself) or `rust/cloud_clients.json`
//! (git-ignored; see `cloud_clients.example.json`). Without either, an empty `{}` is embedded and the
//! OAuth providers show up disabled in the app (WebDAV keeps working).

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=cloud_clients.json");
    println!("cargo:rerun-if-env-changed=CHRONOS_CLOUD_CLIENTS");
    println!("cargo:rerun-if-env-changed=CHRONOS_VERSION");
    println!("cargo:rerun-if-changed=../pubspec.yaml");

    // VERSION-COMPAT: versão do app (CHRONOS_VERSION do CI, ou fallback para pubspec.yaml) para anunciar ao grupo.
    let app_version = std::env::var("CHRONOS_VERSION")
        .ok()
        .map(|v| v.trim().trim_start_matches('v').to_string())
        .filter(|v| !v.is_empty())
        .or_else(|| {
            std::fs::read_to_string("../pubspec.yaml")
                .ok()
                .and_then(|y| {
                    y.lines().find_map(|l| {
                        l.strip_prefix("version:")
                            .map(|v| v.trim().split('+').next().unwrap_or("").to_string())
                    })
                })
                .filter(|v| !v.is_empty())
        })
        .unwrap_or_else(|| "0.0.0".to_string());
    println!("cargo:rustc-env=CHRONOS_APP_VERSION={app_version}");

    let json = std::env::var("CHRONOS_CLOUD_CLIENTS")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| std::fs::read_to_string("cloud_clients.json").ok())
        .unwrap_or_else(|| "{}".to_string());
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("cloud_clients.json");
    std::fs::write(out, json).expect("write cloud_clients.json");
}
