//! MULTI M3-1 — pessoas da família (spec 2026-12-16-multi-m3-familia.md).
use super::*;

fn conn() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    crate::db::init_schema_on_conn(&c).unwrap();
    c
}

fn add_device(c: &Connection, id: &str, name: &str, revoked: bool) {
    c.execute(
        "INSERT INTO paired_devices (device_id, display_name, role, ed25519_public, x25519_public, paired_at_utc, last_seen_utc, revoked, platform, device_kind)
         VALUES (?1, ?2, 'CHILD', x'00', x'00', 1, 1000, ?3, 'android', 'phone')",
        params![id, name, revoked as i64],
    )
    .unwrap();
}

fn add_usage(c: &Connection, id: &str, device: &str, start: i64, end: i64) {
    c.execute(
        "INSERT OR IGNORE INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc) VALUES ('r', 'R', 3600, 'PARENTAL', 1)",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced) VALUES (?1, 'r', ?2, ?3, ?4, 1)",
        params![id, device, start, end],
    )
    .unwrap();
}

const NOW: i64 = 1_800_000_000;

#[test]
fn m31_schema_is_idempotent_and_upgrades_old_db() {
    let c = Connection::open_in_memory().unwrap();
    crate::db::init_schema_on_conn(&c).unwrap();
    ensure_schema(&c).unwrap();
    ensure_schema(&c).unwrap();
    let has_col: i64 = c
        .query_row("SELECT COUNT(*) FROM pragma_table_info('paired_devices') WHERE name = 'person_id'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(has_col, 1);
    let has_table: i64 = c
        .query_row("SELECT COUNT(*) FROM sqlite_master WHERE name = 'family_people'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(has_table, 1);
}

// D3: nada migra sozinho — aparelhos existentes ficam "sem pessoa".
#[test]
fn m31_existing_devices_start_unassigned() {
    let c = conn();
    add_device(&c, "DEV-A", "Celular", false);
    add_device(&c, "DEV-B", "PC", false);
    let o = family_overview(&c, NOW).unwrap();
    assert!(o.people.is_empty());
    assert_eq!(o.unassigned.iter().map(|d| d.device_id.as_str()).collect::<Vec<_>>(), vec!["DEV-A", "DEV-B"]);
}

#[test]
fn m31_create_validates_name() {
    let c = conn();
    assert_eq!(create_person(&c, "", ROLE_DEPENDENT, NOW), Err(PeopleError::EmptyName));
    assert_eq!(create_person(&c, "   ", ROLE_DEPENDENT, NOW), Err(PeopleError::EmptyName));
    let long: String = "a".repeat(MAX_NAME_CHARS + 1);
    assert_eq!(create_person(&c, &long, ROLE_DEPENDENT, NOW), Err(PeopleError::NameTooLong));
    // 60 emojis = 60 caracteres (não bytes) → aceito
    let emojis: String = "😀".repeat(MAX_NAME_CHARS);
    assert!(create_person(&c, &emojis, ROLE_DEPENDENT, NOW).is_ok());
    assert_eq!(create_person(&c, "Pedro", "CHEFE", NOW), Err(PeopleError::InvalidRole));
    let id = create_person(&c, "  Pedro  ", ROLE_DEPENDENT, NOW).unwrap();
    assert_eq!(create_person(&c, "pedro", ROLE_DEPENDENT, NOW), Err(PeopleError::DuplicateName));
    let o = family_overview(&c, NOW).unwrap();
    let p = o.people.iter().find(|p| p.person_id == id).unwrap();
    assert_eq!(p.name, "Pedro", "nome sem espaços nas pontas");
    assert_eq!(p.role, ROLE_DEPENDENT);
    assert!(!p.color_bg.is_empty() && !p.color_fg.is_empty());
}

#[test]
fn m31_colors_follow_creation_order() {
    let c = conn();
    let a = create_person(&c, "A", ROLE_DEPENDENT, NOW).unwrap();
    let b = create_person(&c, "B", ROLE_DEPENDENT, NOW + 1).unwrap();
    let o = family_overview(&c, NOW).unwrap();
    let ca = o.people.iter().find(|p| p.person_id == a).unwrap();
    let cb = o.people.iter().find(|p| p.person_id == b).unwrap();
    assert_eq!(ca.color_bg, AVATAR_COLORS[0].0);
    assert_eq!(cb.color_bg, AVATAR_COLORS[1].0);
}

#[test]
fn m31_rename_rules() {
    let c = conn();
    let a = create_person(&c, "Pedro", ROLE_DEPENDENT, NOW).unwrap();
    create_person(&c, "Laura", ROLE_DEPENDENT, NOW).unwrap();
    assert_eq!(rename_person(&c, &a, "laura", NOW), Err(PeopleError::DuplicateName));
    assert_eq!(rename_person(&c, &a, " ", NOW), Err(PeopleError::EmptyName));
    assert_eq!(rename_person(&c, "nao-existe", "X", NOW), Err(PeopleError::PersonNotFound));
    rename_person(&c, &a, "PEDRO", NOW).unwrap(); // a própria pessoa mudando só a caixa
    rename_person(&c, &a, "Pedrinho", NOW).unwrap();
    let o = family_overview(&c, NOW).unwrap();
    assert!(o.people.iter().any(|p| p.name == "Pedrinho"));
}

#[test]
fn m31_assign_and_move_devices() {
    let c = conn();
    add_device(&c, "DEV-A", "Celular", false);
    add_device(&c, "DEV-B", "PC", false);
    let p = create_person(&c, "Pedro", ROLE_DEPENDENT, NOW).unwrap();
    let l = create_person(&c, "Laura", ROLE_DEPENDENT, NOW).unwrap();
    assign_device(&c, "DEV-A", Some(&p)).unwrap();
    assign_device(&c, "DEV-B", Some(&p)).unwrap();
    assign_device(&c, "DEV-B", Some(&l)).unwrap(); // mover
    assert_eq!(assign_device(&c, "DEV-X", Some(&p)), Err(PeopleError::DeviceNotFound));
    assert_eq!(assign_device(&c, "DEV-A", Some("nao-existe")), Err(PeopleError::PersonNotFound));
    let o = family_overview(&c, NOW).unwrap();
    let pv = o.people.iter().find(|x| x.person_id == p).unwrap();
    let lv = o.people.iter().find(|x| x.person_id == l).unwrap();
    assert_eq!(pv.devices.iter().map(|d| d.device_id.as_str()).collect::<Vec<_>>(), vec!["DEV-A"]);
    assert_eq!(lv.devices.iter().map(|d| d.device_id.as_str()).collect::<Vec<_>>(), vec!["DEV-B"]);
    assert!(o.unassigned.is_empty());
    assign_device(&c, "DEV-A", None).unwrap(); // de volta para "sem pessoa"
    let o = family_overview(&c, NOW).unwrap();
    assert_eq!(o.unassigned.len(), 1);
}

#[test]
fn m31_delete_person_returns_devices_to_unassigned() {
    let c = conn();
    add_device(&c, "DEV-A", "Celular", false);
    let p = create_person(&c, "Pedro", ROLE_DEPENDENT, NOW).unwrap();
    assign_device(&c, "DEV-A", Some(&p)).unwrap();
    delete_person(&c, &p).unwrap();
    assert_eq!(delete_person(&c, &p), Err(PeopleError::PersonNotFound));
    let o = family_overview(&c, NOW).unwrap();
    assert!(o.people.is_empty());
    assert_eq!(o.unassigned.len(), 1);
    // o nome fica livre de novo
    assert!(create_person(&c, "Pedro", ROLE_DEPENDENT, NOW).is_ok());
}

// D2: revogado aparece como desconectado; só ele pode ser excluído.
#[test]
fn m31_disconnected_device_listed_and_deletable() {
    let c = conn();
    add_device(&c, "DEV-OLD", "Emulador", true);
    add_device(&c, "DEV-ON", "Celular", false);
    let o = family_overview(&c, NOW).unwrap();
    let old = o.unassigned.iter().find(|d| d.device_id == "DEV-OLD").unwrap();
    assert!(old.disconnected);
    assert!(!o.unassigned.iter().find(|d| d.device_id == "DEV-ON").unwrap().disconnected);
    assert_eq!(delete_disconnected_device(&c, "DEV-ON"), Err(PeopleError::DeviceStillActive));
    assert_eq!(delete_disconnected_device(&c, "DEV-X"), Err(PeopleError::DeviceNotFound));
    delete_disconnected_device(&c, "DEV-OLD").unwrap();
    let o = family_overview(&c, NOW).unwrap();
    assert_eq!(o.unassigned.iter().map(|d| d.device_id.as_str()).collect::<Vec<_>>(), vec!["DEV-ON"]);
    // A linha fica como marca de revogado: senão o registro da nuvem (registry.rs, aparelho desconhecido = par novo)
    // traria o aparelho de volta.
    let revoked: i64 = c
        .query_row("SELECT revoked FROM paired_devices WHERE device_id = 'DEV-OLD'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(revoked, 1);
    // excluir de novo: já não aparece, mas não é erro
    delete_disconnected_device(&c, "DEV-OLD").unwrap();
}

// Uso de hoje por aparelho e por pessoa: só a parte dentro do dia local; intervalo que cruza a meia-noite conta só o pedaço de hoje.
#[test]
fn m31_today_usage_per_device_and_person_clipped_to_local_day() {
    let c = conn();
    add_device(&c, "DEV-A", "Celular", false);
    add_device(&c, "DEV-B", "PC", false);
    let p = create_person(&c, "Pedro", ROLE_DEPENDENT, NOW).unwrap();
    assign_device(&c, "DEV-A", Some(&p)).unwrap();
    assign_device(&c, "DEV-B", Some(&p)).unwrap();
    let (day_start, _day_end, _) = crate::db::local_day_bounds_and_date(&c, NOW);
    add_usage(&c, "u1", "DEV-A", day_start + 100, day_start + 700); // 600 hoje
    add_usage(&c, "u2", "DEV-A", day_start - 300, day_start + 60); // cruza a meia-noite: 60 hoje
    add_usage(&c, "u3", "DEV-B", day_start + 1000, day_start + 1300); // 300 hoje
    add_usage(&c, "u4", "DEV-B", day_start - 5000, day_start - 4000); // ontem: 0
    add_usage(&c, "u5", "OUTRO", day_start + 10, day_start + 20); // aparelho de fora
    let o = family_overview(&c, NOW.max(day_start + 2000)).unwrap();
    let pv = o.people.iter().find(|x| x.person_id == p).unwrap();
    let a = pv.devices.iter().find(|d| d.device_id == "DEV-A").unwrap();
    let b = pv.devices.iter().find(|d| d.device_id == "DEV-B").unwrap();
    assert_eq!(a.today_seconds, 660);
    assert_eq!(b.today_seconds, 300);
    assert_eq!(pv.today_seconds, 960);
}

#[test]
fn m31_guardian_role_and_ordering() {
    let c = conn();
    let g = create_person(&c, "Ana", ROLE_GUARDIAN, NOW).unwrap();
    let d = create_person(&c, "Pedro", ROLE_DEPENDENT, NOW + 1).unwrap();
    let o = family_overview(&c, NOW).unwrap();
    assert_eq!(o.people.len(), 2);
    assert_eq!(o.people.iter().find(|p| p.person_id == g).unwrap().role, ROLE_GUARDIAN);
    assert_eq!(o.people.iter().find(|p| p.person_id == d).unwrap().role, ROLE_DEPENDENT);
}

fn add_rule(c: &Connection, id: &str, name: &str, quota: i64, scope: Option<&str>, origin: Option<&str>) {
    c.execute(
        "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, device_scope_json, origin_device_id)
         VALUES (?1, ?2, ?3, 'PARENTAL', 1, ?4, ?5)",
        params![id, name, quota, scope, origin],
    )
    .unwrap();
}

fn add_rule_usage(c: &Connection, id: &str, rule: &str, device: &str, start: i64, end: i64) {
    c.execute(
        "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced) VALUES (?1, ?2, ?3, ?4, ?5, 1)",
        params![id, rule, device, start, end],
    )
    .unwrap();
}

// Regras da pessoa: as que valem em algum aparelho dela (escopo nulo = todos); uso = união nos aparelhos dela;
// "vale em" = só os aparelhos dela que estão no escopo; "criada por" = aparelho de origem.
#[test]
fn m31_person_rules_scope_usage_and_origin() {
    let c = conn();
    add_device(&c, "DEV-PC", "PC do Pedro", false);
    add_device(&c, "DEV-CEL", "Celular do Pedro", false);
    add_device(&c, "DEV-LAU", "Tablet da Laura", false);
    let p = create_person(&c, "Pedro", ROLE_DEPENDENT, NOW).unwrap();
    assign_device(&c, "DEV-PC", Some(&p)).unwrap();
    assign_device(&c, "DEV-CEL", Some(&p)).unwrap();
    add_rule(&c, "redes", "Redes sociais", 3600, None, Some("DEV-PAI"));
    add_rule(&c, "jogos", "Jogos", 7200, Some(r#"["DEV-PC"]"#), None);
    add_rule(&c, "laura", "Só Laura", 1800, Some(r#"["DEV-LAU"]"#), None);
    let (d0, _, _) = crate::db::local_day_bounds_and_date(&c, NOW);
    add_rule_usage(&c, "a", "redes", "DEV-PC", d0 + 0, d0 + 600);
    add_rule_usage(&c, "b", "redes", "DEV-CEL", d0 + 300, d0 + 900); // sobrepõe 300 s com o PC: união = 900
    add_rule_usage(&c, "c", "redes", "DEV-LAU", d0 + 2000, d0 + 2600); // aparelho de outra pessoa: fora
    add_rule_usage(&c, "d", "jogos", "DEV-PC", d0 + 1000, d0 + 1100);
    let o = family_overview(&c, d0 + 5000).unwrap();
    let pv = o.people.iter().find(|x| x.person_id == p).unwrap();
    let ids: Vec<&str> = pv.rules.iter().map(|r| r.entity_id.as_str()).collect();
    assert_eq!(ids, vec!["redes", "jogos"], "ordem: mais gasta primeiro; 'Só Laura' não vale para o Pedro");
    let redes = &pv.rules[0];
    assert_eq!(redes.consumed_today_seconds, 900);
    assert_eq!(redes.daily_quota_seconds, 3600);
    // ordem dos aparelhos = pareamento, depois id (no teste todos pareados no mesmo instante)
    assert_eq!(redes.on_device_ids, vec!["DEV-CEL".to_string(), "DEV-PC".to_string()]);
    assert_eq!(redes.origin_device_id.as_deref(), Some("DEV-PAI"));
    let jogos = &pv.rules[1];
    assert_eq!(jogos.consumed_today_seconds, 100);
    assert_eq!(jogos.on_device_ids, vec!["DEV-PC".to_string()]);
}

#[test]
fn m31_person_without_devices_has_no_rules() {
    let c = conn();
    add_rule(&c, "redes", "Redes sociais", 3600, None, None);
    let p = create_person(&c, "Pedro", ROLE_DEPENDENT, NOW).unwrap();
    let o = family_overview(&c, NOW).unwrap();
    assert!(o.people.iter().find(|x| x.person_id == p).unwrap().rules.is_empty());
}

/// M35-GUARDIAN-LIST (tela 17/12): o corresponsável sem pessoa vai para "Responsáveis", não para "Aparelhos sem pessoa"
/// (lá ele ganhava "Remover", que o D4 recusa). Revogado continua em "sem pessoa" (para Excluir).
#[test]
fn m35_guardian_device_without_person_is_listed_as_guardian() {
    let c = conn();
    add_device(&c, "DEV-KID", "Celular", false);
    add_device(&c, "DEV-CO", "PC escritório", false);
    add_device(&c, "DEV-OLD", "PC antigo", true);
    c.execute("UPDATE paired_devices SET role = 'PARENT' WHERE device_id IN ('DEV-CO', 'DEV-OLD')", []).unwrap();
    let o = family_overview(&c, NOW).unwrap();
    assert_eq!(o.guardians.iter().map(|d| d.device_id.as_str()).collect::<Vec<_>>(), vec!["DEV-CO"]);
    assert_eq!(
        o.unassigned.iter().map(|d| d.device_id.as_str()).collect::<Vec<_>>(),
        vec!["DEV-KID", "DEV-OLD"]
    );
}

/// M35-SELF-RULES (tela 17/12): regra PESSOAL do responsável (SELF_CONTROL; escopo herdado do grupo "Meus aparelhos" de
/// antes) não aparece como regra do dependente — só regras parentais valem para a pessoa.
#[test]
fn m35_self_control_rule_is_not_a_person_rule() {
    let c = conn();
    add_device(&c, "DEV-CEL", "Celular da Ana", false);
    let p = create_person(&c, "Ana", ROLE_DEPENDENT, NOW).unwrap();
    assign_device(&c, "DEV-CEL", Some(&p)).unwrap();
    add_rule(&c, "jogos", "Jogos", 3600, Some(r#"["DEV-CEL"]"#), None);
    add_rule(&c, "meu", "Meu foco", 1800, Some(r#"["DEV-PAI","DEV-CEL"]"#), None);
    c.execute("UPDATE rules SET mode = 'SELF_CONTROL' WHERE entity_id = 'meu'", []).unwrap();
    let o = family_overview(&c, NOW).unwrap();
    let pv = o.people.iter().find(|x| x.person_id == p).unwrap();
    assert_eq!(pv.rules.iter().map(|r| r.entity_id.as_str()).collect::<Vec<_>>(), vec!["jogos"]);
}
