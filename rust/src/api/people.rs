//! MULTI M3-1: API das pessoas da família (spec `docs/superpowers/specs/2026-12-16-multi-m3-familia.md`).
use crate::api::simple::ActionFeedback;
use crate::db;
use crate::sync;
use crate::sync::people::{self, PeopleError};

#[derive(Debug, Clone)]
pub struct FamilyPersonDeviceDto {
    pub device_id: String,
    pub name: String,
    pub platform: String,
    /// desktop | laptop | phone | tablet | "" (desconhecido)
    pub kind: String,
    pub last_seen_utc: i64,
    /// Aparelho revogado: "desconectado" (Reconectar / Excluir).
    pub disconnected: bool,
    pub today_seconds: i64,
}

#[derive(Debug, Clone)]
pub struct FamilyPersonRuleDto {
    pub entity_id: String,
    pub display_name: String,
    pub daily_quota_seconds: i64,
    pub is_blocked_completely: bool,
    pub consumed_today_seconds: i64,
    pub on_device_ids: Vec<String>,
    /// Nome de quem criou ("" = desconhecido): nome da pessoa dona do aparelho de origem, senão o nome do aparelho.
    pub created_by: String,
}

#[derive(Debug, Clone)]
pub struct FamilyPersonDto {
    pub person_id: String,
    pub name: String,
    /// DEPENDENTE | RESPONSAVEL
    pub role: String,
    pub color_bg: String,
    pub color_fg: String,
    pub devices: Vec<FamilyPersonDeviceDto>,
    pub today_seconds: i64,
    pub rules: Vec<FamilyPersonRuleDto>,
}

#[derive(Debug, Clone)]
pub struct FamilyPeopleDto {
    pub people: Vec<FamilyPersonDto>,
    /// Aparelhos sem pessoa (D3: nada migra sozinho).
    pub unassigned: Vec<FamilyPersonDeviceDto>,
    /// Corresponsáveis sem pessoa (aparelhos PARENT ativos): seção "Responsáveis".
    pub guardians: Vec<FamilyPersonDeviceDto>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CreatePersonResultDto {
    pub success: bool,
    pub message: String,
    pub person_id: String,
}

fn device_dto(d: people::DeviceView) -> FamilyPersonDeviceDto {
    FamilyPersonDeviceDto {
        device_id: d.device_id,
        name: d.name,
        platform: d.platform,
        kind: d.kind,
        last_seen_utc: d.last_seen_utc,
        disconnected: d.disconnected,
        today_seconds: d.today_seconds,
    }
}

fn created_by(conn: &rusqlite::Connection, overview: &people::FamilyOverview, origin: Option<&str>) -> String {
    // Regra criada neste aparelho não tem origem gravada (só as que chegam pela sincronia têm).
    let Some(origin) = origin else { return "você".into() };
    if origin == sync::merge::local_device_id_from_conn(conn) {
        return "você".into();
    }
    for p in &overview.people {
        if p.devices.iter().any(|d| d.device_id == origin) {
            return p.name.clone();
        }
    }
    conn.query_row(
        "SELECT display_name FROM paired_devices WHERE device_id = ?1",
        [origin],
        |r| r.get::<_, String>(0),
    )
    .unwrap_or_default()
}

fn to_dto(conn: &rusqlite::Connection, o: people::FamilyOverview) -> FamilyPeopleDto {
    let creators: Vec<Vec<String>> = o
        .people
        .iter()
        .map(|p| p.rules.iter().map(|r| created_by(conn, &o, r.origin_device_id.as_deref())).collect())
        .collect();
    FamilyPeopleDto {
        people: o
            .people
            .into_iter()
            .zip(creators)
            .map(|(p, by)| FamilyPersonDto {
                person_id: p.person_id,
                name: p.name,
                role: p.role,
                color_bg: p.color_bg,
                color_fg: p.color_fg,
                devices: p.devices.into_iter().map(device_dto).collect(),
                today_seconds: p.today_seconds,
                rules: p
                    .rules
                    .into_iter()
                    .zip(by)
                    .map(|(r, created_by)| FamilyPersonRuleDto {
                        entity_id: r.entity_id,
                        display_name: r.display_name,
                        daily_quota_seconds: r.daily_quota_seconds,
                        is_blocked_completely: r.is_blocked_completely,
                        consumed_today_seconds: r.consumed_today_seconds,
                        on_device_ids: r.on_device_ids,
                        created_by,
                    })
                    .collect(),
            })
            .collect(),
        unassigned: o.unassigned.into_iter().map(device_dto).collect(),
        guardians: o.guardians.into_iter().map(device_dto).collect(),
        error: None,
    }
}

pub fn get_family_people() -> FamilyPeopleDto {
    let Some(m) = db::try_get_conn() else {
        return FamilyPeopleDto { people: Vec::new(), unassigned: Vec::new(), guardians: Vec::new(), error: Some("Banco de dados indisponível.".into()) };
    };
    let conn = m.lock();
    match people::family_overview(&conn, crate::trusted_time::now_secs()) {
        Ok(o) => to_dto(&conn, o),
        Err(e) => FamilyPeopleDto { people: Vec::new(), unassigned: Vec::new(), guardians: Vec::new(), error: Some(e.message()) },
    }
}

fn feedback(res: Result<(), PeopleError>, ok: &str) -> ActionFeedback {
    match res {
        Ok(()) => ActionFeedback { success: true, message: ok.into() },
        Err(e) => ActionFeedback { success: false, message: e.message() },
    }
}

fn with_conn<T>(f: impl FnOnce(&rusqlite::Connection) -> Result<T, PeopleError>) -> Result<T, PeopleError> {
    let m = db::try_get_conn().ok_or_else(|| PeopleError::Db("Banco de dados indisponível.".into()))?;
    let conn = m.lock();
    f(&conn)
}

/// M3-5a: mudanças nas pessoas vão para o diário (corresponsáveis). Chaves ANTES da trava do banco
/// (fora do Linux o cofre de chaves usa o banco).
fn with_keys_conn<T>(
    f: impl FnOnce(&rusqlite::Connection, &sync::keys::DeviceKeys, i64) -> Result<T, PeopleError>,
) -> Result<T, PeopleError> {
    let keys = sync::keys::DeviceKeys::load_or_create_in_vault().map_err(|e| PeopleError::Db(e.to_string()))?;
    let res = with_conn(|c| f(c, &keys, crate::trusted_time::now_secs()));
    if res.is_ok() {
        sync::service::notify_local_change();
    }
    res
}

pub fn create_family_person(name: String, role: String) -> CreatePersonResultDto {
    match with_keys_conn(|c, k, now| sync::family_sync::create_person_synced(c, k, &name, &role, now)) {
        Ok(person_id) => CreatePersonResultDto { success: true, message: "Pessoa criada.".into(), person_id },
        Err(e) => CreatePersonResultDto { success: false, message: e.message(), person_id: String::new() },
    }
}

pub fn rename_family_person(person_id: String, name: String) -> ActionFeedback {
    feedback(
        with_keys_conn(|c, k, now| sync::family_sync::rename_person_synced(c, k, &person_id, &name, now)),
        "Nome atualizado.",
    )
}

pub fn delete_family_person(person_id: String) -> ActionFeedback {
    feedback(
        with_keys_conn(|c, k, now| sync::family_sync::delete_person_synced(c, k, &person_id, now)),
        "Pessoa removida.",
    )
}

/// `person_id` vazio = "sem pessoa".
pub fn assign_device_to_person(device_id: String, person_id: String) -> ActionFeedback {
    let target = if person_id.is_empty() { None } else { Some(person_id.as_str()) };
    feedback(
        with_keys_conn(|c, k, now| sync::family_sync::assign_device_synced(c, k, &device_id, target, now)),
        "Aparelho movido.",
    )
}

pub fn delete_disconnected_device(device_id: String) -> ActionFeedback {
    feedback(with_conn(|c| people::delete_disconnected_device(c, &device_id)), "Aparelho excluído.")
}

/// MULTI M3-3: "Nova regra para (pessoa)": regra parental que nasce valendo no responsável + aparelhos ativos da pessoa.
pub fn save_rule_for_person(
    person_id: String,
    entity_id: String,
    display_name: String,
    daily_quota_seconds: i64,
    target_type: String,
    pattern: String,
    weekend_quota_seconds: Option<i64>,
    schedule_json: Option<String>,
) -> ActionFeedback {
    let devices = with_conn(|c| {
        let o = people::family_overview(c, crate::trusted_time::now_secs())?;
        let p = o.people.into_iter().find(|p| p.person_id == person_id).ok_or(PeopleError::PersonNotFound)?;
        Ok(p.devices.into_iter().filter(|d| !d.disconnected).map(|d| d.device_id).collect::<Vec<_>>())
    });
    let devices = match devices {
        Ok(d) if d.is_empty() => {
            return ActionFeedback {
                success: false,
                message: "Adicione um aparelho a esta pessoa antes de criar regras para ela.".into(),
            }
        }
        Ok(d) => d,
        Err(e) => return ActionFeedback { success: false, message: e.message() },
    };
    crate::api::simple::save_rule_impl(
        entity_id,
        display_name,
        daily_quota_seconds,
        "PARENTAL".into(),
        target_type,
        pattern,
        weekend_quota_seconds,
        schedule_json,
        Some(devices),
    )
}

// ───────────────────────────── M3-4: convite por link + código ─────────────────────────────

#[derive(Debug, Clone)]
pub struct FamilyInviteDto {
    pub success: bool,
    pub message: String,
    pub invite_id: String,
    /// `chronos-invite:v1:…` (vai também no QR).
    pub link: String,
    /// 8 dígitos, para ditar à parte.
    pub code: String,
    pub expires_at_utc: i64,
    /// Ainda não há senha do responsável: a tela pede e tenta de novo.
    pub needs_guardian_password: bool,
}

#[derive(Debug, Clone)]
pub struct FamilyJoinRequestDto {
    pub invite_id: String,
    pub device_id: String,
    pub display_name: String,
    pub platform: String,
    pub kind: String,
    pub person_id: String,
    pub person_name: String,
    /// DEPENDENTE | RESPONSAVEL
    pub role: String,
    pub requested_at_utc: i64,
}

#[derive(Debug, Clone)]
pub struct FamilyInviteStatusDto {
    /// none | waiting | joined | rejected | error
    pub state: String,
    pub message: String,
    pub parent_display_name: String,
    pub person_name: String,
    pub expires_at_utc: i64,
    /// M3-5b: o convite é de responsável e falta a senha própria de quem entra.
    pub needs_own_password: bool,
}

/// Pai: `person_id` da pessoa (DEPENDENTE) ou "" para corresponsável; senha vazia = usa a já definida.
pub fn create_family_invite(person_id: String, role: String, guardian_password: String) -> FamilyInviteDto {
    let pid = Some(person_id.trim()).filter(|p| !p.is_empty());
    match sync::service::create_family_invite(pid, role.trim(), &guardian_password) {
        Ok(i) => FamilyInviteDto {
            success: true,
            message: String::new(),
            invite_id: i.invite_id,
            link: i.link,
            code: i.code,
            expires_at_utc: i.expires_at_utc,
            needs_guardian_password: false,
        },
        Err(e) => FamilyInviteDto {
            success: false,
            message: e.message(),
            invite_id: String::new(),
            link: String::new(),
            code: String::new(),
            expires_at_utc: 0,
            needs_guardian_password: matches!(
                e,
                sync::invite::InviteError::NeedsGuardianPassword | sync::invite::InviteError::NeedsPasswordForGuardCloud
            ),
        },
    }
}

/// Pai: procura pedidos na nuvem agora e devolve os que esperam aprovação.
pub fn get_family_join_requests() -> Vec<FamilyJoinRequestDto> {
    sync::service::family_join_requests().into_iter().map(request_dto).collect()
}

/// Pai: só os pedidos já recebidos (sem ir à nuvem), para a carga da tela Família.
pub fn get_pending_family_join_requests() -> Vec<FamilyJoinRequestDto> {
    let Some(m) = db::try_get_conn() else { return Vec::new() };
    let conn = m.lock();
    let now = crate::trusted_time::now_secs();
    sync::invite::pending_requests(&conn, now).into_iter().map(request_dto).collect()
}

fn request_dto(r: sync::invite::JoinRequestView) -> FamilyJoinRequestDto {
    FamilyJoinRequestDto {
        invite_id: r.invite_id,
        device_id: r.device_id,
        display_name: r.display_name,
        platform: r.platform,
        kind: r.kind,
        person_id: r.person_id.unwrap_or_default(),
        person_name: r.person_name,
        role: r.role,
        requested_at_utc: r.requested_at_utc,
    }
}

pub fn answer_family_join_request(invite_id: String, approve: bool, name: String) -> ActionFeedback {
    match sync::service::answer_family_join_request(&invite_id, approve, &name) {
        Ok(()) => {
            crate::api::simple::trigger_daemon_nudge();
            ActionFeedback { success: true, message: String::new() }
        }
        Err(e) => ActionFeedback { success: false, message: e.message() },
    }
}

fn status_dto(
    pending: Option<sync::invite::ChildPending>,
    outcome: Option<sync::invite::ChildOutcome>,
    error: Option<String>,
) -> FamilyInviteStatusDto {
    let (parent, person, exp) = pending
        .as_ref()
        .map(|p| (p.parent_display_name.clone(), p.person_name.clone(), p.expires_at_utc))
        .unwrap_or_default();
    let state = match (&error, &outcome, &pending) {
        (Some(_), _, _) => "error",
        (_, Some(sync::invite::ChildOutcome::Joined(_)), _) => "joined",
        (_, Some(sync::invite::ChildOutcome::Rejected), _) => "rejected",
        (_, None, Some(_)) => "waiting",
        _ => "none",
    };
    FamilyInviteStatusDto {
        state: state.into(),
        message: error.unwrap_or_default(),
        parent_display_name: parent,
        person_name: person,
        expires_at_utc: exp,
        needs_own_password: false,
    }
}

/// Filho: abre o convite (link + código) e manda o pedido. M3-5b: convite de responsável pede
/// `guardian_password` (a senha PRÓPRIA de quem entra); vazio = ainda não digitada.
pub fn accept_family_invite(link: String, code: String, guardian_password: String) -> FamilyInviteStatusDto {
    let pass = Some(guardian_password.as_str()).filter(|p| !p.trim().is_empty());
    match sync::service::accept_family_invite(&link, &code, pass) {
        Ok(p) => status_dto(Some(p), None, None),
        Err(e) => {
            let needs = e == sync::invite::InviteError::NeedsOwnPassword;
            FamilyInviteStatusDto { needs_own_password: needs, ..status_dto(None, None, Some(e.message())) }
        }
    }
}

/// Filho: estado do pedido (procura a resposta na nuvem do responsável).
pub fn get_family_invite_status() -> FamilyInviteStatusDto {
    let (pending, outcome) = sync::service::family_invite_status();
    if matches!(outcome, Some(sync::invite::ChildOutcome::Joined(_))) {
        crate::api::simple::trigger_daemon_nudge();
    }
    status_dto(pending, outcome, None)
}

pub fn cancel_family_invite() -> ActionFeedback {
    sync::service::cancel_family_invite();
    ActionFeedback { success: true, message: String::new() }
}

/// M3-5c: corresponsável sai da família por conta própria (D4). Grava a saída e manda pela nuvem/rede; o app
/// então volta ao início. Sem conseguir avisar ninguém, devolve erro e o app não sai.
pub fn leave_family_as_guardian() -> ActionFeedback {
    let seq = match with_keys_conn(|c, k, now| sync::family_sync::prepare_leave_family(c, k, now).map_err(PeopleError::Db)) {
        Ok(seq) => seq,
        Err(e) => {
            let msg = match e {
                PeopleError::Db(m) => m,
                other => other.message(),
            };
            return ActionFeedback { success: false, message: msg };
        }
    };
    sync::service::publish_guardian_leave();
    let uploaded = || {
        db::try_get_conn().is_some_and(|m| sync::family_sync::leave_uploaded_to_cloud(&m.lock(), seq))
    };
    let mut delivered = sync::service::sync_now().is_ok_and(|s| s.cloud_synced || s.peers_synced > 0) || uploaded();
    // M35-LEAVE-DELIVERED: o daemon pode estar subindo a mesma rodada (trava do arquivo da nuvem): espera até 20 s.
    for _ in 0..20 {
        if delivered {
            break;
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
        delivered = uploaded();
    }
    if !delivered {
        return ActionFeedback {
            success: false,
            message: "Não deu para avisar os outros responsáveis agora (sem nuvem nem rede). Tente de novo conectado.".into(),
        };
    }
    // O app volta ao início pelo caminho de sempre (`reset_onboarding_state`, identidade nova).
    ActionFeedback { success: true, message: "Você saiu da família.".into() }
}

/// M3-5c: mostra "Sair da família" só quando este aparelho é responsável e há OUTRO responsável ativo.
pub fn can_leave_family() -> bool {
    let Some(m) = db::try_get_conn() else { return false };
    let conn = m.lock();
    sync::family_sync::can_leave_family(&conn)
}
