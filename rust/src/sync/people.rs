//! MULTI M3-1 (spec `docs/superpowers/specs/2026-12-16-multi-m3-familia.md`): pessoas da família.
//!
//! Uma pessoa (dependente ou responsável) agrupa aparelhos pareados (`paired_devices.person_id`).
//! Decisão do usuário (D3, 16/12): nada é migrado sozinho — aparelho sem pessoa fica em "sem pessoa"
//! até o usuário criar a pessoa e mover o aparelho. D2: aparelho revogado aparece como desconectado e
//! pode ser excluído de vez (aparelho ativo não).

use rusqlite::{params, Connection, OptionalExtension};

pub const ROLE_DEPENDENT: &str = "DEPENDENTE";
pub const ROLE_GUARDIAN: &str = "RESPONSAVEL";
pub const MAX_NAME_CHARS: usize = 60;

/// Cores dos avatares (fundo, texto), na ordem de criação.
pub const AVATAR_COLORS: &[(&str, &str)] = &[
    ("#2a2140", "#c4b5fd"),
    ("#3a2a14", "#f0b44c"),
    ("#1d2a3f", "#79c0ff"),
    ("#12322d", "#5eead4"),
    ("#3a1d2a", "#f78fb3"),
    ("#2a3014", "#b5e655"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeopleError {
    EmptyName,
    NameTooLong,
    DuplicateName,
    InvalidRole,
    PersonNotFound,
    DeviceNotFound,
    DeviceStillActive,
    /// D4: responsável com aparelho ativo só sai por conta própria.
    GuardianHasDevice,
    Db(String),
}

impl From<rusqlite::Error> for PeopleError {
    fn from(e: rusqlite::Error) -> Self {
        PeopleError::Db(e.to_string())
    }
}

impl PeopleError {
    /// Mensagem em pt (traduzida na borda da API por `i18n::tr_msg`).
    pub fn message(&self) -> String {
        match self {
            PeopleError::EmptyName => "Digite um nome.".into(),
            PeopleError::NameTooLong => format!("O nome pode ter até {MAX_NAME_CHARS} caracteres."),
            PeopleError::DuplicateName => "Já existe uma pessoa com esse nome.".into(),
            PeopleError::InvalidRole => "Papel inválido.".into(),
            PeopleError::PersonNotFound => "Pessoa não encontrada.".into(),
            PeopleError::DeviceNotFound => "Aparelho não encontrado.".into(),
            PeopleError::DeviceStillActive => "Só dá para excluir um aparelho desconectado.".into(),
            PeopleError::GuardianHasDevice => "Um responsável só sai da família por conta própria.".into(),
            PeopleError::Db(e) => format!("Erro no banco: {e}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceView {
    pub device_id: String,
    pub name: String,
    pub platform: String,
    pub kind: String,
    pub last_seen_utc: i64,
    /// Revogado (D2): aparece como "desconectado" com Reconectar/Excluir.
    pub disconnected: bool,
    pub today_seconds: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonRuleView {
    pub entity_id: String,
    pub display_name: String,
    pub daily_quota_seconds: i64,
    pub is_blocked_completely: bool,
    /// União dos intervalos da regra nos aparelhos desta pessoa (dia local).
    pub consumed_today_seconds: i64,
    /// Aparelhos desta pessoa em que a regra vale (ordem dos aparelhos).
    pub on_device_ids: Vec<String>,
    pub origin_device_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonView {
    pub person_id: String,
    pub name: String,
    pub role: String,
    pub color_bg: String,
    pub color_fg: String,
    pub devices: Vec<DeviceView>,
    pub today_seconds: i64,
    pub rules: Vec<PersonRuleView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FamilyOverview {
    pub people: Vec<PersonView>,
    pub unassigned: Vec<DeviceView>,
    /// Corresponsáveis (PARENT ativos) sem pessoa: vão para "Responsáveis", não para "sem pessoa" (D4: não se removem).
    pub guardians: Vec<DeviceView>,
}

pub fn ensure_schema(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS family_people (
            person_id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            role TEXT NOT NULL,
            color_idx INTEGER NOT NULL DEFAULT 0,
            created_at_utc INTEGER NOT NULL,
            updated_at_utc INTEGER NOT NULL
        );
        -- M3-5a: data (LWW) do último registro da família visto por chave (member:/person:/assign:).
        CREATE TABLE IF NOT EXISTS family_sync_clock (
            key TEXT PRIMARY KEY,
            at_utc INTEGER NOT NULL
        );",
    )?;
    let _ = conn.execute("ALTER TABLE paired_devices ADD COLUMN person_id TEXT", []);
    // D2: "Excluir" esconde o aparelho revogado sem apagar a linha (ela barra a volta pelo registro da nuvem).
    let _ = conn.execute("ALTER TABLE paired_devices ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0", []);
    Ok(())
}

fn clean_name(name: &str) -> Result<String, PeopleError> {
    let n = name.trim();
    if n.is_empty() {
        return Err(PeopleError::EmptyName);
    }
    if n.chars().count() > MAX_NAME_CHARS {
        return Err(PeopleError::NameTooLong);
    }
    Ok(n.to_string())
}

fn name_taken(conn: &Connection, name: &str, except: Option<&str>) -> Result<bool, PeopleError> {
    let mut stmt = conn.prepare("SELECT person_id, name FROM family_people")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let wanted = name.to_lowercase();
    for row in rows {
        let (id, n) = row?;
        if Some(id.as_str()) != except && n.to_lowercase() == wanted {
            return Ok(true);
        }
    }
    Ok(false)
}

fn person_exists(conn: &Connection, person_id: &str) -> Result<bool, PeopleError> {
    Ok(conn
        .query_row("SELECT 1 FROM family_people WHERE person_id = ?1", [person_id], |_| Ok(()))
        .optional()?
        .is_some())
}

pub fn create_person(conn: &Connection, name: &str, role: &str, now: i64) -> Result<String, PeopleError> {
    let name = clean_name(name)?;
    if role != ROLE_DEPENDENT && role != ROLE_GUARDIAN {
        return Err(PeopleError::InvalidRole);
    }
    if name_taken(conn, &name, None)? {
        return Err(PeopleError::DuplicateName);
    }
    let next_idx: i64 = conn.query_row(
        "SELECT COALESCE(MAX(color_idx) + 1, 0) FROM family_people",
        [],
        |r| r.get(0),
    )?;
    let mut rnd = [0u8; 8];
    getrandom::getrandom(&mut rnd).map_err(|e| PeopleError::Db(e.to_string()))?;
    let person_id = format!("person-{}", rnd.iter().map(|b| format!("{b:02x}")).collect::<String>());
    conn.execute(
        "INSERT INTO family_people (person_id, name, role, color_idx, created_at_utc, updated_at_utc)
         VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
        params![person_id, name, role, next_idx, now],
    )?;
    Ok(person_id)
}

pub fn rename_person(conn: &Connection, person_id: &str, name: &str, now: i64) -> Result<(), PeopleError> {
    let name = clean_name(name)?;
    if !person_exists(conn, person_id)? {
        return Err(PeopleError::PersonNotFound);
    }
    if name_taken(conn, &name, Some(person_id))? {
        return Err(PeopleError::DuplicateName);
    }
    conn.execute(
        "UPDATE family_people SET name = ?2, updated_at_utc = ?3 WHERE person_id = ?1",
        params![person_id, name, now],
    )?;
    Ok(())
}

pub fn delete_person(conn: &Connection, person_id: &str) -> Result<(), PeopleError> {
    if !person_exists(conn, person_id)? {
        return Err(PeopleError::PersonNotFound);
    }
    // D4 (17/12): responsável com aparelho ativo só sai por conta própria.
    let guardian_active: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM family_people f JOIN paired_devices d ON d.person_id = f.person_id
                       WHERE f.person_id = ?1 AND f.role = ?2 AND d.revoked = 0)",
        params![person_id, ROLE_GUARDIAN],
        |r| r.get(0),
    )?;
    if guardian_active {
        return Err(PeopleError::GuardianHasDevice);
    }
    conn.execute("UPDATE paired_devices SET person_id = NULL WHERE person_id = ?1", [person_id])?;
    conn.execute("DELETE FROM family_people WHERE person_id = ?1", [person_id])?;
    Ok(())
}

fn device_exists(conn: &Connection, device_id: &str) -> Result<Option<bool>, PeopleError> {
    Ok(conn
        .query_row(
            "SELECT revoked FROM paired_devices WHERE device_id = ?1",
            [device_id],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .map(|rev| rev != 0))
}

pub fn assign_device(conn: &Connection, device_id: &str, person_id: Option<&str>) -> Result<(), PeopleError> {
    if device_exists(conn, device_id)?.is_none() {
        return Err(PeopleError::DeviceNotFound);
    }
    if let Some(p) = person_id {
        if !person_exists(conn, p)? {
            return Err(PeopleError::PersonNotFound);
        }
    }
    conn.execute(
        "UPDATE paired_devices SET person_id = ?2 WHERE device_id = ?1",
        params![device_id, person_id],
    )?;
    Ok(())
}

pub fn delete_disconnected_device(conn: &Connection, device_id: &str) -> Result<(), PeopleError> {
    match device_exists(conn, device_id)? {
        None => Err(PeopleError::DeviceNotFound),
        Some(false) => Err(PeopleError::DeviceStillActive),
        Some(true) => {
            conn.execute(
                "UPDATE paired_devices SET hidden = 1, person_id = NULL WHERE device_id = ?1",
                [device_id],
            )?;
            Ok(())
        }
    }
}

fn intervals_in_window(
    conn: &Connection,
    device_id: &str,
    entity_id: Option<&str>,
    day_start: i64,
    day_end: i64,
) -> Result<Vec<(i64, i64)>, PeopleError> {
    let mut stmt = conn.prepare(
        "SELECT started_at_utc, ended_at_utc FROM usage_intervals
         WHERE device_id = ?1 AND (?2 IS NULL OR entity_id = ?2) AND ended_at_utc > ?3 AND started_at_utc < ?4",
    )?;
    let rows = stmt.query_map(params![device_id, entity_id, day_start, day_end], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// Segundos de uso de hoje de um aparelho: união dos intervalos (regras ao mesmo tempo contam 1×), recortada no dia.
fn device_today_seconds(conn: &Connection, device_id: &str, day_start: i64, day_end: i64) -> Result<i64, PeopleError> {
    let ivs = intervals_in_window(conn, device_id, None, day_start, day_end)?;
    Ok(super::merge::union_duration_in_window(&ivs, day_start, day_end))
}

fn person_rules(
    conn: &Connection,
    person: &PersonView,
    day_start: i64,
    day_end: i64,
) -> Result<Vec<PersonRuleView>, PeopleError> {
    if person.devices.is_empty() {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(
        "SELECT entity_id, display_name, daily_quota_seconds, is_blocked_completely, device_scope_json, origin_device_id
         FROM rules WHERE UPPER(COALESCE(mode, '')) = 'PARENTAL' ORDER BY display_name ASC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, i64>(3)? != 0,
            r.get::<_, Option<String>>(4)?,
            r.get::<_, Option<String>>(5)?,
        ))
    })?;
    let mut raw = Vec::new();
    for row in rows {
        raw.push(row?);
    }
    drop(stmt);
    let mut out = Vec::new();
    for (entity_id, display_name, quota, blocked, scope_json, origin) in raw {
        let scope = super::merge::parse_device_scope_json(scope_json.as_deref());
        let on_device_ids: Vec<String> = person
            .devices
            .iter()
            .filter(|d| super::merge::rule_applies_to_device(scope.as_deref(), &d.device_id))
            .map(|d| d.device_id.clone())
            .collect();
        if on_device_ids.is_empty() {
            continue;
        }
        let mut ivs = Vec::new();
        for d in &on_device_ids {
            ivs.extend(intervals_in_window(conn, d, Some(&entity_id), day_start, day_end)?);
        }
        out.push(PersonRuleView {
            consumed_today_seconds: super::merge::union_duration_in_window(&ivs, day_start, day_end),
            entity_id,
            display_name,
            daily_quota_seconds: quota,
            is_blocked_completely: blocked,
            on_device_ids,
            origin_device_id: origin.filter(|o| !o.is_empty()),
        });
    }
    // mais gasta primeiro (é a que vai na barra do cartão); empate = ordem do nome
    out.sort_by(|a, b| b.consumed_today_seconds.cmp(&a.consumed_today_seconds));
    Ok(out)
}

pub fn family_overview(conn: &Connection, now: i64) -> Result<FamilyOverview, PeopleError> {
    let (day_start, day_end, _) = crate::db::local_day_bounds_and_date(conn, now);
    let day_end = day_end.min(now.max(day_start));

    let mut out = FamilyOverview::default();
    {
        let mut stmt = conn.prepare(
            "SELECT person_id, name, role, color_idx FROM family_people ORDER BY created_at_utc ASC, rowid ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?))
        })?;
        for row in rows {
            let (person_id, name, role, idx) = row?;
            let (bg, fg) = AVATAR_COLORS[(idx.max(0) as usize) % AVATAR_COLORS.len()];
            out.people.push(PersonView {
                person_id,
                name,
                role,
                color_bg: bg.to_string(),
                color_fg: fg.to_string(),
                devices: Vec::new(),
                today_seconds: 0,
                rules: Vec::new(),
            });
        }
    }

    let mut stmt = conn.prepare(
        "SELECT device_id, display_name, platform, device_kind, last_seen_utc, revoked, person_id, role
         FROM paired_devices
         WHERE hidden = 0
         ORDER BY paired_at_utc ASC, device_id ASC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, Option<i64>>(4)?.unwrap_or(0),
            r.get::<_, i64>(5)? != 0,
            r.get::<_, Option<String>>(6)?,
            r.get::<_, String>(7)?,
        ))
    })?;
    let mut devices = Vec::new();
    for row in rows {
        devices.push(row?);
    }
    drop(stmt);
    for (device_id, name, platform, kind, last_seen_utc, revoked, person_id, role) in devices {
        let today_seconds = device_today_seconds(conn, &device_id, day_start, day_end)?;
        let view = DeviceView {
            device_id,
            name,
            platform,
            kind,
            last_seen_utc,
            disconnected: revoked,
            today_seconds,
        };
        match person_id.and_then(|p| out.people.iter_mut().find(|x| x.person_id == p)) {
            Some(person) => {
                person.today_seconds += view.today_seconds;
                person.devices.push(view);
            }
            None if role == "PARENT" && !view.disconnected => out.guardians.push(view),
            None => out.unassigned.push(view),
        }
    }
    for i in 0..out.people.len() {
        let rules = person_rules(conn, &out.people[i], day_start, day_end)?;
        out.people[i].rules = rules;
    }
    Ok(out)
}

#[cfg(test)]
#[path = "tests_people.rs"]
mod tests;
