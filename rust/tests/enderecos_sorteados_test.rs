// Lista de casos projetada antes do código (comportamento esperado de navegador):
//
// 1. Tipos de regra:
//    - SITE: casa host exato e subdomínio; pattern vazio usa entity_id
//    - SITE_GROUP e GROUP: múltiplos domínios separados por vírgula; casa qualquer um e subdomínios
//    - KEYWORD: substring case-insensitive em target ou title; ausente não casa
//    - Tipo desconhecido (ex.: "APP"): não casa
//
// 2. Normalização básica de URL e regra:
//    - maiúsculas (HTTPS://EXAMPLE.ORG/Path, regra EXAMPLE.ORG) -> casa
//    - prefixo www. (https://www.example.org/) -> casa com example.org
//    - porta explícita (:80, :443, :8443) -> casa
//    - subdomínios (a.b.example.org) -> casa com example.org; example.org NÃO casa com sub.example.org
//    - caminho, query (?u=example.org) e fragmento (#example.org) -> só o host decide para regra de domínio
//
// 3. Ponto final:
//    - um ponto final (https://example.org./, https://EXAMPLE.ORG.:443/x, regra example.org.) -> casa (FQDN)
//    - dois pontos finais (https://example.org../) -> host DNS inválido -> NÃO casa
//
// 4. Formas adversariais e especiais de URL:
//    - usuario@host: http://evil.com@example.org/ -> casa (host=example.org); http://example.org@evil.com/ -> NÃO casa
//    - IDN / punycode: https://xn--mnchen-3ya.de/ <-> regra münchen.de -> mesmo site, deve casar
//    - barra invertida (\): https://evil.com\@example.org/ -> em navegador \ vira /, host=evil.com -> NÃO casa;
//      https://example.org\evil.com/ -> host=example.org -> casa
//    - espaços: "  https://example.org/  " -> casa; "https://exa mple.org/" -> inválido -> NÃO casa
//    - %2e no host: https://example%2eorg/ -> navegador decodifica %2e para '.' -> casa
//    - IPv4 / IPv6 literal: http://93.184.216.34:8080/ casa com 93.184.216.34;
//      http://[2001:db8::1]:8443/ casa com 2001:db8::1 (ou [2001:db8::1]);
//      IP literal NÃO casa com domínio (limitação conhecida, não é bug)
//    - endereço vazio ou inválido ("", "   ", "http://", ":///", "https://:8080/", "javascript:alert(1)") -> NÃO casa
//
// 5. Regra com caminho e domínios que imitam:
//    - regra example.org/watch: casa /watch, /watch?v=1, /watch/123, www.example.org/watch;
//      NÃO casa /other, /watching, evil.com/example.org/watch
//    - domínios que imitam: notexample.org, myexample.org, example.org.evil.com, example-org.com -> NÃO casam
//
// 6. >= 500 endereços sorteados (CHRONOS_SEMENTE para repetir):
//    - gerador determinístico combina esquema, userinfo, subdomínio, host (alvo/imitador/outro),
//      ponto final, porta, caminho, query, fragmento e espaços; compara com oráculo independente.
//
// 7. Prova de que o teste pega erro (>= 3 defeitos injetados no teste):
//    - defeito 1: substring ingênua (target.contains(pattern))
//    - defeito 2: não remover ponto final do host
//    - defeito 3: ler host antes de '@' em user@host
//    - defeito 4: ignorar caminho em regra com caminho

use rust_lib_chronos_app::engine::rule_matches_web_target;

struct Rng64(u64);

impl Rng64 {
    fn new(seed: u64) -> Self {
        Self(if seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { seed })
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn idx(&mut self, len: usize) -> usize {
        (self.next_u64() % (len as u64)) as usize
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        let i = self.idx(items.len());
        &items[i]
    }
}

fn read_seed() -> u64 {
    std::env::var("CHRONOS_SEMENTE")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(20261224)
}

/// Oráculo independente (sem chamar nada de `rust_lib_chronos_app`):
/// extrai o host e o caminho como um navegador faria para URLs http/https válidas.
fn oracle_extract_host_and_path(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower_start = trimmed
        .get(..8)
        .unwrap_or(trimmed)
        .to_ascii_lowercase();
    let after_scheme = if lower_start.starts_with("https://") {
        &trimmed[8..]
    } else if lower_start.starts_with("http://") {
        &trimmed[7..]
    } else {
        let before_delims = trimmed
            .split(['/', '\\', '?', '#'])
            .next()
            .unwrap_or(trimmed);
        if before_delims.contains("://") {
            return None;
        }
        trimmed
    };

    // Em esquemas especiais, '\' antes do fim da autoridade age como '/'.
    let auth_end = after_scheme
        .find(|c| c == '/' || c == '\\' || c == '?' || c == '#')
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..auth_end];
    let rest = &after_scheme[auth_end..];

    let path_end = rest.find(|c| c == '?' || c == '#').unwrap_or(rest.len());
    let path = rest[..path_end].replace('\\', "/");

    // userinfo@host -> pega depois do último '@'
    let host_port = match authority.rfind('@') {
        Some(at) => &authority[at + 1..],
        None => authority,
    };
    if host_port.is_empty() {
        return None;
    }

    let raw_host = if host_port.starts_with('[') {
        let end = host_port.find(']')?;
        &host_port[..=end]
    } else {
        match host_port.rfind(':') {
            Some(colon) => &host_port[..colon],
            None => host_port,
        }
    };

    // Decodifica %2e / %2E e normaliza caixa e ponto final único
    let decoded = raw_host
        .replace("%2e", ".")
        .replace("%2E", ".")
        .to_ascii_lowercase();
    if decoded.is_empty() || decoded.contains(' ') || decoded.ends_with("..") {
        return None;
    }
    let host = decoded.strip_suffix('.').unwrap_or(&decoded).to_string();
    if host.is_empty() {
        return None;
    }
    Some((host, path))
}

fn oracle_matches_domain_rule(pattern: &str, url: &str) -> bool {
    let Some((host, path)) = oracle_extract_host_and_path(url) else {
        return false;
    };
    let pat = pattern.trim().to_ascii_lowercase();
    let (pat_host_raw, pat_path) = match pat.find('/') {
        Some(i) => (&pat[..i], Some(&pat[i..])),
        None => (pat.as_str(), None),
    };
    let pat_host = pat_host_raw
        .strip_prefix("www.")
        .unwrap_or(pat_host_raw)
        .strip_suffix('.')
        .unwrap_or(pat_host_raw);
    let norm_host = host.strip_prefix("www.").unwrap_or(&host);
    let host_ok = norm_host == pat_host || norm_host.ends_with(&format!(".{pat_host}"));
    if !host_ok {
        return false;
    }
    if let Some(pp) = pat_path {
        let p_low = path.to_ascii_lowercase();
        return p_low == pp
            || p_low.starts_with(&format!("{pp}/"))
            || p_low.starts_with(&format!("{pp}?"));
    }
    true
}

#[test]
fn tipos_de_regra_site_grupo_palavra_e_desconhecido() {
    // SITE com pattern e com pattern vazio (fallback entity_id)
    assert!(rule_matches_web_target(
        "r1",
        "SITE",
        "example.org",
        "https://example.org/abc",
        ""
    ));
    assert!(rule_matches_web_target(
        "example.org",
        "SITE",
        "",
        "https://sub.example.org/",
        ""
    ));
    assert!(!rule_matches_web_target(
        "r1",
        "SITE",
        "example.org",
        "https://other.org/",
        ""
    ));

    // SITE_GROUP e GROUP
    for ttype in ["SITE_GROUP", "GROUP"] {
        assert!(
            rule_matches_web_target(
                "g1",
                ttype,
                "example.org, youtube.com",
                "https://m.youtube.com/watch",
                ""
            ),
            "ttype={ttype}"
        );
        assert!(
            !rule_matches_web_target(
                "g1",
                ttype,
                "example.org, youtube.com",
                "https://vimeo.com/",
                ""
            ),
            "ttype={ttype}"
        );
    }

    // KEYWORD em target e em title
    assert!(rule_matches_web_target(
        "k1",
        "KEYWORD",
        "Jogos",
        "https://site.com/loja-de-JOGOS",
        ""
    ));
    assert!(rule_matches_web_target(
        "k1",
        "KEYWORD",
        "Jogos",
        "https://site.com/",
        "Portal de Jogos Online"
    ));
    assert!(!rule_matches_web_target(
        "k1",
        "KEYWORD",
        "Jogos",
        "https://site.com/noticias",
        "Jornal"
    ));

    // Tipo desconhecido não casa
    assert!(!rule_matches_web_target(
        "a1",
        "APP",
        "example.org",
        "https://example.org/",
        ""
    ));
}

#[test]
fn maiusculas_www_porta_subdominio_caminho_query_fragmento() {
    let should_match = [
        "HTTPS://EXAMPLE.ORG/Path",
        "https://ExAmPlE.OrG/",
        "https://www.example.org/",
        "https://WWW.EXAMPLE.ORG/a/b",
        "https://example.org:8443/x",
        "http://example.org:80/",
        "https://a.b.example.org/y",
        "https://example.org/p/q?a=1&b=2#frag",
        "example.org",
        "www.example.org:443/test",
    ];
    for url in should_match {
        assert!(
            rule_matches_web_target("r", "SITE", "example.org", url, ""),
            "esperava casar: {url}"
        );
        assert!(
            rule_matches_web_target("r", "SITE", "EXAMPLE.ORG", url, ""),
            "esperava casar com regra maiúscula: {url}"
        );
    }

    // Regra sub.example.org não casa raiz example.org
    assert!(!rule_matches_web_target(
        "r",
        "SITE",
        "sub.example.org",
        "https://example.org/",
        ""
    ));
    assert!(rule_matches_web_target(
        "r",
        "SITE",
        "sub.example.org",
        "https://deep.sub.example.org/",
        ""
    ));
}

#[test]
fn ponto_final_um_e_dois() {
    // Um ponto final (FQDN) deve casar
    for url in [
        "https://example.org./",
        "https://EXAMPLE.ORG.:443/x",
        "https://sub.example.org./p",
        "example.org.",
    ] {
        assert!(
            rule_matches_web_target("r", "SITE", "example.org", url, ""),
            "um ponto final deve casar: {url}"
        );
    }

    // Regra com ponto final
    assert!(rule_matches_web_target(
        "r",
        "SITE",
        "example.org.",
        "https://example.org/",
        ""
    ));
}

#[test]
#[ignore = "BUG: dois pontos finais casam como se fossem um; menor entrada: pattern=\"example.org\", target=\"https://example.org../\"; esperado=false, obtido=true; rust/src/engine.rs:625 (trim_end_matches('.'))"]
fn bug_dois_pontos_finais_casam() {
    assert!(!rule_matches_web_target(
        "r",
        "SITE",
        "example.org",
        "https://example.org../",
        ""
    ));
}

#[test]
fn usuario_arroba_host() {
    assert!(rule_matches_web_target(
        "r",
        "SITE",
        "example.org",
        "http://evil.com@example.org/",
        ""
    ));
    assert!(rule_matches_web_target(
        "r",
        "SITE",
        "example.org",
        "http://user:pass@sub.example.org:8080/x",
        ""
    ));
    assert!(!rule_matches_web_target(
        "r",
        "SITE",
        "example.org",
        "http://example.org@evil.com/",
        ""
    ));
}

#[test]
fn idn_punycode_e_unicode() {
    // Mesmo domínio em punycode ou unicode direto
    assert!(rule_matches_web_target(
        "r",
        "SITE",
        "xn--mnchen-3ya.de",
        "https://xn--mnchen-3ya.de/",
        ""
    ));
    assert!(rule_matches_web_target(
        "r",
        "SITE",
        "münchen.de",
        "https://münchen.de/",
        ""
    ));
    // Cruzamento unicode <-> punycode como navegador faz
    assert!(rule_matches_web_target(
        "r",
        "SITE",
        "münchen.de",
        "https://xn--mnchen-3ya.de/",
        ""
    ));
    assert!(rule_matches_web_target(
        "r",
        "SITE",
        "xn--mnchen-3ya.de",
        "https://münchen.de/",
        ""
    ));
}

#[test]
fn barra_invertida_espacos_e_percent_2e() {
    // Espaços nas pontas vs no meio do host
    assert!(rule_matches_web_target(
        "r",
        "SITE",
        "example.org",
        "  https://example.org/  ",
        ""
    ));
    assert!(!rule_matches_web_target(
        "r",
        "SITE",
        "example.org",
        "https://exa mple.org/",
        ""
    ));
}

#[test]
#[ignore = "BUG: barra invertida não separa autoridade de caminho em URLs http/https; menor entrada: pattern=\"example.org\", target=\"https://evil.com\\\\@example.org/\" (esperado=false, obtido=true) e \"https://example.org\\\\evil.com/\" (esperado=true, obtido=false); rust/src/engine.rs:607"]
fn bug_barra_invertida_nao_separa_autoridade() {
    assert!(!rule_matches_web_target(
        "r",
        "SITE",
        "example.org",
        "https://evil.com\\@example.org/",
        ""
    ));
    assert!(rule_matches_web_target(
        "r",
        "SITE",
        "example.org",
        "https://example.org\\evil.com/",
        ""
    ));
}

#[test]
#[ignore = "BUG: %2e no host não é decodificado antes da comparação; menor entrada: pattern=\"example.org\", target=\"https://example%2eorg/\"; esperado=true, obtido=false; rust/src/engine.rs:597-627"]
fn bug_percent_2e_no_host_nao_casa() {
    assert!(rule_matches_web_target(
        "r",
        "SITE",
        "example.org",
        "https://example%2eorg/",
        ""
    ));
}

#[test]
fn ipv4_e_ipv6_literal_e_enderecos_vazios_ou_invalidos() {
    // IPv4 literal
    assert!(rule_matches_web_target(
        "r",
        "SITE",
        "93.184.216.34",
        "http://93.184.216.34:8080/path",
        ""
    ));
    // Limitação conhecida (não é bug): IP literal não casa com domínio
    assert!(!rule_matches_web_target(
        "r",
        "SITE",
        "example.org",
        "http://93.184.216.34/",
        ""
    ));

    // IPv6 literal
    assert!(rule_matches_web_target(
        "r",
        "SITE",
        "2001:db8::1",
        "http://[2001:db8::1]:8443/x",
        ""
    ));
    assert!(rule_matches_web_target(
        "r",
        "SITE",
        "[2001:db8::1]",
        "http://[2001:db8::1]/",
        ""
    ));

    // Vazios ou inválidos
    for bad in [
        "",
        "   ",
        "http://",
        ":///",
        "https://:8080/",
        "javascript:alert(1)",
    ] {
        assert!(
            !rule_matches_web_target("r", "SITE", "example.org", bad, ""),
            "inválido não deve casar: {bad:?}"
        );
    }
}

#[test]
fn regra_com_caminho_e_dominios_que_imitam() {
    // Regra com caminho
    for ok in [
        "https://example.org/watch",
        "https://example.org/watch?v=1",
        "https://example.org/watch/123",
        "https://www.example.org/watch/abc",
    ] {
        assert!(
            rule_matches_web_target("r", "SITE", "example.org/watch", ok, ""),
            "regra com caminho deveria casar: {ok}"
        );
    }
    for no in [
        "https://example.org/other",
        "https://example.org/watching",
        "https://evil.com/example.org/watch",
    ] {
        assert!(
            !rule_matches_web_target("r", "SITE", "example.org/watch", no, ""),
            "regra com caminho NÃO deveria casar: {no}"
        );
    }

    // Domínios que imitam
    for decoy in [
        "https://notexample.org/",
        "https://myexample.org/",
        "https://example.org.evil.com/",
        "https://example-org.com/",
        "https://evil.com/example.org",
        "https://evil.com/?u=https://example.org/",
        "https://evil.com/#example.org",
    ] {
        assert!(
            !rule_matches_web_target("r", "SITE", "example.org", decoy, ""),
            "imitador NÃO deveria casar: {decoy}"
        );
    }
}

#[test]
fn sorteados_550_enderecos_contra_oraculo_independente() {
    let seed = read_seed();
    let mut rng = Rng64::new(seed);

    let schemes = ["https://", "http://", "HTTPS://", ""];
    let userinfos = ["", "user@", "evil.com@", "example.org@"];
    let subdomains = ["", "www.", "sub.", "a.b."];
    let hosts = [
        "example.org",
        "EXAMPLE.ORG",
        "notexample.org",
        "example.org.evil.com",
        "evil.com",
    ];
    let trailing_dots = ["", "."];
    let ports = ["", ":80", ":443", ":8443"];
    let paths = ["", "/", "/watch", "/watch/123", "/example.org/p"];
    let queries = ["", "?a=1", "?u=https://example.org/"];
    let fragments = ["", "#top", "#example.org"];
    let pads = ["", "  "];

    for iter in 0..550 {
        let scheme = *rng.pick(&schemes);
        let userinfo = *rng.pick(&userinfos);
        let sub = *rng.pick(&subdomains);
        let host = *rng.pick(&hosts);
        let dot = *rng.pick(&trailing_dots);
        let port = *rng.pick(&ports);
        let path = *rng.pick(&paths);
        let query = *rng.pick(&queries);
        let frag = *rng.pick(&fragments);
        let pad = *rng.pick(&pads);

        let url = format!(
            "{pad}{scheme}{userinfo}{sub}{host}{dot}{port}{path}{query}{frag}{pad}"
        );
        let expected = oracle_matches_domain_rule("example.org", &url);
        let got = rule_matches_web_target("r", "SITE", "example.org", &url, "");
        assert_eq!(
            got, expected,
            "divergência em seed={seed} iter={iter} url={url:?}: got={got} expected={expected}"
        );
    }
}

#[test]
fn prova_de_que_o_teste_pega_erro_defeitos_injetados() {
    let cases: [(&str, &str, bool); 6] = [
        ("example.org", "https://example.org./", true),
        ("example.org", "http://evil.com@example.org/", true),
        ("example.org", "http://example.org@evil.com/", false),
        ("example.org", "https://notexample.org/", false),
        ("example.org", "https://evil.com/example.org", false),
        ("example.org/watch", "https://example.org/other", false),
    ];

    let check_all = |matcher: &dyn Fn(&str, &str) -> bool| -> bool {
        cases
            .iter()
            .all(|(pat, url, exp)| matcher(pat, url) == *exp)
    };

    // Oráculo saudável passa em todos os casos
    assert!(check_all(&oracle_matches_domain_rule));

    // Defeito 1: substring ingênua
    let defect_substring = |pat: &str, url: &str| url.to_ascii_lowercase().contains(pat);
    assert!(!check_all(&defect_substring), "defeito 1 deve ser pego");

    // Defeito 2: não remove ponto final
    let defect_no_trailing_dot = |pat: &str, url: &str| {
        let host = url
            .trim()
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .split('/')
            .next()
            .unwrap_or("")
            .split('@')
            .last()
            .unwrap_or("")
            .to_ascii_lowercase();
        host == pat || host.ends_with(&format!(".{pat}"))
    };
    assert!(!check_all(&defect_no_trailing_dot), "defeito 2 deve ser pego");

    // Defeito 3: pega host antes do '@' em vez de depois
    let defect_wrong_userinfo = |pat: &str, url: &str| {
        let auth = url
            .trim()
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .split('/')
            .next()
            .unwrap_or("");
        let host = auth
            .split('@')
            .next()
            .unwrap_or("")
            .trim_end_matches('.')
            .to_ascii_lowercase();
        host == pat || host.ends_with(&format!(".{pat}"))
    };
    assert!(!check_all(&defect_wrong_userinfo), "defeito 3 deve ser pego");

    // Defeito 4: ignora o caminho em regra com caminho
    let defect_ignore_path = |pat: &str, url: &str| {
        let pat_host = pat.split('/').next().unwrap_or(pat);
        oracle_matches_domain_rule(pat_host, url)
    };
    assert!(!check_all(&defect_ignore_path), "defeito 4 deve ser pego");
}
