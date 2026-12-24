use std::path::{Path, PathBuf};

use rusqlite::Connection;

use super::*;
use crate::rules_vault::{guard_db_cycle, DbGuardOutcome};
use crate::sync::merge::register_paired_device;

const NOW: i64 = 1_797_000_000;
const CHILD: &str = "DEV-FILHO";
const DAD: &str = "DEV-PAI";

pub(crate) struct Env {
    dir: PathBuf,
    dad: DeviceKeys,
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Env {
    /// Filho pareado com o pai, regra do pai e Anti-Burla no modo `ab`; o Guard já tirou a foto.
    pub(crate) fn new(name: &str, ab: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("chronos_pb5_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let env = Self { dir, dad: DeviceKeys::generate().unwrap() };
        let c = env.conn();
        crate::db::init_schema_on_conn(&c).unwrap();
        for (k, v) in [
            ("device_id", CHILD),
            ("app_mode", "PARENTAL"),
            ("device_role", "CHILD"),
            ("anti_cheat_mode", ab),
            ("anti_cheat_nuke_until_utc", &(NOW + 3600).to_string()),
        ] {
            set(&c, k, v);
        }
        register_paired_device(&c, DAD, "Pai", "PARENT", &env.dad.public_keys(), NOW - 1000).unwrap();
        c.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, updated_at_utc, target_type, guardian_managed)
             VALUES ('r1', 'Jogos', 600, 0, 'PARENTAL', 1, 'GROUP', 1)",
            [],
        )
        .unwrap();
        env.cycle(NOW);
        env
    }
    pub(crate) fn db(&self) -> PathBuf {
        self.dir.join("chronos.db")
    }
    fn conn(&self) -> Connection {
        Connection::open(self.db()).unwrap()
    }
    fn cycle(&self, now: i64) -> DbGuardOutcome {
        guard_db_cycle(Path::new(&self.dir.join("foto.json")), &self.db(), now, true, 0).unwrap()
    }
    pub(crate) fn proof(&self) -> ReleaseProof {
        ReleaseProof::sign(&self.dad, DAD, CHILD, NOW + 5)
    }
    /// O que o app grava quando o pai sai.
    pub(crate) fn leave(&self, proof: Option<&ReleaseProof>) -> bool {
        let c = self.conn();
        crate::sync::merge::remove_paired_device(&c, DAD).unwrap();
        release_orphan_child(&c, proof, NOW + 5).unwrap()
    }
    /// O que um filho mal-intencionado gravaria direto no banco com uma prova qualquer.
    pub(crate) fn forge(&self, proof: &ReleaseProof) {
        let c = self.conn();
        c.execute("DELETE FROM paired_devices", []).unwrap();
        for (k, v) in [
            ("app_mode", "SELF_CONTROL"),
            ("device_role", "NONE"),
            ("anti_cheat_mode", "OFF"),
            (CFG_PROOF, &serde_json::to_string(proof).unwrap()),
        ] {
            set(&c, k, v);
        }
    }
    fn state(&self) -> (String, String, String) {
        let c = self.conn();
        (get(&c, "app_mode"), get(&c, "device_role"), get(&c, "anti_cheat_mode"))
    }
}

fn set(c: &Connection, k: &str, v: &str) {
    c.execute(
        "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, 1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [k, v],
    )
    .unwrap();
}

fn get(c: &Connection, k: &str) -> String {
    c.query_row("SELECT value FROM app_config WHERE key = ?1", [k], |r| r.get(0)).unwrap_or_default()
}

fn st(a: &str, b: &str, c: &str) -> (String, String, String) {
    (a.into(), b.into(), c.into())
}

#[test]
fn pb5_proof_is_bound_to_guardian_and_child() {
    let (dad, other) = (DeviceKeys::generate().unwrap(), DeviceKeys::generate().unwrap());
    let p = ReleaseProof::sign(&dad, DAD, CHILD, NOW);
    let key = dad.public_keys().ed25519_public;
    assert!(p.verify(&key, CHILD));
    assert!(!p.verify(&key, "DEV-IRMAO"), "prova do irmão não serve");
    assert!(!p.verify(&other.public_keys().ed25519_public, CHILD));
    assert!(!ReleaseProof { at_utc: NOW + 1, ..p.clone() }.verify(&key, CHILD), "data alterada");
    assert!(!ReleaseProof { sig_hex: "zz".into(), ..p }.verify(&key, CHILD));
}

#[test]
fn pb5_last_guardian_leaving_frees_the_child_and_the_guard_accepts() {
    let env = Env::new("ok", "CHALLENGE");
    assert!(env.leave(Some(&env.proof())));
    assert_eq!(env.state(), st("SELF_CONTROL", "NONE", "OFF"));
    let c = env.conn();
    let rule = || c.query_row("SELECT mode, guardian_managed, daily_quota_seconds FROM rules", [], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?)));
    assert_eq!(rule().unwrap(), ("SELF_CONTROL".into(), 0, 600), "a regra fica");
    // Apaga a regra antes de o Guard olhar: não pode voltar tudo para o modo parental.
    c.execute("DELETE FROM rules", []).unwrap();
    let out = env.cycle(NOW + 10);
    assert!(!out.restored && out.violations.is_empty(), "{out:?}");
    assert!(out.guardian_released, "o Guard do Windows precisa saber que liberou");
    assert_eq!(env.state(), st("SELF_CONTROL", "NONE", "OFF"));
    assert!(!env.cycle(NOW + 15).guardian_released, "só avisa uma vez");
}

#[test]
fn pb5_forged_or_replayed_proof_is_restored() {
    let env = Env::new("forge", "CHALLENGE");
    let me = DeviceKeys::generate().unwrap();
    let old = ReleaseProof::sign(&env.dad, DAD, CHILD, NOW - 2000);
    for (what, p) in [
        ("chave do próprio filho", ReleaseProof::sign(&me, DAD, CHILD, NOW + 5)),
        ("prova do irmão", ReleaseProof::sign(&env.dad, DAD, "DEV-IRMAO", NOW + 5)),
        ("prova de antes de parear de novo", old),
        ("responsável desconhecido", ReleaseProof::sign(&me, "DEV-X", CHILD, NOW + 5)),
    ] {
        env.forge(&p);
        let out = env.cycle(NOW + 10);
        assert!(out.restored && !out.guardian_released, "{what}: {out:?}");
        assert_eq!(env.state(), st("PARENTAL", "CHILD", "CHALLENGE"), "{what}");
        register_paired_device(&env.conn(), DAD, "Pai", "PARENT", &env.dad.public_keys(), NOW - 1000).unwrap();
        env.cycle(NOW + 11);
    }
}

#[test]
fn pb5_another_active_guardian_keeps_the_child() {
    let env = Env::new("dois", "CHALLENGE");
    let mom = DeviceKeys::generate().unwrap();
    register_paired_device(&env.conn(), "DEV-MAE", "Mãe", "PARENT", &mom.public_keys(), NOW).unwrap();
    env.cycle(NOW + 1);
    assert!(!env.leave(Some(&env.proof())));
    assert_eq!(env.state(), st("PARENTAL", "CHILD", "CHALLENGE"));
    // Mesmo gravado à força, o Guard recusa: a mãe ainda está lá.
    let c = env.conn();
    for (k, v) in [("app_mode", "SELF_CONTROL"), ("device_role", "NONE"), ("anti_cheat_mode", "OFF")] {
        set(&c, k, v);
    }
    set(&c, CFG_PROOF, &serde_json::to_string(&env.proof()).unwrap());
    assert!(env.cycle(NOW + 10).restored);
}

#[test]
fn pb5_nuke_runs_to_the_end() {
    let env = Env::new("nuke", "NUKE");
    assert!(env.leave(Some(&env.proof())));
    assert_eq!(env.state(), st("SELF_CONTROL", "NONE", "NUKE"));
    let out = env.cycle(NOW + 10);
    assert!(!out.restored, "{out:?}");
    set(&env.conn(), "anti_cheat_mode", "OFF");
    assert!(env.cycle(NOW + 20).restored, "desligar o Nuke antes da hora continua sendo burla");
    assert_eq!(env.state(), st("SELF_CONTROL", "NONE", "NUKE"));
}

#[test]
fn pb5_guardian_on_an_old_version_sends_no_proof() {
    let on = Env::new("velho_ab", "CHALLENGE");
    assert!(!on.leave(None));
    assert_eq!(on.state(), st("PARENTAL", "CHILD", "CHALLENGE"), "sem prova e com Anti-Burla: a senha ainda desliga");
    let off = Env::new("velho_off", "OFF");
    assert!(off.leave(None));
    assert_eq!(off.state(), st("SELF_CONTROL", "NONE", "OFF"));
}

#[test]
fn pb5_only_a_child_is_released() {
    let env = Env::new("naofilho", "CHALLENGE");
    set(&env.conn(), "device_role", "PARENT");
    assert!(!env.leave(Some(&env.proof())));
    assert_eq!(env.state(), st("PARENTAL", "PARENT", "CHALLENGE"));
}

/// Responsável numa versão sem a prova, filho com Anti-Burla: a saída é recusada e o vínculo fica, porque é na linha
/// dele que está a senha que desliga o Anti-Burla.
#[test]
fn pb5_without_proof_under_anti_cheat_the_guardian_and_password_stay() {
    let env = Env::new("recusa", "CHALLENGE");
    let c = env.conn();
    let dad = crate::sync::merge::get_paired_device(&c, DAD).unwrap().unwrap();
    let key = env.dir.join("grupo.json");
    let forged = ReleaseProof::sign(&DeviceKeys::generate().unwrap(), DAD, CHILD, NOW + 5);
    for proof in [None, Some(&forged)] {
        assert!(guardian_left(&c, &dad, &key, proof, NOW + 5).is_err());
        assert!(crate::sync::merge::get_paired_device(&c, DAD).unwrap().is_some_and(|d| !d.revoked));
        assert_eq!(env.state(), st("PARENTAL", "CHILD", "CHALLENGE"));
    }
    assert!(guardian_left(&c, &dad, &key, Some(&env.proof()), NOW + 5).unwrap());
    assert_eq!(env.state(), st("SELF_CONTROL", "NONE", "OFF"));
}
