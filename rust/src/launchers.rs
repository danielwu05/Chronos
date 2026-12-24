//! Generic desktop launcher catalog & enforcement (`rust/src/launchers.rs`).
//!
//! Discovers installed games across Steam, Heroic (Epic/GOG/Amazon), Lutris,
//! Bottles, and XDG `.desktop` entries, enriches them via Steam API metadata,
//! blocks prohibited games/windows on screen, and optionally wraps native CEF/Electron
//! launcher `.desktop` entries + NSS DB so internal Store/Guides/Discussions/Artworks
//! route through `chronos_proxy` fail-open.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
#[cfg(target_os = "linux")]
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use sysinfo::{ProcessesToUpdate, System};

use crate::{db, detector, steam_api};

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct LauncherGameEntry {
    pub id: String,
    pub launcher: String,
    pub app_id: Option<i64>,
    pub title: String,
    pub exec_hint: String,
    pub install_dir: String,
    #[serde(default)]
    pub wine_prefix: String,
    pub tags: Vec<String>,
    pub genres: Vec<String>,
    pub categories: Vec<String>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct LauncherBlockEvent {
    pub title: String,
    pub launcher: String,
    pub reason: String,
    pub timestamp_utc: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LauncherKillFailureEvent {
    pub pid: u32,
    pub process_name: String,
    pub title: String,
    pub launcher: String,
    pub reason: String,
    pub timestamp_utc: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LauncherNotifyMessage {
    pub summary: String,
    pub body: String,
}

#[derive(Clone, Debug, Default)]
pub struct LauncherEnforceOutcome {
    pub blocked_event: Option<LauncherBlockEvent>,
    pub kill_failures: Vec<LauncherKillFailureEvent>,
}

static GAME_CATALOG_CACHE: Mutex<Option<(i64, Vec<LauncherGameEntry>)>> = Mutex::new(None);
static LAST_ENFORCE_MS: Mutex<i64> = Mutex::new(0);
static LAST_BLOCK_EVENT: Mutex<Option<LauncherBlockEvent>> = Mutex::new(None);
static LAST_KILL_FAILURE_EVENT: Mutex<Option<LauncherKillFailureEvent>> = Mutex::new(None);
static FAILED_KILL_REPORTED: Mutex<Option<HashSet<(u32, String)>>> = Mutex::new(None);
static PENDING_LOOKUPS: Mutex<Option<HashMap<String, MetadataLookupState>>> = Mutex::new(None);

/// Buscas de tags ao mesmo tempo (sem rajada de rede; as outras esperam os próximos ticks).
const MAX_METADATA_LOOKUPS_IN_FLIGHT: usize = 4;
const METADATA_RETRY_BASE_MS: i64 = 30_000;
const METADATA_RETRY_MAX_MS: i64 = 600_000;
const MAX_METADATA_LOOKUP_ENTRIES: usize = 1024;

#[derive(Clone, Copy, Debug, Default)]
struct MetadataLookupState {
    in_flight: bool,
    failures: u32,
    next_retry_ms: i64,
}

fn now_utc() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn parse_vdf_kv_line(line: &str) -> Option<(String, String)> {
    let mut parts = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            let mut val = String::new();
            while let Some(inner) = chars.next() {
                if inner == '\\' {
                    if let Some(esc) = chars.next() {
                        val.push(esc);
                    }
                } else if inner == '"' {
                    break;
                } else {
                    val.push(inner);
                }
            }
            parts.push(val);
            if parts.len() == 2 {
                return Some((parts[0].clone(), parts[1].clone()));
            }
        }
    }
    None
}

pub fn parse_steam_library_folders_vdf(content: &str) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for line in content.lines() {
        if let Some((k, v)) = parse_vdf_kv_line(line) {
            if k.eq_ignore_ascii_case("path") && !v.trim().is_empty() {
                dirs.push(PathBuf::from(v.trim()).join("steamapps"));
            }
        }
    }
    dirs
}

pub fn parse_steam_appmanifest_acf(content: &str) -> Option<LauncherGameEntry> {
    let mut app_id: Option<i64> = None;
    let mut name: Option<String> = None;
    let mut installdir: Option<String> = None;

    for line in content.lines() {
        if let Some((k, v)) = parse_vdf_kv_line(line) {
            match k.to_ascii_lowercase().as_str() {
                "appid" => app_id = v.trim().parse::<i64>().ok(),
                "name" => name = Some(v.trim().to_string()),
                "installdir" => installdir = Some(v.trim().to_string()),
                _ => {}
            }
        }
    }

    let id = app_id.filter(|&id| id > 0)?;
    let title = name.filter(|s| !s.is_empty())?;
    let lower = title.to_lowercase();
    if id == 228980
        || lower.starts_with("proton ")
        || lower == "proton"
        || lower.starts_with("steam linux runtime")
        || lower.contains("steamworks common redistributables")
        || lower.contains("common redistributables")
    {
        return None;
    }

    let inst = installdir.unwrap_or_default();
    Some(LauncherGameEntry {
        id: format!("steam:{id}"),
        launcher: "Steam".to_string(),
        app_id: Some(id),
        title,
        exec_hint: String::new(),
        install_dir: inst,
        wine_prefix: String::new(),
        tags: Vec::new(),
        genres: Vec::new(),
        categories: Vec::new(),
    })
}

fn normalize_win_path_key(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_lowercase()
}

fn scan_steamapps_dirs(steamapps_dirs: &[PathBuf], out: &mut Vec<LauncherGameEntry>) {
    for dir in steamapps_dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            let fname = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if fname.starts_with("appmanifest_") && fname.ends_with(".acf") {
                if let Ok(content) = std::fs::read_to_string(&p) {
                    if let Some(mut game) = parse_steam_appmanifest_acf(&content) {
                        if !game.install_dir.is_empty() {
                            game.install_dir = dir
                                .join("common")
                                .join(&game.install_dir)
                                .to_string_lossy()
                                .to_string();
                        }
                        out.push(game);
                    }
                }
            }
        }
    }
}

pub fn find_windows_steam_root_with<F>(
    reg_get: &F,
    program_files_x86: Option<&Path>,
) -> Option<PathBuf>
where
    F: Fn(WinRegHive, &str, &str) -> Option<String>,
{
    let candidates = [
        reg_get(WinRegHive::Hkcu, r"Software\Valve\Steam", "SteamPath")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from),
        reg_get(WinRegHive::Hklm, r"SOFTWARE\WOW6432Node\Valve\Steam", "InstallPath")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from),
        program_files_x86
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| p.join("Steam")),
    ];

    candidates.into_iter().flatten().find(|cand| {
        cand.join("steamapps").is_dir() || cand.join("config").join("libraryfolders.vdf").is_file()
    })
}

pub fn scan_windows_steam_roots_with<F>(
    reg_get: &F,
    program_files_x86: Option<&Path>,
    out: &mut Vec<LauncherGameEntry>,
) where
    F: Fn(WinRegHive, &str, &str) -> Option<String>,
{
    let Some(steam_root) = find_windows_steam_root_with(reg_get, program_files_x86) else {
        return;
    };

    let mut steamapps_dirs: Vec<PathBuf> = Vec::new();
    let mut seen_dirs = HashSet::new();

    let primary_steamapps = steam_root.join("steamapps");
    if primary_steamapps.is_dir() && seen_dirs.insert(normalize_win_path_key(&primary_steamapps)) {
        steamapps_dirs.push(primary_steamapps.clone());
    }

    for vdf_path in [
        primary_steamapps.join("libraryfolders.vdf"),
        steam_root.join("config").join("libraryfolders.vdf"),
    ] {
        if let Ok(text) = std::fs::read_to_string(&vdf_path) {
            for lib in parse_steam_library_folders_vdf(&text) {
                if lib.is_dir() && seen_dirs.insert(normalize_win_path_key(&lib)) {
                    steamapps_dirs.push(lib);
                }
            }
        }
    }

    scan_steamapps_dirs(&steamapps_dirs, out);
}

#[cfg(target_os = "linux")]
fn scan_steam_roots(home: &Path, out: &mut Vec<LauncherGameEntry>) {
    let steam_roots = [
        home.join(".local/share/Steam/steamapps"),
        home.join(".steam/steam/steamapps"),
        home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam/steamapps"),
    ];

    let mut steamapps_dirs: Vec<PathBuf> = Vec::new();
    let mut seen_dirs = HashSet::new();

    for root in steam_roots {
        if root.exists() && seen_dirs.insert(root.clone()) {
            steamapps_dirs.push(root.clone());
        }
        let vdf_path = root.join("libraryfolders.vdf");
        if let Ok(text) = std::fs::read_to_string(&vdf_path) {
            for lib in parse_steam_library_folders_vdf(&text) {
                if lib.exists() && seen_dirs.insert(lib.clone()) {
                    steamapps_dirs.push(lib);
                }
            }
        }
    }

    scan_steamapps_dirs(&steamapps_dirs, out);
}

pub fn parse_heroic_installed_json(content: &str, store_label: &str) -> Vec<LauncherGameEntry> {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(content) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let push_obj = |obj: &serde_json::Map<String, serde_json::Value>, out: &mut Vec<LauncherGameEntry>| {
        let title = obj
            .get("title")
            .or_else(|| obj.get("app_title"))
            .or_else(|| obj.get("app_name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if title.is_empty() {
            return;
        }
        let app_key = obj
            .get("app_name")
            .or_else(|| obj.get("appName"))
            .or_else(|| obj.get("id"))
            .and_then(|v| v.as_str())
            .unwrap_or(&title)
            .to_string();
        let install_dir = obj
            .get("install_path")
            .or_else(|| obj.get("installPath"))
            .or_else(|| obj.get("folder_name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let exec_hint = obj
            .get("executable")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let wine_prefix = obj
            .get("wine_prefix")
            .or_else(|| obj.get("winePrefix"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        out.push(LauncherGameEntry {
            id: format!("heroic:{store_label}:{app_key}"),
            launcher: format!("Heroic ({store_label})"),
            app_id: None,
            title,
            exec_hint,
            install_dir,
            wine_prefix,
            tags: Vec::new(),
            genres: Vec::new(),
            categories: Vec::new(),
        });
    };

    if let Some(arr) = val
        .get("installed")
        .or_else(|| val.get("games"))
        .and_then(|v| v.as_array())
        .or_else(|| val.as_array())
    {
        for item in arr {
            if let Some(obj) = item.as_object() {
                push_obj(obj, &mut out);
            }
        }
    } else if let Some(map) = val.as_object() {
        for (_, item) in map {
            if let Some(obj) = item.as_object() {
                push_obj(obj, &mut out);
            }
        }
    }
    out
}

#[cfg(target_os = "linux")]
fn scan_heroic_roots(home: &Path, out: &mut Vec<LauncherGameEntry>) {
    let heroic_roots = [
        home.join(".config/heroic"),
        home.join(".var/app/com.heroicgameslauncher.hgl/config/heroic"),
    ];
    for root in heroic_roots {
        let sources = [
            (root.join("legendaryConfig/legendary/installed.json"), "Epic"),
            (root.join("gog_store/installed.json"), "GOG"),
            (root.join("nile_config/nile/installed.json"), "Amazon"),
            (root.join("sideload_apps/library.json"), "Sideload"),
        ];
        for (path, label) in sources {
            if let Ok(txt) = std::fs::read_to_string(path) {
                out.extend(parse_heroic_installed_json(&txt, label));
            }
        }
    }
}

fn slug_to_fallback_title(slug_or_stem: &str) -> String {
    let mut base = slug_or_stem.trim();
    if let Some((head, tail)) = base.rsplit_once('-') {
        if tail.len() >= 5 && tail.chars().all(|c| c.is_ascii_digit()) {
            base = head;
        }
    }
    base.replace(['-', '_'], " ")
        .split_whitespace()
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().to_string() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Parses a Lutris (`games/*.yml`) or Bottles (`bottle.yml`) YAML config, preserving section nesting.
pub fn parse_simple_yaml_game(content: &str, launcher: &str, prefix_id: &str) -> Option<LauncherGameEntry> {
    let mut name: Option<String> = None;
    let mut game_slug: Option<String> = None;
    let mut runner: Option<String> = None;
    let mut exe: Option<String> = None;
    let mut dir: Option<String> = None;
    let mut wine_prefix: Option<String> = None;
    let mut app_id: Option<i64> = None;
    let mut section = String::new();
    let mut has_game_or_wine_section = false;

    for raw in content.lines() {
        let indent = raw.len() - raw.trim_start().len();
        let trimmed = raw.trim();
        if trimmed.starts_with('#') || trimmed.is_empty() {
            continue;
        }
        let Some((k, v)) = trimmed.split_once(':') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim().trim_matches('"').trim_matches('\'').to_string();

        if indent == 0 && (val.is_empty() || val == "{}") {
            section = key;
            if matches!(section.as_str(), "game" | "wine" | "system") {
                has_game_or_wine_section = true;
            }
            continue;
        }
        if indent == 0 {
            section.clear();
        }
        if val.is_empty() || val == "{}" || val == "[]" {
            continue;
        }

        if indent == 0 {
            if (key == "name" || key == "title") && name.is_none() {
                name = Some(val);
            } else if key == "game_slug" && game_slug.is_none() {
                game_slug = Some(val);
            } else if key == "slug" && game_slug.is_none() {
                game_slug = Some(val);
            } else if key == "runner" && runner.is_none() {
                runner = Some(val);
            }
        } else if section.is_empty() || section == "game" || section == "wine" || section == "bottle" {
            if (key == "exe" || key == "executable" || key == "main_file" || key == "path")
                && section != "wine"
                && exe.is_none()
            {
                exe = Some(val);
            } else if (key == "working_dir" || key == "directory") && dir.is_none() {
                dir = Some(val);
            } else if (key == "prefix" || key == "wine_prefix") && wine_prefix.is_none() {
                wine_prefix = Some(val);
            } else if (key == "appid" || key == "steamid") && app_id.is_none() {
                if let Ok(id) = val.parse::<i64>() {
                    if id > 0 && id < 2_000_000_000 {
                        app_id = Some(id);
                    }
                }
            }
        }
    }

    let title = if let Some(n) = name {
        n
    } else if launcher == "Lutris"
        && (exe.is_some() || runner.is_some() || has_game_or_wine_section)
        && !prefix_id.trim().is_empty()
        && !matches!(prefix_id.trim().to_ascii_lowercase().as_str(), "lutris" | "system")
    {
        let fallback = slug_to_fallback_title(game_slug.as_deref().unwrap_or(prefix_id));
        if fallback.is_empty() {
            return None;
        }
        fallback
    } else {
        return None;
    };

    let entry_id_slug = game_slug
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(prefix_id);
    let formatted_launcher = if launcher == "Lutris" {
        match runner.as_deref().filter(|r| !r.is_empty()) {
            Some(r) => format!("Lutris ({r})"),
            None => "Lutris".to_string(),
        }
    } else {
        launcher.to_string()
    };

    Some(LauncherGameEntry {
        id: format!("{launcher}:{entry_id_slug}"),
        launcher: formatted_launcher,
        app_id,
        title,
        exec_hint: exe.unwrap_or_default(),
        install_dir: dir.unwrap_or_default(),
        wine_prefix: wine_prefix.unwrap_or_default(),
        tags: Vec::new(),
        genres: Vec::new(),
        categories: Vec::new(),
    })
}

#[cfg(target_os = "linux")]
fn scan_lutris_pga_db(
    db_path: &Path,
    yml_by_stem: &HashMap<String, LauncherGameEntry>,
    consumed_stems: &mut HashSet<String>,
    out: &mut Vec<LauncherGameEntry>,
) {
    if !db_path.exists() {
        return;
    }
    let Ok(conn) = rusqlite::Connection::open_with_flags(
        db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ) else {
        return;
    };

    let mut cols = HashSet::new();
    if let Ok(mut info_stmt) = conn.prepare("PRAGMA table_info(games)") {
        if let Ok(rows) = info_stmt.query_map([], |r| r.get::<_, String>(1)) {
            for col in rows.flatten() {
                cols.insert(col.to_ascii_lowercase());
            }
        }
    }
    if !cols.contains("name") {
        return;
    }

    let sel = |col: &str, fallback_sql: &str| -> String {
        if cols.contains(col) {
            format!("COALESCE(CAST({col} AS TEXT), '')")
        } else {
            fallback_sql.to_string()
        }
    };
    let where_clause = if cols.contains("installed") {
        "WHERE COALESCE(installed, 1) = 1"
    } else {
        ""
    };
    let sql = format!(
        "SELECT {}, name, {}, {}, {}, {}, {}, {}, {} FROM games {where_clause}",
        sel("slug", "''"),
        sel("executable", "''"),
        sel("directory", "''"),
        sel("runner", "''"),
        sel("configpath", "''"),
        sel("steamid", "''"),
        sel("service", "''"),
        sel("service_id", "''"),
    );

    let Ok(mut stmt) = conn.prepare(&sql) else {
        return;
    };
    let Ok(rows) = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, String>(7)?,
            r.get::<_, String>(8)?,
        ))
    }) else {
        return;
    };

    for (slug, raw_title, mut exec_hint, mut install_dir, runner, configpath, steamid_s, service, service_id) in
        rows.flatten()
    {
        let title = raw_title.trim().to_string();
        if title.is_empty() {
            continue;
        }
        let stem = configpath
            .trim()
            .strip_suffix(".yml")
            .or_else(|| configpath.trim().strip_suffix(".yaml"))
            .unwrap_or(configpath.trim())
            .to_string();
        let mut wine_prefix = String::new();
        let mut app_id = steamid_s
            .trim()
            .parse::<i64>()
            .ok()
            .filter(|&id| id > 0 && id < 2_000_000_000)
            .or_else(|| {
                if service.trim().eq_ignore_ascii_case("steam") {
                    service_id
                        .trim()
                        .parse::<i64>()
                        .ok()
                        .filter(|&id| id > 0 && id < 2_000_000_000)
                } else {
                    None
                }
            });

        if !stem.is_empty() {
            if let Some(yml_entry) = yml_by_stem.get(&stem) {
                consumed_stems.insert(stem.clone());
                if exec_hint.trim().is_empty() {
                    exec_hint = yml_entry.exec_hint.clone();
                }
                if install_dir.trim().is_empty() {
                    install_dir = yml_entry.install_dir.clone();
                }
                if wine_prefix.is_empty() {
                    wine_prefix = yml_entry.wine_prefix.clone();
                }
                if app_id.is_none() {
                    app_id = yml_entry.app_id;
                }
            }
        }

        let slug_clean = if !slug.trim().is_empty() {
            slug.trim().to_string()
        } else if !stem.is_empty() {
            stem
        } else {
            steam_api::normalize_match_text(&title).replace(' ', "-")
        };

        out.push(LauncherGameEntry {
            id: format!("lutris:{slug_clean}"),
            launcher: if runner.trim().is_empty() {
                "Lutris".to_string()
            } else {
                format!("Lutris ({})", runner.trim())
            },
            app_id,
            title,
            exec_hint,
            install_dir,
            wine_prefix,
            tags: Vec::new(),
            genres: Vec::new(),
            categories: Vec::new(),
        });
    }
}

#[cfg(target_os = "linux")]
fn scan_lutris_and_bottles(home: &Path, out: &mut Vec<LauncherGameEntry>) {
    let mut yml_by_stem: HashMap<String, LauncherGameEntry> = HashMap::new();
    for lutris_yml_dir in [
        home.join(".config/lutris/games"),
        // Lutris >= 0.5.18 stores per-game YAML next to `pga.db`.
        home.join(".local/share/lutris/games"),
        home.join(".var/app/net.lutris.Lutris/config/lutris/games"),
        home.join(".var/app/net.lutris.Lutris/data/lutris/games"),
    ] {
        if let Ok(entries) = std::fs::read_dir(&lutris_yml_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if matches!(p.extension().and_then(|s| s.to_str()), Some("yml" | "yaml")) {
                    if let Ok(txt) = std::fs::read_to_string(&p) {
                        let id = p.file_stem().and_then(|s| s.to_str()).unwrap_or("game");
                        if let Some(g) = parse_simple_yaml_game(&txt, "Lutris", id) {
                            yml_by_stem.entry(id.to_string()).or_insert(g);
                        }
                    }
                }
            }
        }
    }

    let mut consumed_stems: HashSet<String> = HashSet::new();
    for lutris_db in [
        home.join(".local/share/lutris/pga.db"),
        home.join(".var/app/net.lutris.Lutris/data/lutris/pga.db"),
    ] {
        scan_lutris_pga_db(&lutris_db, &yml_by_stem, &mut consumed_stems, out);
    }

    for (stem, g) in yml_by_stem {
        if !consumed_stems.contains(&stem) {
            out.push(g);
        }
    }

    for bottles_dir in [
        home.join(".local/share/bottles/bottles"),
        home.join(".var/app/com.usebottles.bottles/data/bottles/bottles"),
    ] {
        if let Ok(entries) = std::fs::read_dir(&bottles_dir) {
            for entry in entries.flatten() {
                let yml = entry.path().join("bottle.yml");
                if let Ok(txt) = std::fs::read_to_string(&yml) {
                    let id = entry.file_name().to_string_lossy().to_string();
                    if let Some(mut g) = parse_simple_yaml_game(&txt, "Bottles", &id) {
                        g.install_dir = entry.path().to_string_lossy().to_string();
                        g.wine_prefix = g.install_dir.clone();
                        out.push(g);
                    }
                }
            }
        }
    }
}

/// Config key holding the Lutris game ids Chronos itself moved into `.hidden`,
/// keyed by `pga.db` path, so un-blocking never un-hides games the user hid.
#[cfg(target_os = "linux")]
const LUTRIS_HIDDEN_BY_CHRONOS_KEY: &str = "lutris_hidden_by_chronos";
#[cfg(target_os = "linux")]
const LUTRIS_HIDDEN_CATEGORY: &str = ".hidden";

#[cfg(target_os = "linux")]
fn lutris_pga_db_paths(home: &Path) -> Vec<PathBuf> {
    vec![
        home.join(".local/share/lutris/pga.db"),
        home.join(".var/app/net.lutris.Lutris/data/lutris/pga.db"),
    ]
}

/// Reads `(id, name, steam_appid)` for every installed game in a Lutris `pga.db`.
#[cfg(target_os = "linux")]
fn read_lutris_games_for_hiding(conn: &rusqlite::Connection) -> Vec<(i64, String, Option<i64>)> {
    let mut cols = HashSet::new();
    if let Ok(mut st) = conn.prepare("PRAGMA table_info(games)") {
        if let Ok(rows) = st.query_map([], |r| r.get::<_, String>(1)) {
            cols.extend(rows.flatten().map(|c| c.to_ascii_lowercase()));
        }
    }
    if !cols.contains("id") || !cols.contains("name") {
        return Vec::new();
    }
    let col = |c: &str| {
        if cols.contains(c) {
            format!("COALESCE(CAST({c} AS TEXT), '')")
        } else {
            "''".to_string()
        }
    };
    let sql = format!(
        "SELECT id, COALESCE(name, ''), {}, {}, {} FROM games",
        col("service"),
        col("service_id"),
        col("steamid")
    );
    let Ok(mut st) = conn.prepare(&sql) else {
        return Vec::new();
    };
    let Ok(rows) = st.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
        ))
    }) else {
        return Vec::new();
    };
    let valid = |raw: &str| raw.trim().parse::<i64>().ok().filter(|&n| n > 0 && n < 2_000_000_000);
    rows.flatten()
        .filter(|(_, name, ..)| !name.trim().is_empty())
        .map(|(id, name, service, service_id, steamid)| {
            let app_id = valid(&steamid).or_else(|| {
                service
                    .trim()
                    .eq_ignore_ascii_case("steam")
                    .then(|| valid(&service_id))
                    .flatten()
            });
            (id, name.trim().to_string(), app_id)
        })
        .collect()
}

#[cfg(target_os = "linux")]
fn ensure_lutris_category(conn: &rusqlite::Connection, name: &str) -> Option<i64> {
    let existing: Option<i64> = conn
        .query_row("SELECT id FROM categories WHERE name = ?1", [name], |r| r.get(0))
        .ok();
    if existing.is_some() {
        return existing;
    }
    conn.execute("INSERT INTO categories (name) VALUES (?1)", [name]).ok()?;
    Some(conn.last_insert_rowid())
}

/// Moves Lutris games whose title/tags match the active launcher filters into Lutris'
/// native `.hidden` category (hidden from the library and local search), and restores
/// only the games Chronos hid itself once they stop matching. Returns how many games
/// changed state. Lutris re-reads categories when its view refreshes or restarts.
#[cfg(target_os = "linux")]
pub fn sync_lutris_hidden_games_in_home(home: &Path) -> usize {
    let filters = db::get_focus_filters();
    let rules_active = filters.launcher_filter_enabled
        && (!filters.launcher_blocked_tags.is_empty() || !filters.launcher_blocked_names.is_empty());

    let mut ledger: HashMap<String, Vec<i64>> = db::get_config(LUTRIS_HIDDEN_BY_CHRONOS_KEY)
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    let mut changed = 0usize;

    for db_path in lutris_pga_db_paths(home) {
        let key = db_path.to_string_lossy().to_string();
        let previously_hidden: HashSet<i64> = ledger.get(&key).cloned().unwrap_or_default().into_iter().collect();
        if !db_path.exists() {
            if !previously_hidden.is_empty() {
                ledger.remove(&key);
            }
            continue;
        }
        let Ok(conn) = rusqlite::Connection::open(&db_path) else {
            continue;
        };
        let _ = conn.busy_timeout(std::time::Duration::from_secs(2));
        let has_tables: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name IN ('categories','games_categories')",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if has_tables < 2 {
            continue;
        }

        let mut should_hide: HashSet<i64> = HashSet::new();
        if rules_active {
            for (game_id, title, app_id) in read_lutris_games_for_hiding(&conn) {
                let meta = steam_api::lookup_cached_only(app_id, &title);
                if meta.as_ref().map_or(true, steam_api::is_dom_learned_only)
                    && !steam_api::is_generic_storefront_title(&title)
                {
                    trigger_async_metadata_prefetch(app_id, &title);
                }
                if steam_api::match_game_against_filters(&title, &[], meta.as_ref(), &filters).is_some() {
                    should_hide.insert(game_id);
                }
            }
        }

        let Some(cat_id) = (if should_hide.is_empty() && previously_hidden.is_empty() {
            None
        } else {
            ensure_lutris_category(&conn, LUTRIS_HIDDEN_CATEGORY)
        }) else {
            ledger.remove(&key);
            continue;
        };

        let already_in_hidden: HashSet<i64> = conn
            .prepare("SELECT game_id FROM games_categories WHERE category_id = ?1")
            .and_then(|mut st| {
                st.query_map([cat_id], |r| r.get::<_, i64>(0))
                    .map(|rows| rows.flatten().collect())
            })
            .unwrap_or_default();

        let mut owned: HashSet<i64> = previously_hidden.clone();
        for &gid in &should_hide {
            if already_in_hidden.contains(&gid) {
                // Hidden by the user (or already by us): never take ownership of user choices.
                continue;
            }
            if conn
                .execute(
                    "INSERT INTO games_categories (game_id, category_id) VALUES (?1, ?2)",
                    [gid, cat_id],
                )
                .is_ok()
            {
                owned.insert(gid);
                changed += 1;
            }
        }
        for gid in previously_hidden.difference(&should_hide) {
            if conn
                .execute(
                    "DELETE FROM games_categories WHERE game_id = ?1 AND category_id = ?2",
                    [*gid, cat_id],
                )
                .is_ok()
            {
                owned.remove(gid);
                changed += 1;
            }
        }

        if owned.is_empty() {
            ledger.remove(&key);
        } else {
            let mut v: Vec<i64> = owned.into_iter().collect();
            v.sort_unstable();
            ledger.insert(key, v);
        }
    }

    if let Ok(raw) = serde_json::to_string(&ledger) {
        let _ = db::set_config(LUTRIS_HIDDEN_BY_CHRONOS_KEY, &raw);
    }
    changed + sync_lutris_service_games_in_home(home, &filters, rules_active)
}

/// Config key holding full `service_games` rows Chronos removed, keyed by `pga.db` path,
/// so they can be restored verbatim when the game stops matching the filters.
#[cfg(target_os = "linux")]
const LUTRIS_SERVICE_GAMES_REMOVED_KEY: &str = "lutris_service_games_removed_by_chronos";
#[cfg(target_os = "linux")]
const LUTRIS_SERVICE_GAME_COLS: [&str; 9] =
    ["service", "appid", "name", "slug", "icon", "logo", "url", "details", "lutris_slug"];

/// Lutris' service views (e.g. "Steam") list the cached store library from
/// `service_games`, which ignores the `.hidden` category. Blocked titles are removed
/// from that cache (Lutris rebuilds it from the store library; the periodic sync
/// removes them again) and reinserted once they no longer match the filters.
#[cfg(target_os = "linux")]
fn sync_lutris_service_games_in_home(home: &Path, filters: &db::FocusFilters, rules_active: bool) -> usize {
    let mut ledger: HashMap<String, Vec<HashMap<String, String>>> =
        db::get_config(LUTRIS_SERVICE_GAMES_REMOVED_KEY)
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
    let mut changed = 0usize;

    for db_path in lutris_pga_db_paths(home) {
        let key = db_path.to_string_lossy().to_string();
        if !db_path.exists() {
            continue;
        }
        let Ok(conn) = rusqlite::Connection::open(&db_path) else {
            continue;
        };
        let _ = conn.busy_timeout(std::time::Duration::from_secs(2));
        let mut cols = HashSet::new();
        if let Ok(mut st) = conn.prepare("PRAGMA table_info(service_games)") {
            if let Ok(rows) = st.query_map([], |r| r.get::<_, String>(1)) {
                cols.extend(rows.flatten().map(|c| c.to_ascii_lowercase()));
            }
        }
        if !cols.contains("appid") || !cols.contains("name") || !cols.contains("service") {
            continue;
        }
        let present_cols: Vec<&str> = LUTRIS_SERVICE_GAME_COLS
            .iter()
            .copied()
            .filter(|c| cols.contains(*c))
            .collect();
        let select = format!(
            "SELECT id, {} FROM service_games",
            present_cols
                .iter()
                .map(|c| format!("COALESCE(CAST({c} AS TEXT), '')"))
                .collect::<Vec<_>>()
                .join(", ")
        );

        let rows: Vec<(i64, HashMap<String, String>)> = conn
            .prepare(&select)
            .and_then(|mut st| {
                st.query_map([], |r| {
                    let mut m = HashMap::new();
                    for (i, c) in present_cols.iter().enumerate() {
                        m.insert(c.to_string(), r.get::<_, String>(i + 1)?);
                    }
                    Ok((r.get::<_, i64>(0)?, m))
                })
                .map(|it| it.flatten().collect())
            })
            .unwrap_or_default();

        let is_blocked = |row: &HashMap<String, String>| -> bool {
            if !rules_active {
                return false;
            }
            let title = row.get("name").map(|s| s.trim()).unwrap_or("");
            if title.is_empty() {
                return false;
            }
            let app_id = row
                .get("service")
                .filter(|s| s.trim().eq_ignore_ascii_case("steam"))
                .and_then(|_| row.get("appid"))
                .and_then(|a| a.trim().parse::<i64>().ok())
                .filter(|&n| n > 0);
            let meta = steam_api::lookup_cached_only(app_id, title);
            if meta.as_ref().map_or(true, steam_api::is_dom_learned_only)
                && !steam_api::is_generic_storefront_title(title)
            {
                trigger_async_metadata_prefetch(app_id, title);
            }
            steam_api::match_game_against_filters(title, &[], meta.as_ref(), filters).is_some()
        };
        let row_key = |r: &HashMap<String, String>| {
            format!(
                "{}:{}",
                r.get("service").map(|s| s.to_ascii_lowercase()).unwrap_or_default(),
                r.get("appid").cloned().unwrap_or_default()
            )
        };

        let mut removed = ledger.remove(&key).unwrap_or_default();
        let present_keys: HashSet<String> = rows.iter().map(|(_, r)| row_key(r)).collect();

        // Remove newly blocked rows (keeping a verbatim copy for restoration)
        for (id, row) in &rows {
            if is_blocked(row)
                && conn.execute("DELETE FROM service_games WHERE id = ?1", [id]).is_ok()
            {
                if !removed.iter().any(|r| row_key(r) == row_key(row)) {
                    removed.push(row.clone());
                }
                changed += 1;
            }
        }

        // Restore rows that are no longer blocked
        let mut still_removed = Vec::new();
        for row in removed {
            if is_blocked(&row) {
                still_removed.push(row);
                continue;
            }
            if present_keys.contains(&row_key(&row)) {
                continue; // Lutris already re-synced it from the store library
            }
            let row_cols: Vec<&str> = present_cols.iter().copied().filter(|c| row.contains_key(*c)).collect();
            let sql = format!(
                "INSERT INTO service_games ({}) VALUES ({})",
                row_cols.join(", "),
                (1..=row_cols.len()).map(|i| format!("?{i}")).collect::<Vec<_>>().join(", ")
            );
            let vals: Vec<&String> = row_cols.iter().filter_map(|c| row.get(*c)).collect();
            if conn.execute(&sql, rusqlite::params_from_iter(vals)).is_ok() {
                changed += 1;
            } else {
                still_removed.push(row);
            }
        }
        if !still_removed.is_empty() {
            ledger.insert(key, still_removed);
        }
    }

    if let Ok(raw) = serde_json::to_string(&ledger) {
        let _ = db::set_config(LUTRIS_SERVICE_GAMES_REMOVED_KEY, &raw);
    }
    changed
}

pub fn sync_lutris_hidden_games() -> usize {
    #[cfg(not(target_os = "linux"))]
    {
        return 0;
    }
    #[cfg(target_os = "linux")]
    {
        if !crate::profile::allows_system_integrations() {
            return 0;
        }
        let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty()) else {
            return 0;
        };
        sync_lutris_hidden_games_in_home(Path::new(&home))
    }
}

/// O próprio cliente (Steam, Epic, Heroic…) não é jogo: compara o nome do executável sem pasta,
/// sem `.exe` e sem diferença de maiúsculas.
fn is_launcher_client_exec(exec: &str) -> bool {
    matches!(
        normalize_process_or_class_stem(exec).as_str(),
        "steam"
            | "steam-runtime"
            | "steam-native"
            | "com.valvesoftware.steam"
            | "steamwebhelper"
            | "steamservice"
            | "heroic"
            | "com.heroicgameslauncher.hgl"
            | "lutris"
            | "net.lutris.lutris"
            | "bottles"
            | "com.usebottles.bottles"
            | "itch"
            | "epicgameslauncher"
            | "epicwebhelper"
            | "galaxyclient"
            | "goggalaxy"
            | "eadesktop"
            | "ealauncher"
            | "ubisoftconnect"
            | "upc"
            | "battle.net"
            | "riotclientservices"
            | "riotclientux"
    )
}

/// Fora dos atalhos `.desktop`, só sai se o título também for o do cliente: no Lutris, um jogo
/// de verdade pode ser aberto por `Battle.net.exe`.
fn is_launcher_client_entry(g: &LauncherGameEntry) -> bool {
    is_launcher_client_exec(&g.exec_hint)
        && (g.launcher == "Desktop"
            || matches!(
                steam_api::normalize_match_text(&g.title).as_str(),
                "steam"
                    | "steam (runtime)"
                    | "epic games"
                    | "epic games launcher"
                    | "epic games store"
                    | "gog galaxy"
                    | "ea app"
                    | "ubisoft connect"
                    | "battle.net"
                    | "riot client"
            ))
}

fn finalize_catalog_entries(raw: Vec<LauncherGameEntry>) -> Vec<LauncherGameEntry> {
    let mut dedup: HashMap<String, LauncherGameEntry> = HashMap::new();
    for mut g in raw {
        if is_launcher_client_entry(&g) {
            continue;
        }
        let key = if let Some(id) = g.app_id {
            format!("appid:{id}")
        } else {
            format!("title:{}", steam_api::normalize_match_text(&g.title))
        };
        if let Some(meta) = steam_api::lookup_cached_only(g.app_id, &g.title) {
            g.tags = meta.tags;
            g.genres = meta.genres;
            g.categories = meta.categories;
            if g.app_id.is_none() {
                g.app_id = meta.app_id;
            }
        }
        dedup
            .entry(key)
            .and_modify(|existing| {
                if existing.exec_hint.is_empty() && !g.exec_hint.is_empty() {
                    existing.exec_hint = g.exec_hint.clone();
                }
                if existing.install_dir.is_empty() && !g.install_dir.is_empty() {
                    existing.install_dir = g.install_dir.clone();
                }
                if existing.wine_prefix.is_empty() && !g.wine_prefix.is_empty() {
                    existing.wine_prefix = g.wine_prefix.clone();
                }
                if existing.app_id.is_none() {
                    existing.app_id = g.app_id;
                }
            })
            .or_insert(g);
    }

    let mut list: Vec<LauncherGameEntry> = dedup.into_values().collect();
    list.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
    list
}

#[cfg(target_os = "linux")]
pub fn discover_installed_games_in_home(home: &Path) -> Vec<LauncherGameEntry> {
    let mut raw = Vec::new();
    scan_steam_roots(home, &mut raw);
    scan_heroic_roots(home, &mut raw);
    scan_lutris_and_bottles(home, &mut raw);

    // Desktop `.desktop` Games fallback (only include games categorized as Jogos)
    for app in crate::engine::list_installed_desktop_apps() {
        if app.icon_name.split(',').any(|t| t.trim() == "Jogos") {
            raw.push(LauncherGameEntry {
                id: format!("desktop:{}", app.id),
                launcher: "Desktop".to_string(),
                app_id: None,
                title: app.name,
                exec_hint: app.exec,
                install_dir: String::new(),
                wine_prefix: String::new(),
                tags: Vec::new(),
                genres: Vec::new(),
                categories: Vec::new(),
            });
        }
    }

    finalize_catalog_entries(raw)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WinRegHive {
    Hkcu,
    Hklm,
}

pub fn discover_windows_steam_games_with<F>(
    reg_get: &F,
    program_files_x86: Option<&Path>,
) -> Vec<LauncherGameEntry>
where
    F: Fn(WinRegHive, &str, &str) -> Option<String>,
{
    let mut raw = Vec::new();
    scan_windows_steam_roots_with(reg_get, program_files_x86, &mut raw);
    finalize_catalog_entries(raw)
}

pub fn discover_platform_catalog_games_with(home: Option<&Path>) -> Vec<LauncherGameEntry> {
    #[cfg(target_os = "windows")]
    {
        let _ = home;
        let pf86 = std::env::var_os("ProgramFiles(x86)").map(PathBuf::from);
        return discover_windows_steam_games_with(
            &|hive, subkey, val| match hive {
                WinRegHive::Hkcu => {
                    crate::platform::windows::read_registry_string(true, subkey, val)
                }
                WinRegHive::Hklm => {
                    crate::platform::windows::read_registry_string(false, subkey, val)
                }
            },
            pf86.as_deref(),
        );
    }
    #[cfg(target_os = "linux")]
    {
        let Some(h) = home.filter(|p| !p.as_os_str().is_empty()) else {
            return Vec::new();
        };
        return discover_installed_games_in_home(h);
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = home;
        Vec::new()
    }
}

pub struct RunningProcessSample {
    pub pid: u32,
    pub name: String,
    pub exe: String,
    pub cmds: Vec<String>,
    pub env: HashMap<String, String>,
}

fn metadata_lookup_key(app_id: Option<i64>, title: &str) -> String {
    if let Some(id) = app_id {
        format!("appid:{id}")
    } else {
        format!("title:{}", steam_api::normalize_match_text(title))
    }
}

/// Relógio monotônico: mudar a hora do sistema não adianta nem atrasa as novas tentativas.
fn metadata_clock_ms() -> i64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_millis() as i64
}

pub fn mark_metadata_prefetch_pending(app_id: Option<i64>, title: &str) -> bool {
    begin_metadata_prefetch_at(app_id, title, metadata_clock_ms())
}

/// Reserva a busca de tags de um jogo. `false` = já em andamento, ainda na espera ou sem vaga
/// agora (o próximo tick tenta de novo).
fn begin_metadata_prefetch_at(app_id: Option<i64>, title: &str, now_ms: i64) -> bool {
    let key = metadata_lookup_key(app_id, title);
    let mut guard = PENDING_LOOKUPS.lock();
    let map = guard.get_or_insert_with(HashMap::new);
    if map.get(&key).is_some_and(|st| st.in_flight || now_ms < st.next_retry_ms) {
        return false;
    }
    if map.values().filter(|st| st.in_flight).count() >= MAX_METADATA_LOOKUPS_IN_FLIGHT {
        return false;
    }
    if map.len() >= MAX_METADATA_LOOKUP_ENTRIES && !map.contains_key(&key) {
        // Cheio: descarta só esperas já vencidas; se não houver, a de vencimento mais próximo.
        map.retain(|_, st| st.in_flight || now_ms < st.next_retry_ms);
        if map.len() >= MAX_METADATA_LOOKUP_ENTRIES {
            let oldest = map
                .iter()
                .filter(|(_, st)| !st.in_flight)
                .min_by_key(|(_, st)| st.next_retry_ms)
                .map(|(k, _)| k.clone());
            if let Some(k) = oldest {
                map.remove(&k);
            }
        }
    }
    map.entry(key).or_default().in_flight = true;
    true
}

/// Fim da busca: sem resposta útil (falha, ou jogo que nenhum provedor conhece) espera 30 s, 1, 2,
/// 4, 8 e no máximo 10 min; sucesso zera a contagem e mantém 30 s de folga.
fn finish_metadata_prefetch_at(app_id: Option<i64>, title: &str, ok: bool, now_ms: i64) {
    let mut guard = PENDING_LOOKUPS.lock();
    let map = guard.get_or_insert_with(HashMap::new);
    let st = map.entry(metadata_lookup_key(app_id, title)).or_default();
    st.in_flight = false;
    let wait = if ok {
        st.failures = 0;
        METADATA_RETRY_BASE_MS
    } else {
        st.failures = st.failures.saturating_add(1);
        (METADATA_RETRY_BASE_MS << (st.failures - 1).min(5)).min(METADATA_RETRY_MAX_MS)
    };
    st.next_retry_ms = now_ms + wait;
}

/// Executa a busca reservada e sempre devolve a vaga, mesmo se `resolve` entrar em pânico.
fn run_metadata_prefetch(app_id: Option<i64>, title: &str, resolve: impl FnOnce() -> bool) {
    struct Release<'a>(Option<i64>, &'a str, bool);
    impl Drop for Release<'_> {
        fn drop(&mut self) {
            finish_metadata_prefetch_at(self.0, self.1, self.2, metadata_clock_ms());
        }
    }
    let mut release = Release(app_id, title, false);
    release.2 = resolve();
}

#[cfg(test)]
fn reset_metadata_prefetch_for_test() {
    *PENDING_LOOKUPS.lock() = None;
}

/// `now < last` = relógio do sistema voltou: não pode suspender o filtro até a hora alcançar.
fn enforce_is_throttled(now_ms: i64, last_ms: i64) -> bool {
    (0..1800).contains(&(now_ms - last_ms))
}

enum ProcessEnforceOutcome {
    None,
    Blocked(LauncherBlockEvent),
    KillFailed(LauncherKillFailureEvent),
}

fn compact_alnum_text(input: &str) -> String {
    steam_api::normalize_match_text(input)
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect()
}

/// Lista única de programas comuns (gerenciador de arquivos, shell da área de trabalho,
/// terminal, editor/IDE, Office, leitor de PDF, tocador de mídia, mensageiro, navegador,
/// e o próprio Chronos) que NUNCA podem ser fechados ou mortos pelo filtro de jogos.
/// Comparação EXATA após normalização (lowercase, basename, sem `.exe`).
const COMMON_PROGRAM_NAMES: &[&str] = &[
    // Gerenciadores de arquivos
    "explorer",
    "files",
    "nautilus",
    "org.gnome.nautilus",
    "dolphin",
    "org.kde.dolphin",
    "thunar",
    "nemo",
    "pcmanfm",
    "pcmanfm-qt",
    "caja",
    "spacefm",
    "ranger",
    "yazi",
    "lf",
    "mc",
    "krusader",
    "doublecmd",
    "totalcmd",
    "totalcmd64",
    // Shell da área de trabalho / compositores / barras / utilitários do SO
    "shellexperiencehost",
    "searchhost",
    "startmenuexperiencehost",
    "applicationframehost",
    "dwm",
    "taskmgr",
    "control",
    "systemsettings",
    "mmc",
    "regedit",
    "sihost",
    "ctfmon",
    "runtimebroker",
    "lockapp",
    "screenclippinghost",
    "snippingtool",
    "gnome-shell",
    "plasmashell",
    "kwin",
    "kwin_x11",
    "kwin_wayland",
    "xfdesktop",
    "xfce4-panel",
    "waybar",
    "polybar",
    "rofi",
    "wofi",
    "fuzzel",
    "dmenu",
    "sway",
    "hyprland",
    "mutter",
    "cinnamon",
    "mate-panel",
    "lxqt-panel",
    "xdg-desktop-portal",
    "xdg-desktop-portal-gtk",
    "xdg-desktop-portal-kde",
    "xdg-desktop-portal-hyprland",
    "org.gnome.settings",
    "gnome-control-center",
    // Terminais e shells
    "windowsterminal",
    "wt",
    "cascadia_hosting_window_class",
    "openconsole",
    "conhost",
    "cmd",
    "powershell",
    "pwsh",
    "mintty",
    "putty",
    "wezterm",
    "wezterm-gui",
    "kitty",
    "alacritty",
    "ghostty",
    "com.mitchellh.ghostty",
    "foot",
    "gnome-terminal",
    "gnome-terminal-server",
    "org.gnome.terminal",
    "org.gnome.console",
    "kgx",
    "konsole",
    "org.kde.konsole",
    "xfce4-terminal",
    "terminator",
    "tilix",
    "xterm",
    "uxterm",
    "urxvt",
    "rxvt",
    "st",
    "sakura",
    "lxterminal",
    "mate-terminal",
    "terminology",
    "guake",
    "yakuake",
    "rio",
    "warp-terminal",
    "tabby",
    "hyper",
    "bash",
    "zsh",
    "fish",
    "sh",
    "dash",
    "tmux",
    "screen",
    // Editores e IDEs
    "notepad",
    "notepad++",
    "wordpad",
    "write",
    "code",
    "code-oss",
    "vscodium",
    "codium",
    "code-insiders",
    "cursor",
    "windsurf",
    "zed",
    "zed-editor",
    "dev.zed.zed",
    "sublime_text",
    "subl",
    "atom",
    "pulsar",
    "gedit",
    "org.gnome.gedit",
    "org.gnome.texteditor",
    "gnome-text-editor",
    "kate",
    "org.kde.kate",
    "kwrite",
    "mousepad",
    "leafpad",
    "pluma",
    "geany",
    "xed",
    "vim",
    "nvim",
    "neovim",
    "gvim",
    "emacs",
    "nano",
    "helix",
    "hx",
    "devenv",
    "rider64",
    "clion64",
    "clion",
    "idea64",
    "idea",
    "pycharm64",
    "pycharm",
    "webstorm64",
    "webstorm",
    "goland64",
    "goland",
    "rustrover64",
    "rustrover",
    "studio64",
    "eclipse",
    "netbeans",
    "qtcreator",
    "xcode",
    "obsidian",
    "notion",
    "logseq",
    "joplin",
    "typora",
    "marktext",
    "anki",
    // Office
    "winword",
    "excel",
    "powerpnt",
    "outlook",
    "olk",
    "onenote",
    "msaccess",
    "mspub",
    "visio",
    "winproj",
    "soffice",
    "soffice.bin",
    "libreoffice",
    "swriter",
    "scalc",
    "simpress",
    "sdraw",
    "smath",
    "sbase",
    "org.libreoffice.libreoffice",
    "onlyoffice-desktopeditors",
    "desktopeditors",
    "wps",
    "et",
    "wpp",
    "abiword",
    "gnumeric",
    // Leitores de PDF
    "acrobat",
    "acrord32",
    "foxitpdfreader",
    "foxitreader",
    "sumatrapdf",
    "pdf24",
    "nitro",
    "okular",
    "org.kde.okular",
    "evince",
    "org.gnome.evince",
    "papers",
    "org.gnome.papers",
    "zathura",
    "mupdf",
    "xreader",
    "atril",
    "qpdfview",
    "sioyek",
    "calibre",
    "ebook-viewer",
    // Tocadores de mídia
    "vlc",
    "org.videolan.vlc",
    "mpv",
    "io.mpv.mpv",
    "celluloid",
    "io.github.celluloid_player.celluloid",
    "totem",
    "org.gnome.totem",
    "smplayer",
    "kmplayer",
    "kodi",
    "wmplayer",
    "media_player",
    "video.ui",
    "microsoft.media.player",
    "mpc-hc",
    "mpc-hc64",
    "mpc-be",
    "mpc-be64",
    "potplayermini64",
    "potplayermini",
    "potplayer",
    "kmplayer64",
    "foobar2000",
    "aimp",
    "winamp",
    "musicbee",
    "spotify",
    "itunes",
    "applemusic",
    "rhythmbox",
    "org.gnome.rhythmbox3",
    "clementine",
    "strawberry",
    "elisa",
    "audacious",
    "deadbeef",
    "amberol",
    "lollypop",
    "plex",
    "plexmediaplayer",
    "jellyfinmediaplayer",
    "obs",
    "obs64",
    "com.obsproject.studio",
    "audacity",
    // Mensageiros
    "discord",
    "discordptb",
    "discordcanary",
    "com.discordapp.discord",
    "vesktop",
    "armcord",
    "webcord",
    "slack",
    "com.slack.slack",
    "teams",
    "ms-teams",
    "msteams",
    "zoom",
    "us.zoom.zoom",
    "telegram",
    "telegram-desktop",
    "org.telegram.desktop",
    "ayugram",
    "whatsapp",
    "whatsapp.root",
    "signal",
    "signal-desktop",
    "org.signal.signal",
    "skype",
    "viber",
    "line",
    "wechat",
    "element",
    "element-desktop",
    "im.riot.riot",
    "thunderbird",
    "org.mozilla.thunderbird",
    "geary",
    "mailspring",
    "mattermost",
    "rocketchat",
    "hexchat",
    "pidgin",
    "mumble",
    "teamspeak",
    "ts3client_win64",
    // Navegadores
    "chrome",
    "google-chrome",
    "google-chrome-stable",
    "google-chrome-beta",
    "google-chrome-unstable",
    "com.google.chrome",
    "chromium",
    "chromium-browser",
    "org.chromium.chromium",
    "ungoogled-chromium",
    "msedge",
    "microsoft-edge",
    "microsoft-edge-stable",
    "microsoft-edge-beta",
    "microsoft-edge-dev",
    "com.microsoft.edge",
    "firefox",
    "firefox-esr",
    "firefox-bin",
    "org.mozilla.firefox",
    "navigator",
    "brave",
    "brave-browser",
    "com.brave.browser",
    "opera",
    "opera-gx",
    "operagx",
    "vivaldi",
    "vivaldi-bin",
    "vivaldi-stable",
    "zen",
    "zen-bin",
    "zen-browser",
    "app.zen_browser.zen",
    "io.github.zen_browser.zen",
    "waterfox",
    "librewolf",
    "io.gitlab.librewolf-community",
    "floorp",
    "one.ablaze.floorp",
    "torbrowser",
    "palemoon",
    "seamonkey",
    "epiphany",
    "org.gnome.epiphany",
    "falkon",
    "qutebrowser",
    "midori",
    "arc",
    "comet",
    "duckduckgo",
    "thorium",
    "thorium-browser",
    // O próprio Chronos
    "chronos",
    "chronos_app",
    "chronos-app",
    "chronos_app.dev",
    "chronos_proxy",
    "chronos-proxy",
    "chronos_guard_win",
    "chronos-guard",
    "chronos_vault",
    "chronos-vault",
    "com.example.chronos_app",
    "com.example.chronos_app.dev",
    "io.github.danielwu05.chronos",
    "io.github.danielwu05.chronos.dev",
];

fn normalize_process_or_class_stem(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches(['"', '\'']).trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_ascii_lowercase();
    let base = lower.rsplit(['/', '\\']).next().unwrap_or(&lower).trim();
    base.strip_suffix(".exe").unwrap_or(base).to_string()
}

fn is_common_program_identifier(raw: &str) -> bool {
    let stem = normalize_process_or_class_stem(raw);
    if stem.is_empty() {
        return false;
    }
    crate::self_guard::is_chronos_app_target(&stem)
        || COMMON_PROGRAM_NAMES.contains(&stem.as_str())
}

fn is_common_program_window(
    w: &detector::WindowInfo,
    proc_sample: Option<&RunningProcessSample>,
) -> bool {
    is_common_program_identifier(&w.class)
        || is_common_program_identifier(&w.initial_class)
        || proc_sample.is_some_and(|p| {
            is_common_program_identifier(&p.name) || is_common_program_identifier(&p.exe)
        })
}

fn is_protected_process_identity(exe_name: &str, exe_path: Option<&str>) -> bool {
    if crate::self_guard::is_chronos_app_target(exe_name)
        || exe_path.is_some_and(crate::self_guard::is_chronos_app_target)
    {
        return true;
    }
    #[cfg(any(target_os = "windows", test))]
    {
        let name_or_path = if !exe_name.trim().is_empty() {
            exe_name
        } else {
            exe_path.unwrap_or("")
        };
        if !name_or_path.trim().is_empty()
            && crate::platform::windows::guard::is_protected_system_process(name_or_path, exe_path)
        {
            return true;
        }
    }
    #[cfg(not(any(target_os = "windows", test)))]
    {
        let stem = normalize_process_or_class_stem(exe_name);
        if matches!(
            stem.as_str(),
            "systemd"
                | "init"
                | "kthreadd"
                | "dbus-daemon"
                | "dbus-broker"
                | "gnome-shell"
                | "plasmashell"
                | "kwin_wayland"
                | "kwin_x11"
                | "hyprland"
                | "sway"
                | "xwayland"
                | "polkitd"
                | "gdm"
                | "sddm"
                | "lightdm"
        ) {
            return true;
        }
    }
    false
}

fn is_protected_process_for_filter(pid: u32, exe_name: &str, exe_path: Option<&str>) -> bool {
    if pid == 0 || pid == std::process::id() {
        return true;
    }
    #[cfg(target_os = "windows")]
    if pid <= 4 {
        return true;
    }
    #[cfg(not(target_os = "windows"))]
    if pid <= 1 {
        return true;
    }
    is_protected_process_identity(exe_name, exe_path)
}

fn is_protected_window_identity(
    w: &detector::WindowInfo,
    proc_sample: Option<&RunningProcessSample>,
) -> bool {
    if let Some(p) = proc_sample {
        let exe_opt = (!p.exe.trim().is_empty()).then_some(p.exe.as_str());
        if is_protected_process_identity(&p.name, exe_opt) {
            return true;
        }
    }
    is_protected_process_identity(&w.class, None)
        || is_protected_process_identity(&w.initial_class, None)
}

fn is_protected_window_process(
    w: &detector::WindowInfo,
    proc_sample: Option<&RunningProcessSample>,
) -> bool {
    w.pid == 0
        || (proc_sample.is_some_and(|p| {
            let exe_opt = (!p.exe.trim().is_empty()).then_some(p.exe.as_str());
            is_protected_process_for_filter(w.pid, &p.name, exe_opt)
        }))
        || is_protected_window_identity(w, proc_sample)
}

fn enforce_single_process_outcome_with<P, K>(
    catalog: &[LauncherGameEntry],
    by_appid: &HashMap<i64, &LauncherGameEntry>,
    filters: &db::FocusFilters,
    pid: u32,
    pname: &str,
    exe_str: &str,
    cmds: &[String],
    cmd_joined: &str,
    env: &HashMap<String, String>,
    prefetch: &mut P,
    kill_pid: &mut K,
) -> ProcessEnforceOutcome
where
    P: FnMut(Option<i64>, &str),
    K: FnMut(u32) -> bool,
{
    let exe_opt = (!exe_str.trim().is_empty()).then_some(exe_str);
    if is_protected_process_for_filter(pid, pname, exe_opt)
        || is_common_program_identifier(pname)
        || exe_opt.is_some_and(is_common_program_identifier)
    {
        return ProcessEnforceOutcome::None;
    }

    let matched_entry =
        match_running_process_to_catalog(catalog, by_appid, pname, exe_str, cmds, cmd_joined, env);

    let Some((app_id, title, launcher)) = matched_entry else {
        return ProcessEnforceOutcome::None;
    };
    let cached_meta = steam_api::lookup_cached_only(app_id, &title);
    if cached_meta.as_ref().map_or(true, steam_api::is_dom_learned_only) {
        prefetch(app_id, &title);
    }
    if let Some((kind, term)) =
        steam_api::match_game_against_filters(&title, &[], cached_meta.as_ref(), filters)
    {
        let killed = kill_pid(pid);
        if killed {
            eprintln!(
                "chronos launcher block: killed=true pid={pid} name={pname} title={title} reason={kind}:{term}"
            );
            return ProcessEnforceOutcome::Blocked(LauncherBlockEvent {
                title,
                launcher,
                reason: format!("{kind}: {term}"),
                timestamp_utc: now_utc(),
            });
        }
        return ProcessEnforceOutcome::KillFailed(LauncherKillFailureEvent {
            pid,
            process_name: pname.to_string(),
            title,
            launcher,
            reason: format!("{kind}: {term}"),
            timestamp_utc: now_utc(),
        });
    }
    ProcessEnforceOutcome::None
}

fn enforce_single_process_with<P, K>(
    catalog: &[LauncherGameEntry],
    by_appid: &HashMap<i64, &LauncherGameEntry>,
    filters: &db::FocusFilters,
    pid: u32,
    pname: &str,
    exe_str: &str,
    cmds: &[String],
    cmd_joined: &str,
    env: &HashMap<String, String>,
    prefetch: &mut P,
    kill_pid: &mut K,
) -> Option<LauncherBlockEvent>
where
    P: FnMut(Option<i64>, &str),
    K: FnMut(u32) -> bool,
{
    match enforce_single_process_outcome_with(
        catalog, by_appid, filters, pid, pname, exe_str, cmds, cmd_joined, env, prefetch, kill_pid,
    ) {
        ProcessEnforceOutcome::Blocked(ev) => Some(ev),
        ProcessEnforceOutcome::None | ProcessEnforceOutcome::KillFailed(_) => None,
    }
}

pub fn enforce_running_processes_with<P, K>(
    catalog: &[LauncherGameEntry],
    by_appid: &HashMap<i64, &LauncherGameEntry>,
    filters: &db::FocusFilters,
    processes: &[RunningProcessSample],
    mut prefetch: P,
    mut kill_pid: K,
) -> Option<LauncherBlockEvent>
where
    P: FnMut(Option<i64>, &str),
    K: FnMut(u32) -> bool,
{
    if !filters.launcher_filter_enabled
        || (filters.launcher_blocked_tags.is_empty() && filters.launcher_blocked_names.is_empty())
    {
        return None;
    }
    let mut blocked_event: Option<LauncherBlockEvent> = None;
    for proc in processes {
        let cmd_joined = proc.cmds.join(" ").to_lowercase();
        if is_pure_launcher_binary(&proc.name, &cmd_joined) {
            continue;
        }
        if let Some(ev) = enforce_single_process_with(
            catalog,
            by_appid,
            filters,
            proc.pid,
            &proc.name,
            &proc.exe,
            &proc.cmds,
            &cmd_joined,
            &proc.env,
            &mut prefetch,
            &mut kill_pid,
        ) {
            blocked_event = Some(ev);
        }
    }
    blocked_event
}

pub fn discover_installed_games(enrich_via_steam: bool) -> Vec<LauncherGameEntry> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut list = discover_platform_catalog_games_with(home.as_deref());

    if enrich_via_steam {
        let missing_ids: Vec<i64> = list
            .iter()
            .filter_map(|g| {
                if g.tags.is_empty() && g.genres.is_empty() {
                    g.app_id
                } else {
                    None
                }
            })
            .take(40)
            .collect();
        if !missing_ids.is_empty() {
            let fetched = steam_api::run_async_blocking(async move {
                steam_api::fetch_batch_by_appids_async(&missing_ids).await
            });
            for g in &mut list {
                if let Some(id) = g.app_id {
                    if let Some(meta) = fetched.get(&id) {
                        g.tags = meta.tags.clone();
                        g.genres = meta.genres.clone();
                        g.categories = meta.categories.clone();
                    }
                }
            }
        }
        // Resolve a batch of non-Steam titles (Epic/GOG/Lutris/Itch) via the multi-provider cascade.
        for g in list.iter_mut().filter(|g| g.app_id.is_none() && g.tags.is_empty()).take(16) {
            let hint = g.title.clone();
            if let Some(meta) = steam_api::run_async_blocking(async move {
                steam_api::resolve_game_metadata_async(None, &hint).await
            }) {
                g.app_id = meta.app_id;
                g.tags = meta.tags;
                g.genres = meta.genres;
                g.categories = meta.categories;
            }
        }
    }

    *GAME_CATALOG_CACHE.lock() = Some((now_utc(), list.clone()));
    list
}

pub fn cached_catalog_at(
    now: i64,
    discover: impl FnOnce() -> Vec<LauncherGameEntry>,
) -> Vec<LauncherGameEntry> {
    {
        let cache = GAME_CATALOG_CACHE.lock();
        if let Some((ts, ref list)) = *cache {
            if (0..60).contains(&(now - ts)) {
                return list.clone();
            }
        }
    }
    let list = discover();
    *GAME_CATALOG_CACHE.lock() = Some((now, list.clone()));
    list
}

fn cached_catalog() -> Vec<LauncherGameEntry> {
    cached_catalog_at(now_utc(), || {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        discover_platform_catalog_games_with(home.as_deref())
    })
}

pub fn clean_launcher_window_title(raw_title: &str) -> String {
    let mut t = raw_title.trim().to_string();
    for suffix in [" - Steam", " — Heroic", " - Heroic Games Launcher", " - Lutris", " - Bottles"] {
        if let Some(stripped) = t.strip_suffix(suffix) {
            t = stripped.trim().to_string();
        }
    }
    for prefix in [
        "Steam Community :: Guide :: ",
        "Comunidade Steam :: Guia :: ",
        "Steam Community :: Discussions :: ",
        "Comunidade Steam :: Discussões :: ",
        "Steam Community :: Artwork :: ",
        "Comunidade Steam :: Arte :: ",
        "Steam Community :: ",
        "Comunidade Steam :: ",
        "Guides :: ",
        "Guias :: ",
        "Discussions :: ",
        "Discussões :: ",
        "Artwork :: ",
        "Arte :: ",
        "Workshop :: ",
        "Oficina :: ",
    ] {
        if let Some(idx) = t.to_lowercase().find(&prefix.to_lowercase()) {
            if idx == 0 {
                t = t[prefix.len()..].trim().to_string();
            }
        }
    }
    t
}

pub fn extract_appid_from_cmd(cmd_args: &[String]) -> Option<i64> {
    for arg in cmd_args {
        let lower = arg.to_ascii_lowercase();
        for key in ["steamappid=", "appid="] {
            if let Some(pos) = lower.find(key) {
                let digits: String = lower[pos + key.len()..]
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                if let Ok(id) = digits.parse::<i64>() {
                    if id > 0 {
                        return Some(id);
                    }
                }
            }
        }
    }
    None
}

fn trigger_async_metadata_prefetch(app_id: Option<i64>, title: &str) {
    if !mark_metadata_prefetch_pending(app_id, title) {
        return;
    }
    let title_owned = title.to_string();
    let spawned = std::thread::Builder::new()
        .name("launcher-tags".to_string())
        .spawn(move || {
            run_metadata_prefetch(app_id, &title_owned, || {
                let hint = title_owned.clone();
                let res = steam_api::run_async_blocking(async move {
                    steam_api::resolve_game_metadata_with_status_async(app_id, &hint).await
                });
                !res.transient_error
                    && res.metadata.is_some_and(|m| !steam_api::is_dom_learned_only(&m))
            });
        });
    if spawned.is_err() {
        finish_metadata_prefetch_at(app_id, title, false, metadata_clock_ms());
    }
}

fn is_launcher_host_window(w: &detector::WindowInfo) -> bool {
    let c = w.class.to_lowercase();
    let ic = w.initial_class.to_lowercase();
    matches!(
        c.as_str(),
        "steam"
            | "steam.exe"
            | "steamwebhelper"
            | "steamwebhelper.exe"
            | "steamservice"
            | "steamservice.exe"
            | "heroic"
            | "com.heroicgameslauncher.hgl"
            | "lutris"
            | "net.lutris.lutris"
            | "bottles"
            | "itch"
    ) || matches!(
        ic.as_str(),
        "steam"
            | "steam.exe"
            | "steamwebhelper"
            | "steamwebhelper.exe"
            | "steamservice"
            | "steamservice.exe"
            | "heroic"
            | "com.heroicgameslauncher.hgl"
            | "lutris"
            | "net.lutris.lutris"
            | "bottles"
            | "itch"
    )
}

fn is_pure_launcher_binary(proc_name: &str, cmd_joined_lower: &str) -> bool {
    let lower = proc_name.trim().to_lowercase();
    detector::is_lutris_client_process(&lower, cmd_joined_lower)
        || matches!(
            lower.as_str(),
            "steam"
                | "steam.exe"
                | "steamwebhelper"
                | "steamwebhelper.exe"
                | "steamservice"
                | "steamservice.exe"
                | "heroic"
                | "com.heroicgameslauncher.hgl"
                | "lutris"
                | "net.lutris.lutris"
                | "bottles"
                | "itch"
                | "bwrap"
                | "zypak-sandbox"
                | "zypak-helper"
                | "xdg-dbus-proxy"
                | "chronos_app"
                | "chronos_app.exe"
                | "chronos_proxy"
                | "chronos_proxy.exe"
                | "chronos_guard_win"
                | "chronos_guard_win.exe"
        )
}

fn split_path_components_lower(raw: &str) -> Vec<String> {
    let trimmed = raw.trim().trim_matches(['"', '\'']);
    let stripped = trimmed
        .strip_prefix(r"\\?\")
        .or_else(|| trimmed.strip_prefix("//?/"))
        .unwrap_or(trimmed);
    stripped
        .split(['/', '\\'])
        .filter(|c| !c.is_empty() && *c != ".")
        .map(|c| c.to_lowercase())
        .collect()
}

fn path_components_start_with_dir(path_comps: &[String], dir_comps: &[String]) -> bool {
    if dir_comps.len() < 2 || path_comps.len() <= dir_comps.len() {
        return false;
    }
    if path_comps.starts_with(dir_comps) {
        return true;
    }
    // Wine / Proton on Linux maps host paths under `Z:\...`.
    if path_comps.first().map(|s| s.as_str()) == Some("z:")
        && !dir_comps.first().map(|s| s.ends_with(':')).unwrap_or(false)
        && path_comps.len() > dir_comps.len() + 1
    {
        return path_comps[1..].starts_with(dir_comps);
    }
    false
}

pub fn exe_is_inside_install_dir(exe_or_cmd_path: &str, install_dir: &str) -> bool {
    let dir_comps = split_path_components_lower(install_dir);
    if dir_comps.len() < 2 {
        return false;
    }
    let dir_char_len: usize = dir_comps.iter().map(|c| c.len() + 1).sum();
    if dir_char_len < 6 {
        return false;
    }
    let exe_comps = split_path_components_lower(exe_or_cmd_path);
    path_components_start_with_dir(&exe_comps, &dir_comps)
}

fn normalize_prefix_path(raw: &str) -> String {
    raw.trim()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_lowercase()
}

pub fn match_running_process_to_catalog(
    catalog: &[LauncherGameEntry],
    by_appid: &HashMap<i64, &LauncherGameEntry>,
    pname: &str,
    exe_str: &str,
    cmds: &[String],
    cmd_joined_lower: &str,
    env: &HashMap<String, String>,
) -> Option<(Option<i64>, String, String)> {
    if is_pure_launcher_binary(pname, cmd_joined_lower) {
        return None;
    }

    if let Some(appid) = extract_appid_from_cmd(cmds)
        .or_else(|| detector::extract_steam_appid_from_env(env))
    {
        if let Some(g) = by_appid.get(&appid) {
            return Some((Some(appid), g.title.clone(), g.launcher.clone()));
        }
        return Some((Some(appid), pname.to_string(), "Steam".to_string()));
    }

    if let Some(umu_id) = env
        .get("UMU_ID")
        .or_else(|| env.get("LUTRIS_GAME_UUID"))
        .or_else(|| env.get("LUTRIS_GAME_ID"))
    {
        let u_low = umu_id.trim().to_lowercase();
        let slug_candidate = u_low.strip_prefix("umu-").unwrap_or(&u_low);
        if !slug_candidate.is_empty() {
            if let Some(g) = catalog.iter().find(|g| {
                let id_slug = g
                    .id
                    .strip_prefix("lutris:")
                    .or_else(|| g.id.strip_prefix("Lutris:"))
                    .unwrap_or(&g.id)
                    .to_lowercase();
                id_slug == slug_candidate
            }) {
                return Some((g.app_id, g.title.clone(), g.launcher.clone()));
            }
        }
    }

    if let Some(g) = catalog
        .iter()
        .filter(|g| {
            exe_is_inside_install_dir(exe_str, &g.install_dir)
                || cmds
                    .iter()
                    .any(|arg| exe_is_inside_install_dir(arg, &g.install_dir))
                || (cmds.is_empty()
                    && !cmd_joined_lower.is_empty()
                    && exe_is_inside_install_dir(cmd_joined_lower, &g.install_dir))
                || detector::exec_matches_process(&g.exec_hint, pname, exe_str, cmd_joined_lower)
        })
        .max_by_key(|g| g.install_dir.len())
    {
        return Some((g.app_id, g.title.clone(), g.launcher.clone()));
    }

    if let Some(prefix_val) = env.get("WINEPREFIX") {
        let env_prefix = normalize_prefix_path(prefix_val);
        if !env_prefix.is_empty() && env_prefix.len() >= 8 && !env_prefix.ends_with("/.wine") {
            if let Some(g) = catalog.iter().find(|g| {
                let gp = normalize_prefix_path(&g.wine_prefix);
                !gp.is_empty() && gp.len() >= 8 && !gp.ends_with("/.wine") && gp == env_prefix
            }) {
                return Some((g.app_id, g.title.clone(), g.launcher.clone()));
            }
        }
    }

    None
}

pub fn last_block_event() -> Option<LauncherBlockEvent> {
    LAST_BLOCK_EVENT.lock().clone()
}

pub fn last_kill_failure_event() -> Option<LauncherKillFailureEvent> {
    LAST_KILL_FAILURE_EVENT.lock().clone()
}

/// Reseta o throttle e caches pendentes para reavaliar imediatamente após atualização de filtros.
pub fn invalidate_launcher_caches() {
    *LAST_ENFORCE_MS.lock() = 0;
    *LAST_BLOCK_EVENT.lock() = None;
    *LAST_KILL_FAILURE_EVENT.lock() = None;
    if let Some(set) = FAILED_KILL_REPORTED.lock().as_mut() {
        set.clear();
    }
    // Filtro novo: quem esperava tenta já; quem está em andamento termina (o resultado serve igual).
    if let Some(map) = PENDING_LOOKUPS.lock().as_mut() {
        map.retain(|_, st| st.in_flight);
    }
}

fn identifier_matches_game_name(id: &str, game_name: &str) -> bool {
    let stem = normalize_process_or_class_stem(id);
    if stem.is_empty() {
        return false;
    }
    let g_norm = steam_api::normalize_match_text(game_name);
    let g_compact = compact_alnum_text(game_name);
    if g_norm.is_empty() {
        return false;
    }

    let check_token = |tok: &str| -> bool {
        let tok_norm = steam_api::normalize_match_text(tok);
        let tok_compact = compact_alnum_text(tok);
        (!tok_norm.is_empty() && tok_norm == g_norm)
            || (g_compact.len() >= 4 && !tok_compact.is_empty() && tok_compact == g_compact)
    };

    if check_token(&stem) {
        return true;
    }
    if let Some((_, last_seg)) = stem.rsplit_once('.') {
        if check_token(last_seg) {
            return true;
        }
    }
    false
}

/// `needle` aparece em `text` sem estar colado a outra letra ou número.
fn contains_whole_words(text: &str, needle: &str) -> bool {
    !needle.is_empty()
        && text.match_indices(needle).any(|(i, m)| {
            !text[..i].chars().next_back().is_some_and(char::is_alphanumeric)
                && !text[i + m.len()..].chars().next().is_some_and(char::is_alphanumeric)
        })
}

fn title_is_game_or_with_suffix(window_title: &str, game_name: &str) -> bool {
    let t_norm = steam_api::normalize_match_text(window_title);
    let g_norm = steam_api::normalize_match_text(game_name);
    if t_norm.is_empty() || g_norm.is_empty() {
        return false;
    }
    if t_norm == g_norm {
        return true;
    }
    if g_norm.chars().count() < 3 {
        return false;
    }
    if let Some(rest) = t_norm.strip_prefix(&g_norm) {
        return rest.starts_with([' ', ':', '*', '(', '[']);
    }
    false
}

fn parse_steam_app_id_from_window(w: &detector::WindowInfo) -> Option<i64> {
    let c = w.class.trim().to_ascii_lowercase();
    let ic = w.initial_class.trim().to_ascii_lowercase();
    c.strip_prefix("steam_app_")
        .or_else(|| ic.strip_prefix("steam_app_"))
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|&id| id > 0)
}

fn record_kill_failure_once(
    fail: LauncherKillFailureEvent,
    kill_failures: &mut Vec<LauncherKillFailureEvent>,
    notify: &mut impl FnMut(LauncherNotifyMessage),
) {
    let key = (fail.pid, fail.process_name.to_lowercase());
    let first_time = {
        let mut guard = FAILED_KILL_REPORTED.lock();
        let set = guard.get_or_insert_with(HashSet::new);
        if set.len() > 256 {
            set.clear();
        }
        set.insert(key)
    };
    if first_time {
        eprintln!(
            "chronos launcher kill_failed: pid={} name={} title={} reason={}",
            fail.pid, fail.process_name, fail.title, fail.reason
        );
        notify(LauncherNotifyMessage {
            summary: "Falha ao encerrar jogo bloqueado".to_string(),
            body: format!(
                "{} (PID {}): não foi possível encerrar ({})",
                fail.title, fail.pid, fail.reason
            ),
        });
        kill_failures.push(fail);
    }
}

fn clear_kill_failure_for(pid: u32, pname: &str) {
    let key = (pid, pname.to_lowercase());
    if let Some(set) = FAILED_KILL_REPORTED.lock().as_mut() {
        set.remove(&key);
    }
}

pub fn enforce_launcher_cycle_with<P, C, K, N>(
    catalog: &[LauncherGameEntry],
    by_appid: &HashMap<i64, &LauncherGameEntry>,
    filters: &db::FocusFilters,
    processes: &[RunningProcessSample],
    windows: &[detector::WindowInfo],
    mut prefetch: P,
    mut close_window: C,
    mut kill_pid: K,
    mut notify: N,
) -> LauncherEnforceOutcome
where
    P: FnMut(Option<i64>, &str),
    C: FnMut(&detector::WindowInfo, &str) -> bool,
    K: FnMut(u32, &str) -> bool,
    N: FnMut(LauncherNotifyMessage),
{
    if !filters.launcher_filter_enabled
        || (filters.launcher_blocked_tags.is_empty() && filters.launcher_blocked_names.is_empty())
    {
        return LauncherEnforceOutcome::default();
    }

    // Prune reported-failure entries whose PID is no longer live.
    {
        let mut live_pids: HashSet<u32> = processes.iter().map(|p| p.pid).collect();
        for w in windows {
            if w.pid > 0 {
                live_pids.insert(w.pid);
            }
        }
        if let Some(set) = FAILED_KILL_REPORTED.lock().as_mut() {
            set.retain(|(pid, _)| live_pids.contains(pid));
        }
    }

    let procs_by_pid: HashMap<u32, &RunningProcessSample> = processes
        .iter()
        .filter(|p| p.pid > 0)
        .map(|p| (p.pid, p))
        .collect();

    let mut blocked_event: Option<LauncherBlockEvent> = None;
    let mut kill_failures: Vec<LauncherKillFailureEvent> = Vec::new();

    for proc in processes {
        let cmd_joined = proc.cmds.join(" ").to_lowercase();
        if is_pure_launcher_binary(&proc.name, &cmd_joined) {
            continue;
        }
        match enforce_single_process_outcome_with(
            catalog,
            by_appid,
            filters,
            proc.pid,
            &proc.name,
            &proc.exe,
            &proc.cmds,
            &cmd_joined,
            &proc.env,
            &mut prefetch,
            &mut |pid| kill_pid(pid, "launcher_filter"),
        ) {
            ProcessEnforceOutcome::None => {}
            ProcessEnforceOutcome::Blocked(ev) => {
                clear_kill_failure_for(proc.pid, &proc.name);
                blocked_event = Some(ev);
            }
            ProcessEnforceOutcome::KillFailed(fail) => {
                record_kill_failure_once(fail, &mut kill_failures, &mut notify);
            }
        }
    }

    for w in windows {
        if w.is_browser()
            || crate::self_guard::is_chronos_window(&w.class, &w.initial_class)
            || crate::self_guard::is_chronos_block_page_title(&w.title)
            || w.title.trim().is_empty()
        {
            continue;
        }
        let cleaned = clean_launcher_window_title(&w.title);
        if cleaned.is_empty()
            || cleaned.eq_ignore_ascii_case("steam")
            || cleaned.eq_ignore_ascii_case("heroic games launcher")
            || cleaned.eq_ignore_ascii_case("heroic")
            || cleaned.eq_ignore_ascii_case("com.heroicgameslauncher.hgl")
            || cleaned.eq_ignore_ascii_case("lutris")
            || cleaned.eq_ignore_ascii_case("net.lutris.lutris")
            || cleaned.eq_ignore_ascii_case("bottles")
            || w.is_launcher_chrome()
        {
            continue;
        }

        let proc_sample = (w.pid > 0).then(|| procs_by_pid.get(&w.pid).copied()).flatten();
        let is_launcher_host = is_launcher_host_window(w);

        let win_appid = parse_steam_app_id_from_window(w);

        let (catalog_hit, effective_title, effective_appid, matched_launcher): (
            Option<&LauncherGameEntry>,
            String,
            Option<i64>,
            String,
        ) = if is_launcher_host {
            // Requisito 4: janela DO launcher mostrando jogo proibido — preserva o comportamento
            // de busca por título da subjanela do launcher e fecha apenas a janela (não mata o launcher).
            let hit = win_appid
                .and_then(|id| by_appid.get(&id).copied())
                .or_else(|| {
                    // O nome mais longo ganha: "Hades II" não vira "Hades", nem "SteamWorld" vira "Steam".
                    let c_norm = steam_api::normalize_match_text(&cleaned);
                    catalog
                        .iter()
                        .map(|g| (steam_api::normalize_match_text(&g.title), g))
                        .filter(|(g_norm, _)| contains_whole_words(&c_norm, g_norm))
                        .max_by_key(|(g_norm, _)| g_norm.len())
                        .map(|(_, g)| g)
                });
            let eff_title = hit.map(|g| g.title.clone()).unwrap_or_else(|| cleaned.clone());
            let eff_appid = win_appid.or_else(|| hit.and_then(|g| g.app_id));
            let launcher = hit
                .map(|g| g.launcher.clone())
                .unwrap_or_else(|| "Launcher".to_string());
            (hit, eff_title, eff_appid, launcher)
        } else {
            // Requisito 2 & 3: nunca fechar/matar programa comum nem processo protegido do sistema.
            if is_common_program_window(w, proc_sample)
                || is_protected_window_identity(w, proc_sample)
                || (w.pid > 0 && is_protected_window_process(w, proc_sample))
            {
                continue;
            }

            let proc_cmd_joined = proc_sample
                .map(|p| p.cmds.join(" ").to_lowercase())
                .unwrap_or_default();
            let proc_appid = proc_sample.and_then(|p| {
                extract_appid_from_cmd(&p.cmds)
                    .or_else(|| detector::extract_steam_appid_from_env(&p.env))
            });

            // Evidência (a) e (b)/(c) pelo processo no catálogo (`exe_is_inside_install_dir`, AppID, UMU, exec, WINEPREFIX)
            let proc_catalog_match = proc_sample.and_then(|p| {
                match_running_process_to_catalog(
                    catalog,
                    by_appid,
                    &p.name,
                    &p.exe,
                    &p.cmds,
                    &proc_cmd_joined,
                    &p.env,
                )
            });

            // Evidência (b): `steam_app_<id>` ou AppID no ambiente
            let resolved_appid = win_appid.or(proc_appid);

            // Evidência (a)/(b)/(c) contra o catálogo
            let mut hit = resolved_appid
                .and_then(|id| by_appid.get(&id).copied())
                .or_else(|| {
                    proc_catalog_match.as_ref().and_then(|(id, title, _)| {
                        id.and_then(|aid| by_appid.get(&aid).copied()).or_else(|| {
                            let t_norm = steam_api::normalize_match_text(title);
                            catalog.iter().find(|g| steam_api::normalize_match_text(&g.title) == t_norm)
                        })
                    })
                })
                .or_else(|| {
                    // Evidência (c): nome do processo ou classe da janela corresponde a jogo do catálogo
                    catalog.iter().find(|g| {
                        identifier_matches_game_name(&w.class, &g.title)
                            || identifier_matches_game_name(&w.initial_class, &g.title)
                            || proc_sample
                                .is_some_and(|p| identifier_matches_game_name(&p.name, &g.title))
                            || (!g.exec_hint.is_empty()
                                && (detector::exec_matches_process(&g.exec_hint, &w.class, "", "")
                                    || detector::exec_matches_process(
                                        &g.exec_hint,
                                        &w.initial_class,
                                        "",
                                        "",
                                    )))
                    })
                });

            let has_identity = !w.class.trim().is_empty()
                || !w.initial_class.trim().is_empty()
                || proc_sample.is_some();

            if hit.is_none() && has_identity {
                // Evidência (d): título É o jogo (igual ou nome + versão/sufixo) em processo não comum
                hit = catalog
                    .iter()
                    .find(|g| title_is_game_or_with_suffix(&cleaned, &g.title));
            }

            // Evidência (c) ou (d) diretamente contra `launcher_blocked_names` (jogos fora do catálogo)
            let matched_blocked_by_proc_or_title = if hit.is_none() {
                filters
                    .launcher_blocked_names
                    .iter()
                    .find(|name| {
                        identifier_matches_game_name(&w.class, name)
                            || identifier_matches_game_name(&w.initial_class, name)
                            || proc_sample
                                .is_some_and(|p| identifier_matches_game_name(&p.name, name))
                            || (has_identity && title_is_game_or_with_suffix(&cleaned, name))
                    })
                    .cloned()
            } else {
                None
            };

            let has_evidence = resolved_appid.is_some()
                || hit.is_some()
                || proc_catalog_match.is_some()
                || matched_blocked_by_proc_or_title.is_some();

            if !has_evidence {
                continue;
            }

            let eff_title = hit
                .map(|g| g.title.clone())
                .or(matched_blocked_by_proc_or_title)
                .unwrap_or_else(|| cleaned.clone());
            let eff_appid = resolved_appid.or_else(|| hit.and_then(|g| g.app_id));
            let launcher = hit
                .map(|g| g.launcher.clone())
                .or_else(|| proc_catalog_match.map(|(_, _, l)| l))
                .unwrap_or_else(|| "Launcher".to_string());
            (hit, eff_title, eff_appid, launcher)
        };

        let cached_meta = steam_api::lookup_cached_only(effective_appid, &effective_title);

        if (is_launcher_host || catalog_hit.is_some() || effective_appid.is_some())
            && cached_meta.as_ref().map_or(true, steam_api::is_dom_learned_only)
            && !steam_api::is_generic_storefront_title(&effective_title)
        {
            prefetch(effective_appid, &effective_title);
        }

        let mut effective_title = effective_title;
        let mut verdict = steam_api::match_game_against_filters(
            &effective_title,
            &[],
            cached_meta.as_ref(),
            filters,
        );
        if verdict.is_none() && is_launcher_host && effective_title != cleaned {
            // O catálogo só tinha um jogo parecido: o nome proibido vale no título real da janela.
            verdict = steam_api::match_game_against_filters(&cleaned, &[], None, filters);
            if verdict.is_some() {
                effective_title = cleaned.clone();
            }
        }
        if let Some((kind, term)) = verdict {
            let close_reason = format!("launcher_filter:{kind}:{term}");
            let closed_ok = close_window(w, &close_reason);
            let can_kill = w.pid > 0
                && !is_launcher_host
                && !is_common_program_window(w, proc_sample)
                && !is_protected_window_process(w, proc_sample)
                && !proc_sample.is_some_and(|p| {
                    let cmd_l = p.cmds.join(" ").to_lowercase();
                    is_pure_launcher_binary(&p.name, &cmd_l)
                });
            let killed_ok = if can_kill {
                kill_pid(w.pid, &close_reason)
            } else {
                false
            };

            if closed_ok || killed_ok {
                eprintln!(
                    "chronos launcher block: window title={} class={} pid={} reason={kind}:{term}",
                    w.title, w.class, w.pid
                );
                if killed_ok {
                    let pname = proc_sample
                        .map(|p| p.name.as_str())
                        .unwrap_or(w.class.as_str());
                    clear_kill_failure_for(w.pid, pname);
                }
                blocked_event = Some(LauncherBlockEvent {
                    title: effective_title,
                    launcher: matched_launcher,
                    reason: format!("{kind}: {term}"),
                    timestamp_utc: now_utc(),
                });
            } else if can_kill {
                let pname = proc_sample
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| w.class.clone());
                record_kill_failure_once(
                    LauncherKillFailureEvent {
                        pid: w.pid,
                        process_name: pname,
                        title: effective_title,
                        launcher: matched_launcher,
                        reason: format!("{kind}: {term}"),
                        timestamp_utc: now_utc(),
                    },
                    &mut kill_failures,
                    &mut notify,
                );
            }
        }
    }

    if let Some(ref ev) = blocked_event {
        notify(LauncherNotifyMessage {
            summary: "Conteúdo Bloqueado no Launcher".to_string(),
            body: format!("{} bloqueado ({})", ev.title, ev.reason),
        });
    }

    LauncherEnforceOutcome {
        blocked_event,
        kill_failures,
    }
}

/// Checks running game processes and open launcher/game windows against active tag/name filters.
/// Terminates offending game processes / closes offending launcher subwindows safely.
pub fn detect_and_enforce_launcher_filters() -> Option<LauncherBlockEvent> {
    detect_and_enforce_launcher_filters_with_options(false)
}

pub fn detect_and_enforce_launcher_filters_with_options(force: bool) -> Option<LauncherBlockEvent> {
    let filters = db::get_focus_filters();
    if !filters.launcher_filter_enabled
        || (filters.launcher_blocked_tags.is_empty() && filters.launcher_blocked_names.is_empty())
    {
        *LAST_BLOCK_EVENT.lock() = None;
        return None;
    }

    let now_m = now_ms();
    {
        let mut last = LAST_ENFORCE_MS.lock();
        if !force && enforce_is_throttled(now_m, *last) {
            return LAST_BLOCK_EVENT.lock().clone();
        }
        *last = now_m;
    }

    let catalog = cached_catalog();
    let by_appid: HashMap<i64, &LauncherGameEntry> = catalog
        .iter()
        .filter_map(|g| g.app_id.map(|id| (id, g)))
        .collect();

    // 1. Inspect running processes for SteamAppId/UMU_ID/WINEPREFIX or matching install_dir/exec
    let mut sys = System::new();
    sys.refresh_processes(ProcessesToUpdate::All, true);
    let mut processes: Vec<RunningProcessSample> = Vec::new();
    let mut proc_meta_by_pid: HashMap<u32, (String, String)> = HashMap::new();
    for process in sys.processes().values() {
        let pid = process.pid().as_u32();
        let pname = process.name().to_string_lossy().to_string();
        let cmds: Vec<String> = process
            .cmd()
            .iter()
            .map(|s| s.to_string_lossy().to_string())
            .collect();
        let exe_str = process
            .exe()
            .map(|p| p.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let cmd_joined = cmds.join(" ").to_lowercase();
        let exe_opt = (!exe_str.trim().is_empty()).then_some(exe_str.as_str());
        let env = if is_pure_launcher_binary(&pname, &cmd_joined)
            || is_protected_process_for_filter(pid, &pname, exe_opt)
            || is_common_program_identifier(&pname)
            || exe_opt.is_some_and(is_common_program_identifier)
        {
            HashMap::new()
        } else {
            detector::read_process_environ_map(pid)
        };
        proc_meta_by_pid.insert(pid, (pname.clone(), exe_str.clone()));
        processes.push(RunningProcessSample {
            pid,
            name: pname,
            exe: exe_str,
            cmds,
            env,
        });
    }

    // 2. Inspect non-browser windows and launcher/game subwindows currently open on screen
    let windows = detector::ActivityDetector::get_all_windows_info();
    let outcome = enforce_launcher_cycle_with(
        &catalog,
        &by_appid,
        &filters,
        &processes,
        &windows,
        |app_id, title| trigger_async_metadata_prefetch(app_id, title),
        |w, close_reason| {
            let close_caller = "launchers::detect_and_enforce_launcher_filters";
            let _close_dbg = crate::engine::enter_close_debug(close_reason, close_caller);
            if !w.address.is_empty() {
                crate::engine::close_window_by_address_logged(
                    crate::platform::current().active_window(),
                    &w.address,
                    close_reason,
                    close_caller,
                )
                .is_ok()
            } else {
                detector::ActivityDetector::close_window_by_title(&w.title);
                true
            }
        },
        |pid, close_reason| {
            let proc_meta = proc_meta_by_pid.get(&pid);
            let pname = proc_meta.map(|(n, _)| n.as_str()).unwrap_or("");
            let pexe = proc_meta.and_then(|(_, e)| (!e.is_empty()).then_some(e.as_str()));
            if is_protected_process_for_filter(pid, pname, pexe)
                || is_common_program_identifier(pname)
                || pexe.is_some_and(is_common_program_identifier)
            {
                return false;
            }
            if close_reason == "launcher_filter" {
                return sys
                    .process(sysinfo::Pid::from_u32(pid))
                    .is_some_and(|p| p.kill());
            }
            if let Some(p) = sys.process(sysinfo::Pid::from_u32(pid)) {
                if p.kill() {
                    return true;
                }
            }
            let close_caller = "launchers::detect_and_enforce_launcher_filters";
            crate::engine::terminate_pid_logged(
                crate::platform::current().process_info(),
                pid,
                close_reason,
                close_caller,
            )
            .is_ok()
        },
        |msg| {
            let _ = crate::platform::current().notifier().notify(crate::platform::NotificationRequest {
                app_name: "Chronos Focus",
                summary: &msg.summary,
                body: &msg.body,
                urgency: crate::platform::NotifyUrgency::Critical,
            });
        },
    );

    if let Some(ref ev) = outcome.blocked_event {
        *LAST_BLOCK_EVENT.lock() = Some(ev.clone());
    }
    if let Some(fail) = outcome.kill_failures.last() {
        *LAST_KILL_FAILURE_EVENT.lock() = Some(fail.clone());
    }

    outcome.blocked_event
}

#[cfg(target_os = "linux")]
mod linux_proxy {
    use super::*;

    pub(super) fn find_proxy_ca_cert(home: &Path) -> Option<PathBuf> {
    let candidates = [
        home.join(".local/share/chronos/ca/chronos-proxy-ca.crt"),
        PathBuf::from("/usr/local/share/chronos/chronos-proxy-ca.crt"),
        PathBuf::from("/etc/ca-certificates/trust-source/anchors/chronos-proxy-ca.crt"),
        PathBuf::from("/usr/local/share/ca-certificates/chronos-proxy-ca.crt"),
        home.join(".local/share/chronos/ca/chronos-ca.crt"),
    ];
    candidates.into_iter().find(|p| p.exists())
}

    pub(super) fn build_combined_ca_bundle(home: &Path, ca_cert: &Path) -> Option<PathBuf> {
    let ca_pem = std::fs::read_to_string(ca_cert).ok()?;
    if !ca_pem.contains("BEGIN CERTIFICATE") {
        return None;
    }

    let mut combined = String::with_capacity(ca_pem.len() + 256 * 1024);
    for sys_bundle in [
        "/etc/ssl/certs/ca-certificates.crt",
        "/etc/pki/tls/certs/ca-bundle.crt",
        "/etc/ssl/cert.pem",
    ] {
        if let Ok(sys_pem) = std::fs::read_to_string(sys_bundle) {
            if !sys_pem.is_empty() {
                combined.push_str(&sys_pem);
                if !combined.ends_with('\n') {
                    combined.push('\n');
                }
                break;
            }
        }
    }
    if !combined.contains(ca_pem.trim()) {
        combined.push_str("\n# Chronos Local Focus CA\n");
        combined.push_str(&ca_pem);
        if !combined.ends_with('\n') {
            combined.push('\n');
        }
    }

    let ca_dir = home.join(".local/share/chronos/ca");
    let _ = std::fs::create_dir_all(&ca_dir);
    let out_path = ca_dir.join("chronos-combined-ca-bundle.crt");
    if std::fs::write(&out_path, combined).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&out_path, std::fs::Permissions::from_mode(0o644));
        }
        Some(out_path)
    } else {
        None
    }
}

fn find_steamrt_libnss3(home: &Path) -> Option<PathBuf> {
    let pv_roots = [
        home.join(".local/share/Steam/steamrt64/pv-runtime/steam-runtime-steamrt"),
        home.join(".steam/steam/steamrt64/pv-runtime/steam-runtime-steamrt"),
        home.join(".steam/debian-installation/steamrt64/pv-runtime/steam-runtime-steamrt"),
    ];
    let mut candidates: Vec<(String, PathBuf)> = Vec::new();
    for root in pv_roots {
        let Ok(entries) = std::fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.starts_with("steamrt") {
                continue;
            }
            let lib_dir = entry.path().join("files/lib/x86_64-linux-gnu");
            let libnss = lib_dir.join("libnss3.so");
            let libsoftokn = lib_dir.join("nss/libsoftokn3.so");
            if libnss.exists() && libsoftokn.exists() {
                candidates.push((name, libnss));
            }
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    candidates.into_iter().map(|(_, p)| p).next()
}

    pub(super) fn pem_to_der_bytes(ca_cert: &Path) -> Option<Vec<u8>> {
    let pem = std::fs::read(ca_cert).ok()?;
    let x509 = openssl::x509::X509::from_pem(&pem).ok()?;
    x509.to_der().ok()
}

#[cfg(unix)]
mod nss_ffi {
    use std::ffi::{c_char, c_int, c_uint, c_void, CString};
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use parking_lot::Mutex;

    const RTLD_NOW: c_int = 2;
    // CERTDB_VALID_CA (0x08) | CERTDB_TRUSTED_CA (0x10) | CERTDB_NS_TRUSTED_CA (0x20) | CERTDB_TRUSTED_CLIENT_CA (0x80)
    const TRUST_SSL_CA: c_uint = 0xB8;
    const SI_BUFFER: c_uint = 0;

    #[repr(C)]
    struct SecItem {
        item_type: c_uint,
        data: *mut u8,
        len: c_uint,
    }

    #[repr(C)]
    struct CertCertTrust {
        ssl_flags: c_uint,
        email_flags: c_uint,
        object_signing_flags: c_uint,
    }

    #[cfg_attr(target_os = "linux", link(name = "dl"))]
    extern "C" {
        fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    // Keep loaded libnss3.so handle open for process lifetime (dlclose is unsafe with NSS)
    // and serialize NSS_InitReadWrite / NSS_Shutdown calls across threads.
    static NSS_LIB_LOCK: Mutex<Option<(PathBuf, usize)>> = Mutex::new(None);

    unsafe fn sym<T>(handle: *mut c_void, name: &[u8]) -> Option<T> {
        let cname = std::ffi::CStr::from_bytes_with_nul(name).ok()?;
        let ptr = dlsym(handle, cname.as_ptr());
        if ptr.is_null() {
            return None;
        }
        Some(std::mem::transmute_copy(&ptr))
    }

    pub fn register_ca_via_nss_shared_lib(
        libnss_path: &Path,
        nss_dir_arg: &str,
        cert_der: &[u8],
    ) -> bool {
        if cert_der.is_empty() || cert_der.len() > u32::MAX as usize {
            return false;
        }
        let Ok(c_dir) = CString::new(nss_dir_arg) else {
            return false;
        };
        let Ok(c_nick) = CString::new("Chronos Local Focus CA") else {
            return false;
        };

        let mut guard = NSS_LIB_LOCK.lock();
        let handle = if let Some((_, cached_ptr)) = guard.as_ref() {
            *cached_ptr as *mut c_void
        } else {
            let Ok(c_lib) = CString::new(libnss_path.as_os_str().as_bytes()) else {
                return false;
            };
            let h = unsafe { dlopen(c_lib.as_ptr(), RTLD_NOW) };
            if h.is_null() {
                return false;
            }
            *guard = Some((libnss_path.to_path_buf(), h as usize));
            h
        };
        if handle.is_null() {
            return false;
        }

        type FnInitReadWrite = unsafe extern "C" fn(*const c_char) -> c_int;
        type FnGetInternalKeySlot = unsafe extern "C" fn() -> *mut c_void;
        type FnGetDefaultCertDB = unsafe extern "C" fn() -> *mut c_void;
        type FnNewTempCert =
            unsafe extern "C" fn(*mut c_void, *mut SecItem, *const c_char, c_int, c_int) -> *mut c_void;
        type FnImportCert =
            unsafe extern "C" fn(*mut c_void, *mut c_void, usize, *const c_char, c_int) -> c_int;
        type FnChangeCertTrust =
            unsafe extern "C" fn(*mut c_void, *mut c_void, *mut CertCertTrust) -> c_int;
        type FnDestroyCert = unsafe extern "C" fn(*mut c_void);
        type FnFreeSlot = unsafe extern "C" fn(*mut c_void);
        type FnShutdown = unsafe extern "C" fn() -> c_int;

        unsafe {
            let Some(nss_init) = sym::<FnInitReadWrite>(handle, b"NSS_InitReadWrite\0") else {
                return false;
            };
            let Some(get_slot) = sym::<FnGetInternalKeySlot>(handle, b"PK11_GetInternalKeySlot\0") else {
                return false;
            };
            let Some(get_db) = sym::<FnGetDefaultCertDB>(handle, b"CERT_GetDefaultCertDB\0") else {
                return false;
            };
            let Some(new_temp) = sym::<FnNewTempCert>(handle, b"CERT_NewTempCertificate\0") else {
                return false;
            };
            let Some(import_cert) = sym::<FnImportCert>(handle, b"PK11_ImportCert\0") else {
                return false;
            };
            let Some(change_trust) = sym::<FnChangeCertTrust>(handle, b"CERT_ChangeCertTrust\0") else {
                return false;
            };
            let Some(destroy_cert) = sym::<FnDestroyCert>(handle, b"CERT_DestroyCertificate\0") else {
                return false;
            };
            let Some(free_slot) = sym::<FnFreeSlot>(handle, b"PK11_FreeSlot\0") else {
                return false;
            };
            let Some(nss_shutdown) = sym::<FnShutdown>(handle, b"NSS_Shutdown\0") else {
                return false;
            };

            if nss_init(c_dir.as_ptr()) != 0 {
                return false;
            }

            let mut ok = false;
            let slot = get_slot();
            let db = get_db();
            if !slot.is_null() && !db.is_null() {
                let mut der_buf = cert_der.to_vec();
                let mut item = SecItem {
                    item_type: SI_BUFFER,
                    data: der_buf.as_mut_ptr(),
                    len: der_buf.len() as c_uint,
                };
                let cert = new_temp(db, &mut item, std::ptr::null(), 0, 1);
                if !cert.is_null() {
                    let ir = import_cert(slot, cert, 0, c_nick.as_ptr(), 0);
                    let mut trust = CertCertTrust {
                        ssl_flags: TRUST_SSL_CA,
                        email_flags: 0,
                        object_signing_flags: 0,
                    };
                    let cr = change_trust(db, cert, &mut trust);
                    destroy_cert(cert);
                    ok = ir == 0 && cr == 0;
                }
            }
            if !slot.is_null() {
                free_slot(slot);
            }
            let _ = nss_shutdown();
            ok
        }
    }
}

fn register_ca_in_nss_db_for_home(nssdb: &Path, ca_cert: &Path, home: Option<&Path>) {
    if std::fs::create_dir_all(nssdb).is_err() {
        return;
    }
    let nss_arg = format!("sql:{}", nssdb.to_string_lossy());
    if !nssdb.join("cert9.db").exists() {
        let _ = Command::new("certutil")
            .args(["-d", &nss_arg, "-N", "--empty-password"])
            .output();
    }
    // Remove up to 4 old/duplicate entries so Steam/CEF never reads an obsolete or conflicting CA
    for _ in 0..4 {
        let out = Command::new("certutil")
            .args(["-d", &nss_arg, "-D", "-n", "Chronos Local Focus CA"])
            .output();
        if !out.map(|o| o.status.success()).unwrap_or(false) {
            break;
        }
    }

    #[cfg(unix)]
    if let (Some(h), Some(der)) = (home, pem_to_der_bytes(ca_cert)) {
        if let Some(libnss) = find_steamrt_libnss3(h) {
            if nss_ffi::register_ca_via_nss_shared_lib(&libnss, &nss_arg, &der) {
                return;
            }
        }
    }

    let _ = Command::new("certutil")
        .args([
            "-d",
            &nss_arg,
            "-A",
            "-t",
            "CT,,",
            "-n",
            "Chronos Local Focus CA",
            "-i",
            ca_cert.to_string_lossy().as_ref(),
        ])
        .output();
}

#[allow(dead_code)]
fn register_ca_in_nss_db(nssdb: &Path, ca_cert: &Path) {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    register_ca_in_nss_db_for_home(nssdb, ca_cert, home.as_deref());
}

fn sync_system_ca_if_needed(home: &Path, ca_cert: &Path) {
    let guard_bin = Path::new("/usr/local/lib/chronos/chronos-guard");
    if !guard_bin.exists() {
        return;
    }
    // Arch (p11-kit anchors) or Debian/Ubuntu (update-ca-certificates).
    let local_bytes = std::fs::read(ca_cert).unwrap_or_default();
    let installed = [
        "/etc/ca-certificates/trust-source/anchors/chronos-proxy-ca.crt",
        "/usr/local/share/ca-certificates/chronos-proxy-ca.crt",
    ]
    .iter()
    .any(|p| std::fs::read(p).is_ok_and(|b| b == local_bytes));
    if local_bytes.is_empty() || installed {
        return;
    }
    let expected_ca = home.join(".local/share/chronos/ca/chronos-proxy-ca.crt");
    let pac_path = home.join(".local/share/chronos/proxy.pac");
    if !expected_ca.exists() || !pac_path.exists() {
        return;
    }
    // Executa exatamente a linha liberada na regra Polkit (`49-chronos-guard.rules`) sem pedir senha.
    let _ = Command::new("pkexec")
        .args([
            "--disable-internal-agent",
            guard_bin.to_string_lossy().as_ref(),
            "update-ca",
            expected_ca.to_string_lossy().as_ref(),
            pac_path.to_string_lossy().as_ref(),
        ])
        .output();
}

const TARGET_LAUNCHER_DESKTOPS: [&str; 6] = [
    "steam.desktop",
    "com.valvesoftware.Steam.desktop",
    "heroic.desktop",
    "com.heroicgameslauncher.hgl.desktop",
    "lutris.desktop",
    "net.lutris.Lutris.desktop",
];

const TARGET_FLATPAK_LAUNCHERS: [&str; 3] = [
    "com.valvesoftware.Steam",
    "com.heroicgameslauncher.hgl",
    "net.lutris.Lutris",
];

const LAUNCHER_OVERRIDE_MARKER: &str = "# Chronos Launcher Proxy Override";
const LAUNCHER_WRAPPER_VERSION_MARKER: &str = "# Chronos Launcher Proxy Env v2";

fn desktop_search_dirs(home: &Path) -> [PathBuf; 4] {
    [
        PathBuf::from("/usr/share/applications"),
        PathBuf::from("/usr/local/share/applications"),
        PathBuf::from("/var/lib/flatpak/exports/share/applications"),
        home.join(".local/share/flatpak/exports/share/applications"),
    ]
}

fn find_source_desktop_file(dirs: &[PathBuf], desktop_name: &str) -> Option<PathBuf> {
    dirs.iter()
        .map(|d| d.join(desktop_name))
        .find(|p| p.exists())
}

/// Installs/removes NSS CA trust (`~/.pki/nssdb` + Flatpak NSS DBs + combined CA bundle)
/// and fail-open `.desktop` overrides for Steam/Heroic/Lutris/Electron launchers so internal
/// Store/Guides/Discussions/Artworks route through `chronos_proxy` (`127.0.0.1:4546`).
pub fn has_launcher_proxy_configured_in_home(home: &Path) -> bool {
    let wrapper_path = home.join(".local/share/chronos/bin/chronos-launcher-env");
    if wrapper_path.exists() {
        return true;
    }
    let user_apps_dir = home.join(".local/share/applications");
    for name in TARGET_LAUNCHER_DESKTOPS {
        let p = user_apps_dir.join(name);
        if let Ok(content) = std::fs::read_to_string(&p) {
            if content.contains(LAUNCHER_OVERRIDE_MARKER) {
                return true;
            }
        }
    }
    false
}

pub fn has_launcher_proxy_configured() -> bool {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return false;
    };
    has_launcher_proxy_configured_in_home(&home)
}

/// Returns true when launcher proxy was previously enabled AND at least one installed launcher
/// `.desktop`, Flatpak CA dir/NSS DB, or the `chronos-launcher-env` wrapper needs (re)sync.
pub fn needs_launcher_proxy_resync_in_home_with_dirs(
    home: &Path,
    search_sys_dirs: &[PathBuf],
) -> bool {
    if !has_launcher_proxy_configured_in_home(home) {
        return false;
    }
    let wrapper_path = home.join(".local/share/chronos/bin/chronos-launcher-env");
    let Ok(wrapper_txt) = std::fs::read_to_string(&wrapper_path) else {
        return true;
    };
    if !wrapper_txt.contains(LAUNCHER_WRAPPER_VERSION_MARKER) {
        return true;
    }

    let user_apps_dir = home.join(".local/share/applications");
    for desktop_name in TARGET_LAUNCHER_DESKTOPS {
        if find_source_desktop_file(search_sys_dirs, desktop_name).is_some() {
            let dst = user_apps_dir.join(desktop_name);
            let ok = std::fs::read_to_string(&dst)
                .map(|c| c.contains(LAUNCHER_OVERRIDE_MARKER))
                .unwrap_or(false);
            if !ok {
                return true;
            }
        }
    }

    for app_id in TARGET_FLATPAK_LAUNCHERS {
        let app_dir = home.join(".var/app").join(app_id);
        if app_dir.exists() {
            let ca_ok = app_dir
                .join("data/chronos-ca/chronos-combined-ca-bundle.crt")
                .exists()
                && app_dir
                    .join("data/chronos-ca/chronos-proxy-ca.crt")
                    .exists();
            let nss_ok = app_dir.join("data/pki/nssdb/cert9.db").exists()
                && app_dir.join(".pki/nssdb/cert9.db").exists();
            if !ca_ok || !nss_ok {
                return true;
            }
        }
    }

    false
}

pub fn needs_launcher_proxy_resync_in_home(home: &Path) -> bool {
    needs_launcher_proxy_resync_in_home_with_dirs(home, &desktop_search_dirs(home))
}

/// Re-applies launcher proxy wrapper, NSS CA trust, Flatpak sandbox CA files,
/// and `.desktop` overrides if launcher proxy was previously enabled.
pub fn sync_launcher_proxy_if_configured() -> bool {
    if !crate::profile::allows_system_integrations() {
        return false;
    }
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return false;
    };
    if !has_launcher_proxy_configured_in_home(&home) {
        return false;
    }
    configure_native_launcher_proxy_for_home(&home, true).is_ok()
}

/// Fast periodic check that re-syncs only if launcher proxy is enabled and out of date
/// (for instance when Heroic or Lutris was installed after enabling launcher proxy).
pub fn sync_launcher_proxy_if_needed() -> bool {
    if !crate::profile::allows_system_integrations() {
        return false;
    }
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return false;
    };
    if !needs_launcher_proxy_resync_in_home(&home) {
        return false;
    }
    configure_native_launcher_proxy_for_home(&home, true).is_ok()
}

pub fn configure_native_launcher_proxy(enable: bool) -> Result<String, String> {
    if !crate::profile::allows_system_integrations() {
        return Err("Indisponível no modo dev (não altera atalhos de launchers do sistema).".to_string());
    }
    let home_str = std::env::var("HOME").map_err(|_| "HOME not set".to_string())?;
    let home = PathBuf::from(&home_str);
    configure_native_launcher_proxy_for_home(&home, enable)
}

pub fn configure_native_launcher_proxy_for_home(
    home: &Path,
    enable: bool,
) -> Result<String, String> {
    let search_sys_dirs = desktop_search_dirs(home);
    configure_native_launcher_proxy_for_home_with_dirs(home, enable, &search_sys_dirs)
}

pub fn configure_native_launcher_proxy_for_home_with_dirs(
    home: &Path,
    enable: bool,
    search_sys_dirs: &[PathBuf],
) -> Result<String, String> {
    let bin_dir = home.join(".local/share/chronos/bin");
    let wrapper_path = bin_dir.join("chronos-launcher-env");
    let user_apps_dir = home.join(".local/share/applications");

    if !enable {
        for name in TARGET_LAUNCHER_DESKTOPS {
            let p = user_apps_dir.join(name);
            if let Ok(content) = std::fs::read_to_string(&p) {
                if content.contains(LAUNCHER_OVERRIDE_MARKER) {
                    let _ = std::fs::remove_file(&p);
                }
            }
        }
        for app_id in TARGET_FLATPAK_LAUNCHERS {
            let ca_stage = home.join(".var/app").join(app_id).join("data/chronos-ca");
            if ca_stage.exists() {
                let _ = std::fs::remove_dir_all(&ca_stage);
            }
        }
        let _ = std::fs::remove_file(&wrapper_path);
        return Ok(
            "Proxy interno nos launchers desativado. Reinicie os launchers se estiverem abertos."
                .to_string(),
        );
    }

    let ca_cert = find_proxy_ca_cert(home).ok_or_else(|| {
        "Certificado CA do proxy não encontrado. Inicie o proxy do Chronos ao menos uma vez primeiro."
            .to_string()
    })?;

    // 1. Register CA in ~/.pki/nssdb + Flatpak NSS DBs + combined PEM bundle + Flatpak sandbox CA dir
    sync_system_ca_if_needed(home, &ca_cert);
    register_ca_in_nss_db_for_home(&home.join(".pki/nssdb"), &ca_cert, Some(home));
    // Ubuntu snaps keep their own NSS DB inside ~/snap/<name>/current.
    for snap in ["chromium", "brave", "opera", "vivaldi"] {
        let dir = home.join("snap").join(snap);
        if dir.is_dir() {
            register_ca_in_nss_db_for_home(&dir.join("current/.pki/nssdb"), &ca_cert, Some(home));
        }
    }
    let combined_bundle = build_combined_ca_bundle(home, &ca_cert);
    let combined_path_str = combined_bundle
        .as_ref()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| ca_cert.to_string_lossy().to_string());
    let ca_path_str = ca_cert.to_string_lossy().to_string();

    for app_id in TARGET_FLATPAK_LAUNCHERS {
        let app_dir = home.join(".var/app").join(app_id);
        if !app_dir.exists() {
            continue;
        }
        for rel in [".pki/nssdb", "data/pki/nssdb"] {
            register_ca_in_nss_db_for_home(&app_dir.join(rel), &ca_cert, Some(home));
        }
        let stage_dir = app_dir.join("data/chronos-ca");
        if std::fs::create_dir_all(&stage_dir).is_ok() {
            let stage_ca = stage_dir.join("chronos-proxy-ca.crt");
            let stage_combined = stage_dir.join("chronos-combined-ca-bundle.crt");
            let _ = std::fs::copy(&ca_cert, &stage_ca);
            if let Some(ref bundle) = combined_bundle {
                let _ = std::fs::copy(bundle, &stage_combined);
            } else {
                let _ = std::fs::copy(&ca_cert, &stage_combined);
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&stage_dir, std::fs::Permissions::from_mode(0o755));
                let _ = std::fs::set_permissions(&stage_ca, std::fs::Permissions::from_mode(0o644));
                let _ = std::fs::set_permissions(&stage_combined, std::fs::Permissions::from_mode(0o644));
            }
        }
    }

    // 2. Write fail-open launcher env wrapper (supports native & Flatpak `--env` + `--file-forwarding`)
    std::fs::create_dir_all(&bin_dir).map_err(|e| e.to_string())?;
    let wrapper_script = format!(
        r#"#!/usr/bin/env bash
{LAUNCHER_WRAPPER_VERSION_MARKER}
if ! (echo >/dev/tcp/127.0.0.1/4546) >/dev/null 2>&1; then
  exec "$@"
fi

PROXY_URL="http://127.0.0.1:4546"
CHRONOS_NO_PROXY="localhost,127.0.0.1,::1,steamloopback.host,.steamloopback.host,.local,login.steampowered.com,api.steampowered.com,checkout.steampowered.com,steamserver.net,.steamserver.net,steam-chat.com,.steam-chat.com,steamcontent.com,.steamcontent.com,steamusercontent.com,.steamusercontent.com,steamstatic.com,.steamstatic.com,akamaihd.net,.akamaihd.net"

export http_proxy="$PROXY_URL"
export https_proxy="$PROXY_URL"
export HTTP_PROXY="$PROXY_URL"
export HTTPS_PROXY="$PROXY_URL"
export ALL_PROXY="$PROXY_URL"
export NSS_USE_SHARED_DB="enabled"
export no_proxy="$CHRONOS_NO_PROXY"
export NO_PROXY="$CHRONOS_NO_PROXY"
if [ -f "{combined_path_str}" ]; then
  export SSL_CERT_FILE="{combined_path_str}"
  export CURL_CA_BUNDLE="{combined_path_str}"
  export REQUESTS_CA_BUNDLE="{combined_path_str}"
fi
if [ -f "{ca_path_str}" ]; then
  export NODE_EXTRA_CA_CERTS="{ca_path_str}"
fi

CMD_BASE="$(basename "${{1:-}}")"
if [ "$CMD_BASE" = "flatpak" ] && [ "${{2:-}}" = "run" ]; then
  FLATPAK_BIN="$1"
  shift 2
  APP_ID=""
  for arg in "$@"; do
    case "$arg" in
      com.valvesoftware.Steam|com.heroicgameslauncher.hgl|net.lutris.Lutris)
        APP_ID="$arg"
        break
        ;;
    esac
  done

  ENV_ARGS=(
    "--env=http_proxy=$PROXY_URL"
    "--env=https_proxy=$PROXY_URL"
    "--env=HTTP_PROXY=$PROXY_URL"
    "--env=HTTPS_PROXY=$PROXY_URL"
    "--env=ALL_PROXY=$PROXY_URL"
    "--env=NSS_USE_SHARED_DB=enabled"
    "--env=no_proxy=$CHRONOS_NO_PROXY"
    "--env=NO_PROXY=$CHRONOS_NO_PROXY"
  )
  if [ -n "$APP_ID" ]; then
    SB_COMBINED="$HOME/.var/app/$APP_ID/data/chronos-ca/chronos-combined-ca-bundle.crt"
    SB_CA="$HOME/.var/app/$APP_ID/data/chronos-ca/chronos-proxy-ca.crt"
    if [ -f "$SB_COMBINED" ]; then
      ENV_ARGS+=(
        "--env=SSL_CERT_FILE=$SB_COMBINED"
        "--env=CURL_CA_BUNDLE=$SB_COMBINED"
        "--env=REQUESTS_CA_BUNDLE=$SB_COMBINED"
      )
    fi
    if [ -f "$SB_CA" ]; then
      ENV_ARGS+=("--env=NODE_EXTRA_CA_CERTS=$SB_CA")
    fi
  fi

  if [ "$APP_ID" = "com.heroicgameslauncher.hgl" ]; then
    NEW_ARGS=()
    INSERTED=0
    for arg in "$@"; do
      NEW_ARGS+=("$arg")
      if [ "$INSERTED" = "0" ] && [ "$arg" = "com.heroicgameslauncher.hgl" ]; then
        NEW_ARGS+=("--proxy-server=$PROXY_URL" "--proxy-bypass-list=localhost;127.0.0.1;::1")
        INSERTED=1
      fi
    done
    exec "$FLATPAK_BIN" run "${{ENV_ARGS[@]}}" "${{NEW_ARGS[@]}}"
  fi

  exec "$FLATPAK_BIN" run "${{ENV_ARGS[@]}}" "$@"
fi

case "$CMD_BASE" in
  heroic|heroic-bin|heroic-run)
    exec "$@" "--proxy-server=$PROXY_URL" "--proxy-bypass-list=localhost;127.0.0.1;::1"
    ;;
esac

exec "$@"
"#
    );
    std::fs::write(&wrapper_path, wrapper_script).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&wrapper_path, std::fs::Permissions::from_mode(0o755));
    }

    // 3. Create user-level `.desktop` overrides wrapping system `.desktop` Exec lines
    std::fs::create_dir_all(&user_apps_dir).map_err(|e| e.to_string())?;
    let mut wrapped_count = 0;
    for desktop_name in TARGET_LAUNCHER_DESKTOPS {
        let Some(src) = find_source_desktop_file(search_sys_dirs, desktop_name) else {
            continue;
        };
        let Ok(raw) = std::fs::read_to_string(&src) else {
            continue;
        };
        let mut out_lines = Vec::with_capacity(raw.lines().count() + 2);
        out_lines.push(LAUNCHER_OVERRIDE_MARKER.to_string());
        for line in raw.lines() {
            if line.eq_ignore_ascii_case("DBusActivatable=true") {
                out_lines.push("DBusActivatable=false".to_string());
            } else if let Some(cmd) = line.strip_prefix("Exec=") {
                if cmd.contains("chronos-launcher-env") {
                    out_lines.push(line.to_string());
                } else {
                    out_lines.push(format!("Exec={} {}", wrapper_path.to_string_lossy(), cmd.trim()));
                }
            } else {
                out_lines.push(line.to_string());
            }
        }
        let dst = user_apps_dir.join(desktop_name);
        if std::fs::write(&dst, out_lines.join("\n") + "\n").is_ok() {
            wrapped_count += 1;
        }
    }

    Ok(format!(
        "Proteção de loja/comunidade ativada ({wrapped_count} atalho(s) de launcher configurado(s) + CA NSS). Reinicie a Steam/Heroic/Lutris para aplicar na loja interna."
    ))
}
}

#[cfg(target_os = "linux")]
pub use linux_proxy::{
    configure_native_launcher_proxy, configure_native_launcher_proxy_for_home,
    configure_native_launcher_proxy_for_home_with_dirs, has_launcher_proxy_configured,
    has_launcher_proxy_configured_in_home, needs_launcher_proxy_resync_in_home,
    needs_launcher_proxy_resync_in_home_with_dirs, sync_launcher_proxy_if_configured,
    sync_launcher_proxy_if_needed,
};

#[cfg(all(target_os = "linux", test))]
use linux_proxy::{build_combined_ca_bundle, find_proxy_ca_cert, pem_to_der_bytes};

#[cfg(not(target_os = "linux"))]
pub fn has_launcher_proxy_configured() -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
pub fn sync_launcher_proxy_if_configured() -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
pub fn sync_launcher_proxy_if_needed() -> bool {
    false
}

#[cfg(not(target_os = "linux"))]
pub fn configure_native_launcher_proxy(_enable: bool) -> Result<String, String> {
    Err(crate::platform::UNSUPPORTED_MSG.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_steam_vdf_and_acf_parsers() {
        let vdf = r#"
        "libraryfolders"
        {
            "0"
            {
                "path"		"/home/user/.local/share/Steam"
            }
            "1"
            {
                "path"		"/mnt/games/SteamLibrary"
            }
        }
        "#;
        let libs = parse_steam_library_folders_vdf(vdf);
        assert_eq!(libs.len(), 2);
        assert!(libs[1].ends_with("SteamLibrary/steamapps"));

        let acf_game = r#"
        "AppState"
        {
            "appid"		"1145360"
            "name"		"Hades"
            "installdir"		"Hades"
        }
        "#;
        let entry = parse_steam_appmanifest_acf(acf_game).expect("valid game");
        assert_eq!(entry.app_id, Some(1145360));
        assert_eq!(entry.title, "Hades");

        let acf_proton = r#"
        "AppState"
        {
            "appid"		"1493710"
            "name"		"Proton Experimental"
            "installdir"		"Proton - Experimental"
        }
        "#;
        assert!(parse_steam_appmanifest_acf(acf_proton).is_none());
    }

    #[test]
    fn test_heroic_and_window_helpers() {
        let legendary = r#"{
          "Hades": { "title": "Hades", "install_path": "/home/u/Games/Heroic/Hades", "executable": "Hades.exe" }
        }"#;
        let items = parse_heroic_installed_json(legendary, "Epic");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Hades");
        assert_eq!(items[0].launcher, "Heroic (Epic)");

        assert_eq!(
            clean_launcher_window_title("Guides :: Counter-Strike 2 - Steam"),
            "Counter-Strike 2"
        );
        assert_eq!(
            clean_launcher_window_title("Discussões :: Hollow Knight"),
            "Hollow Knight"
        );
        assert_eq!(
            extract_appid_from_cmd(&["reaper".to_string(), "SteamAppId=730".to_string()]),
            Some(730)
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_find_proxy_ca_cert_and_combined_bundle() {
        let tmp = std::env::temp_dir().join(format!("chronos_ca_bundle_test_{}", std::process::id()));
        let ca_dir = tmp.join(".local/share/chronos/ca");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&ca_dir).unwrap();

        let ca = crate::proxy::CertAuthority::load_or_create(&ca_dir).unwrap();
        let _ = ca;
        let found = find_proxy_ca_cert(&tmp).expect("should find chronos-proxy-ca.crt");
        assert!(found.ends_with("chronos-proxy-ca.crt"));

        let bundle = build_combined_ca_bundle(&tmp, &found).expect("bundle should be written");
        assert!(bundle.exists());
        let bundle_text = std::fs::read_to_string(&bundle).unwrap();
        let ca_text = std::fs::read_to_string(&found).unwrap();
        assert!(bundle_text.contains(ca_text.trim()));

        let der = pem_to_der_bytes(&found).expect("valid PEM should convert to DER");
        assert!(!der.is_empty());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_has_launcher_proxy_and_wrapper_generation() {
        let tmp = std::env::temp_dir().join(format!("chronos_launcher_wrap_{}", std::process::id()));
        let ca_dir = tmp.join(".local/share/chronos/ca");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&ca_dir).unwrap();
        let _ca = crate::proxy::CertAuthority::load_or_create(&ca_dir).unwrap();

        assert!(!has_launcher_proxy_configured_in_home(&tmp));

        let res = configure_native_launcher_proxy_for_home(&tmp, true);
        assert!(res.is_ok(), "unexpected error: {:?}", res);
        assert!(has_launcher_proxy_configured_in_home(&tmp));

        let wrapper = tmp.join(".local/share/chronos/bin/chronos-launcher-env");
        let wrapper_text = std::fs::read_to_string(&wrapper).unwrap();
        assert!(wrapper_text.contains("NSS_USE_SHARED_DB=\"enabled\""));
        assert!(wrapper_text.contains("chronos-combined-ca-bundle.crt"));
        assert!(wrapper_text.contains("http://127.0.0.1:4546"));

        let nssdb = tmp.join(".pki/nssdb");
        assert!(nssdb.join("cert9.db").exists());

        let off = configure_native_launcher_proxy_for_home(&tmp, false);
        assert!(off.is_ok());
        assert!(!has_launcher_proxy_configured_in_home(&tmp));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_lutris_hidden_category_sync_and_new_yaml_dir() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("chronos_lutris_hide_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let data_dir = tmp.join(".local/share/lutris");
        std::fs::create_dir_all(data_dir.join("games")).unwrap();
        let db_file = tmp.join("chronos.db");
        db::init_db(db_file.to_str().unwrap()).expect("init temp db");

        // Lutris 0.5.22 layout: YAML next to pga.db, Steam service games
        std::fs::write(
            data_dir.join("games/steam-250900-1.yml"),
            "system: {}\nnull: {}\ngame:\n  appid: '250900'\n",
        )
        .unwrap();
        let pga = data_dir.join("pga.db");
        {
            let conn = rusqlite::Connection::open(&pga).unwrap();
            conn.execute_batch(
                "CREATE TABLE games (id INTEGER PRIMARY KEY, name TEXT, slug TEXT, runner TEXT,
                    executable TEXT, directory TEXT, installed INTEGER, configpath TEXT,
                    service TEXT, service_id TEXT);
                 CREATE TABLE service_games (id INTEGER PRIMARY KEY, service TEXT, appid TEXT, name TEXT,
                    slug TEXT, icon TEXT, logo TEXT, url TEXT, details TEXT, lutris_slug TEXT);
                 INSERT INTO service_games (service, appid, name, slug, details) VALUES
                    ('steam','250900','The Binding of Isaac: Rebirth','isaac','details-isaac'),
                    ('steam','105600','Terraria','terraria','{}');
                 CREATE TABLE categories (id INTEGER PRIMARY KEY, name TEXT UNIQUE);
                 CREATE TABLE games_categories (game_id INTEGER, category_id INTEGER);
                 INSERT INTO games VALUES (1,'The Binding of Isaac: Rebirth','the-binding-of-isaac-rebirth','steam','','',1,'steam-250900-1','steam','250900');
                 INSERT INTO games VALUES (2,'Terraria','terraria','steam','','',1,'steam-105600-1','steam','105600');
                 INSERT INTO games VALUES (3,'User Hidden Rogue','user-hidden-rogue','linux','','',1,'','','');
                 INSERT INTO categories (id, name) VALUES (7, '.hidden');
                 INSERT INTO games_categories VALUES (3, 7);",
            )
            .unwrap();
        }

        let meta = |title: &str, app_id: Option<i64>, tags: &[&str]| steam_api::GameMetadata {
            app_id,
            title: title.to_string(),
            tags: tags.iter().map(|t| t.to_string()).collect(),
            genres: Vec::new(),
            categories: Vec::new(),
            source: "steam_browse_service".to_string(),
        };
        steam_api::save_cached_metadata("appid:250900", &meta("The Binding of Isaac: Rebirth", Some(250900), &["Roguelike"]));
        steam_api::save_cached_metadata("appid:105600", &meta("Terraria", Some(105600), &["Sandbox"]));
        steam_api::save_cached_metadata(
            &format!("title:{}", steam_api::normalize_match_text("User Hidden Rogue")),
            &meta("User Hidden Rogue", None, &["Roguelike"]),
        );

        // New YAML dir is scanned and merged into the pga.db entry
        let games = discover_installed_games_in_home(&tmp);
        assert!(games.iter().any(|g| g.app_id == Some(250900)));

        let hidden_ids = || -> Vec<i64> {
            let conn = rusqlite::Connection::open(&pga).unwrap();
            let mut st = conn
                .prepare("SELECT game_id FROM games_categories gc JOIN categories c ON c.id = gc.category_id WHERE c.name = '.hidden' ORDER BY game_id")
                .unwrap();
            st.query_map([], |r| r.get::<_, i64>(0)).unwrap().flatten().collect()
        };

        let mut filters = db::FocusFilters::default();
        filters.launcher_filter_enabled = true;
        filters.launcher_blocked_tags = vec!["Roguelike".to_string()];
        db::set_focus_filters(&filters);

        let service_rows = || -> Vec<String> {
            let conn = rusqlite::Connection::open(&pga).unwrap();
            let mut st = conn
                .prepare("SELECT appid || ':' || name || ':' || details FROM service_games ORDER BY appid")
                .unwrap();
            st.query_map([], |r| r.get::<_, String>(0)).unwrap().flatten().collect()
        };

        sync_lutris_hidden_games_in_home(&tmp);
        assert_eq!(hidden_ids(), vec![1, 3], "Isaac hidden, Terraria visible, user-hidden kept");
        assert_eq!(service_rows(), vec!["105600:Terraria:{}".to_string()], "Isaac removed from Steam service view");
        // Idempotent
        assert_eq!(sync_lutris_hidden_games_in_home(&tmp), 0);

        // Unblocking restores only what Chronos hid; the user's own hidden game stays hidden
        filters.launcher_blocked_tags = vec!["FPS".to_string()];
        db::set_focus_filters(&filters);
        sync_lutris_hidden_games_in_home(&tmp);
        assert_eq!(hidden_ids(), vec![3]);
        assert_eq!(
            service_rows(),
            vec![
                "105600:Terraria:{}".to_string(),
                "250900:The Binding of Isaac: Rebirth:details-isaac".to_string()
            ],
            "Isaac row restored verbatim"
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_lutris_discovery_yaml_pga_and_wine_process_matching() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("chronos_lutris_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);

        let yml_dir = tmp.join(".config/lutris/games");
        let fp_db_dir = tmp.join(".var/app/net.lutris.Lutris/data/lutris");
        std::fs::create_dir_all(&yml_dir).unwrap();
        std::fs::create_dir_all(&fp_db_dir).unwrap();

        // Indented Lutris YAML WITHOUT root `name:`
        let isaac_yml = r#"
game:
  exe: /home/u/Games/Isaac/isaac-ng.exe
  prefix: /home/u/Games/Prefixes/isaac-pfx
  working_dir: /home/u/Games/Isaac
  appid: 250900
runner: wine
"#;
        std::fs::write(
            yml_dir.join("the-binding-of-isaac-rebirth-1700000001.yml"),
            isaac_yml,
        )
        .unwrap();

        let standalone = parse_simple_yaml_game(
            isaac_yml,
            "Lutris",
            "the-binding-of-isaac-rebirth-1700000001",
        )
        .expect("should parse Lutris YAML without root name");
        assert_eq!(standalone.title, "The Binding Of Isaac Rebirth");
        assert_eq!(standalone.app_id, Some(250900));
        assert_eq!(standalone.wine_prefix, "/home/u/Games/Prefixes/isaac-pfx");

        // Flatpak `pga.db` referencing `configpath` merges executable + wine_prefix + app_id
        let pga_db_path = fp_db_dir.join("pga.db");
        let conn = rusqlite::Connection::open(&pga_db_path).unwrap();
        conn.execute(
            "CREATE TABLE games (
                id INTEGER PRIMARY KEY,
                slug TEXT,
                name TEXT,
                runner TEXT,
                executable TEXT,
                directory TEXT,
                configpath TEXT,
                installed INTEGER
            )",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO games (slug, name, runner, executable, directory, configpath, installed)
             VALUES (?1, ?2, ?3, '', '', ?4, 1)",
            rusqlite::params![
                "the-binding-of-isaac-rebirth",
                "The Binding of Isaac: Rebirth",
                "wine",
                "the-binding-of-isaac-rebirth-1700000001"
            ],
        )
        .unwrap();
        drop(conn);

        let mut catalog = Vec::new();
        scan_lutris_and_bottles(&tmp, &mut catalog);
        assert_eq!(catalog.len(), 1);
        let entry = &catalog[0];
        assert_eq!(entry.title, "The Binding of Isaac: Rebirth");
        assert_eq!(entry.exec_hint, "/home/u/Games/Isaac/isaac-ng.exe");
        assert_eq!(entry.wine_prefix, "/home/u/Games/Prefixes/isaac-pfx");
        assert_eq!(entry.app_id, Some(250900));

        let by_appid: HashMap<i64, &LauncherGameEntry> = catalog
            .iter()
            .filter_map(|g| g.app_id.map(|id| (id, g)))
            .collect();

        // 1. Matches Wine process with Windows Z:\ path + WINEPREFIX
        let mut wine_env = HashMap::new();
        wine_env.insert(
            "WINEPREFIX".to_string(),
            "/home/u/Games/Prefixes/isaac-pfx".to_string(),
        );
        let m_wine = match_running_process_to_catalog(
            &catalog,
            &by_appid,
            "isaac-ng.exe",
            "/usr/bin/wine64-preloader",
            &[r"Z:\home\u\Games\Isaac\isaac-ng.exe".to_string()],
            r"z:\home\u\games\isaac\isaac-ng.exe",
            &wine_env,
        );
        assert_eq!(m_wine.map(|x| x.1), Some("The Binding of Isaac: Rebirth".to_string()));

        // 2. Never matches Lutris GUI client (`python3 /usr/bin/lutris` or `lutris`)
        assert!(match_running_process_to_catalog(
            &catalog,
            &by_appid,
            "python3",
            "/usr/bin/python3",
            &["/usr/bin/python3".to_string(), "/usr/bin/lutris".to_string()],
            "/usr/bin/python3 /usr/bin/lutris",
            &wine_env,
        )
        .is_none());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_flatpak_heroic_lutris_nss_ca_staging_and_wrapper_resync() {
        let tmp = std::env::temp_dir().join(format!("chronos_flatpak_wrap_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let ca_dir = tmp.join(".local/share/chronos/ca");
        let sys_apps = tmp.join("mock_sys_apps");
        let heroic_app_dir = tmp.join(".var/app/com.heroicgameslauncher.hgl");
        let lutris_app_dir = tmp.join(".var/app/net.lutris.Lutris");
        std::fs::create_dir_all(&ca_dir).unwrap();
        std::fs::create_dir_all(&sys_apps).unwrap();
        std::fs::create_dir_all(&heroic_app_dir).unwrap();
        std::fs::create_dir_all(&lutris_app_dir).unwrap();

        let _ca = crate::proxy::CertAuthority::load_or_create(&ca_dir).unwrap();

        std::fs::write(
            sys_apps.join("com.heroicgameslauncher.hgl.desktop"),
            "[Desktop Entry]\nName=Heroic\nExec=/usr/bin/flatpak run --branch=stable --arch=x86_64 --command=heroic-run --file-forwarding com.heroicgameslauncher.hgl @@u %u @@\n",
        )
        .unwrap();

        let search_dirs = vec![sys_apps.clone()];
        let res = configure_native_launcher_proxy_for_home_with_dirs(&tmp, true, &search_dirs);
        assert!(res.is_ok(), "unexpected error: {:?}", res);

        // Verify both `.pki/nssdb` and `data/pki/nssdb` + `data/chronos-ca/` staged for Flatpaks
        assert!(heroic_app_dir.join(".pki/nssdb/cert9.db").exists());
        assert!(heroic_app_dir.join("data/pki/nssdb/cert9.db").exists());
        assert!(heroic_app_dir.join("data/chronos-ca/chronos-combined-ca-bundle.crt").exists());
        assert!(lutris_app_dir.join("data/chronos-ca/chronos-proxy-ca.crt").exists());

        // Validate `bash -n` syntax of generated `chronos-launcher-env`
        let wrapper = tmp.join(".local/share/chronos/bin/chronos-launcher-env");
        let bash_check = Command::new("bash").args(["-n", wrapper.to_str().unwrap()]).output().unwrap();
        assert!(bash_check.status.success(), "bash -n failed: {:?}", bash_check);

        // Verify no resync needed once synced, then detects newly installed Lutris `.desktop`!
        assert!(!needs_launcher_proxy_resync_in_home_with_dirs(&tmp, &search_dirs));
        std::fs::write(
            sys_apps.join("net.lutris.Lutris.desktop"),
            "[Desktop Entry]\nName=Lutris\nExec=/usr/bin/flatpak run net.lutris.Lutris %U\n",
        )
        .unwrap();
        assert!(needs_launcher_proxy_resync_in_home_with_dirs(&tmp, &search_dirs));

        let res2 = configure_native_launcher_proxy_for_home_with_dirs(&tmp, true, &search_dirs);
        assert!(res2.is_ok());
        assert!(!needs_launcher_proxy_resync_in_home_with_dirs(&tmp, &search_dirs));
        let wrapped_lutris = std::fs::read_to_string(
            tmp.join(".local/share/applications/net.lutris.Lutris.desktop"),
        )
        .unwrap();
        assert!(wrapped_lutris.contains("chronos-launcher-env"));

        // Disable removes wrapper, overrides, AND staged `data/chronos-ca`
        let off = configure_native_launcher_proxy_for_home_with_dirs(&tmp, false, &search_dirs);
        assert!(off.is_ok());
        assert!(!heroic_app_dir.join("data/chronos-ca").exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    fn write_acf(steamapps: &Path, appid: i64, name: &str, installdir: &str) {
        std::fs::create_dir_all(steamapps).unwrap();
        let body = format!(
            "\"AppState\"\n{{\n\t\"appid\"\t\t\"{appid}\"\n\t\"name\"\t\t\"{name}\"\n\t\"installdir\"\t\t\"{installdir}\"\n}}\n"
        );
        std::fs::write(steamapps.join(format!("appmanifest_{appid}.acf")), body).unwrap();
    }

    #[test]
    fn win_steam_1_libraries_c_and_d_with_backslash_vdf() {
        let vdf_win = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"C:\\\\Program Files (x86)\\\\Steam\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\SteamLibrary\"\n\t}\n}\n";
        let parsed = parse_steam_library_folders_vdf(vdf_win);
        assert_eq!(parsed.len(), 2);
        assert!(parsed[0].to_string_lossy().contains("Program Files (x86)"));
        assert!(parsed[1].to_string_lossy().contains("SteamLibrary"));

        let tmp = std::env::temp_dir().join(format!("chronos_winstm_1_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let c_steam = tmp.join("C_Drive/Program Files (x86)/Steam");
        let d_lib = tmp.join("D_Drive/SteamLibrary");
        std::fs::create_dir_all(c_steam.join("steamapps")).unwrap();
        std::fs::create_dir_all(d_lib.join("steamapps")).unwrap();

        let vdf_disk = format!(
            "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n",
            c_steam.to_string_lossy().replace('\\', "\\\\"),
            d_lib.to_string_lossy().replace('\\', "\\\\"),
        );
        std::fs::write(c_steam.join("steamapps/libraryfolders.vdf"), vdf_disk).unwrap();
        write_acf(&c_steam.join("steamapps"), 730, "Counter-Strike 2", "Counter-Strike Global Offensive");
        write_acf(&d_lib.join("steamapps"), 1145360, "Hades", "Hades");

        let reg = |hive: WinRegHive, subkey: &str, val: &str| -> Option<String> {
            if hive == WinRegHive::Hkcu && subkey == r"Software\Valve\Steam" && val == "SteamPath" {
                Some(c_steam.to_string_lossy().to_string())
            } else {
                None
            }
        };
        let games = discover_windows_steam_games_with(&reg, None);
        assert_eq!(games.len(), 2, "expected games from C: and D:, got {:?}", games);
        assert!(games.iter().any(|g| g.app_id == Some(730) && g.title == "Counter-Strike 2"));
        assert!(games.iter().any(|g| g.app_id == Some(1145360) && g.title == "Hades"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn win_steam_2_match_exe_in_subfolder_without_env_or_cmd() {
        let catalog = vec![LauncherGameEntry {
            id: "steam:1145360".to_string(),
            launcher: "Steam".to_string(),
            app_id: Some(1145360),
            title: "Hades".to_string(),
            exec_hint: String::new(),
            install_dir: r"D:\SteamLibrary\steamapps\common\Hades".to_string(),
            wine_prefix: String::new(),
            tags: Vec::new(),
            genres: Vec::new(),
            categories: Vec::new(),
        }];
        let by_appid: HashMap<i64, &LauncherGameEntry> =
            catalog.iter().filter_map(|g| g.app_id.map(|id| (id, g))).collect();

        let matched = match_running_process_to_catalog(
            &catalog,
            &by_appid,
            "Hades.exe",
            r"D:\SteamLibrary\steamapps\common\Hades\x64\Hades.exe",
            &[],
            "",
            &HashMap::new(),
        );
        assert_eq!(
            matched,
            Some((Some(1145360), "Hades".to_string(), "Steam".to_string()))
        );
    }

    #[test]
    fn win_steam_3_hades_vs_hades_ii_component_match() {
        let hades_only = vec![LauncherGameEntry {
            id: "steam:1145360".to_string(),
            launcher: "Steam".to_string(),
            app_id: Some(1145360),
            title: "Hades".to_string(),
            exec_hint: String::new(),
            install_dir: r"D:\SteamLibrary\steamapps\common\Hades".to_string(),
            wine_prefix: String::new(),
            tags: Vec::new(),
            genres: Vec::new(),
            categories: Vec::new(),
        }];
        let by_id_one: HashMap<i64, &LauncherGameEntry> =
            hades_only.iter().filter_map(|g| g.app_id.map(|id| (id, g))).collect();

        // "Hades" must NOT match "Hades II"
        assert_eq!(
            match_running_process_to_catalog(
                &hades_only,
                &by_id_one,
                "Hades2.exe",
                r"D:\SteamLibrary\steamapps\common\Hades II\Hades2.exe",
                &[],
                "",
                &HashMap::new(),
            ),
            None
        );

        let both = vec![
            hades_only[0].clone(),
            LauncherGameEntry {
                id: "steam:1145350".to_string(),
                launcher: "Steam".to_string(),
                app_id: Some(1145350),
                title: "Hades II".to_string(),
                exec_hint: String::new(),
                install_dir: r"D:\SteamLibrary\steamapps\common\Hades II".to_string(),
                wine_prefix: String::new(),
                tags: Vec::new(),
                genres: Vec::new(),
                categories: Vec::new(),
            },
        ];
        let by_id_both: HashMap<i64, &LauncherGameEntry> =
            both.iter().filter_map(|g| g.app_id.map(|id| (id, g))).collect();

        assert_eq!(
            match_running_process_to_catalog(
                &both,
                &by_id_both,
                "Hades2.exe",
                r"D:\SteamLibrary\steamapps\common\Hades II\Ship\Hades2.exe",
                &[],
                "",
                &HashMap::new(),
            ),
            Some((Some(1145350), "Hades II".to_string(), "Steam".to_string()))
        );
        assert_eq!(
            match_running_process_to_catalog(
                &both,
                &by_id_both,
                "Hades.exe",
                r"D:\SteamLibrary\steamapps\common\Hades\x64\Hades.exe",
                &[],
                "",
                &HashMap::new(),
            ),
            Some((Some(1145360), "Hades".to_string(), "Steam".to_string()))
        );
    }

    #[test]
    fn win_steam_4_case_insensitive_and_mixed_slashes() {
        let catalog = vec![LauncherGameEntry {
            id: "steam:1145360".to_string(),
            launcher: "Steam".to_string(),
            app_id: Some(1145360),
            title: "Hades".to_string(),
            exec_hint: String::new(),
            install_dir: r"D:/SteamLibrary\steamapps/Common\Hades/".to_string(),
            wine_prefix: String::new(),
            tags: Vec::new(),
            genres: Vec::new(),
            categories: Vec::new(),
        }];
        let by_appid: HashMap<i64, &LauncherGameEntry> =
            catalog.iter().filter_map(|g| g.app_id.map(|id| (id, g))).collect();

        let matched = match_running_process_to_catalog(
            &catalog,
            &by_appid,
            "HADES.EXE",
            r"d:\steamlibrary\SteamApps\common\HADES\X64\hades.exe",
            &[],
            "",
            &HashMap::new(),
        );
        assert_eq!(
            matched,
            Some((Some(1145360), "Hades".to_string(), "Steam".to_string()))
        );
    }

    #[test]
    fn win_steam_5_missing_drive_and_corrupt_vdf_or_acf_ignored() {
        let tmp = std::env::temp_dir().join(format!("chronos_winstm_5_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let steam = tmp.join("Steam");
        let steamapps = steam.join("steamapps");
        std::fs::create_dir_all(&steamapps).unwrap();

        // Missing Z: drive + valid acf + empty acf + invalid UTF-8 acf + malformed acf
        let vdf = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"Z:\\\\MissingDrive\\\\SteamLibrary\"\n\t}\n\t\"unclosed\n}\n";
        std::fs::write(steamapps.join("libraryfolders.vdf"), vdf).unwrap();
        write_acf(&steamapps, 1145360, "Hades", "Hades");
        std::fs::write(steamapps.join("appmanifest_1.acf"), "").unwrap();
        std::fs::write(steamapps.join("appmanifest_2.acf"), [0xFFu8, 0xFE, 0x00, 0x80]).unwrap();
        std::fs::write(steamapps.join("appmanifest_3.acf"), "\"AppState\" { \"appid\" \"abc\" }").unwrap();

        let reg = |hive: WinRegHive, subkey: &str, val: &str| -> Option<String> {
            if hive == WinRegHive::Hklm
                && subkey == r"SOFTWARE\WOW6432Node\Valve\Steam"
                && val == "InstallPath"
            {
                Some(steam.to_string_lossy().to_string())
            } else {
                None
            }
        };
        let games = discover_windows_steam_games_with(&reg, None);
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].app_id, Some(1145360));

        // Corrupt binary VDF still keeps primary steamapps
        std::fs::write(steamapps.join("libraryfolders.vdf"), [0xFFu8, 0xFE, 0x80]).unwrap();
        let games2 = discover_windows_steam_games_with(&reg, None);
        assert_eq!(games2.len(), 1);
        assert_eq!(games2[0].app_id, Some(1145360));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn win_steam_6_no_steam_empty_registry_missing_home_no_tmp_fallback() {
        let reg_empty = |_: WinRegHive, _: &str, _: &str| -> Option<String> { None };
        let tmp_pf = std::env::temp_dir().join(format!("chronos_winstm_6_missing_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_pf);

        // Even if /tmp had Steam files, missing HOME / empty Windows registry must NOT read /tmp
        let sentinel = PathBuf::from("/tmp/.local/share/Steam/steamapps/appmanifest_999999.acf");
        let created_sentinel = if !sentinel.exists() {
            let _ = std::fs::create_dir_all(sentinel.parent().unwrap());
            let _ = std::fs::write(
                &sentinel,
                "\"AppState\" { \"appid\" \"999999\" \"name\" \"TmpSentinel\" \"installdir\" \"TmpSentinel\" }",
            );
            true
        } else {
            false
        };

        let games_win = discover_windows_steam_games_with(&reg_empty, Some(&tmp_pf));
        assert!(games_win.is_empty());

        let games_no_home = discover_platform_catalog_games_with(None);
        assert!(
            !games_no_home.iter().any(|g| g.title == "TmpSentinel"),
            "must never fall back to /tmp when HOME is absent"
        );

        // Also test ProgramFiles(x86) fallback when registry is empty
        let pf_steam = tmp_pf.join("Steam");
        write_acf(&pf_steam.join("steamapps"), 105600, "Terraria", "Terraria");
        let games_pf = discover_windows_steam_games_with(&reg_empty, Some(&tmp_pf));
        assert_eq!(games_pf.len(), 1);
        assert_eq!(games_pf[0].app_id, Some(105600));

        if created_sentinel {
            let _ = std::fs::remove_file(&sentinel);
        }
        let _ = std::fs::remove_dir_all(&tmp_pf);
    }

    #[test]
    fn win_steam_7_never_matches_steam_exes_or_redistributables() {
        let redist = "\"AppState\" { \"appid\" \"228980\" \"name\" \"Steamworks Common Redistributables\" \"installdir\" \"Steamworks Shared\" }";
        assert!(parse_steam_appmanifest_acf(redist).is_none());

        let proton = "\"AppState\" { \"appid\" \"1493710\" \"name\" \"Proton Experimental\" \"installdir\" \"Proton - Experimental\" }";
        assert!(parse_steam_appmanifest_acf(proton).is_none());

        let runtime = "\"AppState\" { \"appid\" \"1628350\" \"name\" \"Steam Linux Runtime 3.0 (sniper)\" \"installdir\" \"SteamLinuxRuntime_sniper\" }";
        assert!(parse_steam_appmanifest_acf(runtime).is_none());

        let catalog = vec![LauncherGameEntry {
            id: "steam:1145360".to_string(),
            launcher: "Steam".to_string(),
            app_id: Some(1145360),
            title: "Steam".to_string(),
            exec_hint: String::new(),
            install_dir: r"C:\Program Files (x86)\Steam".to_string(),
            wine_prefix: String::new(),
            tags: Vec::new(),
            genres: Vec::new(),
            categories: Vec::new(),
        }];
        let by_appid: HashMap<i64, &LauncherGameEntry> =
            catalog.iter().filter_map(|g| g.app_id.map(|id| (id, g))).collect();

        for proc_name in ["steam.exe", "steamwebhelper.exe", "steamservice.exe", "STEAM.EXE"] {
            assert_eq!(
                match_running_process_to_catalog(
                    &catalog,
                    &by_appid,
                    proc_name,
                    &format!(r"c:\program files (x86)\steam\{proc_name}"),
                    &[],
                    "",
                    &HashMap::new(),
                ),
                None,
                "{proc_name} must never be treated as a game"
            );
        }
    }

    #[test]
    fn win_steam_8_folder_with_accents_and_spaces() {
        let tmp = std::env::temp_dir().join(format!("chronos_winstm_8_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let steam = tmp.join("Steam Áçêntos");
        write_acf(&steam.join("steamapps"), 413150, "Café & Espaço", "Café & Espaço");

        let reg = |hive: WinRegHive, _: &str, _: &str| -> Option<String> {
            (hive == WinRegHive::Hkcu).then(|| steam.to_string_lossy().to_string())
        };
        let games = discover_windows_steam_games_with(&reg, None);
        assert_eq!(games.len(), 1);
        let by_appid: HashMap<i64, &LauncherGameEntry> =
            games.iter().filter_map(|g| g.app_id.map(|id| (id, g))).collect();

        let exe_path = format!(
            "{}\\steamapps\\common\\CAFÉ & ESPAÇO\\Sub Pasta\\Jogo.exe",
            steam.to_string_lossy()
        );
        let matched = match_running_process_to_catalog(
            &games,
            &by_appid,
            "Jogo.exe",
            &exe_path,
            &[],
            "",
            &HashMap::new(),
        );
        assert_eq!(
            matched,
            Some((Some(413150), "Café & Espaço".to_string(), "Steam".to_string()))
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn win_steam_9_cached_tag_blocks_matching_game_and_allows_non_matching() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("chronos_winstm_9_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        db::init_db(tmp.join("chronos.db").to_str().unwrap()).unwrap();

        let meta_hades = steam_api::GameMetadata {
            app_id: Some(1145360),
            title: "Hades".to_string(),
            tags: vec!["Roguelike".to_string(), "Action".to_string()],
            genres: Vec::new(),
            categories: Vec::new(),
            source: "steam_appdetails".to_string(),
        };
        let meta_terraria = steam_api::GameMetadata {
            app_id: Some(105600),
            title: "Terraria".to_string(),
            tags: vec!["Sandbox".to_string()],
            genres: Vec::new(),
            categories: Vec::new(),
            source: "steam_appdetails".to_string(),
        };
        steam_api::save_cached_metadata("appid:1145360", &meta_hades);
        steam_api::save_cached_metadata("appid:105600", &meta_terraria);

        let catalog = vec![
            LauncherGameEntry {
                id: "steam:1145360".to_string(),
                launcher: "Steam".to_string(),
                app_id: Some(1145360),
                title: "Hades".to_string(),
                exec_hint: String::new(),
                install_dir: r"D:\SteamLibrary\steamapps\common\Hades".to_string(),
                wine_prefix: String::new(),
                tags: Vec::new(),
                genres: Vec::new(),
                categories: Vec::new(),
            },
            LauncherGameEntry {
                id: "steam:105600".to_string(),
                launcher: "Steam".to_string(),
                app_id: Some(105600),
                title: "Terraria".to_string(),
                exec_hint: String::new(),
                install_dir: r"D:\SteamLibrary\steamapps\common\Terraria".to_string(),
                wine_prefix: String::new(),
                tags: Vec::new(),
                genres: Vec::new(),
                categories: Vec::new(),
            },
        ];
        let by_appid: HashMap<i64, &LauncherGameEntry> =
            catalog.iter().filter_map(|g| g.app_id.map(|id| (id, g))).collect();

        let mut filters = db::FocusFilters::default();
        filters.launcher_filter_enabled = true;
        filters.launcher_blocked_tags = vec!["Roguelike".to_string()];

        // Terraria (no Roguelike tag) -> not blocked
        let mut killed_pids = Vec::new();
        let ev_ok = enforce_running_processes_with(
            &catalog,
            &by_appid,
            &filters,
            &[RunningProcessSample {
                pid: 101,
                name: "Terraria.exe".to_string(),
                exe: r"D:\SteamLibrary\steamapps\common\Terraria\Terraria.exe".to_string(),
                cmds: Vec::new(),
                env: HashMap::new(),
            }],
            |_, _| {},
            |pid| {
                killed_pids.push(pid);
                true
            },
        );
        assert!(ev_ok.is_none());
        assert!(killed_pids.is_empty());

        // Hades (has Roguelike tag) -> blocked and killed
        let ev_block = enforce_running_processes_with(
            &catalog,
            &by_appid,
            &filters,
            &[RunningProcessSample {
                pid: 202,
                name: "Hades.exe".to_string(),
                exe: r"D:\SteamLibrary\steamapps\common\Hades\x64\Hades.exe".to_string(),
                cmds: Vec::new(),
                env: HashMap::new(),
            }],
            |_, _| {},
            |pid| {
                killed_pids.push(pid);
                true
            },
        );
        let ev = ev_block.expect("Hades should be blocked by tag");
        assert_eq!(ev.title, "Hades");
        assert_eq!(ev.launcher, "Steam");
        assert_eq!(killed_pids, vec![202]);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn win_steam_10_missing_metadata_prefetches_once_and_blocks_next_tick() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        invalidate_launcher_caches();
        let tmp = std::env::temp_dir().join(format!("chronos_winstm_10_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        db::init_db(tmp.join("chronos.db").to_str().unwrap()).unwrap();

        let catalog = vec![LauncherGameEntry {
            id: "steam:1145360".to_string(),
            launcher: "Steam".to_string(),
            app_id: Some(1145360),
            title: "Hades".to_string(),
            exec_hint: String::new(),
            install_dir: r"D:\SteamLibrary\steamapps\common\Hades".to_string(),
            wine_prefix: String::new(),
            tags: Vec::new(),
            genres: Vec::new(),
            categories: Vec::new(),
        }];
        let by_appid: HashMap<i64, &LauncherGameEntry> =
            catalog.iter().filter_map(|g| g.app_id.map(|id| (id, g))).collect();

        let mut filters = db::FocusFilters::default();
        filters.launcher_filter_enabled = true;
        filters.launcher_blocked_tags = vec!["Roguelike".to_string()];

        let procs = vec![RunningProcessSample {
            pid: 303,
            name: "Hades.exe".to_string(),
            exe: r"D:\SteamLibrary\steamapps\common\Hades\x64\Hades.exe".to_string(),
            cmds: Vec::new(),
            env: HashMap::new(),
        }];

        let mut fetch_requests = 0usize;
        let mut killed = Vec::new();
        // Tick 1: no metadata -> requests prefetch once, does not kill yet
        let ev1 = enforce_running_processes_with(
            &catalog,
            &by_appid,
            &filters,
            &procs,
            |app_id, title| {
                if mark_metadata_prefetch_pending(app_id, title) {
                    fetch_requests += 1;
                }
            },
            |pid| {
                killed.push(pid);
                true
            },
        );
        assert!(ev1.is_none());
        assert_eq!(fetch_requests, 1);
        assert!(killed.is_empty());

        // Tick 1b: still missing metadata -> does NOT request again
        let ev1b = enforce_running_processes_with(
            &catalog,
            &by_appid,
            &filters,
            &procs,
            |app_id, title| {
                if mark_metadata_prefetch_pending(app_id, title) {
                    fetch_requests += 1;
                }
            },
            |pid| {
                killed.push(pid);
                true
            },
        );
        assert!(ev1b.is_none());
        assert_eq!(fetch_requests, 1);

        // Metadata arrives in cache -> next tick blocks immediately
        steam_api::save_cached_metadata(
            "appid:1145360",
            &steam_api::GameMetadata {
                app_id: Some(1145360),
                title: "Hades".to_string(),
                tags: vec!["Roguelike".to_string()],
                genres: Vec::new(),
                categories: Vec::new(),
                source: "steam_appdetails".to_string(),
            },
        );
        let ev2 = enforce_running_processes_with(
            &catalog,
            &by_appid,
            &filters,
            &procs,
            |app_id, title| {
                if mark_metadata_prefetch_pending(app_id, title) {
                    fetch_requests += 1;
                }
            },
            |pid| {
                killed.push(pid);
                true
            },
        );
        assert!(ev2.is_some());
        assert_eq!(killed, vec![303]);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn win_steam_11_newly_installed_game_appears_after_cache_expires() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        *GAME_CATALOG_CACHE.lock() = None;

        let tmp = std::env::temp_dir().join(format!("chronos_winstm_11_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let steam = tmp.join("Steam");
        write_acf(&steam.join("steamapps"), 1145360, "Hades", "Hades");

        let reg = |hive: WinRegHive, _: &str, _: &str| -> Option<String> {
            (hive == WinRegHive::Hkcu).then(|| steam.to_string_lossy().to_string())
        };

        let c1 = cached_catalog_at(1000, || discover_windows_steam_games_with(&reg, None));
        assert_eq!(c1.len(), 1);

        // Install a new game while cache is still warm
        write_acf(&steam.join("steamapps"), 105600, "Terraria", "Terraria");
        let c2 = cached_catalog_at(1030, || discover_windows_steam_games_with(&reg, None));
        assert_eq!(c2.len(), 1, "should still use warm cache before 60s");

        // After TTL expires (>= 60s), newly installed game is discovered
        let c3 = cached_catalog_at(1061, || discover_windows_steam_games_with(&reg, None));
        assert_eq!(c3.len(), 2);
        assert!(c3.iter().any(|g| g.app_id == Some(105600)));

        *GAME_CATALOG_CACHE.lock() = None;
        let _ = std::fs::remove_dir_all(&tmp);
    }

    fn make_win(addr: &str, class: &str, title: &str, pid: u32) -> detector::WindowInfo {
        detector::WindowInfo {
            address: addr.to_string(),
            class: class.to_string(),
            initial_class: class.to_string(),
            title: title.to_string(),
            pid,
        }
    }

    fn make_proc(pid: u32, name: &str, exe: &str) -> RunningProcessSample {
        RunningProcessSample {
            pid,
            name: name.to_string(),
            exe: exe.to_string(),
            cmds: Vec::new(),
            env: HashMap::new(),
        }
    }

    fn blocked_name_filters(names: &[&str]) -> db::FocusFilters {
        let mut f = db::FocusFilters::default();
        f.launcher_filter_enabled = true;
        f.launcher_blocked_names = names.iter().map(|s| s.to_string()).collect();
        f
    }

    fn run_cycle_collect(
        catalog: &[LauncherGameEntry],
        filters: &db::FocusFilters,
        procs: &[RunningProcessSample],
        wins: &[detector::WindowInfo],
        kill_succeeds: bool,
    ) -> (LauncherEnforceOutcome, Vec<String>, Vec<u32>, Vec<LauncherNotifyMessage>) {
        let by_appid: HashMap<i64, &LauncherGameEntry> =
            catalog.iter().filter_map(|g| g.app_id.map(|id| (id, g))).collect();
        let mut closed = Vec::new();
        let mut killed = Vec::new();
        let mut notices = Vec::new();
        let outcome = enforce_launcher_cycle_with(
            catalog,
            &by_appid,
            filters,
            procs,
            wins,
            |_, _| {},
            |w, _| {
                closed.push(w.address.clone());
                true
            },
            |pid, _| {
                killed.push(pid);
                kill_succeeds
            },
            |msg| notices.push(msg),
        );
        (outcome, closed, killed, notices)
    }

    #[test]
    fn jogos2_1_explorer_minecraft_with_blocked_name_does_nothing() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        invalidate_launcher_caches();
        let filters = blocked_name_filters(&["Minecraft"]);
        let procs = vec![make_proc(101, "explorer.exe", r"C:\Windows\explorer.exe")];
        let wins = vec![make_win("0x101", "explorer", "Minecraft", 101)];
        let (out, closed, killed, notices) = run_cycle_collect(&[], &filters, &procs, &wins, true);
        assert!(out.blocked_event.is_none());
        assert!(closed.is_empty(), "explorer must not be closed: {closed:?}");
        assert!(killed.is_empty(), "explorer must not be killed: {killed:?}");
        assert!(notices.is_empty());

        // Even without process sample (e.g. only window class = explorer.exe)
        let wins2 = vec![make_win("0x102", "explorer.exe", "Minecraft", 102)];
        let (out2, closed2, killed2, _) = run_cycle_collect(&[], &filters, &[], &wins2, true);
        assert!(out2.blocked_event.is_none());
        assert!(closed2.is_empty());
        assert!(killed2.is_empty());
    }

    #[test]
    fn jogos2_2_notepad_discord_code_terminal_minecraft_do_nothing() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        invalidate_launcher_caches();
        let filters = blocked_name_filters(&["Minecraft"]);
        let procs = vec![
            make_proc(201, "notepad.exe", r"C:\Windows\System32\notepad.exe"),
            make_proc(202, "Discord.exe", r"C:\Users\u\AppData\Local\Discord\Discord.exe"),
            make_proc(203, "Code.exe", r"C:\Users\u\AppData\Local\Programs\Microsoft VS Code\Code.exe"),
            make_proc(204, "WindowsTerminal.exe", r"C:\Program Files\WindowsApps\WindowsTerminal.exe"),
        ];
        let wins = vec![
            make_win("0x201", "notepad", "minecraft.txt - Bloco de notas", 201),
            make_win("0x202", "discord", "#minecraft", 202),
            make_win("0x203", "code", "minecraft-mod", 203),
            make_win("0x204", "windowsterminal", "minecraft-mod - PowerShell", 204),
        ];
        let (out, closed, killed, _) = run_cycle_collect(&[], &filters, &procs, &wins, true);
        assert!(out.blocked_event.is_none());
        assert!(closed.is_empty(), "common apps must not be closed: {closed:?}");
        assert!(killed.is_empty(), "common apps must not be killed: {killed:?}");
    }

    #[test]
    fn jogos2_3_linux_nautilus_kitty_code_vlc_do_nothing() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        invalidate_launcher_caches();
        let filters = blocked_name_filters(&["Minecraft"]);
        let procs = vec![
            make_proc(301, "nautilus", "/usr/bin/nautilus"),
            make_proc(302, "kitty", "/usr/bin/kitty"),
            make_proc(303, "code", "/usr/share/code/code"),
            make_proc(304, "vlc", "/usr/bin/vlc"),
        ];
        let wins = vec![
            make_win("0x301", "org.gnome.Nautilus", "Minecraft", 301),
            make_win("0x302", "kitty", "cd ~/Minecraft", 302),
            make_win("0x303", "code", "Minecraft - Visual Studio Code", 303),
            make_win("0x304", "vlc", "Minecraft Gameplay.mp4 - VLC media player", 304),
        ];
        let (out, closed, killed, _) = run_cycle_collect(&[], &filters, &procs, &wins, true);
        assert!(out.blocked_event.is_none());
        assert!(closed.is_empty(), "Linux common apps must not be closed: {closed:?}");
        assert!(killed.is_empty(), "Linux common apps must not be killed: {killed:?}");
    }

    #[test]
    fn jogos2_4_javaw_and_linux_java_minecraft_version_closes_and_kills() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        invalidate_launcher_caches();
        let filters = blocked_name_filters(&["Minecraft"]);

        // Windows javaw.exe
        let procs_w = vec![make_proc(401, "javaw.exe", r"C:\Program Files\Java\bin\javaw.exe")];
        let wins_w = vec![make_win("0x401", "javaw", "Minecraft 1.20.4", 401)];
        let (out_w, closed_w, killed_w, _) = run_cycle_collect(&[], &filters, &procs_w, &wins_w, true);
        assert!(out_w.blocked_event.is_some(), "javaw Minecraft 1.20.4 should be blocked");
        assert_eq!(closed_w, vec!["0x401"]);
        assert_eq!(killed_w, vec![401]);

        // Linux java
        let procs_l = vec![make_proc(402, "java", "/usr/lib/jvm/java-21/bin/java")];
        let wins_l = vec![make_win("0x402", "minecraft 1.20.4", "Minecraft 1.20.4", 402)];
        let (out_l, closed_l, killed_l, _) = run_cycle_collect(&[], &filters, &procs_l, &wins_l, true);
        assert!(out_l.blocked_event.is_some(), "Linux java Minecraft 1.20.4 should be blocked");
        assert_eq!(closed_l, vec!["0x402"]);
        assert_eq!(killed_l, vec![402]);
    }

    #[test]
    fn jogos2_5_hades_in_steam_install_dir_with_any_title_closes_and_kills() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        invalidate_launcher_caches();
        let catalog = vec![LauncherGameEntry {
            id: "steam:1145360".to_string(),
            launcher: "Steam".to_string(),
            app_id: Some(1145360),
            title: "Hades".to_string(),
            exec_hint: String::new(),
            install_dir: r"D:\SteamLibrary\steamapps\common\Hades".to_string(),
            wine_prefix: String::new(),
            tags: Vec::new(),
            genres: Vec::new(),
            categories: Vec::new(),
        }];
        let filters = blocked_name_filters(&["Hades"]);
        let procs = vec![make_proc(
            501,
            "Hades.exe",
            r"D:\SteamLibrary\steamapps\common\Hades\x64\Hades.exe",
        )];
        // Arbitrary unrelated window title!
        let wins = vec![make_win("0x501", "enginewindow", "SplashScreen - Initializing...", 501)];
        let (out, closed, killed, _) = run_cycle_collect(&catalog, &filters, &procs, &wins, true);
        assert!(out.blocked_event.is_some(), "Hades.exe in install_dir with any title must block");
        assert_eq!(closed, vec!["0x501"]);
        assert!(killed.contains(&501));
    }

    #[test]
    fn jogos2_6_explorer_folder_hades_with_hades_in_catalog_does_nothing() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        invalidate_launcher_caches();
        let catalog = vec![LauncherGameEntry {
            id: "steam:1145360".to_string(),
            launcher: "Steam".to_string(),
            app_id: Some(1145360),
            title: "Hades".to_string(),
            exec_hint: String::new(),
            install_dir: r"D:\SteamLibrary\steamapps\common\Hades".to_string(),
            wine_prefix: String::new(),
            tags: Vec::new(),
            genres: Vec::new(),
            categories: Vec::new(),
        }];
        let filters = blocked_name_filters(&["Hades"]);
        let procs = vec![make_proc(601, "explorer.exe", r"C:\Windows\explorer.exe")];
        let wins = vec![make_win("0x601", "explorer", "Hades", 601)];
        let (out, closed, killed, _) = run_cycle_collect(&catalog, &filters, &procs, &wins, true);
        assert!(out.blocked_event.is_none());
        assert!(closed.is_empty(), "Explorer folder 'Hades' must not be closed");
        assert!(killed.is_empty(), "Explorer must not be killed");
    }

    #[test]
    fn jogos2_7_steam_app_1145360_closes() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        invalidate_launcher_caches();
        let catalog = vec![LauncherGameEntry {
            id: "steam:1145360".to_string(),
            launcher: "Steam".to_string(),
            app_id: Some(1145360),
            title: "Hades".to_string(),
            exec_hint: String::new(),
            install_dir: "/home/u/.local/share/Steam/steamapps/common/Hades".to_string(),
            wine_prefix: String::new(),
            tags: Vec::new(),
            genres: Vec::new(),
            categories: Vec::new(),
        }];
        let filters = blocked_name_filters(&["Hades"]);
        let wins = vec![make_win("0x701", "steam_app_1145360", "Hades", 701)];
        let (out, closed, _, _) = run_cycle_collect(&catalog, &filters, &[], &wins, true);
        assert!(out.blocked_event.is_some());
        assert_eq!(closed, vec!["0x701"]);
    }

    #[test]
    fn jogos2_8_steam_window_showing_prohibited_game_closes_window_without_killing_steam() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        invalidate_launcher_caches();
        let filters = blocked_name_filters(&["Hades"]);
        let procs = vec![make_proc(801, "steamwebhelper.exe", r"C:\Program Files (x86)\Steam\bin\cef\cef.win7x64\steamwebhelper.exe")];
        let wins = vec![make_win("0x801", "steamwebhelper", "Hades - Steam", 801)];
        let (out, closed, killed, _) = run_cycle_collect(&[], &filters, &procs, &wins, true);
        assert!(out.blocked_event.is_some());
        assert_eq!(closed, vec!["0x801"]);
        assert!(killed.is_empty(), "Steam launcher PID must never be killed: {killed:?}");
    }

    #[test]
    fn jogos2_9_zenless_zone_zero_prohibited_closes_not_treated_as_browser() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        invalidate_launcher_caches();
        let filters = blocked_name_filters(&["Zenless Zone Zero", "ZenlessZoneZero"]);
        let procs = vec![make_proc(
            901,
            "ZenlessZoneZero.exe",
            r"C:\Program Files\HoYoPlay\games\ZenlessZoneZero Game\ZenlessZoneZero.exe",
        )];
        let wins = vec![make_win("0x901", "zenlesszonezero", "ZenlessZoneZero", 901)];
        assert!(!wins[0].is_browser(), "ZenlessZoneZero must NOT be misclassified as Zen browser");
        let (out, closed, killed, _) = run_cycle_collect(&[], &filters, &procs, &wins, true);
        assert!(out.blocked_event.is_some(), "ZenlessZoneZero.exe must be blocked");
        assert_eq!(closed, vec!["0x901"]);
        assert_eq!(killed, vec![901]);

        // Real Zen browser must still be treated as browser and never closed
        let zen_win = make_win("0x902", "zen", "Zenless Zone Zero - Zen Browser", 902);
        assert!(zen_win.is_browser());
        let zen_proc = vec![make_proc(902, "zen.exe", r"C:\Program Files\Zen Browser\zen.exe")];
        let (out_zen, closed_zen, killed_zen, _) = run_cycle_collect(&[], &filters, &zen_proc, &[zen_win], true);
        assert!(out_zen.blocked_event.is_none());
        assert!(closed_zen.is_empty());
        assert!(killed_zen.is_empty());
    }

    #[test]
    fn jogos2_10_kill_failure_emits_own_event_not_blocked_and_warns_once_in_10_ticks() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        invalidate_launcher_caches();
        let catalog = vec![LauncherGameEntry {
            id: "steam:1145360".to_string(),
            launcher: "Steam".to_string(),
            app_id: Some(1145360),
            title: "Hades".to_string(),
            exec_hint: String::new(),
            install_dir: r"D:\SteamLibrary\steamapps\common\Hades".to_string(),
            wine_prefix: String::new(),
            tags: Vec::new(),
            genres: Vec::new(),
            categories: Vec::new(),
        }];
        let filters = blocked_name_filters(&["Hades"]);
        let procs = vec![make_proc(
            1001,
            "Hades.exe",
            r"D:\SteamLibrary\steamapps\common\Hades\x64\Hades.exe",
        )];

        let mut total_notices = Vec::new();
        let mut total_failures = 0usize;
        for _tick in 0..10 {
            let (out, _closed, _killed, notices) =
                run_cycle_collect(&catalog, &filters, &procs, &[], false);
            assert!(
                out.blocked_event.is_none(),
                "killed=false must NOT be reported as LauncherBlockEvent"
            );
            total_failures += out.kill_failures.len();
            total_notices.extend(notices);
        }
        assert_eq!(total_failures, 1, "failure event should be emitted once per process");
        assert_eq!(total_notices.len(), 1, "must warn only once across 10 ticks, got {:?}", total_notices);
    }

    #[test]
    fn jogos2_11_pid_zero_empty_title_empty_class_no_panic() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        invalidate_launcher_caches();
        let filters = blocked_name_filters(&["Minecraft"]);
        let procs = vec![make_proc(0, "", "")];
        let wins = vec![
            make_win("", "", "", 0),
            make_win("0x1102", "", "Minecraft", 0),
        ];
        let (out, closed, killed, notices) = run_cycle_collect(&[], &filters, &procs, &wins, true);
        assert!(out.blocked_event.is_none());
        assert!(closed.is_empty());
        assert!(killed.is_empty());
        assert!(notices.is_empty());
    }

    #[test]
    fn jogos2_12_short_term_go_never_closes_common_programs() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        invalidate_launcher_caches();
        let filters = blocked_name_filters(&["go"]);
        let procs = vec![
            make_proc(1201, "explorer.exe", r"C:\Windows\explorer.exe"),
            make_proc(1202, "Code.exe", r"C:\Program Files\Microsoft VS Code\Code.exe"),
            make_proc(1203, "gnome-terminal-server", "/usr/libexec/gnome-terminal-server"),
            make_proc(1204, "vlc", "/usr/bin/vlc"),
            make_proc(1205, "Discord.exe", r"C:\Users\u\Discord.exe"),
        ];
        let wins = vec![
            make_win("0x1201", "explorer", "Google Drive", 1201),
            make_win("0x1202", "code", "go-service - Visual Studio Code", 1202),
            make_win("0x1203", "org.gnome.Terminal", "go test ./...", 1203),
            make_win("0x1204", "vlc", "Algo.mp4", 1204),
            make_win("0x1205", "discord", "#go-lang", 1205),
            make_win("0x1206", "unknown_tool", "Go ahead", 1206),
        ];
        let (out, closed, killed, _) = run_cycle_collect(&[], &filters, &procs, &wins, true);
        assert!(out.blocked_event.is_none());
        assert!(closed.is_empty(), "short term 'go' must not close common programs: {closed:?}");
        assert!(killed.is_empty());
    }

    #[test]
    fn jogos2_protected_system_processes_never_killed_in_any_path() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        invalidate_launcher_caches();
        let catalog = vec![LauncherGameEntry {
            id: "steam:1145360".to_string(),
            launcher: "Steam".to_string(),
            app_id: Some(1145360),
            title: "Hades".to_string(),
            exec_hint: String::new(),
            install_dir: r"D:\SteamLibrary\steamapps\common\Hades".to_string(),
            wine_prefix: String::new(),
            tags: Vec::new(),
            genres: Vec::new(),
            categories: Vec::new(),
        }];
        let filters = blocked_name_filters(&["Hades", "svchost"]);
        let mut env_injected = HashMap::new();
        env_injected.insert("SteamAppId".to_string(), "1145360".to_string());
        let procs = vec![
            RunningProcessSample {
                pid: 1301,
                name: "svchost.exe".to_string(),
                exe: r"C:\Windows\System32\svchost.exe".to_string(),
                cmds: Vec::new(),
                env: env_injected.clone(),
            },
            RunningProcessSample {
                pid: 1302,
                name: "chronos_app.exe".to_string(),
                exe: r"C:\Program Files\Chronos\chronos_app.exe".to_string(),
                cmds: Vec::new(),
                env: env_injected,
            },
        ];
        let wins = vec![make_win("0x1301", "svchost", "Hades", 1301)];
        let (out, closed, killed, _) = run_cycle_collect(&catalog, &filters, &procs, &wins, true);
        assert!(out.blocked_event.is_none());
        assert!(closed.is_empty());
        assert!(killed.is_empty(), "protected system processes must NEVER be killed: {killed:?}");
    }

    // ---- J-14 / J-15 (swarm B-jogos) ----

    fn j_entry(app_id: Option<i64>, title: &str, exec: &str, launcher: &str) -> LauncherGameEntry {
        LauncherGameEntry {
            id: format!("t:{title}"),
            launcher: launcher.to_string(),
            app_id,
            title: title.to_string(),
            exec_hint: exec.to_string(),
            install_dir: app_id.map(|_| format!(r"D:\S\steamapps\common\{title}")).unwrap_or_default(),
            wine_prefix: String::new(),
            tags: Vec::new(),
            genres: Vec::new(),
            categories: Vec::new(),
        }
    }

    fn j_temp_db(tag: &str) -> PathBuf {
        let tmp = std::env::temp_dir().join(format!("chronos_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        db::init_db(tmp.join("chronos.db").to_str().unwrap()).unwrap();
        tmp
    }

    /// Um tick de processos; devolve (chaves cuja busca começou, pids encerrados).
    fn j14_tick(
        catalog: &[LauncherGameEntry],
        filters: &db::FocusFilters,
        now: i64,
    ) -> (Vec<(Option<i64>, String)>, Vec<u32>) {
        let by_appid: HashMap<i64, &LauncherGameEntry> =
            catalog.iter().filter_map(|g| g.app_id.map(|id| (id, g))).collect();
        let procs: Vec<RunningProcessSample> = catalog
            .iter()
            .enumerate()
            .map(|(i, g)| make_proc(5000 + i as u32, "game.exe", &format!(r"{}\game.exe", g.install_dir)))
            .collect();
        let mut started = Vec::new();
        let mut killed = Vec::new();
        enforce_running_processes_with(
            catalog,
            &by_appid,
            filters,
            &procs,
            |id, title| {
                if begin_metadata_prefetch_at(id, title, now) {
                    started.push((id, title.to_string()));
                }
            },
            |pid| {
                killed.push(pid);
                true
            },
        );
        (started, killed)
    }

    fn j14_filters() -> db::FocusFilters {
        let mut f = db::FocusFilters::default();
        f.launcher_filter_enabled = true;
        f.launcher_blocked_tags = vec!["Roguelike".to_string()];
        f
    }

    #[test]
    fn j14_1_first_lookup_fails_second_answers_and_blocks() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_metadata_prefetch_for_test();
        let tmp = j_temp_db("j14_1");
        let catalog = vec![j_entry(Some(1145360), "Hades", "", "Steam")];
        let f = j14_filters();

        let (s, k) = j14_tick(&catalog, &f, 0);
        assert_eq!((s.len(), k.len()), (1, 0));
        // Busca em andamento: nenhum tick abre outra.
        assert!(j14_tick(&catalog, &f, 1_800).0.is_empty());
        finish_metadata_prefetch_at(Some(1145360), "Hades", false, 5_000);
        // Antes da espera não tenta; depois tenta de novo.
        assert!(j14_tick(&catalog, &f, 34_000).0.is_empty(), "retry burst");
        assert_eq!(j14_tick(&catalog, &f, 35_000).0.len(), 1, "failed lookup must be retried");
        steam_api::save_cached_metadata(
            "appid:1145360",
            &steam_api::GameMetadata {
                app_id: Some(1145360),
                title: "Hades".to_string(),
                tags: vec!["Roguelike".to_string()],
                source: "steam_browse".to_string(),
                ..Default::default()
            },
        );
        finish_metadata_prefetch_at(Some(1145360), "Hades", true, 36_000);
        let (s, k) = j14_tick(&catalog, &f, 36_500);
        assert!(s.is_empty());
        assert_eq!(k, vec![5000]);
        reset_metadata_prefetch_for_test();
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn j14_2_three_hundred_games_never_stop_the_lookups_nor_burst() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_metadata_prefetch_for_test();
        let mut tries: HashMap<i64, u32> = HashMap::new();
        let mut now = 0;
        // Provedor fora do ar por 30 min de ticks de 1,8 s; cada busca falha até o tick seguinte.
        for _ in 0..1000 {
            let started: Vec<i64> = (0..300)
                .map(|i| 900_000 + i)
                .filter(|id| begin_metadata_prefetch_at(Some(*id), "Jogo", now))
                .collect();
            assert!(started.len() <= 4, "network burst: {} lookups in one tick", started.len());
            now += 1_800;
            for id in started {
                *tries.entry(id).or_default() += 1;
                finish_metadata_prefetch_at(Some(id), "Jogo", false, now);
            }
        }
        assert_eq!(tries.len(), 300, "every game must be looked up");
        assert!(tries.values().all(|&n| (2..=8).contains(&n)), "{:?}", tries.values().max());
        reset_metadata_prefetch_for_test();
    }

    #[test]
    fn j14_3_filter_change_mid_lookup_retries_waiting_and_keeps_running_one() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_metadata_prefetch_for_test();
        assert!(begin_metadata_prefetch_at(Some(1), "Em andamento", 0));
        assert!(begin_metadata_prefetch_at(Some(2), "Falhou", 0));
        finish_metadata_prefetch_at(Some(2), "Falhou", false, 1_000);
        invalidate_launcher_caches();
        assert!(begin_metadata_prefetch_at(Some(2), "Falhou", 2_000), "new filter retries at once");
        assert!(
            !begin_metadata_prefetch_at(Some(1), "Em andamento", 2_000),
            "running lookup must not be duplicated"
        );
        reset_metadata_prefetch_for_test();
    }

    #[test]
    fn j14_4_wait_grows_up_to_ten_minutes_and_restarts_after_success() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_metadata_prefetch_for_test();
        let mut now = 0;
        for wait_s in [30, 60, 120, 240, 480, 600, 600, 600] {
            assert!(begin_metadata_prefetch_at(None, "Jogo", now), "{wait_s}");
            finish_metadata_prefetch_at(None, "Jogo", false, now);
            assert!(!begin_metadata_prefetch_at(None, "Jogo", now + wait_s * 1000 - 1), "{wait_s}");
            now += wait_s * 1000;
        }
        assert!(begin_metadata_prefetch_at(None, "Jogo", now));
        finish_metadata_prefetch_at(None, "Jogo", true, now);
        assert!(begin_metadata_prefetch_at(None, "Jogo", now + 30_000));
        finish_metadata_prefetch_at(None, "Jogo", false, now + 30_000);
        assert!(begin_metadata_prefetch_at(None, "Jogo", now + 60_000));
        reset_metadata_prefetch_for_test();
    }

    #[test]
    fn j14_5_panicking_lookup_releases_the_slot() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_metadata_prefetch_for_test();
        assert!(begin_metadata_prefetch_at(Some(7), "Quebra", metadata_clock_ms()));
        let t = std::thread::spawn(|| run_metadata_prefetch(Some(7), "Quebra", || panic!("boom")));
        assert!(t.join().is_err());
        assert!(
            begin_metadata_prefetch_at(Some(7), "Quebra", metadata_clock_ms() + 31_000),
            "a crashed lookup must be retried"
        );
        reset_metadata_prefetch_for_test();
    }

    #[test]
    fn j15_1_launcher_clients_stay_out_of_the_catalog() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = j_temp_db("j15_1");
        let raw = vec![
            j_entry(None, "Steam", "steam.exe", "Desktop"),
            j_entry(None, "Steam (Runtime)", "/usr/bin/STEAM", "Desktop"),
            j_entry(None, "Steam Flatpak", "com.valvesoftware.Steam", "Desktop"),
            j_entry(None, "Epic Games", r"C:\Program Files\Epic Games\Launcher\EpicGamesLauncher.exe", "Desktop"),
            j_entry(None, "GOG GALAXY", "GalaxyClient.exe", "Desktop"),
            j_entry(None, "Heroic", "heroic", "Desktop"),
            j_entry(None, "Lutris", "Lutris", "Desktop"),
            j_entry(None, "Battle.net", "Battle.net.exe", "Lutris"),
            j_entry(None, "Hearthstone", "Battle.net.exe", "Lutris"),
            j_entry(Some(252410), "SteamWorld Dig", "", "Steam"),
            j_entry(None, "SteamWorld Heist", "SteamWorldHeist.exe", "Desktop"),
            j_entry(None, "SuperTuxKart", "supertuxkart", "Desktop"),
        ];
        let titles: Vec<String> = finalize_catalog_entries(raw).into_iter().map(|g| g.title).collect();
        assert_eq!(titles, vec!["Hearthstone", "SteamWorld Dig", "SteamWorld Heist", "SuperTuxKart"]);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn j15_2_steam_window_keeps_the_real_game_title() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        invalidate_launcher_caches();
        let tmp = j_temp_db("j15_2");
        // Mesmo se "Steam" escapar para o catálogo, não pode tomar o lugar do jogo.
        let catalog = vec![
            j_entry(None, "Steam", "outra-coisa", "Desktop"),
            j_entry(Some(252410), "SteamWorld Dig", "", "Steam"),
        ];
        let f = blocked_name_filters(&["SteamWorld Dig"]);
        let wins = vec![make_win("0x1", "steamwebhelper.exe", "SteamWorld Dig - Steam", 0)];
        let (out, closed, killed, _) = run_cycle_collect(&catalog, &f, &[], &wins, true);
        assert_eq!(out.blocked_event.expect("must block").title, "SteamWorld Dig");
        assert_eq!(closed, vec!["0x1"]);
        assert!(killed.is_empty());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn j15_3_launcher_window_prefers_the_exact_or_longest_game() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        invalidate_launcher_caches();
        let tmp = j_temp_db("j15_3");
        let hades = j_entry(Some(1145360), "Hades", "", "Steam");
        let hades2 = j_entry(Some(1145350), "Hades II", "", "Steam");
        let f = blocked_name_filters(&["Hades II"]);
        let wins = vec![make_win("0x2", "steamwebhelper", "Hades II", 0)];
        for catalog in [vec![hades.clone(), hades2], vec![hades]] {
            let (out, closed, _, _) = run_cycle_collect(&catalog, &f, &[], &wins, true);
            assert_eq!(out.blocked_event.expect("Hades II is forbidden").title, "Hades II");
            assert_eq!(closed, vec!["0x2"]);
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn clock_moved_back_does_not_pause_the_filter() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        assert!(enforce_is_throttled(1_000_000, 999_000));
        assert!(!enforce_is_throttled(1_000_000, 998_000));
        assert!(!enforce_is_throttled(1_000_000, 90_000_000), "clock moved back one day");
    }

    #[test]
    fn clock_moved_back_does_not_freeze_the_catalog() {
        let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        *GAME_CATALOG_CACHE.lock() = None;
        let one = || vec![j_entry(Some(1), "Um", "", "Steam")];
        assert_eq!(cached_catalog_at(100_000, one).len(), 1);
        assert_eq!(cached_catalog_at(13_600, Vec::new).len(), 0, "stale catalog after clock change");
        *GAME_CATALOG_CACHE.lock() = None;
    }
}
