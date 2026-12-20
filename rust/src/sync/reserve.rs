//! Reserva de tempo offline: divisão da sobra da cota pelo uso recente de 7 dias,
//! garantindo mínimo de 10 minutos por aparelho quando houver saldo suficiente.

use std::collections::{BTreeMap, HashSet};

use rusqlite::{Connection, OptionalExtension};

use super::merge::{
    collect_usage_spans_in_window, collect_usage_spans_with_sync_flag, consumed_seconds_for_entity,
    list_paired_devices, local_device_id_from_conn, local_device_role, table_exists,
    union_duration_in_window,
};
use super::SyncError;

/// Mínimo garantido por aparelho quando a sobra da cota comporta todos (10 minutos).
pub const MIN_RESERVE_SECS: i64 = 600;

/// Janela de uso recente usada como peso na divisão (7 dias).
pub const RECENT_USAGE_WINDOW_SECS: i64 = 7 * 86_400;

/// Uso recente (7 dias) de um aparelho para um determinado grupo/regra.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceUsage7d {
    pub device_id: String,
    pub recent_7d_secs: i64,
}

fn distribute_proportional(budget: i64, items: &[(String, u128)]) -> BTreeMap<String, i64> {
    let mut out = BTreeMap::new();
    if items.is_empty() {
        return out;
    }
    let budget_u = budget.max(0) as u128;
    let total_w: u128 = items.iter().map(|(_, w)| *w).sum();
    let use_equal = total_w == 0;
    let denom: u128 = if use_equal {
        items.len() as u128
    } else {
        total_w
    };

    let mut sum_floor: u128 = 0;
    let mut rows: Vec<(&str, u128, u128)> = Vec::with_capacity(items.len());
    for (id, w) in items {
        let eff_w = if use_equal { 1 } else { *w };
        let num = budget_u.saturating_mul(eff_w);
        let q = num / denom;
        let rem = num % denom;
        sum_floor += q;
        out.insert(id.clone(), q as i64);
        rows.push((id.as_str(), eff_w, rem));
    }

    let mut leftover = budget_u.saturating_sub(sum_floor);
    if leftover > 0 {
        rows.sort_by(|a, b| {
            b.2.cmp(&a.2)
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| a.0.cmp(b.0))
        });
        for (id, _, _) in rows {
            if leftover == 0 {
                break;
            }
            if let Some(v) = out.get_mut(id) {
                *v += 1;
            }
            leftover -= 1;
        }
    }
    out
}

/// Divide `remaining_quota_secs` entre os aparelhos participantes proporcionalmente ao uso
/// recente de 7 dias, respeitando `min_reserve_secs` (10 min) sempre que a sobra comportar
/// `N * min_reserve_secs`.
///
/// Invariantes:
/// - Nunca ultrapassa `remaining_quota_secs.max(0)` e a soma exata das reservas é igual à sobra;
/// - Se todos tiverem 0 s de uso recente, divide igualmente;
/// - Se `remaining_quota_secs >= N * min_reserve_secs`, todo aparelho recebe `>= min_reserve_secs`.
pub fn compute_time_reserves(
    remaining_quota_secs: i64,
    devices: &[DeviceUsage7d],
    min_reserve_secs: i64,
) -> BTreeMap<String, i64> {
    let mut agg: BTreeMap<String, u128> = BTreeMap::new();
    for d in devices {
        if d.device_id.trim().is_empty() {
            continue;
        }
        let entry = agg.entry(d.device_id.clone()).or_insert(0);
        *entry = entry.saturating_add(d.recent_7d_secs.max(0) as u128);
    }
    if agg.is_empty() {
        return BTreeMap::new();
    }

    let rem = remaining_quota_secs.max(0);
    if rem == 0 {
        return agg.into_keys().map(|id| (id, 0)).collect();
    }

    let n = agg.len() as i64;
    if n == 1 {
        let only_id = agg.into_keys().next().unwrap_or_default();
        let mut out = BTreeMap::new();
        out.insert(only_id, rem);
        return out;
    }

    let min_floor = min_reserve_secs.max(0);
    let mut active: Vec<(String, u128)> = agg.into_iter().collect();

    if rem < n.saturating_mul(min_floor) {
        return distribute_proportional(rem, &active);
    }

    let mut result: BTreeMap<String, i64> = BTreeMap::new();
    let mut budget = rem as u128;
    let min_u = min_floor as u128;

    loop {
        if active.is_empty() {
            break;
        }
        let total_w: u128 = active.iter().map(|(_, w)| *w).sum();
        let use_equal = total_w == 0;
        let denom = if use_equal {
            active.len() as u128
        } else {
            total_w
        };

        let mut next_active = Vec::with_capacity(active.len());
        let mut clamped_any = false;
        for (id, w) in active {
            let eff_w = if use_equal { 1 } else { w };
            let share = budget.saturating_mul(eff_w) / denom;
            if share < min_u {
                result.insert(id, min_floor);
                budget = budget.saturating_sub(min_u);
                clamped_any = true;
            } else {
                next_active.push((id, w));
            }
        }
        active = next_active;
        if !clamped_any {
            break;
        }
    }

    let rest = distribute_proportional(budget as i64, &active);
    for (id, val) in rest {
        result.insert(id, val);
    }
    result
}

/// Calcula as reservas de tempo para `entity_id` usando o banco local:
/// sobra do dia (`daily_quota_secs - união_hoje`) dividida pelo uso de 7 dias de cada aparelho
/// participante (excluindo aparelhos com papel `PARENT`).
pub fn compute_group_reserves_from_db(
    conn: &Connection,
    entity_id: &str,
    local_device_id: &str,
    daily_quota_secs: i64,
    now_utc: i64,
    day_start_utc: i64,
) -> Result<BTreeMap<String, i64>, SyncError> {
    let window_end = now_utc.max(day_start_utc);
    let consumed_today =
        consumed_seconds_for_entity(conn, entity_id, day_start_utc, window_end)?;
    let remaining = (daily_quota_secs - consumed_today).max(0);

    let scope_opt = super::merge::load_rule_device_scope(conn, entity_id)?;
    let prev_ids: HashSet<String> = super::registry::previous_device_ids(conn)
        .into_iter()
        .collect();
    let cloud_devices: Option<HashSet<String>> = super::registry::cloud_group_devices(conn)
        .map(|v| v.into_iter().collect());
    let local_allowed = !local_device_id.trim().is_empty()
        && !local_device_role(conn).eq_ignore_ascii_case("PARENT")
        && super::merge::rule_applies_to_device(scope_opt.as_deref(), local_device_id);

    let mut participant_ids: Vec<String> = Vec::new();
    if local_allowed {
        participant_ids.push(local_device_id.to_string());
    }
    for peer in list_paired_devices(conn)? {
        if !peer.revoked
            && !peer.role.eq_ignore_ascii_case("PARENT")
            && !prev_ids.contains(&peer.device_id)
            && !participant_ids.contains(&peer.device_id)
            && super::merge::rule_applies_to_device(scope_opt.as_deref(), &peer.device_id)
            && cloud_devices.as_ref().is_none_or(|cd| cd.contains(&peer.device_id))
        {
            participant_ids.push(peer.device_id);
        }
    }

    let win_7d_start = now_utc - RECENT_USAGE_WINDOW_SECS;
    let spans_7d = collect_usage_spans_in_window(conn, Some(entity_id), win_7d_start, now_utc)?;
    let mut by_device: BTreeMap<String, Vec<(i64, i64)>> = BTreeMap::new();
    for sp in spans_7d {
        by_device
            .entry(sp.device_id)
            .or_default()
            .push((sp.started_at_utc, sp.ended_at_utc));
    }

    let devices: Vec<DeviceUsage7d> = participant_ids
        .into_iter()
        .map(|device_id| {
            let recent_7d_secs = by_device
                .get(&device_id)
                .map(|iv| union_duration_in_window(iv, win_7d_start, now_utc))
                .unwrap_or(0);
            DeviceUsage7d {
                device_id,
                recent_7d_secs,
            }
        })
        .collect();

    Ok(compute_time_reserves(remaining, &devices, MIN_RESERVE_SECS))
}

// ───────────────────────── Teto de reserva (S3 / SYNC-4) ─────────────────────────
//
// SYNC-4: "só cai com uso". Na 1ª avaliação do dia local, cada aparelho fixa a própria parte
// da cota (`ReserveShare`) e a grava em `sync_reserve_caps`. Nenhuma rodada da nuvem altera
// essa parte até a próxima meia-noite local (única exceção: mudança explícita do usuário em
// cota/escopo). O restante mostrado é `max(0, parte − uso_deste_aparelho_hoje)`, limitado também
// por `cota − consumido_total_conhecido`.

pub const RESERVE_CAPS_KEY: &str = "sync_reserve_caps";

fn is_zero_i64(v: &i64) -> bool {
    *v == 0
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReserveCaps {
    pub day_start_utc: i64,
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub day_end_utc: i64,
    pub caps: BTreeMap<String, i64>,
    /// Parte congelada deste aparelho no dia, por regra.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub shares: BTreeMap<String, ReserveShare>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReserveShare {
    pub share_secs: i64,
    pub at_utc: i64,
}

impl ReserveCaps {
    pub fn parse(raw: Option<&str>) -> Self {
        raw.and_then(|r| serde_json::from_str(r).ok()).unwrap_or_default()
    }

    /// Tetos válidos para o dia local que começa em `day_start_utc` (de outro dia = nenhum).
    pub fn for_day(self, day_start_utc: i64) -> BTreeMap<String, i64> {
        if self.day_start_utc == day_start_utc {
            self.caps
        } else {
            BTreeMap::new()
        }
    }

    fn resolved_day_end(&self) -> i64 {
        if self.day_end_utc > self.day_start_utc {
            self.day_end_utc
        } else {
            self.day_start_utc + 86_400
        }
    }
}

fn load_json_map_from_conn<V: serde::de::DeserializeOwned>(
    conn: &Connection,
    key: &str,
) -> BTreeMap<String, V> {
    conn.query_row("SELECT value FROM app_config WHERE key = ?1", [key], |r| {
        r.get::<_, String>(0)
    })
    .optional()
    .ok()
    .flatten()
    .and_then(|raw| serde_json::from_str(&raw).ok())
    .unwrap_or_default()
}

fn effective_quota_on_conn(
    conn: &Connection,
    entity_id: &str,
    daily_raw: i64,
    weekend_quota: Option<i64>,
    is_blocked_completely: bool,
    now_utc: i64,
) -> Option<i64> {
    if is_blocked_completely {
        return None;
    }
    let lt = crate::locked_tz::local_time_info_for_conn(conn, now_utc);
    let is_weekend = lt.is_weekend;
    let mut quota = if is_weekend && weekend_quota.unwrap_or(0) > 0 {
        weekend_quota.unwrap()
    } else {
        daily_raw
    };

    let holiday_quotas: BTreeMap<String, i64> = load_json_map_from_conn(conn, "holiday_quotas");
    if let Some(&hq) = holiday_quotas.get(entity_id) {
        let ds = &lt.today_date;
        if let Some(ymd) = crate::holidays::parse_ymd(ds) {
            let custom: BTreeMap<String, String> =
                load_json_map_from_conn(conn, "custom_holidays");
            let is_holiday = crate::holidays::national_holidays(ymd.0).contains_key(&ymd)
                || custom.contains_key(ds);
            if is_holiday {
                quota = hq;
            }
        }
    }
    (quota > 0).then_some(quota)
}

fn rule_quota_from_conn(conn: &Connection, entity_id: &str, now_utc: i64) -> Option<i64> {
    let row: Option<(i64, Option<i64>, i64)> = conn
        .query_row(
            "SELECT daily_quota_seconds, weekend_quota_seconds, COALESCE(is_blocked_completely, 0)
             FROM rules WHERE entity_id = ?1",
            [entity_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .ok()
        .flatten();
    let (daily_raw, weekend_quota, blocked) = row?;
    effective_quota_on_conn(conn, entity_id, daily_raw, weekend_quota, blocked != 0, now_utc)
}

fn active_scope_devices_for_reserve(
    conn: &Connection,
    entity_id: &str,
    local_device_id: &str,
) -> Result<Vec<String>, SyncError> {
    if local_device_id.trim().is_empty()
        || local_device_role(conn).eq_ignore_ascii_case("PARENT")
    {
        return Ok(Vec::new());
    }
    let scope_opt = super::merge::load_rule_device_scope(conn, entity_id)?;
    if !super::merge::rule_applies_to_device(scope_opt.as_deref(), local_device_id) {
        return Ok(Vec::new());
    }
    let prev_ids: HashSet<String> = super::registry::previous_device_ids(conn)
        .into_iter()
        .collect();
    let cloud_devices: Option<HashSet<String>> = super::registry::cloud_group_devices(conn)
        .map(|v| v.into_iter().collect());

    let mut participant_ids = vec![local_device_id.to_string()];
    for peer in list_paired_devices(conn)? {
        if !peer.revoked
            && !peer.role.eq_ignore_ascii_case("PARENT")
            && !prev_ids.contains(&peer.device_id)
            && peer.device_id != local_device_id
            && !participant_ids.contains(&peer.device_id)
            && super::merge::rule_applies_to_device(scope_opt.as_deref(), &peer.device_id)
            && cloud_devices.as_ref().is_none_or(|cd| cd.contains(&peer.device_id))
        {
            participant_ids.push(peer.device_id);
        }
    }
    Ok(participant_ids)
}

fn yesterday_and_7d_window(
    conn: &Connection,
    day_start_utc: i64,
    prev_day_bounds: Option<(i64, i64)>,
) -> (i64, i64) {
    let (probe_start, _, _) = crate::db::local_day_bounds_and_date(conn, day_start_utc + 4 * 3600);
    if probe_start == day_start_utc {
        let (yest_start, _, _) =
            crate::db::local_day_bounds_and_date(conn, day_start_utc - 12 * 3600);
        let (win_7d_start, _, _) = crate::db::local_day_bounds_and_date(
            conn,
            day_start_utc + 4 * 3600 - RECENT_USAGE_WINDOW_SECS,
        );
        (yest_start, win_7d_start)
    } else {
        let yest_start = match prev_day_bounds {
            Some((ps, pe)) if ps < day_start_utc && pe == day_start_utc => ps,
            _ => day_start_utc - 86_400,
        };
        (yest_start, day_start_utc - RECENT_USAGE_WINDOW_SECS)
    }
}

fn has_yesterday_batch(conn: &Connection, peer_id: &str, yesterday_start_utc: i64) -> bool {
    if !table_exists(conn, "sync_journal_remote") {
        return false;
    }
    conn.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM sync_journal_remote
            WHERE device_id = ?1 AND created_at_utc >= ?2
         )",
        rusqlite::params![peer_id, yesterday_start_utc],
        |r| r.get::<_, bool>(0),
    )
    .unwrap_or(false)
}

fn local_usage_in_window(
    conn: &Connection,
    entity_id: &str,
    local_device_id: &str,
    window_start: i64,
    window_end: i64,
) -> i64 {
    collect_usage_spans_with_sync_flag(conn, Some(entity_id), window_start, window_end)
        .map(|spans| {
            let iv: Vec<(i64, i64)> = spans
                .into_iter()
                .filter(|(sp, synced)| {
                    sp.device_id == local_device_id || (!*synced && sp.device_id == "local_device")
                })
                .map(|(sp, _)| (sp.started_at_utc, sp.ended_at_utc))
                .collect();
            union_duration_in_window(&iv, window_start, window_end)
        })
        .unwrap_or(0)
}

/// Calcula a parte fixa do dia para `local_device_id` em `entity_id`:
/// - Usa os pesos dos 7 dias fechados `[win_7d_start, day_start_utc)` SOMENTE se o lote de ontem
///   de todos os aparelhos ativos do escopo já tiver chegado.
/// - Caso contrário, divisão igual `cota / N` arredondada para baixo (garantindo soma ≤ cota).
fn compute_daily_frozen_share(
    conn: &Connection,
    entity_id: &str,
    local_device_id: &str,
    daily_quota_secs: i64,
    day_start_utc: i64,
    prev_day_bounds: Option<(i64, i64)>,
) -> Result<Option<i64>, SyncError> {
    if daily_quota_secs <= 0 {
        return Ok(None);
    }
    let participants = active_scope_devices_for_reserve(conn, entity_id, local_device_id)?;
    if participants.len() <= 1 {
        return Ok(None);
    }
    let (yesterday_start_utc, win_7d_start) =
        yesterday_and_7d_window(conn, day_start_utc, prev_day_bounds);
    let all_have_yesterday = participants
        .iter()
        .filter(|id| id.as_str() != local_device_id)
        .all(|id| has_yesterday_batch(conn, id, yesterday_start_utc));

    if !all_have_yesterday {
        return Ok(Some(daily_quota_secs / (participants.len() as i64)));
    }

    let spans_7d =
        collect_usage_spans_with_sync_flag(conn, Some(entity_id), win_7d_start, day_start_utc)?;
    let mut by_device: BTreeMap<String, Vec<(i64, i64)>> = BTreeMap::new();
    for (sp, synced) in spans_7d {
        let dev = if !synced && sp.device_id == "local_device" {
            local_device_id.to_string()
        } else {
            sp.device_id
        };
        by_device
            .entry(dev)
            .or_default()
            .push((sp.started_at_utc, sp.ended_at_utc));
    }

    let devices: Vec<DeviceUsage7d> = participants
        .into_iter()
        .map(|device_id| {
            let recent_7d_secs = by_device
                .get(&device_id)
                .map(|iv| union_duration_in_window(iv, win_7d_start, day_start_utc))
                .unwrap_or(0);
            DeviceUsage7d {
                device_id,
                recent_7d_secs,
            }
        })
        .collect();

    let reserves = compute_time_reserves(daily_quota_secs, &devices, MIN_RESERVE_SECS);
    Ok(reserves.get(local_device_id).copied())
}

fn list_all_rule_ids(conn: &Connection) -> Result<Vec<String>, SyncError> {
    let mut stmt = conn.prepare("SELECT entity_id FROM rules")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    Ok(rows.filter_map(Result::ok).collect())
}

#[allow(clippy::too_many_arguments)]
fn compute_share_and_cap_for_entity(
    conn: &Connection,
    entity_id: &str,
    local_device_id: &str,
    now_utc: i64,
    day_start_utc: i64,
    day_end_utc: i64,
    quota: i64,
    prev_day_bounds: Option<(i64, i64)>,
) -> Result<Option<(i64, i64)>, SyncError> {
    if quota <= 0 || !super::merge::is_rule_active_on_local_device(conn, entity_id) {
        return Ok(None);
    }
    let Some(share) = compute_daily_frozen_share(
        conn,
        entity_id,
        local_device_id,
        quota,
        day_start_utc,
        prev_day_bounds,
    )?
    else {
        return Ok(None);
    };
    let local_today =
        local_usage_in_window(conn, entity_id, local_device_id, day_start_utc, day_end_utc);
    let consumed =
        consumed_seconds_for_entity(conn, entity_id, day_start_utc, day_end_utc).unwrap_or(0);
    let cap = (consumed + (share - local_today).max(0)).min(quota);
    let _ = now_utc;
    Ok(Some((share, cap)))
}

fn freeze_reserve_caps_for_day(
    conn: &Connection,
    local_device_id: &str,
    now_utc: i64,
    day_start_utc: i64,
    day_end_utc: i64,
    prev_day_bounds: Option<(i64, i64)>,
    quota_for: &dyn Fn(&str) -> Option<i64>,
) -> Result<ReserveCaps, SyncError> {
    let entities = list_all_rule_ids(conn)?;
    let mut caps = BTreeMap::new();
    let mut shares = BTreeMap::new();
    for entity in entities {
        let Some(quota) = quota_for(&entity).filter(|q| *q > 0) else {
            continue;
        };
        if let Some((share, cap)) = compute_share_and_cap_for_entity(
            conn,
            &entity,
            local_device_id,
            now_utc,
            day_start_utc,
            day_end_utc,
            quota,
            prev_day_bounds,
        )? {
            shares.insert(
                entity.clone(),
                ReserveShare {
                    share_secs: share,
                    at_utc: now_utc,
                },
            );
            caps.insert(entity, cap);
        }
    }
    let out = ReserveCaps {
        day_start_utc,
        day_end_utc,
        caps,
        shares,
    };
    save_reserve_caps(conn, &out, now_utc)?;
    Ok(out)
}

/// Estado de reserva gravado estritamente além do fim do dia local avaliado e à frente
/// do relógio confiável (`now_utc`): indica avanço artificial de data (ex.: D+2 / 2028).
/// Trocas legítimas de fuso no mesmo instante satisfazem `stored.day_start_utc <= now_utc`
/// e `< day_end_utc`, e recuo simples de 1 dia satisfaz `stored.day_start_utc <= day_end_utc`.
fn is_future_reserve_state(stored: &ReserveCaps, day_end_utc: i64, now_utc: i64) -> bool {
    stored.day_start_utc > now_utc && stored.day_start_utc > day_end_utc
}

fn clear_reserve_caps_if_present(conn: &Connection) -> bool {
    conn.execute("DELETE FROM app_config WHERE key = ?1", [RESERVE_CAPS_KEY])
        .is_ok_and(|n| n > 0)
}

fn log_clock_forward_reserve_tamper(
    conn: &Connection,
    stored_day_start: i64,
    today_day_start: i64,
    now_utc: i64,
) {
    let detail = format!(
        "Reserva futura descartada (stored_day_start_utc={stored_day_start}, today_day_start_utc={today_day_start}, now_utc={now_utc})"
    );
    #[cfg(target_os = "windows")]
    {
        if !cfg!(test) || std::env::var_os("CHRONOS_PROGRAM_DATA_DIR").is_some() {
            let _ = crate::platform::windows::guard::guard_log_tamper(
                "clock_forward_reserve",
                &detail,
            );
            return;
        }
        if let Some(db_path) = conn.path().filter(|p| !p.is_empty() && *p != ":memory:") {
            if let Some(dir) = std::path::Path::new(db_path).parent() {
                let _ = crate::vault::log_tamper_to(
                    &dir.join("tamper.log"),
                    now_utc,
                    "clock_forward_reserve",
                    &detail,
                );
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        super::merge::record_tamper_kind(conn, None, now_utc, "clock_forward_reserve", &detail);
    }
}

fn discard_future_reserve_and_refreeze(
    conn: &Connection,
    local_device_id: &str,
    stored_day_start: i64,
    now_utc: i64,
    day_start_utc: i64,
    day_end_utc: i64,
    quota_for: &dyn Fn(&str) -> Option<i64>,
) -> Result<ReserveCaps, SyncError> {
    let res = freeze_reserve_caps_for_day(
        conn,
        local_device_id,
        now_utc,
        day_start_utc,
        day_end_utc,
        None,
        quota_for,
    );
    if res.is_ok() || clear_reserve_caps_if_present(conn) {
        log_clock_forward_reserve_tamper(conn, stored_day_start, day_start_utc, now_utc);
    }
    res
}

/// SYNC-4: tetos de hoje como o motor deve aplicar agora.
/// - Na 1ª avaliação do dia local (`stored.day_start_utc < day_start_utc`), fixa e grava a parte.
/// - Se o estado gravado estiver no futuro (`is_future_reserve_state`), descarta, registra
///   `clock_forward_reserve` uma vez e recongela a parte normal de hoje.
/// - Se o relógio voltou para um dia anterior legítimo / troca de fuso (`stored.day_start_utc > day_start_utc`),
///   não recalcula nem deixa o restante subir acima do restante gravado ou da parte normal de hoje.
/// - Para regra com parte gravada: `consumido_total + max(0, parte_do_dia − uso_deste_aparelho_hoje)`.
/// - Sem parte (formato antigo legado no mesmo dia): teto estático, como antes.
pub fn effective_reserve_caps(
    conn: &Connection,
    local_device_id: &str,
    day_start_utc: i64,
    day_end_utc: i64,
    now_utc: i64,
) -> BTreeMap<String, i64> {
    if !table_exists(conn, "app_config")
        || !table_exists(conn, "rules")
        || !table_exists(conn, "paired_devices")
    {
        return BTreeMap::new();
    }
    if local_device_role(conn).eq_ignore_ascii_case("PARENT") {
        return BTreeMap::new();
    }

    let mut stored = load_reserve_caps(conn);
    if is_future_reserve_state(&stored, day_end_utc, now_utc) {
        if let Ok(frozen) = discard_future_reserve_and_refreeze(
            conn,
            local_device_id,
            stored.day_start_utc,
            now_utc,
            day_start_utc,
            day_end_utc,
            &|e| rule_quota_from_conn(conn, e, now_utc),
        ) {
            stored = frozen;
        } else {
            return BTreeMap::new();
        }
    }

    if stored.day_start_utc > day_start_utc {
        let stored_end = stored.resolved_day_end();
        let mut out = BTreeMap::new();
        for (entity, &stored_cap) in &stored.caps {
            let consumed_eval =
                consumed_seconds_for_entity(conn, entity, day_start_utc, day_end_utc).unwrap_or(0);
            let consumed_stored =
                consumed_seconds_for_entity(conn, entity, stored.day_start_utc, stored_end)
                    .unwrap_or(0);
            let local_before_stored = local_usage_in_window(
                conn,
                entity,
                local_device_id,
                day_start_utc,
                stored.day_start_utc.min(day_end_utc),
            );
            let rem_stored = if let Some(sh) = stored.shares.get(entity) {
                let local_stored = local_usage_in_window(
                    conn,
                    entity,
                    local_device_id,
                    stored.day_start_utc,
                    stored_end,
                );
                let quota_stored = rule_quota_from_conn(conn, entity, stored.day_start_utc + 1)
                    .unwrap_or(stored_cap);
                (sh.share_secs - local_stored)
                    .max(0)
                    .min((quota_stored - consumed_stored).max(0))
            } else {
                (stored_cap - consumed_stored).max(0)
            };
            let mut rem_effective = (rem_stored - local_before_stored).max(0);
            if stored.day_start_utc > now_utc {
                if let Some(today_quota) = rule_quota_from_conn(conn, entity, now_utc) {
                    if let Ok(Some(today_share)) = compute_daily_frozen_share(
                        conn,
                        entity,
                        local_device_id,
                        today_quota,
                        day_start_utc,
                        None,
                    ) {
                        let local_today = local_usage_in_window(
                            conn,
                            entity,
                            local_device_id,
                            day_start_utc,
                            day_end_utc,
                        );
                        rem_effective = rem_effective.min((today_share - local_today).max(0));
                    }
                }
            }
            let raw_cap = consumed_eval + rem_effective;
            let cap_today = match rule_quota_from_conn(conn, entity, now_utc) {
                Some(q) => raw_cap.min(q),
                None => raw_cap,
            };
            out.insert(entity.clone(), cap_today);
        }
        return out;
    }

    if stored.day_start_utc < day_start_utc {
        let prev_bounds = (stored.day_start_utc > 0)
            .then_some((stored.day_start_utc, stored.resolved_day_end()));
        if let Ok(frozen) = freeze_reserve_caps_for_day(
            conn,
            local_device_id,
            now_utc,
            day_start_utc,
            day_end_utc,
            prev_bounds,
            &|e| rule_quota_from_conn(conn, e, now_utc),
        ) {
            stored = frozen;
        } else {
            return BTreeMap::new();
        }
    }

    let mut out = stored.caps.clone();
    for (entity, sh) in &stored.shares {
        if !out.contains_key(entity) {
            continue;
        }
        let local_today =
            local_usage_in_window(conn, entity, local_device_id, day_start_utc, day_end_utc);
        let consumed =
            consumed_seconds_for_entity(conn, entity, day_start_utc, day_end_utc).unwrap_or(0);
        out.insert(entity.clone(), consumed + (sh.share_secs - local_today).max(0));
    }
    out
}

/// Aplica o teto a uma cota efetiva (sem teto = cota inalterada; nunca aumenta a cota).
pub fn apply_reserve_cap(quota_secs: i64, cap: Option<i64>) -> i64 {
    match cap {
        Some(c) => quota_secs.min(c.max(0)),
        None => quota_secs,
    }
}

pub fn load_reserve_caps(conn: &Connection) -> ReserveCaps {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM app_config WHERE key = ?1",
            [RESERVE_CAPS_KEY],
            |r| r.get(0),
        )
        .ok();
    ReserveCaps::parse(raw.as_deref())
}

fn save_reserve_caps(conn: &Connection, caps: &ReserveCaps, now_utc: i64) -> Result<(), SyncError> {
    let json = serde_json::to_string(caps).map_err(|e| SyncError::Serialization(e.to_string()))?;
    conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
        rusqlite::params![RESERVE_CAPS_KEY, json, now_utc],
    )?;
    Ok(())
}

pub fn clear_reserve_caps(conn: &Connection) {
    let _ = conn.execute("DELETE FROM app_config WHERE key = ?1", [RESERVE_CAPS_KEY]);
}

/// Sincronização / virada do dia:
/// - No início do dia (`stored.day_start_utc < day_start_utc`), fixa a parte do dia para todas as regras.
/// - No meio do mesmo dia (`stored.day_start_utc == day_start_utc`), NÃO altera partes já congeladas;
///   apenas inicializa regras compartilhadas novas sem parte gravada ou aperta com `tighten_only`.
/// - Se o estado gravado estiver no futuro (`is_future_reserve_state`), descarta, registra
///   `clock_forward_reserve` uma vez e recongela o dia de hoje.
/// - Se o relógio voltou para um dia anterior legítimo / troca de fuso (`stored.day_start_utc > day_start_utc`),
///   não faz nada.
#[allow(clippy::too_many_arguments)]
pub fn refresh_reserve_caps(
    conn: &Connection,
    local_device_id: &str,
    now_utc: i64,
    day_start_utc: i64,
    day_end_utc: i64,
    tighten_only: bool,
    quota_for: &dyn Fn(&str) -> Option<i64>,
) -> Result<ReserveCaps, SyncError> {
    if local_device_role(conn).eq_ignore_ascii_case("PARENT") {
        clear_reserve_caps(conn);
        return Ok(ReserveCaps::default());
    }
    let mut stored = load_reserve_caps(conn);
    if is_future_reserve_state(&stored, day_end_utc, now_utc) {
        return discard_future_reserve_and_refreeze(
            conn,
            local_device_id,
            stored.day_start_utc,
            now_utc,
            day_start_utc,
            day_end_utc,
            quota_for,
        );
    }
    if stored.day_start_utc > day_start_utc {
        return Ok(stored);
    }
    if stored.day_start_utc < day_start_utc {
        let prev_bounds = (stored.day_start_utc > 0)
            .then_some((stored.day_start_utc, stored.resolved_day_end()));
        return freeze_reserve_caps_for_day(
            conn,
            local_device_id,
            now_utc,
            day_start_utc,
            day_end_utc,
            prev_bounds,
            quota_for,
        );
    }

    let entities = list_all_rule_ids(conn)?;
    let mut changed = false;
    if stored.day_end_utc != day_end_utc {
        stored.day_end_utc = day_end_utc;
        changed = true;
    }

    for entity in entities {
        if !tighten_only && stored.shares.contains_key(&entity) {
            continue;
        }
        let Some(quota) = quota_for(&entity).filter(|q| *q > 0) else {
            if tighten_only && (stored.caps.remove(&entity).is_some() || stored.shares.remove(&entity).is_some()) {
                changed = true;
            }
            continue;
        };
        let Some((share, cap)) = compute_share_and_cap_for_entity(
            conn,
            &entity,
            local_device_id,
            now_utc,
            day_start_utc,
            day_end_utc,
            quota,
            None,
        )?
        else {
            continue;
        };

        if tighten_only {
            let new_cap = match stored.caps.get(&entity).copied() {
                Some(old) => cap.min(old),
                None => cap,
            };
            if stored.caps.get(&entity).copied() != Some(new_cap) {
                stored.caps.insert(entity.clone(), new_cap);
                changed = true;
            }
            if let Some(old_sh) = stored.shares.get_mut(&entity) {
                let tight_share = share.min(old_sh.share_secs);
                if tight_share != old_sh.share_secs {
                    old_sh.share_secs = tight_share;
                    changed = true;
                }
            }
        } else if let Some(&old_cap) = stored.caps.get(&entity) {
            // Formato legado sem `shares` para o mesmo dia: congela sem nunca subir o restante.
            let consumed =
                consumed_seconds_for_entity(conn, &entity, day_start_utc, day_end_utc).unwrap_or(0);
            let local_today =
                local_usage_in_window(conn, &entity, local_device_id, day_start_utc, day_end_utc);
            let max_share = (old_cap - consumed).max(0) + local_today;
            let frozen_share = share.min(max_share);
            let new_cap = (consumed + (frozen_share - local_today).max(0))
                .min(quota)
                .min(old_cap);
            stored.shares.insert(
                entity.clone(),
                ReserveShare {
                    share_secs: frozen_share,
                    at_utc: now_utc,
                },
            );
            stored.caps.insert(entity, new_cap);
            changed = true;
        } else {
            // Regra compartilhada nova criada/sincronizada depois da 1ª avaliação do dia.
            stored.shares.insert(
                entity.clone(),
                ReserveShare {
                    share_secs: share,
                    at_utc: now_utc,
                },
            );
            stored.caps.insert(entity, cap);
            changed = true;
        }
    }

    if changed {
        save_reserve_caps(conn, &stored, now_utc)?;
    }
    Ok(stored)
}

/// Única exceção ao congelamento diário (SYNC-4): mudança explícita do usuário no meio do dia
/// (editar a cota, mudar o escopo, copiar/remover grupo ou remover aparelho) recalcula a parte
/// UMA vez e torna a congelá-la.
pub fn recalculate_reserve_caps_on_conn(
    conn: &Connection,
    entity_filter: Option<&str>,
    now_utc: i64,
) -> Result<ReserveCaps, SyncError> {
    if !table_exists(conn, "app_config")
        || !table_exists(conn, "rules")
        || !table_exists(conn, "paired_devices")
    {
        return Ok(ReserveCaps::default());
    }
    if local_device_role(conn).eq_ignore_ascii_case("PARENT") {
        clear_reserve_caps(conn);
        return Ok(ReserveCaps::default());
    }
    let local_id = local_device_id_from_conn(conn);
    let (day_start_utc, day_end_utc, _) = crate::db::local_day_bounds_and_date(conn, now_utc);
    let mut stored = load_reserve_caps(conn);
    if is_future_reserve_state(&stored, day_end_utc, now_utc) {
        return discard_future_reserve_and_refreeze(
            conn,
            &local_id,
            stored.day_start_utc,
            now_utc,
            day_start_utc,
            day_end_utc,
            &|e| rule_quota_from_conn(conn, e, now_utc),
        );
    }
    if stored.day_start_utc > day_start_utc {
        return Ok(stored);
    }
    if stored.day_start_utc < day_start_utc {
        let prev_bounds = (stored.day_start_utc > 0)
            .then_some((stored.day_start_utc, stored.resolved_day_end()));
        return freeze_reserve_caps_for_day(
            conn,
            &local_id,
            now_utc,
            day_start_utc,
            day_end_utc,
            prev_bounds,
            &|e| rule_quota_from_conn(conn, e, now_utc),
        );
    }

    stored.day_end_utc = day_end_utc;
    let targets: Vec<String> = match entity_filter {
        Some(eid) => vec![eid.to_string()],
        None => {
            let mut ids = list_all_rule_ids(conn)?;
            for k in stored.caps.keys().chain(stored.shares.keys()) {
                if !ids.contains(k) {
                    ids.push(k.clone());
                }
            }
            ids
        }
    };

    for entity in targets {
        stored.caps.remove(&entity);
        stored.shares.remove(&entity);
        let Some(quota) = rule_quota_from_conn(conn, &entity, now_utc) else {
            continue;
        };
        if let Some((share, cap)) = compute_share_and_cap_for_entity(
            conn,
            &entity,
            &local_id,
            now_utc,
            day_start_utc,
            day_end_utc,
            quota,
            None,
        )? {
            stored.shares.insert(
                entity.clone(),
                ReserveShare {
                    share_secs: share,
                    at_utc: now_utc,
                },
            );
            stored.caps.insert(entity, cap);
        }
    }

    save_reserve_caps(conn, &stored, now_utc)?;
    Ok(stored)
}

#[cfg(test)]
mod cap_tests {
    use super::*;

    #[test]
    fn cap_never_raises_quota_and_other_days_are_ignored() {
        assert_eq!(apply_reserve_cap(3600, None), 3600);
        assert_eq!(apply_reserve_cap(3600, Some(600)), 600);
        assert_eq!(apply_reserve_cap(600, Some(3600)), 600);
        assert_eq!(apply_reserve_cap(600, Some(-5)), 0);
        let caps = ReserveCaps {
            day_start_utc: 100,
            caps: BTreeMap::from([("yt".to_string(), 5)]),
            ..ReserveCaps::default()
        };
        assert!(caps.clone().for_day(200).is_empty());
        assert_eq!(caps.for_day(100).get("yt"), Some(&5));
    }

    #[test]
    fn future_day_reserve_does_not_exceed_rule_quota() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_utc INTEGER NOT NULL);
             CREATE TABLE rules (
                entity_id TEXT PRIMARY KEY,
                display_name TEXT NOT NULL,
                daily_quota_seconds INTEGER NOT NULL,
                is_blocked_completely INTEGER NOT NULL DEFAULT 0,
                mode TEXT NOT NULL,
                ratchet_locked_until_utc INTEGER,
                updated_at_utc INTEGER NOT NULL,
                target_type TEXT NOT NULL DEFAULT 'APP',
                pattern TEXT,
                weekend_quota_seconds INTEGER,
                schedule_json TEXT
             );
             CREATE TABLE usage_intervals (
                interval_id TEXT PRIMARY KEY,
                entity_id TEXT NOT NULL,
                device_id TEXT NOT NULL,
                started_at_utc INTEGER NOT NULL,
                ended_at_utc INTEGER NOT NULL,
                synced INTEGER NOT NULL DEFAULT 0
             );",
        )
        .unwrap();
        crate::db::migrate_sync_tables(&conn).unwrap();
        conn.execute(
            "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('device_id', 'DEV-W', 0), ('device_role', 'PEER', 0)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc)
             VALUES ('r1', 'Notas', 3600, 'SELF_CONTROL', 0)",
            [],
        )
        .unwrap();

        let (d0_start, d0_end, _) = crate::db::local_day_bounds_and_date(&conn, 1_800_000_000);
        let (d2_start, d2_end, _) = crate::db::local_day_bounds_and_date(&conn, d0_end + 86_400 + 43_200);

        // Consumo de 145s em D e reserva gravada para D+2 com cap 3600.
        conn.execute(
            "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
             VALUES ('u_d0', 'r1', 'DEV-W', ?1, ?2, 0)",
            [d0_start + 100, d0_start + 245],
        )
        .unwrap();
        let future_caps = ReserveCaps {
            day_start_utc: d2_start,
            day_end_utc: d2_end,
            caps: BTreeMap::from([("r1".to_string(), 3600)]),
            shares: BTreeMap::new(),
        };
        save_reserve_caps(&conn, &future_caps, d2_start + 10).unwrap();

        let eff = effective_reserve_caps(&conn, "DEV-W", d0_start, d0_end, d0_start + 300);
        let cap = eff.get("r1").copied();
        assert_ne!(cap, Some(3745), "não pode somar consumo de hoje + remanescente futuro (3745)");
        assert_eq!(apply_reserve_cap(3600, cap), 3600);
        if let Some(c) = cap {
            assert!(c <= 3600, "teto efetivo não pode passar da cota (3600), got {c}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn tz_lock_e3b1_4_reserve_day_and_dow_follow_locked_tz() {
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

        // Friday 2026-07-17 22:00 SP (-03:00) = Saturday 2026-07-18 01:00 UTC (02:00 Lisbon!)
        let fri_2200_sp = jiff::civil::date(2026, 7, 18)
            .at(1, 0, 0, 0)
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .unwrap()
            .timestamp()
            .as_second();

        let quota = effective_quota_on_conn(&conn, "r1", 120, Some(3600), false, fri_2200_sp);
        assert_eq!(quota, Some(120), "sexta 22:00 SP não pode usar weekend_quota (Lisboa já é sábado)");

        // 2026-12-24 22:00 SP = 2026-12-25 01:00 UTC (Natal em Lisboa, véspera em SP!)
        let dec24_2200_sp = jiff::civil::date(2026, 12, 25)
            .at(1, 0, 0, 0)
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .unwrap()
            .timestamp()
            .as_second();
        conn.execute(
            "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('holiday_quotas', '{\"r1\": 5400}', 0)",
            [],
        )
        .unwrap();
        let hq = effective_quota_on_conn(&conn, "r1", 120, Some(3600), false, dec24_2200_sp);
        assert_eq!(hq, Some(120), "24/12 22:00 SP não é Natal (25/12 em Lisboa)");
    }
}
