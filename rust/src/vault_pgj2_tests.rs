//! PGJ-2 (Claude 14/12): Anti-Burla Parental no cofre (L). Filho em controle parental só desliga com a senha do
//! responsável; o desafio do próprio filho não serve mais; Nuke continua até o fim; quem não é filho usa o desafio.
use std::collections::BTreeMap;

use crate::vault::{unlock_decision, Snapshot};

const NOW: i64 = 1_797_000_000;

fn snap(pairs: &[(&str, &str)]) -> Snapshot {
    let mut config = BTreeMap::new();
    for (k, v) in pairs {
        config.insert(k.to_string(), v.to_string());
    }
    Snapshot { config, ..Default::default() }
}

fn child(mode: &str) -> Snapshot {
    snap(&[
        ("app_mode", "PARENTAL"),
        ("device_role", "CHILD"),
        ("anti_cheat_mode", mode),
        ("anti_cheat_nuke_until_utc", &(NOW + 3600).to_string()),
        ("anti_cheat_current_text", "texto do desafio"),
    ])
}

#[test]
fn pgj2_child_challenge_is_refused_guardian_password_accepted() {
    let s = child("CHALLENGE");
    assert!(unlock_decision(&s, NOW, Some("texto do desafio"), None).is_err(), "desafio do filho não desliga mais");
    assert!(unlock_decision(&s, NOW, None, Some(false)).is_err(), "senha errada");
    assert!(unlock_decision(&s, NOW, None, Some(true)).is_ok(), "senha do responsável desliga");
}

#[test]
fn pgj2_nuke_runs_to_the_end_even_for_the_guardian() {
    let s = child("NUKE");
    assert!(unlock_decision(&s, NOW, None, Some(true)).is_err());
    assert!(unlock_decision(&s, NOW + 7200, None, Some(true)).is_ok(), "Nuke vencido: libera");
}

#[test]
fn pgj2_self_control_and_parent_device_keep_the_challenge() {
    for s in [
        snap(&[("app_mode", "SELF_CONTROL"), ("anti_cheat_mode", "CHALLENGE"), ("anti_cheat_current_text", "abc")]),
        snap(&[
            ("app_mode", "PARENTAL"),
            ("device_role", "PARENT"),
            ("anti_cheat_mode", "CHALLENGE"),
            ("anti_cheat_current_text", "abc"),
        ]),
    ] {
        assert!(unlock_decision(&s, NOW, Some("abc"), None).is_ok());
        assert!(unlock_decision(&s, NOW, Some("errado"), None).is_err());
        assert!(unlock_decision(&s, NOW, None, Some(true)).is_err(), "senha do responsável não vale fora do filho");
    }
}

#[test]
fn pgj2_inactive_ab_always_ok_and_missing_role_is_not_child() {
    let off = snap(&[("app_mode", "PARENTAL"), ("device_role", "CHILD"), ("anti_cheat_mode", "OFF")]);
    assert!(unlock_decision(&off, NOW, None, None).is_ok());
    // dado antigo sem device_role: não trata como filho (mantém o desafio)
    let old = snap(&[("app_mode", "PARENTAL"), ("anti_cheat_mode", "CHALLENGE"), ("anti_cheat_current_text", "abc")]);
    assert!(unlock_decision(&old, NOW, Some("abc"), None).is_ok());
}
