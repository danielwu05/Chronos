//! S4 (spec §11): alertas e relatório semanal ao responsável.
//!
//! Lado do FILHO (modo parental): repassa o log de tamper local para o diário assinado e detecta
//! "serviço parado" (batimento da rodada de sincronização). Lado do PAI: monta alertas, relatório
//! dos últimos 7 dias e as notificações a mostrar, só com o que já chegou pela sincronização.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::journal::JournalPayload;
use super::keys::DeviceKeys;
use super::merge::{
    append_local_entry, collect_usage_spans_in_window, list_paired_devices, local_anti_cheat_active,
    local_app_mode, local_device_id_from_conn, local_device_role, union_duration_in_window,
};
use super::SyncError;

pub const KIND_SERVICE_STOPPED: &str = "service_stopped";
pub const KIND_GUARDIAN_PASSWORD_FAILED: &str = "guardian_password_failed";
/// Alerta calculado no pai (não vem do diário): filho sem sinal há mais de [`NO_SIGNAL_SECS`].
pub const KIND_NO_SIGNAL: &str = "no_signal";

/// Acordado e sem batimento por mais que isso = Chronos parado com o aparelho ligado.
pub const SERVICE_GAP_SECS: i64 = 30 * 60;
pub const NO_SIGNAL_SECS: i64 = 24 * 3600;

pub fn service_gap_secs() -> i64 {
    crate::profile::scale_secs(SERVICE_GAP_SECS)
}

pub fn no_signal_secs() -> i64 {
    crate::profile::scale_secs(NO_SIGNAL_SECS)
}

const CFG_TAMPER_FORWARDED_UNTIL: &str = "s4_tamper_forwarded_until";
/// Eventos já tratados com data igual ou posterior à marca (mesmo segundo, ou relógio adiantado).
const CFG_TAMPER_FORWARDED_AHEAD: &str = "s4_tamper_forwarded_ahead";
const CFG_HEARTBEAT: &str = "s4_heartbeat";
const CFG_ALERTS_SEEN_AT: &str = "s4_alerts_seen_at";
const CFG_ALERTS_NOTIFIED_AT: &str = "s4_alerts_notified_at";
const CFG_WEEKLY_NOTIFIED_DATE: &str = "s4_weekly_notified_date";

/// Tipos que já entram no diário por outro caminho (não repassar de novo).
fn already_journaled(kind: &str) -> bool {
    kind.starts_with("cloud_")
        || kind == "pairing_lockout"
        || kind == KIND_SERVICE_STOPPED
        || kind == KIND_GUARDIAN_PASSWORD_FAILED
}

fn get_cfg(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM app_config WHERE key = ?1", [key], |r| r.get::<_, String>(0))
        .optional()
        .ok()
        .flatten()
}

fn set_cfg(conn: &Connection, key: &str, value: &str, now_utc: i64) -> Result<(), SyncError> {
    conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
        rusqlite::params![key, value, now_utc],
    )?;
    Ok(())
}

fn cfg_i64(conn: &Connection, key: &str) -> i64 {
    get_cfg(conn, key).and_then(|v| v.parse().ok()).unwrap_or(0)
}

pub fn is_parental_child(conn: &Connection) -> bool {
    local_app_mode(conn).eq_ignore_ascii_case("PARENTAL")
        && local_device_role(conn).eq_ignore_ascii_case("CHILD")
}

// ---------------------------------------------------------------------------
// Filho

/// Repassa ao diário os eventos do log de tamper local ainda não enviados (só filho parental).
/// `events` pode vir em qualquer ordem. Devolve quantos entraram no diário.
pub fn forward_local_tamper_events(
    conn: &Connection,
    keys: &DeviceKeys,
    events: &[crate::vault::TamperEvent],
    now_utc: i64,
) -> Result<usize, SyncError> {
    if !is_parental_child(conn) {
        return Ok(0);
    }
    // A marca nunca passa de agora: um evento com data no futuro (relógio adiantado) calaria todos os seguintes.
    let event_key = |e: &crate::vault::TamperEvent| format!("{}|{}|{}", e.at, e.kind, e.detail);
    let save_mark = |mark: i64, sent: &BTreeSet<String>| -> Result<(), SyncError> {
        let ahead: Vec<String> =
            events.iter().filter(|e| e.at >= mark).map(event_key).filter(|k| sent.contains(k)).collect();
        let json = serde_json::to_string(&ahead).map_err(|e| SyncError::Serialization(e.to_string()))?;
        set_cfg(conn, CFG_TAMPER_FORWARDED_UNTIL, &mark.to_string(), now_utc)?;
        set_cfg(conn, CFG_TAMPER_FORWARDED_AHEAD, &json, now_utc)
    };
    let Some(until_raw) = get_cfg(conn, CFG_TAMPER_FORWARDED_UNTIL) else {
        // Primeira vez neste aparelho: o histórico anterior ao modo parental não vira alerta.
        save_mark(now_utc, &events.iter().map(event_key).collect())?;
        return Ok(0);
    };
    let until: i64 = until_raw.parse().unwrap_or(0);
    let mark = until.min(now_utc);
    let saved: Option<BTreeSet<String>> =
        get_cfg(conn, CFG_TAMPER_FORWARDED_AHEAD).and_then(|v| serde_json::from_str(&v).ok());
    let migrating = saved.is_none();
    // Marca de versão anterior (sem a lista): tudo até ela já foi tratado.
    let mut sent =
        saved.unwrap_or_else(|| events.iter().filter(|e| e.at <= until).map(event_key).collect());
    let mut pending: Vec<&crate::vault::TamperEvent> = events
        .iter()
        .filter(|e| e.at >= mark && !already_journaled(&e.kind) && !sent.contains(&event_key(e)))
        .collect();
    pending.sort_by_key(|e| e.at);
    if pending.is_empty() {
        if migrating {
            save_mark(mark, &sent)?;
        }
        return Ok(0);
    }
    let local_id = local_device_id_from_conn(conn);
    let ac = local_anti_cheat_active(conn, now_utc);
    let mut newest = mark;
    for ev in &pending {
        append_local_entry(
            conn,
            keys,
            &local_id,
            now_utc,
            ac,
            JournalPayload::TamperEvent {
                at_utc: ev.at,
                tamper_kind: ev.kind.clone(),
                detail: ev.detail.clone(),
            },
        )?;
        newest = newest.max(ev.at.min(now_utc));
        sent.insert(event_key(ev));
    }
    save_mark(newest, &sent)?;
    Ok(pending.len())
}

/// Senha do responsável errada neste filho → alerta (direto no diário; o log de tamper não
/// existe em todas as plataformas). `keys` vem de quem chama, carregadas ANTES de travar o
/// banco: fora do Linux `DeviceKeys::load_or_create_in_vault` trava o banco para achar a pasta
/// (chamar com a trava presa = deadlock/ANR).
pub fn record_guardian_password_failure(conn: &Connection, keys: Option<&DeviceKeys>) {
    if !is_parental_child(conn) {
        return;
    }
    let Some(keys) = keys else { return };
    let now = crate::trusted_time::now_secs();
    let local_id = local_device_id_from_conn(conn);
    let _ = append_local_entry(
        conn,
        keys,
        &local_id,
        now,
        local_anti_cheat_active(conn, now),
        JournalPayload::TamperEvent {
            at_utc: now,
            tamper_kind: KIND_GUARDIAN_PASSWORD_FAILED.to_string(),
            detail: "Senha do responsável digitada errada neste aparelho.".to_string(),
        },
    );
}

/// Leituras de relógio para detectar "serviço parado".
/// - `awake_secs`: relógio monotônico que NÃO anda com o aparelho suspenso;
/// - `boot_secs`: tempo desde o boot (anda na suspensão). Menor que o anterior = reiniciou.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clocks {
    pub awake_secs: i64,
    pub boot_secs: i64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct Heartbeat {
    wall: i64,
    awake: i64,
    boot: i64,
}

#[cfg(unix)]
pub fn read_clocks() -> Option<Clocks> {
    fn secs(clock: libc::clockid_t) -> Option<i64> {
        let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        // SAFETY: ponteiro válido para uma timespec local.
        (unsafe { libc::clock_gettime(clock, &mut ts) } == 0).then_some(ts.tv_sec as i64)
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let boot = secs(libc::CLOCK_BOOTTIME)?;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let boot = secs(libc::CLOCK_MONOTONIC)?;
    Some(Clocks { awake_secs: secs(libc::CLOCK_MONOTONIC)?, boot_secs: boot })
}

#[cfg(windows)]
pub fn read_clocks() -> Option<Clocks> {
    // GetTickCount64 conta a suspensão; QueryUnbiasedInterruptTime não (unidades de 100 ns).
    let boot_ms = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() };
    let mut unbiased: u64 = 0;
    let ok = unsafe {
        windows::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime(&mut unbiased)
    };
    if !ok.as_bool() {
        return None;
    }
    Some(Clocks { awake_secs: (unbiased / 10_000_000) as i64, boot_secs: (boot_ms / 1000) as i64 })
}

#[cfg(not(any(unix, windows)))]
pub fn read_clocks() -> Option<Clocks> {
    None
}

/// Batimento do filho: se, no MESMO boot, o aparelho ficou acordado mais de [`SERVICE_GAP_SECS`]
/// sem nenhuma rodada do Chronos, grava `service_stopped` no diário. Devolve os minutos parados.
pub fn record_heartbeat(
    conn: &Connection,
    keys: &DeviceKeys,
    clocks: Clocks,
    now_utc: i64,
) -> Result<Option<i64>, SyncError> {
    if !is_parental_child(conn) {
        let _ = conn.execute("DELETE FROM app_config WHERE key = ?1", [CFG_HEARTBEAT]);
        return Ok(None);
    }
    let prev: Option<Heartbeat> =
        get_cfg(conn, CFG_HEARTBEAT).and_then(|raw| serde_json::from_str(&raw).ok());
    let mut stopped = None;
    if let Some(p) = prev {
        let same_boot = clocks.boot_secs >= p.boot;
        let awake_gap = clocks.awake_secs - p.awake;
        if same_boot && awake_gap > service_gap_secs() {
            let mins = awake_gap / 60;
            let local_id = local_device_id_from_conn(conn);
            append_local_entry(
                conn,
                keys,
                &local_id,
                now_utc,
                local_anti_cheat_active(conn, now_utc),
                JournalPayload::TamperEvent {
                    at_utc: now_utc,
                    tamper_kind: KIND_SERVICE_STOPPED.to_string(),
                    detail: format!(
                        "O Chronos ficou parado por {mins} min com o aparelho ligado (desde {}).",
                        p.wall
                    ),
                },
            )?;
            stopped = Some(mins);
        }
    }
    let hb = Heartbeat { wall: now_utc, awake: clocks.awake_secs, boot: clocks.boot_secs };
    let json = serde_json::to_string(&hb).map_err(|e| SyncError::Serialization(e.to_string()))?;
    set_cfg(conn, CFG_HEARTBEAT, &json, now_utc)?;
    Ok(stopped)
}

// ---------------------------------------------------------------------------
// Pai

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParentalAlert {
    pub device_id: String,
    pub device_name: String,
    pub at_utc: i64,
    /// Quando o pai recebeu (base do lido/não lido e das notificações).
    pub received_at_utc: i64,
    pub kind: String,
    pub detail: String,
    pub unread: bool,
}

struct ChildRef {
    device_id: String,
    name: String,
    last_seen_utc: i64,
    active: bool,
}

fn children(conn: &Connection) -> Result<Vec<ChildRef>, SyncError> {
    Ok(list_paired_devices(conn)?
        .into_iter()
        .filter(|d| {
            d.role.eq_ignore_ascii_case("CHILD")
                && (!d.revoked || d.last_sync_status == "left_parental")
        })
        .map(|d| ChildRef {
            active: !d.revoked,
            device_id: d.device_id,
            name: d.display_name,
            last_seen_utc: d.last_seen_utc,
        })
        .collect())
}

/// Alertas dos filhos, mais recentes primeiro (inclui "sem sinal" calculado na hora).
pub fn list_alerts(conn: &Connection, now_utc: i64, limit: usize) -> Result<Vec<ParentalAlert>, SyncError> {
    let seen_at = cfg_i64(conn, CFG_ALERTS_SEEN_AT);
    let mut out = Vec::new();
    for child in children(conn)? {
        let mut stmt = conn.prepare(
            "SELECT payload_json, received_at_utc FROM sync_journal_remote
             WHERE device_id = ?1 AND payload_type = 'tamper_event'
             ORDER BY seq DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(rusqlite::params![&child.device_id, limit as i64], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?;
        for (raw, received) in rows.flatten() {
            if let Ok(JournalPayload::TamperEvent { at_utc, tamper_kind, detail }) =
                serde_json::from_str::<JournalPayload>(&raw)
            {
                out.push(ParentalAlert {
                    device_id: child.device_id.clone(),
                    device_name: child.name.clone(),
                    at_utc,
                    received_at_utc: received,
                    kind: tamper_kind,
                    detail,
                    unread: received > seen_at,
                });
            }
        }
        let mut rej_stmt = conn.prepare(
            "SELECT created_at_utc, rejected_reason, received_at_utc FROM sync_journal_remote
             WHERE device_id = ?1 AND payload_type IN ('rule_upsert', 'rule_delete')
               AND rejected_reason IS NOT NULL
             ORDER BY seq DESC LIMIT ?2",
        )?;
        let rej_rows = rej_stmt.query_map(rusqlite::params![&child.device_id, limit as i64], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
        })?;
        for (at_utc, detail, received) in rej_rows.flatten() {
            out.push(ParentalAlert {
                device_id: child.device_id.clone(),
                device_name: child.name.clone(),
                at_utc,
                received_at_utc: received,
                kind: "sync_loosening_rejected".to_string(),
                detail,
                unread: received > seen_at,
            });
        }
        let no_signal_limit = no_signal_secs();
        if child.active && child.last_seen_utc > 0 && now_utc - child.last_seen_utc > no_signal_limit {
            let since = child.last_seen_utc + no_signal_limit;
            out.push(ParentalAlert {
                device_id: child.device_id.clone(),
                device_name: child.name.clone(),
                at_utc: child.last_seen_utc,
                received_at_utc: since,
                kind: KIND_NO_SIGNAL.to_string(),
                detail: format!(
                    "Sem sinal há {} h (desligado, sem internet ou Chronos removido).",
                    (now_utc - child.last_seen_utc) / 3600
                ),
                unread: since > seen_at,
            });
        }
    }
    out.sort_by(|a, b| b.received_at_utc.cmp(&a.received_at_utc).then(b.at_utc.cmp(&a.at_utc)));
    out.truncate(limit);
    Ok(out)
}

pub fn mark_alerts_seen(conn: &Connection, now_utc: i64) -> Result<(), SyncError> {
    set_cfg(conn, CFG_ALERTS_SEEN_AT, &now_utc.to_string(), now_utc)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuleWeekUsage {
    pub entity_id: String,
    pub display_name: String,
    pub seconds: i64,
    pub daily_quota_seconds: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WeeklyReport {
    pub device_id: String,
    pub device_name: String,
    pub period_start_utc: i64,
    pub period_end_utc: i64,
    pub total_seconds: i64,
    pub rules: Vec<RuleWeekUsage>,
    pub attempts: i64,
    pub alerts: i64,
    pub rules_changed: i64,
    /// Dias (de 7) em que nenhuma regra com cota passou do limite.
    pub days_within_quota: i64,
    /// Dias seguidos dentro da cota, contando a partir de ontem para trás.
    pub streak_days: i64,
}

/// Início do dia local `days_ago` dias antes de hoje.
pub(crate) fn local_day_start(conn: &Connection, now_utc: i64, days_ago: i64) -> i64 {
    let (today_start, _, _) = crate::locked_tz::day_bounds_and_date_for_conn(conn, now_utc);
    if days_ago == 0 {
        return today_start;
    }
    crate::locked_tz::day_bounds_and_date_for_conn(
        conn,
        today_start + 43_200 - days_ago * 86_400,
    )
    .0
}

/// Relatório dos 7 dias completos antes de hoje (hora local do pai).
pub fn weekly_report(conn: &Connection, device_id: &str, now_utc: i64) -> Result<WeeklyReport, SyncError> {
    let child = children(conn)?
        .into_iter()
        .find(|c| c.device_id == device_id)
        .ok_or_else(|| SyncError::UnknownDevice(device_id.to_string()))?;
    let day_starts: Vec<i64> = (0..=7).rev().map(|k| local_day_start(conn, now_utc, k)).collect();
    let (start, end) = (day_starts[0], day_starts[7]);

    let rules: Vec<(String, String, i64)> = {
        let mut stmt = conn.prepare(
            "SELECT entity_id, display_name, daily_quota_seconds FROM rules
             WHERE UPPER(mode) = 'PARENTAL' ORDER BY display_name, entity_id",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        rows.filter_map(Result::ok).collect()
    };
    let spans = collect_usage_spans_in_window(conn, None, start, end)?;
    let mut by_entity: BTreeMap<String, Vec<(i64, i64)>> = BTreeMap::new();
    let mut all: Vec<(i64, i64)> = Vec::new();
    for sp in spans.iter().filter(|s| s.device_id == device_id) {
        by_entity.entry(sp.entity_id.clone()).or_default().push((sp.started_at_utc, sp.ended_at_utc));
        all.push((sp.started_at_utc, sp.ended_at_utc));
    }
    let rule_usage: Vec<RuleWeekUsage> = rules
        .iter()
        .map(|(id, name, quota)| RuleWeekUsage {
            entity_id: id.clone(),
            display_name: name.clone(),
            seconds: by_entity.get(id).map(|iv| union_duration_in_window(iv, start, end)).unwrap_or(0),
            daily_quota_seconds: *quota,
        })
        .collect();

    // Dia dentro da cota = nenhuma regra com cota (> 0) passou do limite naquele dia.
    let day_ok: Vec<bool> = (0..7)
        .map(|d| {
            let (ds, de) = (day_starts[d], day_starts[d + 1]);
            rules.iter().filter(|(_, _, q)| *q > 0).all(|(id, _, q)| {
                by_entity.get(id).map(|iv| union_duration_in_window(iv, ds, de)).unwrap_or(0) <= *q
            })
        })
        .collect();
    let streak_days = day_ok.iter().rev().take_while(|ok| **ok).count() as i64;

    let count = |sql: &str, params: &[&dyn rusqlite::ToSql]| -> i64 {
        conn.query_row(sql, params, |r| r.get(0)).unwrap_or(0)
    };
    let attempts = count(
        "SELECT COUNT(*) FROM sync_journal_remote WHERE device_id = ?1 AND payload_type = 'attempt'
         AND created_at_utc >= ?2 AND created_at_utc < ?3",
        &[&device_id, &start, &end],
    );
    let alerts = count(
        "SELECT COUNT(*) FROM sync_journal_remote WHERE device_id = ?1 AND payload_type = 'tamper_event'
         AND created_at_utc >= ?2 AND created_at_utc < ?3",
        &[&device_id, &start, &end],
    );
    // Regras parentais alteradas na semana: por este responsável e pelos outros responsáveis.
    let rules_changed = count(
        "SELECT COUNT(*) FROM sync_journal_local WHERE payload_type IN ('rule_upsert', 'rule_delete')
         AND created_at_utc >= ?1 AND created_at_utc < ?2",
        &[&start, &end],
    ) + count(
        "SELECT COUNT(*) FROM sync_journal_remote r JOIN paired_devices d ON d.device_id = r.device_id
         WHERE UPPER(d.role) = 'PARENT' AND r.payload_type IN ('rule_upsert', 'rule_delete')
         AND r.created_at_utc >= ?1 AND r.created_at_utc < ?2",
        &[&start, &end],
    );

    Ok(WeeklyReport {
        device_id: device_id.to_string(),
        device_name: child.name,
        period_start_utc: start,
        period_end_utc: end,
        total_seconds: union_duration_in_window(&all, start, end),
        rules: rule_usage,
        attempts,
        alerts,
        rules_changed,
        days_within_quota: day_ok.iter().filter(|ok| **ok).count() as i64,
        streak_days,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParentalNotification {
    pub title: String,
    pub body: String,
}

pub fn alert_title(kind: &str) -> &'static str {
    match kind {
        KIND_SERVICE_STOPPED => "Chronos parado",
        KIND_NO_SIGNAL => "Sem sinal",
        KIND_GUARDIAN_PASSWORD_FAILED => "Senha do responsável errada",
        "pairing_lockout" => "Códigos de pareamento errados",
        "unlock_failed" => "Tentativa de destravar",
        "window_switch_burst" => "Troca de janelas suspeita",
        "safe_mode" => "Modo de Segurança",
        k if k.starts_with("cloud_") => "Sincronização adulterada",
        _ => "Tentativa de burlar",
    }
}

/// Notificações novas para o pai (cada alerta só uma vez; relatório semanal às segundas).
/// Fora do papel de responsável devolve vazio.
pub fn take_notifications(conn: &Connection, now_utc: i64) -> Result<Vec<ParentalNotification>, SyncError> {
    let is_parent = local_app_mode(conn).eq_ignore_ascii_case("PARENTAL")
        && local_device_role(conn).eq_ignore_ascii_case("PARENT");
    if !is_parent {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    let notified_at = get_cfg(conn, CFG_ALERTS_NOTIFIED_AT).and_then(|v| v.parse::<i64>().ok());
    let alerts = list_alerts(conn, now_utc, 50)?;
    match notified_at {
        // 1ª vez: não despeja o histórico em notificações.
        None => {}
        Some(at) => {
            let fresh: Vec<&ParentalAlert> = alerts.iter().filter(|a| a.received_at_utc > at).collect();
            if fresh.len() > 3 {
                out.push(ParentalNotification {
                    title: format!("{} alertas da família", fresh.len()),
                    body: "Abra a aba Família para ver os detalhes.".to_string(),
                });
            } else {
                for a in fresh.iter().rev() {
                    out.push(ParentalNotification {
                        title: format!("{}: {}", a.device_name, alert_title(&a.kind)),
                        body: a.detail.clone(),
                    });
                }
            }
        }
    }
    let newest_received = alerts.iter().map(|a| a.received_at_utc).max().unwrap_or(0);
    let mark = newest_received.max(notified_at.unwrap_or(now_utc));
    set_cfg(conn, CFG_ALERTS_NOTIFIED_AT, &mark.to_string(), now_utc)?;

    let lt = crate::locked_tz::local_time_info_for_conn(conn, now_utc);
    let kids = children(conn)?;
    if lt.dow == 1 && !kids.is_empty() && get_cfg(conn, CFG_WEEKLY_NOTIFIED_DATE).as_deref() != Some(&lt.today_date) {
        set_cfg(conn, CFG_WEEKLY_NOTIFIED_DATE, &lt.today_date, now_utc)?;
        for c in kids {
            if let Ok(r) = weekly_report(conn, &c.device_id, now_utc) {
                out.push(ParentalNotification {
                    title: format!("Relatório semanal: {}", r.device_name),
                    body: format!(
                        "{} h {} min de uso · {} tentativas · {} alertas · {}/7 dias dentro da cota",
                        r.total_seconds / 3600,
                        (r.total_seconds % 3600) / 60,
                        r.attempts,
                        r.alerts,
                        r.days_within_quota
                    ),
                });
            }
        }
    }
    Ok(out)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    struct TzGuard(Option<std::ffi::OsString>);
    impl TzGuard {
        fn set(tz: &str) -> Self {
            extern "C" {
                fn tzset();
            }
            let prev = std::env::var_os("TZ");
            std::env::set_var("TZ", tz);
            unsafe {
                tzset();
            }
            Self(prev)
        }
    }
    impl Drop for TzGuard {
        fn drop(&mut self) {
            extern "C" {
                fn tzset();
            }
            crate::locked_tz::invalidate_cache();
            match &self.0 {
                Some(v) => std::env::set_var("TZ", v),
                None => std::env::remove_var("TZ"),
            }
            unsafe {
                tzset();
            }
        }
    }

    #[test]
    fn tz_lock_e3b1_5_guardian_day_start_and_weekly_follow_locked_tz() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _tz = TzGuard::set("Europe/Lisbon");

        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema_on_conn(&conn).unwrap();
        conn.execute(
            "INSERT INTO app_config (key, value, updated_at_utc)
             VALUES (?1, 'America/Sao_Paulo', 0)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [crate::locked_tz::CONFIG_KEY],
        )
        .unwrap();
        crate::locked_tz::set_cache_for_test(
            jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap(),
        );

        let utc = |y: i16, m: i8, d: i8, h: i8, min: i8| {
            jiff::civil::date(y, m, d)
                .at(h, min, 0, 0)
                .to_zoned_datetime(jiff::tz::TimeZone::UTC)
                .unwrap()
                .timestamp()
                .as_second()
        };

        // Monday 2026-12-07 22:00 SP = Tuesday 2026-12-08 01:00 UTC (01:00 Lisbon!)
        let mon_2200_sp = utc(2026, 12, 8, 1, 0);
        // Expected start of 2026-12-07 in SP = 2026-12-07 03:00 UTC
        assert_eq!(local_day_start(&conn, mon_2200_sp, 0), utc(2026, 12, 7, 3, 0));
        assert_eq!(local_day_start(&conn, mon_2200_sp, 1), utc(2026, 12, 6, 3, 0));

        // Weekly report triggers on Monday SP even when Lisbon is already Tuesday.
        set_cfg(&conn, "app_mode", "PARENTAL", mon_2200_sp).unwrap();
        set_cfg(&conn, "device_role", "PARENT", mon_2200_sp).unwrap();
        conn.execute(
            "INSERT INTO paired_devices (device_id, display_name, role, ed25519_public, x25519_public, paired_at_utc, revoked)
             VALUES ('DEV-KID', 'Filho', 'CHILD', ZEROBLOB(32), ZEROBLOB(32), 0, 0)",
            [],
        )
        .unwrap();
        let notes = take_notifications(&conn, mon_2200_sp).unwrap();
        assert!(
            notes.iter().any(|n| n.title.contains("Relatório semanal")),
            "segunda 22:00 SP deve disparar relatório semanal mesmo com Lisboa na terça: {notes:?}"
        );
    }
}
