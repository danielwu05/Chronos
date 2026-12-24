use crate::db;
use crate::engine;
use crate::frb_generated::StreamSink;
use std::io::Write;
use std::net::{SocketAddr, TcpStream};
use std::thread;
use std::time::Duration;

pub(crate) fn trigger_daemon_nudge() {
    crate::local_api::notify_state_changed();
    crate::sync::service::notify_local_change();
    #[cfg(target_os = "windows")]
    thread::spawn(|| {
        crate::grayscale::apply_current_from("api", true);
    });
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

fn after_db_ready() {
    let _ = crate::locked_tz::locked_tz();
    if let Some(dev_name) = db::get_config(crate::sync::registry::CFG_DEVICE_NAME_USER)
        .filter(|n| !n.trim().is_empty())
        .or_else(|| db::get_config("device_display_name"))
    {
        crate::sync::pairing::set_local_display_name_override(&dev_name);
    }
    // The desktop pill runs in the installed daemon, away from the app bundle: record where
    // the bundle is so the pill can load the style fonts from its flutter_assets.
    if let Some(bundle) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())) {
        if bundle.join("data/flutter_assets/assets/fonts").is_dir() {
            let _ = db::set_config("app_bundle_dir", &bundle.to_string_lossy());
        }
    }
    crate::proxy::ensure_proxy_running();
    crate::sync::service::ensure_sync_running();
    #[cfg(target_os = "windows")]
    {
        crate::engine::sync_anti_cheat_with_windows_guard();
        crate::platform::windows::guard::check_and_log_safe_mode_on_app_startup();
        crate::desktop_pill::spawn();
        let _ = crate::platform::windows_sync::ensure_sync_firewall_rule_first_use(
            crate::profile::sync_port(),
            crate::profile::is_dev(),
        );
    }
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(900));
        let _ = crate::launchers::sync_launcher_proxy_if_configured();
    });
}

pub fn setup_database(app_data_dir: String) -> bool {
    crate::profile::set_app_data_dir(&app_data_dir);
    #[cfg(not(target_os = "android"))]
    {
        crate::screen_guard::clear_stale_filter_guard_alert();
    }
    let db_name = if crate::profile::is_dev() { "chronos-dev.db" } else { "chronos.db" };
    let db_path = std::path::Path::new(&app_data_dir).join(db_name);
    let ok = db::init_db(&db_path.to_string_lossy()).is_ok();
    if ok {
        after_db_ready();
    } else {
        #[cfg(target_os = "linux")]
        let snapshot_loaded = crate::rules_snapshot::load_snapshot_from_vault_for_corrupt_db();
        #[cfg(target_os = "windows")]
        let win_protection = crate::protection_state_outside_db();
        #[cfg(target_os = "windows")]
        {
            let store_dir = crate::platform::windows::guard::windows_program_data_dir();
            let _ = crate::platform::windows::guard::load_snapshot_from_windows_guard_for_corrupt_db_with(
                &store_dir,
                &win_protection,
            );
        }
        #[cfg(target_os = "android")]
        {
            let _ = crate::api::android::load_snapshot_from_android_for_corrupt_db();
        }
        #[cfg(not(target_os = "android"))]
        if let db::DbHealth::Corrupt(reason) = db::current_db_health() {
            #[cfg(target_os = "windows")]
            let protection = win_protection;
            #[cfg(not(target_os = "windows"))]
            let protection = crate::protection_state_outside_db();
            if protection != "none" {
                crate::log_db_corrupt_tamper_once(&reason, &protection);
            }
        }
        #[cfg(all(target_os = "linux", not(test)))]
        if snapshot_loaded {
            crate::proxy::ensure_proxy_running();
        }
    }
    ok
}

pub fn database_health() -> String {
    db::current_db_health().as_api_string()
}

pub fn protection_state_outside_db() -> String {
    crate::protection_state_outside_db()
}

pub fn set_android_protection_state_outside_db(state: String) {
    crate::set_android_protection_state_outside_db(&state);
}

pub fn report_db_corrupt_tamper(reason: String) -> bool {
    if !matches!(db::current_db_health(), db::DbHealth::Corrupt(_)) {
        return false;
    }
    let protection = crate::protection_state_outside_db();
    if protection == "none" {
        return false;
    }
    crate::log_db_corrupt_tamper_once(&reason, &protection)
}

pub fn load_rules_snapshot_json(json: String) -> std::result::Result<(), String> {
    crate::rules_snapshot::load_rules_snapshot_json(&json)
}

pub fn has_loaded_rules_snapshot() -> bool {
    crate::rules_snapshot::loaded_rules_snapshot().is_some()
}

pub fn database_backup_info() -> Option<String> {
    db::database_backup_info()
}

pub fn restore_database_from_backup() -> std::result::Result<(), String> {
    db::restore_database_from_backup().map_err(|e| e.to_string())?;
    after_db_ready();
    Ok(())
}

pub fn start_fresh_database() -> std::result::Result<String, String> {
    let archived = db::start_fresh_database().map_err(|e| e.to_string())?;
    after_db_ready();
    Ok(archived)
}

pub fn set_user_export_dir(export_dir: String) {
    crate::profile::set_export_dir(&export_dir);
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
    match db::pair_device_checked(&code_or_password) {
        Ok(crate::sync::auth::GuardianPasswordCheck::Valid) => ActionFeedback {
            success: true,
            message: crate::i18n::tr_msg(&("Senha do responsável validada com sucesso!".to_string())),
        },
        Ok(crate::sync::auth::GuardianPasswordCheck::Invalid { .. }) => ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&("Senha do responsável incorreta.".to_string())),
        },
        Ok(crate::sync::auth::GuardianPasswordCheck::RateLimited { remaining_secs, .. }) => {
            ActionFeedback {
                success: false,
                message: crate::sync::auth::guardian_password_rate_limit_message(remaining_secs),
            }
        }
        Err(e) => ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&(format!("Erro ao validar senha: {}", e))),
        },
    }
}

fn perform_identity_reset(clear_full_db: bool) -> std::result::Result<(), String> {
    let old_keys = crate::sync::keys::DeviceKeys::load_or_create_in_vault().ok();
    let new_keys = crate::sync::keys::DeviceKeys::generate().map_err(|e| e.to_string())?;
    let _ = crate::sync::keys::GroupKeyState::clear_in_vault();
    if clear_full_db {
        db::reset_database_full_with_keys(old_keys.as_ref(), &new_keys)
            .map_err(|e| e.to_string())?;
    } else {
        db::reset_onboarding_state_with_keys(old_keys.as_ref(), &new_keys)
            .map_err(|e| e.to_string())?;
    }
    let _ = new_keys.save_in_vault();
    crate::sync::service::reload_device_keys();
    trigger_daemon_nudge();
    Ok(())
}

pub fn reset_onboarding_state() -> ActionFeedback {
    // Best effort: a failure here must never keep the child stuck in parental mode (S2-15).
    let _ = std::panic::catch_unwind(crate::sync::service::notify_leaving_parental_mode);
    match perform_identity_reset(false) {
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
            if now_ms >= target_unix_ms || target_unix_ms - now_ms > 2000 {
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

#[cfg(target_os = "windows")]
static AB_GUARD_SYNC_IN_FLIGHT: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(any(target_os = "windows", test))]
fn maybe_spawn_windows_guard_ab_sync(
    in_flight: &'static std::sync::atomic::AtomicBool,
    sync_fn: fn() -> bool,
) -> bool {
    use std::sync::atomic::Ordering;
    if in_flight
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return false;
    }
    struct InFlightReset(&'static std::sync::atomic::AtomicBool);
    impl Drop for InFlightReset {
        fn drop(&mut self) {
            self.0.store(false, Ordering::SeqCst);
        }
    }
    thread::spawn(move || {
        let _reset = InFlightReset(in_flight);
        let _ = sync_fn();
    });
    true
}

pub fn start_tracking_stream(sink: StreamSink<LiveEngineTick>, entity_id: String) {
    let current_id = TRACKING_COORDINATOR.next_generation();
    thread::spawn(move || {
        #[cfg(target_os = "windows")]
        let mut last_grayscale_sync: Option<std::time::Instant> = None;
        #[cfg(target_os = "windows")]
        let mut last_grayscale_rev: i64 = db::get_state_revision();
        #[cfg(target_os = "windows")]
        let mut last_ab_guard_sync: Option<std::time::Instant> = None;
        run_tracking_loop(
            &TRACKING_COORDINATOR,
            current_id,
            system_now_ms,
            || {
                #[cfg(target_os = "windows")]
                {
                    if last_ab_guard_sync.map_or(true, |t| t.elapsed() >= Duration::from_secs(5)) {
                        last_ab_guard_sync = Some(std::time::Instant::now());
                        maybe_spawn_windows_guard_ab_sync(
                            &AB_GUARD_SYNC_IN_FLIGHT,
                            crate::engine::sync_anti_cheat_with_windows_guard,
                        );
                    }
                    let rev = db::get_state_revision();
                    let rev_changed = rev != last_grayscale_rev;
                    if rev_changed {
                        last_grayscale_rev = rev;
                    }
                    let periodic_sync = last_grayscale_sync
                        .map_or(true, |t| t.elapsed() >= Duration::from_secs(15));
                    if rev_changed || periodic_sync {
                        last_grayscale_sync = Some(std::time::Instant::now());
                        crate::grayscale::apply_current_with_origin("tick", rev_changed, rev_changed);
                    } else if crate::grayscale::needs_fast_grayscale_tick() {
                        crate::grayscale::apply_current_with_origin("tick", false, false);
                    }
                }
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
    let guardian_err: Option<String> = db::try_get_conn().and_then(|conn_m| {
        let conn = conn_m.lock();
        if let Ok(Some(mut snap)) = crate::sync::merge::load_rule_snapshot(&conn, &entity_id) {
            snap.daily_quota_seconds = new_quota_seconds;
            if let Err(msg) = crate::sync::merge::validate_local_child_rule_mutation(
                &conn,
                &entity_id,
                Some(&snap),
            ) {
                return Some(msg);
            }
        }
        None
    });
    if let Some(msg) = guardian_err {
        return ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&msg),
        };
    }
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
    match perform_identity_reset(true) {
        Ok(_) => {
            crate::trusted_time::reset_dev_time_offset();
            ActionFeedback {
                success: true,
                message: crate::i18n::tr_msg(&("Banco de dados reiniciado com sucesso! Regras e tokens restaurados.".to_string())),
            }
        }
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

/// Dev-only: avança o relógio confiável interno até logo após a próxima meia-noite local (00:01)
/// sem mexer no relógio do sistema (evitando disparo do Anti-Burla).
pub fn dev_advance_day() -> ActionFeedback {
    if !crate::profile::is_dev() {
        return ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&("Indisponível na versão de release.".to_string())),
        };
    }
    let now = crate::trusted_time::now_secs();
    let (delta, simulated_label) = if let Ok(conn_mutex) = db::try_get_conn().ok_or(()) {
        let conn = conn_mutex.lock();
        let (_, next_midnight_utc, _) = db::local_day_bounds_and_date(&conn, now);
        let delta = (next_midnight_utc + 60 - now).max(60);
        let new_now = now + delta;
        let tz = crate::locked_tz::locked_tz_for_conn(&conn);
        let label = crate::locked_tz::format_local_in(&tz, new_now, "%Y-%m-%d %H:%M");
        (delta, label)
    } else {
        (86_400, "+1 dia".to_string())
    };
    crate::trusted_time::add_dev_time_offset_secs(delta);
    if db::try_get_conn().is_some() {
        let _ = db::bump_state_revision();
    }
    ActionFeedback {
        success: true,
        message: format!("Dia avançado para {simulated_label} (simulado; relógio do sistema intacto)."),
    }
}

/// Dev-only: restaura o relógio simulado para o relógio real (zera o deslocamento).
pub fn dev_reset_clock() -> ActionFeedback {
    if !crate::profile::is_dev() {
        return ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&("Indisponível na versão de release.".to_string())),
        };
    }
    crate::trusted_time::reset_dev_time_offset();
    if db::try_get_conn().is_some() {
        let _ = db::bump_state_revision();
    }
    ActionFeedback {
        success: true,
        message: "Relógio simulado restaurado para o relógio real.".to_string(),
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
            crate::sync::service::notify_local_change();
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

/// PGJ-2: o Anti-Burla deste aparelho é do responsável (filho no controle parental): só a senha dele desliga.
pub fn anti_cheat_requires_guardian() -> bool {
    engine::is_parental_child_device()
}

/// PGJ-2: desliga o Anti-Burla de um filho no controle parental com a senha do responsável.
pub fn disable_anti_cheat_with_guardian(password: String) -> ActionFeedback {
    match engine::disable_anti_cheat_with_guardian(&password) {
        Ok(_) => {
            trigger_daemon_nudge();
            crate::sync::service::notify_local_change();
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

pub fn disable_anti_cheat(verification_token: String) -> ActionFeedback {
    match engine::disable_anti_cheat(&verification_token) {
        Ok(_) => {
            trigger_daemon_nudge();
            crate::sync::service::notify_local_change();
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

pub struct InstalledAppsReportDto {
    pub apps: Vec<InstalledAppDto>,
    pub error: Option<String>,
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

pub fn get_installed_applications_report() -> InstalledAppsReportDto {
    match engine::list_installed_apps_report() {
        Ok(list) => InstalledAppsReportDto {
            apps: list
                .into_iter()
                .map(|a| InstalledAppDto {
                    id: a.id,
                    name: a.name,
                    exec: a.exec,
                    icon_name: a.icon_name,
                    icon_path: a.icon_path,
                })
                .collect(),
            error: None,
        },
        Err(e) => InstalledAppsReportDto {
            apps: Vec::new(),
            error: Some(e),
        },
    }
}

pub fn get_installed_app_icon(exec: String) -> String {
    engine::resolve_installed_app_icon(&exec)
}

pub struct WindowsPipeResponseDto {
    pub ok: bool,
    pub response: String,
    pub error: String,
}

pub fn windows_guard_pipe_request(pipe_name: String, request_line: String) -> WindowsPipeResponseDto {
    #[cfg(target_os = "windows")]
    {
        match crate::platform::windows::guard::send_raw_pipe_request(&pipe_name, &request_line) {
            Ok(resp) => WindowsPipeResponseDto {
                ok: true,
                response: resp,
                error: String::new(),
            },
            Err(err) => WindowsPipeResponseDto {
                ok: false,
                response: String::new(),
                error: err,
            },
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (pipe_name, request_line);
        WindowsPipeResponseDto {
            ok: false,
            response: String::new(),
            error: "unsupported platform".to_string(),
        }
    }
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
    pub breath_seconds: i64,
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
    pub breath_seconds: i64,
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
            breath_seconds: r.breath_seconds,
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
            breath_seconds: s.breath_seconds,
        })
        .collect()
}

/// MATCH-1: avalia se os itens de um grupo de permitidos casam com `target`/`title` pela regra do núcleo.
#[flutter_rust_bridge::frb(sync)]
pub fn match_whitelist_items_target(items: String, target: String, title: String) -> bool {
    engine::whitelist_items_match_target(&items, &target, &title)
}

/// MATCH-1: avalia se uma regra (`SITE`, `KEYWORD`, `SITE_GROUP`, `GROUP`) casa com `target`/`title` pela regra do núcleo.
#[flutter_rust_bridge::frb(sync)]
pub fn match_site_rule_target(
    entity_id: String,
    target_type: String,
    pattern: String,
    target: String,
    title: String,
) -> bool {
    engine::rule_matches_web_target(&entity_id, &target_type, &pattern, &target, &title)
}

pub struct ForegroundDecisionDto {
    pub identity: String,
    pub is_blocked: bool,
    pub is_whitelisted: bool,
    pub matched_entity_id: Option<String>,
    pub display_name: Option<String>,
    pub reason: String,
    pub custom_reason: Option<String>,
    pub seconds_until_unlock: Option<i64>,
    pub remaining_seconds: i64,
    pub daily_quota_seconds: i64,
    pub consumed_seconds: i64,
    pub breath_seconds: i64,
    pub requires_breath: bool,
    pub breath_grace_until_utc: Option<i64>,
}

pub fn evaluate_foreground(identity: String, now_utc: Option<i64>) -> ForegroundDecisionDto {
    let now = now_utc.unwrap_or_else(crate::trusted_time::now_secs);
    let d = engine::evaluate_foreground(&identity, now);
    ForegroundDecisionDto {
        identity: d.identity,
        is_blocked: d.is_blocked,
        is_whitelisted: d.is_whitelisted,
        matched_entity_id: d.matched_entity_id,
        display_name: d.display_name,
        reason: d.reason,
        custom_reason: d.custom_reason,
        seconds_until_unlock: d.seconds_until_unlock,
        remaining_seconds: d.remaining_seconds,
        daily_quota_seconds: d.daily_quota_seconds,
        consumed_seconds: d.consumed_seconds,
        breath_seconds: d.breath_seconds,
        requires_breath: d.requires_breath,
        breath_grace_until_utc: d.breath_grace_until_utc,
    }
}

pub fn record_usage_interval(identity: String, start_utc: i64, end_utc: i64) -> bool {
    let ok = engine::record_usage_interval(&identity, start_utc, end_utc);
    if ok {
        crate::sync::service::notify_local_change();
    }
    ok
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
    save_rule_impl(
        entity_id,
        display_name,
        daily_quota_seconds,
        mode,
        target_type,
        pattern,
        weekend_quota_seconds,
        schedule_json,
        None,
    )
}

/// MULTI M3-3: `child_scope` = aparelhos da pessoa para uma regra parental nova (`None` = todos os filhos).
pub(crate) fn save_rule_impl(
    entity_id: String,
    display_name: String,
    daily_quota_seconds: i64,
    mode: String,
    target_type: String,
    pattern: String,
    weekend_quota_seconds: Option<i64>,
    schedule_json: Option<String>,
    child_scope: Option<Vec<String>>,
) -> ActionFeedback {
    if let Some(msg) = engine::schedule_window_validation_error(schedule_json.as_deref()) {
        return ActionFeedback { success: false, message: msg };
    }
    let guardian_err: Option<String> = db::try_get_conn().and_then(|conn_m| {
        let conn = conn_m.lock();
        if let Ok(Some(existing)) = crate::sync::merge::load_rule_snapshot(&conn, &entity_id) {
            let candidate = crate::sync::RuleSnapshot {
                entity_id: entity_id.clone(),
                display_name: display_name.clone(),
                daily_quota_seconds,
                is_blocked_completely: existing.is_blocked_completely,
                mode: mode.clone(),
                ratchet_locked_until_utc: existing.ratchet_locked_until_utc,
                updated_at_utc: crate::trusted_time::now_secs(),
                target_type: target_type.clone(),
                pattern: Some(pattern.clone()),
                weekend_quota_seconds,
                schedule_json: schedule_json.clone(),
                reason: existing.reason,
                icon: existing.icon,
                device_scope: existing.device_scope,
                scope_seen: existing.scope_seen,
            };
            if let Err(msg) = crate::sync::merge::validate_local_child_rule_mutation(
                &conn,
                &entity_id,
                Some(&candidate),
            ) {
                return Some(msg);
            }
        }
        None
    });
    if let Some(msg) = guardian_err {
        return ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&msg),
        };
    }
    match engine::save_rule_scoped(
        &entity_id,
        &display_name,
        daily_quota_seconds,
        &mode,
        &target_type,
        &pattern,
        weekend_quota_seconds,
        schedule_json.as_deref(),
        child_scope.as_deref(),
    ) {
        Ok(_) => {
            trigger_daemon_nudge();
            crate::sync::service::notify_local_change();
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
    let guardian_err: Option<String> = db::try_get_conn().and_then(|conn_m| {
        let conn = conn_m.lock();
        crate::sync::merge::validate_local_child_rule_mutation(&conn, &entity_id, None).err()
    });
    if let Some(msg) = guardian_err {
        return ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&msg),
        };
    }
    let label = engine::rule_display_name(&entity_id).unwrap_or_else(|| entity_id.clone());
    match engine::delete_rule(&entity_id) {
        Ok(_) => {
            trigger_daemon_nudge();
            crate::sync::service::notify_local_change();
            ActionFeedback {
                success: true,
                message: crate::i18n::tr_msg(&(format!("Regra '{}' removida com sucesso!", label))),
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
            crate::sync::service::notify_local_change();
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
    if !blocked {
        let guardian_err: Option<String> = db::try_get_conn().and_then(|conn_m| {
            let conn = conn_m.lock();
            if let Ok(Some(mut snap)) = crate::sync::merge::load_rule_snapshot(&conn, &entity_id) {
                snap.is_blocked_completely = false;
                if let Err(msg) = crate::sync::merge::validate_local_child_rule_mutation(
                    &conn,
                    &entity_id,
                    Some(&snap),
                ) {
                    return Some(msg);
                }
            }
            None
        });
        if let Some(msg) = guardian_err {
            return ActionFeedback {
                success: false,
                message: crate::i18n::tr_msg(&msg),
            };
        }
    }
    match engine::toggle_entity_block(&entity_id, blocked) {
        Ok(_) => {
            trigger_daemon_nudge();
            crate::sync::service::notify_local_change();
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
            crate::sync::service::notify_local_change();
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
            crate::sync::service::notify_local_change();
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
            crate::sync::service::notify_local_change();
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
            crate::sync::service::notify_local_change();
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
pub struct FilterGuardDecisionDto {
    /// "allow" | "block_native" | "redirect_browser"
    pub action: String,
    pub service_id: String,
    pub service_name: String,
    pub host: String,
    pub reason: String,
    pub blocked_url: String,
}

#[flutter_rust_bridge::frb(sync)]
pub fn get_active_filter_guard_services() -> Vec<String> {
    let Some(filters) = crate::filter_guard::load_filters_for_guard_from_db() else {
        return Vec::new();
    };
    crate::filter_guard::FilterService::ALL
        .iter()
        .filter(|svc| svc.is_filter_active(&filters))
        .map(|svc| svc.id().to_string())
        .collect()
}

pub fn evaluate_android_filter_guard(
    package_name: String,
    browser_family: Option<String>,
    site_host: Option<String>,
    browser_extension_connected: Option<bool>,
) -> FilterGuardDecisionDto {
    let allow = FilterGuardDecisionDto {
        action: "allow".to_string(),
        service_id: String::new(),
        service_name: String::new(),
        host: String::new(),
        reason: String::new(),
        blocked_url: String::new(),
    };
    let Some(filters) = crate::filter_guard::load_filters_for_guard_from_db() else {
        return allow;
    };

    let pkg = package_name.trim();
    if let Some(host) = site_host.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let fam = browser_family.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let reports = match (fam, browser_extension_connected) {
            (Some(f), Some(true)) => vec![(f.to_string(), String::new(), 0)],
            (Some(_), Some(false)) => Vec::new(),
            _ => crate::local_api::extension_reports(),
        };
        if let crate::filter_guard::GuardAction::RedirectBrowserToBlocked {
            service,
            host,
            reason,
        } = crate::filter_guard::decide(
            Some(&filters),
            crate::filter_guard::GuardSurface::Browser {
                browser_family: fam,
                host_or_url: host,
            },
            &reports,
            crate::filter_guard::PlatformKind::Android,
        ) {
            return FilterGuardDecisionDto {
                action: "redirect_browser".to_string(),
                service_id: service.id().to_string(),
                service_name: service.display_name().to_string(),
                blocked_url: crate::filter_guard::blocked_url_for_guard(service, &host),
                host,
                reason: reason.to_string(),
            };
        }
        return allow;
    }

    if let crate::filter_guard::GuardAction::BlockNativeApp { service, reason } =
        crate::filter_guard::decide(
            Some(&filters),
            crate::filter_guard::GuardSurface::NativeApp {
                app_id: pkg,
                window_title: "",
            },
            &[],
            crate::filter_guard::PlatformKind::Android,
        )
    {
        return FilterGuardDecisionDto {
            action: "block_native".to_string(),
            service_id: service.id().to_string(),
            service_name: service.display_name().to_string(),
            host: service.primary_host().to_string(),
            reason: reason.to_string(),
            blocked_url: String::new(),
        };
    }

    allow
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

/// Records a live heartbeat/version report from a connected browser extension
/// (`edge`, `chrome`, `chromium`, `brave`, `opera`, `vivaldi`, `firefox`).
#[flutter_rust_bridge::frb(sync)]
pub fn record_extension_heartbeat(browser: String, version: String) {
    crate::local_api::record_extension_report(&browser, &version);
}

/// Records whether the active tab in a connected browser extension is an internal/uninjectable page.
#[flutter_rust_bridge::frb(sync)]
pub fn record_extension_internal_tab(browser: String, reporter: String, is_internal: bool) {
    if crate::local_api::record_extension_internal_tab(&browser, &reporter, is_internal) {
        #[cfg(target_os = "windows")]
        std::thread::spawn(|| {
            crate::grayscale::apply_current_with_origin("tick", false, false);
        });
    }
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

#[flutter_rust_bridge::frb(sync)]
pub fn get_desktop_pill_auto_hide_fullscreen() -> bool {
    crate::desktop_pill::auto_hide_fullscreen()
}

/// Hide the desktop pill while a fullscreen window is focused and screen sharing is active.
pub fn set_desktop_pill_auto_hide_fullscreen(enabled: bool) -> ActionFeedback {
    match crate::desktop_pill::set_auto_hide_fullscreen(enabled) {
        Ok(()) => {
            trigger_daemon_nudge();
            ActionFeedback { success: true, message: String::new() }
        }
        Err(message) => ActionFeedback { success: false, message },
    }
}

#[flutter_rust_bridge::frb(sync)]
pub fn get_desktop_pill_hide_when_app_open() -> bool {
    crate::desktop_pill::hide_when_app_open()
}

/// Hide the desktop pill while the main Chronos window is open/visible.
pub fn set_desktop_pill_hide_when_app_open(enabled: bool) -> ActionFeedback {
    match crate::desktop_pill::set_hide_when_app_open(enabled) {
        Ok(()) => {
            trigger_daemon_nudge();
            ActionFeedback { success: true, message: String::new() }
        }
        Err(message) => ActionFeedback { success: false, message },
    }
}

/// Updates the main app visibility heartbeat TTL for the in-process desktop pill.
#[flutter_rust_bridge::frb(sync)]
pub fn set_desktop_pill_app_visible(visible: bool) {
    crate::desktop_pill::set_app_visible(visible);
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

#[derive(Debug, Clone)]
pub struct OpenBrowserWindowDto {
    pub family: String,
    pub title: String,
    pub pid: u32,
    pub is_private: bool,
    pub is_foreground: bool,
}

/// Returns true when browser extension enforcement is active (Anti-Burla on or
/// parental mode with an active guardian-managed rule).
#[flutter_rust_bridge::frb(sync)]
pub fn is_browser_extension_enforcement_active() -> bool {
    crate::browser_guard::is_enforcement_active()
}

/// Returns currently open supported desktop browser windows/processes.
#[flutter_rust_bridge::frb(sync)]
pub fn get_open_browser_windows() -> Vec<OpenBrowserWindowDto> {
    crate::browser_guard::collect_open_browser_windows()
        .into_iter()
        .map(|w| OpenBrowserWindowDto {
            family: w.family,
            title: w.title,
            pid: w.pid,
            is_private: w.is_private,
            is_foreground: w.is_foreground,
        })
        .collect()
}

/// Returns true if the given browser window title matches an active site rule with pending breath.
#[flutter_rust_bridge::frb(sync)]
pub fn browser_title_has_pending_breath(title: String) -> bool {
    crate::browser_guard::title_matches_pending_breath_site(&title)
}

/// Closes a supported desktop browser family (or only its private windows).
#[flutter_rust_bridge::frb(sync)]
pub fn close_browser_without_extension(
    family: String,
    private_only: bool,
    reason: Option<String>,
) -> bool {
    crate::browser_guard::close_browser_family_with_reason(&family, private_only, reason.as_deref())
}

/// Records incognito permission status reported by an extension to the local Dart server.
#[flutter_rust_bridge::frb(sync)]
pub fn record_extension_incognito_heartbeat(reporter: String, browser: String, allowed: bool) {
    let rep = if reporter.trim().is_empty() {
        format!("win-{}", browser.trim().to_ascii_lowercase())
    } else {
        reporter.trim().to_string()
    };
    if crate::adult::record_incognito_access(&rep, allowed, browser.trim()) {
        crate::adult::relock_private_browsing();
    }
}

/// `true` se `raw` (app, pacote, URL ou padrão) mira o próprio Chronos.
#[flutter_rust_bridge::frb(sync)]
pub fn is_chronos_self_target(raw: String) -> bool {
    crate::self_guard::is_chronos_target(&raw)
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

    #[test]
    fn delete_rule_feedback_uses_display_name_not_raw_entity_id() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir().join(format!(
            "chronos_test_delete_rule_{}_{}.db",
            std::process::id(),
            crate::trusted_time::now_secs()
        ));
        let _ = std::fs::remove_file(&db_file);
        crate::db::init_db(db_file.to_str().unwrap()).unwrap();
        crate::db::set_primary_language("pt-BR").unwrap();

        engine::save_rule(
            "group_1795744560184_qa_notepad",
            "QA Notepad",
            300,
            "BLOCK",
            "APP",
            "notepad.exe",
            None,
            None,
        )
        .unwrap();

        let res = delete_rule("group_1795744560184_qa_notepad".to_string());
        assert!(res.success);
        assert!(
            res.message.contains("QA Notepad"),
            "expected display name in feedback, got: {}",
            res.message
        );
        assert!(
            !res.message.contains("group_1795744560184_qa_notepad"),
            "unexpected raw entity_id in feedback: {}",
            res.message
        );

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn child_loosening_guardian_rule_does_not_deadlock_and_returns_refusal() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir().join(format!(
            "chronos_test_s2_1_no_deadlock_{}_{}.db",
            std::process::id(),
            crate::trusted_time::now_secs()
        ));
        let _ = std::fs::remove_file(&db_file);
        crate::db::init_db(db_file.to_str().unwrap()).unwrap();
        crate::db::set_primary_language("pt-BR").unwrap();

        {
            let conn = db::get_conn().lock();
            conn.execute(
                "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('app_mode', 'PARENTAL', 1)
                 ON CONFLICT(key) DO UPDATE SET value = 'PARENTAL'",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('device_role', 'CHILD', 1)
                 ON CONFLICT(key) DO UPDATE SET value = 'CHILD'",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, updated_at_utc, target_type, pattern, guardian_managed, origin_device_id)
                 VALUES ('yt_parent', 'YouTube Pai', 0, 1, 'PARENTAL', 100, 'SITE', 'youtube.com', 1, 'DEV-PAI')",
                [],
            )
            .unwrap();
        }

        let (tx, rx) = std::sync::mpsc::channel();
        thread::spawn(move || {
            let r_save = save_rule(
                "yt_parent".to_string(),
                "YouTube Pai".to_string(),
                3600,
                "PARENTAL".to_string(),
                "SITE".to_string(),
                "example.com".to_string(),
                None,
                None,
            );
            let r_quota = change_quota("yt_parent".to_string(), 3600);
            let r_del = delete_rule("yt_parent".to_string());
            let r_unblock = toggle_entity_block("yt_parent".to_string(), false);
            let _ = tx.send((r_save, r_quota, r_del, r_unblock));
        });

        let (r_save, r_quota, r_del, r_unblock) = rx
            .recv_timeout(Duration::from_secs(3))
            .expect("guardian rule validation must not deadlock");
        assert!(!r_save.success, "save_rule loosening must be refused: {:?}", r_save.message);
        assert!(!r_quota.success, "change_quota loosening must be refused: {:?}", r_quota.message);
        assert!(!r_del.success, "delete_rule must be refused: {:?}", r_del.message);
        assert!(!r_unblock.success, "toggle_entity_block(false) must be refused: {:?}", r_unblock.message);

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn parent_token_frb_consume_emergency_token_refuses_guardian_managed() {
        let _guard = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir().join(format!(
            "chronos_parent_token_frb_{}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&db_file);
        crate::db::init_db(db_file.to_str().unwrap()).unwrap();
        crate::db::set_primary_language("pt-BR").unwrap();

        {
            let conn = db::get_conn().lock();
            conn.execute(
                "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('app_mode', 'PARENTAL', 1)
                 ON CONFLICT(key) DO UPDATE SET value = 'PARENTAL'",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('device_role', 'CHILD', 1)
                 ON CONFLICT(key) DO UPDATE SET value = 'CHILD'",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode, updated_at_utc, target_type, pattern, guardian_managed, origin_device_id)
                 VALUES ('yt_parent', 'YouTube Pai', 1800, 0, 'PARENTAL', 100, 'SITE', 'youtube.com', 1, 'DEV-PAI')",
                [],
            )
            .unwrap();
        }

        let res = consume_emergency_token("yt_parent".to_string());
        assert!(!res.success);
        assert_eq!(
            res.message,
            "Regras do responsável não aceitam token de emergência."
        );
        assert_eq!(db::get_database_stats().unwrap().emergency_tokens, 2);

        let missing = consume_emergency_token("inexistente".to_string());
        assert!(!missing.success);
        assert_eq!(db::get_database_stats().unwrap().emergency_tokens, 2);

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn clock_back_e3_tracking_loop_stalls_after_clock_moves_back() {
        use std::sync::atomic::AtomicU64;

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir().join(format!(
            "chronos_clock_back_e3_{}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&db_file);
        crate::db::init_db(db_file.to_str().unwrap()).unwrap();

        engine::save_rule(
            "r_cb_e3",
            "Notas QA",
            3600,
            "SELF_CONTROL",
            "APP",
            "notepad",
            None,
            None,
        )
        .unwrap();

        let anchor_d0 = {
            let conn = db::get_conn().lock();
            let (ds, _, _) = db::local_day_bounds_and_date(&conn, crate::trusted_time::system_now_secs());
            ds + 12 * 3600
        };
        let anchor_d2 = anchor_d0 + 2 * 86_400;

        let coord = Arc::new(TrackingCoordinator::new());
        let gen = coord.next_generation();
        let mock_ms = Arc::new(AtomicU64::new((anchor_d2 as u64) * 1000 + 20));
        let (tx, rx) = mpsc::channel::<(i64, i64)>();

        let h = {
            let coord = Arc::clone(&coord);
            let mock_ms_now = Arc::clone(&mock_ms);
            let mock_ms_tick = Arc::clone(&mock_ms);
            thread::spawn(move || {
                run_tracking_loop(
                    &coord,
                    gen,
                    move || mock_ms_now.load(Ordering::SeqCst) as u128,
                    move || {
                        let sec = (mock_ms_tick.load(Ordering::SeqCst) / 1000) as i64;
                        let consumed = {
                            let conn = db::get_conn().lock();
                            engine::update_usage_for_tick(&conn, "r_cb_e3", sec, true).unwrap_or(-1)
                        };
                        let _ = tx.send((sec, consumed));
                        None
                    },
                    |_| true,
                );
            })
        };

        // 1. Tick em D+2 grava 1 s em D+2.
        let (sec1, c1) = recv_within(&rx, "tick 1 em D+2");
        assert_eq!(sec1, anchor_d2);
        assert_eq!(c1, 1);

        // 2. Processo continua aberto; relógio volta -2 dias para D enquanto o loop dorme em wait_until_ms.
        thread::sleep(Duration::from_millis(20));
        mock_ms.store((anchor_d0 as u64) * 1000 + 20, Ordering::SeqCst);

        // 3. O próximo tick em D deveria rodar em ~1 s, mas wait_until_ms fica preso esperando D+2.
        let tick2 = rx.recv_timeout(Duration::from_millis(1500));
        coord.next_generation();
        h.join().unwrap();
        let _ = std::fs::remove_file(db_file);

        let (sec2, c2) = tick2.expect("CLOCK-BACK-E3: run_tracking_loop travou em wait_until_ms após relógio voltar de D+2 para D");
        assert_eq!(sec2, anchor_d0);
        assert_eq!(c2, 1);
    }

    #[test]
    fn clock_back_e4_backward_jumps_1s_10s_2d_continue_without_stalling() {
        use std::sync::atomic::AtomicI64;

        let coord = Arc::new(TrackingCoordinator::new());
        let gen = coord.next_generation();
        let base_ms: i64 = 1_700_000_000_000;
        let offset_ms = Arc::new(AtomicI64::new(0));
        let start = std::time::Instant::now();
        let (tx, rx) = mpsc::channel::<i64>();

        let h = {
            let coord = Arc::clone(&coord);
            let offset_now = Arc::clone(&offset_ms);
            let offset_tick = Arc::clone(&offset_ms);
            thread::spawn(move || {
                let now_fn = move || {
                    let elapsed = start.elapsed().as_millis() as i64;
                    (base_ms + elapsed + offset_now.load(Ordering::SeqCst)) as u128
                };
                run_tracking_loop(
                    &coord,
                    gen,
                    now_fn,
                    move || {
                        let elapsed = start.elapsed().as_millis() as i64;
                        let sec = (base_ms + elapsed + offset_tick.load(Ordering::SeqCst)) / 1000;
                        let _ = tx.send(sec);
                        None
                    },
                    |_| true,
                );
            })
        };

        // Tick inicial
        let _ = rx.recv_timeout(Duration::from_secs(2)).expect("tick inicial");

        // 1. Salta -1 s (≤ 2 s): deve continuar em ≤ 2.5 s
        offset_ms.fetch_sub(1_000, Ordering::SeqCst);
        let _ = rx.recv_timeout(Duration::from_millis(2600)).expect("salto -1 s deve destravar");

        // 2. Salta -10 s (> 2 s): acorda no próximo wakeup sem esperar 10 s
        offset_ms.fetch_sub(10_000, Ordering::SeqCst);
        let _ = rx.recv_timeout(Duration::from_millis(1500)).expect("salto -10 s deve destravar");

        // 3. Salta -2 dias (> 2 s): acorda no próximo wakeup sem esperar 2 dias
        offset_ms.fetch_sub(2 * 86_400 * 1000, Ordering::SeqCst);
        let _ = rx.recv_timeout(Duration::from_millis(1500)).expect("salto -2 dias deve destravar");

        coord.next_generation();
        h.join().unwrap();
    }

    #[test]
    fn clock_back_e4_forward_jump_2_days_emits_single_tick_without_burst() {
        use std::sync::atomic::AtomicI64;

        let coord = Arc::new(TrackingCoordinator::new());
        let gen = coord.next_generation();
        let base_ms: i64 = 1_700_000_000_000;
        let offset_ms = Arc::new(AtomicI64::new(0));
        let start = std::time::Instant::now();
        let (tx, rx) = mpsc::channel::<i64>();

        let h = {
            let coord = Arc::clone(&coord);
            let offset_now = Arc::clone(&offset_ms);
            let offset_tick = Arc::clone(&offset_ms);
            thread::spawn(move || {
                let now_fn = move || {
                    let elapsed = start.elapsed().as_millis() as i64;
                    (base_ms + elapsed + offset_now.load(Ordering::SeqCst)) as u128
                };
                run_tracking_loop(
                    &coord,
                    gen,
                    now_fn,
                    move || {
                        let elapsed = start.elapsed().as_millis() as i64;
                        let sec = (base_ms + elapsed + offset_tick.load(Ordering::SeqCst)) / 1000;
                        let _ = tx.send(sec);
                        None
                    },
                    |_| true,
                );
            })
        };

        let sec1 = rx.recv_timeout(Duration::from_secs(2)).expect("tick 1");

        // Adianta +2 dias enquanto o loop dorme
        offset_ms.store(2 * 86_400 * 1000, Ordering::SeqCst);
        let sec2 = rx.recv_timeout(Duration::from_millis(1500)).expect("tick após +2 dias");
        assert!(sec2 >= sec1 + 2 * 86_400);

        // Sem rajada de ticks atrasados nos próximos 500 ms
        assert!(
            rx.recv_timeout(Duration::from_millis(500)).is_err(),
            "não deve emitir rajada de ticks após salto de +2 dias"
        );

        coord.next_generation();
        h.join().unwrap();
    }

    #[test]
    fn clock_back_e4_normal_5_ticks_no_duplicate_second() {
        let coord = Arc::new(TrackingCoordinator::new());
        let gen = coord.next_generation();
        let base_ms: u128 = 1_700_000_000_020;
        let start = std::time::Instant::now();
        let (tx, rx) = mpsc::channel::<i64>();

        let h = {
            let coord = Arc::clone(&coord);
            thread::spawn(move || {
                let now_fn = move || base_ms + start.elapsed().as_millis();
                run_tracking_loop(
                    &coord,
                    gen,
                    now_fn,
                    move || {
                        let sec = ((base_ms + start.elapsed().as_millis()) / 1000) as i64;
                        let _ = tx.send(sec);
                        None
                    },
                    |_| true,
                );
            })
        };

        let mut secs = Vec::with_capacity(5);
        for _ in 0..5 {
            secs.push(rx.recv_timeout(Duration::from_secs(2)).expect("tick normal"));
        }

        coord.next_generation();
        h.join().unwrap();

        for w in secs.windows(2) {
            assert!(
                w[1] > w[0],
                "ticks consecutivos não podem repetir o mesmo segundo: {:?}",
                secs
            );
        }
    }

    #[test]
    fn e1_database_health_api_reports_missing_ok_and_corrupt() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!(
            "chronos_simple_health_e1_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db_file = dir.join("chronos.db");
        let db_path = db_file.to_str().unwrap();

        db::init_db(db_path).unwrap();
        assert_eq!(database_health(), "missing");

        db::init_db(db_path).unwrap();
        assert_eq!(database_health(), "ok");

        // Corrupt the DB and check database_health()
        std::fs::write(&db_file, b"not-sqlite").unwrap();
        assert!(db::init_db(db_path).is_err());
        let health = database_health();
        assert!(
            health.starts_with("corrupt:"),
            "expected corrupt:<reason>, got {health}"
        );

        // Restore via db::restore_database_from_backup() and recheck database_health()
        db::restore_database_from_backup().unwrap();
        assert_eq!(database_health(), "ok");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn tz_lock_e3b2_5_dev_advance_day_label_follows_locked_tz() {
        extern "C" {
            fn tzset();
        }
        struct Guard {
            prev_tz: Option<std::ffi::OsString>,
            prev_dev: bool,
            dir: std::path::PathBuf,
        }
        impl Drop for Guard {
            fn drop(&mut self) {
                extern "C" {
                    fn tzset();
                }
                crate::trusted_time::reset_dev_time_offset();
                crate::trusted_time::clear_dev_time_offset_cache();
                crate::trusted_time::clear_runtime_offset();
                crate::profile::clear_app_data_dir_for_test();
                crate::profile::set_dev(self.prev_dev);
                crate::locked_tz::invalidate_cache();
                match &self.prev_tz {
                    Some(v) => std::env::set_var("TZ", v),
                    None => std::env::remove_var("TZ"),
                }
                unsafe {
                    tzset();
                }
                let _ = std::fs::remove_dir_all(&self.dir);
            }
        }

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("chronos_e3b2_simple_{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        let guard = Guard {
            prev_tz: std::env::var_os("TZ"),
            prev_dev: crate::profile::is_dev(),
            dir: dir.clone(),
        };
        std::env::set_var("TZ", "Europe/Lisbon");
        unsafe {
            tzset();
        }
        crate::profile::set_dev(true);
        crate::profile::set_app_data_dir(dir.to_str().unwrap());
        crate::trusted_time::reset_dev_time_offset();
        crate::trusted_time::clear_dev_time_offset_cache();

        db::init_db(":memory:").unwrap();
        db::set_config(crate::locked_tz::CONFIG_KEY, "America/Sao_Paulo").unwrap();
        crate::locked_tz::set_cache_for_test(
            jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap(),
        );

        // 2026-07-17 22:00 SP (-03:00) = 2026-07-18 01:00 UTC = 2026-07-18 02:00 Lisbon
        let jul_2200_sp = jiff::civil::date(2026, 7, 18)
            .at(1, 0, 0, 0)
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .unwrap()
            .timestamp()
            .as_second();
        let sys = crate::trusted_time::system_now_secs();
        crate::trusted_time::set_runtime_offset(jul_2200_sp - sys);

        let fb = dev_advance_day();
        assert!(fb.success, "{}", fb.message);
        assert!(
            fb.message.contains("2026-07-18 00:01"),
            "expected SP 00:01 label, got {}",
            fb.message
        );
        drop(guard);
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

/// Sets `breath_seconds` for a single rule (turning on / increasing is free; reducing / turning off refused under Anti-Burla).
pub fn set_rule_breath_seconds(entity_id: String, breath_seconds: i64) -> ActionFeedback {
    match engine::set_rule_breath_seconds(&entity_id, breath_seconds) {
        Ok(()) => {
            trigger_daemon_nudge();
            ActionFeedback { success: true, message: String::new() }
        }
        Err(e) => ActionFeedback { success: false, message: crate::i18n::tr_msg(&e) },
    }
}

#[flutter_rust_bridge::frb(sync)]
pub fn get_global_breath_seconds() -> i64 {
    engine::get_global_breath_seconds()
}

pub fn apply_global_breath_seconds(breath_seconds: i64) -> ActionFeedback {
    match engine::apply_global_breath_seconds(breath_seconds) {
        Ok(()) => {
            trigger_daemon_nudge();
            ActionFeedback { success: true, message: String::new() }
        }
        Err(e) => ActionFeedback { success: false, message: crate::i18n::tr_msg(&e) },
    }
}

pub fn start_breath_prompt(entity_id: String) -> ActionFeedback {
    match crate::screen_guard::start_breath(&entity_id) {
        Ok(()) => ActionFeedback { success: true, message: String::new() },
        Err(e) => ActionFeedback { success: false, message: crate::i18n::tr_msg(&e) },
    }
}

pub fn complete_breath_prompt(entity_id: String, entity: Option<String>) -> ActionFeedback {
    match crate::screen_guard::complete_breath(&entity_id, entity.as_deref()) {
        Ok(_) => ActionFeedback { success: true, message: String::new() },
        Err(e) => ActionFeedback { success: false, message: crate::i18n::tr_msg(&e) },
    }
}

pub fn give_up_breath_prompt(entity_id: String, entity: Option<String>, address: String) -> ActionFeedback {
    match crate::screen_guard::give_up_breath(&entity_id, entity.as_deref(), &address) {
        Ok(()) => ActionFeedback { success: true, message: String::new() },
        Err(e) => ActionFeedback { success: false, message: crate::i18n::tr_msg(&e) },
    }
}

pub fn record_open_attempt(entity: String, rule_id: String, kind: String) -> bool {
    let ok = crate::attempts::record_attempt(&entity, &rule_id, &kind);
    if ok {
        crate::sync::service::notify_local_change();
    }
    ok
}

pub fn get_today_attempts_count(rule_id_or_entity: String) -> i64 {
    crate::attempts::attempts_today_for_rule(&rule_id_or_entity)
}

pub struct DailyAttemptsDto {
    pub day_label: String,
    pub date_str: String,
    pub total_count: i64,
    pub blocked_count: i64,
    pub gave_up_count: i64,
    pub opened_count: i64,
    pub is_today: bool,
}

pub struct TopAttemptEntityDto {
    pub rule_id: String,
    pub display_name: String,
    pub target_type: String,
    pub total_count: i64,
    pub blocked_count: i64,
    pub gave_up_count: i64,
    pub opened_count: i64,
}

pub struct AttemptsSummaryDto {
    pub total_today: i64,
    pub blocked_today: i64,
    pub gave_up_today: i64,
    pub opened_today: i64,
    pub total_7d: i64,
    pub gave_up_7d: i64,
    pub daily_breakdown_7d: Vec<DailyAttemptsDto>,
    pub top_entities_7d: Vec<TopAttemptEntityDto>,
}

pub fn get_attempts_summary(days: Option<u32>) -> AttemptsSummaryDto {
    let s = crate::attempts::get_attempts_summary(days.unwrap_or(7));
    AttemptsSummaryDto {
        total_today: s.total_today,
        blocked_today: s.blocked_today,
        gave_up_today: s.gave_up_today,
        opened_today: s.opened_today,
        total_7d: s.total_7d,
        gave_up_7d: s.gave_up_7d,
        daily_breakdown_7d: s
            .daily_breakdown_7d
            .into_iter()
            .map(|d| DailyAttemptsDto {
                day_label: d.day_label,
                date_str: d.date_str,
                total_count: d.total_count,
                blocked_count: d.blocked_count,
                gave_up_count: d.gave_up_count,
                opened_count: d.opened_count,
                is_today: d.is_today,
            })
            .collect(),
        top_entities_7d: s
            .top_entities_7d
            .into_iter()
            .map(|t| TopAttemptEntityDto {
                rule_id: t.rule_id,
                display_name: t.display_name,
                target_type: t.target_type,
                total_count: t.total_count,
                blocked_count: t.blocked_count,
                gave_up_count: t.gave_up_count,
                opened_count: t.opened_count,
            })
            .collect(),
    }
}

pub struct QuotaReminderConfigDto {
    pub enabled: bool,
    pub percent_thresholds: Vec<i64>,
    pub remaining_minutes_enabled: bool,
    pub remaining_minutes: Vec<i64>,
}

pub struct RuleQuotaReminderConfigDto {
    pub use_global: bool,
    pub config: QuotaReminderConfigDto,
}

pub struct QuotaReminderEventDto {
    pub seq: i64,
    pub entity_id: String,
    pub display_name: String,
    pub threshold_key: String,
    pub kind: String,
    pub value: i64,
    pub level: String,
    pub remaining_seconds: i64,
    pub consumed_seconds: i64,
    pub daily_quota_seconds: i64,
    pub at_ms: i64,
}

fn reminder_cfg_to_dto(c: crate::reminders::QuotaReminderConfig) -> QuotaReminderConfigDto {
    QuotaReminderConfigDto {
        enabled: c.enabled,
        percent_thresholds: c.percent_thresholds,
        remaining_minutes_enabled: c.remaining_minutes_enabled,
        remaining_minutes: c.remaining_minutes,
    }
}

fn reminder_event_to_dto(e: crate::reminders::QuotaReminderEvent) -> QuotaReminderEventDto {
    QuotaReminderEventDto {
        seq: e.seq,
        entity_id: e.entity_id,
        display_name: e.display_name,
        threshold_key: e.threshold_key,
        kind: e.kind,
        value: e.value,
        level: e.level,
        remaining_seconds: e.remaining_seconds,
        consumed_seconds: e.consumed_seconds,
        daily_quota_seconds: e.daily_quota_seconds,
        at_ms: e.at_ms,
    }
}

pub fn get_global_quota_reminders() -> QuotaReminderConfigDto {
    reminder_cfg_to_dto(crate::reminders::get_global_config())
}

pub fn set_global_quota_reminders(config: QuotaReminderConfigDto) -> ActionFeedback {
    let cfg = crate::reminders::QuotaReminderConfig {
        enabled: config.enabled,
        percent_thresholds: config.percent_thresholds,
        remaining_minutes_enabled: config.remaining_minutes_enabled,
        remaining_minutes: config.remaining_minutes,
    };
    match crate::reminders::set_global_config(cfg) {
        Ok(()) => {
            trigger_daemon_nudge();
            ActionFeedback { success: true, message: String::new() }
        }
        Err(e) => ActionFeedback { success: false, message: crate::i18n::tr_msg(&e) },
    }
}

pub fn get_rule_quota_reminders(entity_id: String) -> RuleQuotaReminderConfigDto {
    let global = crate::reminders::get_global_config();
    let sched = db::try_get_conn().and_then(|m| {
        let conn = m.lock();
        conn.query_row(
            "SELECT schedule_json FROM rules WHERE entity_id = ?1",
            [&entity_id],
            |r| r.get::<_, Option<String>>(0),
        )
        .ok()
        .flatten()
    });
    let r = crate::reminders::resolve_rule_config(sched.as_deref(), &global);
    RuleQuotaReminderConfigDto {
        use_global: r.use_global,
        config: reminder_cfg_to_dto(r.config),
    }
}

pub fn set_rule_quota_reminders(
    entity_id: String,
    use_global: bool,
    config: QuotaReminderConfigDto,
) -> ActionFeedback {
    let opt = if use_global {
        None
    } else {
        Some(crate::reminders::QuotaReminderConfig {
            enabled: config.enabled,
            percent_thresholds: config.percent_thresholds,
            remaining_minutes_enabled: config.remaining_minutes_enabled,
            remaining_minutes: config.remaining_minutes,
        })
    };
    match crate::reminders::set_rule_override(&entity_id, opt) {
        Ok(()) => {
            trigger_daemon_nudge();
            ActionFeedback { success: true, message: String::new() }
        }
        Err(e) => ActionFeedback { success: false, message: crate::i18n::tr_msg(&e) },
    }
}

pub fn evaluate_quota_reminders_for_entity(
    entity_id: String,
    display_name: String,
    daily_quota_seconds: i64,
    consumed_seconds: i64,
    remaining_seconds: i64,
) -> Vec<QuotaReminderEventDto> {
    crate::reminders::evaluate_single_rule_at(
        &entity_id,
        &display_name,
        daily_quota_seconds,
        consumed_seconds,
        remaining_seconds,
        crate::trusted_time::now_secs(),
    )
    .into_iter()
    .map(reminder_event_to_dto)
    .collect()
}

pub fn get_quota_reminder_events_since(after_seq: i64) -> Vec<QuotaReminderEventDto> {
    crate::reminders::events_since(after_seq)
        .into_iter()
        .map(reminder_event_to_dto)
        .collect()
}

#[flutter_rust_bridge::frb(sync)]
pub fn take_disk_full_notice() -> bool {
    crate::engine::take_disk_full_notice()
}

pub struct FocusDndStatusDto {
    pub available: bool,
    pub backend: String,
    pub enabled_during_focus: bool,
    pub system_dnd_active: bool,
    pub managed_by_chronos: bool,
    pub reason: String,
}

pub fn get_focus_dnd_status() -> FocusDndStatusDto {
    let s = crate::dnd::get_status();
    FocusDndStatusDto {
        available: s.available,
        backend: s.backend,
        enabled_during_focus: s.enabled_during_focus,
        system_dnd_active: s.system_dnd_active,
        managed_by_chronos: s.managed_by_chronos,
        reason: s.reason,
    }
}

pub fn set_focus_dnd_enabled(enabled: bool) -> ActionFeedback {
    match crate::dnd::set_dnd_during_focus_enabled(enabled) {
        Ok(_) => {
            trigger_daemon_nudge();
            crate::sync::service::notify_local_change();
            ActionFeedback { success: true, message: String::new() }
        }
        Err(e) => ActionFeedback { success: false, message: crate::i18n::tr_msg(&e) },
    }
}

pub fn should_silence_own_notifications() -> bool {
    crate::dnd::should_silence_own_notifications()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TzStatusDto {
    pub locked: String,
    pub system: Option<String>,
    pub differs: bool,
}

pub fn set_locked_tz(name: String) -> ActionFeedback {
    match crate::locked_tz::set_locked_tz_core(&name) {
        Ok(canonical) => {
            trigger_daemon_nudge();
            ActionFeedback {
                success: true,
                message: crate::i18n::tr_msg(&format!(
                    "Fuso horário alterado para {canonical}."
                )),
            }
        }
        Err(message) => ActionFeedback {
            success: false,
            message: crate::i18n::tr_msg(&message),
        },
    }
}

pub fn get_tz_status() -> TzStatusDto {
    let (locked, system, differs) = crate::locked_tz::tz_status_parts();
    TzStatusDto {
        locked,
        system,
        differs,
    }
}

#[flutter_rust_bridge::frb(sync)]
pub fn format_locked_ts(utc_secs: i64, fmt: String) -> String {
    crate::locked_tz::format_local(utc_secs, &fmt)
}

#[flutter_rust_bridge::frb(sync)]
pub fn locked_day_start_utc(utc_secs: i64) -> i64 {
    crate::locked_tz::day_bounds(utc_secs).0
}

#[cfg(test)]
mod tz_lock_e4_api_tests {
    use super::*;

    #[test]
    fn tz_lock_e4_4_and_5_set_locked_tz_validation_ab_and_day_change() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::init_db(":memory:").unwrap();
        db::set_config(crate::locked_tz::CONFIG_KEY, "America/Sao_Paulo").unwrap();
        crate::locked_tz::set_cache_for_test(
            jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap(),
        );
        db::set_config(crate::locked_tz::NOTICE_PENDING_KEY, "America/Sao_Paulo|Europe/Lisbon")
            .unwrap();

        // (5) Invalid IANA name -> refused
        let invalid = set_locked_tz("Not/A_Timezone".to_string());
        assert!(!invalid.success);
        assert_eq!(
            db::get_config(crate::locked_tz::CONFIG_KEY).as_deref(),
            Some("America/Sao_Paulo")
        );

        // (4a) With Anti-Burla active -> refused and does not overwrite tz_locked
        engine::enable_anti_cheat("CHALLENGE", None).unwrap();
        let blocked = set_locked_tz("Europe/Lisbon".to_string());
        assert!(!blocked.success);
        assert!(
            blocked.message.contains("Anti-Burla") || blocked.message.contains("Anti-Bypass"),
            "unexpected message: {}",
            blocked.message
        );
        assert_eq!(
            db::get_config(crate::locked_tz::CONFIG_KEY).as_deref(),
            Some("America/Sao_Paulo")
        );

        // (4b) Disable AB -> succeeds, updates tz_locked, clears notice, and local day follows Lisbon
        engine::debug_disable_anti_cheat().unwrap();
        let ok = set_locked_tz("Europe/Lisbon".to_string());
        assert!(ok.success, "expected success, got: {}", ok.message);
        assert_eq!(
            db::get_config(crate::locked_tz::CONFIG_KEY).as_deref(),
            Some("Europe/Lisbon")
        );
        assert_eq!(
            db::get_config(crate::locked_tz::NOTICE_PENDING_KEY),
            None
        );

        // 2026-12-08 00:30 UTC == 2026-12-07 21:30 SP == 2026-12-08 00:30 Lisbon
        let utc = jiff::civil::date(2026, 12, 8)
            .at(0, 30, 0, 0)
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .unwrap()
            .timestamp()
            .as_second();
        assert_eq!(crate::locked_tz::local_date_str(utc), "2026-12-08");
        let status = get_tz_status();
        assert_eq!(status.locked, "Europe/Lisbon");
    }
}

#[cfg(test)]
mod tz_lock_e8_api_tests {
    use super::*;

    #[test]
    fn tz_lock_e8_format_locked_ts_formats_in_locked_tz_and_handles_edge_cases() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::init_db(":memory:").unwrap();

        // 2026-12-08 23:32:00 UTC -> 2026-12-08 20:32 America/Sao_Paulo, 2026-12-09 08:32 Asia/Tokyo
        let utc = 1796772720_i64;
        crate::locked_tz::set_cache_for_test(
            jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap(),
        );
        assert_eq!(format_locked_ts(utc, "%d/%m %H:%M".to_string()), "08/12 20:32");

        crate::locked_tz::set_cache_for_test(
            jiff::tz::TimeZone::get("Asia/Tokyo").unwrap(),
        );
        assert_eq!(format_locked_ts(utc, "%d/%m %H:%M".to_string()), "09/12 08:32");

        // utc 0 and negative do not panic
        let zero_res = format_locked_ts(0, "%d/%m %H:%M".to_string());
        assert!(!zero_res.is_empty());
        let neg_res = format_locked_ts(-1, "%d/%m %H:%M".to_string());
        assert!(!neg_res.is_empty());

        // empty fmt -> ""
        assert_eq!(format_locked_ts(utc, String::new()), "");
    }
}

#[cfg(test)]
mod tz_lock_e9b_api_tests {
    use super::*;

    #[test]
    fn tz_lock_e9b_locked_day_start_utc_uses_locked_tz_and_handles_edge_cases() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        db::init_db(":memory:").unwrap();

        // 2026-12-08 23:32:00 UTC -> 2026-12-08 20:32 BRT -> 2026-12-08 00:00 BRT = 1796698800
        let utc = 1796772720_i64;
        let sp_start = 1796698800_i64;
        crate::locked_tz::set_cache_for_test(
            jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap(),
        );
        assert_eq!(locked_day_start_utc(utc), sp_start);
        assert_eq!(locked_day_start_utc(sp_start), sp_start);
        assert_eq!(locked_day_start_utc(sp_start + 86399), sp_start);

        // Same UTC -> 2026-12-09 08:32 JST -> 2026-12-09 00:00 JST = 1796742000
        let tokyo_start = 1796742000_i64;
        crate::locked_tz::set_cache_for_test(
            jiff::tz::TimeZone::get("Asia/Tokyo").unwrap(),
        );
        assert_eq!(locked_day_start_utc(utc), tokyo_start);
        assert_eq!(locked_day_start_utc(tokyo_start), tokyo_start);
        assert_eq!(locked_day_start_utc(tokyo_start + 86399), tokyo_start);

        // utc 0 and negative do not panic and bound the timestamp
        let zero_start = locked_day_start_utc(0);
        assert!(zero_start <= 0 && 0 < zero_start + 86400);
        let neg_start = locked_day_start_utc(-1);
        assert!(neg_start <= -1 && -1 < neg_start + 86400);
        let neg_day_start = locked_day_start_utc(-86401);
        assert!(neg_day_start <= -86401 && -86401 < neg_day_start + 86400);
    }
}

#[cfg(test)]
mod g1_guard_sync_tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration, Instant};

    #[test]
    fn g1_tracking_ab_guard_sync_spawn_never_blocks_and_deduplicates() {
        static TEST_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
        fn slow_sync() -> bool {
            std::thread::sleep(Duration::from_millis(250));
            true
        }

        let start = Instant::now();
        assert!(maybe_spawn_windows_guard_ab_sync(&TEST_IN_FLIGHT, slow_sync));
        assert!(
            start.elapsed() < Duration::from_millis(50),
            "sync spawn must not block tracking loop: {:?}",
            start.elapsed()
        );
        assert!(
            !maybe_spawn_windows_guard_ab_sync(&TEST_IN_FLIGHT, slow_sync),
            "concurrent spawn must be skipped while one is in flight"
        );
        std::thread::sleep(Duration::from_millis(320));
        assert!(
            maybe_spawn_windows_guard_ab_sync(&TEST_IN_FLIGHT, slow_sync),
            "flag must reset after completion"
        );
        std::thread::sleep(Duration::from_millis(320));
    }
}
