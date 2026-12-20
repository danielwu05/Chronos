//! SELF-BLOCK: "o Chronos nunca pode ser bloqueado por ele mesmo".
//!
//! Lista única (e só aqui) do que é "o próprio Chronos": executáveis, pacote Android, classes
//! de janela, endereços locais (portas do Chronos, `/blocked`, `breath.html`…) e páginas das
//! extensões. O motor, o detector, o proxy, o `/api/check` e o Dart (via `api::simple`)
//! consultam estas funções. Casamento EXATO (nunca por substring): `chronostimer`,
//! `chronosphere.exe` e `mychronos` continuam bloqueáveis.

/// Porta do servidor HTTPS de atualização da extensão Firefox (apenas perfil release).
pub const FIREFOX_UPDATE_PORT: u16 = 4547;

/// Portas locais efetivas do Chronos para o perfil/ambiente informados.
/// Inclui as portas ativas do perfil (`api_port`/`proxy_port`/`sync_port`, inclusive overrides
/// dinâmicos em dev/teste), as portas padrão dev/release do Chronos (para compatibilidade com
/// execuções lado a lado e testes `self_block`), e `4547` (updater Firefox) apenas no release.
pub fn chronos_ports_for(is_dev: bool, api_port: u16, proxy_port: u16, sync_port: u16) -> Vec<u16> {
    let mut ports = vec![
        api_port,
        proxy_port,
        sync_port,
        crate::profile::api_port_for(false),
        crate::profile::proxy_port_for(false),
        crate::profile::sync_port_for(false),
        crate::profile::api_port_for(true),
        crate::profile::proxy_port_for(true),
        crate::profile::sync_port_for(true),
    ];
    if !is_dev {
        ports.push(FIREFOX_UPDATE_PORT);
    }
    ports.sort_unstable();
    ports.dedup();
    ports
}

/// Portas locais do Chronos conforme o perfil ativo (`profile::api_port/proxy_port/sync_port`
/// + `4547` no release).
pub fn chronos_ports() -> Vec<u16> {
    chronos_ports_for(
        crate::profile::is_dev(),
        crate::profile::api_port(),
        crate::profile::proxy_port(),
        crate::profile::sync_port(),
    )
}

/// Nomes exatos (sem `.exe`) dos binários, pacotes e scripts reais do Chronos.
/// Nunca usa prefixo genérico (`chronos_`/`chronos-`): só os executáveis reais do build.
const EXACT_NAMES: &[&str] = &[
    "chronos",
    "chronos_app",
    "chronos-app",
    "chronos_app.dev",
    "chronos_proxy",
    "chronos-proxy",
    "chronos_vault",
    "chronos-vault",
    "chronos_guard_win",
    "chronos-guard",
    "chronos_guard",
    "chronos-launcher-env",
    "chronos-setup",
    "chronos_setup",
    "chronos_uninstall",
    "chronos-uninstall",
    "com.example.chronos_app",
    "com.example.chronos_app.dev",
    "io.github.danielwu05.chronos",
    "io.github.danielwu05.chronos.dev",
];

/// `Chronos-Setup-<versão>.exe` gerado pelo Inno Setup (`windows/installer/chronos.iss`).
fn is_versioned_chronos_setup(stem: &str) -> bool {
    let Some(ver) = stem.strip_prefix("chronos-setup-") else {
        return false;
    };
    !ver.is_empty()
        && ver.contains('.')
        && ver.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && !ver.starts_with('.')
        && !ver.ends_with('.')
        && !ver.contains("..")
}

/// Desinstalador do Inno Setup (`unins000.exe`) apenas dentro da pasta de instalação do Chronos.
fn is_chronos_uninstaller_path(raw: &str, stem: &str) -> bool {
    let Some(digits) = stem.strip_prefix("unins") else {
        return false;
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let norm = raw
        .trim()
        .trim_matches(['"', '\''])
        .replace('\\', "/")
        .to_ascii_lowercase();
    norm.contains("/chronos/unins")
}

/// Páginas do próprio Chronos (servidor local e extensões) que nenhuma regra pode tocar.
const EXTENSION_PAGES: &[&str] = &["breath.html", "classifier.html", "popup.html"];
const OWN_PAGE_FILES: &[&str] = &["breath.html", "classifier.html", "blocked.html", "popup.html"];

fn app_stem(raw: &str) -> String {
    let s = raw.trim().trim_matches(['"', '\'']).trim();
    if s.is_empty() || s.contains("://") {
        return String::new();
    }
    let lower = s.to_lowercase();
    let last = lower
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    // `chronos_app --flag` ou `%U`: só o primeiro token e só se o resto forem opções/placeholders.
    let mut tokens = last.split_whitespace();
    let first = tokens.next().unwrap_or("");
    let rest_are_flags = tokens.clone().all(|t| t.starts_with('-') || t.starts_with('%'));
    let name = if rest_are_flags { first } else { last.as_str() };
    let name = name.trim_matches(['"', '\'']);
    let name = name.strip_suffix(".exe").unwrap_or(name);
    name.to_string()
}

/// `true` quando `raw` (nome, executável, caminho, pacote Android) é um binário/app do Chronos.
pub fn is_chronos_app_target(raw: &str) -> bool {
    let stem = app_stem(raw);
    if stem.is_empty() {
        return false;
    }
    EXACT_NAMES.contains(&stem.as_str())
        || is_versioned_chronos_setup(&stem)
        || is_chronos_uninstaller_path(raw, &stem)
}

struct Parsed {
    scheme: String,
    host: String,
    port: Option<u16>,
    path: String,
}

fn parse_addr(raw: &str) -> Option<Parsed> {
    let s = raw.trim().trim_matches(['"', '\'']).trim().to_lowercase();
    if s.is_empty() {
        return None;
    }
    let (scheme, rest) = match s.split_once("://") {
        Some((sc, r)) => (sc.to_string(), r.to_string()),
        None => (String::new(), s.clone()),
    };
    let auth_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, path) = rest.split_at(auth_end);
    let authority = authority.rsplit_once('@').map(|(_, h)| h).unwrap_or(authority);
    let (host, port) = if let Some(stripped) = authority.strip_prefix('[') {
        let (h, tail) = stripped.split_once(']')?;
        (h.to_string(), tail.strip_prefix(':').and_then(|p| p.parse::<u16>().ok()))
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        match p.parse::<u16>() {
            Ok(port) => (h.to_string(), Some(port)),
            Err(_) => (authority.to_string(), None),
        }
    } else {
        (authority.to_string(), None)
    };
    let host = host.trim_end_matches('.').to_string();
    if host.is_empty() {
        return None;
    }
    Some(Parsed {
        scheme,
        host,
        port,
        path: path.split(['?', '#']).next().unwrap_or("").to_string(),
    })
}

fn is_loopback(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost" | "::1" | "0.0.0.0")
}

fn is_extension_scheme(scheme: &str) -> bool {
    matches!(scheme, "chrome-extension" | "moz-extension" | "edge-extension")
}

fn last_path_segment(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or("")
}

pub(crate) fn is_chronos_web_url_with_ports(raw: &str, ports: &[u16]) -> bool {
    let Some(p) = parse_addr(raw) else {
        return false;
    };
    if is_extension_scheme(&p.scheme) {
        return EXTENSION_PAGES.contains(&last_path_segment(&p.path));
    }
    is_loopback(&p.host) && p.port.is_some_and(|port| ports.contains(&port))
}

/// `true` quando `raw` é uma URL/aba que é página do próprio Chronos: loopback numa porta do
/// Chronos (`/`, `/blocked`, `/api/*`, `breath.html`…) ou página da extensão do Chronos.
/// Nenhuma regra, cota ou filtro pode bloquear, redirecionar ou cobrir estas páginas.
pub fn is_chronos_web_url(raw: &str) -> bool {
    is_chronos_web_url_with_ports(raw, &chronos_ports())
}

pub(crate) fn is_chronos_web_pattern_with_ports(raw: &str, ports: &[u16]) -> bool {
    let trimmed = raw.trim().trim_matches(['"', '\'']).trim().to_ascii_lowercase();
    if matches!(
        trimmed.as_str(),
        "/blocked" | "/blocked.html" | "blocked.html" | "breath.html" | "classifier.html" | "popup.html" | "/api" | "/api/"
    ) || trimmed.starts_with("/api/")
    {
        return true;
    }
    let Some(p) = parse_addr(raw) else {
        return false;
    };
    if is_extension_scheme(&p.scheme) {
        return true;
    }
    if is_loopback(&p.host) {
        return p.port.is_none_or(|port| ports.contains(&port));
    }
    // `breath.html` / `blocked.html` soltos (sem host de verdade).
    p.path.is_empty() && OWN_PAGE_FILES.contains(&p.host.as_str())
        || OWN_PAGE_FILES.contains(&last_path_segment(&p.path)) && is_loopback(&p.host)
}

/// `true` quando um ALVO de regra (site/palavra) mira o Chronos: loopback sem porta ou numa
/// porta do Chronos, endereço de extensão, ou a página `breath.html`/`classifier.html`/`blocked.html`.
pub fn is_chronos_web_pattern(raw: &str) -> bool {
    is_chronos_web_pattern_with_ports(raw, &chronos_ports())
}

/// Qualquer alvo (app, site, endereço) que seja o próprio Chronos.
pub fn is_chronos_target(raw: &str) -> bool {
    is_chronos_app_target(raw) || is_chronos_web_pattern(raw) || is_chronos_web_url(raw)
}

/// `true` quando a classe da janela pertence ao próprio Chronos.
pub fn is_chronos_window(class: &str, initial_class: &str) -> bool {
    is_chronos_app_target(class) || is_chronos_app_target(initial_class)
}

/// `true` quando o título da aba/janela corresponde a página interna do Chronos (`/blocked`, `breath.html`, etc.).
pub fn is_chronos_block_page_title(title: &str) -> bool {
    let mut base = title.trim().to_lowercase();
    for suffix in [
        " — mozilla firefox",
        " - mozilla firefox",
        " — firefox",
        " - google chrome",
        " - chromium",
        " - brave",
        " - microsoft edge",
        " - opera",
        " - vivaldi",
    ] {
        if let Some(stripped) = base.strip_suffix(suffix) {
            base = stripped.trim().to_string();
            break;
        }
    }
    base.ends_with("- chronos")
        || base.starts_with("chronos focus")
        || base == "chronos image classifier"
        || base == "aba segura - chronos"
}

fn json_targets_chronos(v: &serde_json::Value) -> bool {
    if let Some(apps) = v.get("apps").and_then(|x| x.as_array()) {
        for app in apps {
            if let Some(s) = app.as_str() {
                if is_chronos_target(s) {
                    return true;
                }
            } else {
                for key in ["name", "exec", "id"] {
                    if let Some(s) = app.get(key).and_then(|x| x.as_str()) {
                        if is_chronos_target(s) {
                            return true;
                        }
                    }
                }
            }
        }
    }
    for field in ["sites", "keywords", "launchers"] {
        if let Some(arr) = v.get(field).and_then(|x| x.as_array()) {
            for item in arr {
                if let Some(s) = item.as_str() {
                    if is_chronos_target(s) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// `true` se qualquer alvo desta regra (`APP`, `SITE`, `KEYWORD`, `GROUP`) mira o próprio Chronos.
pub fn rule_targets_chronos(entity_id: &str, target_type: &str, pattern: &str) -> bool {
    let trimmed = pattern.trim();
    if target_type.eq_ignore_ascii_case("GROUP") && trimmed.starts_with('{') {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) {
            if json_targets_chronos(&v) {
                return true;
            }
        }
    }
    if trimmed.is_empty() {
        return is_chronos_target(entity_id);
    }
    trimmed
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .any(is_chronos_target)
}

/// Remove de uma lista os itens que são o Chronos (o resto do grupo continua valendo).
pub fn without_chronos(items: Vec<String>) -> Vec<String> {
    items.into_iter().filter(|i| !is_chronos_target(i)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_names_of_chronos_are_recognised() {
        for t in [
            "chronos_app",
            "Chronos",
            "CHRONOS_APP.EXE",
            "/opt/chronos/chronos_app",
            "C:\\Program Files\\Chronos\\chronos_app.exe",
            "\"C:\\Program Files\\Chronos\\chronos_app.exe\" --minimized",
            "com.example.chronos_app",
            "com.example.chronos_app.dev",
            "chronos_proxy",
            "chronos_vault",
            "chronos_guard_win.exe",
            "chronos-guard",
            "chronos-launcher-env",
            "Chronos-Setup-1.3.0.exe",
            "chronos_uninstall.exe",
            "C:\\Program Files\\Chronos\\unins000.exe",
        ] {
            assert!(is_chronos_app_target(t), "{t} deveria ser o Chronos");
            assert!(is_chronos_target(t), "{t} deveria ser alvo do Chronos");
        }
    }

    #[test]
    fn lookalike_names_are_not_chronos() {
        for t in [
            "chronostimer",
            "chronosphere.exe",
            "mychronos",
            "Chronos Timer",
            "chronos-quest",
            "chronos_game.exe",
            "chronos-launcher-steam",
            "chronos-setup-quest.exe",
            "unins000.exe",
            "C:\\Games\\MyGame\\unins000.exe",
            "firefox",
            "",
            "   ",
            "com.example.chronos_app_other",
        ] {
            assert!(!is_chronos_app_target(t), "{t:?} não é o Chronos");
        }
    }

    #[test]
    fn local_addresses_of_chronos_are_recognised() {
        let api = crate::profile::api_port();
        let proxy = crate::profile::proxy_port();
        let sync = crate::profile::sync_port();
        for t in [
            "127.0.0.1".to_string(),
            "localhost".to_string(),
            format!("localhost:{api}"),
            format!("http://127.0.0.1:{api}/blocked"),
            format!("http://127.0.0.1:{api}/blocked.html?x=1"),
            format!("http://localhost:{proxy}/"),
            format!("https://127.0.0.1:{sync}/api/status"),
            "chrome-extension://abcdefghijklmnop".to_string(),
            "moz-extension://1234-5678/breath.html".to_string(),
        ] {
            assert!(is_chronos_web_pattern(&t), "{t} deveria ser alvo web do Chronos");
            assert!(is_chronos_target(&t));
        }
        for u in [
            format!("http://127.0.0.1:{api}/blocked"),
            format!("http://127.0.0.1:{api}/"),
            format!("http://localhost:{proxy}/anything"),
            format!("https://127.0.0.1:{sync}/api/status"),
            "chrome-extension://abcdef/breath.html".to_string(),
            "moz-extension://1234-5678/popup.html".to_string(),
            "chrome-extension://abcdef/classifier.html?x=1".to_string(),
        ] {
            assert!(is_chronos_web_url(&u), "{u} deveria ser página do Chronos");
        }
    }

    #[test]
    fn release_and_dev_ports_follow_profile_and_updater_is_release_only() {
        let rel = chronos_ports_for(false, 4545, 4546, 4548);
        assert!(rel.contains(&4545) && rel.contains(&4546) && rel.contains(&4548));
        assert!(rel.contains(&FIREFOX_UPDATE_PORT));
        assert!(is_chronos_web_url_with_ports("http://127.0.0.1:4545/blocked", &rel));
        assert!(is_chronos_web_url_with_ports("http://localhost:4546/", &rel));
        assert!(is_chronos_web_url_with_ports("https://127.0.0.1:4548/sync", &rel));
        assert!(is_chronos_web_url_with_ports("https://127.0.0.1:4547/extension/firefox-updates.json", &rel));
        assert!(is_chronos_web_pattern_with_ports("127.0.0.1:4547", &rel));

        let dev = chronos_ports_for(true, 5545, 5546, 5548);
        assert!(dev.contains(&5545) && dev.contains(&5546) && dev.contains(&5548));
        assert!(!dev.contains(&FIREFOX_UPDATE_PORT));
        assert!(is_chronos_web_url_with_ports("http://127.0.0.1:5545/blocked", &dev));
        assert!(is_chronos_web_url_with_ports("http://localhost:5546/", &dev));
        assert!(is_chronos_web_url_with_ports("https://127.0.0.1:5548/sync", &dev));
        assert!(!is_chronos_web_url_with_ports("https://127.0.0.1:4547/extension/firefox-updates.json", &dev));

        let dynamic = chronos_ports_for(true, 44641, 44642, 44643);
        assert!(is_chronos_web_url_with_ports("http://127.0.0.1:44641/blocked?entity=x", &dynamic));
        assert!(is_chronos_web_url_with_ports("http://localhost:44641/", &dynamic));
        assert!(!is_chronos_web_url_with_ports("http://127.0.0.1:3000/blocked", &dynamic));
    }

    #[test]
    fn other_local_servers_and_sites_are_not_chronos() {
        for t in [
            "http://localhost:3000/",
            "127.0.0.1:8080",
            "youtube.com",
            "example.com/blocked",
            "chronos.example.com",
            "https://www.google.com/search?q=127.0.0.1",
        ] {
            assert!(!is_chronos_web_pattern(t), "{t} não é alvo do Chronos");
            assert!(!is_chronos_web_url(t), "{t} não é página do Chronos");
        }
        assert!(!is_chronos_web_url("http://127.0.0.1/"));
        assert!(!is_chronos_web_url("chrome-extension://abcdef/options.html"));
    }

    #[test]
    fn without_chronos_keeps_the_rest_of_the_group() {
        let kept = without_chronos(vec![
            "chronos_app".to_string(),
            "firefox".to_string(),
            "127.0.0.1".to_string(),
            "reddit.com".to_string(),
        ]);
        assert_eq!(kept, vec!["firefox".to_string(), "reddit.com".to_string()]);
    }
}
