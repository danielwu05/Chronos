use rusqlite::{Connection, Result};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::OnceLock;
use parking_lot::Mutex;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DbHealth {
    Missing,
    Ok,
    Corrupt(String),
}

impl DbHealth {
    pub fn as_api_string(&self) -> String {
        match self {
            DbHealth::Missing => "missing".to_string(),
            DbHealth::Ok => "ok".to_string(),
            DbHealth::Corrupt(reason) => format!("corrupt:{reason}"),
        }
    }
}

#[derive(Debug)]
pub enum DbInitError {
    Corrupt(String),
    Sqlite(rusqlite::Error),
    Io(std::io::Error),
    NoValidBackup(String),
    ProtectionActive(String),
}

impl std::fmt::Display for DbInitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DbInitError::Corrupt(reason) => write!(f, "Banco de dados corrompido: {reason}"),
            DbInitError::Sqlite(e) => write!(f, "Erro SQLite: {e}"),
            DbInitError::Io(e) => write!(f, "Erro de E/S no banco de dados: {e}"),
            DbInitError::NoValidBackup(reason) => write!(f, "{reason}"),
            DbInitError::ProtectionActive(reason) => write!(f, "{reason}"),
        }
    }
}

impl std::error::Error for DbInitError {}

impl From<rusqlite::Error> for DbInitError {
    fn from(e: rusqlite::Error) -> Self {
        DbInitError::Sqlite(e)
    }
}

impl From<std::io::Error> for DbInitError {
    fn from(e: std::io::Error) -> Self {
        DbInitError::Io(e)
    }
}

pub type DbResult<T> = std::result::Result<T, DbInitError>;

static DB_CONN: OnceLock<Mutex<Connection>> = OnceLock::new();
/// Caminho do banco aberto em `init_db`, lido sem pegar a trava da conexão (quem já segura a trava,
/// como a rodada da sincronização ao gravar um tamper, não pode pedi-la de novo: parking_lot não é
/// reentrante).
static DB_PATH: Mutex<Option<std::path::PathBuf>> = Mutex::new(None);
static LAST_DB_HEALTH: Mutex<DbHealth> = Mutex::new(DbHealth::Missing);
static STATE_REVISION: AtomicI64 = AtomicI64::new(1);

pub fn current_db_health() -> DbHealth {
    LAST_DB_HEALTH.lock().clone()
}

pub fn backup_paths_for(db_path: &std::path::Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let mut bak = db_path.as_os_str().to_os_string();
    bak.push(".bak");
    let mut bak1 = db_path.as_os_str().to_os_string();
    bak1.push(".bak.1");
    (std::path::PathBuf::from(bak), std::path::PathBuf::from(bak1))
}

fn wal_and_shm_paths(db_path: &std::path::Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let mut wal = db_path.as_os_str().to_os_string();
    wal.push("-wal");
    let mut shm = db_path.as_os_str().to_os_string();
    shm.push("-shm");
    (std::path::PathBuf::from(wal), std::path::PathBuf::from(shm))
}

fn run_quick_check(conn: &Connection) -> std::result::Result<(), String> {
    let mut stmt = conn
        .prepare("PRAGMA quick_check")
        .map_err(|e| format!("falha ao preparar quick_check: {e}"))?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(|e| format!("falha ao executar quick_check: {e}"))?;
    let mut results = Vec::new();
    for row in rows {
        match row {
            Ok(val) => results.push(val),
            Err(e) => return Err(format!("quick_check falhou: {e}")),
        }
    }
    if results.len() == 1 && results[0].eq_ignore_ascii_case("ok") {
        Ok(())
    } else if results.is_empty() {
        Err("quick_check não retornou resultado".to_string())
    } else {
        Err(format!("quick_check: {}", results.join("; ")))
    }
}

fn diagnose_wal_on_temp_copy(
    db_path: &std::path::Path,
    wal_path: &std::path::Path,
    shm_path: &std::path::Path,
) -> DbHealth {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let probe_dir = std::env::temp_dir().join(format!(
        "chronos_db_probe_{}_{}",
        std::process::id(),
        nanos
    ));
    if std::fs::create_dir_all(&probe_dir).is_err() {
        return DbHealth::Corrupt("não foi possível verificar WAL em diretório temporário".to_string());
    }
    let tmp_db = probe_dir.join("probe.db");
    let tmp_wal = probe_dir.join("probe.db-wal");
    let tmp_shm = probe_dir.join("probe.db-shm");

    let result = (|| -> DbHealth {
        if let Err(e) = std::fs::copy(db_path, &tmp_db) {
            return DbHealth::Corrupt(format!("erro ao copiar banco para verificação: {e}"));
        }
        if wal_path.exists() {
            if let Err(e) = std::fs::copy(wal_path, &tmp_wal) {
                return DbHealth::Corrupt(format!("erro ao copiar WAL para verificação: {e}"));
            }
        }
        if shm_path.exists() {
            let _ = std::fs::copy(shm_path, &tmp_shm);
        }
        let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
            | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
        match Connection::open_with_flags(&tmp_db, flags) {
            Ok(conn) => match run_quick_check(&conn) {
                Ok(()) => DbHealth::Ok,
                Err(reason) => DbHealth::Corrupt(reason),
            },
            Err(e) => DbHealth::Corrupt(format!("erro ao abrir banco: {e}")),
        }
    })();

    let _ = std::fs::remove_dir_all(&probe_dir);
    result
}

pub(crate) fn check_sqlite_header_and_size(
    db_path: &std::path::Path,
) -> std::result::Result<(bool, std::path::PathBuf, std::path::PathBuf), DbHealth> {
    use std::io::Read;

    let meta = match std::fs::metadata(db_path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(DbHealth::Missing),
        Err(e) => return Err(DbHealth::Corrupt(format!("erro ao acessar banco: {e}"))),
    };
    if !meta.is_file() {
        return Err(DbHealth::Corrupt("caminho do banco não é um arquivo".to_string()));
    }
    let file_len = meta.len();
    if file_len == 0 {
        return Err(DbHealth::Corrupt("arquivo vazio (0 bytes)".to_string()));
    }
    if file_len < 16 {
        return Err(DbHealth::Corrupt("cabeçalho não-SQLite (< 16 bytes)".to_string()));
    }

    let mut open_opts = std::fs::OpenOptions::new();
    open_opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 0x1;
        const FILE_SHARE_WRITE: u32 = 0x2;
        const FILE_SHARE_DELETE: u32 = 0x4;
        open_opts.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE);
    }
    let mut file = match open_opts.open(db_path) {
        Ok(f) => f,
        Err(e) => return Err(DbHealth::Corrupt(format!("erro ao abrir arquivo: {e}"))),
    };
    let mut magic = [0u8; 16];
    if let Err(e) = file.read_exact(&mut magic) {
        return Err(DbHealth::Corrupt(format!("erro ao ler cabeçalho: {e}")));
    }
    if &magic != b"SQLite format 3\0" {
        return Err(DbHealth::Corrupt("cabeçalho não-SQLite".to_string()));
    }
    if file_len < 100 {
        return Err(DbHealth::Corrupt("arquivo SQLite incompleto (< 100 bytes)".to_string()));
    }

    let mut rest_hdr = [0u8; 84];
    if let Err(e) = file.read_exact(&mut rest_hdr) {
        return Err(DbHealth::Corrupt(format!("erro ao ler cabeçalho SQLite: {e}")));
    }
    drop(file);

    let (wal_path, shm_path) = wal_and_shm_paths(db_path);
    let has_nonempty_wal = std::fs::metadata(&wal_path)
        .map(|m| m.is_file() && m.len() > 0)
        .unwrap_or(false);

    if !has_nonempty_wal {
        let raw_ps = u16::from_be_bytes([rest_hdr[0], rest_hdr[1]]) as u64;
        let page_size = if raw_ps == 1 { 65536 } else { raw_ps };
        let change_counter =
            u32::from_be_bytes([rest_hdr[8], rest_hdr[9], rest_hdr[10], rest_hdr[11]]);
        let page_count =
            u32::from_be_bytes([rest_hdr[12], rest_hdr[13], rest_hdr[14], rest_hdr[15]]) as u64;
        let version_valid_for =
            u32::from_be_bytes([rest_hdr[76], rest_hdr[77], rest_hdr[78], rest_hdr[79]]);
        if page_size >= 512 && page_count > 0 && change_counter == version_valid_for {
            if let Some(expected_len) = page_count.checked_mul(page_size) {
                if file_len < expected_len {
                    return Err(DbHealth::Corrupt(format!(
                        "arquivo truncado ({file_len} bytes < {expected_len} bytes esperados)"
                    )));
                }
            }
        }
    }

    Ok((has_nonempty_wal, wal_path, shm_path))
}

pub fn diagnose_db_file(db_path: &std::path::Path) -> DbHealth {
    let (has_nonempty_wal, wal_path, shm_path) = match check_sqlite_header_and_size(db_path) {
        Ok(v) => v,
        Err(health) => return health,
    };

    let ro_flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
        | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX;
    match Connection::open_with_flags(db_path, ro_flags) {
        Ok(conn) => match run_quick_check(&conn) {
            Ok(()) => DbHealth::Ok,
            Err(reason) => {
                if has_nonempty_wal {
                    diagnose_wal_on_temp_copy(db_path, &wal_path, &shm_path)
                } else {
                    DbHealth::Corrupt(reason)
                }
            }
        },
        Err(e) => {
            if has_nonempty_wal {
                diagnose_wal_on_temp_copy(db_path, &wal_path, &shm_path)
            } else {
                DbHealth::Corrupt(format!("erro ao abrir banco: {e}"))
            }
        }
    }
}

pub(crate) fn maybe_create_daily_backup_at(
    conn: &Connection,
    db_path: &std::path::Path,
    now_utc: i64,
) -> DbResult<bool> {
    let (_, _, today_str) = local_day_bounds_and_date(conn, now_utc);
    let (bak_path, bak1_path) = backup_paths_for(db_path);
    let last_date: Option<String> = conn
        .query_row(
            "SELECT value FROM app_config WHERE key = 'auto_backup_local_date'",
            [],
            |r| r.get(0),
        )
        .ok();

    if bak_path.exists() && last_date.as_deref() == Some(today_str.as_str()) {
        return Ok(false);
    }

    let mut tmp_os = db_path.as_os_str().to_os_string();
    tmp_os.push(".bak.tmp");
    let tmp_path = std::path::PathBuf::from(tmp_os);
    let _ = std::fs::remove_file(&tmp_path);

    let tmp_str = tmp_path.to_str().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "caminho de backup inválido",
        )
    })?;
    conn.execute("VACUUM INTO ?1", [tmp_str])?;

    if bak_path.exists() {
        let _ = std::fs::remove_file(&bak1_path);
        std::fs::rename(&bak_path, &bak1_path)?;
    }
    let _ = std::fs::remove_file(&bak_path);
    std::fs::rename(&tmp_path, &bak_path)?;

    conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('auto_backup_local_date', ?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
        rusqlite::params![today_str, now_utc],
    )?;
    Ok(true)
}

fn unique_corrupt_archive_path(db_path: &std::path::Path, stamp: &str) -> std::path::PathBuf {
    let mut base_os = db_path.as_os_str().to_os_string();
    base_os.push(format!(".corrupt-{stamp}"));
    let primary = std::path::PathBuf::from(&base_os);
    if !primary.exists() {
        return primary;
    }
    for idx in 1..1000 {
        let mut alt_os = db_path.as_os_str().to_os_string();
        alt_os.push(format!(".corrupt-{stamp}-{idx}"));
        let alt = std::path::PathBuf::from(alt_os);
        if !alt.exists() {
            return alt;
        }
    }
    primary
}

fn select_valid_backup_at(db_path: &std::path::Path) -> Option<std::path::PathBuf> {
    let (bak_path, bak1_path) = backup_paths_for(db_path);
    if matches!(diagnose_db_file(&bak_path), DbHealth::Ok) {
        Some(bak_path)
    } else if matches!(diagnose_db_file(&bak1_path), DbHealth::Ok) {
        Some(bak1_path)
    } else {
        None
    }
}

fn current_db_path() -> std::path::PathBuf {
    DB_PATH.lock().clone().unwrap_or_else(|| {
        let db_name = if crate::profile::is_dev() {
            "chronos-dev.db"
        } else {
            "chronos.db"
        };
        crate::profile::data_dir().join(db_name)
    })
}

#[cfg(test)]
static TEST_HELD_PATH: Mutex<Option<std::path::PathBuf>> = Mutex::new(None);

#[cfg(test)]
pub(crate) fn set_test_held_path(path: Option<std::path::PathBuf>) {
    *TEST_HELD_PATH.lock() = path;
}

fn rename_fs_entry(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    #[cfg(test)]
    if let Some(held) = TEST_HELD_PATH.lock().as_ref() {
        if held == src {
            return Err(std::io::Error::from_raw_os_error(32));
        }
    }
    std::fs::rename(src, dst)
}

fn is_sharing_violation_error(err: &std::io::Error) -> bool {
    #[cfg(any(target_os = "windows", test))]
    {
        err.raw_os_error() == Some(32)
    }
    #[cfg(all(not(target_os = "windows"), not(test)))]
    {
        let _ = err;
        false
    }
}

fn retry_on_sharing_violation<T, F>(
    max_wait: std::time::Duration,
    mut op: F,
) -> std::io::Result<T>
where
    F: FnMut() -> std::io::Result<T>,
{
    let start = std::time::Instant::now();
    let mut delay = std::time::Duration::from_millis(50);
    let max_delay = std::time::Duration::from_millis(800);
    loop {
        match op() {
            Ok(v) => return Ok(v),
            Err(err) if is_sharing_violation_error(&err) => {
                let elapsed = start.elapsed();
                if elapsed >= max_wait {
                    return Err(err);
                }
                let sleep_for = delay.min(max_wait.saturating_sub(elapsed));
                if sleep_for.is_zero() {
                    return Err(err);
                }
                std::thread::sleep(sleep_for);
                delay = (delay * 2).min(max_delay);
            }
            Err(err) => return Err(err),
        }
    }
}

fn rename_fs_entry_with_retry(
    src: &std::path::Path,
    dst: &std::path::Path,
    max_wait: std::time::Duration,
) -> std::io::Result<()> {
    retry_on_sharing_violation(max_wait, || rename_fs_entry(src, dst))
}

fn archive_corrupt_db_files_with_retry_budget(
    db_path: &std::path::Path,
    retry_max_wait: std::time::Duration,
) -> DbResult<std::path::PathBuf> {
    if let Some(existing) = DB_CONN.get() {
        if let Ok(mem) = Connection::open_in_memory() {
            *existing.lock() = mem;
        }
    }

    let stamp = format_local_backup_stamp(crate::trusted_time::now_secs());
    let corrupt_dest = unique_corrupt_archive_path(db_path, &stamp);
    let (wal_path, shm_path) = wal_and_shm_paths(db_path);

    if db_path.exists() {
        rename_fs_entry_with_retry(db_path, &corrupt_dest, retry_max_wait)?;
    }
    if wal_path.exists() {
        let mut wal_dest = corrupt_dest.as_os_str().to_os_string();
        wal_dest.push("-wal");
        let _ = rename_fs_entry_with_retry(
            &wal_path,
            &std::path::PathBuf::from(wal_dest),
            retry_max_wait,
        );
    }
    if shm_path.exists() {
        let mut shm_dest = corrupt_dest.as_os_str().to_os_string();
        shm_dest.push("-shm");
        let _ = rename_fs_entry_with_retry(
            &shm_path,
            &std::path::PathBuf::from(shm_dest),
            retry_max_wait,
        );
    }
    Ok(corrupt_dest)
}

fn archive_corrupt_db_files(db_path: &std::path::Path) -> DbResult<std::path::PathBuf> {
    archive_corrupt_db_files_with_retry_budget(db_path, std::time::Duration::from_millis(3000))
}

pub fn database_backup_info_at(db_path: &std::path::Path) -> Option<String> {
    let chosen = select_valid_backup_at(db_path)?;
    let modified_secs = std::fs::metadata(&chosen)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or_else(crate::trusted_time::now_secs);
    let date_str = format_local_datetime_hm(modified_secs);
    let file_name = chosen
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if file_name.is_empty() {
        Some(date_str)
    } else {
        Some(format!("{date_str} ({file_name})"))
    }
}

pub fn database_backup_info() -> Option<String> {
    database_backup_info_at(&current_db_path())
}

pub fn start_fresh_database_at_with_protection(
    db_path: &std::path::Path,
    protection_state: &str,
) -> DbResult<String> {
    let normalized = crate::normalize_protection_state(protection_state);
    match normalized.as_str() {
        "none" => {}
        s if s.starts_with("ab:") => {
            return Err(DbInitError::ProtectionActive(
                "Não é possível começar do zero enquanto o Anti-Burla estiver ativo.".to_string(),
            ));
        }
        "parental" => {
            return Err(DbInitError::ProtectionActive(
                "Não é possível começar do zero no modo parental. Peça ao responsável.".to_string(),
            ));
        }
        _ => {
            return Err(DbInitError::ProtectionActive(
                "Não é possível começar do zero: não foi possível confirmar que a proteção está desligada.".to_string(),
            ));
        }
    }
    let corrupt_dest = archive_corrupt_db_files(db_path)?;
    let db_path_str = db_path.to_str().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "caminho do banco inválido",
        )
    })?;
    init_db(db_path_str)?;
    Ok(corrupt_dest.to_string_lossy().into_owned())
}

pub fn start_fresh_database_at(db_path: &std::path::Path) -> DbResult<String> {
    let protection_state = crate::protection_state_outside_db();
    start_fresh_database_at_with_protection(db_path, &protection_state)
}

pub fn start_fresh_database() -> DbResult<String> {
    start_fresh_database_at(&current_db_path())
}

pub fn restore_database_from_backup_at_with_retry_budget(
    db_path: &std::path::Path,
    retry_max_wait: std::time::Duration,
) -> DbResult<()> {
    let chosen = select_valid_backup_at(db_path).ok_or_else(|| {
        DbInitError::NoValidBackup(
            "Nenhum backup automático válido encontrado (.bak ou .bak.1).".to_string(),
        )
    })?;

    archive_corrupt_db_files_with_retry_budget(db_path, retry_max_wait)?;

    let mut tmp_os = db_path.as_os_str().to_os_string();
    tmp_os.push(".restore.tmp");
    let tmp_restore = std::path::PathBuf::from(tmp_os);
    let _ = retry_on_sharing_violation(retry_max_wait, || match std::fs::remove_file(&tmp_restore) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    });
    retry_on_sharing_violation(retry_max_wait, || {
        std::fs::copy(&chosen, &tmp_restore).map(|_| ())
    })?;
    if let Err(e) = rename_fs_entry_with_retry(&tmp_restore, db_path, retry_max_wait) {
        let _ = std::fs::remove_file(&tmp_restore);
        return Err(e.into());
    }

    let db_path_str = db_path.to_str().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "caminho do banco inválido",
        )
    })?;
    init_db(db_path_str)
}

pub fn restore_database_from_backup_at(db_path: &std::path::Path) -> DbResult<()> {
    restore_database_from_backup_at_with_retry_budget(
        db_path,
        std::time::Duration::from_millis(3000),
    )
}

pub fn restore_database_from_backup() -> DbResult<()> {
    restore_database_from_backup_at(&current_db_path())
}

pub struct DatabaseStats {
    pub total_rules: i64,
    pub total_intervals: i64,
    pub total_quarantine_items: i64,
    pub emergency_tokens: i64,
}

#[derive(Clone, Debug)]
pub struct OnboardingState {
    pub is_onboarded: bool,
    pub app_mode: String,       // "SELF_CONTROL" ou "PARENTAL"
    pub device_role: String,    // "NONE", "PARENT" ou "CHILD"
    pub device_id: String,
    pub pairing_code: String,
    pub is_paired: bool,
    pub pairing_payload_qr: String,
}

pub fn init_db(db_path: &str) -> DbResult<()> {
    let is_file_db = !db_path.is_empty() && db_path != ":memory:";
    let path = std::path::Path::new(db_path);
    let health = if is_file_db {
        diagnose_db_file(path)
    } else {
        DbHealth::Missing
    };
    *LAST_DB_HEALTH.lock() = health.clone();
    *DB_PATH.lock() = is_file_db.then(|| path.to_path_buf());

    if let DbHealth::Corrupt(reason) = health {
        return Err(DbInitError::Corrupt(reason));
    }
    crate::reset_db_corrupt_tamper_logged();
    crate::rules_snapshot::clear_loaded_rules_snapshot();
    crate::locked_tz::invalidate_cache();
    crate::engine::reset_disk_full_episode_state();

    let conn = Connection::open(db_path)?;
    init_schema_on_conn(&conn)?;
    crate::locked_tz::warm_cache_from_conn(&conn);

    *DB_PATH.lock() = is_file_db.then(|| path.to_path_buf());
    if let Some(existing) = DB_CONN.get() {
        *existing.lock() = conn;
    } else {
        let _ = DB_CONN.set(Mutex::new(conn));
    }
    init_default_config()?;
    {
        let now = crate::trusted_time::now_secs();
        let conn = get_conn().lock();
        let local_id = crate::sync::merge::local_device_id_from_conn(&conn);
        let _ = crate::sync::merge::migrate_today_local_device_intervals(&conn, &local_id, now);
        let _ = ensure_monthly_token_reset_on_conn(&conn, now);
        if is_file_db && matches!(health, DbHealth::Ok) {
            if let Err(e) = maybe_create_daily_backup_at(&conn, path, now) {
                eprintln!("[db] aviso ao criar backup automático diário: {e}");
            }
        }
        #[cfg(target_os = "android")]
        let android_snap = is_file_db.then(|| crate::rules_snapshot::snapshot_from_conn_at(&conn, now));
        #[cfg(target_os = "android")]
        {
            drop(conn);
            if let Some(snap) = android_snap {
                crate::api::android::sync_android_rules_snapshot_from_snapshot(&snap);
            }
        }
    }
    if is_file_db {
        if let Err(e) = crate::engine::ensure_reserve_file_for(path) {
            eprintln!("[db] aviso ao garantir arquivo de reserva: {e}");
        }
    }
    Ok(())
}

/// Initializes all Chronos SQLite tables and migrations on an arbitrary connection
/// (used by `init_db` and isolated tests without touching `DB_CONN`).
pub(crate) fn init_schema_on_conn(conn: &Connection) -> Result<()> {
    crate::locked_tz::register_sqlite_functions(conn)?;
    // Evita esperas bloqueantes indefinidas em transações concorrentes. CA-15: 5 s cobre um lote
    // remoto grande (BEGIN IMMEDIATE em `sync::merge`) sem perder a gravação de uso local.
    let _ = conn.busy_timeout(std::time::Duration::from_millis(5000));

    // Otimizações para gravação concorrente e integridade
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;"
    )?;

    // Tabelas fundamentais
    conn.execute_batch(
        "
        -- Configurações de onboarding, identidade e pareamento
        CREATE TABLE IF NOT EXISTS app_config (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL,
            updated_at_utc INTEGER NOT NULL
        );

        -- Regras e cotas de entidades universais
        CREATE TABLE IF NOT EXISTS rules (
            entity_id TEXT PRIMARY KEY,
            display_name TEXT NOT NULL,
            daily_quota_seconds INTEGER NOT NULL,
            is_blocked_completely INTEGER NOT NULL DEFAULT 0,
            mode TEXT NOT NULL, -- 'PARENTAL' ou 'SELF_CONTROL'
            ratchet_locked_until_utc INTEGER,
            updated_at_utc INTEGER NOT NULL,
            target_type TEXT NOT NULL DEFAULT 'APP', -- 'APP', 'SITE', 'KEYWORD'
            pattern TEXT,
            reason TEXT,
            icon TEXT,
            breath_seconds INTEGER NOT NULL DEFAULT 0,
            created_at_utc INTEGER NOT NULL DEFAULT 0,
            device_scope_json TEXT
        );

        -- Intervalos consumidos (Modelo União de Intervalos / Deltas)
        CREATE TABLE IF NOT EXISTS usage_intervals (
            interval_id TEXT PRIMARY KEY,
            entity_id TEXT NOT NULL,
            device_id TEXT NOT NULL,
            started_at_utc INTEGER NOT NULL,
            ended_at_utc INTEGER NOT NULL,
            synced INTEGER NOT NULL DEFAULT 0,
            FOREIGN KEY (entity_id) REFERENCES rules (entity_id)
        );

        -- Fila de quarentena / solicitações de instalação
        CREATE TABLE IF NOT EXISTS install_quarantine (
            request_id TEXT PRIMARY KEY,
            app_identifier TEXT NOT NULL,
            display_name TEXT NOT NULL,
            platform TEXT NOT NULL,
            status TEXT NOT NULL, -- 'QUARANTINED', 'PENDING', 'APPROVED', 'REJECTED'
            requested_at_utc INTEGER NOT NULL
        );

        -- Tokens de emergência (Modo Pessoal)
        CREATE TABLE IF NOT EXISTS emergency_tokens (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            remaining_tokens INTEGER NOT NULL DEFAULT 2,
            leisure_locked_until_utc INTEGER NOT NULL DEFAULT 0,
            last_reset_month INTEGER NOT NULL
        );

        -- Garante a linha única de tokens
        INSERT OR IGNORE INTO emergency_tokens (id, remaining_tokens, leisure_locked_until_utc, last_reset_month)
        VALUES (1, 2, 0, 0);

        -- Grupos de Lista Branca (Whitelist)
        CREATE TABLE IF NOT EXISTS whitelist_groups (
            group_id TEXT PRIMARY KEY,
            display_name TEXT NOT NULL,
            items TEXT NOT NULL,
            created_at_utc INTEGER NOT NULL
        );

        -- Catálogo de Tags da Steam API (EN / PT-BR)
        CREATE TABLE IF NOT EXISTS steam_tag_catalog (
            language TEXT NOT NULL,
            tag_id INTEGER NOT NULL,
            name TEXT NOT NULL,
            updated_at_utc INTEGER NOT NULL,
            PRIMARY KEY (language, tag_id)
        );

        -- Cache local de metadados de jogos resolvidos pela Steam API
        CREATE TABLE IF NOT EXISTS game_metadata_cache (
            cache_key TEXT PRIMARY KEY,
            app_id INTEGER,
            title TEXT NOT NULL,
            tags_json TEXT NOT NULL,
            genres_json TEXT NOT NULL,
            categories_json TEXT NOT NULL,
            source TEXT NOT NULL,
            updated_at_utc INTEGER NOT NULL
        );

        -- Cache de classificação de vídeos do YouTube (categoria/canal/tipos Chronos)
        CREATE TABLE IF NOT EXISTS yt_video_meta (
            video_id TEXT PRIMARY KEY,
            category TEXT NOT NULL,
            channel_id TEXT NOT NULL,
            channel TEXT NOT NULL,
            keywords_json TEXT NOT NULL,
            fetched_at_utc INTEGER NOT NULL
        );

        -- Cache de playlists do YouTube (podcast ou não)
        CREATE TABLE IF NOT EXISTS yt_playlist_meta (
            list_id TEXT PRIMARY KEY,
            is_podcast INTEGER NOT NULL,
            fetched_at_utc INTEGER NOT NULL
        );

        -- Tempo de YouTube isento pela whitelist de tipos (não desconta das regras)
        CREATE TABLE IF NOT EXISTS yt_exempt_intervals (
            interval_id TEXT PRIMARY KEY,
            yt_type TEXT NOT NULL,
            started_at_utc INTEGER NOT NULL,
            ended_at_utc INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_yt_exempt_type_time ON yt_exempt_intervals (yt_type, started_at_utc);

        -- Lixeira temporária para desfazer exclusão de regras e grupos da lista branca
        CREATE TABLE IF NOT EXISTS deleted_trash (
            kind TEXT NOT NULL,
            id TEXT NOT NULL,
            payload_json TEXT NOT NULL,
            deleted_at_utc INTEGER NOT NULL,
            PRIMARY KEY (kind, id)
        );

        -- Tentativas de abertura e desistências (item 2: contador de tentativas)
        CREATE TABLE IF NOT EXISTS open_attempts (
            id TEXT PRIMARY KEY,
            entity TEXT NOT NULL,
            rule_id TEXT NOT NULL,
            kind TEXT NOT NULL,
            ts_utc INTEGER NOT NULL,
            device_id TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_open_attempts_ts ON open_attempts (ts_utc);
        CREATE INDEX IF NOT EXISTS idx_open_attempts_entity_ts ON open_attempts (entity, ts_utc);
        CREATE INDEX IF NOT EXISTS idx_open_attempts_rule_ts ON open_attempts (rule_id, ts_utc);

        -- Janela de graça de 10 min após concluir o respiro (item 1)
        CREATE TABLE IF NOT EXISTS breath_grace (
            entity_id TEXT PRIMARY KEY,
            granted_until_utc INTEGER NOT NULL
        );

        -- Registro do início do respiro para validar tempo mínimo em complete_breath
        CREATE TABLE IF NOT EXISTS breath_starts (
            entity_id TEXT PRIMARY KEY,
            started_at_utc INTEGER NOT NULL
        );
        "
    )?;

    // Migração de schema se tabela rules já existia sem target_type, pattern, weekend_quota_seconds, schedule_json
    let _ = conn.execute("ALTER TABLE rules ADD COLUMN target_type TEXT NOT NULL DEFAULT 'APP'", []);
    let _ = conn.execute("ALTER TABLE rules ADD COLUMN pattern TEXT", []);
    let _ = conn.execute("ALTER TABLE rules ADD COLUMN weekend_quota_seconds INTEGER", []);
    let _ = conn.execute("ALTER TABLE rules ADD COLUMN schedule_json TEXT", []);
    let _ = conn.execute("ALTER TABLE rules ADD COLUMN reason TEXT", []);
    let _ = conn.execute("ALTER TABLE rules ADD COLUMN icon TEXT", []);
    let _ = conn.execute("ALTER TABLE rules ADD COLUMN breath_seconds INTEGER NOT NULL DEFAULT 0", []);
    let _ = conn.execute("ALTER TABLE rules ADD COLUMN created_at_utc INTEGER NOT NULL DEFAULT 0", []);
    let _ = conn.execute("ALTER TABLE rules ADD COLUMN device_scope_json TEXT", []);
    let _ = conn.execute("ALTER TABLE yt_video_meta ADD COLUMN title TEXT NOT NULL DEFAULT ''", []);

    // Preenche created_at_utc automaticamente ao inserir uma regra nova sem esse campo
    // (ex.: save_rule em engine.rs), preservando regras antigas (0) e atualizacoes.
    conn.execute_batch(
        "CREATE TRIGGER IF NOT EXISTS trg_rules_created_at
         AFTER INSERT ON rules
         FOR EACH ROW
         WHEN NEW.created_at_utc <= 0
         BEGIN
             UPDATE rules
             SET created_at_utc = CASE
                 WHEN NEW.updated_at_utc > 0 THEN NEW.updated_at_utc
                 ELSE CAST(strftime('%s', 'now') AS INTEGER)
             END
             WHERE entity_id = NEW.entity_id;
         END;",
    )?;

    // Remove presets antigos inseridos automaticamente em versões anteriores
    let _ = conn.execute(
        "DELETE FROM usage_intervals WHERE entity_id IN ('youtube', 'discord', 'steam', 'twitter', 'reddit', 'group_youtube__v_deos___shorts_', 'group_redes_sociais__instagram_x_tiktok_', 'group_steam___jogos', 'group_discord___mensageiros')",
        [],
    );
    let _ = conn.execute(
        "DELETE FROM rules WHERE entity_id IN ('youtube', 'discord', 'steam', 'twitter', 'reddit') OR display_name IN ('YouTube (Vídeos & Shorts)', 'Redes Sociais (Instagram/X/TikTok)', 'Steam & Jogos', 'Discord / Mensageiros')",
        [],
    );

    migrate_sync_tables(conn)?;
    Ok(())
}

/// Migra as tabelas de sincronização entre dispositivos (aparelhos pareados e diários local/remoto).
pub(crate) fn migrate_sync_tables(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS deleted_trash (
            kind TEXT NOT NULL,
            id TEXT NOT NULL,
            payload_json TEXT NOT NULL,
            deleted_at_utc INTEGER NOT NULL,
            PRIMARY KEY (kind, id)
        );

        CREATE TABLE IF NOT EXISTS paired_devices (
            device_id TEXT PRIMARY KEY,
            display_name TEXT NOT NULL DEFAULT '',
            role TEXT NOT NULL DEFAULT 'PEER',
            ed25519_public BLOB NOT NULL,
            x25519_public BLOB NOT NULL,
            paired_at_utc INTEGER NOT NULL,
            last_seen_utc INTEGER NOT NULL DEFAULT 0,
            last_seq_applied INTEGER NOT NULL DEFAULT 0,
            last_hash_applied BLOB,
            revoked INTEGER NOT NULL DEFAULT 0
        );

        CREATE TABLE IF NOT EXISTS sync_journal_local (
            seq INTEGER PRIMARY KEY,
            prev_hash BLOB NOT NULL,
            entry_hash BLOB NOT NULL,
            payload_type TEXT NOT NULL,
            payload_json TEXT NOT NULL,
            created_at_utc INTEGER NOT NULL,
            anti_cheat_active INTEGER NOT NULL,
            sig BLOB NOT NULL,
            batch_uploaded INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS idx_sync_local_created ON sync_journal_local (created_at_utc);
        CREATE INDEX IF NOT EXISTS idx_sync_local_type_time ON sync_journal_local (payload_type, created_at_utc);

        CREATE TABLE IF NOT EXISTS sync_journal_remote (
            device_id TEXT NOT NULL,
            seq INTEGER NOT NULL,
            prev_hash BLOB NOT NULL,
            entry_hash BLOB NOT NULL,
            payload_type TEXT NOT NULL,
            payload_json TEXT NOT NULL,
            created_at_utc INTEGER NOT NULL,
            anti_cheat_active INTEGER NOT NULL,
            sig BLOB NOT NULL,
            received_at_utc INTEGER NOT NULL,
            applied INTEGER NOT NULL DEFAULT 0,
            rejected_reason TEXT,
            PRIMARY KEY (device_id, seq)
        );
        CREATE INDEX IF NOT EXISTS idx_sync_remote_device_seq ON sync_journal_remote (device_id, seq);
        CREATE INDEX IF NOT EXISTS idx_sync_remote_type_time ON sync_journal_remote (payload_type, created_at_utc);

        CREATE TABLE IF NOT EXISTS sync_outbox_intervals (
            interval_id TEXT PRIMARY KEY,
            last_exported_ended_at_utc INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS sync_outbox_attempts (
            attempt_id TEXT PRIMARY KEY
        );

        CREATE TABLE IF NOT EXISTS sync_outbox_rules (
            entity_id TEXT PRIMARY KEY,
            snapshot_hash BLOB NOT NULL,
            deleted INTEGER NOT NULL DEFAULT 0
        );

        CREATE TABLE IF NOT EXISTS sync_remote_rules (
            source_device_id TEXT NOT NULL,
            entity_id TEXT NOT NULL,
            rule_json TEXT NOT NULL,
            updated_at_utc INTEGER NOT NULL,
            deleted INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (source_device_id, entity_id)
        );

        CREATE TABLE IF NOT EXISTS sync_rule_scope_writers (
            entity_id TEXT NOT NULL,
            scoped_device_id TEXT NOT NULL,
            writer_device_id TEXT NOT NULL,
            writer_seq INTEGER NOT NULL,
            PRIMARY KEY (entity_id, scoped_device_id)
        );

        CREATE TABLE IF NOT EXISTS sync_rule_scope_seen (
            entity_id TEXT NOT NULL,
            seen_device_id TEXT NOT NULL,
            max_seq INTEGER NOT NULL,
            PRIMARY KEY (entity_id, seen_device_id)
        );
        ",
    )?;
    let _ = conn.execute(
        "ALTER TABLE sync_journal_remote ADD COLUMN rejected_reason TEXT",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE paired_devices ADD COLUMN peer_addr TEXT",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE paired_devices ADD COLUMN platform TEXT NOT NULL DEFAULT ''",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE paired_devices ADD COLUMN last_sync_status TEXT NOT NULL DEFAULT ''",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE paired_devices ADD COLUMN last_error TEXT",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE paired_devices ADD COLUMN guardian_password_hash TEXT",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE paired_devices ADD COLUMN installed_apps_json TEXT",
        [],
    );
    // MULTI: tipo do aparelho (desktop|laptop|phone|tablet) vindo do registro na nuvem.
    let _ = conn.execute(
        "ALTER TABLE paired_devices ADD COLUMN device_kind TEXT NOT NULL DEFAULT ''",
        [],
    );
    // MULTI-8: instante do último rótulo (nome/tipo) aplicado a este par.
    let _ = conn.execute(
        "ALTER TABLE paired_devices ADD COLUMN label_at_utc INTEGER NOT NULL DEFAULT 0",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE rules ADD COLUMN guardian_managed INTEGER NOT NULL DEFAULT 0",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE rules ADD COLUMN origin_device_id TEXT",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE rules ADD COLUMN device_scope_json TEXT",
        [],
    );
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_sync_remote_pending
         ON sync_journal_remote (applied, payload_type) WHERE applied = 0",
        [],
    )?;
    let _ = crate::sync::merge::migrate_rule_device_scopes(conn);
    // MULTI M3-1: pessoas da família.
    crate::sync::people::ensure_schema(conn)?;
    crate::sync::invite::ensure_schema(conn)?;
    Ok(())
}

#[cfg(test)]
static FORCE_DB_ABSENT_FOR_TEST: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
pub(crate) struct DbAbsentGuard;

#[cfg(test)]
impl DbAbsentGuard {
    pub(crate) fn new() -> Self {
        FORCE_DB_ABSENT_FOR_TEST.store(true, Ordering::SeqCst);
        Self
    }
}

#[cfg(test)]
impl Drop for DbAbsentGuard {
    fn drop(&mut self) {
        FORCE_DB_ABSENT_FOR_TEST.store(false, Ordering::SeqCst);
    }
}

pub fn get_conn() -> &'static Mutex<Connection> {
    #[cfg(test)]
    if FORCE_DB_ABSENT_FOR_TEST.load(Ordering::SeqCst) {
        panic!("Banco de dados não foi inicializado!");
    }
    DB_CONN.get().expect("Banco de dados não foi inicializado!")
}

/// Caminho do banco (sem a trava da conexão). `None` antes do `init_db` ou com banco em memória.
pub fn db_file_path() -> Option<std::path::PathBuf> {
    DB_PATH.lock().clone()
}

pub fn try_get_conn() -> Option<&'static Mutex<Connection>> {
    #[cfg(test)]
    if FORCE_DB_ABSENT_FOR_TEST.load(Ordering::SeqCst) {
        return None;
    }
    DB_CONN.get()
}

/// Gera um identificador de aparelho aleatório com 32 bits (`DEV-XXXXXXXX`).
/// Ids antigos (`DEV-XXXX`) continuam válidos e não são migrados.
pub fn generate_device_id() -> String {
    let mut buf = [0u8; 4];
    if getrandom::getrandom(&mut buf).is_ok() {
        return format!("DEV-{:08X}", u32::from_be_bytes(buf));
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("DEV-{:08X}", (nanos as u32) ^ 0xCAFE_BABE)
}

fn init_default_config() -> Result<()> {
    let conn = get_conn().lock();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;

    let dev_id = generate_device_id();
    let pair_code = format!("CHR-{:04}", (now % 9000) + 1000);

    conn.execute(
        "INSERT OR IGNORE INTO app_config (key, value, updated_at_utc) VALUES ('is_onboarded', 'false', ?1)",
        [now],
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO app_config (key, value, updated_at_utc) VALUES ('app_mode', 'SELF_CONTROL', ?1)",
        [now],
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO app_config (key, value, updated_at_utc) VALUES ('device_role', 'NONE', ?1)",
        [now],
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO app_config (key, value, updated_at_utc) VALUES ('device_id', ?1, ?2)",
        (&dev_id, now),
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO app_config (key, value, updated_at_utc) VALUES ('pairing_code', ?1, ?2)",
        (&pair_code, now),
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO app_config (key, value, updated_at_utc) VALUES ('is_paired', 'false', ?1)",
        [now],
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO app_config (key, value, updated_at_utc) VALUES ('primary_language', 'en-US', ?1)",
        [now],
    )?;

    Ok(())
}

/// App language: `en-US` (default), `pt-BR`, `zh-Hans` (Simplified) or `zh-Hant` (Traditional).
pub fn normalize_primary_language(raw: &str) -> &'static str {
    let lower = raw.trim().to_ascii_lowercase().replace('_', "-");
    if lower.starts_with("pt") {
        "pt-BR"
    } else if lower.starts_with("zh") {
        if lower.contains("hant") || lower.contains("-tw") || lower.contains("-hk") || lower.contains("-mo") {
            "zh-Hant"
        } else {
            "zh-Hans"
        }
    } else {
        "en-US"
    }
}

fn primary_language_or_default(conn_available: bool, raw: Option<String>) -> String {
    if !conn_available {
        return "en-US".to_string();
    }
    let raw = raw.unwrap_or_else(|| "en-US".to_string());
    normalize_primary_language(&raw).to_string()
}

pub fn get_primary_language() -> String {
    let conn_available = try_get_conn().is_some();
    let raw = if conn_available {
        get_config("primary_language")
    } else {
        None
    };
    primary_language_or_default(conn_available, raw)
}

pub fn set_primary_language(lang: &str) -> Result<String> {
    let canonical = normalize_primary_language(lang).to_string();
    set_config("primary_language", &canonical)?;
    bump_state_revision();
    Ok(canonical)
}

/// Retorna o par `(language, country_code)` aceito pelos endpoints da Steam Web/Store API
/// de acordo com o idioma principal do aplicativo (`pt-BR` -> `("brazilian", "BR")`, `en-US` -> `("english", "US")`).
pub fn get_steam_language_and_country() -> (&'static str, &'static str) {
    // The Steam tag catalog is bilingual (English/Portuguese): Chinese uses English tags.
    if get_primary_language() == "pt-BR" {
        ("brazilian", "BR")
    } else {
        ("english", "US")
    }
}

/// Incrementa revisão monotônica em memória e SQLite para propagação imediata via SSE/watchdog.
pub fn bump_state_revision() -> i64 {
    let local_next = STATE_REVISION.fetch_add(1, Ordering::SeqCst) + 1;
    let Some(conn_mutex) = try_get_conn() else {
        return local_next;
    };
    let conn = conn_mutex.lock();
    let db_curr: i64 = conn
        .query_row(
            "SELECT CAST(value AS INTEGER) FROM app_config WHERE key = 'state_revision'",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let next = local_next.max(db_curr + 1);
    STATE_REVISION.store(next, Ordering::SeqCst);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let _ = conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('state_revision', ?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
        (next.to_string(), now),
    );
    #[cfg(target_os = "android")]
    let android_snap = db_file_path()
        .is_some()
        .then(|| crate::rules_snapshot::snapshot_from_conn_at(&conn, crate::trusted_time::now_secs()));
    drop(conn);
    #[cfg(target_os = "android")]
    if let Some(snap) = android_snap {
        crate::api::android::sync_android_rules_snapshot_from_snapshot(&snap);
    }
    next
}

pub fn get_state_revision() -> i64 {
    let local = STATE_REVISION.load(Ordering::SeqCst);
    let Some(conn_mutex) = try_get_conn() else {
        return local;
    };
    let conn = conn_mutex.lock();
    let db_curr: i64 = conn
        .query_row(
            "SELECT CAST(value AS INTEGER) FROM app_config WHERE key = 'state_revision'",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);
    let data_ver: i64 = conn
        .query_row("PRAGMA data_version", [], |r| r.get(0))
        .unwrap_or(0);
    db_curr.max(local).saturating_add(data_ver)
}

pub fn get_config_on_conn(conn: &rusqlite::Connection, key: &str) -> Option<String> {
    conn.query_row(
        "SELECT value FROM app_config WHERE key = ?1",
        [key],
        |r| r.get(0),
    )
    .ok()
}

pub fn get_config(key: &str) -> Option<String> {
    let conn = try_get_conn()?.lock();
    get_config_on_conn(&conn, key)
}

#[cfg(target_os = "android")]
fn is_snapshot_config_key(key: &str) -> bool {
    matches!(
        key,
        "app_mode"
            | "adult_filter"
            | "anti_cheat_mode"
            | "anti_cheat_nuke_until_utc"
            | "anti_cheat_current_text"
            | "custom_holidays"
            | "holiday_quotas"
            | "penalty_until"
            | "emergency_lock_start_utc"
    )
}

pub fn set_config_on_conn(conn: &rusqlite::Connection, key: &str, value: &str) -> Result<()> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;

    conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
        (key, value, now),
    )?;
    if key == crate::locked_tz::CONFIG_KEY {
        crate::locked_tz::refresh_cache_from_str(value);
    }
    Ok(())
}

pub fn set_config(key: &str, value: &str) -> Result<()> {
    let conn = get_conn().lock();
    let prev_device_id = if key == "device_id" {
        Some(crate::sync::merge::local_device_id_from_conn(&conn))
    } else {
        None
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;

    set_config_on_conn(&conn, key, value)?;
    if let Some(prev) = prev_device_id {
        let _ = crate::sync::merge::rewrite_rules_device_scope_id(&conn, &prev, value);
        let _ = crate::sync::merge::migrate_today_local_device_intervals(&conn, value, now);
    }
    #[cfg(target_os = "android")]
    let android_snap = (is_snapshot_config_key(key) && db_file_path().is_some())
        .then(|| crate::rules_snapshot::snapshot_from_conn_at(&conn, crate::trusted_time::now_secs()));
    drop(conn);
    #[cfg(target_os = "android")]
    if let Some(snap) = android_snap {
        crate::api::android::sync_android_rules_snapshot_from_snapshot(&snap);
    }
    Ok(())
}

pub fn delete_config(key: &str) -> Result<()> {
    let conn = get_conn().lock();
    conn.execute("DELETE FROM app_config WHERE key = ?1", [key])?;
    Ok(())
}

pub fn get_onboarding_state() -> Result<OnboardingState> {
    let is_onboarded = get_config("is_onboarded").unwrap_or_else(|| "false".to_string()) == "true";
    let app_mode = get_config("app_mode").unwrap_or_else(|| "SELF_CONTROL".to_string());
    let device_role = get_config("device_role").unwrap_or_else(|| "NONE".to_string());
    let device_id = get_config("device_id").unwrap_or_else(|| "DEV-0001".to_string());
    let pairing_code = get_config("pairing_code").unwrap_or_else(|| "CHR-1000".to_string());
    let is_paired = get_config("is_paired").unwrap_or_else(|| "false".to_string()) == "true";

    let pairing_payload_qr = get_config("active_pairing_qr").unwrap_or_default();

    Ok(OnboardingState {
        is_onboarded,
        app_mode,
        device_role,
        device_id,
        pairing_code,
        is_paired,
        pairing_payload_qr,
    })
}

pub fn save_onboarding_choice(
    app_mode: &str,
    device_role: &str,
    _pairing_secret: Option<&str>,
) -> Result<()> {
    if app_mode == "PARENTAL" {
        let paired_count: i64 = {
            let conn = get_conn().lock();
            conn.query_row(
                "SELECT COUNT(*) FROM paired_devices WHERE revoked = 0",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0)
        };
        if paired_count <= 0 {
            return Err(rusqlite::Error::InvalidParameterName(
                "pareamento real obrigatório antes de concluir o modo parental".to_string(),
            ));
        }
    }

    set_config("is_onboarded", "true")?;
    set_config("app_mode", app_mode)?;
    set_config("device_role", device_role)?;

    Ok(())
}

/// Verifica exclusivamente a senha do responsável (hash PBKDF2 recebido no pareamento)
/// com limite de tentativas no relógio confiável.
/// Nunca aceita PIN temporário de pareamento como senha de desbloqueio.
pub fn pair_device_checked(input_code_or_pass: &str) -> Result<crate::sync::auth::GuardianPasswordCheck> {
    // Chaves ANTES da trava (fora do Linux o cofre de chaves usa o banco).
    let keys = crate::sync::keys::DeviceKeys::load_or_create_in_vault().ok();
    let now = crate::trusted_time::now_secs();
    let conn = get_conn().lock();
    let res = crate::sync::auth::check_guardian_password_rate_limited(&conn, input_code_or_pass, now);
    match res {
        crate::sync::auth::GuardianPasswordCheck::Invalid { .. }
        | crate::sync::auth::GuardianPasswordCheck::RateLimited { just_locked: true, .. } => {
            crate::sync::guardian::record_guardian_password_failure(&conn, keys.as_ref());
        }
        _ => {}
    }
    Ok(res)
}

/// Verifica exclusivamente a senha do responsável (hash PBKDF2 recebido no pareamento).
/// Nunca aceita PIN temporário de pareamento como senha de desbloqueio.
pub fn pair_device(input_code_or_pass: &str) -> Result<bool> {
    Ok(matches!(
        pair_device_checked(input_code_or_pass)?,
        crate::sync::auth::GuardianPasswordCheck::Valid
    ))
}

fn sync_err(e: crate::sync::SyncError) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::other(e.to_string())))
}

/// Limpa vínculo parental/grupo/diários na conexão e gera um `device_id` novo.
/// Deve ser chamada após avisar o responsável (`notify_leaving_parental_mode`).
pub fn reset_onboarding_conn(conn: &Connection) -> Result<String> {
    let _ = crate::sync::merge::record_left_parental_peer_hashes(conn);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let old_device_id = crate::sync::merge::local_device_id_from_conn(conn);
    let new_device_id = generate_device_id();
    if !old_device_id.is_empty() && old_device_id != new_device_id {
        crate::sync::registry::add_previous_device_id(conn, &old_device_id, now).map_err(sync_err)?;
    }
    for (k, v) in [
        ("is_onboarded", "false"),
        ("is_paired", "false"),
        ("app_mode", "SELF_CONTROL"),
        ("device_role", "NONE"),
        ("guardian_password_hash", ""),
        ("active_pairing_session_json", ""),
        ("active_pairing_qr", ""),
        ("pairing_failed_count", "0"),
        ("pairing_locked_until_utc", "0"),
        (crate::sync::auth::CFG_GPW_FAILED_COUNT, "0"),
        (crate::sync::auth::CFG_GPW_LOCKED_UNTIL, "0"),
        ("local_installed_apps_exported_hash", ""),
        ("device_id", new_device_id.as_str()),
    ] {
        conn.execute(
            "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at_utc = excluded.updated_at_utc",
            rusqlite::params![k, v, now],
        )?;
    }
    let _ = conn.execute(
        "DELETE FROM app_config WHERE key IN (?1, ?2, ?3)",
        [
            crate::sync::cloud::STATE_KEY,
            crate::sync::cloud::ACCOUNT_REV_APPLIED_KEY,
            crate::sync::cloud::ACCOUNT_PARENT_REV_KEY,
        ],
    );
    let _ = conn.execute(
        "UPDATE rules SET mode = 'SELF_CONTROL' WHERE COALESCE(guardian_managed, 0) = 1",
        [],
    );
    let _ = conn.execute("UPDATE rules SET guardian_managed = 0, origin_device_id = NULL", []);
    if !old_device_id.is_empty() && old_device_id != new_device_id {
        let _ = crate::sync::merge::replace_device_id_in_rule_scopes(
            conn,
            &old_device_id,
            &new_device_id,
        );
    }
    let _ = conn.execute("DELETE FROM paired_devices", []);
    let _ = conn.execute("DELETE FROM sync_journal_remote", []);
    let _ = conn.execute("DELETE FROM sync_journal_local", []);
    let _ = conn.execute("DELETE FROM sync_outbox_rules", []);
    let _ = conn.execute("DELETE FROM sync_outbox_intervals", []);
    let _ = conn.execute("DELETE FROM sync_outbox_attempts", []);
    let _ = conn.execute("DELETE FROM sync_remote_rules", []);
    let _ = conn.execute("DELETE FROM sync_rule_scope_writers", []);
    let _ = conn.execute("DELETE FROM sync_rule_scope_seen", []);
    let _ = conn.execute("DELETE FROM app_config WHERE key = 'device_succession_map'", []);
    Ok(new_device_id)
}

/// Como `reset_onboarding_conn`, mas antes de trocar as chaves assina a sucessão com `old_keys`
/// ligando o `device_id` antigo ao novo `device_id` + `new_keys` (MULTI-12).
pub fn reset_onboarding_conn_with_keys(
    conn: &Connection,
    old_keys: Option<&crate::sync::keys::DeviceKeys>,
    new_keys: &crate::sync::keys::DeviceKeys,
    now_utc: i64,
) -> Result<String> {
    let old_device_id = crate::sync::merge::local_device_id_from_conn(conn);
    let new_device_id = reset_onboarding_conn(conn)?;
    if let Some(ok) = old_keys {
        if !old_device_id.is_empty() && old_device_id != new_device_id {
            let succ = crate::sync::registry::DeviceSuccession::create(
                &old_device_id,
                ok,
                &new_device_id,
                new_keys.ed25519_public_bytes(),
                now_utc,
            )
            .map_err(sync_err)?;
            crate::sync::registry::save_local_succession(conn, &succ).map_err(sync_err)?;
        }
    }
    Ok(new_device_id)
}

pub fn reset_onboarding_state() -> Result<()> {
    {
        let conn = get_conn().lock();
        reset_onboarding_conn(&conn)?;
    }
    bump_state_revision();
    Ok(())
}

pub fn reset_onboarding_state_with_keys(
    old_keys: Option<&crate::sync::keys::DeviceKeys>,
    new_keys: &crate::sync::keys::DeviceKeys,
) -> Result<String> {
    let now = crate::trusted_time::now_secs();
    let new_id = {
        let conn = get_conn().lock();
        reset_onboarding_conn_with_keys(&conn, old_keys, new_keys, now)?
    };
    bump_state_revision();
    Ok(new_id)
}

fn clear_database_full_conn(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "
        DELETE FROM usage_intervals;
        DELETE FROM install_quarantine;
        UPDATE emergency_tokens 
        SET remaining_tokens = 2, leisure_locked_until_utc = 0, last_reset_month = 0 
        WHERE id = 1;
        DELETE FROM app_config WHERE key IN ('emergency_leisure_lock_start_utc', 'emergency_daily_bonuses');
        UPDATE rules 
        SET ratchet_locked_until_utc = NULL, is_blocked_completely = 0;
        ",
    )?;
    Ok(())
}

/// Reset completo para ambiente de testes
pub fn reset_database_full() -> Result<()> {
    {
        let conn = get_conn().lock();
        clear_database_full_conn(&conn)?;
    }
    reset_onboarding_state()?;
    bump_state_revision();

    Ok(())
}

pub fn reset_database_full_with_keys(
    old_keys: Option<&crate::sync::keys::DeviceKeys>,
    new_keys: &crate::sync::keys::DeviceKeys,
) -> Result<String> {
    {
        let conn = get_conn().lock();
        clear_database_full_conn(&conn)?;
    }
    let new_id = reset_onboarding_state_with_keys(old_keys, new_keys)?;
    bump_state_revision();
    Ok(new_id)
}

/// Zera apenas o consumo diário (intervalos gravados), permitindo renovar a cota imediatamente
pub fn reset_daily_usage(entity_id: Option<&str>) -> Result<()> {
    let conn = get_conn().lock();
    if let Some(eid) = entity_id {
        conn.execute("DELETE FROM usage_intervals WHERE entity_id = ?1", [eid])?;
    } else {
        conn.execute("DELETE FROM usage_intervals", [])?;
    }
    Ok(())
}

/// Destrava a catraca da entidade (modo teste/debug)
pub fn debug_unlock_ratchet(entity_id: &str) -> Result<()> {
    let conn = get_conn().lock();
    conn.execute(
        "UPDATE rules SET ratchet_locked_until_utc = NULL WHERE entity_id = ?1",
        [entity_id],
    )?;
    Ok(())
}

/// Mês corrente (`AAAAMM`) no fuso travado (`locked_tz`) segundo o relógio confiável.
pub(crate) fn current_locked_month_on_conn(conn: &Connection, now_utc: i64) -> i64 {
    let lt = crate::locked_tz::local_time_info_for_conn(conn, now_utc);
    i64::from(lt.ymd.0) * 100 + i64::from(lt.ymd.1)
}

/// Renova os tokens de emergência para 2 no primeiro uso/leitura em um mês novo (`AAAAMM` no fuso
/// travado + relógio confiável), preservando `leisure_locked_until_utc`.
pub(crate) fn ensure_monthly_token_reset_on_conn(conn: &Connection, now_utc: i64) -> (i64, bool) {
    let current_month = current_locked_month_on_conn(conn, now_utc);
    let Ok((tokens, last_reset_month)) = conn.query_row(
        "SELECT remaining_tokens, last_reset_month FROM emergency_tokens WHERE id = 1",
        [],
        |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
    ) else {
        return (2, false);
    };
    if current_month > last_reset_month {
        if let Ok(changed) = conn.execute(
            "UPDATE emergency_tokens
             SET remaining_tokens = 2, last_reset_month = ?1
             WHERE id = 1 AND last_reset_month < ?1",
            [current_month],
        ) {
            if changed > 0 {
                return (2, true);
            }
        }
    }
    (tokens, false)
}

/// Restaura os tokens de emergência para 2 e cancela trava de lazer
pub fn refill_emergency_tokens() -> Result<()> {
    let _ = crate::locked_tz::locked_tz();
    let now = crate::trusted_time::now_secs();
    {
        let conn = get_conn().lock();
        let current_month = current_locked_month_on_conn(&conn, now);
        conn.execute(
            "UPDATE emergency_tokens
             SET remaining_tokens = 2, leisure_locked_until_utc = 0, last_reset_month = MAX(last_reset_month, ?1)
             WHERE id = 1",
            [current_month],
        )?;
        conn.execute(
            "DELETE FROM app_config WHERE key IN ('emergency_leisure_lock_start_utc', 'emergency_daily_bonuses')",
            [],
        )?;
    }
    bump_state_revision();
    Ok(())
}

/// Retorna estatísticas atuais do banco para auditoria em tempo real
pub fn get_database_stats() -> Result<DatabaseStats> {
    let _ = crate::locked_tz::locked_tz();
    let now = crate::trusted_time::now_secs();
    let (total_rules, total_intervals, total_quarantine_items, emergency_tokens, renewed) = {
        let conn = get_conn().lock();
        let (emergency_tokens, renewed) = ensure_monthly_token_reset_on_conn(&conn, now);
        let total_rules: i64 = conn.query_row("SELECT COUNT(*) FROM rules", [], |r| r.get(0)).unwrap_or(0);
        let total_intervals: i64 = conn.query_row("SELECT COUNT(*) FROM usage_intervals", [], |r| r.get(0)).unwrap_or(0);
        let total_quarantine_items: i64 = conn.query_row("SELECT COUNT(*) FROM install_quarantine", [], |r| r.get(0)).unwrap_or(0);
        (total_rules, total_intervals, total_quarantine_items, emergency_tokens, renewed)
    };
    if renewed {
        bump_state_revision();
    }

    Ok(DatabaseStats {
        total_rules,
        total_intervals,
        total_quarantine_items,
        emergency_tokens,
    })
}

#[derive(Clone, Debug)]
pub struct WhitelistGroupItem {
    pub group_id: String,
    pub display_name: String,
    pub items: String,
    pub created_at_utc: i64,
}

pub fn get_all_whitelist_groups_on_conn(conn: &Connection) -> Vec<WhitelistGroupItem> {
    let mut stmt = match conn.prepare("SELECT group_id, display_name, items, created_at_utc FROM whitelist_groups ORDER BY display_name ASC") {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let rows = stmt.query_map([], |row| {
        Ok(WhitelistGroupItem {
            group_id: row.get(0)?,
            display_name: row.get(1)?,
            items: row.get(2)?,
            created_at_utc: row.get(3)?,
        })
    });
    match rows {
        Ok(mapped) => mapped.filter_map(Result::ok).collect(),
        Err(_) => Vec::new(),
    }
}

pub fn get_all_whitelist_groups() -> Vec<WhitelistGroupItem> {
    let Some(mutex) = try_get_conn() else {
        return crate::rules_snapshot::loaded_rules_snapshot()
            .map(|s| s.whitelist_items())
            .unwrap_or_default();
    };
    let conn = mutex.lock();
    get_all_whitelist_groups_on_conn(&conn)
}

pub fn save_whitelist_group(group_id: &str, display_name: &str, items: &str) -> Result<()> {
    {
        let conn = get_conn().lock();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
        let clean_id = if group_id.trim().is_empty() {
            format!("wl_{}", now)
        } else {
            group_id.trim().to_string()
        };
        conn.execute(
            "INSERT INTO whitelist_groups (group_id, display_name, items, created_at_utc)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(group_id) DO UPDATE SET display_name = excluded.display_name, items = excluded.items",
            (&clean_id, display_name.trim(), items.trim(), now),
        )?;
    }
    let _ = bump_state_revision();
    Ok(())
}

pub const TRASH_KIND_RULE: &str = "rule";
pub const TRASH_KIND_WHITELIST_GROUP: &str = "whitelist_group";
pub const UNDO_WINDOW_SECS: i64 = 10;
const TRASH_RETENTION_SECS: i64 = 3600;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct TrashRuleRow {
    entity_id: String,
    display_name: String,
    daily_quota_seconds: i64,
    is_blocked_completely: i32,
    mode: String,
    ratchet_locked_until_utc: Option<i64>,
    updated_at_utc: i64,
    target_type: String,
    pattern: Option<String>,
    weekend_quota_seconds: Option<i64>,
    schedule_json: Option<String>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    breath_seconds: i64,
    #[serde(default)]
    created_at_utc: i64,
    #[serde(default)]
    device_scope_json: Option<String>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct TrashUsageIntervalRow {
    interval_id: String,
    entity_id: String,
    device_id: String,
    started_at_utc: i64,
    ended_at_utc: i64,
    synced: i32,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct TrashRulePayload {
    rule: TrashRuleRow,
    intervals: Vec<TrashUsageIntervalRow>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct TrashWhitelistGroupPayload {
    group_id: String,
    display_name: String,
    items: String,
    created_at_utc: i64,
}

pub(crate) fn rules_has_column(conn: &Connection, col: &str) -> bool {
    let Ok(mut stmt) = conn.prepare("PRAGMA table_info(rules)") else {
        return false;
    };
    let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(1)) else {
        return false;
    };
    let found = rows.flatten().any(|name| name == col);
    found
}

/// Move uma regra e seus intervalos para `deleted_trash` dentro de uma transação existente.
/// Retorna `true` se a regra existia e foi movida para a lixeira.
pub(crate) fn move_rule_to_trash_tx(
    tx: &Connection,
    entity_id: &str,
    now_utc: i64,
) -> std::result::Result<bool, String> {
    use rusqlite::OptionalExtension;
    tx.execute(
        "DELETE FROM deleted_trash WHERE deleted_at_utc < ?1",
        [now_utc - TRASH_RETENTION_SECS],
    )
    .map_err(|e| e.to_string())?;

    let has_breath = rules_has_column(tx, "breath_seconds");
    let has_created_at = rules_has_column(tx, "created_at_utc");
    let has_scope = rules_has_column(tx, "device_scope_json");
    let breath_expr = if has_breath { "COALESCE(breath_seconds, 0)" } else { "0" };
    let created_expr = if has_created_at { "COALESCE(created_at_utc, 0)" } else { "0" };
    let scope_expr = if has_scope { "device_scope_json" } else { "NULL" };
    let select_sql = format!(
        "SELECT entity_id, display_name, daily_quota_seconds, is_blocked_completely,
                mode, ratchet_locked_until_utc, updated_at_utc,
                COALESCE(target_type, 'APP'), pattern, weekend_quota_seconds, schedule_json,
                reason, icon, {breath_expr}, {created_expr}, {scope_expr}
         FROM rules WHERE entity_id = ?1"
    );

    let rule_opt: Option<TrashRuleRow> = tx
        .query_row(
            &select_sql,
            [entity_id],
            |row| {
                Ok(TrashRuleRow {
                    entity_id: row.get(0)?,
                    display_name: row.get(1)?,
                    daily_quota_seconds: row.get(2)?,
                    is_blocked_completely: row.get(3)?,
                    mode: row.get(4)?,
                    ratchet_locked_until_utc: row.get(5)?,
                    updated_at_utc: row.get(6)?,
                    target_type: row.get(7)?,
                    pattern: row.get(8)?,
                    weekend_quota_seconds: row.get(9)?,
                    schedule_json: row.get(10)?,
                    reason: row.get(11)?,
                    icon: row.get(12)?,
                    breath_seconds: row.get(13)?,
                    created_at_utc: row.get(14)?,
                    device_scope_json: row.get(15)?,
                })
            },
        )
        .optional()
        .map_err(|e| e.to_string())?;

    let Some(rule) = rule_opt else {
        return Ok(false);
    };

    let intervals: Vec<TrashUsageIntervalRow> = {
        let mut stmt = tx
            .prepare(
                "SELECT interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced
                 FROM usage_intervals WHERE entity_id = ?1",
            )
            .map_err(|e| e.to_string())?;
        let mapped = stmt
            .query_map([entity_id], |row| {
                Ok(TrashUsageIntervalRow {
                    interval_id: row.get(0)?,
                    entity_id: row.get(1)?,
                    device_id: row.get(2)?,
                    started_at_utc: row.get(3)?,
                    ended_at_utc: row.get(4)?,
                    synced: row.get(5)?,
                })
            })
            .map_err(|e| e.to_string())?;
        mapped
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?
    };

    let payload = TrashRulePayload { rule, intervals };
    let payload_json = serde_json::to_string(&payload).map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO deleted_trash (kind, id, payload_json, deleted_at_utc)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(kind, id) DO UPDATE SET
            payload_json = excluded.payload_json,
            deleted_at_utc = excluded.deleted_at_utc",
        rusqlite::params![TRASH_KIND_RULE, entity_id, payload_json, now_utc],
    )
    .map_err(|e| e.to_string())?;

    tx.execute("DELETE FROM usage_intervals WHERE entity_id = ?1", [entity_id])
        .map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM rules WHERE entity_id = ?1", [entity_id])
        .map_err(|e| e.to_string())?;

    Ok(true)
}

pub fn delete_rule_with_trash(entity_id: &str) -> std::result::Result<(), String> {
    let now = crate::trusted_time::now_secs();
    {
        let conn = get_conn().lock();
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        let _ = move_rule_to_trash_tx(&tx, entity_id, now)?;
        tx.commit().map_err(|e| e.to_string())?;
    }
    let _ = bump_state_revision();
    Ok(())
}

pub fn delete_whitelist_group(group_id: &str) -> Result<()> {
    use rusqlite::OptionalExtension;
    let now = crate::trusted_time::now_secs();
    {
        let conn = get_conn().lock();
        let tx = conn.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM deleted_trash WHERE deleted_at_utc < ?1",
            [now - TRASH_RETENTION_SECS],
        )?;

        let group_opt: Option<TrashWhitelistGroupPayload> = tx
            .query_row(
                "SELECT group_id, display_name, items, created_at_utc
                 FROM whitelist_groups WHERE group_id = ?1",
                [group_id],
                |row| {
                    Ok(TrashWhitelistGroupPayload {
                        group_id: row.get(0)?,
                        display_name: row.get(1)?,
                        items: row.get(2)?,
                        created_at_utc: row.get(3)?,
                    })
                },
            )
            .optional()?;

        if let Some(group) = group_opt {
            let payload_json = serde_json::to_string(&group)
                .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
            tx.execute(
                "INSERT INTO deleted_trash (kind, id, payload_json, deleted_at_utc)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(kind, id) DO UPDATE SET
                    payload_json = excluded.payload_json,
                    deleted_at_utc = excluded.deleted_at_utc",
                rusqlite::params![TRASH_KIND_WHITELIST_GROUP, group_id, payload_json, now],
            )?;
            tx.execute("DELETE FROM whitelist_groups WHERE group_id = ?1", [group_id])?;
        }

        tx.commit()?;
    }
    let _ = bump_state_revision();
    Ok(())
}

pub(crate) fn restore_deleted_tx(
    tx: &Connection,
    kind: &str,
    id: &str,
    now_utc: i64,
) -> std::result::Result<(), String> {
    use rusqlite::OptionalExtension;
    let entry: Option<(String, i64)> = tx
        .query_row(
            "SELECT payload_json, deleted_at_utc FROM deleted_trash WHERE kind = ?1 AND id = ?2",
            [kind, id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;

    let (payload_json, deleted_at_utc) = entry
        .ok_or_else(|| "Item excluído não encontrado para restaurar.".to_string())?;

    if now_utc - deleted_at_utc > UNDO_WINDOW_SECS {
        return Err("O prazo de 10 segundos para desfazer expirou.".to_string());
    }

    match kind {
        TRASH_KIND_RULE => {
            let payload: TrashRulePayload =
                serde_json::from_str(&payload_json).map_err(|e| e.to_string())?;
            let exists: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM rules WHERE entity_id = ?1)",
                    [&payload.rule.entity_id],
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())?;
            if exists {
                return Err("Já existe uma regra com esse identificador; restauração cancelada.".to_string());
            }

            let has_breath = rules_has_column(tx, "breath_seconds");
            let has_created_at = rules_has_column(tx, "created_at_utc");
            if has_breath && has_created_at {
                tx.execute(
                    "INSERT INTO rules (
                        entity_id, display_name, daily_quota_seconds, is_blocked_completely,
                        mode, ratchet_locked_until_utc, updated_at_utc, target_type, pattern,
                        weekend_quota_seconds, schedule_json, reason, icon, breath_seconds, created_at_utc
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
                    rusqlite::params![
                        payload.rule.entity_id,
                        payload.rule.display_name,
                        payload.rule.daily_quota_seconds,
                        payload.rule.is_blocked_completely,
                        payload.rule.mode,
                        payload.rule.ratchet_locked_until_utc,
                        payload.rule.updated_at_utc,
                        payload.rule.target_type,
                        payload.rule.pattern,
                        payload.rule.weekend_quota_seconds,
                        payload.rule.schedule_json,
                        payload.rule.reason,
                        payload.rule.icon,
                        payload.rule.breath_seconds,
                        payload.rule.created_at_utc,
                    ],
                )
                .map_err(|e| e.to_string())?;
                if payload.rule.created_at_utc == 0 {
                    tx.execute(
                        "UPDATE rules SET created_at_utc = 0 WHERE entity_id = ?1",
                        [&payload.rule.entity_id],
                    )
                    .map_err(|e| e.to_string())?;
                }
            } else if has_breath {
                tx.execute(
                    "INSERT INTO rules (
                        entity_id, display_name, daily_quota_seconds, is_blocked_completely,
                        mode, ratchet_locked_until_utc, updated_at_utc, target_type, pattern,
                        weekend_quota_seconds, schedule_json, reason, icon, breath_seconds
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                    rusqlite::params![
                        payload.rule.entity_id,
                        payload.rule.display_name,
                        payload.rule.daily_quota_seconds,
                        payload.rule.is_blocked_completely,
                        payload.rule.mode,
                        payload.rule.ratchet_locked_until_utc,
                        payload.rule.updated_at_utc,
                        payload.rule.target_type,
                        payload.rule.pattern,
                        payload.rule.weekend_quota_seconds,
                        payload.rule.schedule_json,
                        payload.rule.reason,
                        payload.rule.icon,
                        payload.rule.breath_seconds,
                    ],
                )
                .map_err(|e| e.to_string())?;
            } else {
                tx.execute(
                    "INSERT INTO rules (
                        entity_id, display_name, daily_quota_seconds, is_blocked_completely,
                        mode, ratchet_locked_until_utc, updated_at_utc, target_type, pattern,
                        weekend_quota_seconds, schedule_json, reason, icon
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                    rusqlite::params![
                        payload.rule.entity_id,
                        payload.rule.display_name,
                        payload.rule.daily_quota_seconds,
                        payload.rule.is_blocked_completely,
                        payload.rule.mode,
                        payload.rule.ratchet_locked_until_utc,
                        payload.rule.updated_at_utc,
                        payload.rule.target_type,
                        payload.rule.pattern,
                        payload.rule.weekend_quota_seconds,
                        payload.rule.schedule_json,
                        payload.rule.reason,
                        payload.rule.icon,
                    ],
                )
                .map_err(|e| e.to_string())?;
            }
            if rules_has_column(tx, "device_scope_json") {
                if let Some(ref scope_json) = payload.rule.device_scope_json {
                    tx.execute(
                        "UPDATE rules SET device_scope_json = ?1 WHERE entity_id = ?2",
                        rusqlite::params![scope_json, payload.rule.entity_id],
                    )
                    .map_err(|e| e.to_string())?;
                }
            }

            for interval in &payload.intervals {
                tx.execute(
                    "INSERT INTO usage_intervals (
                        interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    rusqlite::params![
                        interval.interval_id,
                        interval.entity_id,
                        interval.device_id,
                        interval.started_at_utc,
                        interval.ended_at_utc,
                        interval.synced,
                    ],
                )
                .map_err(|e| e.to_string())?;
            }
        }
        TRASH_KIND_WHITELIST_GROUP => {
            let payload: TrashWhitelistGroupPayload =
                serde_json::from_str(&payload_json).map_err(|e| e.to_string())?;
            let exists: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM whitelist_groups WHERE group_id = ?1)",
                    [&payload.group_id],
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())?;
            if exists {
                return Err("Já existe um grupo da lista branca com esse identificador; restauração cancelada.".to_string());
            }

            tx.execute(
                "INSERT INTO whitelist_groups (group_id, display_name, items, created_at_utc)
                 VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![
                    payload.group_id,
                    payload.display_name,
                    payload.items,
                    payload.created_at_utc,
                ],
            )
            .map_err(|e| e.to_string())?;
        }
        _ => return Err("Tipo desconhecido na lixeira.".to_string()),
    }

    tx.execute(
        "DELETE FROM deleted_trash WHERE kind = ?1 AND id = ?2",
        [kind, id],
    )
    .map_err(|e| e.to_string())?;

    Ok(())
}

pub fn restore_deleted(kind: &str, id: &str) -> std::result::Result<(), String> {
    let now = crate::trusted_time::now_secs();
    {
        let conn = get_conn().lock();
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        restore_deleted_tx(&tx, kind, id, now)?;
        tx.commit().map_err(|e| e.to_string())?;
    }
    let _ = bump_state_revision();
    Ok(())
}

pub fn is_item_in_whitelist_groups(groups: &[WhitelistGroupItem], identifier: &str) -> bool {
    let clean = identifier.trim().to_lowercase();
    if clean.is_empty() {
        return false;
    }
    let id_is_url_or_domain = clean.starts_with("http://")
        || clean.starts_with("https://")
        || clean.starts_with("webapp://")
        || crate::engine::is_site_domain_pattern(&clean);

    for g in groups {
        let mut app_entries = Vec::new();
        let mut site_entries = Vec::new();
        let raw = g.items.trim();
        if raw.starts_with('{') {
            if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(raw) {
                if let Some(apps) = parsed.get("apps").and_then(|v| v.as_array()) {
                    for a in apps {
                        if let Some(s) = a.as_str() {
                            let t = s.trim().to_lowercase();
                            if !t.is_empty() {
                                app_entries.push(t);
                            }
                        } else if let Some(obj) = a.as_object() {
                            if let Some(n) = obj.get("name").and_then(|v| v.as_str()) {
                                let t = n.trim().to_lowercase();
                                if !t.is_empty() {
                                    app_entries.push(t);
                                }
                            }
                            if let Some(e) = obj.get("exec").and_then(|v| v.as_str()) {
                                let t = e.trim().to_lowercase();
                                if !t.is_empty() {
                                    app_entries.push(t);
                                }
                            }
                        }
                    }
                }
                if let Some(sites) = parsed.get("sites").and_then(|v| v.as_array()) {
                    for s in sites {
                        if let Some(st) = s.as_str() {
                            let t = st.trim().to_lowercase();
                            if !t.is_empty() {
                                site_entries.push(t);
                            }
                        }
                    }
                }
                if let Some(keywords) = parsed.get("keywords").and_then(|v| v.as_array()) {
                    for k in keywords {
                        if let Some(st) = k.as_str() {
                            let t = st.trim().to_lowercase();
                            if !t.is_empty() {
                                site_entries.push(t);
                            }
                        }
                    }
                }
            }
        } else {
            for part in raw.split(',') {
                let t = part.trim().to_lowercase();
                if t.is_empty() {
                    continue;
                }
                if crate::engine::is_site_domain_pattern(&t) {
                    site_entries.push(t);
                } else {
                    app_entries.push(t);
                }
            }
        }

        if id_is_url_or_domain {
            for site_pat in &site_entries {
                if crate::engine::is_site_domain_pattern(site_pat) {
                    if crate::engine::matches_site_or_keyword(site_pat, "", &clean, "") {
                        return true;
                    }
                } else if crate::engine::matches_site_or_keyword(site_pat, "", &clean, "") {
                    return true;
                }
            }
            for app_pat in &app_entries {
                // Exact package/app identity match (e.g. Android package name "com.instagram.android").
                if clean == *app_pat {
                    return true;
                }
                for d in crate::engine::known_domains_for_app(app_pat) {
                    if crate::engine::matches_site_or_keyword(d, "", &clean, "") {
                        return true;
                    }
                }
            }
        } else {
            let clean_base = crate::detector::extract_binary_basename(&clean);
            let clean_no_exe = clean_base.strip_suffix(".exe").unwrap_or(&clean_base);
            for app_pat in &app_entries {
                if clean == *app_pat {
                    return true;
                }
                let pat_base = crate::detector::extract_binary_basename(app_pat);
                let pat_no_exe = pat_base.strip_suffix(".exe").unwrap_or(&pat_base);
                if !clean_no_exe.is_empty() && clean_no_exe == pat_no_exe {
                    return true;
                }
            }
            for site_pat in &site_entries {
                if clean == *site_pat {
                    return true;
                }
            }
        }
    }
    false
}

pub fn is_item_whitelisted(identifier: &str) -> bool {
    let groups = get_all_whitelist_groups();
    is_item_in_whitelist_groups(&groups, identifier)
}

// ----------------- ESTATÍSTICAS E TEMA -----------------

#[derive(Clone, Debug, Default)]
pub struct TopEntityItem {
    pub entity_id: String,
    pub display_name: String,
    pub target_type: String,
    pub consumed_seconds: i64,
    pub percentage: f64,
}

#[derive(Clone, Debug, Default)]
pub struct DailyUsageItem {
    pub day_label: String,
    pub date_str: String,
    pub consumed_seconds: i64,
    pub is_today: bool,
}

#[derive(Clone, Debug, Default)]
pub struct AnalyticsSummary {
    pub total_consumed_today_seconds: i64,
    pub total_consumed_7d_seconds: i64,
    pub daily_average_7d_seconds: i64,
    pub peak_day_label: String,
    pub peak_day_seconds: i64,
    pub comparison_vs_prev_week_percent: f64,
    pub top_entities_7d: Vec<TopEntityItem>,
    pub daily_breakdown_7d: Vec<DailyUsageItem>,
}

pub fn get_analytics_summary() -> Result<AnalyticsSummary> {
    let conn = get_conn().lock();
    let now = crate::trusted_time::now_secs();

    let (today_start, today_end, _) = local_day_bounds_and_date(&conn, now);
    let dow = crate::locked_tz::local_time_info_for_conn(&conn, now).dow;

    let seven_days_ago = local_day_bounds_and_date(&conn, today_start + 43200 - (6 * 86400)).0;
    let fourteen_days_ago = local_day_bounds_and_date(&conn, today_start + 43200 - (13 * 86400)).0;

    let total_today: i64 = conn
        .query_row(
            "SELECT COALESCE(SUM(ended_at_utc - started_at_utc), 0) FROM usage_intervals WHERE started_at_utc >= ?1 AND started_at_utc < ?2",
            [today_start, today_end],
            |r| r.get(0),
        )
        .unwrap_or(0);

    let total_7d: i64 = conn
        .query_row(
            "SELECT COALESCE(SUM(ended_at_utc - started_at_utc), 0) FROM usage_intervals WHERE started_at_utc >= ?1 AND started_at_utc < ?2",
            [seven_days_ago, today_end],
            |r| r.get(0),
        )
        .unwrap_or(0);

    let prev_7d: i64 = conn
        .query_row(
            "SELECT COALESCE(SUM(ended_at_utc - started_at_utc), 0) FROM usage_intervals WHERE started_at_utc >= ?1 AND started_at_utc < ?2",
            [fourteen_days_ago, seven_days_ago],
            |r| r.get(0),
        )
        .unwrap_or(0);

    let comparison_percent = if prev_7d > 0 {
        ((total_7d as f64 - prev_7d as f64) / prev_7d as f64) * 100.0
    } else {
        0.0
    };

    let daily_average_7d = total_7d / 7;

    let day_names = ["Dom", "Seg", "Ter", "Qua", "Qui", "Sex", "Sáb"];
    let tz = crate::locked_tz::locked_tz_for_conn(&conn);
    let mut daily_breakdown = Vec::new();
    let mut peak_day_label = String::new();
    let mut peak_day_seconds: i64 = 0;

    for i in (0..=6).rev() {
        let (d_start, d_end, _) = local_day_bounds_and_date(&conn, today_start + 43200 - (i * 86400));

        let consumed: i64 = conn
            .query_row(
                "SELECT COALESCE(SUM(ended_at_utc - started_at_utc), 0) FROM usage_intervals WHERE started_at_utc >= ?1 AND started_at_utc < ?2",
                [d_start, d_end],
                |r| r.get(0),
            )
            .unwrap_or(0);

        let slot_dow = ((dow - i as i32) % 7 + 7) % 7;
        let day_label = if i == 0 {
            "Hoje".to_string()
        } else {
            day_names[slot_dow as usize].to_string()
        };

        let date_str = crate::locked_tz::format_local_in(&tz, d_start, "%d/%m");

        if consumed >= peak_day_seconds {
            peak_day_seconds = consumed;
            peak_day_label = format!("{} ({})", day_label, date_str);
        }

        daily_breakdown.push(DailyUsageItem {
            day_label,
            date_str,
            consumed_seconds: consumed,
            is_today: i == 0,
        });
    }

    if peak_day_seconds == 0 {
        peak_day_label = "Nenhum consumo registrado".to_string();
    }

    let mut top_entities = Vec::new();
    let mut top_stmt = conn.prepare(
        "SELECT u.entity_id, COALESCE(r.display_name, u.entity_id), COALESCE(r.target_type, 'APP'), COALESCE(SUM(u.ended_at_utc - u.started_at_utc), 0) as total
         FROM usage_intervals u
         LEFT JOIN rules r ON u.entity_id = r.entity_id
         WHERE u.started_at_utc >= ?1 AND u.started_at_utc < ?2
         GROUP BY u.entity_id
         ORDER BY total DESC
         LIMIT 5",
    )?;

    let rows = top_stmt.query_map([seven_days_ago, today_end], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
        ))
    })?;

    for row in rows.flatten() {
        let (eid, dname, ttype, c_secs) = row;
        let percentage = if total_7d > 0 {
            (c_secs as f64 / total_7d as f64) * 100.0
        } else {
            0.0
        };
        top_entities.push(TopEntityItem {
            entity_id: eid,
            display_name: dname,
            target_type: ttype,
            consumed_seconds: c_secs,
            percentage,
        });
    }

    Ok(AnalyticsSummary {
        total_consumed_today_seconds: total_today,
        total_consumed_7d_seconds: total_7d,
        daily_average_7d_seconds: daily_average_7d,
        peak_day_label,
        peak_day_seconds,
        comparison_vs_prev_week_percent: comparison_percent,
        top_entities_7d: top_entities,
        daily_breakdown_7d: daily_breakdown,
    })
}

pub fn get_theme_mode() -> String {
    let Some(mutex) = try_get_conn() else {
        return "dark".to_string();
    };
    let conn = mutex.lock();
    conn.query_row(
        "SELECT value FROM app_config WHERE key = 'theme_mode'",
        [],
        |r| r.get(0),
    )
    .unwrap_or_else(|_| "dark".to_string())
}

pub fn set_theme_mode(mode: &str) -> bool {
    let conn = get_conn().lock();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('theme_mode', ?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = ?1, updated_at_utc = ?2",
        (mode, now),
    )
    .is_ok()
}

pub fn get_ui_style() -> String {
    let Some(mutex) = try_get_conn() else {
        return String::new();
    };
    let conn = mutex.lock();
    conn.query_row(
        "SELECT value FROM app_config WHERE key = 'ui_style'",
        [],
        |r| r.get(0),
    )
    .unwrap_or_default()
}

pub fn set_ui_style(style: &str) -> bool {
    let conn = get_conn().lock();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    conn.execute(
        "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('ui_style', ?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = ?1, updated_at_utc = ?2",
        (style, now),
    )
    .is_ok()
}

fn default_true() -> bool {
    true
}

fn default_hud_alpha() -> f64 {
    0.94
}

pub fn clamp_hud_alpha(v: f64) -> f64 {
    if !v.is_finite() {
        0.94
    } else {
        v.clamp(0.15, 1.0)
    }
}

fn default_hud_scale() -> f64 {
    1.0
}

pub fn clamp_hud_scale(v: f64) -> f64 {
    if !v.is_finite() {
        1.0
    } else {
        v.clamp(0.70, 1.60)
    }
}

pub fn normalize_term_list(items: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for raw in items {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let key = trimmed.to_lowercase();
        if seen.insert(key) {
            out.push(trimmed.to_string());
        }
    }
    out
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct FocusFilters {
    // Legado / Global
    #[serde(default)]
    pub block_shorts: bool,
    #[serde(default)]
    pub grayscale_mode: bool,
    #[serde(default)]
    pub educational_only: bool,
    #[serde(default)]
    pub block_feed: bool,
    #[serde(default)]
    pub block_comments: bool,
    #[serde(default)]
    pub block_notifications: bool,

    // YouTube
    #[serde(default = "default_true")]
    pub yt_block_shorts: bool,
    #[serde(default = "default_true")]
    pub yt_block_playables: bool,
    #[serde(default)]
    pub yt_educational_mode: bool,
    #[serde(default)]
    pub yt_block_sidebar: bool,
    #[serde(default)]
    pub yt_block_comments: bool,
    /// "Mostrar apenas": home/related only show videos of `yt_show_only_types`;
    /// disallowed Shorts are skipped. Search results stay visible (time counts).
    #[serde(default)]
    pub yt_show_only_enabled: bool,
    #[serde(default)]
    pub yt_show_only_types: Vec<String>,

    // Instagram
    #[serde(default = "default_true")]
    pub ig_block_reels: bool,
    #[serde(default)]
    pub ig_block_feed: bool,
    #[serde(default)]
    pub ig_block_comments: bool,

    // TikTok
    #[serde(default = "default_true")]
    pub tt_block_feed: bool,

    // Reddit
    #[serde(default)]
    pub rd_block_feed: bool,
    #[serde(default)]
    pub rd_block_comments: bool,
    /// Hides NSFW (+18) posts and blocks NSFW subreddits/posts.
    #[serde(default)]
    pub rd_block_nsfw: bool,

    // Twitter / X
    #[serde(default)]
    pub tw_block_feed: bool,
    #[serde(default)]
    pub tw_block_trends: bool,
    /// Hides sensitive (+18) posts and blocks sensitive profiles on X.
    #[serde(default)]
    pub tw_block_sensitive: bool,

    // LinkedIn
    #[serde(default)]
    pub li_block_feed: bool,

    // Global / Detox
    #[serde(default)]
    pub global_grayscale: bool,
    #[serde(default)]
    pub global_block_notifications: bool,

    // HUD Flutuante no navegador
    #[serde(default = "default_hud_alpha")]
    pub hud_alpha: f64,
    #[serde(default = "default_true")]
    pub hud_hide_to_eye: bool,
    #[serde(default = "default_hud_scale")]
    pub hud_scale: f64,

    // Launchers & Lojas de Jogos (Steam API + Launchers Genéricos)
    #[serde(default = "default_true")]
    pub launcher_filter_enabled: bool,
    #[serde(default)]
    pub launcher_blocked_tags: Vec<String>,
    #[serde(default)]
    pub launcher_blocked_names: Vec<String>,
}

impl FocusFilters {
    /// Clears legacy coarse booleans so per-platform toggles cannot leak across
    /// unrelated sites, while keeping the legacy global mirrors synchronized.
    pub fn normalize_legacy(&mut self) {
        self.block_shorts = false;
        self.educational_only = false;
        self.block_feed = false;
        self.block_comments = false;
        self.grayscale_mode = self.global_grayscale;
        self.block_notifications = self.global_block_notifications;
        self.hud_alpha = clamp_hud_alpha(self.hud_alpha);
        self.hud_scale = clamp_hud_scale(self.hud_scale);
        self.launcher_blocked_tags = normalize_term_list(&self.launcher_blocked_tags);
        self.launcher_blocked_names = normalize_term_list(&self.launcher_blocked_names);
        self.yt_show_only_types = normalize_term_list(
            &self
                .yt_show_only_types
                .iter()
                .map(|t| t.trim().to_lowercase())
                .collect::<Vec<_>>(),
        );
        // Never "show only nothing": enabling requires at least one type.
        if self.yt_show_only_types.is_empty() {
            self.yt_show_only_enabled = false;
        }
    }

    /// Returns a `FocusFilters` with every per-service and global filter turned OFF.
    pub fn all_off() -> Self {
        Self {
            block_shorts: false,
            grayscale_mode: false,
            educational_only: false,
            block_feed: false,
            block_comments: false,
            block_notifications: false,
            yt_block_shorts: false,
            yt_block_playables: false,
            yt_educational_mode: false,
            yt_block_sidebar: false,
            yt_block_comments: false,
            yt_show_only_enabled: false,
            yt_show_only_types: Vec::new(),
            ig_block_reels: false,
            ig_block_feed: false,
            ig_block_comments: false,
            tt_block_feed: false,
            rd_block_feed: false,
            rd_block_comments: false,
            rd_block_nsfw: false,
            tw_block_feed: false,
            tw_block_trends: false,
            tw_block_sensitive: false,
            li_block_feed: false,
            global_grayscale: false,
            global_block_notifications: false,
            hud_alpha: 0.94,
            hud_hide_to_eye: true,
            hud_scale: 1.0,
            launcher_filter_enabled: false,
            launcher_blocked_tags: Vec::new(),
            launcher_blocked_names: Vec::new(),
        }
    }
}

impl Default for FocusFilters {
    fn default() -> Self {
        Self {
            block_shorts: false,
            grayscale_mode: false,
            educational_only: false,
            block_feed: false,
            block_comments: false,
            block_notifications: false,

            yt_block_shorts: true,
            yt_block_playables: true,
            yt_educational_mode: false,
            yt_block_sidebar: false,
            yt_block_comments: false,
            yt_show_only_enabled: false,
            yt_show_only_types: Vec::new(),

            ig_block_reels: true,
            ig_block_feed: false,
            ig_block_comments: false,

            tt_block_feed: true,

            rd_block_feed: false,
            rd_block_comments: false,
            rd_block_nsfw: false,

            tw_block_feed: false,
            tw_block_trends: false,
            tw_block_sensitive: false,

            li_block_feed: false,

            global_grayscale: false,
            global_block_notifications: false,

            hud_alpha: 0.94,
            hud_hide_to_eye: true,
            hud_scale: 1.0,

            launcher_filter_enabled: true,
            launcher_blocked_tags: Vec::new(),
            launcher_blocked_names: Vec::new(),
        }
    }
}

pub fn validate_focus_filters_anti_cheat(
    current: &FocusFilters,
    next: &FocusFilters,
    anti_cheat_active: bool,
) -> Result<(), String> {
    if !anti_cheat_active {
        return Ok(());
    }
    if current.launcher_filter_enabled && !next.launcher_filter_enabled {
        return Err(
            "Modo Anti-Burla está ativo! Não é possível desativar o filtro de jogos/launchers enquanto o Anti-Burla estiver ligado."
                .to_string(),
        );
    }
    let next_tags: std::collections::HashSet<String> = next
        .launcher_blocked_tags
        .iter()
        .map(|s| crate::steam_api::canonical_tag_to_english(s).trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    for old_tag in &current.launcher_blocked_tags {
        let key = crate::steam_api::canonical_tag_to_english(old_tag)
            .trim()
            .to_lowercase();
        if !key.is_empty() && !next_tags.contains(&key) {
            return Err(format!(
                "Modo Anti-Burla está ativo! A remoção da tag '{old_tag}' exige desativar o Anti-Burla primeiro."
            ));
        }
    }
    let next_names: std::collections::HashSet<String> = next
        .launcher_blocked_names
        .iter()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    for old_name in &current.launcher_blocked_names {
        let key = old_name.trim().to_lowercase();
        if !key.is_empty() && !next_names.contains(&key) {
            return Err(format!(
                "Modo Anti-Burla está ativo! A remoção de '{old_name}' exige desativar o Anti-Burla primeiro."
            ));
        }
    }
    if current.rd_block_nsfw && !next.rd_block_nsfw {
        return Err("Modo Anti-Burla está ativo! Não é possível desligar o filtro +18 do Reddit.".to_string());
    }
    if current.tw_block_sensitive && !next.tw_block_sensitive {
        return Err("Modo Anti-Burla está ativo! Não é possível desligar o filtro +18 do X/Twitter.".to_string());
    }
    // YouTube "mostrar apenas": tightening (removing types) is allowed, loosening is not.
    if current.yt_show_only_enabled {
        if !next.yt_show_only_enabled {
            return Err(
                "Modo Anti-Burla está ativo! Não é possível desligar o 'Mostrar apenas' do YouTube.".to_string(),
            );
        }
        let allowed: std::collections::HashSet<String> =
            current.yt_show_only_types.iter().map(|t| t.trim().to_lowercase()).collect();
        if let Some(added) = next
            .yt_show_only_types
            .iter()
            .find(|t| !allowed.contains(&t.trim().to_lowercase()))
        {
            return Err(format!(
                "Modo Anti-Burla está ativo! Adicionar o tipo '{added}' ao 'Mostrar apenas' exige desativar o Anti-Burla."
            ));
        }
    }
    // FILTER-GUARD: disabling the last active filter of a service turns off the guard for that service.
    for svc in crate::filter_guard::FilterService::ALL {
        if svc.is_filter_active(current) && !svc.is_filter_active(next) {
            return Err(format!(
                "Modo Anti-Burla está ativo! Não é possível desligar o último filtro de {}.",
                svc.display_name()
            ));
        }
    }
    Ok(())
}

pub fn get_focus_filters() -> FocusFilters {
    let Some(mutex) = try_get_conn() else {
        return FocusFilters::default();
    };
    let conn = mutex.lock();
    let json_str: Result<String, _> = conn.query_row(
        "SELECT value FROM app_config WHERE key = 'focus_filters'",
        [],
        |r| r.get(0),
    );
    let mut filters = match json_str {
        Ok(s) => serde_json::from_str(&s).unwrap_or_default(),
        Err(_) => FocusFilters::default(),
    };
    filters.normalize_legacy();
    filters
}

pub fn set_focus_filters(filters: &FocusFilters) -> bool {
    let mut normalized = filters.clone();
    normalized.normalize_legacy();
    normalized.launcher_blocked_tags =
        crate::steam_api::canonicalize_tags_to_english(&normalized.launcher_blocked_tags);
    let ok = {
        let conn = get_conn().lock();
        let json_str = serde_json::to_string(&normalized).unwrap_or_default();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        conn.execute(
            "INSERT INTO app_config (key, value, updated_at_utc) VALUES ('focus_filters', ?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = ?1, updated_at_utc = ?2",
            (json_str, now),
        )
        .is_ok()
    };
    if ok {
        bump_state_revision();
    }
    ok
}

pub fn set_focus_filters_checked(
    filters: &FocusFilters,
    anti_cheat_active: bool,
) -> Result<FocusFilters, String> {
    let current = get_focus_filters();
    let mut normalized = filters.clone();
    normalized.normalize_legacy();
    normalized.launcher_blocked_tags =
        crate::steam_api::canonicalize_tags_to_english(&normalized.launcher_blocked_tags);
    validate_focus_filters_anti_cheat(&current, &normalized, anti_cheat_active)?;
    if anti_cheat_active
        && current.global_grayscale
        && !normalized.global_grayscale
        && crate::grayscale::is_browser_enforced_now()
    {
        return Err("Modo Anti-Burla está ativo! Não é possível desligar os tons de cinza.".to_string());
    }
    {
        let before = crate::conflicts::load_current();
        let mut after = before.clone();
        after.show_only = normalized.yt_show_only_enabled.then(|| normalized.yt_show_only_types.clone());
        crate::conflicts::check_new(&before, &after)?;
    }
    if set_focus_filters(&normalized) {
        if !anti_cheat_active && current.global_grayscale && !normalized.global_grayscale {
            crate::grayscale::on_browser_filter_disabled();
        } else if !current.global_grayscale && normalized.global_grayscale {
            crate::grayscale::on_browser_filter_enabled();
        }
        Ok(normalized)
    } else {
        Err("Falha ao salvar filtros de foco no banco de dados.".to_string())
    }
}

fn default_rule_mode() -> String {
    "SELF_CONTROL".to_string()
}

fn default_target_type() -> String {
    "APP".to_string()
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BackupRuleRecord {
    pub entity_id: String,
    pub display_name: String,
    pub daily_quota_seconds: i64,
    #[serde(default)]
    pub is_blocked_completely: bool,
    #[serde(default = "default_rule_mode")]
    pub mode: String,
    #[serde(default = "default_target_type")]
    pub target_type: String,
    #[serde(default)]
    pub pattern: String,
    #[serde(default)]
    pub weekend_quota_seconds: Option<i64>,
    #[serde(default)]
    pub schedule_json: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default)]
    pub breath_seconds: i64,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BackupOpenAttemptRecord {
    pub id: String,
    pub entity: String,
    pub rule_id: String,
    pub kind: String,
    pub ts_utc: i64,
    pub device_id: String,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BackupWhitelistRecord {
    pub group_id: String,
    pub display_name: String,
    pub items: String,
    #[serde(default)]
    pub created_at_utc: i64,
}

/// Reads all rules in a deterministic order for settings backup.
pub fn get_all_rules_for_backup() -> Vec<BackupRuleRecord> {
    let Some(conn_mutex) = try_get_conn() else {
        return Vec::new();
    };
    let conn = conn_mutex.lock();
    let mut stmt = match conn.prepare(
        "SELECT entity_id, display_name, daily_quota_seconds, is_blocked_completely, mode,
                COALESCE(target_type, 'APP'), COALESCE(pattern, ''), weekend_quota_seconds, schedule_json,
                reason, icon, COALESCE(breath_seconds, 0)
         FROM rules
         ORDER BY entity_id ASC",
    ) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let rows = stmt.query_map([], |row| {
        Ok(BackupRuleRecord {
            entity_id: row.get(0)?,
            display_name: row.get(1)?,
            daily_quota_seconds: row.get(2)?,
            is_blocked_completely: row.get::<_, i32>(3)? == 1,
            mode: row.get(4)?,
            target_type: row.get(5)?,
            pattern: row.get(6)?,
            weekend_quota_seconds: row.get(7)?,
            schedule_json: row.get(8)?,
            reason: row.get(9)?,
            icon: row.get(10)?,
            breath_seconds: row.get(11)?,
        })
    });
    match rows {
        Ok(mapped) => mapped.filter_map(Result::ok).collect(),
        Err(_) => Vec::new(),
    }
}

/// Reads all recorded open attempts in deterministic order for backup.
pub fn get_open_attempts_for_backup() -> Vec<BackupOpenAttemptRecord> {
    let Some(conn_mutex) = try_get_conn() else {
        return Vec::new();
    };
    let conn = conn_mutex.lock();
    let mut stmt = match conn.prepare(
        "SELECT id, entity, rule_id, kind, ts_utc, device_id
         FROM open_attempts
         ORDER BY ts_utc ASC, id ASC",
    ) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let rows = stmt.query_map([], |row| {
        Ok(BackupOpenAttemptRecord {
            id: row.get(0)?,
            entity: row.get(1)?,
            rule_id: row.get(2)?,
            kind: row.get(3)?,
            ts_utc: row.get(4)?,
            device_id: row.get(5)?,
        })
    });
    match rows {
        Ok(mapped) => mapped.filter_map(Result::ok).collect(),
        Err(_) => Vec::new(),
    }
}

/// Computes local day `[start_utc, end_utc)` and local `YYYY-MM-DD` date string via `locked_tz`.
pub(crate) fn local_day_bounds_and_date(conn: &Connection, now_utc: i64) -> (i64, i64, String) {
    crate::locked_tz::day_bounds_and_date_for_conn(conn, now_utc)
}

/// Reads only allow-listed `app_config` entries in deterministic key order.
pub fn get_config_entries_by_allowlist(
    allowlist: &[&str],
) -> std::collections::BTreeMap<String, String> {
    let mut out = std::collections::BTreeMap::new();
    let Some(conn_mutex) = try_get_conn() else {
        return out;
    };
    let conn = conn_mutex.lock();
    let mut stmt = match conn.prepare("SELECT key, value FROM app_config ORDER BY key ASC") {
        Ok(s) => s,
        Err(_) => return out,
    };
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)));
    if let Ok(mapped) = rows {
        for (k, v) in mapped.flatten() {
            if allowlist.contains(&k.as_str()) {
                out.insert(k, v);
            }
        }
    }
    out
}

/// Formats a UTC epoch timestamp as local `YYYYMMDD-HHMM` using `locked_tz`.
pub fn format_local_backup_stamp(ts_utc: i64) -> String {
    crate::locked_tz::format_local(ts_utc, "%Y%m%d-%H%M")
}

/// Formats a UTC epoch timestamp as local `DD/MM/YYYY HH:MM` using `locked_tz`.
pub fn format_local_datetime_hm(ts_utc: i64) -> String {
    crate::locked_tz::format_local(ts_utc, "%d/%m/%Y %H:%M")
}

/// Atomically upserts rules, whitelist groups, and allow-listed `app_config` entries
/// inside a single transaction, leaving existing unmatched rows and non-exported state intact.
pub fn apply_backup_import(
    rules: &[BackupRuleRecord],
    whitelist_groups: &[BackupWhitelistRecord],
    config_entries: &[(String, String)],
) -> Result<(usize, usize, usize)> {
    apply_backup_import_with_attempts(rules, whitelist_groups, config_entries, &[])
}

pub fn apply_backup_import_with_attempts(
    rules: &[BackupRuleRecord],
    whitelist_groups: &[BackupWhitelistRecord],
    config_entries: &[(String, String)],
    open_attempts: &[BackupOpenAttemptRecord],
) -> Result<(usize, usize, usize)> {
    // Trusted clock: moving the system clock forward must not expire a ratchet during import.
    let now = crate::trusted_time::now_secs();
    {
        let conn = get_conn().lock();
        let tx = conn.unchecked_transaction()?;
        for rule in rules {
            let mode = if rule.mode.trim() == "PARENTAL" {
                "PARENTAL"
            } else {
                "SELF_CONTROL"
            };
            let target_type = if rule.target_type.trim().is_empty() {
                "APP"
            } else {
                rule.target_type.trim()
            };
            let blocked: i32 = if rule.is_blocked_completely { 1 } else { 0 };
            let quota = rule.daily_quota_seconds.max(0);
            let breath = crate::attempts::normalize_breath_seconds(rule.breath_seconds);
            tx.execute(
                "INSERT INTO rules (
                    entity_id, display_name, daily_quota_seconds, is_blocked_completely,
                    mode, updated_at_utc, target_type, pattern, weekend_quota_seconds, schedule_json,
                    reason, icon, breath_seconds
                 )
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                 -- A rule under an active ratchet may only be tightened by an import
                 -- (same promise as update_quota_ratchet): smaller quotas, never unblocked,
                 -- never shorter breath, and its matching (target/pattern/mode) and schedule are kept.
                 ON CONFLICT(entity_id) DO UPDATE SET
                    display_name = excluded.display_name,
                    daily_quota_seconds = CASE WHEN COALESCE(rules.ratchet_locked_until_utc, 0) > ?6
                        THEN MIN(rules.daily_quota_seconds, excluded.daily_quota_seconds)
                        ELSE excluded.daily_quota_seconds END,
                    is_blocked_completely = CASE WHEN COALESCE(rules.ratchet_locked_until_utc, 0) > ?6
                        THEN MAX(rules.is_blocked_completely, excluded.is_blocked_completely)
                        ELSE excluded.is_blocked_completely END,
                    mode = CASE WHEN COALESCE(rules.ratchet_locked_until_utc, 0) > ?6
                        THEN rules.mode ELSE excluded.mode END,
                    updated_at_utc = excluded.updated_at_utc,
                    target_type = CASE WHEN COALESCE(rules.ratchet_locked_until_utc, 0) > ?6
                        THEN rules.target_type ELSE excluded.target_type END,
                    pattern = CASE WHEN COALESCE(rules.ratchet_locked_until_utc, 0) > ?6
                        THEN rules.pattern ELSE excluded.pattern END,
                    weekend_quota_seconds = CASE WHEN COALESCE(rules.ratchet_locked_until_utc, 0) > ?6
                        THEN CASE WHEN rules.weekend_quota_seconds IS NULL
                                    THEN CASE WHEN excluded.weekend_quota_seconds IS NULL THEN NULL
                                         ELSE MIN(rules.daily_quota_seconds, excluded.weekend_quota_seconds) END
                                  WHEN excluded.weekend_quota_seconds IS NULL THEN rules.weekend_quota_seconds
                                  ELSE MIN(rules.weekend_quota_seconds, excluded.weekend_quota_seconds) END
                        ELSE excluded.weekend_quota_seconds END,
                    schedule_json = CASE WHEN COALESCE(rules.ratchet_locked_until_utc, 0) > ?6
                        THEN rules.schedule_json ELSE excluded.schedule_json END,
                    reason = excluded.reason,
                    icon = excluded.icon,
                    breath_seconds = CASE WHEN COALESCE(rules.ratchet_locked_until_utc, 0) > ?6
                        THEN MAX(COALESCE(rules.breath_seconds, 0), excluded.breath_seconds)
                        ELSE excluded.breath_seconds END",
                rusqlite::params![
                    rule.entity_id.trim(),
                    rule.display_name.trim(),
                    quota,
                    blocked,
                    mode,
                    now,
                    target_type,
                    rule.pattern,
                    rule.weekend_quota_seconds,
                    rule.schedule_json,
                    rule.reason,
                    rule.icon,
                    breath
                ],
            )?;
        }
        for attempt in open_attempts {
            if attempt.id.trim().is_empty()
                || attempt.entity.trim().is_empty()
                || attempt.rule_id.trim().is_empty()
                || !crate::attempts::is_valid_attempt_kind(attempt.kind.trim())
            {
                continue;
            }
            tx.execute(
                "INSERT OR IGNORE INTO open_attempts (id, entity, rule_id, kind, ts_utc, device_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![
                    attempt.id.trim(),
                    attempt.entity.trim(),
                    attempt.rule_id.trim(),
                    attempt.kind.trim(),
                    attempt.ts_utc,
                    attempt.device_id.trim(),
                ],
            )?;
        }
        for group in whitelist_groups {
            let created = if group.created_at_utc > 0 {
                group.created_at_utc
            } else {
                now
            };
            tx.execute(
                "INSERT INTO whitelist_groups (group_id, display_name, items, created_at_utc)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(group_id) DO UPDATE SET
                    display_name = excluded.display_name,
                    items = excluded.items",
                rusqlite::params![
                    group.group_id.trim(),
                    group.display_name.trim(),
                    group.items.trim(),
                    created
                ],
            )?;
        }
        for (key, value) in config_entries {
            tx.execute(
                "INSERT INTO app_config (key, value, updated_at_utc)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET
                    value = excluded.value,
                    updated_at_utc = excluded.updated_at_utc",
                rusqlite::params![key, value, now],
            )?;
        }
        tx.commit()?;
    }
    let _ = bump_state_revision();
    Ok((rules.len(), whitelist_groups.len(), config_entries.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_style_round_trips() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let temp_dir = std::env::temp_dir();
        let db_file = temp_dir.join(format!(
            "chronos_ui_style_test_{}.db",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let db_path = db_file.to_str().unwrap();

        assert!(init_db(db_path).is_ok());

        assert_eq!(get_ui_style(), "");
        assert!(set_ui_style("aurora"));
        assert_eq!(get_ui_style(), "aurora");

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn rules_created_at_migration_and_trigger_work() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let temp_dir = std::env::temp_dir();
        let db_file = temp_dir.join(format!(
            "chronos_rules_created_at_test_{}.db",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let db_path = db_file.to_str().unwrap();

        // Simulate legacy DB created without created_at_utc column.
        {
            let legacy = Connection::open(db_path).unwrap();
            legacy
                .execute_batch(
                    "CREATE TABLE rules (
                        entity_id TEXT PRIMARY KEY,
                        display_name TEXT NOT NULL,
                        daily_quota_seconds INTEGER NOT NULL,
                        is_blocked_completely INTEGER NOT NULL DEFAULT 0,
                        mode TEXT NOT NULL,
                        ratchet_locked_until_utc INTEGER,
                        updated_at_utc INTEGER NOT NULL
                    );
                    INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc)
                    VALUES ('legacy_rule', 'Legacy', 3600, 'SELF_CONTROL', 100);",
                )
                .unwrap();
        }

        // First init migrates legacy DB; second init is idempotent.
        assert!(init_db(db_path).is_ok());
        assert!(init_db(db_path).is_ok());

        let conn_mtx = get_conn();
        let conn = conn_mtx.lock();

        // Legacy rule remains 0 (applies to all history).
        let legacy_created: i64 = conn
            .query_row(
                "SELECT created_at_utc FROM rules WHERE entity_id = 'legacy_rule'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(legacy_created, 0);

        // New rule inserted without created_at_utc gets populated via trigger.
        conn.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc)
             VALUES ('new_rule', 'New', 1800, 'SELF_CONTROL', 1764180000)
             ON CONFLICT(entity_id) DO UPDATE SET
                daily_quota_seconds = excluded.daily_quota_seconds,
                updated_at_utc = excluded.updated_at_utc",
            [],
        )
        .unwrap();
        let created_first: i64 = conn
            .query_row(
                "SELECT created_at_utc FROM rules WHERE entity_id = 'new_rule'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(created_first, 1764180000);

        // Upsert updating the same rule preserves original created_at_utc.
        conn.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc)
             VALUES ('new_rule', 'New Updated', 900, 'SELF_CONTROL', 1764266400)
             ON CONFLICT(entity_id) DO UPDATE SET
                display_name = excluded.display_name,
                daily_quota_seconds = excluded.daily_quota_seconds,
                updated_at_utc = excluded.updated_at_utc",
            [],
        )
        .unwrap();
        let created_after_update: i64 = conn
            .query_row(
                "SELECT created_at_utc FROM rules WHERE entity_id = 'new_rule'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(created_after_update, 1764180000);

        // Rule inserted with updated_at_utc = 0 falls back to strftime('%s','now').
        conn.execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc)
             VALUES ('zero_upd', 'ZeroUpd', 600, 'SELF_CONTROL', 0)",
            [],
        )
        .unwrap();
        let zero_upd_created: i64 = conn
            .query_row(
                "SELECT created_at_utc FROM rules WHERE entity_id = 'zero_upd'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(zero_upd_created > 1_700_000_000);

        drop(conn);
        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn primary_language_defaults_to_english_and_persists() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let temp_dir = std::env::temp_dir();
        let db_file = temp_dir.join(format!(
            "chronos_lang_default_test_{}.db",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let db_path = db_file.to_str().unwrap();

        assert!(init_db(db_path).is_ok());
        assert_eq!(get_primary_language(), "en-US");
        assert_eq!(primary_language_or_default(false, None), "en-US");
        assert_eq!(normalize_primary_language(""), "en-US");

        // Even with no primary_language row in app_config, default is en-US
        {
            let conn = get_conn().lock();
            conn.execute("DELETE FROM app_config WHERE key = 'primary_language'", [])
                .unwrap();
        }
        assert_eq!(get_primary_language(), "en-US");

        // Explicit choice persists across reopen
        assert_eq!(set_primary_language("zh-Hant").unwrap(), "zh-Hant");
        assert!(init_db(db_path).is_ok());
        assert_eq!(get_primary_language(), "zh-Hant");

        let _ = std::fs::remove_file(db_file);
    }

    #[test]
    fn analytics_top_entities_excludes_future_and_respects_midnight() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let db_file = std::env::temp_dir().join(format!(
            "chronos_analytics_midnight_e2_{}.db",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let db_path = db_file.to_str().unwrap();
        init_db(db_path).unwrap();

        crate::engine::save_rule(
            "r_mid",
            "Midnight Rule",
            3600,
            "SELF_CONTROL",
            "APP",
            "notepad",
            None,
            None,
        )
        .unwrap();

        let now = crate::trusted_time::now_secs();
        let (_, today_end, _) = {
            let conn = get_conn().lock();
            local_day_bounds_and_date(&conn, now)
        };

        {
            let conn = get_conn().lock();
            // Ends at 23:59:59 of today -> inside today.
            conn.execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                 VALUES ('u_2359', 'r_mid', 'dev1', ?1, ?2, 0)",
                [today_end - 11, today_end - 1],
            )
            .unwrap();
            // Starts at 00:00:00 of tomorrow -> outside today.
            conn.execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                 VALUES ('u_0000', 'r_mid', 'dev1', ?1, ?2, 0)",
                [today_end, today_end + 60],
            )
            .unwrap();
            // D+2 -> outside today.
            conn.execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                 VALUES ('u_d2', 'r_mid', 'dev1', ?1, ?2, 0)",
                [today_end + 86_400 + 100, today_end + 86_400 + 400],
            )
            .unwrap();
        }

        let summary = get_analytics_summary().unwrap();
        let top = summary
            .top_entities_7d
            .iter()
            .find(|e| e.entity_id == "r_mid")
            .map(|e| e.consumed_seconds)
            .unwrap_or(0);
        let _ = std::fs::remove_file(db_file);
        assert_eq!(top, 10, "apenas intervalo de hoje (até 23:59:59) deve entrar");
    }

    fn make_temp_test_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "chronos_e1_{}_{}_{}",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn populate_large_db(db_path: &std::path::Path, custom_table_only: bool) {
        let conn = Connection::open(db_path).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS filler (id INTEGER PRIMARY KEY, payload TEXT NOT NULL);",
        )
        .unwrap();
        if !custom_table_only {
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS rules (
                    entity_id TEXT PRIMARY KEY,
                    display_name TEXT NOT NULL,
                    daily_quota_seconds INTEGER NOT NULL,
                    is_blocked_completely INTEGER NOT NULL DEFAULT 0,
                    mode TEXT NOT NULL,
                    ratchet_locked_until_utc INTEGER,
                    updated_at_utc INTEGER NOT NULL,
                    target_type TEXT NOT NULL DEFAULT 'APP',
                    pattern TEXT,
                    reason TEXT,
                    icon TEXT,
                    breath_seconds INTEGER NOT NULL DEFAULT 0,
                    created_at_utc INTEGER NOT NULL DEFAULT 0,
                    device_scope_json TEXT
                );",
            )
            .unwrap();
        }
        let tx = conn.unchecked_transaction().unwrap();
        let big_str = "x".repeat(1000);
        for i in 0..4500 {
            tx.execute(
                "INSERT INTO filler (id, payload) VALUES (?1, ?2)",
                rusqlite::params![i, big_str],
            )
            .unwrap();
        }
        tx.commit().unwrap();
        let _: (i32, i32, i32) = conn
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        conn.execute_batch("PRAGMA journal_mode = DELETE;").unwrap();
    }

    #[test]
    fn e1_1_truncated_valid_db_is_corrupt_bytes_identical_no_tables_created() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = make_temp_test_dir("t1");
        let db_file = dir.join("chronos.db");
        populate_large_db(&db_file, true);
        let orig_len = std::fs::metadata(&db_file).unwrap().len();
        assert!(orig_len > 4_000_000, "expected >4MB db, got {orig_len}");

        let f = std::fs::OpenOptions::new().write(true).open(&db_file).unwrap();
        f.set_len(2_000_000).unwrap();
        drop(f);

        let before = std::fs::read(&db_file).unwrap();
        let res = init_db(db_file.to_str().unwrap());
        assert!(
            matches!(res, Err(DbInitError::Corrupt(_))),
            "expected DbInitError::Corrupt, got {res:?}"
        );
        assert!(matches!(current_db_health(), DbHealth::Corrupt(_)));
        let after = std::fs::read(&db_file).unwrap();
        assert_eq!(before, after, "corrupt db bytes must remain identical");

        // Verify no Chronos tables were injected into the truncated DB
        let ro = Connection::open_with_flags(
            &db_file,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        );
        if let Ok(conn) = ro {
            let count: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='app_config'",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            assert_eq!(count, 0, "init_db must not create tables on corrupt db");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn e1_2_zero_byte_db_is_corrupt() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = make_temp_test_dir("t2");
        let db_file = dir.join("chronos-dev.db");
        std::fs::write(&db_file, b"").unwrap();

        let res = init_db(db_file.to_str().unwrap());
        assert!(
            matches!(res, Err(DbInitError::Corrupt(_))),
            "expected Corrupt for 0-byte db, got {res:?}"
        );
        assert!(matches!(current_db_health(), DbHealth::Corrupt(_)));
        assert_eq!(std::fs::metadata(&db_file).unwrap().len(), 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn e1_3_non_sqlite_text_or_png_is_corrupt() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = make_temp_test_dir("t3");

        let txt_db = dir.join("chronos.db");
        let txt_bytes = b"not a sqlite database at all - plain text";
        std::fs::write(&txt_db, txt_bytes).unwrap();
        let res_txt = init_db(txt_db.to_str().unwrap());
        assert!(
            matches!(res_txt, Err(DbInitError::Corrupt(_))),
            "expected Corrupt for text file, got {res_txt:?}"
        );
        assert!(matches!(current_db_health(), DbHealth::Corrupt(_)));
        assert_eq!(std::fs::read(&txt_db).unwrap(), txt_bytes);

        let png_db = dir.join("chronos-dev.db");
        let png_bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01";
        std::fs::write(&png_db, png_bytes).unwrap();
        let res_png = init_db(png_db.to_str().unwrap());
        assert!(
            matches!(res_png, Err(DbInitError::Corrupt(_))),
            "expected Corrupt for PNG file, got {res_png:?}"
        );
        assert!(matches!(current_db_health(), DbHealth::Corrupt(_)));
        assert_eq!(std::fs::read(&png_db).unwrap(), png_bytes);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn e1_4_missing_db_diagnosed_missing_and_creates_normally() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = make_temp_test_dir("t4");
        let db_file = dir.join("chronos.db");
        assert!(!db_file.exists());

        init_db(db_file.to_str().unwrap()).expect("missing db should initialize normally");
        assert_eq!(current_db_health(), DbHealth::Missing);
        assert!(db_file.exists());

        crate::engine::save_rule(
            "r_new",
            "New Rule",
            600,
            "SELF_CONTROL",
            "APP",
            "app.exe",
            None,
            None,
        )
        .unwrap();
        assert_eq!(get_all_rules_for_backup().len(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn e1_5_ok_db_creates_daily_backup_once_per_day_and_rotates_max_two() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = make_temp_test_dir("t5");
        let db_file = dir.join("chronos.db");
        let (bak, bak1) = backup_paths_for(&db_file);

        // First open: Missing -> creates DB
        init_db(db_file.to_str().unwrap()).unwrap();
        assert_eq!(current_db_health(), DbHealth::Missing);
        crate::engine::save_rule(
            "r1",
            "Rule 1",
            300,
            "SELF_CONTROL",
            "APP",
            "a.exe",
            None,
            None,
        )
        .unwrap();

        // Second open: Ok -> creates .bak
        init_db(db_file.to_str().unwrap()).unwrap();
        assert_eq!(current_db_health(), DbHealth::Ok);
        assert!(bak.exists(), ".bak must be created on Ok open");
        assert!(!bak1.exists(), ".bak.1 must not exist after first backup");
        let bak_day1 = std::fs::read(&bak).unwrap();

        // Modify DB and reopen same day -> .bak must NOT be recopied
        crate::engine::save_rule(
            "r2",
            "Rule 2",
            600,
            "SELF_CONTROL",
            "APP",
            "b.exe",
            None,
            None,
        )
        .unwrap();
        init_db(db_file.to_str().unwrap()).unwrap();
        assert_eq!(current_db_health(), DbHealth::Ok);
        assert_eq!(
            std::fs::read(&bak).unwrap(),
            bak_day1,
            "second open on same day must not recopy .bak"
        );
        assert!(!bak1.exists());

        // Next day -> rotates day1 to .bak.1 and creates new .bak
        let now = crate::trusted_time::now_secs();
        let tomorrow = now + 86_400;
        {
            let conn = get_conn().lock();
            assert!(maybe_create_daily_backup_at(&conn, &db_file, tomorrow).unwrap());
        }
        assert!(bak.exists());
        assert!(bak1.exists());
        assert_eq!(std::fs::read(&bak1).unwrap(), bak_day1);
        let bak_day2 = std::fs::read(&bak).unwrap();
        assert_ne!(bak_day2, bak_day1);

        // Day after -> max 2 copies (.bak and .bak.1, no .bak.2)
        let day3 = tomorrow + 86_400;
        {
            let conn = get_conn().lock();
            assert!(maybe_create_daily_backup_at(&conn, &db_file, day3).unwrap());
        }
        assert_eq!(std::fs::read(&bak1).unwrap(), bak_day2);
        let mut bak2 = db_file.as_os_str().to_os_string();
        bak2.push(".bak.2");
        assert!(!std::path::PathBuf::from(bak2).exists(), "max 2 backup copies");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn e1_6_corrupt_db_keeps_existing_backups_untouched() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = make_temp_test_dir("t6");
        let db_file = dir.join("chronos.db");
        let (bak, bak1) = backup_paths_for(&db_file);

        init_db(db_file.to_str().unwrap()).unwrap();
        let bak_bytes = b"backup-primary-sentinel-bytes";
        let bak1_bytes = b"backup-secondary-sentinel-bytes";
        std::fs::write(&bak, bak_bytes).unwrap();
        std::fs::write(&bak1, bak1_bytes).unwrap();

        // Corrupt main DB
        std::fs::write(&db_file, b"corrupt-content").unwrap();
        let res = init_db(db_file.to_str().unwrap());
        assert!(matches!(res, Err(DbInitError::Corrupt(_))));

        assert_eq!(std::fs::read(&bak).unwrap(), bak_bytes);
        assert_eq!(std::fs::read(&bak1).unwrap(), bak1_bytes);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn e1_7_truncated_db_with_leftover_wal_is_corrupt_and_wal_intact() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = make_temp_test_dir("t7");
        let db_file = dir.join("chronos.db");
        let mut wal_os = db_file.as_os_str().to_os_string();
        wal_os.push("-wal");
        let wal_file = std::path::PathBuf::from(wal_os);

        // Build >4MB DB and leave WAL non-empty
        {
            let conn = Connection::open(&db_file).unwrap();
            conn.execute_batch(
                "PRAGMA journal_mode = WAL;
                 CREATE TABLE filler (id INTEGER PRIMARY KEY, payload TEXT NOT NULL);",
            )
            .unwrap();
            let big = "y".repeat(1000);
            let tx = conn.unchecked_transaction().unwrap();
            for i in 0..4500 {
                tx.execute(
                    "INSERT INTO filler (id, payload) VALUES (?1, ?2)",
                    rusqlite::params![i, big],
                )
                .unwrap();
            }
            tx.commit().unwrap();
            // Checkpoint once so main DB is >4MB, then write more into WAL without checkpointing
            let _: (i32, i32, i32) = conn
                .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })
                .unwrap();
            conn.execute_batch("PRAGMA wal_autocheckpoint = 0;").unwrap();
            for i in 4500..4520 {
                conn.execute(
                    "INSERT INTO filler (id, payload) VALUES (?1, ?2)",
                    rusqlite::params![i, big],
                )
                .unwrap();
            }
            assert!(wal_file.exists() && std::fs::metadata(&wal_file).unwrap().len() > 0);
            // Copy WAL aside before dropping conn (since clean close checkpoints WAL)
            let wal_copy = std::fs::read(&wal_file).unwrap();
            drop(conn);
            std::fs::write(&wal_file, &wal_copy).unwrap();
        }

        let f = std::fs::OpenOptions::new().write(true).open(&db_file).unwrap();
        f.set_len(2_000_000).unwrap();
        drop(f);

        let db_before = std::fs::read(&db_file).unwrap();
        let wal_before = std::fs::read(&wal_file).unwrap();

        let res = init_db(db_file.to_str().unwrap());
        assert!(
            matches!(res, Err(DbInitError::Corrupt(_))),
            "expected Corrupt with leftover WAL, got {res:?}"
        );
        assert_eq!(std::fs::read(&db_file).unwrap(), db_before);
        assert_eq!(std::fs::read(&wal_file).unwrap(), wal_before);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn e1_8_restore_database_from_backup_cases() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = make_temp_test_dir("t8");
        let db_file = dir.join("chronos-dev.db");
        let (bak, bak1) = backup_paths_for(&db_file);

        // Case A: .bak ok -> damaged becomes .corrupt-<stamp>, rules restored from .bak
        init_db(db_file.to_str().unwrap()).unwrap();
        crate::engine::save_rule(
            "r_bak",
            "Rule From Bak",
            900,
            "SELF_CONTROL",
            "APP",
            "bak.exe",
            None,
            None,
        )
        .unwrap();
        init_db(db_file.to_str().unwrap()).unwrap(); // creates .bak with r_bak
        assert!(bak.exists());

        // Close any DB_CONN handle on db_file before corrupting on Windows-like semantics
        if let Some(c) = DB_CONN.get() {
            *c.lock() = Connection::open_in_memory().unwrap();
        }
        let corrupt_bytes = b"corrupted-main-db-bytes";
        std::fs::write(&db_file, corrupt_bytes).unwrap();
        assert!(matches!(
            init_db(db_file.to_str().unwrap()),
            Err(DbInitError::Corrupt(_))
        ));

        restore_database_from_backup().expect("restore from valid .bak must succeed");
        assert_eq!(current_db_health(), DbHealth::Ok);
        let rules = get_all_rules_for_backup();
        assert!(rules.iter().any(|r| r.entity_id == "r_bak"));

        // Verify .corrupt-<AAAAMMDD-HHMM> exists with original corrupt bytes
        let corrupt_entries: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".corrupt-"))
            .collect();
        assert_eq!(corrupt_entries.len(), 1);
        let corrupt_name = corrupt_entries[0].file_name().to_string_lossy().to_string();
        let stamp_part = corrupt_name.split(".corrupt-").nth(1).unwrap();
        assert_eq!(stamp_part.len(), 13, "expected AAAAMMDD-HHMM, got {stamp_part}");
        assert_eq!(std::fs::read(corrupt_entries[0].path()).unwrap(), corrupt_bytes);

        // Case B: .bak bad, .bak.1 ok -> restores from .bak.1
        if let Some(c) = DB_CONN.get() {
            *c.lock() = Connection::open_in_memory().unwrap();
        }
        // Create a separate valid DB for .bak.1 containing r_bak1
        let seed_db = dir.join("seed_bak1.db");
        init_db(seed_db.to_str().unwrap()).unwrap();
        crate::engine::save_rule(
            "r_bak1",
            "Rule From Bak1",
            1200,
            "SELF_CONTROL",
            "APP",
            "bak1.exe",
            None,
            None,
        )
        .unwrap();
        {
            let conn = get_conn().lock();
            let _ = std::fs::remove_file(&bak1);
            conn.execute("VACUUM INTO ?1", [bak1.to_str().unwrap()]).unwrap();
        }
        if let Some(c) = DB_CONN.get() {
            *c.lock() = Connection::open_in_memory().unwrap();
        }
        std::fs::write(&bak, b"bad-bak").unwrap();
        std::fs::write(&db_file, b"corrupt-again").unwrap();
        assert!(matches!(
            init_db(db_file.to_str().unwrap()),
            Err(DbInitError::Corrupt(_))
        ));

        restore_database_from_backup().expect("restore should fall back to valid .bak.1");
        let rules_b = get_all_rules_for_backup();
        assert!(rules_b.iter().any(|r| r.entity_id == "r_bak1"));

        // Case C: neither .bak nor .bak.1 valid -> error, nothing renamed
        if let Some(c) = DB_CONN.get() {
            *c.lock() = Connection::open_in_memory().unwrap();
        }
        std::fs::write(&bak, b"bad-bak").unwrap();
        std::fs::write(&bak1, b"bad-bak1").unwrap();
        let still_corrupt = b"still-corrupt-do-not-rename";
        std::fs::write(&db_file, still_corrupt).unwrap();
        assert!(matches!(
            init_db(db_file.to_str().unwrap()),
            Err(DbInitError::Corrupt(_))
        ));

        let corrupt_count_before = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".corrupt-"))
            .count();
        let err_c = restore_database_from_backup();
        assert!(
            matches!(err_c, Err(DbInitError::NoValidBackup(_))),
            "expected NoValidBackup, got {err_c:?}"
        );
        assert_eq!(std::fs::read(&db_file).unwrap(), still_corrupt);
        let corrupt_count_after = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".corrupt-"))
            .count();
        assert_eq!(corrupt_count_before, corrupt_count_after);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn e1_9_daily_backup_rolls_over_at_local_midnight_235959_to_000000() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = make_temp_test_dir("t9");
        let db_file = dir.join("chronos.db");
        let (bak, bak1) = backup_paths_for(&db_file);

        init_db(db_file.to_str().unwrap()).unwrap();
        let now = crate::trusted_time::now_secs();
        let (_, today_end, _) = {
            let conn = get_conn().lock();
            local_day_bounds_and_date(&conn, now)
        };
        let ts_235959 = today_end - 1;
        let ts_000000 = today_end;

        {
            let conn = get_conn().lock();
            assert!(maybe_create_daily_backup_at(&conn, &db_file, ts_235959).unwrap());
            assert!(bak.exists());
            assert!(!bak1.exists());
            assert!(!maybe_create_daily_backup_at(&conn, &db_file, ts_235959).unwrap());
            assert!(maybe_create_daily_backup_at(&conn, &db_file, ts_000000).unwrap());
            assert!(bak.exists());
            assert!(bak1.exists());
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn e2_6_start_fresh_database_archives_corrupt_creates_new_keeps_bak() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        struct ClearProtEnvGuard {
            prev_vault: Option<std::ffi::OsString>,
            prev_prog_data: Option<std::ffi::OsString>,
            prev_dev: bool,
        }
        impl Drop for ClearProtEnvGuard {
            fn drop(&mut self) {
                crate::profile::set_dev(self.prev_dev);
                match &self.prev_vault {
                    Some(v) => unsafe { std::env::set_var("CHRONOS_VAULT_DIR", v) },
                    None => unsafe { std::env::remove_var("CHRONOS_VAULT_DIR") },
                }
                match &self.prev_prog_data {
                    Some(v) => unsafe { std::env::set_var("CHRONOS_PROGRAM_DATA_DIR", v) },
                    None => unsafe { std::env::remove_var("CHRONOS_PROGRAM_DATA_DIR") },
                }
            }
        }
        let _env_guard = ClearProtEnvGuard {
            prev_vault: std::env::var_os("CHRONOS_VAULT_DIR"),
            prev_prog_data: std::env::var_os("CHRONOS_PROGRAM_DATA_DIR"),
            prev_dev: crate::profile::is_dev(),
        };
        crate::profile::set_dev(false);
        unsafe { std::env::remove_var("CHRONOS_VAULT_DIR") };
        unsafe { std::env::remove_var("CHRONOS_PROGRAM_DATA_DIR") };
        let _pipe_guard = crate::platform::windows::guard::GuardPipeQueryGuard::set(Ok(
            crate::platform::windows::guard::GuardStatusPayload {
                running: true,
                anti_cheat_active: false,
                anti_cheat_mode: Some("OFF".to_string()),
                ..Default::default()
            },
        ));

        let dir = make_temp_test_dir("e2_t6");
        let db_file = dir.join("chronos.db");
        let (bak, bak1) = backup_paths_for(&db_file);

        let bak_bytes = b"sentinel-bak-bytes";
        let bak1_bytes = b"sentinel-bak1-bytes";
        std::fs::write(&bak, bak_bytes).unwrap();
        std::fs::write(&bak1, bak1_bytes).unwrap();

        let corrupt_bytes = b"corrupt-original-bytes-12345";
        std::fs::write(&db_file, corrupt_bytes).unwrap();
        assert!(matches!(
            init_db(db_file.to_str().unwrap()),
            Err(DbInitError::Corrupt(_))
        ));

        let archived = start_fresh_database_at(&db_file).expect("start_fresh_database must succeed");
        assert!(archived.contains(".corrupt-"));
        assert_eq!(std::fs::read(&archived).unwrap(), corrupt_bytes);

        // Fresh DB started as Missing -> now Ok
        assert_eq!(current_db_health(), DbHealth::Missing);
        assert_eq!(diagnose_db_file(&db_file), DbHealth::Ok);
        assert_eq!(std::fs::read(&bak).unwrap(), bak_bytes);
        assert_eq!(std::fs::read(&bak1).unwrap(), bak1_bytes);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn e2_7_database_backup_info_picks_newest_valid_or_none() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = make_temp_test_dir("e2_t7");
        let db_file = dir.join("chronos.db");
        let (bak, bak1) = backup_paths_for(&db_file);

        // Neither exists -> None
        assert_eq!(database_backup_info_at(&db_file), None);

        // Create a valid DB file to copy into .bak.1
        init_db(db_file.to_str().unwrap()).unwrap();
        {
            let conn = get_conn().lock();
            conn.execute("VACUUM INTO ?1", [bak1.to_str().unwrap()]).unwrap();
        }
        if let Some(c) = DB_CONN.get() {
            *c.lock() = Connection::open_in_memory().unwrap();
        }
        std::fs::write(&bak, b"invalid-bak-bytes").unwrap();

        let info = database_backup_info_at(&db_file).expect("must fall back to valid .bak.1");
        assert!(info.contains(".bak.1"), "expected .bak.1 in '{info}'");

        // Both invalid -> None
        std::fs::write(&bak1, b"invalid-bak1-bytes").unwrap();
        assert_eq!(database_backup_info_at(&db_file), None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")] // testa state_path do cofre Linux (Windows usa pipe/Guard e tem testes em windows_guard)
    #[test]
    fn e3a_5_start_fresh_refuses_when_protected_and_keeps_corrupt_file_intact() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = make_temp_test_dir("e3a_t5");
        let db_file = dir.join("chronos.db");
        let vault_dir = dir.join("vault");

        struct VaultEnvGuard(Option<std::ffi::OsString>);
        impl Drop for VaultEnvGuard {
            fn drop(&mut self) {
                match &self.0 {
                    Some(v) => unsafe { std::env::set_var("CHRONOS_VAULT_DIR", v) },
                    None => unsafe { std::env::remove_var("CHRONOS_VAULT_DIR") },
                }
            }
        }
        let _vault_guard = VaultEnvGuard(std::env::var_os("CHRONOS_VAULT_DIR"));
        unsafe { std::env::set_var("CHRONOS_VAULT_DIR", &vault_dir) };

        let user = crate::vault::current_user();
        let state_file = crate::vault::state_path(&user);
        std::fs::create_dir_all(state_file.parent().unwrap()).unwrap();
        let state_json = r#"{
            "snapshot": {
                "config": {
                    "anti_cheat_mode": "CHALLENGE"
                }
            }
        }"#;
        std::fs::write(&state_file, state_json).unwrap();

        let corrupt_bytes = b"corrupt-db-must-stay-intact-bytes";
        std::fs::write(&db_file, corrupt_bytes).unwrap();

        let res = start_fresh_database_at(&db_file);
        assert!(res.is_err(), "start_fresh_database must refuse when protection is active, got {res:?}");
        assert_eq!(std::fs::read(&db_file).unwrap(), corrupt_bytes);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")] // testa state_path e tamper_log_path do cofre Linux (Android não grava tamper aqui; W usa Guard)
    #[test]
    fn e3a_8_db_corrupt_tamper_logged_once_per_opening() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = make_temp_test_dir("e3a_t8");
        let db_name = if crate::profile::is_dev() {
            "chronos-dev.db"
        } else {
            "chronos.db"
        };
        let db_file = dir.join(db_name);
        let vault_dir = dir.join("vault");

        struct VaultEnvGuard(Option<std::ffi::OsString>);
        impl Drop for VaultEnvGuard {
            fn drop(&mut self) {
                match &self.0 {
                    Some(v) => unsafe { std::env::set_var("CHRONOS_VAULT_DIR", v) },
                    None => unsafe { std::env::remove_var("CHRONOS_VAULT_DIR") },
                }
                crate::reset_db_corrupt_tamper_logged();
            }
        }
        let _vault_guard = VaultEnvGuard(std::env::var_os("CHRONOS_VAULT_DIR"));
        unsafe { std::env::set_var("CHRONOS_VAULT_DIR", &vault_dir) };
        crate::reset_db_corrupt_tamper_logged();

        let user = crate::vault::current_user();
        let state_file = crate::vault::state_path(&user);
        std::fs::create_dir_all(state_file.parent().unwrap()).unwrap();
        std::fs::write(
            &state_file,
            r#"{"snapshot":{"config":{"anti_cheat_mode":"CHALLENGE"}}}"#,
        )
        .unwrap();
        std::fs::write(&db_file, b"corrupt-db-bytes").unwrap();

        // Simulate 2 openings / retries while DB stays corrupt
        assert!(!crate::api::simple::setup_database(
            dir.to_string_lossy().into_owned()
        ));
        assert!(!crate::api::simple::setup_database(
            dir.to_string_lossy().into_owned()
        ));

        let log_path = crate::vault::tamper_log_path(&user);
        let content = std::fs::read_to_string(&log_path).expect("tamper.log must exist");
        let lines: Vec<&str> = content.lines().filter(|l| !l.trim().is_empty()).collect();
        assert_eq!(lines.len(), 1, "expected exactly 1 tamper line, got {lines:?}");
        let events = crate::vault::read_tamper_events_from(&log_path, 10);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, "db_corrupt");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn e3b3_r2_restore_retries_on_sharing_violation_with_holder() {
        use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
        use std::sync::Arc;

        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        struct HeldPathGuard;
        impl Drop for HeldPathGuard {
            fn drop(&mut self) {
                set_test_held_path(None);
            }
        }
        let _held_guard = HeldPathGuard;

        let dir = make_temp_test_dir("e3b3_r2");
        let db_file = dir.join("chronos-dev.db");
        init_db(db_file.to_str().unwrap()).unwrap();
        crate::engine::save_rule(
            "r_e3b3_r2",
            "Rule R2",
            900,
            "SELF_CONTROL",
            "APP",
            "calc.exe",
            None,
            None,
        )
        .unwrap();
        init_db(db_file.to_str().unwrap()).unwrap(); // creates .bak

        if let Some(c) = DB_CONN.get() {
            *c.lock() = Connection::open_in_memory().unwrap();
        }
        std::fs::write(&db_file, b"corrupt-r2-db").unwrap();
        assert!(matches!(
            init_db(db_file.to_str().unwrap()),
            Err(DbInitError::Corrupt(_))
        ));

        let spawn_holder = |path: std::path::PathBuf, hold_ms: u64| {
            let acquired = Arc::new(AtomicBool::new(false));
            let acquired_bg = Arc::clone(&acquired);
            let handle = std::thread::spawn(move || {
                #[cfg(windows)]
                let _file = {
                    use std::os::windows::fs::OpenOptionsExt;
                    // FILE_SHARE_READ | FILE_SHARE_WRITE (without FILE_SHARE_DELETE)
                    std::fs::OpenOptions::new()
                        .read(true)
                        .share_mode(0x1 | 0x2)
                        .open(&path)
                        .expect("open held file on windows")
                };
                #[cfg(not(windows))]
                let _file = std::fs::File::open(&path).expect("open held file");
                set_test_held_path(Some(path));
                acquired_bg.store(true, AtomicOrdering::SeqCst);
                std::thread::sleep(std::time::Duration::from_millis(hold_ms));
                set_test_held_path(None);
            });
            while !acquired.load(AtomicOrdering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            handle
        };

        // Without retry: fails immediately with os error 32 while held for 300 ms
        let h1 = spawn_holder(db_file.clone(), 300);
        let no_retry_res = restore_database_from_backup_at_with_retry_budget(
            &db_file,
            std::time::Duration::ZERO,
        );
        h1.join().unwrap();
        match no_retry_res {
            Err(DbInitError::Io(e)) => assert_eq!(e.raw_os_error(), Some(32)),
            other => panic!("expected os error 32 without retry, got {other:?}"),
        }

        // With retry (production restore_database_from_backup_at): succeeds once 300 ms holder releases
        let h2 = spawn_holder(db_file.clone(), 300);
        let retry_res = restore_database_from_backup_at(&db_file);
        h2.join().unwrap();
        retry_res.expect("restore with retry must succeed after 300 ms holder releases");
        assert_eq!(current_db_health(), DbHealth::Ok);
        assert!(get_all_rules_for_backup()
            .iter()
            .any(|r| r.entity_id == "r_e3b3_r2"));

        // Exhausted retry budget still returns os error 32 without hanging
        if let Some(c) = DB_CONN.get() {
            *c.lock() = Connection::open_in_memory().unwrap();
        }
        std::fs::write(&db_file, b"corrupt-r2-again").unwrap();
        let h3 = spawn_holder(db_file.clone(), 350);
        let budget_res = restore_database_from_backup_at_with_retry_budget(
            &db_file,
            std::time::Duration::from_millis(120),
        );
        h3.join().unwrap();
        match budget_res {
            Err(DbInitError::Io(e)) => assert_eq!(e.raw_os_error(), Some(32)),
            other => panic!("expected os error 32 after retry budget exhausted, got {other:?}"),
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn tz_lock_e3b1_6_analytics_summary_weekday_follows_locked_tz() {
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
                crate::trusted_time::clear_runtime_offset();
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
        let dir = std::env::temp_dir().join(format!("chronos_e3b1_db_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_file = dir.join("chronos.db");
        init_db(db_file.to_str().unwrap()).unwrap();

        set_config(crate::locked_tz::CONFIG_KEY, "America/Sao_Paulo").unwrap();
        crate::locked_tz::set_cache_for_test(
            jiff::tz::TimeZone::get("America/Sao_Paulo").unwrap(),
        );

        // Monday 2026-12-07 22:00 SP = Tuesday 2026-12-08 01:00 UTC (Lisbon is Tuesday!)
        let mon_2200_sp = jiff::civil::date(2026, 12, 8)
            .at(1, 0, 0, 0)
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .unwrap()
            .timestamp()
            .as_second();
        let sys_now = crate::trusted_time::system_now_secs();
        crate::trusted_time::set_runtime_offset(mon_2200_sp - sys_now);

        let summary = get_analytics_summary().unwrap();
        let stamp = format_local_backup_stamp(mon_2200_sp);
        let hm = format_local_datetime_hm(mon_2200_sp);
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(summary.daily_breakdown_7d.len(), 7);
        assert_eq!(summary.daily_breakdown_7d[6].day_label, "Hoje");
        assert_eq!(summary.daily_breakdown_7d[6].date_str, "07/12");
        assert_eq!(summary.daily_breakdown_7d[5].day_label, "Dom");
        assert_eq!(summary.daily_breakdown_7d[5].date_str, "06/12");
        assert_eq!(stamp, "20261207-2200");
        assert_eq!(hm, "07/12/2026 22:00");
    }
}
