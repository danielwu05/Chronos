//! PB-5: filho sem responsável vira autocontrole. O último responsável, ao sair, assina uma prova com o id do filho; os
//! Guards (Linux e Windows) conferem essa prova com a chave que já tinham na foto protegida do banco.
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::sync::keys::DeviceKeys;
use crate::sync::net::SyncContext;
use crate::sync::SyncError;

pub const CFG_PROOF: &str = "guardian_release_proof";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseProof {
    pub guardian_id: String,
    pub child_id: String,
    pub at_utc: i64,
    pub sig_hex: String,
}

fn signing_bytes(guardian_id: &str, child_id: &str, at_utc: i64) -> Vec<u8> {
    let mut msg = b"chronos-guardian-release-v1\0".to_vec();
    for id in [guardian_id, child_id] {
        msg.extend_from_slice(&(id.len() as u32).to_be_bytes());
        msg.extend_from_slice(id.as_bytes());
    }
    msg.extend_from_slice(&at_utc.to_be_bytes());
    msg
}

impl ReleaseProof {
    pub fn sign(keys: &DeviceKeys, guardian_id: &str, child_id: &str, at_utc: i64) -> Self {
        let sig = keys.sign(&signing_bytes(guardian_id, child_id, at_utc));
        Self {
            guardian_id: guardian_id.into(),
            child_id: child_id.into(),
            at_utc,
            sig_hex: crate::sync::journal::encode_hex(&sig),
        }
    }

    pub fn verify(&self, guardian_ed25519: &[u8; 32], child_id: &str) -> bool {
        let Ok(key) = ed25519_dalek::VerifyingKey::from_bytes(guardian_ed25519) else { return false };
        let sig: Option<[u8; 64]> =
            crate::sync::journal::decode_hex_vec(&self.sig_hex).ok().and_then(|v| v.try_into().ok());
        let Some(sig) = sig else { return false };
        self.child_id == child_id
            && key
                .verify_strict(
                    &signing_bytes(&self.guardian_id, &self.child_id, self.at_utc),
                    &ed25519_dalek::Signature::from_bytes(&sig),
                )
                .is_ok()
    }
}

fn set(conn: &Connection, key: &str, value: &str, now_utc: i64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
        rusqlite::params![key, value, now_utc],
    )?;
    Ok(())
}

/// Filho cujo último responsável saiu: regras ficam (editáveis), Anti-Burla desligado (Nuke vai até o fim), modo
/// pessoal. Com o Anti-Burla ligado exige a prova (`proof`), senão o Guard desfaria a mudança. `Ok(true)` = liberado.
/// A prova já vem conferida por quem chama.
pub fn release_orphan_child(conn: &Connection, proof: Option<&ReleaseProof>, now_utc: i64) -> rusqlite::Result<bool> {
    use crate::sync::merge::{local_anti_cheat_active, local_app_mode, local_device_role};
    let is_child = local_app_mode(conn).eq_ignore_ascii_case("PARENTAL")
        && local_device_role(conn).eq_ignore_ascii_case("CHILD");
    let guardians: i64 = conn.query_row(
        "SELECT COUNT(*) FROM paired_devices WHERE UPPER(role) = 'PARENT' AND revoked = 0",
        [],
        |r| r.get(0),
    )?;
    let ab_active = local_anti_cheat_active(conn, now_utc);
    if !is_child || guardians > 0 || (ab_active && proof.is_none()) {
        return Ok(false);
    }
    // Tudo junto: o Guard lê o banco a qualquer momento e não pode ver a mudança pela metade.
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    if let Some(p) = proof {
        set(&tx, CFG_PROOF, &serde_json::to_string(p).unwrap_or_default(), now_utc)?;
    }
    tx.execute("UPDATE rules SET mode = 'SELF_CONTROL' WHERE COALESCE(guardian_managed, 0) = 1", [])?;
    tx.execute("UPDATE rules SET guardian_managed = 0, origin_device_id = NULL", [])?;
    set(&tx, "app_mode", "SELF_CONTROL", now_utc)?;
    set(&tx, "device_role", "NONE", now_utc)?;
    set(&tx, "guardian_password_hash", "", now_utc)?;
    let nuke: Option<String> = tx
        .query_row("SELECT value FROM app_config WHERE key = 'anti_cheat_mode'", [], |r| r.get(0))
        .ok();
    if !(ab_active && nuke.as_deref() == Some("NUKE")) {
        set(&tx, "anti_cheat_mode", "OFF", now_utc)?;
        set(&tx, "anti_cheat_nuke_until_utc", "0", now_utc)?;
    }
    tx.commit()?;
    Ok(true)
}

/// A conta da nuvem que o filho usa é do responsável: apagar assim que o Guard deixar (logo depois da saída ele ainda
/// pode estar com o Anti-Burla ligado). Enquanto a marca existir, este aparelho não usa a nuvem.
const CFG_DROP_CLOUD: &str = "guardian_release_drop_cloud";

/// O responsável `guardian_id` saiu. `proof` só vale se for dele, para este filho e depois do pareamento.
/// Sem prova válida, com o Anti-Burla ligado e sem outro responsável, recusa: o vínculo (e a senha dele) fica, senão o
/// filho ficaria preso sem ninguém para desligar. `Ok(true)` = filho liberado.
pub fn guardian_left(
    conn: &Connection,
    guardian: &crate::sync::merge::PairedDevice,
    group_key_path: &std::path::Path,
    proof: Option<&ReleaseProof>,
    now_utc: i64,
) -> Result<bool, SyncError> {
    use crate::sync::merge::*;
    let local_id = local_device_id_from_conn(conn);
    let proof = proof.filter(|p| {
        p.guardian_id == guardian.device_id
            && p.at_utc >= guardian.paired_at_utc
            && p.verify(&guardian.ed25519_public, &local_id)
    });
    let is_child = local_app_mode(conn).eq_ignore_ascii_case("PARENTAL")
        && local_device_role(conn).eq_ignore_ascii_case("CHILD");
    let last = !list_paired_devices(conn)?
        .iter()
        .any(|d| !d.revoked && d.device_id != guardian.device_id && d.role.eq_ignore_ascii_case("PARENT"));
    if is_child && last && proof.is_none() && local_anti_cheat_active(conn, now_utc) {
        return Err(SyncError::Unauthorized(
            "Anti-Burla ativo neste aparelho: atualize o Chronos do responsável para desparear.".into(),
        ));
    }
    if !last {
        // Segue com os outros responsáveis: a chave do grupo é a mesma deles, trocar cortaria a sincronização.
        remove_paired_device(conn, &guardian.device_id)?;
        return Ok(false);
    }
    let _ = unpair_device_and_rotate(conn, &guardian.device_id, group_key_path)?;
    let released = release_orphan_child(conn, proof, now_utc)?;
    if released {
        set(conn, CFG_DROP_CLOUD, "1", now_utc)?;
    }
    Ok(released)
}

/// Depois de `guardian_left` = true, FORA da trava do banco: avisa o Guard e apaga a conta do responsável.
pub fn finish_release(ctx: &SyncContext, now_utc: i64) {
    #[cfg(target_os = "windows")]
    if !crate::profile::is_dev() {
        let _ = crate::platform::windows::guard::guard_ab_released(None);
    }
    if matches!(ctx.db, crate::sync::net::SyncDb::Global) {
        crate::local_api::sync_linux_pac_and_guard_on_ab_change(false);
    }
    let _ = drop_guardian_cloud(ctx, now_utc);
}

/// `true` = ainda há conta do responsável para apagar (não sincronizar com ela).
pub fn drop_guardian_cloud(ctx: &SyncContext, now_utc: i64) -> bool {
    let pending = ctx
        .db
        .with_conn(|c| Ok(c.query_row("SELECT value FROM app_config WHERE key = ?1", [CFG_DROP_CLOUD], |r| r.get::<_, String>(0)).is_ok()))
        .unwrap_or(false);
    if !pending {
        return false;
    }
    let keys = ctx.device_keys();
    let dropped = ctx.db.with_conn(|c| crate::sync::cloud::disconnect_account(c, &keys, &ctx.group_key_path, now_utc)).is_ok();
    let guard_kept = !cfg!(target_os = "android")
        && crate::sync::cloud::guard_ipc::default_guard_client().status().is_ok_and(|s| s.connected);
    if dropped && !guard_kept {
        let _ = ctx.db.with_conn(|c| Ok(c.execute("DELETE FROM app_config WHERE key = ?1", [CFG_DROP_CLOUD])?));
        return false;
    }
    true
}

/// Nome do arquivo da prova na pasta do grupo (filho que estava sem rede quando o responsável saiu).
pub fn cloud_file(guardian_id: &str, child_id: &str) -> String {
    format!("release_{guardian_id}_{child_id}.json")
}

/// Responsável: deixa a prova na nuvem para o filho que não respondeu na rede local.
pub async fn publish_to_cloud(ctx: &SyncContext, proof: &ReleaseProof, now_utc: i64) {
    let Ok(Some(backend)) = crate::sync::cloud::resolve_cloud_backend(&ctx.db, &ctx.group_key_path, now_utc) else {
        return;
    };
    let Ok(bytes) = serde_json::to_vec(proof) else { return };
    let file = cloud_file(&proof.guardian_id, &proof.child_id);
    let put = backend.put(crate::sync::registry::GROUP_FOLDER, &file, bytes);
    let _ = tokio::time::timeout(std::time::Duration::from_secs(20), put).await;
}

/// Responsável saindo da família: deixa a prova na nuvem para cada filho.
pub async fn publish_leave(ctx: &SyncContext, now_utc: i64) {
    use crate::sync::merge::*;
    let Ok((local_id, children)) = ctx.db.with_conn(|c| {
        let all = list_paired_devices(c)?;
        let children: Vec<_> = all.into_iter().filter(|d| !d.revoked && d.role.eq_ignore_ascii_case("CHILD")).collect();
        Ok((local_device_id_from_conn(c), children))
    }) else {
        return;
    };
    let keys = ctx.device_keys();
    for child in children {
        publish_to_cloud(ctx, &ReleaseProof::sign(&keys, &local_id, &child.device_id, now_utc), now_utc).await;
    }
}

/// Filho: algum responsável deixou a prova de saída na nuvem? `true` = liberado agora.
pub async fn check_cloud(ctx: &SyncContext, backend: &crate::sync::cloud::backend::CloudBackend, now_utc: i64) -> bool {
    use crate::sync::merge::*;
    let Ok((local_id, guardians)) = ctx.db.with_conn(|c| {
        let child = local_device_role(c).eq_ignore_ascii_case("CHILD");
        let all = if child { list_paired_devices(c)? } else { Vec::new() };
        let guardians: Vec<_> = all.into_iter().filter(|d| !d.revoked && d.role.eq_ignore_ascii_case("PARENT")).collect();
        Ok((local_device_id_from_conn(c), guardians))
    }) else {
        return false;
    };
    for g in guardians {
        let file = cloud_file(&g.device_id, &local_id);
        let Ok(bytes) = backend.get(crate::sync::registry::GROUP_FOLDER, &file).await else { continue };
        let Ok(proof) = serde_json::from_slice::<ReleaseProof>(&bytes) else { continue };
        // A nuvem não autentica quem gravou: aqui só a prova assinada conta (e nunca uma de antes de parear de novo).
        if proof.guardian_id != g.device_id || proof.at_utc < g.paired_at_utc || !proof.verify(&g.ed25519_public, &local_id) {
            continue;
        }
        let released = ctx.db.with_conn(|c| guardian_left(c, &g, &ctx.group_key_path, Some(&proof), now_utc));
        if released.unwrap_or(false) {
            finish_release(ctx, now_utc);
            return true;
        }
    }
    false
}

#[cfg(test)]
#[path = "guardian_release_tests.rs"]
pub(crate) mod tests;
