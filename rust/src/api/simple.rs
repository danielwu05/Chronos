use crate::db;
use crate::engine;
use crate::frb_generated::StreamSink;
use std::io::Write;
use std::net::{SocketAddr, TcpStream};
use std::thread;
use std::time::Duration;

pub(crate) fn trigger_daemon_nudge() {
    crate::local_api::notify_state_changed();
    thread::spawn(|| {
        let addr: SocketAddr = crate::profile::api_host().parse().unwrap();
        if let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(120)) {
            let _ = stream.set_write_timeout(Some(Duration::from_millis(120)));
            let _ = stream.write_all(
                b"POST /api/nudge HTTP/1.1\r\nHost: 127.0.0.1:4545\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            let _ = stream.flush();
        }
    });
}

#[flutter_rust_bridge::frb(init)]
pub fn init_app() {
    flutter_rust_bridge::setup_default_user_utils();
}

pub struct EngineStatus {
    pub platform: String,
    pub is_daemon_running: bool,
    pub current_timestamp_utc: i64,
}

pub fn get_engine_status() -> EngineStatus {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;

    EngineStatus {
        platform: std::env::consts::OS.to_string(),
        is_daemon_running: true,
        current_timestamp_utc: now,
    }
}

pub fn setup_database(app_data_dir: String) -> bool {
    let db_name = if crate::profile::is_dev() { "chronos-dev.db" } else { "chronos.db" };
    let db_path = format!("{}/{}", app_data_dir, db_name);
    let ok = db::init_db(&db_path).is_ok();
    if ok {
        // The desktop pill runs in the installed daemon, away from the app bundle: record where
        // the bundle is so the pill can load the style fonts from its flutter_assets.
        if let Some(bundle) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())) {
            if bundle.join("data/flutter_assets/assets/fonts").is_dir() {
                let _ = db::set_config("app_bundle_dir", &bundle.to_string_lossy());
            }
        }
        crate::proxy::ensure_proxy_running();
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(900));
            let _ = crate::launchers::sync_launcher_proxy_if_configured();
        });
    }
    ok
}

// ----------------- ONBOARDING E PAREAMENTO -----------------

pub struct OnboardingStateDto {
    pub is_onboarded: bool,
    pub app_mode: String,
    pub device_role: String,
    pub device_id: String,
    pub pairing_code: String,
    pub is_paired: bool,
    pub pairing_payload_qr: String,
}

pub fn get_onboarding_state() -> OnboardingStateDto {
    match db::get_onboarding_state() {
        Ok(state) => OnboardingStateDto {
            is_onboarded: state.is_onboarded,
            app_mode: state.app_mode,
            device_role: state.device_role,
            device_id: state.device_id,
            pairing_code: state.pairing_code,
            is_paired: state.is_paired,
            pairing_payload_qr: state.pairing_payload_qr,
        },
        Err(_) => OnboardingStateDto {
            is_onboarded: false,
            app_mode: "SELF_CONTROL".to_string(),
            device_role: "NONE".to_string(),
            device_id: "DEV-0001".to_string(),
            pairing_code: "CHR-1000".to_string(),
            is_paired: false,
            pairing_payload_qr: "".to_string(),
        },
    }
}

pub fn save_onboarding_choice(
    app_mode: String,
    device_role: String,
    pairing_secret: Option<String>,
) -> ActionFeedback {
    match db::save_onboarding_choice(&app_mode, &device_role, pairing_secret.as_deref()) {
        Ok(_) => ActionFeedback {
            success: true,
            message: crate::i18n::tr_msg(&("Configuração inicial concluída com sucesso!".to_string())),
        },
        Err(e) => ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&(format!("Erro ao salvar configuração: {}", e))),
        },
    }
}

pub fn verify_and_pair_device(code_or_password: String) -> ActionFeedback {
    match db::pair_device(&code_or_password) {
        Ok(true) => ActionFeedback {
            success: true,
            message: crate::i18n::tr_msg(&("Dispositivo pareado com sucesso!".to_string())),
        },
        Ok(false) => ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&("Código ou senha de pareamento incorretos.".to_string())),
        },
        Err(e) => ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&(format!("Erro ao processar pareamento: {}", e))),
        },
    }
}

pub fn reset_onboarding_state() -> ActionFeedback {
    match db::reset_onboarding_state() {
        Ok(_) => ActionFeedback {
            success: true,
            message: crate::i18n::tr_msg(&("Onboarding reiniciado! A tela de configuração será exibida no próximo início.".to_string())),
        },
        Err(e) => ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&(format!("Erro ao reiniciar onboarding: {}", e))),
        },
    }
}

pub struct LiveEngineTick {
    pub entity_id: String,
    pub display_name: String,
    pub remaining_seconds: i64,
    pub daily_quota_seconds: i64,
    pub consumed_seconds: i64,
    pub is_active_now: bool,
    pub is_background_playback: bool,
    pub is_blocked: bool,
    pub detected_activity_label: String,
    pub ratchet_locked_until_utc: Option<i64>,
    pub emergency_tokens_remaining: i64,
    pub leisure_locked_until_utc: i64,
    pub target_type: String,
    pub is_weekend: bool,
    pub weekend_quota_seconds: Option<i64>,
    pub active_sessions_json: String,
}

struct TrackingState {
    generation: u64,
}

struct TrackingCoordinator {
    state: std::sync::Mutex<TrackingState>,
    wake: std::sync::Condvar,
    tick_lock: std::sync::Mutex<()>,
}

impl TrackingCoordinator {
    const fn new() -> Self {
        Self {
            state: std::sync::Mutex::new(TrackingState { generation: 0 }),
            wake: std::sync::Condvar::new(),
            tick_lock: std::sync::Mutex::new(()),
        }
    }

    fn next_generation(&self) -> u64 {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.generation = guard.generation.wrapping_add(1).max(1);
        let gen = guard.generation;
        self.wake.notify_all();
        gen
    }

    fn is_current(&self, gen: u64) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .generation
            == gen
    }

    /// Sleeps until `target_unix_ms` (capped per wait so backward clock jumps cannot hang),
    /// waking immediately if a newer stream generation supersedes `gen`.
    fn wait_until_ms<N>(&self, gen: u64, target_unix_ms: u128, now_ms_fn: &N) -> bool
    where
        N: Fn() -> u128,
    {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if guard.generation != gen {
                return false;
            }
            let now_ms = now_ms_fn();
            if now_ms >= target_unix_ms {
                return true;
            }
            let wait_ms = (target_unix_ms - now_ms).min(1100) as u64;
            let (next_guard, _) = self
                .wake
                .wait_timeout(guard, Duration::from_millis(wait_ms))
                .unwrap_or_else(|e| e.into_inner());
            guard = next_guard;
        }
    }
}

static TRACKING_COORDINATOR: TrackingCoordinator = TrackingCoordinator::new();

fn system_now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// Targets `start_sec + 1` (+20 ms) instead of `(end_sec + 1)` so a tick that finishes
/// just after `.000` does not skip an entire wall-clock second. If stalled by > 1 s,
/// advances cleanly to `end_sec + 1` without a catch-up burst.
fn compute_next_tick_target_ms(tick_start_ms: u128, tick_end_ms: u128) -> u128 {
    let start_sec = tick_start_ms / 1000;
    let end_sec = tick_end_ms / 1000;
    let target_sec = if end_sec > start_sec + 1 {
        end_sec + 1
    } else {
        start_sec + 1
    };
    target_sec * 1000 + 20
}

fn to_live_engine_tick(tick: engine::TickState) -> LiveEngineTick {
    LiveEngineTick {
        entity_id: tick.entity_id,
        display_name: crate::i18n::tr_msg(&tick.display_name),
        remaining_seconds: tick.remaining_seconds,
        daily_quota_seconds: tick.daily_quota_seconds,
        consumed_seconds: tick.consumed_seconds,
        is_active_now: tick.is_active_now,
        is_background_playback: tick.is_background_playback,
        is_blocked: tick.is_blocked,
        detected_activity_label: crate::i18n::tr_msg(&tick.detected_activity_label),
        ratchet_locked_until_utc: tick.ratchet_locked_until_utc,
        emergency_tokens_remaining: tick.emergency_tokens_remaining,
        leisure_locked_until_utc: tick.leisure_locked_until_utc,
        target_type: tick.target_type,
        is_weekend: tick.is_weekend,
        weekend_quota_seconds: tick.weekend_quota_seconds,
        active_sessions_json: tick.active_sessions_json,
    }
}

fn run_tracking_loop<N, F, E>(
    coord: &TrackingCoordinator,
    current_id: u64,
    now_ms_fn: N,
    mut tick_fn: F,
    mut emit_fn: E,
) where
    N: Fn() -> u128,
    F: FnMut() -> Option<engine::TickState>,
    E: FnMut(LiveEngineTick) -> bool,
{
    while coord.is_current(current_id) {
        let tick_start_ms = now_ms_fn();
        let maybe_tick = {
            let _tick_guard = coord.tick_lock.lock().unwrap_or_else(|e| e.into_inner());
            if !coord.is_current(current_id) {
                break;
            }
            tick_fn()
        };

        if !coord.is_current(current_id) {
            break;
        }

        if let Some(tick) = maybe_tick {
            if !emit_fn(to_live_engine_tick(tick)) {
                break;
            }
        }

        let target_ms = compute_next_tick_target_ms(tick_start_ms, now_ms_fn());
        if !coord.wait_until_ms(current_id, target_ms, &now_ms_fn) {
            break;
        }
    }
}

pub fn start_tracking_stream(sink: StreamSink<LiveEngineTick>, entity_id: String) {
    let current_id = TRACKING_COORDINATOR.next_generation();
    thread::spawn(move || {
        run_tracking_loop(
            &TRACKING_COORDINATOR,
            current_id,
            system_now_ms,
            || {
                let ent_id = entity_id.clone();
                let tick_res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if ent_id.is_empty() || ent_id == "auto" {
                        engine::tick_auto()
                    } else {
                        engine::tick_entity(&ent_id).or_else(|| engine::tick_auto())
                    }
                }));

                match tick_res {
                    Ok(opt) => opt,
                    Err(err) => {
                        eprintln!("Chronos tracking loop transient panic caught: {:?}", err);
                        None
                    }
                }
            },
            |event| sink.add(event).is_ok(),
        );
    });
}

pub struct ActionFeedback {
    pub success: bool,
    pub message: String,
}

pub fn change_quota(entity_id: String, new_quota_seconds: i64) -> ActionFeedback {
    let res = engine::update_quota_ratchet(&entity_id, new_quota_seconds);
    if res.success {
        trigger_daemon_nudge();
    }
    ActionFeedback {
        success: res.success,
        message: crate::i18n::tr_msg(&(res.message)),
    }
}

pub fn lock_ratchet(entity_id: String, hours: i64) -> bool {
    let ok = engine::activate_ratchet_lock(&entity_id, hours);
    if ok {
        trigger_daemon_nudge();
    }
    ok
}

pub fn consume_emergency_token(entity_id: String) -> ActionFeedback {
    let res = engine::use_emergency_token(&entity_id);
    if res.success {
        trigger_daemon_nudge();
    }
    ActionFeedback {
        success: res.success,
        message: crate::i18n::tr_msg(&(res.message)),
    }
}

// ----------------- OPERAÇÕES DE BANCO DE DADOS (TESTES E MANUTENÇÃO) -----------------

pub struct DatabaseStatsDto {
    pub total_rules: i64,
    pub total_intervals: i64,
    pub total_quarantine_items: i64,
    pub emergency_tokens: i64,
}

pub fn reset_database_full() -> ActionFeedback {
    // Data reset tools are dev-only: in release they would reset screen time / rules.
    if !crate::profile::is_dev() {
        return ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&("Indisponível na versão de release.".to_string())),
        };
    }
    match db::reset_database_full() {
        Ok(_) => ActionFeedback {
            success: true,
            message: crate::i18n::tr_msg(&("Banco de dados reiniciado com sucesso! Regras e tokens restaurados.".to_string())),
        },
        Err(e) => ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&(format!("Erro ao reiniciar banco: {}", e))),
        },
    }
}

pub fn reset_daily_usage(entity_id: Option<String>) -> ActionFeedback {
    // Data reset tools are dev-only: in release they would reset screen time / rules.
    if !crate::profile::is_dev() {
        return ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&("Indisponível na versão de release.".to_string())),
        };
    }
    match db::reset_daily_usage(entity_id.as_deref()) {
        Ok(_) => ActionFeedback {
            success: true,
            message: crate::i18n::tr_msg(&("Consumo diário zerado com sucesso! Cota renovada.".to_string())),
        },
        Err(e) => ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&(format!("Erro ao zerar consumo diário: {}", e))),
        },
    }
}

pub fn debug_unlock_ratchet(entity_id: String) -> ActionFeedback {
    // Data reset tools are dev-only: in release they would reset screen time / rules.
    if !crate::profile::is_dev() {
        return ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&("Indisponível na versão de release.".to_string())),
        };
    }
    match db::debug_unlock_ratchet(&entity_id) {
        Ok(_) => ActionFeedback {
            success: true,
            message: crate::i18n::tr_msg(&(format!("Catraca da entidade '{}' destravada com sucesso!", entity_id))),
        },
        Err(e) => ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&(format!("Erro ao destravar catraca: {}", e))),
        },
    }
}

pub fn refill_emergency_tokens() -> ActionFeedback {
    // Dev-only (in release it would hand out free emergency tokens).
    if !crate::profile::is_dev() {
        return ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&("Indisponível na versão de release.".to_string())),
        };
    }
    match db::refill_emergency_tokens() {
        Ok(_) => ActionFeedback {
            success: true,
            message: crate::i18n::tr_msg(&("Tokens de emergência restaurados para 2!".to_string())),
        },
        Err(e) => ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&(format!("Erro ao recarregar tokens: {}", e))),
        },
    }
}

pub fn get_database_stats() -> DatabaseStatsDto {
    match db::get_database_stats() {
        Ok(stats) => DatabaseStatsDto {
            total_rules: stats.total_rules,
            total_intervals: stats.total_intervals,
            total_quarantine_items: stats.total_quarantine_items,
            emergency_tokens: stats.emergency_tokens,
        },
        Err(_) => DatabaseStatsDto {
            total_rules: 0,
            total_intervals: 0,
            total_quarantine_items: 0,
            emergency_tokens: 0,
        },
    }
}

// ----------------- GERENCIAMENTO DE REGRAS & ANTI-CHEAT -----------------

pub struct AntiCheatStateDto {
    pub is_active: bool,
    pub mode: String, // "OFF", "CHALLENGE", "NUKE"
    pub nuke_remaining_seconds: i64,
    pub challenge_text: String,
}

pub fn get_anti_cheat_state() -> AntiCheatStateDto {
    let s = engine::get_anti_cheat_state();
    AntiCheatStateDto {
        is_active: s.is_active,
        mode: s.mode,
        nuke_remaining_seconds: s.nuke_remaining_seconds,
        challenge_text: crate::i18n::tr_msg(&s.challenge_text),
    }
}

pub fn enable_anti_cheat(mode: String, nuke_seconds: Option<i64>) -> ActionFeedback {
    match engine::enable_anti_cheat(&mode, nuke_seconds) {
        Ok(_) => {
            trigger_daemon_nudge();
            ActionFeedback {
                success: true,
                message: crate::i18n::tr_msg(&(if mode == "NUKE" {
                    "Modo Nuclear ativado! Nenhuma regra pode ser modificada até o tempo expirar.".to_string()
                } else {
                    "Modo Anti-Burla ativado! Para desativar, conclua o desafio de digitação estrito.".to_string()
                })),
            }
        }
        Err(e) => ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&(e)),
        },
    }
}

pub fn disable_anti_cheat(verification_token: String) -> ActionFeedback {
    match engine::disable_anti_cheat(&verification_token) {
        Ok(_) => {
            trigger_daemon_nudge();
            ActionFeedback {
                success: true,
                message: crate::i18n::tr_msg(&("Modo Anti-Burla desativado com sucesso!".to_string())),
            }
        }
        Err(e) => ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&(e)),
        },
    }
}

pub struct InstalledAppDto {
    pub id: String,
    pub name: String,
    pub exec: String,
    pub icon_name: String,
    pub icon_path: String,
}

pub fn get_installed_applications() -> Vec<InstalledAppDto> {
    engine::list_installed_desktop_apps()
        .into_iter()
        .map(|a| InstalledAppDto {
            id: a.id,
            name: a.name,
            exec: a.exec,
            icon_name: a.icon_name,
            icon_path: a.icon_path,
        })
        .collect()
}

pub struct RuleItemDto {
    pub entity_id: String,
    pub display_name: String,
    pub daily_quota_seconds: i64,
    pub is_blocked_completely: bool,
    pub mode: String,
    pub ratchet_locked_until_utc: Option<i64>,
    pub updated_at_utc: i64,
    pub target_type: String,
    pub pattern: String,
    pub weekend_quota_seconds: Option<i64>,
    pub schedule_json: Option<String>,
    pub reason: Option<String>,
    pub icon: Option<String>,
}

pub struct SiteStatusDto {
    pub entity_id: String,
    pub display_name: String,
    pub target_type: String,
    pub pattern: String,
    pub daily_quota_seconds: i64,
    pub consumed_seconds: i64,
    pub remaining_seconds: i64,
    pub is_blocked: bool,
    pub emergency_tokens_remaining: i64,
    pub is_weekend: bool,
    pub weekend_quota_seconds: Option<i64>,
}

pub fn get_all_rules() -> Vec<RuleItemDto> {
    engine::get_all_rules()
        .into_iter()
        .map(|r| RuleItemDto {
            entity_id: r.entity_id,
            display_name: r.display_name,
            daily_quota_seconds: r.daily_quota_seconds,
            is_blocked_completely: r.is_blocked_completely,
            mode: r.mode,
            ratchet_locked_until_utc: r.ratchet_locked_until_utc,
            updated_at_utc: r.updated_at_utc,
            target_type: r.target_type,
            pattern: r.pattern,
            weekend_quota_seconds: r.weekend_quota_seconds,
            schedule_json: r.schedule_json,
            reason: r.reason,
            icon: r.icon,
        })
        .collect()
}

pub fn get_all_site_rules_status() -> Vec<SiteStatusDto> {
    engine::get_all_site_rules_status()
        .into_iter()
        .map(|s| SiteStatusDto {
            entity_id: s.entity_id,
            display_name: s.display_name,
            target_type: s.target_type,
            pattern: s.pattern,
            daily_quota_seconds: s.daily_quota_seconds,
            consumed_seconds: s.consumed_seconds,
            remaining_seconds: s.remaining_seconds,
            is_blocked: s.is_blocked,
            emergency_tokens_remaining: s.emergency_tokens_remaining,
            is_weekend: s.is_weekend,
            weekend_quota_seconds: s.weekend_quota_seconds,
        })
        .collect()
}

pub fn save_rule(
    entity_id: String,
    display_name: String,
    daily_quota_seconds: i64,
    mode: String,
    target_type: String,
    pattern: String,
    weekend_quota_seconds: Option<i64>,
    schedule_json: Option<String>,
) -> ActionFeedback {
    match engine::save_rule(
        &entity_id,
        &display_name,
        daily_quota_seconds,
        &mode,
        &target_type,
        &pattern,
        weekend_quota_seconds,
        schedule_json.as_deref(),
    ) {
        Ok(_) => {
            trigger_daemon_nudge();
            ActionFeedback {
                success: true,
                message: crate::i18n::tr_msg(&(format!("Regra '{}' salva com sucesso!", display_name))),
            }
        }
        Err(e) => ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&(format!("Erro ao salvar regra: {}", e))),
        },
    }
}

pub fn delete_rule(entity_id: String) -> ActionFeedback {
    match engine::delete_rule(&entity_id) {
        Ok(_) => {
            trigger_daemon_nudge();
            ActionFeedback {
                success: true,
                message: crate::i18n::tr_msg(&(format!("Regra '{}' removida com sucesso!", entity_id))),
            }
        }
        Err(e) => ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&(format!("Erro ao remover regra: {}", e))),
        },
    }
}

pub fn restore_deleted_rule(entity_id: String) -> ActionFeedback {
    match engine::restore_deleted_rule(&entity_id) {
        Ok(_) => {
            trigger_daemon_nudge();
            ActionFeedback {
                success: true,
                message: crate::i18n::tr_msg(&("Exclusão desfeita! Regra restaurada.".to_string())),
            }
        }
        Err(e) => ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&(format!("Não foi possível desfazer: {}", e))),
        },
    }
}

pub fn toggle_entity_block(entity_id: String, blocked: bool) -> ActionFeedback {
    match engine::toggle_entity_block(&entity_id, blocked) {
        Ok(_) => {
            trigger_daemon_nudge();
            ActionFeedback {
                success: true,
                message: crate::i18n::tr_msg(&(if blocked {
                    format!("Entidade '{}' bloqueada completamente!", entity_id)
                } else {
                    format!("Bloqueio total de '{}' desativado!", entity_id)
                })),
            }
        }
        Err(e) => ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&(format!("Erro ao atualizar bloqueio: {}", e))),
        },
    }
}

// ----------------- QUARENTENA E INTEGRIDADE DE PROCESSOS -----------------

pub struct QuarantineItemDto {
    pub request_id: String,
    pub app_identifier: String,
    pub display_name: String,
    pub platform: String,
    pub status: String,
    pub requested_at_utc: i64,
}

pub fn get_quarantine_items() -> Vec<QuarantineItemDto> {
    engine::get_quarantine_items()
        .into_iter()
        .map(|q| QuarantineItemDto {
            request_id: q.request_id,
            app_identifier: q.app_identifier,
            display_name: q.display_name,
            platform: q.platform,
            status: q.status,
            requested_at_utc: q.requested_at_utc,
        })
        .collect()
}

/// Tells the Rust side which profile this app build runs as (dev builds use separate
/// ports/data and never touch system integrations). Call right after `RustLib.init`.
#[flutter_rust_bridge::frb(sync)]
pub fn set_chronos_profile(dev: bool) {
    crate::profile::set_dev(dev);
}

pub fn debug_disable_anti_cheat() -> ActionFeedback {
    // Debug escape hatch only exists in dev builds; release builds refuse it.
    if !crate::profile::is_dev() {
        return ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&("Indisponível na versão de release.".to_string())),
        };
    }
    match engine::debug_disable_anti_cheat() {
        Ok(_) => {
            trigger_daemon_nudge();
            ActionFeedback {
                success: true,
                message: crate::i18n::tr_msg(&("Anti-Burla desativado com sucesso (Modo Debug)!".to_string())),
            }
        }
        Err(e) => ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&(format!("Erro ao desativar Anti-Burla: {}", e))),
        },
    }
}

pub struct WhitelistGroupDto {
    pub group_id: String,
    pub display_name: String,
    pub items: String,
    pub created_at_utc: i64,
}

pub fn get_all_whitelist_groups() -> Vec<WhitelistGroupDto> {
    db::get_all_whitelist_groups()
        .into_iter()
        .map(|g| WhitelistGroupDto {
            group_id: g.group_id,
            display_name: g.display_name,
            items: g.items,
            created_at_utc: g.created_at_utc,
        })
        .collect()
}

pub fn save_whitelist_group(group_id: String, display_name: String, items: String) -> ActionFeedback {
    {
        let before = crate::conflicts::load_current();
        let mut after = before.clone();
        let id = if group_id.trim().is_empty() { "__new__".to_string() } else { group_id.trim().to_string() };
        after.whitelist.retain(|w| w.id != id);
        after.whitelist.push(crate::conflicts::WhitelistIn { id, name: display_name.clone(), items: items.clone() });
        if let Err(message) = crate::conflicts::check_new(&before, &after) {
            return ActionFeedback { success: false, message };
        }
    }
    match db::save_whitelist_group(&group_id, &display_name, &items) {
        Ok(_) => {
            trigger_daemon_nudge();
            ActionFeedback {
                success: true,
                message: crate::i18n::tr_msg(&(format!("Grupo de Lista Branca '{}' salvo com sucesso!", display_name))),
            }
        }
        Err(e) => ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&(format!("Erro ao salvar Grupo de Lista Branca: {}", e))),
        },
    }
}

pub fn delete_whitelist_group(group_id: String) -> ActionFeedback {
    match db::delete_whitelist_group(&group_id) {
        Ok(_) => {
            trigger_daemon_nudge();
            ActionFeedback {
                success: true,
                message: crate::i18n::tr_msg(&("Grupo de Lista Branca removido com sucesso!".to_string())),
            }
        }
        Err(e) => ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&(format!("Erro ao remover Grupo de Lista Branca: {}", e))),
        },
    }
}

pub fn restore_deleted_whitelist_group(group_id: String) -> ActionFeedback {
    match engine::restore_deleted_whitelist_group(&group_id) {
        Ok(_) => {
            trigger_daemon_nudge();
            ActionFeedback {
                success: true,
                message: crate::i18n::tr_msg(&("Exclusão desfeita! Grupo de Lista Branca restaurado.".to_string())),
            }
        }
        Err(e) => ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&(format!("Não foi possível desfazer: {}", e))),
        },
    }
}

pub fn review_quarantine_item(request_id: String, approved: bool) -> ActionFeedback {
    match engine::review_quarantine(&request_id, approved) {
        Ok(_) => ActionFeedback {
            success: true,
            message: crate::i18n::tr_msg(&(if approved {
                "Item de quarentena APROVADO para execução.".to_string()
            } else {
                "Item de quarentena REJEITADO e bloqueado.".to_string()
            })),
        },
        Err(e) => ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&(format!("Erro ao revisar quarentena: {}", e))),
        },
    }
}

pub fn scan_system_processes() -> Vec<QuarantineItemDto> {
    engine::scan_system_untrusted_processes()
        .into_iter()
        .map(|q| QuarantineItemDto {
            request_id: q.request_id,
            app_identifier: q.app_identifier,
            display_name: q.display_name,
            platform: q.platform,
            status: q.status,
            requested_at_utc: q.requested_at_utc,
        })
        .collect()
}

// ----------------- ESTATÍSTICAS E TEMA -----------------

pub struct TopEntityDto {
    pub entity_id: String,
    pub display_name: String,
    pub target_type: String,
    pub consumed_seconds: i64,
    pub percentage: f64,
}

pub struct DailyUsageDto {
    pub day_label: String,
    pub date_str: String,
    pub consumed_seconds: i64,
    pub is_today: bool,
}

pub struct AnalyticsSummaryDto {
    pub total_consumed_today_seconds: i64,
    pub total_consumed_7d_seconds: i64,
    pub daily_average_7d_seconds: i64,
    pub peak_day_label: String,
    pub peak_day_seconds: i64,
    pub comparison_vs_prev_week_percent: f64,
    pub top_entities_7d: Vec<TopEntityDto>,
    pub daily_breakdown_7d: Vec<DailyUsageDto>,
}

pub fn get_analytics_summary() -> AnalyticsSummaryDto {
    match db::get_analytics_summary() {
        Ok(s) => AnalyticsSummaryDto {
            total_consumed_today_seconds: s.total_consumed_today_seconds,
            total_consumed_7d_seconds: s.total_consumed_7d_seconds,
            daily_average_7d_seconds: s.daily_average_7d_seconds,
            peak_day_label: s.peak_day_label,
            peak_day_seconds: s.peak_day_seconds,
            comparison_vs_prev_week_percent: s.comparison_vs_prev_week_percent,
            top_entities_7d: s
                .top_entities_7d
                .into_iter()
                .map(|t| TopEntityDto {
                    entity_id: t.entity_id,
                    display_name: t.display_name,
                    target_type: t.target_type,
                    consumed_seconds: t.consumed_seconds,
                    percentage: t.percentage,
                })
                .collect(),
            daily_breakdown_7d: s
                .daily_breakdown_7d
                .into_iter()
                .map(|d| DailyUsageDto {
                    day_label: d.day_label,
                    date_str: d.date_str,
                    consumed_seconds: d.consumed_seconds,
                    is_today: d.is_today,
                })
                .collect(),
        },
        Err(_) => AnalyticsSummaryDto {
            total_consumed_today_seconds: 0,
            total_consumed_7d_seconds: 0,
            daily_average_7d_seconds: 0,
            peak_day_label: "Sem dados".to_string(),
            peak_day_seconds: 0,
            comparison_vs_prev_week_percent: 0.0,
            top_entities_7d: Vec::new(),
            daily_breakdown_7d: Vec::new(),
        },
    }
}

pub fn get_theme_mode() -> String {
    db::get_theme_mode()
}

pub fn set_theme_mode(mode: String) -> ActionFeedback {
    if db::set_theme_mode(&mode) {
        let _ = db::bump_state_revision();
        trigger_daemon_nudge();
        ActionFeedback {
            success: true,
            message: crate::i18n::tr_msg(&(format!("Tema alterado para '{}'.", mode))),
        }
    } else {
        ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&("Falha ao salvar preferência de tema no banco.".to_string())),
        }
    }
}

pub fn get_ui_style() -> String {
    db::get_ui_style()
}

pub fn set_ui_style(style: String) -> ActionFeedback {
    if db::set_ui_style(&style) {
        let _ = db::bump_state_revision();
        trigger_daemon_nudge();
        ActionFeedback {
            success: true,
            message: crate::i18n::tr_msg(&(format!("Estilo alterado para '{}'.", style))),
        }
    } else {
        ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&("Falha ao salvar preferência de estilo no banco.".to_string())),
        }
    }
}

#[derive(Debug, Clone)]
pub struct FocusFiltersDto {
    pub block_shorts: bool,
    pub grayscale_mode: bool,
    pub educational_only: bool,
    pub block_feed: bool,
    pub block_comments: bool,
    pub block_notifications: bool,

    // YouTube
    pub yt_block_shorts: bool,
    pub yt_block_playables: bool,
    pub yt_educational_mode: bool,
    pub yt_block_sidebar: bool,
    pub yt_block_comments: bool,
    pub yt_show_only_enabled: bool,
    pub yt_show_only_types: Vec<String>,

    // Instagram
    pub ig_block_reels: bool,
    pub ig_block_feed: bool,
    pub ig_block_comments: bool,

    // TikTok
    pub tt_block_feed: bool,

    // Reddit
    pub rd_block_feed: bool,
    pub rd_block_comments: bool,
    pub rd_block_nsfw: bool,

    // Twitter / X
    pub tw_block_feed: bool,
    pub tw_block_trends: bool,
    pub tw_block_sensitive: bool,

    // LinkedIn
    pub li_block_feed: bool,

    // Global
    pub global_grayscale: bool,
    pub global_block_notifications: bool,

    // HUD Flutuante no navegador
    pub hud_alpha: f64,
    pub hud_hide_to_eye: bool,
    pub hud_scale: f64,

    // Launchers & Lojas de Jogos (Steam API + Launchers Genéricos)
    pub launcher_filter_enabled: bool,
    pub launcher_blocked_tags: Vec<String>,
    pub launcher_blocked_names: Vec<String>,
}

pub fn get_focus_filters() -> FocusFiltersDto {
    let f = db::get_focus_filters();
    FocusFiltersDto {
        block_shorts: f.block_shorts,
        grayscale_mode: f.grayscale_mode,
        educational_only: f.educational_only,
        block_feed: f.block_feed,
        block_comments: f.block_comments,
        block_notifications: f.block_notifications,

        yt_block_shorts: f.yt_block_shorts,
        yt_block_playables: f.yt_block_playables,
        yt_educational_mode: f.yt_educational_mode,
        yt_block_sidebar: f.yt_block_sidebar,
        yt_block_comments: f.yt_block_comments,
        yt_show_only_enabled: f.yt_show_only_enabled,
        yt_show_only_types: f.yt_show_only_types,

        ig_block_reels: f.ig_block_reels,
        ig_block_feed: f.ig_block_feed,
        ig_block_comments: f.ig_block_comments,

        tt_block_feed: f.tt_block_feed,

        rd_block_feed: f.rd_block_feed,
        rd_block_comments: f.rd_block_comments,

        tw_block_feed: f.tw_block_feed,
        tw_block_trends: f.tw_block_trends,
        tw_block_sensitive: f.tw_block_sensitive,
        rd_block_nsfw: f.rd_block_nsfw,

        li_block_feed: f.li_block_feed,

        global_grayscale: f.global_grayscale,
        global_block_notifications: f.global_block_notifications,

        hud_alpha: db::clamp_hud_alpha(f.hud_alpha),
        hud_hide_to_eye: f.hud_hide_to_eye,
        hud_scale: db::clamp_hud_scale(f.hud_scale),

        launcher_filter_enabled: f.launcher_filter_enabled,
        launcher_blocked_tags: f.launcher_blocked_tags,
        launcher_blocked_names: f.launcher_blocked_names,
    }
}

pub fn set_focus_filters(filters: FocusFiltersDto) -> ActionFeedback {
    let native = db::FocusFilters {
        block_shorts: filters.block_shorts,
        grayscale_mode: filters.grayscale_mode,
        educational_only: filters.educational_only,
        block_feed: filters.block_feed,
        block_comments: filters.block_comments,
        block_notifications: filters.block_notifications,

        yt_block_shorts: filters.yt_block_shorts,
        yt_block_playables: filters.yt_block_playables,
        yt_educational_mode: filters.yt_educational_mode,
        yt_block_sidebar: filters.yt_block_sidebar,
        yt_block_comments: filters.yt_block_comments,
        yt_show_only_enabled: filters.yt_show_only_enabled,
        yt_show_only_types: filters.yt_show_only_types,

        ig_block_reels: filters.ig_block_reels,
        ig_block_feed: filters.ig_block_feed,
        ig_block_comments: filters.ig_block_comments,

        tt_block_feed: filters.tt_block_feed,

        rd_block_feed: filters.rd_block_feed,
        rd_block_comments: filters.rd_block_comments,

        tw_block_feed: filters.tw_block_feed,
        tw_block_trends: filters.tw_block_trends,
        tw_block_sensitive: filters.tw_block_sensitive,
        rd_block_nsfw: filters.rd_block_nsfw,

        li_block_feed: filters.li_block_feed,

        global_grayscale: filters.global_grayscale,
        global_block_notifications: filters.global_block_notifications,

        hud_alpha: db::clamp_hud_alpha(filters.hud_alpha),
        hud_hide_to_eye: filters.hud_hide_to_eye,
        hud_scale: db::clamp_hud_scale(filters.hud_scale),

        launcher_filter_enabled: filters.launcher_filter_enabled,
        launcher_blocked_tags: filters.launcher_blocked_tags,
        launcher_blocked_names: filters.launcher_blocked_names,
    };
    let anti_cheat_active = engine::get_anti_cheat_state().is_active;
    match db::set_focus_filters_checked(&native, anti_cheat_active) {
        Ok(_) => {
            trigger_daemon_nudge();
            if native.launcher_filter_enabled && crate::launchers::has_launcher_proxy_configured() {
                std::thread::spawn(|| {
                    let _ = crate::launchers::sync_launcher_proxy_if_configured();
                });
            }
            ActionFeedback {
                success: true,
                message: crate::i18n::tr_msg(&("Filtros de foco atualizados com sucesso.".to_string())),
            }
        }
        Err(msg) => ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&(msg)),
        },
    }
}

#[derive(Debug, Clone)]
pub struct SteamTagSuggestionDto {
    pub tag_id: i64,
    pub canonical_en: String,
    pub display_name: String,
}

#[derive(Debug, Clone)]
pub struct SteamGameSuggestionDto {
    pub app_id: i64,
    pub title: String,
    pub tiny_image: String,
    pub source: String,
}

#[derive(Debug, Clone)]
pub struct TagDisplayEntryDto {
    pub canonical_en: String,
    pub display_name: String,
}

fn resolve_steam_lang_pair(lang: Option<String>) -> (&'static str, &'static str) {
    if let Some(raw) = lang.as_deref() {
        let norm = db::normalize_primary_language(raw);
        return if norm == "pt-BR" { ("brazilian", "BR") } else { ("english", "US") };
    }
    db::get_steam_language_and_country()
}

pub fn get_primary_language() -> String {
    db::get_primary_language()
}

pub fn set_primary_language(lang: String) -> ActionFeedback {
    match db::set_primary_language(&lang) {
        Ok(saved) => {
            trigger_daemon_nudge();
            ActionFeedback {
                success: true,
                message: crate::i18n::tr_msg(&(saved)),
            }
        }
        Err(e) => ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&(format!("Erro ao salvar idioma: {e}"))),
        },
    }
}

pub fn get_popular_steam_tags_localized(lang: Option<String>) -> Vec<SteamTagSuggestionDto> {
    let (steam_lang, _) = resolve_steam_lang_pair(lang);
    crate::steam_api::get_popular_steam_tags_localized(steam_lang)
        .into_iter()
        .map(|t| SteamTagSuggestionDto {
            tag_id: t.tag_id,
            canonical_en: t.canonical_en,
            display_name: t.display_name,
        })
        .collect()
}

pub fn search_steam_tags_autocomplete(
    query: String,
    lang: Option<String>,
) -> Vec<SteamTagSuggestionDto> {
    let (steam_lang, _) = resolve_steam_lang_pair(lang);
    crate::steam_api::search_tag_suggestions_sync(&query, steam_lang, 14)
        .into_iter()
        .map(|t| SteamTagSuggestionDto {
            tag_id: t.tag_id,
            canonical_en: t.canonical_en,
            display_name: t.display_name,
        })
        .collect()
}

pub fn search_steam_games_autocomplete(
    query: String,
    lang: Option<String>,
) -> Vec<SteamGameSuggestionDto> {
    let (steam_lang, country) = resolve_steam_lang_pair(lang);
    crate::steam_api::search_game_suggestions_sync(&query, steam_lang, country, 10)
        .into_iter()
        .map(|g| SteamGameSuggestionDto {
            app_id: g.app_id,
            title: g.title,
            tiny_image: g.tiny_image,
            source: g.source,
        })
        .collect()
}

pub fn get_tag_display_map(
    tags: Vec<String>,
    lang: Option<String>,
) -> Vec<TagDisplayEntryDto> {
    let (steam_lang, _) = resolve_steam_lang_pair(lang);
    let map = crate::steam_api::translate_tags_for_display(&tags, steam_lang);
    tags.into_iter()
        .map(|raw| {
            let canonical = crate::steam_api::canonical_tag_to_english(&raw);
            let display_name = map
                .get(&canonical)
                .cloned()
                .unwrap_or_else(|| crate::steam_api::display_name_for_canonical_tag(&canonical, steam_lang));
            TagDisplayEntryDto {
                canonical_en: canonical,
                display_name,
            }
        })
        .collect()
}

#[derive(Debug, Clone)]
pub struct LauncherGameDto {
    pub id: String,
    pub launcher: String,
    pub app_id: Option<i64>,
    pub title: String,
    pub tags: Vec<String>,
    pub genres: Vec<String>,
    pub categories: Vec<String>,
}

pub fn get_installed_launcher_games(enrich_via_steam: bool) -> Vec<LauncherGameDto> {
    crate::launchers::discover_installed_games(enrich_via_steam)
        .into_iter()
        .map(|g| LauncherGameDto {
            id: g.id,
            launcher: g.launcher,
            app_id: g.app_id,
            title: g.title,
            tags: g.tags,
            genres: g.genres,
            categories: g.categories,
        })
        .collect()
}

pub fn lookup_steam_game_metadata(query: String, app_id: Option<i64>) -> Option<LauncherGameDto> {
    let meta = crate::steam_api::resolve_game_metadata_blocking(app_id, &query)?;
    Some(LauncherGameDto {
        id: meta
            .app_id
            .map(|id| format!("steam:{id}"))
            .unwrap_or_else(|| format!("search:{}", query.trim().to_lowercase())),
        launcher: if meta.app_id.is_some() {
            "Steam API".to_string()
        } else {
            crate::steam_api::source_display_label(&meta.source).to_string()
        },
        app_id: meta.app_id,
        title: meta.title,
        tags: meta.tags,
        genres: meta.genres,
        categories: meta.categories,
    })
}

pub fn get_popular_steam_tags() -> Vec<String> {
    crate::steam_api::get_popular_steam_tags()
}

pub fn configure_launcher_store_proxy(enable: bool) -> ActionFeedback {
    if !enable && engine::get_anti_cheat_state().is_active {
        return ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&("Modo Anti-Burla está ativo! Desativar a proteção de loja dos launchers exige desativar o Anti-Burla primeiro.".to_string())),
        };
    }
    match crate::launchers::configure_native_launcher_proxy(enable) {
        Ok(msg) => ActionFeedback {
            success: true,
            message: crate::i18n::tr_msg(&(msg)),
        },
        Err(msg) => ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&(msg)),
        },
    }
}

/// User's own anti-cheat challenge texts (drawn together with the built-in ones).
#[flutter_rust_bridge::frb(sync)]
pub fn get_custom_challenge_texts() -> Vec<String> {
    engine::custom_challenge_texts()
}

/// Saves the user's challenge texts; refused while anti-cheat is active.
pub fn set_custom_challenge_texts(texts: Vec<String>) -> ActionFeedback {
    match engine::set_custom_challenge_texts(texts) {
        Ok(()) => ActionFeedback { success: true, message: crate::i18n::tr_msg("Textos do desafio salvos.") },
        Err(message) => ActionFeedback { success: false, message: crate::i18n::tr_msg(&message) },
    }
}

/// Reasons a challenge text is too easy to type (empty = fine), translated.
#[flutter_rust_bridge::frb(sync)]
pub fn analyze_challenge_text(text: String) -> Vec<String> {
    engine::challenge_text_issues(&text).iter().map(|m| crate::i18n::tr_msg(m)).collect()
}

/// Whether custom challenge texts must pass the "too easy" check (default on).
#[flutter_rust_bridge::frb(sync)]
pub fn get_challenge_strength_check() -> bool {
    engine::challenge_strength_check_enabled()
}

pub fn set_challenge_strength_check(enabled: bool) -> ActionFeedback {
    match engine::set_challenge_strength_check(enabled) {
        Ok(()) => ActionFeedback { success: true, message: String::new() },
        Err(message) => ActionFeedback { success: false, message: crate::i18n::tr_msg(&message) },
    }
}

/// Draws another challenge text (the challenge dialog calls this when it closes).
pub fn redraw_challenge_text() -> ActionFeedback {
    match engine::redraw_challenge_text() {
        Ok(()) => ActionFeedback { success: true, message: String::new() },
        Err(message) => ActionFeedback { success: false, message },
    }
}

#[derive(Debug, Clone)]
pub struct ConflictDto {
    pub kind: String,
    pub message: String,
}

/// Existing conflicts between block groups, whitelists and YouTube "show only".
#[flutter_rust_bridge::frb(sync)]
pub fn get_conflicts() -> Vec<ConflictDto> {
    crate::conflicts::find_conflicts(&crate::conflicts::load_current())
        .into_iter()
        .map(|c| ConflictDto { kind: c.kind.to_string(), message: crate::i18n::tr_msg(&c.message()) })
        .collect()
}

#[derive(Debug, Clone)]
pub struct ExtensionReportDto {
    /// chrome, chromium, brave, edge, opera, vivaldi or firefox
    pub browser: String,
    pub version: String,
    /// Seconds since the extension last reported (it reports every few seconds while open).
    pub age_seconds: i64,
}

/// Extension version reported live by each browser (more reliable than profile files).
#[flutter_rust_bridge::frb(sync)]
pub fn get_extension_reports() -> Vec<ExtensionReportDto> {
    crate::local_api::extension_reports()
        .into_iter()
        .map(|(browser, version, age_ms)| ExtensionReportDto { browser, version, age_seconds: age_ms / 1000 })
        .collect()
}

#[derive(Debug, Clone)]
pub struct TimeLeftDto {
    pub name: String,
    pub remaining_seconds: i64,
    /// Short label for the tray icon ("23", "2h").
    pub label: String,
    /// 0 = plenty, 1 = under 10 min, 2 = under 2 min
    pub urgency: u8,
}

/// What is being counted now with the least time left (None = nothing counting).
#[flutter_rust_bridge::frb(sync)]
pub fn get_time_left_now() -> Option<TimeLeftDto> {
    let (name, rem) = crate::desktop_pill::counting_now()?;
    let urgency = crate::desktop_pill::content_for(&[(name.clone(), rem)]).map_or(0, |c| c.urgency);
    Some(TimeLeftDto { label: crate::desktop_pill::tray_label(rem), name, remaining_seconds: rem, urgency })
}

/// PNG of the tray icon showing `label` (None when no font is available).
#[flutter_rust_bridge::frb(sync)]
pub fn render_tray_icon(label: String, urgency: u8) -> Option<Vec<u8>> {
    crate::desktop_pill::render_tray_icon(&label, urgency)
}

#[flutter_rust_bridge::frb(sync)]
pub fn get_desktop_pill_enabled() -> bool {
    crate::desktop_pill::enabled()
}

pub fn set_desktop_pill_enabled(enabled: bool) -> ActionFeedback {
    match crate::desktop_pill::set_enabled(enabled) {
        Ok(()) => {
            trigger_daemon_nudge();
            ActionFeedback { success: true, message: String::new() }
        }
        Err(message) => ActionFeedback { success: false, message },
    }
}

#[flutter_rust_bridge::frb(sync)]
pub fn get_desktop_pill_autohide() -> bool {
    crate::desktop_pill::autohide()
}

/// Hide the desktop pill while nothing is being counted.
pub fn set_desktop_pill_autohide(enabled: bool) -> ActionFeedback {
    match crate::desktop_pill::set_autohide(enabled) {
        Ok(()) => {
            trigger_daemon_nudge();
            ActionFeedback { success: true, message: String::new() }
        }
        Err(message) => ActionFeedback { success: false, message },
    }
}

/// Puts the desktop pill back in the bottom-right corner.
pub fn reset_desktop_pill_position() -> ActionFeedback {
    match crate::desktop_pill::reset_position() {
        Ok(()) => {
            let _ = db::bump_state_revision();
            trigger_daemon_nudge();
            ActionFeedback { success: true, message: String::new() }
        }
        Err(message) => ActionFeedback { success: false, message },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{mpsc, Arc};

    const TEST_TIMEOUT: Duration = Duration::from_secs(2);

    fn recv_within<T>(rx: &mpsc::Receiver<T>, label: &str) -> T {
        rx.recv_timeout(TEST_TIMEOUT)
            .unwrap_or_else(|e| panic!("timed out waiting for {label} after {TEST_TIMEOUT:?}: {e}"))
    }

    #[test]
    fn next_tick_target_never_skips_second_on_boundary_crossing() {
        // Normal fast tick at 100.020 -> 100.035 targets 101.020
        assert_eq!(compute_next_tick_target_ms(100_020, 100_035), 101_020);
        // Tick started at 100.985, crossed .000 and ended at 101.005 -> still targets 101.020 (no skip!)
        assert_eq!(compute_next_tick_target_ms(100_985, 101_005), 101_020);
        // Tick took 990 ms (100.020 -> 101.010) -> still targets 101.020 (no skip!)
        assert_eq!(compute_next_tick_target_ms(100_020, 101_010), 101_020);
        // Long stall > 1 s (100.020 -> 105.300) -> resumes cleanly at 106.020 (no burst)
        assert_eq!(compute_next_tick_target_ms(100_020, 105_300), 106_020);
    }

    #[test]
    fn superseded_tracking_loop_wakes_and_exits_immediately_without_concurrent_ticks() {
        let coord = Arc::new(TrackingCoordinator::new());
        let active_ticks = Arc::new(AtomicUsize::new(0));
        let max_concurrent = Arc::new(AtomicUsize::new(0));
        let old_tick_count = Arc::new(AtomicUsize::new(0));
        let new_tick_count = Arc::new(AtomicUsize::new(0));

        let (h1_entered_tx, h1_entered_rx) = mpsc::channel();
        let (h1_done_tx, h1_done_rx) = mpsc::channel();
        let (h2_done_tx, h2_done_rx) = mpsc::channel();

        let g1 = coord.next_generation();
        let h1 = {
            let coord = Arc::clone(&coord);
            let active = Arc::clone(&active_ticks);
            let max_c = Arc::clone(&max_concurrent);
            let count = Arc::clone(&old_tick_count);
            thread::spawn(move || {
                run_tracking_loop(
                    &coord,
                    g1,
                    system_now_ms,
                    || {
                        let cur = active.fetch_add(1, Ordering::SeqCst) + 1;
                        max_c.fetch_max(cur, Ordering::SeqCst);
                        count.fetch_add(1, Ordering::SeqCst);
                        let _ = h1_entered_tx.send(());
                        thread::sleep(Duration::from_millis(60));
                        active.fetch_sub(1, Ordering::SeqCst);
                        None
                    },
                    |_| true,
                );
                let _ = h1_done_tx.send(());
            })
        };

        // Wait until g1 is inside its first tick, then supersede it with g2.
        recv_within(&h1_entered_rx, "g1 first tick entry");

        let start = std::time::Instant::now();
        let g2 = coord.next_generation();
        let h2 = {
            let coord = Arc::clone(&coord);
            let active = Arc::clone(&active_ticks);
            let max_c = Arc::clone(&max_concurrent);
            let count = Arc::clone(&new_tick_count);
            thread::spawn(move || {
                run_tracking_loop(
                    &coord,
                    g2,
                    system_now_ms,
                    || {
                        let cur = active.fetch_add(1, Ordering::SeqCst) + 1;
                        max_c.fetch_max(cur, Ordering::SeqCst);
                        count.fetch_add(1, Ordering::SeqCst);
                        active.fetch_sub(1, Ordering::SeqCst);
                        // Stop g2 cleanly after 1 tick (note: emit_fn is only called when Some is returned).
                        coord.next_generation();
                        None
                    },
                    |_| true,
                );
                let _ = h2_done_tx.send(());
            })
        };

        // h1 must exit right after its in-flight tick finishes (well under 1000 ms sleep).
        recv_within(&h1_done_rx, "g1 exit after supersession");
        recv_within(&h2_done_rx, "g2 exit after 1 tick");
        h1.join().unwrap();
        h2.join().unwrap();
        assert!(start.elapsed() < Duration::from_millis(300));
        assert_eq!(max_concurrent.load(Ordering::SeqCst), 1, "ticks must never overlap concurrently");
        assert_eq!(old_tick_count.load(Ordering::SeqCst), 1);
        assert_eq!(new_tick_count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn sleeping_old_tracking_loop_terminates_immediately_on_restart() {
        let coord = Arc::new(TrackingCoordinator::new());
        let g1 = coord.next_generation();
        let ticks_1 = Arc::new(AtomicUsize::new(0));
        let (entered_tx, entered_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();

        let h1 = {
            let coord = Arc::clone(&coord);
            let ticks_1 = Arc::clone(&ticks_1);
            thread::spawn(move || {
                run_tracking_loop(
                    &coord,
                    g1,
                    system_now_ms,
                    || {
                        ticks_1.fetch_add(1, Ordering::SeqCst);
                        let _ = entered_tx.send(());
                        None
                    },
                    |_| true,
                );
                let _ = done_tx.send(());
            })
        };

        recv_within(&entered_rx, "g1 first tick");
        // Let h1 enter wait_until_ms sleep, then bump generation.
        thread::sleep(Duration::from_millis(15));
        let t0 = std::time::Instant::now();
        let _g2 = coord.next_generation();
        recv_within(&done_rx, "sleeping g1 exit after next_generation");
        h1.join().unwrap();
        assert!(t0.elapsed() < Duration::from_millis(150), "sleeping loop must wake immediately");
        assert_eq!(ticks_1.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn wait_until_ms_returns_false_immediately_when_superseded_before_wait() {
        let coord = TrackingCoordinator::new();
        let g1 = coord.next_generation();
        let _g2 = coord.next_generation();
        let t0 = std::time::Instant::now();
        assert!(!coord.wait_until_ms(g1, u128::MAX, &system_now_ms));
        assert!(t0.elapsed() < Duration::from_millis(50));
    }
}


/// Saves the optional "why" of a rule (allowed with Anti-Burla active: it never loosens anything).
pub fn set_rule_reason(entity_id: String, reason: String) -> ActionFeedback {
    match engine::set_rule_reason(&entity_id, &reason) {
        Ok(()) => ActionFeedback { success: true, message: String::new() },
        Err(e) => ActionFeedback { success: false, message: crate::i18n::tr_msg(&e) },
    }
}

/// Saves the optional Material icon name of a rule (allowed with Anti-Burla active: it never loosens anything).
pub fn set_rule_icon(entity_id: String, icon: Option<String>) -> ActionFeedback {
    match engine::set_rule_icon(&entity_id, icon.as_deref()) {
        Ok(()) => ActionFeedback { success: true, message: String::new() },
        Err(e) => ActionFeedback { success: false, message: crate::i18n::tr_msg(&e) },
    }
}
