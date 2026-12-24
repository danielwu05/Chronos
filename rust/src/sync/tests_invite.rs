//! MULTI M3-4 — convite da Família por link + código (spec 2026-12-16-multi-m3-familia.md).
use super::*;
use crate::sync::keys::{DeviceKeys, GroupKeyState};
use rusqlite::{params, Connection};

const NOW: i64 = 1_800_000_000;

fn conn() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    crate::db::init_schema_on_conn(&c).unwrap();
    c
}

fn set_cfg(c: &Connection, k: &str, v: &str) {
    c.execute(
        "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, 1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![k, v],
    )
    .unwrap();
}

fn cfg(c: &Connection, k: &str) -> String {
    c.query_row("SELECT value FROM app_config WHERE key = ?1", [k], |r| r.get(0)).unwrap_or_default()
}

fn account() -> CloudAccount {
    CloudAccount {
        provider: "webdav".into(),
        label: "nuvem.example".into(),
        webdav_url: "https://nuvem.example/dav".into(),
        username: "pai".into(),
        ..Default::default()
    }
}

struct Parent {
    c: Connection,
    keys: DeviceKeys,
    group: GroupKeyState,
    person: String,
}

fn parent() -> Parent {
    let c = conn();
    set_cfg(&c, "device_id", "PAI-0001");
    set_cfg(&c, "app_mode", "PARENTAL");
    set_cfg(&c, "device_role", "PARENT");
    let person = crate::sync::people::create_person(&c, "Ana", crate::sync::people::ROLE_DEPENDENT, NOW).unwrap();
    Parent { c, keys: DeviceKeys::generate().unwrap(), group: GroupKeyState::generate_initial().unwrap(), person }
}

struct Child {
    c: Connection,
    keys: DeviceKeys,
    dir: std::path::PathBuf,
}

fn child(tag: &str) -> Child {
    let dir = std::env::temp_dir().join(format!("chronos_m34_{tag}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let c = conn();
    set_cfg(&c, "device_id", &format!("FILHO-{tag}"));
    Child { c, keys: DeviceKeys::generate().unwrap(), dir }
}

impl Child {
    fn gk(&self) -> std::path::PathBuf {
        self.dir.join("group_key.json")
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

const HASH: &str = "pbkdf2-sha256:1000:00:00";

fn invite(p: &Parent) -> CreatedInvite {
    create_invite(&p.c, &p.keys, &account(), Some(&p.person), crate::sync::people::ROLE_DEPENDENT, NOW).unwrap()
}

/// Filho aceita, pai recebe e responde; devolve o que o pai publicou.
fn request_and_answer(p: &Parent, ch: &Child, inv: &CreatedInvite, approve: bool) -> Vec<u8> {
    let sub = child_accept(&ch.c, &ch.keys, &inv.link, &inv.code, NOW + 10).unwrap();
    assert_eq!(sub.file, join_file(&inv.invite_id));
    assert_eq!(parent_ingest_request(&p.c, &inv.invite_id, &sub.bytes, NOW + 20).unwrap(), IngestOutcome::New);
    let (file, bytes) =
        parent_answer(&p.c, &p.keys, &p.group, HASH, &inv.invite_id, approve, "Tablet da Ana", NOW + 30).unwrap();
    assert_eq!(file, answer_file(&inv.invite_id));
    bytes
}

#[test]
fn m34_link_opens_only_with_right_code() {
    let p = parent();
    let inv = invite(&p);
    assert_eq!(inv.code.len(), 8);
    assert!(inv.code.chars().all(|c| c.is_ascii_digit()));
    assert!(inv.link.starts_with(LINK_PREFIX));
    assert_eq!(inv.expires_at_utc, NOW + INVITE_TTL_SECS);
    let payload = open_link(&inv.link, &inv.code, NOW + 1).unwrap();
    assert_eq!(payload.invite_id, inv.invite_id);
    assert_eq!(payload.person_name, "Ana");
    assert_eq!(payload.role, crate::sync::people::ROLE_DEPENDENT);
    assert_eq!(payload.cloud_account.username, "pai");
    assert_eq!(payload.parent_device_id, crate::sync::merge::local_device_id_from_conn(&p.c));
    // Código ditado com espaço/traço também vale.
    let spaced = format!("{}-{} ", &inv.code[..4], &inv.code[4..]);
    assert!(open_link(&inv.link, &spaced, NOW + 1).is_ok());
    let wrong = if inv.code == "00000000" { "11111111" } else { "00000000" };
    assert_eq!(open_link(&inv.link, wrong, NOW + 1).unwrap_err(), InviteError::WrongCode);
    assert_eq!(open_link(&inv.link, "123", NOW + 1).unwrap_err(), InviteError::WrongCode);
}

#[test]
fn m34_tampered_or_malformed_link_rejected() {
    let p = parent();
    let inv = invite(&p);
    assert_eq!(open_link("https://exemplo.com/x", &inv.code, NOW).unwrap_err(), InviteError::Malformed);
    assert_eq!(open_link(LINK_PREFIX, &inv.code, NOW).unwrap_err(), InviteError::Malformed);
    // Troca um caractere no meio do link: não abre (nem com o código certo).
    let mut chars: Vec<char> = inv.link.chars().collect();
    let i = chars.len() - 20;
    chars[i] = if chars[i] == 'a' { 'b' } else { 'a' };
    let tampered: String = chars.into_iter().collect();
    assert!(open_link(&tampered, &inv.code, NOW).is_err());
    // Link colado com espaços/quebra de linha em volta ainda abre.
    assert!(open_link(&format!("  {}\n", inv.link), &inv.code, NOW).is_ok());
}

#[test]
fn m34_expired_link_rejected() {
    let p = parent();
    let inv = invite(&p);
    assert!(open_link(&inv.link, &inv.code, NOW + INVITE_TTL_SECS).is_ok());
    assert_eq!(open_link(&inv.link, &inv.code, NOW + INVITE_TTL_SECS + 1).unwrap_err(), InviteError::Expired);
}

#[test]
fn m34_child_locks_link_after_5_wrong_codes() {
    let p = parent();
    let inv = invite(&p);
    let ch = child("lock");
    let wrong = if inv.code == "00000000" { "11111111" } else { "00000000" };
    for _ in 0..5 {
        assert_eq!(child_accept(&ch.c, &ch.keys, &inv.link, wrong, NOW).unwrap_err(), InviteError::WrongCode);
    }
    assert_eq!(child_accept(&ch.c, &ch.keys, &inv.link, &inv.code, NOW).unwrap_err(), InviteError::Locked);
    // Outro convite (link novo) não herda o bloqueio.
    let inv2 = invite(&p);
    assert!(child_accept(&ch.c, &ch.keys, &inv2.link, &inv2.code, NOW).is_ok());
}

#[test]
fn m34_approve_joins_child_to_person() {
    let p = parent();
    let inv = invite(&p);
    let ch = child("approve");
    set_cfg(&ch.c, "device_kind", "tablet");
    let child_id = crate::sync::merge::local_device_id_from_conn(&ch.c);

    let sub = child_accept(&ch.c, &ch.keys, &inv.link, &inv.code, NOW + 10).unwrap();
    let pend = child_pending(&ch.c).unwrap();
    assert_eq!(pend.invite_id, inv.invite_id);
    assert_eq!(pend.person_name, "Ana");
    assert_eq!(parent_ingest_request(&p.c, &inv.invite_id, &sub.bytes, NOW + 20).unwrap(), IngestOutcome::New);
    let reqs = pending_requests(&p.c, NOW + 20);
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].device_id, child_id);
    assert_eq!(reqs[0].person_id.as_deref(), Some(p.person.as_str()));
    assert_eq!(reqs[0].person_name, "Ana");
    assert_eq!(reqs[0].platform, std::env::consts::OS);
    assert_eq!(reqs[0].kind, "tablet");

    let (_, bytes) = parent_answer(&p.c, &p.keys, &p.group, HASH, &inv.invite_id, true, " Tablet da Ana ", NOW + 30).unwrap();
    assert!(pending_requests(&p.c, NOW + 30).is_empty());
    let (role, name, person, kind): (String, String, Option<String>, String) = p
        .c
        .query_row(
            "SELECT role, display_name, person_id, device_kind FROM paired_devices WHERE device_id = ?1",
            [&child_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!((role.as_str(), name.as_str(), kind.as_str()), ("CHILD", "Tablet da Ana", "tablet"));
    assert_eq!(person.as_deref(), Some(p.person.as_str()));

    match child_apply_response(&ch.c, &ch.gk(), &bytes, false, NOW + 40).unwrap() {
        ChildOutcome::Joined(info) => {
            assert_eq!(info.parental_invite.parent_device_id, crate::sync::merge::local_device_id_from_conn(&p.c));
            assert_eq!(info.cloud_account.username, "pai");
        }
        other => panic!("esperava Joined, veio {other:?}"),
    }
    assert_eq!(cfg(&ch.c, "app_mode"), "PARENTAL");
    assert_eq!(cfg(&ch.c, "device_role"), "CHILD");
    let parent_id = crate::sync::merge::local_device_id_from_conn(&p.c);
    let prow = crate::sync::merge::get_paired_device(&ch.c, &parent_id).unwrap().unwrap();
    assert_eq!(prow.role, "PARENT");
    assert_eq!(prow.ed25519_public, p.keys.ed25519_public_bytes());
    let saved = GroupKeyState::load_at(&ch.gk()).unwrap().unwrap();
    assert_eq!(saved.group_key.as_bytes(), p.group.group_key.as_bytes());
    assert_eq!(saved.key_epoch, p.group.key_epoch);
    assert!(child_pending(&ch.c).is_none());
    // Repetir a mesma resposta não faz nada de novo.
    assert!(child_apply_response(&ch.c, &ch.gk(), &bytes, false, NOW + 50).is_err());
}

#[test]
fn m34_reject_leaves_child_unchanged() {
    let p = parent();
    let inv = invite(&p);
    let ch = child("reject");
    let child_id = crate::sync::merge::local_device_id_from_conn(&ch.c);
    let bytes = request_and_answer(&p, &ch, &inv, false);
    assert!(crate::sync::merge::get_paired_device(&p.c, &child_id).unwrap().is_none());
    assert_eq!(child_apply_response(&ch.c, &ch.gk(), &bytes, false, NOW + 40).unwrap(), ChildOutcome::Rejected);
    assert_ne!(cfg(&ch.c, "app_mode"), "PARENTAL");
    assert!(child_pending(&ch.c).is_none());
    assert!(!ch.gk().exists());
    // Convite já respondido: não aceita outra resposta.
    assert!(parent_answer(&p.c, &p.keys, &p.group, HASH, &inv.invite_id, true, "x", NOW + 50).is_err());
}

#[test]
fn m34_forged_request_ignored() {
    let p = parent();
    let inv = invite(&p);
    // Pedido cifrado com outra chave (quem não abriu o link).
    let other = invite(&p);
    let ch = child("forged");
    let sub_other = child_accept(&ch.c, &ch.keys, &other.link, &other.code, NOW).unwrap();
    assert!(parent_ingest_request(&p.c, &inv.invite_id, &sub_other.bytes, NOW).is_err());
    // Lixo.
    assert!(parent_ingest_request(&p.c, &inv.invite_id, b"lixo", NOW).is_err());
    // Convite que não existe neste pai.
    assert!(parent_ingest_request(&p.c, "nao-existe", &sub_other.bytes, NOW).is_err());
    assert!(pending_requests(&p.c, NOW).iter().all(|r| r.invite_id != inv.invite_id));
}

#[test]
fn m34_second_request_same_invite_ignored_and_answer_bound_to_device() {
    let p = parent();
    let inv = invite(&p);
    let a = child("a");
    let b = child("b");
    let a_id = crate::sync::merge::local_device_id_from_conn(&a.c);
    let sub_a = child_accept(&a.c, &a.keys, &inv.link, &inv.code, NOW).unwrap();
    let sub_b = child_accept(&b.c, &b.keys, &inv.link, &inv.code, NOW).unwrap();
    assert_eq!(parent_ingest_request(&p.c, &inv.invite_id, &sub_a.bytes, NOW + 1).unwrap(), IngestOutcome::New);
    assert_eq!(parent_ingest_request(&p.c, &inv.invite_id, &sub_b.bytes, NOW + 2).unwrap(), IngestOutcome::Ignored);
    // O mesmo pedido lido de novo (próxima rodada) também não duplica.
    assert_eq!(parent_ingest_request(&p.c, &inv.invite_id, &sub_a.bytes, NOW + 3).unwrap(), IngestOutcome::Ignored);
    let reqs = pending_requests(&p.c, NOW + 3);
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].device_id, a_id);
    let (_, bytes) = parent_answer(&p.c, &p.keys, &p.group, HASH, &inv.invite_id, true, "A", NOW + 4).unwrap();
    // B lê a resposta (é para A): não entra.
    assert!(child_apply_response(&b.c, &b.gk(), &bytes, false, NOW + 5).is_err());
    assert_ne!(cfg(&b.c, "app_mode"), "PARENTAL");
    assert!(child_pending(&b.c).is_some());
}

#[test]
fn m34_request_after_expiry_ignored() {
    let p = parent();
    let inv = invite(&p);
    let ch = child("late");
    let sub = child_accept(&ch.c, &ch.keys, &inv.link, &inv.code, NOW).unwrap();
    assert_eq!(
        parent_ingest_request(&p.c, &inv.invite_id, &sub.bytes, NOW + INVITE_TTL_SECS + 1).unwrap(),
        IngestOutcome::Ignored
    );
    assert!(pending_requests(&p.c, NOW + INVITE_TTL_SECS + 1).is_empty());
}

#[test]
fn m34_forged_answer_rejected() {
    let p = parent();
    let inv = invite(&p);
    let ch = child("fake_answer");
    let _ = request_and_answer(&p, &ch, &inv, true);
    // Alguém com o link (chave do convite) mas sem a chave do pai forja a aprovação.
    let mut impostor = parent();
    impostor.keys = DeviceKeys::generate().unwrap();
    impostor.c.execute("DELETE FROM family_invites", []).unwrap();
    let key: String = p.c.query_row("SELECT invite_key_hex FROM family_invites", [], |r| r.get(0)).unwrap();
    let forged = seal_answer_for_test(&impostor.keys, &key, &inv.invite_id, &crate::sync::merge::local_device_id_from_conn(&ch.c));
    assert!(child_apply_response(&ch.c, &ch.gk(), &forged, false, NOW + 40).is_err());
    assert_ne!(cfg(&ch.c, "app_mode"), "PARENTAL");
    assert!(child_pending(&ch.c).is_some());
}

#[test]
fn m34_child_already_parental_refuses() {
    let p = parent();
    let inv = invite(&p);
    let ch = child("already");
    set_cfg(&ch.c, "app_mode", "PARENTAL");
    assert_eq!(child_accept(&ch.c, &ch.keys, &inv.link, &inv.code, NOW).unwrap_err(), InviteError::AlreadyParental);
    // O próprio pai não pode aceitar o convite que gerou.
    assert_eq!(child_accept(&p.c, &p.keys, &inv.link, &inv.code, NOW).unwrap_err(), InviteError::AlreadyParental);
}

/// Own second device posing as guardian: its password would turn Anti-Cheat off without the challenge.
#[test]
fn ab_pair_device_with_anti_cheat_on_cannot_become_child() {
    use crate::sync::pairing::start_pairing_session;
    for mode in ["CHALLENGE", "NUKE"] {
        let p = parent();
        let inv = invite(&p);
        let ch = child(&format!("ab_pair_{mode}"));
        set_cfg(&ch.c, "anti_cheat_mode", mode);
        set_cfg(&ch.c, "anti_cheat_nuke_until_utc", &(NOW + 3600).to_string());
        assert!(start_pairing_session(&ch.c, &ch.keys, &[], NOW).is_err(), "{mode}: pairing opened");
        assert_eq!(child_accept(&ch.c, &ch.keys, &inv.link, &inv.code, NOW).unwrap_err(), InviteError::AntiCheatActive);
        assert_ne!(cfg(&ch.c, "app_mode"), "PARENTAL");
        // Nuke over: both paths work again.
        if mode == "NUKE" {
            assert!(start_pairing_session(&ch.c, &ch.keys, &[], NOW + 3601).is_ok());
        }
    }
}

#[test]
fn ab_pair_anti_cheat_turned_on_while_waiting_for_approval() {
    let p = parent();
    let inv = invite(&p);
    let ch = child("ab_pair_wait");
    let answer = request_and_answer(&p, &ch, &inv, true);
    set_cfg(&ch.c, "anti_cheat_mode", "CHALLENGE");
    assert_eq!(child_apply_response(&ch.c, &ch.gk(), &answer, false, NOW + 40).unwrap_err(), InviteError::AntiCheatActive);
    assert_ne!(cfg(&ch.c, "app_mode"), "PARENTAL");
    // Turned off with the challenge: the same answer is still good.
    set_cfg(&ch.c, "anti_cheat_mode", "OFF");
    child_apply_response(&ch.c, &ch.gk(), &answer, false, NOW + 50).unwrap();
    assert_eq!(cfg(&ch.c, "app_mode"), "PARENTAL");
}

#[test]
fn m34_invite_validates_person_and_guardian_role() {
    let p = parent();
    assert_eq!(
        create_invite(&p.c, &p.keys, &account(), Some("pessoa-x"), crate::sync::people::ROLE_DEPENDENT, NOW).unwrap_err(),
        InviteError::PersonNotFound
    );
    assert_eq!(
        create_invite(&p.c, &p.keys, &account(), None, crate::sync::people::ROLE_DEPENDENT, NOW).unwrap_err(),
        InviteError::PersonNotFound
    );
    // Corresponsável (M3-5b): o convite sai marcado; quem entra precisa da própria senha (fluxo em `m35b_*`).
    let g = create_invite(&p.c, &p.keys, &account(), None, crate::sync::people::ROLE_GUARDIAN, NOW).unwrap();
    assert_eq!(open_link(&g.link, &g.code, NOW).unwrap().role, crate::sync::people::ROLE_GUARDIAN);
    let ch = child("guardian");
    assert_eq!(child_accept(&ch.c, &ch.keys, &g.link, &g.code, NOW).unwrap_err(), InviteError::NeedsOwnPassword);
}

#[test]
fn m34_siblings_forwarded_to_parent() {
    let p = parent();
    let inv = invite(&p);
    let ch = child("siblings");
    let sib = DeviceKeys::generate().unwrap();
    ch.c.execute(
        "INSERT INTO paired_devices (device_id, display_name, role, ed25519_public, x25519_public, paired_at_utc, last_seen_utc, revoked, platform, device_kind)
         VALUES ('irmao-1', 'Notebook', 'PEER', ?1, ?2, 1, 1, 0, 'windows', 'computer')",
        params![sib.ed25519_public_bytes().to_vec(), sib.x25519_public_bytes().to_vec()],
    )
    .unwrap();
    let bytes = request_and_answer(&p, &ch, &inv, true);
    let pending = crate::sync::pgj::pending_children(&p.c);
    assert!(pending.iter().any(|s| s.info.device_id == "irmao-1"), "irmão não ficou pendente no pai");
    match child_apply_response(&ch.c, &ch.gk(), &bytes, true, NOW + 40).unwrap() {
        ChildOutcome::Joined(info) => assert!(info.has_siblings),
        other => panic!("esperava Joined, veio {other:?}"),
    }
    let role: String =
        ch.c.query_row("SELECT role FROM paired_devices WHERE device_id = 'irmao-1'", [], |r| r.get(0)).unwrap();
    assert_eq!(role, "CHILD");
}

#[test]
fn m34_cancel_clears_child_pending() {
    let p = parent();
    let inv = invite(&p);
    let ch = child("cancel");
    child_accept(&ch.c, &ch.keys, &inv.link, &inv.code, NOW).unwrap();
    assert!(child_pending(&ch.c).is_some());
    child_cancel(&ch.c);
    assert!(child_pending(&ch.c).is_none());
}

/// Ponta a ponta pela nuvem (WebDAV falso): pedido → pai lê → aprova → resposta publicada → filho entra.
#[test]
fn m34_cloud_roundtrip_via_webdav() {
    crate::sync::cloud::tests::rt().block_on(cloud_roundtrip());
}

async fn cloud_roundtrip() {
    use crate::sync::cloud::tests::FakeDav;
    use crate::sync::net::{SyncContext, SyncDb};
    use std::sync::Arc;

    let dav = FakeDav::start(None).await;
    let acc = CloudAccount::webdav(&dav.url(), "ana", "pw");
    let p = parent();
    let ch = child("cloud");
    let child_id = crate::sync::merge::local_device_id_from_conn(&ch.c);
    let inv = create_invite(&p.c, &p.keys, &acc, Some(&p.person), crate::sync::people::ROLE_DEPENDENT, NOW).unwrap();

    let parent_gk = ch.dir.join("parent_group_key.json");
    p.group.save_at(&parent_gk).unwrap();
    let parent_db = Arc::new(parking_lot::Mutex::new(p.c));
    let ctx_p = SyncContext {
        db: SyncDb::Isolated(Arc::clone(&parent_db)),
        keys: p.keys.clone(),
        live_keys: None,
        group_key_path: parent_gk,
        listen_port: 0,
        on_remote_change: None,
    };
    let child_gk = ch.gk();
    let child_keys = ch.keys.clone();
    let child_conn = Connection::open_in_memory().unwrap();
    crate::db::init_schema_on_conn(&child_conn).unwrap();
    set_cfg(&child_conn, "device_id", &child_id);
    let child_db = Arc::new(parking_lot::Mutex::new(child_conn));
    let ctx_c = SyncContext {
        db: SyncDb::Isolated(Arc::clone(&child_db)),
        keys: child_keys,
        live_keys: None,
        group_key_path: child_gk.clone(),
        listen_port: 0,
        on_remote_change: None,
    };

    // Código errado: nada vai para a nuvem.
    let wrong = if inv.code == "00000000" { "11111111" } else { "00000000" };
    assert_eq!(child_submit(&ctx_c, &inv.link, wrong, None, NOW).await.unwrap_err(), InviteError::WrongCode);
    assert!(dav.names("_group").is_empty());

    let pend = child_submit(&ctx_c, &inv.link, &inv.code, None, NOW + 1).await.unwrap();
    assert_eq!(pend.invite_id, inv.invite_id);
    assert!(dav.names("_group").contains(&join_file(&inv.invite_id)));
    // Sem resposta ainda.
    assert!(child_round(&ctx_c, NOW + 2).await.is_none());

    let backend = crate::sync::cloud::backend::CloudBackend::new(acc.clone(), None);
    assert_eq!(parent_round(&ctx_p, &backend, NOW + 3).await, 1);
    assert_eq!(parent_round(&ctx_p, &backend, NOW + 4).await, 0, "mesmo pedido não conta duas vezes");
    {
        let c = parent_db.lock();
        assert_eq!(pending_requests(&c, NOW + 4).len(), 1);
        parent_answer(&c, &p.keys, &p.group, HASH, &inv.invite_id, true, "Tablet", NOW + 5).unwrap();
    }
    parent_round(&ctx_p, &backend, NOW + 6).await;
    assert!(dav.names("_group").contains(&answer_file(&inv.invite_id)));
    assert!(parent_db.lock().query_row("SELECT answer_published FROM family_invites", [], |r| r.get::<_, i64>(0)).unwrap() == 1);

    match child_round(&ctx_c, NOW + 7).await {
        Some(ChildOutcome::Joined(_)) => {}
        other => panic!("esperava Joined, veio {other:?}"),
    }
    assert_eq!(cfg(&child_db.lock(), "app_mode"), "PARENTAL");
    assert_eq!(
        GroupKeyState::load_at(&child_gk).unwrap().unwrap().group_key.as_bytes(),
        p.group.group_key.as_bytes()
    );
}

#[test]
fn m35b_invite_approve_emits_family_member_for_other_guardians() {
    let p = parent();
    let inv = invite(&p);
    let ch = child("m35b");
    let child_id = crate::sync::merge::local_device_id_from_conn(&ch.c);
    let _ = request_and_answer(&p, &ch, &inv, true);
    let pj: String = p
        .c
        .query_row("SELECT payload_json FROM sync_journal_local WHERE payload_type = 'family_member'", [], |r| r.get(0))
        .unwrap();
    match serde_json::from_str::<crate::sync::journal::JournalPayload>(&pj).unwrap() {
        crate::sync::journal::JournalPayload::FamilyMember { member, .. } => {
            assert_eq!(member.device_id, child_id);
            assert_eq!(member.role, "CHILD");
            assert_eq!(member.person_id.as_deref(), Some(p.person.as_str()));
        }
        other => panic!("{other:?}"),
    }
    // Recusa não emite.
    let inv2 = invite(&p);
    let ch2 = child("m35b2");
    let _ = request_and_answer(&p, &ch2, &inv2, false);
    let n: i64 = p.c.query_row("SELECT COUNT(*) FROM sync_journal_local WHERE payload_type = 'family_member'", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 1);
}

// ---------------------------------------------------------------------------
// M3-5b: convite "Outro responsável".

fn guardian_setup() -> (Parent, String, DeviceKeys) {
    let p = parent();
    let mae = crate::sync::people::create_person(&p.c, "Mãe", crate::sync::people::ROLE_GUARDIAN, NOW).unwrap();
    let kf = DeviceKeys::generate().unwrap();
    crate::sync::merge::register_paired_device_full(&p.c, "FILHO-X", "Tablet", "CHILD", "android", None, &kf.public_keys(), NOW)
        .unwrap();
    crate::sync::people::assign_device(&p.c, "FILHO-X", Some(&p.person)).unwrap();
    (p, mae, kf)
}

#[test]
fn m35b_guardian_invite_person_must_be_guardian() {
    let (p, mae, _) = guardian_setup();
    let dep = p.person.clone();
    assert_eq!(
        create_invite(&p.c, &p.keys, &account(), Some(&dep), crate::sync::people::ROLE_GUARDIAN, NOW),
        Err(InviteError::PersonNotFound)
    );
    assert!(create_invite(&p.c, &p.keys, &account(), Some(&mae), crate::sync::people::ROLE_GUARDIAN, NOW).is_ok());
    assert!(create_invite(&p.c, &p.keys, &account(), None, crate::sync::people::ROLE_GUARDIAN, NOW).is_ok());
}

#[test]
fn m35b_guardian_join_needs_own_password_and_no_siblings() {
    let (p, mae, _) = guardian_setup();
    let inv = create_invite(&p.c, &p.keys, &account(), Some(&mae), crate::sync::people::ROLE_GUARDIAN, NOW).unwrap();
    let g = child("g-pw");
    assert_eq!(child_accept(&g.c, &g.keys, &inv.link, &inv.code, NOW + 10).err(), Some(InviteError::NeedsOwnPassword));
    assert!(child_accept_with_password(&g.c, &g.keys, &inv.link, &inv.code, Some("12"), NOW + 10).is_err());
    assert!(child_pending(&g.c).is_none());
    // Aparelho com irmãos ativos no "Meus aparelhos" não entra como responsável.
    let ks = DeviceKeys::generate().unwrap();
    crate::sync::merge::register_paired_device_full(&g.c, "IRMAO", "PC", "PEER", "linux", None, &ks.public_keys(), NOW).unwrap();
    assert_eq!(
        child_accept_with_password(&g.c, &g.keys, &inv.link, &inv.code, Some("senha-mae"), NOW + 10).err(),
        Some(InviteError::GuardianHasSiblings)
    );
}

#[test]
fn m35b_guardian_join_end_to_end() {
    let (p, mae, kf) = guardian_setup();
    let inv = create_invite(&p.c, &p.keys, &account(), Some(&mae), crate::sync::people::ROLE_GUARDIAN, NOW).unwrap();
    let g = child("g-ok");
    let gid = crate::sync::merge::local_device_id_from_conn(&g.c);
    let sub = child_accept_with_password(&g.c, &g.keys, &inv.link, &inv.code, Some("senha-mae"), NOW + 10).unwrap();
    assert_eq!(child_pending(&g.c).unwrap().role, crate::sync::people::ROLE_GUARDIAN);
    assert_eq!(parent_ingest_request(&p.c, &inv.invite_id, &sub.bytes, NOW + 20).unwrap(), IngestOutcome::New);
    assert_eq!(pending_requests(&p.c, NOW + 20)[0].role, crate::sync::people::ROLE_GUARDIAN);
    let (_, bytes) = parent_answer(&p.c, &p.keys, &p.group, HASH, &inv.invite_id, true, "PC da Mãe", NOW + 30).unwrap();

    // No primeiro responsável: a mãe é PARENT, da pessoa "Mãe", com a senha dela.
    let (role, person, hash): (String, Option<String>, Option<String>) = p
        .c
        .query_row(
            "SELECT role, person_id, guardian_password_hash FROM paired_devices WHERE device_id = ?1",
            [&gid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(role, "PARENT");
    assert_eq!(person.as_deref(), Some(mae.as_str()));
    assert!(crate::sync::auth::verify_guardian_password_hash(&hash.unwrap(), "senha-mae"));
    let pj: String = p
        .c
        .query_row("SELECT payload_json FROM sync_journal_local WHERE payload_type = 'family_member'", [], |r| r.get(0))
        .unwrap();
    match serde_json::from_str::<crate::sync::journal::JournalPayload>(&pj).unwrap() {
        crate::sync::journal::JournalPayload::FamilyMember { member, .. } => {
            assert_eq!(member.role, "PARENT");
            assert!(member.guardian_password_hash.is_some(), "filhos precisam da senha do 2º responsável");
        }
        other => panic!("{other:?}"),
    }

    // Na mãe: vira responsável com a própria senha, conhece o pai, o filho e as pessoas.
    assert!(matches!(child_apply_response(&g.c, &g.gk(), &bytes, false, NOW + 40).unwrap(), ChildOutcome::Joined(_)));
    assert_eq!(cfg(&g.c, "app_mode"), "PARENTAL");
    assert_eq!(cfg(&g.c, "device_role"), "PARENT");
    let own = crate::sync::auth::load_guardian_password_hash(&g.c).unwrap();
    assert!(crate::sync::auth::verify_guardian_password_hash(&own, "senha-mae"));
    let pid = crate::sync::merge::local_device_id_from_conn(&p.c);
    assert_eq!(crate::sync::merge::get_paired_device(&g.c, &pid).unwrap().unwrap().role, "PARENT");
    let f = crate::sync::merge::get_paired_device(&g.c, "FILHO-X").unwrap().unwrap();
    assert_eq!(f.role, "CHILD");
    assert_eq!(f.ed25519_public, kf.ed25519_public_bytes());
    let fp: Option<String> =
        g.c.query_row("SELECT person_id FROM paired_devices WHERE device_id = 'FILHO-X'", [], |r| r.get(0)).unwrap();
    assert_eq!(fp.as_deref(), Some(p.person.as_str()));
    let n: i64 = g.c.query_row("SELECT COUNT(*) FROM family_people", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 2);
    let saved = GroupKeyState::load_at(&g.gk()).unwrap().unwrap();
    assert_eq!(saved.group_key.as_bytes(), p.group.group_key.as_bytes());
}

#[test]
fn m35b_dependent_invite_never_makes_guardian() {
    // Senha mandada num convite de DEPENDENTE é ignorada: entra como CHILD.
    let p = parent();
    let inv = invite(&p);
    let ch = child("dep-pw");
    let cid = crate::sync::merge::local_device_id_from_conn(&ch.c);
    let sub = child_accept_with_password(&ch.c, &ch.keys, &inv.link, &inv.code, Some("qualquer"), NOW + 10).unwrap();
    parent_ingest_request(&p.c, &inv.invite_id, &sub.bytes, NOW + 20).unwrap();
    let (_, bytes) = parent_answer(&p.c, &p.keys, &p.group, HASH, &inv.invite_id, true, "Tab", NOW + 30).unwrap();
    assert_eq!(crate::sync::merge::get_paired_device(&p.c, &cid).unwrap().unwrap().role, "CHILD");
    child_apply_response(&ch.c, &ch.gk(), &bytes, false, NOW + 40).unwrap();
    assert_eq!(cfg(&ch.c, "device_role"), "CHILD");
}

// ---------------------------------------------------------------------------
// M3-4b (D5): Anti-Burla no PAI de desktop — a conta da nuvem só existe no Guard; ele monta o link.

struct FakeGuardStore {
    account: Option<CloudAccount>,
    password: &'static str,
    child: bool,
}

impl crate::sync::cloud::guard_ipc::PrivilegedCloudStore for FakeGuardStore {
    fn load_account(&self) -> Result<Option<CloudAccount>, crate::sync::SyncError> {
        Ok(self.account.clone())
    }
    fn save_account(&self, _a: &CloudAccount) -> Result<(), crate::sync::SyncError> {
        Ok(())
    }
    fn clear_account(&self) -> Result<(), crate::sync::SyncError> {
        Ok(())
    }
    fn save_hook(&self) -> crate::sync::cloud::backend::AccountSaveHook {
        std::sync::Arc::new(|_| Ok(()))
    }
    fn is_anti_cheat_active(&self) -> bool {
        true
    }
    fn is_parental_child(&self) -> bool {
        self.child
    }
    fn verify_guardian_password(&self, candidate: &str) -> bool {
        candidate == self.password
    }
    fn has_guardian_disconnect_entry(&self) -> bool {
        false
    }
}

fn guard_sealer<'a>(
    store: &'a FakeGuardStore,
    password: &'a str,
) -> impl Fn(&InvitePayload, &str) -> Result<String, InviteError> + 'a {
    move |payload, code| {
        use crate::sync::cloud::guard_ipc::{handle_cloud_ipc_with, CloudIpcRequest};
        let r = handle_cloud_ipc_with(
            CloudIpcRequest::CloudInviteLink {
                guardian_password: password.to_string(),
                payload_json: serde_json::to_string(payload).unwrap(),
                code: code.to_string(),
            },
            store,
        );
        if r.ok {
            Ok(r.message.unwrap_or_default())
        } else {
            Err(InviteError::Other(r.message.unwrap_or_default()))
        }
    }
}

#[test]
fn m34b_guard_seals_invite_with_its_account() {
    let p = parent();
    let store = FakeGuardStore { account: Some(account()), password: "senha-pai", child: false };
    let inv = create_invite_sealed_by(
        &p.c, &p.keys, Some(&p.person), crate::sync::people::ROLE_DEPENDENT, NOW, &guard_sealer(&store, "senha-pai"),
    )
    .unwrap();
    let opened = open_link(&inv.link, &inv.code, NOW + 1).unwrap();
    assert_eq!(opened.cloud_account, account(), "a conta vem do Guard");
    assert_eq!(open_invite_ids(&p.c, NOW + 1), vec![inv.invite_id.clone()]);
    // O fluxo segue igual: filho pede, pai aprova.
    let ch = child("m34b");
    let sub = child_accept(&ch.c, &ch.keys, &inv.link, &inv.code, NOW + 10).unwrap();
    assert_eq!(parent_ingest_request(&p.c, &inv.invite_id, &sub.bytes, NOW + 20).unwrap(), IngestOutcome::New);
}

#[test]
fn m34b_guard_refuses_wrong_password_child_or_no_account() {
    let p = parent();
    let ok_store = FakeGuardStore { account: Some(account()), password: "senha-pai", child: false };
    let dep = crate::sync::people::ROLE_DEPENDENT;
    // Senha errada: nada de convite (nem linha guardada).
    assert!(create_invite_sealed_by(&p.c, &p.keys, Some(&p.person), dep, NOW, &guard_sealer(&ok_store, "errada")).is_err());
    assert!(create_invite_sealed_by(&p.c, &p.keys, Some(&p.person), dep, NOW, &guard_sealer(&ok_store, "")).is_err());
    assert!(open_invite_ids(&p.c, NOW).is_empty());
    // Aparelho de filho: o Guard não entrega a conta.
    let child_store = FakeGuardStore { account: Some(account()), password: "senha-pai", child: true };
    assert!(create_invite_sealed_by(&p.c, &p.keys, Some(&p.person), dep, NOW, &guard_sealer(&child_store, "senha-pai")).is_err());
    // Sem conta no Guard.
    let empty = FakeGuardStore { account: None, password: "senha-pai", child: false };
    assert!(create_invite_sealed_by(&p.c, &p.keys, Some(&p.person), dep, NOW, &guard_sealer(&empty, "senha-pai")).is_err());
    // Payload adulterado (não é um convite): recusado.
    use crate::sync::cloud::guard_ipc::{handle_cloud_ipc_with, CloudIpcRequest};
    let r = handle_cloud_ipc_with(
        CloudIpcRequest::CloudInviteLink { guardian_password: "senha-pai".into(), payload_json: "{}".into(), code: "12345678".into() },
        &ok_store,
    );
    assert!(!r.ok);
    assert!(open_invite_ids(&p.c, NOW).is_empty());
}

#[test]
fn m34b_parent_own_password_valid_even_with_coguardian() {
    let p = parent();
    crate::sync::auth::store_guardian_password_hash(&p.c, &crate::sync::auth::hash_guardian_password("senha-pai").unwrap(), NOW)
        .unwrap();
    let km = DeviceKeys::generate().unwrap();
    crate::sync::merge::register_paired_device_full(&p.c, "MAE-1", "PC", "PARENT", "linux", None, &km.public_keys(), NOW).unwrap();
    crate::sync::auth::store_parent_guardian_password_hash(&p.c, "MAE-1", &crate::sync::auth::hash_guardian_password("senha-mae").unwrap())
        .unwrap();
    assert!(crate::sync::auth::verify_stored_guardian_password(&p.c, "senha-pai"), "a própria senha vale no aparelho do responsável");
    assert!(crate::sync::auth::verify_stored_guardian_password(&p.c, "senha-mae"));
    assert!(!crate::sync::auth::verify_stored_guardian_password(&p.c, "outra"));
}
