//! MULTI M3-5a — diário da família entre responsáveis (spec 2026-12-16-multi-m3-familia.md).
use super::*;
use crate::sync::journal::JournalPayload;
use crate::sync::keys::DeviceKeys;
use crate::sync::merge::{get_paired_device, register_paired_device_full};
use rusqlite::{params, Connection};

const NOW: i64 = 1_800_000_000;
const HASH: &str = "pbkdf2-sha256:1000:00:00";

fn conn(device_id: &str, role: &str) -> Connection {
    let c = Connection::open_in_memory().unwrap();
    crate::db::init_schema_on_conn(&c).unwrap();
    for (k, v) in [("device_id", device_id), ("app_mode", "PARENTAL"), ("device_role", role)] {
        c.execute(
            "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, 1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![k, v],
        )
        .unwrap();
    }
    c
}

fn add(c: &Connection, id: &str, role: &str) -> DeviceKeys {
    let k = DeviceKeys::generate().unwrap();
    register_paired_device_full(c, id, id, role, "linux", None, &k.public_keys(), NOW).unwrap();
    k
}

fn dev(c: &Connection, id: &str) -> crate::sync::merge::PairedDevice {
    get_paired_device(c, id).unwrap().unwrap()
}

fn member(id: &str, role: &str, keys: &DeviceKeys, person: Option<&str>, hash: Option<&str>) -> FamilyMemberInfo {
    FamilyMemberInfo {
        device_id: id.into(),
        display_name: format!("Aparelho {id}"),
        platform: "android".into(),
        device_kind: "tablet".into(),
        role: role.into(),
        ed25519_public_hex: crate::sync::journal::encode_hex(&keys.ed25519_public_bytes()),
        x25519_public_hex: crate::sync::journal::encode_hex(&keys.x25519_public_bytes()),
        person_id: person.map(String::from),
        guardian_password_hash: hash.map(String::from),
    }
}

fn person_name(c: &Connection, id: &str) -> Option<String> {
    c.query_row("SELECT name FROM family_people WHERE person_id = ?1", [id], |r| r.get(0)).ok()
}

fn person_of(c: &Connection, device: &str) -> Option<String> {
    c.query_row("SELECT person_id FROM paired_devices WHERE device_id = ?1", [device], |r| r.get(0)).unwrap()
}

#[test]
fn m35_child_registers_new_guardian_only_from_a_parent() {
    let c = conn("FILHO-1", "CHILD");
    add(&c, "PAI-1", "PARENT");
    add(&c, "IRMAO", "CHILD");
    let g = DeviceKeys::generate().unwrap();
    let p = JournalPayload::FamilyMember { member: member("MAE-1", "PARENT", &g, None, Some(HASH)), at_utc: NOW };
    // De um irmão (CHILD): recusado.
    let (ok, why) = apply(&c, &dev(&c, "IRMAO"), &p).unwrap();
    assert!(!ok, "irmão não pode apresentar responsável");
    assert!(why.is_some());
    assert!(get_paired_device(&c, "MAE-1").unwrap().is_none());
    // Do pai: o filho registra a mãe como PARENT e guarda a senha dela.
    let (ok, _) = apply(&c, &dev(&c, "PAI-1"), &p).unwrap();
    assert!(ok);
    let m = dev(&c, "MAE-1");
    assert_eq!(m.role, "PARENT");
    assert_eq!(m.ed25519_public, g.ed25519_public_bytes());
    let h: String = c.query_row("SELECT guardian_password_hash FROM paired_devices WHERE device_id = 'MAE-1'", [], |r| r.get(0)).unwrap();
    assert_eq!(h, HASH);
    // Outro filho apresentado ao filho: ignorado (não precisa conhecer irmãos de outra pessoa).
    let k2 = DeviceKeys::generate().unwrap();
    let p2 = JournalPayload::FamilyMember { member: member("FILHO-2", "CHILD", &k2, None, None), at_utc: NOW };
    assert!(apply(&c, &dev(&c, "PAI-1"), &p2).unwrap().0);
    assert!(get_paired_device(&c, "FILHO-2").unwrap().is_none());
}

#[test]
fn m35_parent_registers_child_approved_by_other_guardian_with_person() {
    let c = conn("PAI-1", "PARENT");
    add(&c, "MAE-1", "PARENT");
    let k = DeviceKeys::generate().unwrap();
    let p = JournalPayload::FamilyMember { member: member("FILHO-9", "CHILD", &k, Some("pessoa-ana"), None), at_utc: NOW };
    assert!(apply(&c, &dev(&c, "MAE-1"), &p).unwrap().0);
    let d = dev(&c, "FILHO-9");
    assert_eq!(d.role, "CHILD");
    assert!(!d.revoked);
    assert_eq!(person_of(&c, "FILHO-9").as_deref(), Some("pessoa-ana"));
    // O próprio aparelho apresentado de volta: ignorado, nada muda.
    let me = DeviceKeys::generate().unwrap();
    let self_p = JournalPayload::FamilyMember { member: member("PAI-1", "CHILD", &me, None, None), at_utc: NOW };
    assert!(apply(&c, &dev(&c, "MAE-1"), &self_p).unwrap().0);
    assert!(get_paired_device(&c, "PAI-1").unwrap().is_none());
    // Chaves inválidas: recusado.
    let mut bad = member("FILHO-X", "CHILD", &k, None, None);
    bad.ed25519_public_hex = "zz".into();
    assert!(!apply(&c, &dev(&c, "MAE-1"), &JournalPayload::FamilyMember { member: bad, at_utc: NOW }).unwrap().0);
}

#[test]
fn m35_removal_rules_d4_and_lww() {
    let c = conn("PAI-1", "PARENT");
    add(&c, "MAE-1", "PARENT");
    add(&c, "TIO-1", "PARENT");
    let kf = add(&c, "FILHO-1", "CHILD");
    // Mãe tira um filho: vale.
    let rm = JournalPayload::FamilyMemberRemoved { device_id: "FILHO-1".into(), at_utc: NOW + 10 };
    assert!(apply(&c, &dev(&c, "MAE-1"), &rm).unwrap().0);
    assert!(dev(&c, "FILHO-1").revoked);
    // Um "entrou" mais antigo repetido depois não ressuscita o filho.
    let old = JournalPayload::FamilyMember { member: member("FILHO-1", "CHILD", &kf, None, None), at_utc: NOW + 5 };
    assert!(apply(&c, &dev(&c, "MAE-1"), &old).unwrap().0);
    assert!(dev(&c, "FILHO-1").revoked);
    // Convidado de novo depois (data maior): volta.
    let again = JournalPayload::FamilyMember { member: member("FILHO-1", "CHILD", &kf, None, None), at_utc: NOW + 20 };
    assert!(apply(&c, &dev(&c, "MAE-1"), &again).unwrap().0);
    assert!(!dev(&c, "FILHO-1").revoked);
    // D4: a mãe não tira o tio...
    let rm_tio = JournalPayload::FamilyMemberRemoved { device_id: "TIO-1".into(), at_utc: NOW + 30 };
    assert!(!apply(&c, &dev(&c, "MAE-1"), &rm_tio).unwrap().0);
    assert!(!dev(&c, "TIO-1").revoked);
    // ...mas o tio sai por conta própria.
    assert!(apply(&c, &dev(&c, "TIO-1"), &rm_tio).unwrap().0);
    assert!(dev(&c, "TIO-1").revoked);
    // Ninguém tira ESTE aparelho pelo diário (desparear tem o próprio caminho).
    let rm_me = JournalPayload::FamilyMemberRemoved { device_id: "PAI-1".into(), at_utc: NOW + 40 };
    assert!(apply(&c, &dev(&c, "MAE-1"), &rm_me).unwrap().0);
    assert_eq!(crate::sync::merge::local_device_role(&c), "PARENT");
}

#[test]
fn m35_child_drops_guardian_only_when_guardian_leaves_itself() {
    let c = conn("FILHO-1", "CHILD");
    add(&c, "PAI-1", "PARENT");
    add(&c, "MAE-1", "PARENT");
    let rm = JournalPayload::FamilyMemberRemoved { device_id: "MAE-1".into(), at_utc: NOW };
    assert!(!apply(&c, &dev(&c, "PAI-1"), &rm).unwrap().0);
    assert!(!dev(&c, "MAE-1").revoked);
    assert!(apply(&c, &dev(&c, "MAE-1"), &rm).unwrap().0);
    assert!(dev(&c, "MAE-1").revoked);
}

#[test]
fn m35_people_and_assignment_sync_lww_only_between_guardians() {
    let c = conn("PAI-1", "PARENT");
    add(&c, "MAE-1", "PARENT");
    add(&c, "FILHO-1", "CHILD");
    let person = |name: &str| FamilyPersonInfo {
        person_id: "pessoa-ana".into(),
        name: name.into(),
        role: crate::sync::people::ROLE_DEPENDENT.into(),
        color_idx: 2,
    };
    let up = |name: &str, at: i64| JournalPayload::FamilyPerson { person: person(name), deleted: false, at_utc: at };
    assert!(apply(&c, &dev(&c, "MAE-1"), &up("Ana", NOW)).unwrap().0);
    assert_eq!(person_name(&c, "pessoa-ana").as_deref(), Some("Ana"));
    assert!(apply(&c, &dev(&c, "MAE-1"), &up("Ana Clara", NOW + 5)).unwrap().0);
    assert!(apply(&c, &dev(&c, "MAE-1"), &up("Velho", NOW + 1)).unwrap().0, "antigo é ignorado sem erro");
    assert_eq!(person_name(&c, "pessoa-ana").as_deref(), Some("Ana Clara"));
    // Atribuição.
    let assign = |p: Option<&str>, at: i64| JournalPayload::FamilyAssign {
        device_id: "FILHO-1".into(),
        person_id: p.map(String::from),
        at_utc: at,
    };
    assert!(apply(&c, &dev(&c, "MAE-1"), &assign(Some("pessoa-ana"), NOW + 6)).unwrap().0);
    assert_eq!(person_of(&c, "FILHO-1").as_deref(), Some("pessoa-ana"));
    assert!(apply(&c, &dev(&c, "MAE-1"), &assign(None, NOW + 2)).unwrap().0);
    assert_eq!(person_of(&c, "FILHO-1").as_deref(), Some("pessoa-ana"), "atribuição antiga ignorada");
    // Filho não mexe em pessoas.
    let fd = dev(&c, "FILHO-1");
    assert!(!apply(&c, &fd, &up("Hacker", NOW + 100)).unwrap().0);
    assert!(!apply(&c, &fd, &assign(None, NOW + 100)).unwrap().0);
    assert_eq!(person_name(&c, "pessoa-ana").as_deref(), Some("Ana Clara"));
    // Apagar: aparelhos voltam para "sem pessoa".
    let del = JournalPayload::FamilyPerson { person: person("Ana Clara"), deleted: true, at_utc: NOW + 7 };
    assert!(apply(&c, &dev(&c, "MAE-1"), &del).unwrap().0);
    assert!(person_name(&c, "pessoa-ana").is_none());
    assert!(person_of(&c, "FILHO-1").is_none());
    // Papel inválido: recusado.
    let mut weird = person("X");
    weird.person_id = "p2".into();
    weird.role = "ADMIN".into();
    assert!(!apply(&c, &dev(&c, "MAE-1"), &JournalPayload::FamilyPerson { person: weird, deleted: false, at_utc: NOW }).unwrap().0);
}

#[test]
fn m35_child_ignores_people_entries() {
    let c = conn("FILHO-1", "CHILD");
    add(&c, "PAI-1", "PARENT");
    let p = JournalPayload::FamilyPerson {
        person: FamilyPersonInfo { person_id: "p".into(), name: "Ana".into(), role: "DEPENDENTE".into(), color_idx: 0 },
        deleted: false,
        at_utc: NOW,
    };
    assert!(apply(&c, &dev(&c, "PAI-1"), &p).unwrap().0);
    assert!(person_name(&c, "p").is_none());
}

#[test]
fn m35_snapshot_roundtrip_to_new_guardian() {
    let p = conn("PAI-1", "PARENT");
    let ana = crate::sync::people::create_person(&p, "Ana", crate::sync::people::ROLE_DEPENDENT, NOW).unwrap();
    add(&p, "FILHO-1", "CHILD");
    add(&p, "FILHO-2", "CHILD");
    add(&p, "VELHO", "CHILD");
    p.execute("UPDATE paired_devices SET revoked = 1 WHERE device_id = 'VELHO'", []).unwrap();
    crate::sync::people::assign_device(&p, "FILHO-1", Some(&ana)).unwrap();
    let snap = snapshot(&p);
    assert_eq!(snap.members.len(), 2, "revogado não vai");
    assert_eq!(snap.people.len(), 1);

    let g = conn("MAE-1", "PARENT");
    apply_snapshot(&g, &snap, NOW).unwrap();
    assert_eq!(dev(&g, "FILHO-1").role, "CHILD");
    assert_eq!(person_of(&g, "FILHO-1").as_deref(), Some(ana.as_str()));
    assert_eq!(person_name(&g, &ana).as_deref(), Some("Ana"));
    assert!(get_paired_device(&g, "VELHO").unwrap().is_none());
}

#[test]
fn m35_emit_only_on_guardians() {
    let keys = DeviceKeys::generate().unwrap();
    let child = conn("FILHO-1", "CHILD");
    let p = JournalPayload::FamilyAssign { device_id: "x".into(), person_id: None, at_utc: NOW };
    assert!(!emit(&child, &keys, p.clone(), NOW).unwrap());
    let parent = conn("PAI-1", "PARENT");
    assert!(emit(&parent, &keys, p, NOW).unwrap());
    let n: i64 = parent
        .query_row("SELECT COUNT(*) FROM sync_journal_local WHERE payload_type = 'family_assign'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 1);
}

// ---------------------------------------------------------------------------
// M3-5a mini 2: pontos que emitem + D4 na API.

fn count(c: &Connection, kind: &str) -> i64 {
    c.query_row("SELECT COUNT(*) FROM sync_journal_local WHERE payload_type = ?1", [kind], |r| r.get(0)).unwrap()
}

#[test]
fn m35b_people_changes_emit_on_guardian() {
    let c = conn("PAI-1", "PARENT");
    let keys = DeviceKeys::generate().unwrap();
    add(&c, "FILHO-1", "CHILD");
    let id = create_person_synced(&c, &keys, "Ana", crate::sync::people::ROLE_DEPENDENT, NOW).unwrap();
    rename_person_synced(&c, &keys, &id, "Ana Clara", NOW + 1).unwrap();
    assign_device_synced(&c, &keys, "FILHO-1", Some(&id), NOW + 2).unwrap();
    delete_person_synced(&c, &keys, &id, NOW + 3).unwrap();
    assert_eq!(count(&c, "family_person"), 3);
    assert_eq!(count(&c, "family_assign"), 1);
    // Erro não emite.
    assert!(rename_person_synced(&c, &keys, "nao-existe", "X", NOW + 4).is_err());
    assert!(assign_device_synced(&c, &keys, "NAO-EXISTE", None, NOW + 4).is_err());
    assert_eq!(count(&c, "family_person"), 3);
    assert_eq!(count(&c, "family_assign"), 1);
}

#[test]
fn m35b_people_changes_replay_on_other_guardian() {
    // O que o pai emite, aplicado na mãe, deixa a mãe igual.
    let pai = conn("PAI-1", "PARENT");
    let keys = DeviceKeys::generate().unwrap();
    add(&pai, "FILHO-1", "CHILD");
    let id = create_person_synced(&pai, &keys, "Ana", crate::sync::people::ROLE_DEPENDENT, NOW).unwrap();
    assign_device_synced(&pai, &keys, "FILHO-1", Some(&id), NOW + 1).unwrap();
    let mae = conn("MAE-1", "PARENT");
    register_paired_device_full(&mae, "PAI-1", "PAI-1", "PARENT", "linux", None, &keys.public_keys(), NOW).unwrap();
    add(&mae, "FILHO-1", "CHILD");
    let mut stmt = pai.prepare("SELECT payload_json FROM sync_journal_local ORDER BY seq").unwrap();
    let payloads: Vec<String> = stmt.query_map([], |r| r.get(0)).unwrap().flatten().collect();
    assert_eq!(payloads.len(), 2);
    for pj in payloads {
        let p: JournalPayload = serde_json::from_str(&pj).unwrap();
        assert!(apply(&mae, &dev(&mae, "PAI-1"), &p).unwrap().0);
    }
    assert_eq!(person_name(&mae, &id).as_deref(), Some("Ana"));
    assert_eq!(person_of(&mae, "FILHO-1").as_deref(), Some(id.as_str()));
}

#[test]
fn m35b_d4_guardian_person_with_active_device_cannot_be_deleted() {
    let c = conn("PAI-1", "PARENT");
    let keys = DeviceKeys::generate().unwrap();
    let g = create_person_synced(&c, &keys, "Mãe", crate::sync::people::ROLE_GUARDIAN, NOW).unwrap();
    add(&c, "MAE-1", "PARENT");
    assign_device_synced(&c, &keys, "MAE-1", Some(&g), NOW + 1).unwrap();
    assert_eq!(
        delete_person_synced(&c, &keys, &g, NOW + 2),
        Err(crate::sync::people::PeopleError::GuardianHasDevice)
    );
    assert!(person_name(&c, &g).is_some());
    c.execute("UPDATE paired_devices SET revoked = 1 WHERE device_id = 'MAE-1'", []).unwrap();
    delete_person_synced(&c, &keys, &g, NOW + 3).unwrap();
    assert!(person_name(&c, &g).is_none());
}

#[test]
fn m35b_d4_unpair_parent_refused_child_allowed() {
    let c = conn("PAI-1", "PARENT");
    add(&c, "MAE-1", "PARENT");
    add(&c, "FILHO-1", "CHILD");
    assert!(check_can_unpair(&c, "MAE-1").is_err());
    assert!(check_can_unpair(&c, "FILHO-1").is_ok());
    assert!(check_can_unpair(&c, "NAO-EXISTE").is_ok(), "desconhecido segue o caminho de erro de sempre");
    // Filho desparear o pai (com a senha) continua como antes.
    let f = conn("FILHO-1", "CHILD");
    add(&f, "PAI-1", "PARENT");
    assert!(check_can_unpair(&f, "PAI-1").is_ok());
}

#[test]
fn m35b_member_joined_and_removed_emit() {
    let c = conn("PAI-1", "PARENT");
    let keys = DeviceKeys::generate().unwrap();
    let id = create_person_synced(&c, &keys, "Ana", crate::sync::people::ROLE_DEPENDENT, NOW).unwrap();
    add(&c, "FILHO-1", "CHILD");
    crate::sync::people::assign_device(&c, "FILHO-1", Some(&id)).unwrap();
    assert!(emit_member_joined(&c, &keys, "FILHO-1", NOW + 1).unwrap());
    let pj: String = c
        .query_row("SELECT payload_json FROM sync_journal_local WHERE payload_type = 'family_member'", [], |r| r.get(0))
        .unwrap();
    match serde_json::from_str::<JournalPayload>(&pj).unwrap() {
        JournalPayload::FamilyMember { member, .. } => {
            assert_eq!(member.role, "CHILD");
            assert_eq!(member.person_id.as_deref(), Some(id.as_str()));
        }
        other => panic!("{other:?}"),
    }
    assert!(!emit_member_joined(&c, &keys, "NAO-EXISTE", NOW + 1).unwrap());
    assert!(emit_member_removed(&c, &keys, "FILHO-1", NOW + 2).unwrap());
    assert_eq!(count(&c, "family_member_removed"), 1);
}

// M3-5c: o filho destrava (app/Guard W e L usam `verify_stored_guardian_password`) com a senha de qualquer responsável ativo.
#[test]
fn m35c_child_unlocks_with_either_guardian_password() {
    let c = conn("FILHO-1", "CHILD");
    add(&c, "PAI-1", "PARENT");
    crate::sync::auth::store_parent_guardian_password_hash(&c, "PAI-1", &crate::sync::auth::hash_guardian_password("senha-pai").unwrap())
        .unwrap();
    let g = DeviceKeys::generate().unwrap();
    let h = crate::sync::auth::hash_guardian_password("senha-mae").unwrap();
    let p = JournalPayload::FamilyMember { member: member("MAE-1", "PARENT", &g, None, Some(&h)), at_utc: NOW };
    assert!(apply(&c, &dev(&c, "PAI-1"), &p).unwrap().0);
    assert!(crate::sync::auth::verify_stored_guardian_password(&c, "senha-pai"));
    assert!(crate::sync::auth::verify_stored_guardian_password(&c, "senha-mae"));
    assert!(!crate::sync::auth::verify_stored_guardian_password(&c, "outra"));
    // A mãe saiu da família: a senha dela deixa de valer.
    let rm = JournalPayload::FamilyMemberRemoved { device_id: "MAE-1".into(), at_utc: NOW + 1 };
    assert!(apply(&c, &dev(&c, "MAE-1"), &rm).unwrap().0);
    assert!(!crate::sync::auth::verify_stored_guardian_password(&c, "senha-mae"));
    assert!(crate::sync::auth::verify_stored_guardian_password(&c, "senha-pai"));
}

// M3-5c: "Sair da família" do corresponsável.
#[test]
fn m35c_leave_family_needs_another_guardian_and_emits_own_removal() {
    let keys = DeviceKeys::generate().unwrap();
    // Único responsável: não sai por aqui (os filhos ficariam sem ninguém; usar desparear).
    let sozinho = conn("PAI-1", "PARENT");
    add(&sozinho, "FILHO-1", "CHILD");
    assert!(prepare_leave_family(&sozinho, &keys, NOW).is_err());
    assert!(!can_leave_family(&sozinho));
    assert_eq!(count(&sozinho, "family_member_removed"), 0);
    // Outro responsável só revogado não conta.
    add(&sozinho, "MAE-1", "PARENT");
    sozinho.execute("UPDATE paired_devices SET revoked = 1 WHERE device_id = 'MAE-1'", []).unwrap();
    assert!(prepare_leave_family(&sozinho, &keys, NOW).is_err());
    // Filho não usa este caminho.
    let f = conn("FILHO-1", "CHILD");
    add(&f, "PAI-1", "PARENT");
    assert!(prepare_leave_family(&f, &keys, NOW).is_err());
    // Com outro responsável ativo: grava a própria saída.
    let mae = conn("MAE-1", "PARENT");
    add(&mae, "PAI-1", "PARENT");
    add(&mae, "FILHO-1", "CHILD");
    assert!(can_leave_family(&mae));
    prepare_leave_family(&mae, &keys, NOW).unwrap();
    let pj: String = mae
        .query_row("SELECT payload_json FROM sync_journal_local WHERE payload_type = 'family_member_removed'", [], |r| r.get(0))
        .unwrap();
    match serde_json::from_str::<JournalPayload>(&pj).unwrap() {
        JournalPayload::FamilyMemberRemoved { device_id, .. } => assert_eq!(device_id, "MAE-1"),
        other => panic!("{other:?}"),
    }
    // E o pai, ao receber, tira a mãe (ela saiu por conta própria).
    let pai = conn("PAI-1", "PARENT");
    add(&pai, "MAE-1", "PARENT");
    assert!(apply(&pai, &dev(&pai, "MAE-1"), &serde_json::from_str::<JournalPayload>(&pj).unwrap()).unwrap().0);
    assert!(dev(&pai, "MAE-1").revoked);
}

/// M35-LEAVE-DELIVERED (tela W 17/12): o daemon subiu a saída para a nuvem, mas o `sync_now` do app não pegou a trava
/// do arquivo e a saída foi dada como "não avisada". Conta como entregue quando a nuvem já tem o seq da saída.
#[test]
fn m35_leave_counts_as_delivered_when_cloud_has_the_removal_seq() {
    let keys = DeviceKeys::generate().unwrap();
    let mae = conn("MAE-1", "PARENT");
    add(&mae, "PAI-1", "PARENT");
    let seq = prepare_leave_family(&mae, &keys, NOW).unwrap();
    assert!(seq > 0);
    assert!(!leave_uploaded_to_cloud(&mae, seq));
    let mut st = crate::sync::cloud::load_state(&mae);
    st.own_uploaded = vec![(1, seq - 1)];
    crate::sync::cloud::save_state(&mae, &st, NOW).unwrap();
    assert!(!leave_uploaded_to_cloud(&mae, seq), "lote antigo não cobre a saída");
    st.own_uploaded = vec![(1, seq)];
    crate::sync::cloud::save_state(&mae, &st, NOW).unwrap();
    assert!(leave_uploaded_to_cloud(&mae, seq));
}
