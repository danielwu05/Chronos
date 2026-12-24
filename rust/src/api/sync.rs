use std::collections::BTreeMap;

use crate::api::simple::{trigger_daemon_nudge, ActionFeedback, InstalledAppDto};
use crate::db;
use crate::sync;

#[derive(Debug, Clone)]
pub struct PairingSessionDto {
    pub active: bool,
    pub session_id: String,
    pub pin_code: String,
    pub formatted_pin: String,
    pub word_code: String,
    pub qr_payload: String,
    pub addresses: Vec<String>,
    pub expires_at_utc: i64,
    pub lockout_remaining_secs: i64,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PairedDeviceDto {
    pub device_id: String,
    pub display_name: String,
    pub role: String,
    pub platform: String,
    pub peer_addr: Option<String>,
    pub paired_at_utc: i64,
    pub last_seen_utc: i64,
    pub last_seq_applied: u64,
    pub last_sync_status: String,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DiscoveredPeerDto {
    pub device_id: String,
    pub display_name: String,
    pub role: String,
    pub platform: String,
    pub addresses: Vec<String>,
    pub last_seen_utc: i64,
}

#[derive(Debug, Clone)]
pub struct SyncStatusDto {
    pub device_id: String,
    pub app_mode: String,
    pub device_role: String,
    pub is_paired: bool,
    pub sync_port: u16,
    pub server_listening: bool,
    pub local_addresses: Vec<String>,
    pub last_sync_utc: i64,
    pub key_epoch: u64,
    pub paired_devices: Vec<PairedDeviceDto>,
    pub discovered_peers: Vec<DiscoveredPeerDto>,
}

#[derive(Debug, Clone)]
pub struct ChildRuleUsageDto {
    pub entity_id: String,
    pub display_name: String,
    pub target_type: String,
    pub daily_quota_seconds: i64,
    pub consumed_today_seconds: i64,
    pub is_blocked_completely: bool,
    pub updated_at_utc: i64,
}

#[derive(Debug, Clone)]
pub struct ChildDeviceOverviewDto {
    pub device_id: String,
    pub display_name: String,
    pub platform: String,
    pub peer_addr: Option<String>,
    pub last_seen_utc: i64,
    pub last_sync_status: String,
    pub last_error: Option<String>,
    pub today_attempts_count: i64,
    pub rules_usage: Vec<ChildRuleUsageDto>,
    /// VERSION-COMPAT: versão do app no aparelho do filho ("" = não anuncia).
    pub app_version: String,
    pub needs_update: bool,
}

fn empty_pairing_session(lockout: i64, error: Option<String>) -> PairingSessionDto {
    PairingSessionDto {
        active: false,
        session_id: String::new(),
        pin_code: String::new(),
        formatted_pin: String::new(),
        word_code: String::new(),
        qr_payload: String::new(),
        addresses: Vec::new(),
        expires_at_utc: 0,
        lockout_remaining_secs: lockout,
        error,
    }
}

fn session_to_dto(s: sync::pairing::ActivePairingSession, lockout: i64) -> PairingSessionDto {
    let formatted_pin = sync::auth::format_pairing_pin(&s.pin_code);
    PairingSessionDto {
        active: true,
        session_id: s.session_id,
        pin_code: s.pin_code,
        formatted_pin,
        word_code: s.word_code,
        qr_payload: s.qr_payload,
        addresses: s.addresses,
        expires_at_utc: s.expires_at_utc,
        lockout_remaining_secs: lockout,
        error: None,
    }
}

pub fn start_child_pairing() -> PairingSessionDto {
    let lockout = db::try_get_conn()
        .map(|m| {
            let conn = m.lock();
            sync::pairing::pairing_lockout_remaining_secs(&conn, crate::trusted_time::now_secs())
        })
        .unwrap_or(0);
    match sync::service::start_child_pairing() {
        Ok(s) => session_to_dto(s, lockout),
        Err(e) => empty_pairing_session(lockout, Some(e.to_string())),
    }
}

pub fn regenerate_child_pairing() -> PairingSessionDto {
    let lockout = db::try_get_conn()
        .map(|m| {
            let conn = m.lock();
            sync::pairing::pairing_lockout_remaining_secs(&conn, crate::trusted_time::now_secs())
        })
        .unwrap_or(0);
    match sync::service::regenerate_child_pairing() {
        Ok(s) => session_to_dto(s, lockout),
        Err(e) => empty_pairing_session(lockout, Some(e.to_string())),
    }
}

pub fn stop_child_pairing() -> ActionFeedback {
    match sync::service::stop_child_pairing() {
        Ok(()) => ActionFeedback {
            success: true,
            message: String::new(),
        },
        Err(e) => ActionFeedback {
            success: false,
            message: e.to_string(),
        },
    }
}

pub fn pair_with_child(
    qr_or_code: String,
    manual_address: Option<String>,
    guardian_password: String,
) -> ActionFeedback {
    match sync::service::pair_with_child(&qr_or_code, manual_address.as_deref(), &guardian_password)
    {
        Ok(out) => {
            trigger_daemon_nudge();
            let label = if out.child_display_name.trim().is_empty() {
                out.child_device_id
            } else {
                format!("{} ({})", out.child_display_name, out.child_device_id)
            };
            ActionFeedback {
                success: true,
                message: format!("Pareado com {label} com sucesso!"),
            }
        }
        Err(e) => ActionFeedback {
            success: false,
            message: e.to_string(),
        },
    }
}

pub fn get_sync_status() -> SyncStatusDto {
    let svc = sync::service::sync_status_snapshot();
    let key_epoch = sync::keys::GroupKeyState::load_in_vault()
        .ok()
        .flatten()
        .map(|g| g.key_epoch)
        .unwrap_or(0);

    let (device_id, app_mode, device_role, is_paired, paired_devices) = if let Some(m) =
        db::try_get_conn()
    {
        let conn = m.lock();
        let dev_id = sync::merge::local_device_id_from_conn(&conn);
        let mode = sync::merge::local_app_mode(&conn);
        let role = sync::merge::local_device_role(&conn);
        let paired = sync::merge::list_paired_devices(&conn)
            .unwrap_or_default()
            .into_iter()
            .filter(|d| !d.revoked)
            .map(|d| PairedDeviceDto {
                device_id: d.device_id,
                display_name: d.display_name,
                role: d.role,
                platform: d.platform,
                peer_addr: d.peer_addr,
                paired_at_utc: d.paired_at_utc,
                last_seen_utc: d.last_seen_utc,
                last_seq_applied: d.last_seq_applied,
                last_sync_status: d.last_sync_status,
                last_error: d.last_error,
            })
            .collect::<Vec<_>>();
        let is_p = !paired.is_empty()
            || conn
                .query_row(
                    "SELECT value FROM app_config WHERE key = 'is_paired'",
                    [],
                    |r| r.get::<_, String>(0),
                )
                .ok()
                .is_some_and(|v| v == "true");
        (dev_id, mode, role, is_p, paired)
    } else {
        (
            "DEV-0001".to_string(),
            "SELF_CONTROL".to_string(),
            "NONE".to_string(),
            false,
            Vec::new(),
        )
    };

    let discovered_peers = sync::service::list_discovered_peers()
        .into_iter()
        .map(|p| DiscoveredPeerDto {
            device_id: p.device_id,
            display_name: p.display_name,
            role: p.role,
            platform: p.platform,
            addresses: p.addresses,
            last_seen_utc: p.last_seen_utc,
        })
        .collect();

    SyncStatusDto {
        device_id,
        app_mode,
        device_role,
        is_paired,
        sync_port: svc.port,
        server_listening: svc.server_listening,
        local_addresses: svc.local_addresses,
        last_sync_utc: svc.last_sync_utc,
        key_epoch,
        paired_devices,
        discovered_peers,
    }
}

pub fn sync_now() -> ActionFeedback {
    match sync::service::sync_now() {
        Ok(sum) => {
            if sum.peers_synced == 0 && sum.peers_failed == 0 {
                if let Some(err) = sum.last_error {
                    ActionFeedback {
                        success: false,
                        message: err,
                    }
                } else if sum.cloud_synced {
                    ActionFeedback {
                        success: true,
                        message: format!(
                            "Nuvem sincronizada ({} enviado(s), {} recebido(s)).",
                            sum.sent_entries, sum.received_entries
                        ),
                    }
                } else {
                    ActionFeedback {
                        success: true,
                        message: "Nenhum dispositivo pareado para sincronizar.".to_string(),
                    }
                }
            } else if sum.peers_synced > 0 {
                if let Some(err) = sum.last_error {
                    ActionFeedback {
                        success: false,
                        message: err,
                    }
                } else {
                    ActionFeedback {
                        success: true,
                        message: format!(
                            "Sincronizado com {} dispositivo(s) ({} enviado(s), {} recebido(s)).",
                            sum.peers_synced, sum.sent_entries, sum.received_entries
                        ),
                    }
                }
            } else {
                ActionFeedback {
                    success: false,
                    message: sum
                        .last_error
                        .unwrap_or_else(|| "Não foi possível alcançar o dispositivo pareado.".to_string()),
                }
            }
        }
        Err(e) => ActionFeedback {
            success: false,
            message: e.to_string(),
        },
    }
}

pub fn update_paired_device_address(device_id: String, address: String) -> ActionFeedback {
    let Some(m) = db::try_get_conn() else {
        return ActionFeedback {
            success: false,
            message: "Banco de dados não inicializado.".to_string(),
        };
    };
    let clean = address.trim();
    let res = {
        let conn = m.lock();
        sync::merge::update_paired_device_addr(&conn, &device_id, clean)
    };
    match res {
        Ok(()) => {
            sync::service::notify_local_change();
            ActionFeedback {
                success: true,
                message: "Endereço atualizado.".to_string(),
            }
        }
        Err(e) => ActionFeedback {
            success: false,
            message: e.to_string(),
        },
    }
}

pub fn unpair_device(device_id: String, guardian_password: Option<String>) -> ActionFeedback {
    match sync::service::unpair_device(&device_id, guardian_password.as_deref()) {
        Ok(notified) => {
            trigger_daemon_nudge();
            // Responsável com outro responsável na família: o filho não sai, só troca de mãos.
            let stays = db::try_get_conn().is_some_and(|m| sync::family_sync::can_leave_family(&m.lock()));
            ActionFeedback {
                success: true,
                message: if stays {
                    "Dispositivo despareado. Ele continua com os outros responsáveis da família.".to_string()
                } else if notified {
                    "Dispositivo despareado nos dois aparelhos e chave rotacionada.".to_string()
                } else {
                    "Dispositivo despareado localmente e chave rotacionada.".to_string()
                },
            }
        }
        Err(e) => ActionFeedback {
            success: false,
            message: e.to_string(),
        },
    }
}

pub fn verify_guardian_password(password: String) -> ActionFeedback {
    let Some(m) = db::try_get_conn() else {
        return ActionFeedback {
            success: false,
            message: "Banco de dados não inicializado.".to_string(),
        };
    };
    // Chaves ANTES da trava do banco (fora do Linux o cofre de chaves usa o banco).
    let keys = sync::keys::DeviceKeys::load_or_create_in_vault().ok();
    let now = crate::trusted_time::now_secs();
    let conn = m.lock();
    match sync::auth::check_guardian_password_rate_limited(&conn, &password, now) {
        sync::auth::GuardianPasswordCheck::Valid => ActionFeedback {
            success: true,
            message: "Senha do responsável confirmada.".to_string(),
        },
        sync::auth::GuardianPasswordCheck::Invalid { .. } => {
            // S4: senha errada no filho vira alerta para o responsável.
            sync::guardian::record_guardian_password_failure(&conn, keys.as_ref());
            ActionFeedback {
                success: false,
                message: "Senha do responsável incorreta.".to_string(),
            }
        }
        sync::auth::GuardianPasswordCheck::RateLimited {
            remaining_secs,
            just_locked,
        } => {
            if just_locked {
                sync::guardian::record_guardian_password_failure(&conn, keys.as_ref());
            }
            ActionFeedback {
                success: false,
                message: sync::auth::guardian_password_rate_limit_message(remaining_secs),
            }
        }
    }
}

pub fn get_guardian_managed_rule_ids() -> Vec<String> {
    let Some(m) = db::try_get_conn() else {
        return Vec::new();
    };
    let conn = m.lock();
    sync::merge::list_guardian_managed_rule_ids(&conn)
}

pub fn get_family_children_overview() -> Vec<ChildDeviceOverviewDto> {
    let Some(m) = db::try_get_conn() else {
        return Vec::new();
    };
    let conn = m.lock();
    let now_utc = crate::trusted_time::now_secs();
    let (day_start, day_end, _) = db::local_day_bounds_and_date(&conn, now_utc);
    let peers = sync::merge::list_paired_devices(&conn)
        .unwrap_or_default()
        .into_iter()
        .filter(|d| {
            d.role.eq_ignore_ascii_case("CHILD")
                && (!d.revoked || d.last_sync_status == "left_parental")
        })
        .collect::<Vec<_>>();

    if peers.is_empty() {
        return Vec::new();
    }

    // Regras locais atuais (apenas regras parentais definidas para os filhos)
    let rules: Vec<(String, String, String, i64, bool, i64)> = {
        let Ok(mut stmt) = conn.prepare(
            "SELECT entity_id, display_name, COALESCE(target_type, 'APP'),
                    daily_quota_seconds, is_blocked_completely, updated_at_utc
             FROM rules WHERE UPPER(mode) = 'PARENTAL' ORDER BY display_name ASC, entity_id ASC",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)? != 0,
                r.get::<_, i64>(5)?,
            ))
        }) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    };

    let all_spans =
        sync::merge::collect_usage_spans_in_window(&conn, None, day_start, day_end)
            .unwrap_or_default();
    let versions = device_versions_snapshot(&conn, now_utc);

    peers
        .into_iter()
        .map(|child| {
            let mut intervals_by_entity: BTreeMap<String, Vec<(i64, i64)>> = BTreeMap::new();
            for sp in &all_spans {
                if sp.device_id == child.device_id {
                    intervals_by_entity
                        .entry(sp.entity_id.clone())
                        .or_default()
                        .push((sp.started_at_utc, sp.ended_at_utc));
                }
            }

            let rules_usage = rules
                .iter()
                .map(
                    |(entity_id, display_name, target_type, quota, blocked, updated)| {
                        let consumed = intervals_by_entity
                            .get(entity_id)
                            .map(|ivs| {
                                sync::merge::union_duration_in_window(ivs, day_start, day_end)
                            })
                            .unwrap_or(0);
                        ChildRuleUsageDto {
                            entity_id: entity_id.clone(),
                            display_name: display_name.clone(),
                            target_type: target_type.clone(),
                            daily_quota_seconds: *quota,
                            consumed_today_seconds: consumed,
                            is_blocked_completely: *blocked,
                            updated_at_utc: *updated,
                        }
                    },
                )
                .collect();

            let today_attempts_count: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sync_journal_remote
                     WHERE device_id = ?1 AND payload_type = 'attempt' AND created_at_utc >= ?2",
                    rusqlite::params![&child.device_id, day_start],
                    |r| r.get(0),
                )
                .unwrap_or(0);

            let (app_version, needs_update) = versions.lookup(&child.device_id);
            ChildDeviceOverviewDto {
                app_version,
                needs_update,
                device_id: child.device_id,
                display_name: child.display_name,
                platform: child.platform,
                peer_addr: child.peer_addr,
                last_seen_utc: child.last_seen_utc,
                last_sync_status: child.last_sync_status,
                last_error: child.last_error,
                today_attempts_count,
                rules_usage,
            }
        })
        .collect()
}

/// PARENTAL-GROUP-JOIN: aparelho do filho na nova tela de dispositivos do pai.
#[derive(Debug, Clone)]
pub struct FamilyDeviceRowDto {
    pub device_id: String,
    pub name: String,
    pub platform: String,
    pub kind: String,
    /// `joined` | `pending` (aguardando ficar online) | `left` (saiu do controle parental).
    pub state: String,
    pub online: bool,
    pub last_seen_utc: i64,
    pub invited_at_utc: i64,
    pub app_version: String,
    pub needs_update: bool,
}

#[derive(Debug, Clone)]
pub struct FamilyDeviceGroupDto {
    pub group_id: String,
    pub devices: Vec<FamilyDeviceRowDto>,
}

pub fn get_family_device_groups() -> Vec<FamilyDeviceGroupDto> {
    let Some(m) = db::try_get_conn() else { return Vec::new() };
    let conn = m.lock();
    let now = crate::trusted_time::now_secs();
    let versions = device_versions_snapshot(&conn, now);
    let children: Vec<sync::pgj::FamilyDeviceRow> = sync::merge::list_paired_devices(&conn)
        .unwrap_or_default()
        .into_iter()
        .filter(|d| d.role.eq_ignore_ascii_case("CHILD") && (!d.revoked || d.last_sync_status == "left_parental"))
        .map(|d| {
            let kind: String = conn
                .query_row("SELECT COALESCE(device_kind, '') FROM paired_devices WHERE device_id = ?1", [&d.device_id], |r| {
                    r.get(0)
                })
                .unwrap_or_default();
            sync::pgj::FamilyDeviceRow {
                state: if d.last_sync_status == "left_parental" { "left".into() } else { "joined".into() },
                device_id: d.device_id,
                name: d.display_name,
                platform: d.platform,
                kind,
                last_seen_utc: d.last_seen_utc,
                invited_at_utc: 0,
            }
        })
        .collect();
    let pending = sync::pgj::pending_children(&conn);
    let groups = sync::pgj::child_groups(&conn);
    sync::pgj::group_family_devices(children, &pending, &groups)
        .into_iter()
        .map(|g| FamilyDeviceGroupDto {
            group_id: g.group_id,
            devices: g
                .devices
                .into_iter()
                .map(|r| {
                    let (app_version, needs_update) = versions.lookup(&r.device_id);
                    FamilyDeviceRowDto {
                        online: r.state == "joined" && now - r.last_seen_utc < 15 * 60,
                        device_id: r.device_id,
                        name: r.name,
                        platform: r.platform,
                        kind: r.kind,
                        state: r.state,
                        last_seen_utc: r.last_seen_utc,
                        invited_at_utc: r.invited_at_utc,
                        app_version,
                        needs_update,
                    }
                })
                .collect(),
        })
        .collect()
}

pub fn ensure_windows_sync_firewall() -> ActionFeedback {
    #[cfg(target_os = "windows")]
    {
        match crate::platform::windows_sync::ensure_sync_firewall_rule_first_use(
            crate::profile::sync_port(),
            crate::profile::is_dev(),
        ) {
            Ok(created) => ActionFeedback {
                success: true,
                message: if created {
                    "Regra de firewall do Chronos Sync configurada.".to_string()
                } else {
                    "Regra de firewall do Chronos Sync já ativa.".to_string()
                },
            },
            Err(e) => ActionFeedback {
                success: false,
                message: e,
            },
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        ActionFeedback {
            success: true,
            message: "Não necessário nesta plataforma.".to_string(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct SyncInstalledAppInput {
    pub id: String,
    pub name: String,
    pub exec: String,
}

pub fn publish_local_installed_apps(apps: Vec<SyncInstalledAppInput>) -> ActionFeedback {
    let Some(m) = db::try_get_conn() else {
        return ActionFeedback {
            success: false,
            message: "Banco de dados não inicializado.".to_string(),
        };
    };
    let now_utc = crate::trusted_time::now_secs();
    let list: Vec<sync::journal::SyncInstalledApp> = apps
        .into_iter()
        .map(|a| sync::journal::SyncInstalledApp {
            id: a.id,
            name: a.name,
            exec: a.exec,
        })
        .collect();
    let res = {
        let conn = m.lock();
        sync::merge::set_local_installed_apps_in_db(&conn, &list, now_utc)
    };
    match res {
        Ok(()) => {
            sync::service::notify_local_change();
            ActionFeedback {
                success: true,
                message: String::new(),
            }
        }
        Err(e) => ActionFeedback {
            success: false,
            message: e.to_string(),
        },
    }
}

pub fn get_child_installed_apps(device_id: String) -> Vec<InstalledAppDto> {
    let Some(m) = db::try_get_conn() else {
        return Vec::new();
    };
    let conn = m.lock();
    sync::merge::get_child_installed_apps_from_db(&conn, &device_id)
        .into_iter()
        .filter(|a| {
            !crate::self_guard::is_chronos_app_target(&a.name)
                && !crate::self_guard::is_chronos_app_target(&a.exec)
        })
        .map(|a| InstalledAppDto {
            id: a.id,
            name: a.name,
            exec: a.exec,
            icon_name: String::new(),
            icon_path: String::new(),
        })
        .collect()
}

pub fn set_local_device_name(name: String) {
    let clean = name.trim().to_string();
    // MULTI: o nome escolhido pelo usuário vence o nome do sistema.
    let user_name = db::get_config(sync::registry::CFG_DEVICE_NAME_USER).filter(|n| !n.trim().is_empty());
    sync::pairing::set_local_display_name_override(user_name.as_deref().unwrap_or(&clean));
    if !clean.is_empty() && db::try_get_conn().is_some() {
        let _ = db::set_config("device_display_name", &clean);
    }
}

pub fn watch_state_revision(sink: crate::frb_generated::StreamSink<i64>) {
    let mut rx = crate::local_api::subscribe_state_events();
    std::thread::spawn(move || {
        loop {
            match rx.blocking_recv() {
                Ok(rev) => {
                    if sink.add(rev).is_err() {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    let rev = db::get_state_revision();
                    if sink.add(rev).is_err() {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

// ───────────────────────────── Nuvem do usuário (S3) ─────────────────────────────

#[derive(Debug, Clone)]
pub struct CloudProviderDto {
    pub id: String,
    pub name: String,
    /// Falso quando este build não tem client ID para o provedor (WebDAV é sempre verdadeiro).
    pub available: bool,
}

#[derive(Debug, Clone)]
pub struct CloudStatusDto {
    pub connected: bool,
    pub provider: String,
    pub provider_name: String,
    pub label: String,
    pub last_sync_utc: i64,
    pub last_error: Option<String>,
    pub last_warnings: Vec<String>,
    pub tamper_count: u32,
    pub last_tamper_utc: i64,
    pub providers: Vec<CloudProviderDto>,
    /// Filho no modo parental: a nuvem é a do responsável e não pode ser trocada aqui.
    pub managed_by_guardian: bool,
    /// Motivo para desconectar estar bloqueado agora (Anti-Burla / filho), ou `None`.
    pub disconnect_block_reason: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CloudOAuthStartDto {
    pub auth_url: String,
    pub error: Option<String>,
}

fn sync_err_text(e: &sync::SyncError) -> String {
    match e {
        sync::SyncError::LooseningRejected { reason, .. } => reason.clone(),
        sync::SyncError::Unauthorized(m)
        | sync::SyncError::ProviderUnavailable(m)
        | sync::SyncError::Network(m) => m.clone(),
        other => other.to_string(),
    }
}

fn cloud_account_path() -> std::path::PathBuf {
    sync::cloud::account::account_path(&sync::keys::group_key_vault_path())
}

fn is_parental_child(conn: &rusqlite::Connection) -> bool {
    sync::merge::local_app_mode(conn).eq_ignore_ascii_case("PARENTAL")
        && sync::merge::local_device_role(conn).eq_ignore_ascii_case("CHILD")
}

pub fn get_cloud_status() -> CloudStatusDto {
    use sync::cloud::account::*;
    let clients = oauth_clients();
    let providers = [PROVIDER_WEBDAV, PROVIDER_GDRIVE, PROVIDER_ONEDRIVE, PROVIDER_DROPBOX]
        .iter()
        .map(|p| CloudProviderDto {
            id: (*p).to_string(),
            name: provider_display_name(p).to_string(),
            available: *p == PROVIDER_WEBDAV || clients.contains_key(*p),
        })
        .collect();
    let now = crate::trusted_time::now_secs();
    let gk_path = sync::keys::group_key_vault_path();
    let (state, child, ac, resolved) = db::try_get_conn()
        .map(|m| {
            let conn = m.lock();
            let st = sync::cloud::load_state(&conn);
            let ch = is_parental_child(&conn);
            let a = sync::merge::local_anti_cheat_active(&conn, now);
            (st, ch, a)
        })
        // Fora da trava do banco: o Guard pode demorar.
        .map(|(st, ch, a)| (st, ch, a, sync::cloud::resolve_cloud_status(&sync::net::SyncDb::Global, &gk_path, now)))
        .unwrap_or_else(|| {
            let acc = load_account(&cloud_account_path())
                .ok()
                .flatten()
                .map(|a| a.summary());
            (Default::default(), false, false, Ok(acc))
        });
    let (account, resolve_err) = match resolved {
        Ok(opt) => (opt, None),
        Err(e) => (None, Some(sync_err_text(&e))),
    };
    let last_error = resolve_err.or(state.last_error);
    let disconnect_block_reason = if child {
        Some("Modo parental: só o responsável pode desconectar a nuvem.".to_string())
    } else if ac {
        Some("Anti-Burla ativo: não é possível desconectar a nuvem agora.".to_string())
    } else {
        None
    };
    CloudStatusDto {
        connected: account.as_ref().is_some_and(|a| a.connected),
        provider: account.as_ref().map(|a| a.provider.clone()).unwrap_or_default(),
        provider_name: account
            .as_ref()
            .map(|a| provider_display_name(&a.provider).to_string())
            .unwrap_or_default(),
        label: account.as_ref().map(|a| a.label.clone()).unwrap_or_default(),
        last_sync_utc: state.last_sync_utc,
        last_error,
        last_warnings: state.last_warnings,
        tamper_count: state.tamper_count,
        last_tamper_utc: state.last_tamper_utc,
        providers,
        managed_by_guardian: child,
        disconnect_block_reason,
    }
}

/// Grava no diário a conta nova (ou `None`) para os filhos pareados. `true` se havia filho.
fn publish_account_update(account: Option<&sync::cloud::account::CloudAccount>) -> bool {
    let Some(m) = db::try_get_conn() else { return false };
    let Ok(keys) = sync::keys::DeviceKeys::load_or_create_in_vault() else { return false };
    let conn = m.lock();
    sync::cloud::publish_account_update(&conn, &keys, account, crate::trusted_time::now_secs())
        .unwrap_or(false)
}

fn refuse_if_child() -> Option<ActionFeedback> {
    let child = db::try_get_conn().map(|m| is_parental_child(&m.lock())).unwrap_or(false);
    child.then(|| ActionFeedback {
        success: false,
        message: "Modo parental: a nuvem deste aparelho é definida pelo responsável.".into(),
    })
}

/// Trocar a conta com o Anti-Burla ligado é um desconectar disfarçado (mesma regra do Guard, que não existe no Android).
fn refuse_account_change() -> Option<ActionFeedback> {
    let now = crate::trusted_time::now_secs();
    let active = db::try_get_conn().is_some_and(|m| sync::merge::local_anti_cheat_active(&m.lock(), now));
    let has_account = || {
        sync::cloud::account::load_account(&cloud_account_path()).is_ok_and(|a| a.is_some()) || get_cloud_status().connected
    };
    (active && has_account()).then(|| ActionFeedback {
        success: false,
        message: "Anti-Burla ativo: não é possível trocar a conta da nuvem agora.".into(),
    })
}

fn ensure_guard_ready_if_privileged() -> Option<ActionFeedback> {
    let now = crate::trusted_time::now_secs();
    let privileged = db::try_get_conn()
        .map(|m| sync::cloud::requires_privileged_cloud_storage(&m.lock(), now))
        .unwrap_or(false);
    if !privileged {
        return None;
    }
    match sync::cloud::guard_ipc::default_guard_client().status() {
        Ok(_) => None,
        Err(e) => Some(ActionFeedback {
            success: false,
            message: sync_err_text(&sync::SyncError::from(e)),
        }),
    }
}

/// Grava a conta, zera o estado anterior e faz a primeira sincronização.
fn finish_connect(account: sync::cloud::account::CloudAccount) -> ActionFeedback {
    if let Some(r) = refuse_account_change() {
        return r;
    }
    let name = account.label.clone();
    // S3-1: filhos já pareados recebem a conta nova pelo diário. Com conta anterior, sincroniza
    // antes de trocar para que o aviso também chegue pela nuvem antiga.
    let previous = sync::cloud::account::load_account(&cloud_account_path()).ok().flatten();
    let published = publish_account_update(Some(&account));
    if published && previous.as_ref().is_some_and(|p| *p != account) {
        let _ = sync::service::sync_now();
    }
    let family_note = if published {
        " A conta será enviada aos aparelhos da família na próxima sincronização."
    } else {
        ""
    };
    let now = crate::trusted_time::now_secs();
    let gk_path = sync::keys::group_key_vault_path();
    let save_res = if db::try_get_conn().is_some() {
        sync::cloud::save_cloud_account(&sync::net::SyncDb::Global, &gk_path, &account, now)
    } else {
        sync::cloud::account::save_account(&cloud_account_path(), &account)
    };
    if let Err(e) = save_res {
        return ActionFeedback { success: false, message: sync_err_text(&e) };
    }
    if let Some(m) = db::try_get_conn() {
        sync::cloud::clear_state(&m.lock());
    }
    let _ = sync::service::sync_now();
    let state = db::try_get_conn().map(|m| sync::cloud::load_state(&m.lock())).unwrap_or_default();
    match state.last_error {
        Some(err) => ActionFeedback {
            success: true,
            message: format!(
                "Conectado a {name}, mas a primeira sincronização falhou: {err}{family_note}"
            ),
        },
        None => ActionFeedback { success: true, message: format!("Conectado a {name}.{family_note}") },
    }
}

pub fn cloud_connect_webdav(url: String, username: String, password: String) -> ActionFeedback {
    if let Some(r) = refuse_if_child() {
        return r;
    }
    if let Some(r) = refuse_account_change().or_else(ensure_guard_ready_if_privileged) {
        return r;
    }
    let url_t = url.trim();
    if !(url_t.starts_with("https://") || url_t.starts_with("http://")) {
        return ActionFeedback {
            success: false,
            message: "Endereço WebDAV inválido (comece com https://).".into(),
        };
    }
    let account = sync::cloud::account::CloudAccount::webdav(url_t, &username, &password);
    let backend = sync::cloud::backend::CloudBackend::new(account.clone(), None);
    if let Err(e) = sync::service::block_on_sync(backend.probe()) {
        return ActionFeedback {
            success: false,
            message: format!("Não foi possível conectar: {}", sync_err_text(&e)),
        };
    }
    finish_connect(backend.account_snapshot())
}

static OAUTH_SESSION: parking_lot::Mutex<Option<sync::cloud::oauth::OAuthSession>> =
    parking_lot::Mutex::new(None);

/// Abre a sessão OAuth (porta local + PKCE) e devolve a URL para abrir no navegador.
pub fn cloud_oauth_begin(provider: String) -> CloudOAuthStartDto {
    if let Some(r) = refuse_if_child() {
        return CloudOAuthStartDto { auth_url: String::new(), error: Some(r.message) };
    }
    if let Some(r) = refuse_account_change().or_else(ensure_guard_ready_if_privileged) {
        return CloudOAuthStartDto { auth_url: String::new(), error: Some(r.message) };
    }
    match sync::cloud::oauth::begin(&provider) {
        Ok(session) => {
            let url = session.auth_url.clone();
            *OAUTH_SESSION.lock() = Some(session);
            CloudOAuthStartDto { auth_url: url, error: None }
        }
        Err(e) => CloudOAuthStartDto { auth_url: String::new(), error: Some(sync_err_text(&e)) },
    }
}

/// Espera (até 5 min) o navegador voltar com a autorização e conecta a conta.
pub fn cloud_oauth_finish() -> ActionFeedback {
    let Some(session) = OAUTH_SESSION.lock().take() else {
        return ActionFeedback { success: false, message: "Nenhuma autorização em andamento.".into() };
    };
    let res = sync::service::block_on_sync(sync::cloud::oauth::finish(
        session,
        std::time::Duration::from_secs(300),
    ));
    match res {
        Ok(account) => {
            let backend = sync::cloud::backend::CloudBackend::new(account, None);
            if let Err(e) = sync::service::block_on_sync(backend.probe()) {
                return ActionFeedback {
                    success: false,
                    message: format!("Autorizado, mas a nuvem recusou o acesso: {}", sync_err_text(&e)),
                };
            }
            finish_connect(backend.account_snapshot())
        }
        Err(e) => ActionFeedback { success: false, message: sync_err_text(&e) },
    }
}

pub fn cloud_oauth_cancel() {
    OAUTH_SESSION.lock().take();
}

fn disconnect_with_guardian_password_with_path(
    guardian_password: Option<&str>,
    resolve_gk_path: impl FnOnce() -> std::path::PathBuf,
) -> ActionFeedback {
    let Some(m) = db::try_get_conn() else {
        return ActionFeedback { success: false, message: "Banco de dados indisponível.".into() };
    };
    let keys = match sync::keys::DeviceKeys::load_or_create_in_vault() {
        Ok(k) => k,
        Err(e) => return ActionFeedback { success: false, message: sync_err_text(&e) },
    };
    let now = crate::trusted_time::now_secs();
    {
        let conn = m.lock();
        if let Err(e) = sync::cloud::check_disconnect_allowed_with_auth(&conn, guardian_password, now)
        {
            if matches!(e, sync::SyncError::Unauthorized(_)) && is_parental_child(&conn) {
                sync::guardian::record_guardian_password_failure(&conn, Some(&keys));
            }
            return ActionFeedback { success: false, message: sync_err_text(&e) };
        }
    }
    // S3-1: avisa os filhos (rede local e nuvem atual) antes de apagar a conta.
    let published = {
        let conn = m.lock();
        sync::cloud::publish_account_update(&conn, &keys, None, now).unwrap_or(false)
    };
    if published {
        let _ = sync::service::sync_now();
    }
    let gk_path = resolve_gk_path();
    let res = {
        let conn = m.lock();
        sync::cloud::disconnect_account_with_password(
            &conn,
            &keys,
            &gk_path,
            guardian_password,
            crate::trusted_time::now_secs(),
        )
    };
    match res {
        Ok(()) => {
            trigger_daemon_nudge();
            ActionFeedback { success: true, message: "Nuvem desconectada.".into() }
        }
        Err(e) => ActionFeedback { success: false, message: sync_err_text(&e) },
    }
}

fn disconnect_with_guardian_password(guardian_password: Option<&str>) -> ActionFeedback {
    disconnect_with_guardian_password_with_path(guardian_password, sync::keys::group_key_vault_path)
}

pub fn cloud_disconnect() -> ActionFeedback {
    disconnect_with_guardian_password(None)
}

pub fn cloud_disconnect_with_password(guardian_password: String) -> ActionFeedback {
    disconnect_with_guardian_password(Some(&guardian_password))
}

// ---------------------------------------------------------------------------
// S4: alertas e relatório semanal ao responsável

#[derive(Debug, Clone)]
pub struct ParentalAlertDto {
    pub device_id: String,
    pub device_name: String,
    pub at_utc: i64,
    pub received_at_utc: i64,
    pub kind: String,
    pub title: String,
    pub detail: String,
    pub unread: bool,
}

#[derive(Debug, Clone)]
pub struct RuleWeekUsageDto {
    pub entity_id: String,
    pub display_name: String,
    pub seconds: i64,
    pub daily_quota_seconds: i64,
}

#[derive(Debug, Clone)]
pub struct ChildWeeklyReportDto {
    pub device_id: String,
    pub device_name: String,
    pub period_start_utc: i64,
    pub period_end_utc: i64,
    pub total_seconds: i64,
    pub rules: Vec<RuleWeekUsageDto>,
    pub attempts: i64,
    pub alerts: i64,
    pub rules_changed: i64,
    pub days_within_quota: i64,
    pub streak_days: i64,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ParentalNotificationDto {
    pub title: String,
    pub body: String,
}

pub fn get_parental_alerts(limit: u32) -> Vec<ParentalAlertDto> {
    let Some(m) = db::try_get_conn() else { return Vec::new() };
    let conn = m.lock();
    sync::guardian::list_alerts(&conn, crate::trusted_time::now_secs(), limit as usize)
        .unwrap_or_default()
        .into_iter()
        .map(|a| ParentalAlertDto {
            title: sync::guardian::alert_title(&a.kind).to_string(),
            device_id: a.device_id,
            device_name: a.device_name,
            at_utc: a.at_utc,
            received_at_utc: a.received_at_utc,
            kind: a.kind,
            detail: a.detail,
            unread: a.unread,
        })
        .collect()
}

pub fn mark_parental_alerts_seen() {
    if let Some(m) = db::try_get_conn() {
        let _ = sync::guardian::mark_alerts_seen(&m.lock(), crate::trusted_time::now_secs());
    }
}

pub fn get_child_weekly_report(device_id: String) -> ChildWeeklyReportDto {
    let res = db::try_get_conn()
        .ok_or_else(|| "Banco de dados indisponível.".to_string())
        .and_then(|m| {
            sync::guardian::weekly_report(&m.lock(), &device_id, crate::trusted_time::now_secs())
                .map_err(|e| sync_err_text(&e))
        });
    match res {
        Ok(r) => ChildWeeklyReportDto {
            device_id: r.device_id,
            device_name: r.device_name,
            period_start_utc: r.period_start_utc,
            period_end_utc: r.period_end_utc,
            total_seconds: r.total_seconds,
            rules: r
                .rules
                .into_iter()
                .map(|u| RuleWeekUsageDto {
                    entity_id: u.entity_id,
                    display_name: u.display_name,
                    seconds: u.seconds,
                    daily_quota_seconds: u.daily_quota_seconds,
                })
                .collect(),
            attempts: r.attempts,
            alerts: r.alerts,
            rules_changed: r.rules_changed,
            days_within_quota: r.days_within_quota,
            streak_days: r.streak_days,
            error: None,
        },
        Err(e) => ChildWeeklyReportDto {
            device_id,
            device_name: String::new(),
            period_start_utc: 0,
            period_end_utc: 0,
            total_seconds: 0,
            rules: Vec::new(),
            attempts: 0,
            alerts: 0,
            rules_changed: 0,
            days_within_quota: 0,
            streak_days: 0,
            error: Some(e),
        },
    }
}

/// Notificações novas para mostrar no aparelho do responsável (cada uma só uma vez).
pub fn take_parental_notifications() -> Vec<ParentalNotificationDto> {
    let Some(m) = db::try_get_conn() else { return Vec::new() };
    let conn = m.lock();
    sync::guardian::take_notifications(&conn, crate::trusted_time::now_secs())
        .unwrap_or_default()
        .into_iter()
        .map(|n| ParentalNotificationDto { title: n.title, body: n.body })
        .collect()
}

// ---------------------------------------------------------------------------
// MULTI (M1): meus aparelhos pela nuvem

#[derive(Debug, Clone)]
pub struct MyDeviceDto {
    pub device_id: String,
    pub name: String,
    /// desktop | laptop | phone | tablet ("" = desconhecido).
    pub kind: String,
    pub platform: String,
    pub is_this: bool,
    pub last_seen_utc: i64,
    pub online: bool,
    pub today_seconds: i64,
    /// VERSION-COMPAT: versão do app no aparelho ("" = não anuncia: versão anterior à 1.3.1).
    pub app_version: String,
    /// Há aparelho no grupo com versão mais nova, ou este guarda registros que não entendeu.
    pub needs_update: bool,
}

#[derive(Debug, Clone)]
pub struct SyncGroupStatusDto {
    pub cloud_connected: bool,
    pub joined: bool,
    pub cloud_has_group: bool,
    pub is_parental: bool,
    pub error: Option<String>,
}

pub fn get_my_devices() -> Vec<MyDeviceDto> {
    let Some(m) = db::try_get_conn() else { return Vec::new() };
    let conn = m.lock();
    let now = crate::trusted_time::now_secs();
    let (day_start, day_end, _) = db::local_day_bounds_and_date(&conn, now);
    let spans = sync::merge::collect_usage_spans_in_window(&conn, None, day_start, day_end).unwrap_or_default();
    let versions = device_versions_snapshot(&conn, now);
    sync::registry::known_devices(&conn)
        .unwrap_or_default()
        .into_iter()
        .map(|(device_id, name, kind, platform, is_this, last_seen)| {
            let (app_version, needs_update) = versions.lookup(&device_id);
            let ivs: Vec<(i64, i64)> = spans
                .iter()
                .filter(|s| s.device_id == device_id)
                .map(|s| (s.started_at_utc, s.ended_at_utc))
                .collect();
            MyDeviceDto {
                today_seconds: sync::merge::union_duration_in_window(&ivs, day_start, day_end),
                online: is_this || now - last_seen < 15 * 60,
                device_id,
                name,
                kind,
                platform,
                is_this,
                last_seen_utc: last_seen,
                app_version,
                needs_update,
            }
        })
        .collect()
}

/// VERSION-COMPAT: versões conhecidas do grupo (este aparelho + anúncios dos pares) e a mais nova entre elas.
pub(crate) struct DeviceVersionsSnapshot {
    local_id: String,
    local: sync::versions::DeviceVersionInfo,
    peers: std::collections::BTreeMap<String, sync::versions::DeviceVersionInfo>,
    newest: Option<String>,
}

impl DeviceVersionsSnapshot {
    pub(crate) fn lookup(&self, device_id: &str) -> (String, bool) {
        let info = if device_id == self.local_id { Some(&self.local) } else { self.peers.get(device_id) };
        match info {
            Some(i) => (
                i.app_version.clone(),
                sync::versions::needs_update(&i.app_version, self.newest.as_deref(), i.unknown_records),
            ),
            None => (String::new(), false),
        }
    }
}

pub(crate) fn device_versions_snapshot(conn: &rusqlite::Connection, now: i64) -> DeviceVersionsSnapshot {
    let local_id = sync::merge::local_device_id_from_conn(conn);
    let local = sync::versions::local_version_info(conn, &local_id, now);
    let peers = sync::versions::peer_versions(conn);
    let newest = sync::versions::newest_version(
        std::iter::once(local.app_version.as_str()).chain(peers.values().map(|v| v.app_version.as_str())),
    )
    .map(str::to_string);
    DeviceVersionsSnapshot { local_id, local, peers, newest }
}

pub fn get_sync_group_status() -> SyncGroupStatusDto {
    let is_parental = db::try_get_conn()
        .map(|m| sync::merge::local_app_mode(&m.lock()).eq_ignore_ascii_case("PARENTAL"))
        .unwrap_or(false);
    match sync::service::cloud_group_status() {
        Ok((cloud_connected, joined, cloud_has_group)) => SyncGroupStatusDto {
            cloud_connected,
            joined,
            cloud_has_group,
            is_parental,
            error: None,
        },
        Err(e) => SyncGroupStatusDto {
            cloud_connected: true,
            joined: false,
            cloud_has_group: false,
            is_parental,
            error: Some(sync_err_text(&e)),
        },
    }
}

pub fn create_sync_group(password: String) -> ActionFeedback {
    match sync::service::create_cloud_group(&password) {
        Ok(()) => ActionFeedback { success: true, message: "Grupo criado. Use a mesma senha nos outros aparelhos.".into() },
        Err(e) => ActionFeedback { success: false, message: sync_err_text(&e) },
    }
}

pub fn join_sync_group(password: String) -> ActionFeedback {
    match sync::service::join_cloud_group(&password) {
        Ok(_) => {
            let total = db::try_get_conn()
                .and_then(|m| sync::registry::known_devices(&m.lock()).ok())
                .map(|v| v.len())
                .unwrap_or(0);
            let message = if total > 1 {
                format!("Este aparelho entrou no grupo ({total} aparelhos).")
            } else {
                "Este aparelho entrou no grupo.".to_string()
            };
            ActionFeedback { success: true, message }
        }
        Err(e) => ActionFeedback { success: false, message: sync_err_text(&e) },
    }
}

/// Remove outro aparelho da lista local (`revoked = 1`), sem que o registro na nuvem o reative.
pub fn remove_my_device(device_id: String) -> ActionFeedback {
    let Some(m) = db::try_get_conn() else {
        return ActionFeedback { success: false, message: "Banco de dados indisponível.".into() };
    };
    let now = crate::trusted_time::now_secs();
    let res = {
        let conn = m.lock();
        if device_id == sync::merge::local_device_id_from_conn(&conn) {
            Err("Não é possível remover este próprio aparelho.".to_string())
        } else if is_parental_child(&conn) {
            Err("Modo parental: só o responsável pode remover aparelhos.".to_string())
        } else if sync::merge::local_anti_cheat_active(&conn, now) {
            Err("Anti-Burla ativo: não é possível remover aparelhos agora.".to_string())
        } else {
            sync::merge::revoke_paired_device(&conn, &device_id)
                .map_err(|e| sync_err_text(&e))
                .and_then(|ok| {
                    if ok {
                        let _ = sync::reserve::recalculate_reserve_caps_on_conn(&conn, None, now);
                        Ok(())
                    } else {
                        Err("Aparelho não encontrado na lista.".to_string())
                    }
                })
        }
    };
    match res {
        Ok(()) => {
            let _ = db::bump_state_revision();
            sync::service::notify_local_change();
            ActionFeedback { success: true, message: "Aparelho removido da lista.".into() }
        }
        Err(msg) => ActionFeedback { success: false, message: msg },
    }
}

/// Renomeia e/ou troca o tipo de um aparelho (este ou outro do grupo).
pub fn label_device(device_id: String, name: Option<String>, kind: Option<String>) -> ActionFeedback {
    let Some(m) = db::try_get_conn() else {
        return ActionFeedback { success: false, message: "Banco de dados indisponível.".into() };
    };
    // Chaves antes da trava do banco (fora do Linux o cofre de chaves usa o banco).
    let keys = match sync::keys::DeviceKeys::load_or_create_in_vault() {
        Ok(k) => k,
        Err(e) => return ActionFeedback { success: false, message: sync_err_text(&e) },
    };
    let res = {
        let conn = m.lock();
        sync::registry::label_device(
            &conn,
            &keys,
            &device_id,
            name.as_deref(),
            kind.as_deref(),
            crate::trusted_time::now_secs(),
        )
    };
    match res {
        Ok(()) => {
            sync::service::notify_local_change();
            ActionFeedback { success: true, message: "Aparelho atualizado.".into() }
        }
        Err(e) => ActionFeedback { success: false, message: sync_err_text(&e) },
    }
}

// ---------------------------------------------------------------------------
// MULTI (M2): grupos por aparelho (device_scope) + copiar grupos

#[derive(Debug, Clone)]
pub struct DeviceGroupRuleDto {
    pub source_device_id: String,
    pub entity_id: String,
    pub display_name: String,
    pub daily_quota_seconds: i64,
    pub is_blocked_completely: bool,
    pub target_type: String,
    pub already_on_this_device: bool,
    pub device_scope: Vec<String>,
}

pub fn get_other_device_rules() -> Vec<DeviceGroupRuleDto> {
    let Some(m) = db::try_get_conn() else { return Vec::new() };
    let conn = m.lock();
    sync::merge::list_other_device_rules(&conn)
        .unwrap_or_default()
        .into_iter()
        .map(|r| DeviceGroupRuleDto {
            source_device_id: r.source_device_id,
            entity_id: r.entity_id,
            display_name: r.display_name,
            daily_quota_seconds: r.daily_quota_seconds,
            is_blocked_completely: r.is_blocked_completely,
            target_type: r.target_type,
            already_on_this_device: r.already_on_this_device,
            device_scope: r.device_scope,
        })
        .collect()
}

pub fn copy_rule_to_this_device(source_device_id: String, entity_id: String) -> ActionFeedback {
    let Some(m) = db::try_get_conn() else {
        return ActionFeedback { success: false, message: "Banco de dados indisponível.".into() };
    };
    let keys = match sync::keys::DeviceKeys::load_or_create_in_vault() {
        Ok(k) => k,
        Err(e) => return ActionFeedback { success: false, message: sync_err_text(&e) },
    };
    let now = crate::trusted_time::now_secs();
    let res = {
        let conn = m.lock();
        let local_id = sync::merge::local_device_id_from_conn(&conn);
        sync::merge::copy_rule_to_device(
            &conn,
            &keys,
            &source_device_id,
            &entity_id,
            &local_id,
            now,
        )
    };
    match res {
        Ok(out) => {
            if out.applied {
                let _ = db::bump_state_revision();
                trigger_daemon_nudge();
                sync::service::notify_local_change();
            }
            let message = if let Some(warn) = out.warning {
                warn
            } else if out.already_present {
                "Este grupo já está ativo neste aparelho.".to_string()
            } else {
                "Grupo copiado para este aparelho.".to_string()
            };
            ActionFeedback { success: true, message }
        }
        Err(e) => ActionFeedback { success: false, message: sync_err_text(&e) },
    }
}

pub fn remove_rule_from_this_device(entity_id: String) -> ActionFeedback {
    let Some(m) = db::try_get_conn() else {
        return ActionFeedback { success: false, message: "Banco de dados indisponível.".into() };
    };
    let keys = match sync::keys::DeviceKeys::load_or_create_in_vault() {
        Ok(k) => k,
        Err(e) => return ActionFeedback { success: false, message: sync_err_text(&e) },
    };
    let now = crate::trusted_time::now_secs();
    let res = {
        let conn = m.lock();
        let local_id = sync::merge::local_device_id_from_conn(&conn);
        sync::merge::remove_device_from_rule_scope(&conn, &keys, &entity_id, &local_id, now)
    };
    match res {
        Ok(removed) => {
            if removed {
                let _ = db::bump_state_revision();
                trigger_daemon_nudge();
                sync::service::notify_local_change();
            }
            ActionFeedback {
                success: true,
                message: if removed {
                    "Grupo removido deste aparelho.".to_string()
                } else {
                    "Este grupo não estava ativo neste aparelho.".to_string()
                },
            }
        }
        Err(e) => ActionFeedback { success: false, message: sync_err_text(&e) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::{mpsc, Arc, Barrier};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    struct VaultDirGuard {
        prev: Option<std::ffi::OsString>,
    }

    impl VaultDirGuard {
        fn set(dir: &std::path::Path) -> Self {
            let prev = std::env::var_os("CHRONOS_VAULT_DIR");
            unsafe { std::env::set_var("CHRONOS_VAULT_DIR", dir) };
            Self { prev }
        }
    }

    impl Drop for VaultDirGuard {
        fn drop(&mut self) {
            match &self.prev {
                Some(v) => unsafe { std::env::set_var("CHRONOS_VAULT_DIR", v) },
                None => unsafe { std::env::remove_var("CHRONOS_VAULT_DIR") },
            }
        }
    }

    struct TestEnv {
        dir: PathBuf,
        _vault_guard: VaultDirGuard,
    }

    impl TestEnv {
        fn new(tag: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!("chronos_api_sync_{tag}_{nanos}"));
            let vault_dir = dir.join("vault");
            std::fs::create_dir_all(&vault_dir).unwrap();
            let db_file = dir.join("chronos.db");
            db::init_db(db_file.to_str().unwrap()).unwrap();
            Self { dir, _vault_guard: VaultDirGuard::set(&vault_dir) }
        }
    }

    impl Drop for TestEnv {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn run_with_timeout<T: Send + 'static>(
        f: impl FnOnce() -> T + Send + 'static,
        label: &str,
    ) -> T {
        let (tx, rx) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        let res = rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or_else(|e| panic!("{label} travou (> 5 s): {e}"));
        let _ = handle.join();
        res
    }

    fn save_test_account(gk_path: &std::path::Path, url: &str) {
        let acc = sync::cloud::account::CloudAccount::webdav(url, "user", "secret");
        let conn = db::get_conn().lock();
        sync::cloud::save_cloud_account_for_mode(
            &conn,
            gk_path,
            &acc,
            crate::trusted_time::now_secs(),
        )
        .unwrap();
    }

    #[test]
    fn disconnect_does_not_resolve_group_key_path_while_holding_db_lock() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let env = TestEnv::new("lock_order");
        let gk_path = sync::keys::non_linux_group_key_vault_path();
        save_test_account(&gk_path, "http://127.0.0.1:9/dav");

        let mut called_while_db_locked = false;
        let gk_path_clone = gk_path.clone();
        let fb = disconnect_with_guardian_password_with_path(None, || {
            called_while_db_locked = db::try_get_conn().is_some_and(|m| m.try_lock().is_none());
            if called_while_db_locked {
                gk_path_clone
            } else {
                sync::keys::non_linux_group_key_vault_path()
            }
        });
        assert!(
            !called_while_db_locked,
            "group_key_vault_path() não pode ser chamado com DB_CONN travada"
        );
        assert!(fb.success, "{}", fb.message);
        assert!(!sync::cloud::account::account_path(&gk_path).exists());
        let _ = &env;
    }

    #[test]
    fn disconnect_with_ab_off_succeeds_and_removes_account() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let env = TestEnv::new("ab_off");
        let gk_path = sync::keys::group_key_vault_path();
        save_test_account(&gk_path, "https://dav.exemplo.com/dav");
        assert!(sync::cloud::account::account_path(&gk_path).exists());
        assert!(get_cloud_status().connected);

        let fb = run_with_timeout(|| cloud_disconnect(), "cloud_disconnect AB off");
        assert!(fb.success, "{}", fb.message);
        assert!(!sync::cloud::account::account_path(&gk_path).exists());
        assert!(!get_cloud_status().connected);
        let _ = &env;
    }

    /// Anti-Burla ligado: trocar a conta seria um desconectar disfarçado. A primeira conexão continua livre.
    #[test]
    fn changing_the_cloud_account_under_anti_cheat_is_refused() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let env = TestEnv::new("troca_ab");
        let gk_path = sync::keys::group_key_vault_path();
        let refused = || refuse_account_change().map(|r| r.message);
        db::set_config("anti_cheat_mode", "CHALLENGE").unwrap();
        assert_eq!(refused(), None, "sem conta: conectar é permitido");
        db::set_config("anti_cheat_mode", "OFF").unwrap();
        save_test_account(&gk_path, "https://dav.exemplo.com/dav");
        assert_eq!(refused(), None, "Anti-Burla desligado: pode trocar");

        db::set_config("anti_cheat_mode", "CHALLENGE").unwrap();
        let before = sync::cloud::account::load_account(&cloud_account_path()).unwrap();
        let web = cloud_connect_webdav("https://outra.exemplo.com/dav".into(), "x".into(), "y".into());
        assert!(!web.success && web.message.contains("trocar a conta"), "{}", web.message);
        let oauth = cloud_oauth_begin("dropbox".into());
        assert!(oauth.error.as_deref().is_some_and(|e| e.contains("trocar a conta")), "{:?}", oauth.error);
        // Autorização começada antes de ligar o Anti-Burla.
        let late = finish_connect(sync::cloud::account::CloudAccount::webdav("https://outra.exemplo.com/dav", "x", "y"));
        assert!(!late.success && late.message.contains("trocar a conta"), "{}", late.message);
        assert_eq!(sync::cloud::account::load_account(&cloud_account_path()).unwrap(), before);
        let _ = &env;
    }

    #[test]
    fn disconnect_with_server_down_succeeds_without_hanging() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let env = TestEnv::new("server_down");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let closed_port = listener.local_addr().unwrap().port();
        drop(listener);

        let gk_path = sync::keys::non_linux_group_key_vault_path();
        save_test_account(&gk_path, &format!("http://127.0.0.1:{closed_port}/dav"));
        assert!(sync::cloud::account::account_path(&gk_path).exists());

        let fb = run_with_timeout(
            || {
                disconnect_with_guardian_password_with_path(
                    None,
                    sync::keys::non_linux_group_key_vault_path,
                )
            },
            "disconnect server down",
        );
        assert!(fb.success, "{}", fb.message);
        assert!(!sync::cloud::account::account_path(&gk_path).exists());
        let _ = &env;
    }

    #[test]
    fn disconnect_without_connected_account_responds_without_hanging() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let env = TestEnv::new("no_account");
        let gk_path = sync::keys::non_linux_group_key_vault_path();
        assert!(!sync::cloud::account::account_path(&gk_path).exists());

        let fb = run_with_timeout(
            || {
                disconnect_with_guardian_password_with_path(
                    None,
                    sync::keys::non_linux_group_key_vault_path,
                )
            },
            "disconnect sem conta",
        );
        assert!(fb.success, "{}", fb.message);
        let _ = &env;
    }

    #[test]
    fn disconnect_with_ab_on_is_rejected_and_preserves_account() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let env = TestEnv::new("ab_on");
        let srv = sync::cloud::guard_ipc::start_test_guard_server(
            env.dir.join("guard"),
            "ab_on",
            env.dir.join("chronos.db"),
        );
        let client = srv.client();
        let _scope = sync::cloud::guard_ipc::TestGuardScope::install(Arc::clone(&client));
        let gk_path = sync::keys::group_key_vault_path();
        db::set_config("anti_cheat_mode", "CHALLENGE").unwrap();
        save_test_account(&gk_path, "https://dav.exemplo.com/dav");
        assert!(srv.cloud_account_file().exists());
        assert!(get_cloud_status().connected);

        let fb = run_with_timeout(
            move || {
                let _thread_scope = sync::cloud::guard_ipc::TestGuardScope::install(client);
                cloud_disconnect()
            },
            "cloud_disconnect AB on",
        );
        assert!(!fb.success);
        assert!(srv.cloud_account_file().exists());
        assert!(get_cloud_status().connected);
        let _ = &env;
    }

    #[test]
    fn disconnect_as_parental_child_is_rejected_and_preserves_account() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let env = TestEnv::new("parental_child");
        let srv = sync::cloud::guard_ipc::start_test_guard_server(
            env.dir.join("guard"),
            "child",
            env.dir.join("chronos.db"),
        );
        let client = srv.client();
        let _scope = sync::cloud::guard_ipc::TestGuardScope::install(Arc::clone(&client));
        let gk_path = sync::keys::group_key_vault_path();
        db::set_config("app_mode", "PARENTAL").unwrap();
        db::set_config("device_role", "CHILD").unwrap();
        save_test_account(&gk_path, "https://dav.exemplo.com/dav");
        assert!(srv.cloud_account_file().exists());
        assert!(get_cloud_status().connected);

        let fb = run_with_timeout(
            move || {
                let _thread_scope = sync::cloud::guard_ipc::TestGuardScope::install(client);
                cloud_disconnect()
            },
            "cloud_disconnect filho",
        );
        assert!(!fb.success);
        assert!(srv.cloud_account_file().exists());
        assert!(get_cloud_status().connected);
        let _ = &env;
    }

    #[test]
    fn concurrent_disconnect_calls_both_complete_within_timeout() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let env = TestEnv::new("concurrent");
        let gk_path = sync::keys::non_linux_group_key_vault_path();
        save_test_account(&gk_path, "https://dav.exemplo.com/dav");

        let barrier = Arc::new(Barrier::new(2));
        let mut receivers = Vec::new();
        let mut handles = Vec::new();
        for _ in 0..2 {
            let b = Arc::clone(&barrier);
            let (tx, rx) = mpsc::channel();
            receivers.push(rx);
            handles.push(std::thread::spawn(move || {
                b.wait();
                let fb = disconnect_with_guardian_password_with_path(
                    None,
                    sync::keys::non_linux_group_key_vault_path,
                );
                let _ = tx.send(fb);
            }));
        }

        for (i, rx) in receivers.into_iter().enumerate() {
            let fb = rx
                .recv_timeout(Duration::from_secs(5))
                .unwrap_or_else(|e| panic!("desconectar concorrente #{i} travou (> 5 s): {e}"));
            assert!(fb.success, "thread #{i} falhou: {}", fb.message);
        }
        for h in handles {
            let _ = h.join();
        }
        assert!(!sync::cloud::account::account_path(&gk_path).exists());
        let _ = &env;
    }
}
