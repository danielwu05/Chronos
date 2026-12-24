//! Testes do transporte de nuvem com um servidor WebDAV falso em processo (`127.0.0.1`).

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use parking_lot::Mutex;
use rusqlite::Connection;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::account::{account_path, load_account, save_account, CloudAccount};
use super::backend::CloudBackend;
use super::http::{base64_encode, percent_decode};
use super::*;
use crate::sync::keys::{DeviceKeys, GroupKeyState};
use crate::sync::merge::{register_paired_device, remote_journal_head};
use crate::sync::net::{SyncContext, SyncDb};
use crate::sync::reserve::{apply_reserve_cap, load_reserve_caps, refresh_reserve_caps};

static SEQ: AtomicU64 = AtomicU64::new(1);
pub(super) const NOW: i64 = 2_000_000_000;

pub(super) struct TempDirGuard(pub(super) PathBuf);

impl TempDirGuard {
    pub(super) fn new(prefix: &str) -> Self {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "chronos_cloud_{prefix}_{}_{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    pub(super) fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tmp(prefix: &str, ext: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("chronos_cloud_{prefix}_{}_{n}.{ext}", std::process::id()))
}

// ───────────────────────── servidor WebDAV falso ─────────────────────────

#[derive(Default)]
pub(super) struct FakeState {
    pub(super) files: BTreeMap<String, Vec<u8>>,
    pub(super) dirs: BTreeSet<String>,
    pub(super) reject: Option<u16>,
    pub(super) require_auth: Option<String>,
    pub(super) requests: usize,
    /// Imita o rclone visto no Windows: PUT em pasta que não existe derruba a conexão (reset) sem
    /// mandar resposta nenhuma.
    pub(super) reset_put_missing_dir: bool,
    /// Atraso opcional aplicado uma única vez (primeiro PUT de lote) para simular rodada longa.
    pub(super) delay_first_put: Option<(std::time::Duration, Option<Arc<tokio::sync::Notify>>)>,
    /// Trava opcional que segura o primeiro PUT até ser notificada (para simular espera longa sem sleep real).
    pub(super) hold_first_put: Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>,
    /// Contador de requisições concorrentes no FakeDav durante um atraso simulado.
    pub(super) requests_during_delay: usize,
    pub(super) in_delayed_put: bool,
}

#[derive(Clone)]
pub(crate) struct FakeDav {
    port: u16,
    pub(super) state: Arc<Mutex<FakeState>>,
}

impl FakeDav {
    pub(crate) async fn start(auth: Option<String>) -> FakeDav {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = Arc::new(Mutex::new(FakeState {
            dirs: BTreeSet::from(["dav".to_string()]),
            require_auth: auth,
            ..Default::default()
        }));
        let st = Arc::clone(&state);
        tokio::spawn(async move {
            loop {
                let Ok((sock, _)) = listener.accept().await else { break };
                tokio::spawn(handle_conn(sock, Arc::clone(&st)));
            }
        });
        FakeDav { port, state }
    }

    pub(crate) fn url(&self) -> String {
        format!("http://127.0.0.1:{}/dav", self.port)
    }

    pub(crate) fn names(&self, dir: &str) -> Vec<String> {
        let prefix = format!("dav/Chronos/{dir}/");
        self.state
            .lock()
            .files
            .keys()
            .filter_map(|k| k.strip_prefix(&prefix).map(str::to_string))
            .collect()
    }

    pub(super) fn delete_file(&self, dir: &str, name: &str) {
        self.state
            .lock()
            .files
            .remove(&format!("dav/Chronos/{dir}/{name}"));
    }

    /// O usuário apaga a pasta `Chronos/` inteira no provedor.
    pub(super) fn wipe_all(&self) {
        let mut s = self.state.lock();
        s.files.retain(|k, _| !k.starts_with("dav/Chronos"));
        s.dirs.retain(|d| !d.starts_with("dav/Chronos"));
    }
}

async fn handle_conn(mut sock: TcpStream, st: Arc<Mutex<FakeState>>) {
    let mut buf = Vec::new();
    let mut tmpbuf = [0u8; 8192];
    let header_end = loop {
        let n = sock.read(&mut tmpbuf).await.unwrap_or(0);
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&tmpbuf[..n]);
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p + 4;
        }
    };
    let (method, path, auth, content_len) = {
        let mut headers = [httparse::EMPTY_HEADER; 32];
        let mut req = httparse::Request::new(&mut headers);
        let _ = req.parse(&buf[..header_end]);
        let find = |name: &str| {
            req.headers
                .iter()
                .find(|h| h.name.eq_ignore_ascii_case(name))
                .map(|h| String::from_utf8_lossy(h.value).to_string())
        };
        (
            req.method.unwrap_or("").to_string(),
            req.path.unwrap_or("/").to_string(),
            find("authorization"),
            find("content-length").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0),
        )
    };
    let mut body = buf[header_end..].to_vec();
    while body.len() < content_len {
        let n = sock.read(&mut tmpbuf).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmpbuf[..n]);
    }
    if method == "PUT" {
        let key = path.trim_start_matches('/').trim_end_matches('/').to_string();
        let parent = key.rsplit_once('/').map(|(p, _)| p.to_string()).unwrap_or_default();
        let reset = {
            let g = st.lock();
            g.reset_put_missing_dir && !g.dirs.contains(&parent)
        };
        if reset {
            #[allow(deprecated)]
            let _ = sock.set_linger(Some(std::time::Duration::ZERO));
            drop(sock);
            return;
        }
    }
    enum PutAction {
        None,
        Delay(std::time::Duration, Option<Arc<tokio::sync::Notify>>),
        Hold(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>),
    }
    let put_action = if method == "PUT" && path.ends_with(".chronos") {
        let mut g = st.lock();
        if let Some((dur, notify)) = g.delay_first_put.take() {
            g.in_delayed_put = true;
            PutAction::Delay(dur, notify)
        } else if let Some((started, release)) = g.hold_first_put.take() {
            g.in_delayed_put = true;
            PutAction::Hold(started, release)
        } else {
            if g.in_delayed_put {
                g.requests_during_delay += 1;
            }
            PutAction::None
        }
    } else {
        let mut g = st.lock();
        if g.in_delayed_put {
            g.requests_during_delay += 1;
        }
        PutAction::None
    };
    match put_action {
        PutAction::Delay(dur, notify) => {
            if let Some(n) = notify {
                n.notify_one();
            }
            tokio::time::sleep(dur).await;
            st.lock().in_delayed_put = false;
        }
        PutAction::Hold(started, release) => {
            started.notify_one();
            release.notified().await;
            st.lock().in_delayed_put = false;
        }
        PutAction::None => {}
    }
    let (status, resp_body) = respond(&mut st.lock(), &method, &path, auth.as_deref(), body);
    let head = format!(
        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nContent-Type: application/xml\r\nConnection: close\r\n\r\n",
        resp_body.len()
    );
    let _ = sock.write_all(head.as_bytes()).await;
    let _ = sock.write_all(&resp_body).await;
    let _ = sock.shutdown().await;
}

fn respond(s: &mut FakeState, method: &str, raw_path: &str, auth: Option<&str>, body: Vec<u8>) -> (u16, Vec<u8>) {
    s.requests += 1;
    if let Some(code) = s.reject {
        return (code, Vec::new());
    }
    if let Some(expected) = &s.require_auth {
        if auth != Some(expected.as_str()) {
            return (401, Vec::new());
        }
    }
    let path = percent_decode(raw_path).trim_matches('/').to_string();
    let parent = path.rsplit_once('/').map(|(p, _)| p.to_string()).unwrap_or_default();
    match method {
        "MKCOL" => {
            if s.dirs.contains(&path) {
                (405, Vec::new())
            } else if !s.dirs.contains(&parent) {
                (409, Vec::new())
            } else {
                s.dirs.insert(path);
                (201, Vec::new())
            }
        }
        "PUT" => {
            if !s.dirs.contains(&parent) {
                (409, Vec::new())
            } else {
                s.files.insert(path, body);
                (201, Vec::new())
            }
        }
        "GET" => match s.files.get(&path) {
            Some(b) => (200, b.clone()),
            None => (404, Vec::new()),
        },
        "PROPFIND" => {
            if !s.dirs.contains(&path) {
                return (404, Vec::new());
            }
            let mut xml = String::from("<?xml version=\"1.0\"?><d:multistatus xmlns:d=\"DAV:\">");
            xml.push_str(&format!("<d:response><d:href>/{path}/</d:href></d:response>"));
            let prefix = format!("{path}/");
            for k in s.files.keys() {
                if let Some(rest) = k.strip_prefix(&prefix) {
                    if !rest.contains('/') {
                        xml.push_str(&format!("<d:response><d:href>/{k}</d:href></d:response>"));
                    }
                }
            }
            xml.push_str("</d:multistatus>");
            (207, xml.into_bytes())
        }
        _ => (405, Vec::new()),
    }
}

// ───────────────────────── aparelhos de teste ─────────────────────────

pub(super) struct Dev {
    pub(super) id: &'static str,
    pub(super) db: Arc<Mutex<Connection>>,
    pub(super) ctx: SyncContext,
    pub(super) path: PathBuf,
    pub(super) _gk_dir: Arc<TempDirGuard>,
}

pub(super) fn open_db(device_id: &str) -> (Connection, PathBuf) {
    let path = tmp("db", "sqlite");
    let _ = std::fs::remove_file(&path);
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         CREATE TABLE app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_utc INTEGER NOT NULL);
         CREATE TABLE rules (
            entity_id TEXT PRIMARY KEY, display_name TEXT NOT NULL, daily_quota_seconds INTEGER NOT NULL,
            is_blocked_completely INTEGER NOT NULL DEFAULT 0, mode TEXT NOT NULL, ratchet_locked_until_utc INTEGER,
            updated_at_utc INTEGER NOT NULL, target_type TEXT NOT NULL DEFAULT 'APP', pattern TEXT,
            weekend_quota_seconds INTEGER, schedule_json TEXT, reason TEXT, icon TEXT);
         CREATE TABLE usage_intervals (
            interval_id TEXT PRIMARY KEY, entity_id TEXT NOT NULL, device_id TEXT NOT NULL,
            started_at_utc INTEGER NOT NULL, ended_at_utc INTEGER NOT NULL, synced INTEGER NOT NULL DEFAULT 0,
            FOREIGN KEY (entity_id) REFERENCES rules (entity_id));
         CREATE TABLE open_attempts (
            id TEXT PRIMARY KEY, entity TEXT NOT NULL, rule_id TEXT NOT NULL, kind TEXT NOT NULL,
            ts_utc INTEGER NOT NULL, device_id TEXT NOT NULL);",
    )
    .unwrap();
    crate::db::migrate_sync_tables(&conn).unwrap();
    for (k, v) in [
        ("device_id", device_id),
        ("app_mode", "SELF_CONTROL"),
        ("device_role", "NONE"),
    ] {
        conn.execute(
            "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, 1000)",
            [k, v],
        )
        .unwrap();
    }
    (conn, path)
}

/// Dois aparelhos pareados (mesma GroupKey), cada um com o próprio banco.
pub(super) fn two_devices() -> (Dev, Dev) {
    let gk_dir = Arc::new(TempDirGuard::new("gk"));
    let gk_path = gk_dir.path("group_key.json");
    GroupKeyState::generate_initial().unwrap().save_at(&gk_path).unwrap();
    let ka = DeviceKeys::generate().unwrap();
    let kb = DeviceKeys::generate().unwrap();
    let (ca, pa) = open_db("DEV-A");
    let (cb, pb) = open_db("DEV-B");
    register_paired_device(&ca, "DEV-B", "B", "PEER", &kb.public_keys(), NOW).unwrap();
    register_paired_device(&cb, "DEV-A", "A", "PEER", &ka.public_keys(), NOW).unwrap();
    let mk = |id: &'static str, conn: Connection, path: PathBuf, keys: DeviceKeys| {
        let db = Arc::new(Mutex::new(conn));
        Dev {
            id,
            ctx: SyncContext {
                db: SyncDb::Isolated(Arc::clone(&db)),
                keys,
                live_keys: None,
                group_key_path: gk_path.clone(),
                listen_port: 0,
                on_remote_change: None,
            },
            db,
            path,
            _gk_dir: Arc::clone(&gk_dir),
        }
    };
    (mk("DEV-A", ca, pa, ka), mk("DEV-B", cb, pb, kb))
}

pub(crate) fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

pub(super) fn backend_for(dav: &FakeDav) -> CloudBackend {
    CloudBackend::new(CloudAccount::webdav(&dav.url(), "ana", "pw"), None)
}

fn basic(user: &str, pw: &str) -> String {
    format!("Basic {}", base64_encode(format!("{user}:{pw}").as_bytes()))
}

pub(super) fn add_rule(dev: &Dev, entity: &str, quota: i64) {
    dev.db
        .lock()
        .execute(
            "INSERT OR REPLACE INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern)
             VALUES (?1, ?1, ?2, 'SELF_CONTROL', ?3, 'SITE', ?1)",
            rusqlite::params![entity, quota, NOW],
        )
        .unwrap();
}

pub(super) fn add_usage(dev: &Dev, id: &str, entity: &str, device: &str, start: i64, end: i64) {
    dev.db
        .lock()
        .execute(
            "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
             VALUES (?1, ?2, ?3, ?4, ?5, 0)",
            rusqlite::params![id, entity, device, start, end],
        )
        .unwrap();
}

pub(super) fn usage_secs(dev: &Dev, entity: &str) -> i64 {
    dev.db
        .lock()
        .query_row(
            "SELECT COALESCE(SUM(ended_at_utc - started_at_utc), 0) FROM usage_intervals WHERE entity_id = ?1",
            [entity],
            |r| r.get(0),
        )
        .unwrap()
}

pub(super) fn tamper_kinds_in_local_journal(dev: &Dev) -> Vec<String> {
    let conn = dev.db.lock();
    let mut stmt = conn
        .prepare("SELECT payload_json FROM sync_journal_local WHERE payload_type = 'tamper_event' ORDER BY seq")
        .unwrap();
    stmt.query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .filter_map(Result::ok)
        .filter_map(|j| serde_json::from_str::<serde_json::Value>(&j).ok())
        .filter_map(|v| v["tamper_kind"].as_str().map(str::to_string))
        .collect()
}

pub(super) fn set_config(dev: &Dev, key: &str, value: &str) {
    dev.db
        .lock()
        .execute(
            "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, 1000)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [key, value],
        )
        .unwrap();
}

pub(super) fn cleanup(devs: &[&Dev]) {
    for d in devs {
        let _ = std::fs::remove_file(&d.path);
        let _ = std::fs::remove_file(cloud_lock_path_for_db(&d.path));
    }
}

pub(super) async fn sync(dev: &Dev, be: &CloudBackend, now: i64) -> CloudSyncOutcome {
    cloud_sync_once(&dev.ctx, be, &HashSet::new(), now).await
}

// ───────────────────────────── testes ─────────────────────────────

#[test]
fn two_devices_exchange_batches_only_through_the_cloud() {
    let (a, b) = two_devices();
    add_rule(&a, "yt", 3600);
    add_usage(&a, "iv_a", "yt", "DEV-A", NOW - 500, NOW - 200);
    add_rule(&b, "yt", 3600);
    add_usage(&b, "iv_b", "yt", "DEV-B", NOW - 100, NOW - 40);

    let rt = rt();
    rt.block_on(async {
        let dav = FakeDav::start(Some(basic("ana", "pw"))).await;
        let be = backend_for(&dav);

        let out_a = sync(&a, &be, NOW).await;
        assert!(out_a.ok(), "A: {:?}", out_a.error);
        assert!(out_a.uploaded_entries >= 2, "rule + interval");
        let out_b = sync(&b, &be, NOW + 1).await;
        assert!(out_b.ok(), "B: {:?}", out_b.error);
        assert!(out_b.downloaded_entries >= 2);
        // A ainda não viu o lote do B; sincroniza de novo.
        let out_a2 = sync(&a, &be, NOW + 2).await;
        assert!(out_a2.downloaded_entries >= 1, "A recebe o uso do B");

        assert_eq!(usage_secs(&b, "yt"), 300 + 60, "B uniu o uso dos dois");
        assert_eq!(usage_secs(&a, "yt"), 300 + 60, "A uniu o uso dos dois");

        // Layout `Chronos/<device_id>/<seq_inicial>-<seq_final>.chronos`.
        let names_a = dav.names("DEV-A");
        assert_eq!(names_a.len(), 1);
        assert!(names_a[0].starts_with("1-") && names_a[0].ends_with(".chronos"), "{names_a:?}");
        assert!(!dav.names("DEV-B").is_empty());

        // Idempotente: nada novo, nada reenviado, sem tamper.
        let again = sync(&b, &be, NOW + 3).await;
        assert!(again.ok() && again.uploaded_batches == 0 && again.tamper_kinds.is_empty());
        // Sem credencial correta o servidor recusa (WebDAV exige a senha de app).
        let bad = CloudBackend::new(CloudAccount::webdav(&dav.url(), "ana", "errada"), None);
        assert!(bad.probe().await.is_err());
    });
    cleanup(&[&a, &b]);
}

#[test]
fn deleted_own_batch_is_reuploaded_and_logged_as_tamper() {
    let (a, b) = two_devices();
    add_rule(&a, "yt", 3600);
    add_usage(&a, "iv_a", "yt", "DEV-A", NOW - 500, NOW - 200);
    let rt = rt();
    rt.block_on(async {
        let dav = FakeDav::start(None).await;
        let be = backend_for(&dav);
        assert!(sync(&a, &be, NOW).await.ok());
        let name = dav.names("DEV-A").remove(0);

        dav.delete_file("DEV-A", &name);
        assert!(dav.names("DEV-A").is_empty());
        let out = sync(&a, &be, NOW + 10).await;
        assert!(out.ok(), "{:?}", out.error);
        assert_eq!(out.reuploaded_batches, 1);
        assert_eq!(out.tamper_kinds, vec![TAMPER_FOLDER_WIPED.to_string()]);
        // O lote sumido voltou; o evento de tamper (seq 3) sobe como lote novo.
        assert_eq!(
            dav.names("DEV-A"),
            vec![name, "3-3.chronos".to_string()],
            "o lote voltou à nuvem"
        );
        assert!(tamper_kinds_in_local_journal(&a).contains(&TAMPER_FOLDER_WIPED.to_string()));
        assert!(!out.reserve_engaged, "sem Anti-Burla não há reserva");
        // B lê o lote reenviado normalmente.
        assert!(sync(&b, &be, NOW + 11).await.downloaded_entries >= 2);
    });
    cleanup(&[&a, &b]);
}

#[test]
fn peer_batch_deleted_by_user_is_restored_by_another_device_from_its_copy() {
    let (a, b) = two_devices();
    add_rule(&a, "yt", 3600);
    add_usage(&a, "iv_a", "yt", "DEV-A", NOW - 500, NOW - 200);
    let rt = rt();
    rt.block_on(async {
        let dav = FakeDav::start(None).await;
        let be = backend_for(&dav);
        assert!(sync(&a, &be, NOW).await.ok());
        assert!(sync(&b, &be, NOW + 1).await.downloaded_entries >= 2);
        let original = dav.state.lock().files.clone();
        let name = dav.names("DEV-A").remove(0);

        // Só sobra apagar o lote do A; o A está offline e não pode reenviar.
        dav.delete_file("DEV-A", &name);
        let out = sync(&b, &be, NOW + 20).await;
        assert!(out.ok(), "{:?}", out.error);
        assert_eq!(out.reuploaded_batches, 1, "B reenviou o lote do A da cópia local");
        assert_eq!(out.tamper_kinds.len(), 1);
        assert!(tamper_kinds_in_local_journal(&b).iter().any(|k| k.starts_with("cloud_")));
        // O lote restaurado abre com a GroupKey e leva as mesmas entradas assinadas.
        let restored = dav.state.lock().files.get(&format!("dav/Chronos/DEV-A/{name}")).cloned().unwrap();
        let group = GroupKeyState::load_at(&b.ctx.group_key_path).unwrap().unwrap();
        let batch = crate::sync::open_batch(&group.group_key, Some(group.key_epoch), &restored).unwrap();
        let orig = crate::sync::open_batch(
            &group.group_key,
            Some(group.key_epoch),
            original.get(&format!("dav/Chronos/DEV-A/{name}")).unwrap(),
        )
        .unwrap();
        assert_eq!(batch.entries, orig.entries);
    });
    cleanup(&[&a, &b]);
}

#[test]
fn wiped_cloud_folder_under_anti_cheat_engages_time_reserve_and_never_releases_time() {
    let (a, b) = two_devices();
    add_rule(&a, "yt", 3600);
    set_config(&a, "anti_cheat_mode", "CHALLENGE");
    let rt = rt();
    rt.block_on(async {
        let dav = FakeDav::start(None).await;
        let be = backend_for(&dav);
        assert!(sync(&a, &be, NOW).await.ok());

        dav.wipe_all();
        let out = sync(&a, &be, NOW + 30).await;
        assert!(out.ok(), "{:?}", out.error);
        assert!(out.tamper_kinds.contains(&TAMPER_FOLDER_WIPED.to_string()));
        assert!(out.reserve_engaged, "Anti-Burla ativo + apagamento => reserva de tempo");
        assert!(!dav.names("DEV-A").is_empty(), "o diário foi reenviado");
        let kinds = tamper_kinds_in_local_journal(&a);
        assert!(kinds.contains(&TAMPER_FOLDER_WIPED.to_string()), "{kinds:?}");

        // A reserva só pode apertar: o teto não passa da cota nem do teto anterior.
        let quota = |_: &str| Some(3600);
        let day_start = NOW - 3600;
        let day_end = NOW + 80_000;
        let normal = refresh_reserve_caps(&a.db.lock(), "DEV-A", NOW, day_start, day_end, false, &quota).unwrap();
        let cap_before = *normal.caps.get("yt").expect("2 aparelhos => teto");
        assert!(cap_before <= 3600);
        add_usage(&a, "iv_b", "yt", "DEV-B", NOW - 3000, NOW - 1000);
        let tight = refresh_reserve_caps(&a.db.lock(), "DEV-A", NOW + 31, day_start, day_end, true, &quota).unwrap();
        let cap_after = *tight.caps.get("yt").unwrap();
        assert!(cap_after <= cap_before, "{cap_after} > {cap_before}");
        assert_eq!(apply_reserve_cap(3600, Some(cap_after)), cap_after);
        assert_eq!(load_reserve_caps(&a.db.lock()).caps.get("yt"), Some(&cap_after));
    });
    cleanup(&[&a, &b]);
}

#[test]
fn revoked_credentials_after_success_are_tamper_but_wrong_password_at_connect_is_not() {
    let (a, b) = two_devices();
    add_rule(&a, "yt", 3600);
    set_config(&a, "anti_cheat_mode", "CHALLENGE");
    let rt = rt();
    rt.block_on(async {
        let dav = FakeDav::start(None).await;
        let be = backend_for(&dav);

        // Antes de funcionar uma vez, recusa = senha errada, não apagamento.
        dav.state.lock().reject = Some(401);
        let first = sync(&a, &be, NOW).await;
        assert!(first.unauthorized && first.tamper_kinds.is_empty() && !first.reserve_engaged);

        dav.state.lock().reject = None;
        assert!(sync(&a, &be, NOW + 1).await.ok());

        // Token revogado depois de funcionar = apagamento.
        dav.state.lock().reject = Some(401);
        let out = sync(&a, &be, NOW + 100).await;
        assert!(out.unauthorized);
        assert_eq!(out.tamper_kinds, vec![TAMPER_TOKEN_REVOKED.to_string()]);
        assert!(out.reserve_engaged);
        assert!(out.error.is_some());
        assert!(tamper_kinds_in_local_journal(&a).contains(&TAMPER_TOKEN_REVOKED.to_string()));
        let state = load_state(&a.db.lock());
        assert!(state.last_error.is_some() && state.tamper_count == 1);

        // Voltando a funcionar, a próxima rodada limpa o erro.
        dav.state.lock().reject = None;
        let back = sync(&a, &be, NOW + 200).await;
        assert!(back.ok());
        assert!(load_state(&a.db.lock()).last_error.is_none());
    });
    cleanup(&[&a, &b]);
}

#[test]
fn local_network_preference_skips_download_but_still_uploads() {
    let (a, b) = two_devices();
    add_rule(&a, "yt", 3600);
    add_rule(&b, "yt", 3600);
    add_usage(&b, "iv_b", "yt", "DEV-B", NOW - 100, NOW - 40);
    let rt = rt();
    rt.block_on(async {
        let dav = FakeDav::start(None).await;
        let be = backend_for(&dav);
        assert!(sync(&a, &be, NOW).await.ok());
        let skip = HashSet::from(["DEV-A".to_string()]);
        let out = cloud_sync_once(&b.ctx, &be, &skip, NOW + 1).await;
        assert!(out.ok());
        assert_eq!(out.downloaded_entries, 0, "A já sincronizou pela rede local");
        assert!(out.uploaded_entries >= 1, "mas o B ainda envia à nuvem");
        assert_eq!(remote_journal_head(&b.db.lock(), "DEV-A").unwrap().0, 0);
    });
    cleanup(&[&a, &b]);
}

#[test]
fn disconnect_is_refused_under_anti_cheat_and_for_child_but_allowed_otherwise() {
    let (a, b) = two_devices();
    let gk = a.ctx.group_key_path.clone();
    let acc_path = account_path(&gk);
    save_account(&acc_path, &CloudAccount::webdav("http://x/dav", "u", "p")).unwrap();
    {
        let conn = a.db.lock();
        save_state(&conn, &CloudState { verified: true, ..Default::default() }, NOW).unwrap();
    }

    // Anti-Burla ativo: recusado na camada Rust; conta e estado intactos.
    set_config(&a, "anti_cheat_mode", "CHALLENGE");
    let err = disconnect_account(&a.db.lock(), &a.ctx.keys, &gk, NOW).unwrap_err();
    assert!(matches!(err, SyncError::LooseningRejected { .. }), "{err:?}");
    assert!(load_account(&acc_path).unwrap().is_some());
    assert!(load_state(&a.db.lock()).verified);

    // Filho no modo parental: sempre recusado.
    set_config(&a, "anti_cheat_mode", "OFF");
    set_config(&a, "app_mode", "PARENTAL");
    set_config(&a, "device_role", "CHILD");
    assert!(disconnect_account(&a.db.lock(), &a.ctx.keys, &gk, NOW).is_err());
    assert!(load_account(&acc_path).unwrap().is_some());

    // Uso pessoal sem Anti-Burla: permitido, deixa um evento para os pareados.
    set_config(&a, "app_mode", "SELF_CONTROL");
    set_config(&a, "device_role", "NONE");
    disconnect_account(&a.db.lock(), &a.ctx.keys, &gk, NOW).unwrap();
    assert!(load_account(&acc_path).unwrap().is_none());
    assert_eq!(load_state(&a.db.lock()), CloudState::default());
    assert_eq!(tamper_kinds_in_local_journal(&a), vec![TAMPER_DISCONNECTED.to_string()]);
    cleanup(&[&a, &b]);
}

#[test]
fn reserve_caps_split_the_quota_by_recent_usage_and_skip_solo_groups_and_parents() {
    let (a, b) = two_devices();
    add_rule(&a, "yt", 3600);
    // Nos 7 dias fechados (até ontem): A usou 6000 s e B 2000 s => pesos 3:1, com lote de ontem de B recebido.
    let day_start = NOW - 3600;
    let day_end = day_start + 86_400;
    add_usage(&a, "ia", "yt", "DEV-A", day_start - 90_000, day_start - 84_000);
    let b_batch = {
        use crate::sync::journal::{JournalEntry, JournalPayload, GENESIS_PREV_HASH};
        use crate::sync::packet::SyncBatch;
        let e = JournalEntry::sign(
            &b.ctx.keys,
            "DEV-B",
            1,
            GENESIS_PREV_HASH,
            day_start - 1800,
            false,
            JournalPayload::UsageInterval {
                interval_id: "ib".into(),
                entity_id: "yt".into(),
                started_at_utc: day_start - 90_000,
                ended_at_utc: day_start - 88_000,
            },
        )
        .unwrap();
        SyncBatch::new("DEV-B", 1, vec![e]).unwrap()
    };
    crate::sync::merge::apply_remote_batch(&a.db.lock(), &b_batch, day_start - 1800).unwrap();
    let quota = |_: &str| Some(3600);

    let caps = refresh_reserve_caps(&a.db.lock(), "DEV-A", NOW, day_start, day_end, false, &quota).unwrap();
    assert_eq!(caps.caps.get("yt"), Some(&2700), "75% da cota para o aparelho mais usado");
    assert_eq!(apply_reserve_cap(3600, caps.caps.get("yt").copied()), 2700);

    // Consumo de hoje não altera a parte congelada no dia; effective_reserve_caps aplica o uso local.
    add_usage(&a, "today", "yt", "DEV-A", NOW - 600, NOW - 300);
    let caps = refresh_reserve_caps(&a.db.lock(), "DEV-A", NOW, day_start, day_end, false, &quota).unwrap();
    assert_eq!(caps.shares.get("yt").map(|s| s.share_secs), Some(2700));
    let eff = crate::sync::reserve::effective_reserve_caps(&a.db.lock(), "DEV-A", day_start, day_end, NOW);
    assert_eq!(eff["yt"], 2700);

    // Outro dia = tetos de ontem ignorados em `for_day`.
    assert!(load_reserve_caps(&a.db.lock()).for_day(day_start + 86_400).is_empty());

    // Aparelho do responsável não recebe teto; sozinho no grupo também não.
    set_config(&a, "device_role", "PARENT");
    let none = refresh_reserve_caps(&a.db.lock(), "DEV-A", NOW, day_start, day_end, false, &quota).unwrap();
    assert!(none.caps.is_empty());
    set_config(&a, "device_role", "NONE");
    a.db.lock().execute("DELETE FROM paired_devices", []).unwrap();
    a.db.lock().execute("DELETE FROM app_config WHERE key = 'sync_reserve_caps'", []).unwrap();
    let solo = refresh_reserve_caps(&a.db.lock(), "DEV-A", NOW, day_start, day_end, false, &quota).unwrap();
    assert!(solo.caps.is_empty());
    cleanup(&[&a, &b]);
}

#[test]
fn sync4_cloud_registry_drops_removed_device_from_reserve_split() {
    use crate::sync::registry::{create_group, join_group, GROUP_FOLDER};
    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let backend = backend_for(&dav);
    let a = fresh_device("DEV-A");
    let w = fresh_device("DEV-W");
    let old = fresh_device("DEV-45F2");

    rt.block_on(create_group(&a.ctx, &backend, "segredo-123", NOW - 100)).unwrap();
    rt.block_on(join_group(&w.ctx, &backend, "segredo-123", NOW - 90)).unwrap();
    rt.block_on(join_group(&old.ctx, &backend, "segredo-123", NOW - 80)).unwrap();
    assert!(rt.block_on(cloud_sync_once(&a.ctx, &backend, &HashSet::new(), NOW - 70)).ok());
    assert!(rt.block_on(cloud_sync_once(&w.ctx, &backend, &HashSet::new(), NOW - 60)).ok());

    // Regra com escopo [DEV-A, DEV-W, DEV-45F2], mas DEV-45F2 é removido da nuvem.
    for dev in [&a, &w] {
        dev.db.lock().execute(
            "INSERT OR REPLACE INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern, device_scope_json)
             VALUES ('g', 'Nuvem QA', 3600, 'SELF_CONTROL', ?1, 'GROUP', NULL, '[\"DEV-A\",\"DEV-W\",\"DEV-45F2\"]')",
            [NOW - 50],
        ).unwrap();
    }
    dav.delete_file(GROUP_FOLDER, "dev-DEV-45F2.chronos");
    assert!(rt.block_on(cloud_sync_once(&a.ctx, &backend, &HashSet::new(), NOW - 10)).ok());
    assert!(rt.block_on(cloud_sync_once(&w.ctx, &backend, &HashSet::new(), NOW - 5)).ok());

    let day_start = NOW - 3600;
    let day_end = day_start + 86_400;
    let caps_a = crate::sync::reserve::effective_reserve_caps(&a.db.lock(), "DEV-A", day_start, day_end, NOW);
    let caps_w = crate::sync::reserve::effective_reserve_caps(&w.db.lock(), "DEV-W", day_start, day_end, NOW);
    assert_eq!(caps_a.get("g"), Some(&1800));
    assert_eq!(caps_w.get("g"), Some(&1800));

    for d in [a, w, old] {
        let _ = std::fs::remove_file(&d.path);
        let _ = std::fs::remove_file(&d.ctx.group_key_path);
    }
}

#[test]
fn batch_names_roundtrip_and_reject_garbage() {
    let be = CloudBackend::new(CloudAccount::webdav("http://h/remote.php/dav/files/ana", "u", "p"), None);
    assert_eq!(be.provider(), "webdav");
    assert_eq!(parse_batch_name("12-34.chronos"), Some((12, 34)));
    assert_eq!(parse_batch_name("34-12.chronos"), None);
    assert_eq!(parse_batch_name("x.chronos"), None);
    assert_eq!(batch_name(1, 9), "1-9.chronos");
}

// ───────────── provedores OAuth: servidor falso de Google Drive + Graph (OneDrive) + Dropbox ─────────────

#[derive(Default)]
struct ApiState {
    /// Drive: id -> (nome, conteúdo).
    drive: BTreeMap<String, (String, Vec<u8>)>,
    next_id: u64,
    /// OneDrive / Dropbox: "<pasta>/<nome>" -> conteúdo.
    graph: BTreeMap<String, Vec<u8>>,
    dropbox: BTreeMap<String, Vec<u8>>,
    /// Token aceito; qualquer outro = 401.
    valid_token: String,
    refreshes: usize,
    /// O link pré-assinado do OneDrive recebeu Authorization (não pode).
    leaked_auth_on_download: bool,
    port: u16,
    force_status: Option<u16>,
    /// Corpo devolvido junto com `force_status`.
    force_body: String,
    /// Resposta forçada só na renovação do token.
    token_status: Option<u16>,
}

#[derive(Clone)]
struct FakeApi {
    port: u16,
    state: Arc<Mutex<ApiState>>,
}

impl FakeApi {
    async fn start() -> FakeApi {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = Arc::new(Mutex::new(ApiState {
            valid_token: "tok-1".into(),
            port,
            ..Default::default()
        }));
        let st = Arc::clone(&state);
        tokio::spawn(async move {
            loop {
                let Ok((sock, _)) = listener.accept().await else { break };
                tokio::spawn(api_conn(sock, Arc::clone(&st)));
            }
        });
        FakeApi { port, state }
    }

    fn endpoints(&self) -> super::backend::Endpoints {
        let base = format!("http://127.0.0.1:{}", self.port);
        super::backend::Endpoints {
            drive_api: format!("{base}/gd"),
            drive_upload: format!("{base}/gd"),
            graph_approot: format!("{base}/graph/approot"),
            dropbox_api: format!("{base}/dbx"),
            dropbox_content: format!("{base}/dbxc"),
            token_url: format!("{base}/token"),
            client: Some(super::account::OAuthClient {
                client_id: "cid".into(),
                client_secret: String::new(),
            }),
            disable_embedded_client: false,
        }
    }

    /// Nomes `*.chronos` guardados para um aparelho, independente do provedor.
    fn names(&self, provider: &str, dev: &str) -> Vec<String> {
        let s = self.state.lock();
        let mut v: Vec<String> = match provider {
            "gdrive" => s
                .drive
                .values()
                .filter_map(|(n, _)| n.strip_prefix(&format!("{dev}__")).map(str::to_string))
                .collect(),
            "onedrive" => s
                .graph
                .keys()
                .filter_map(|k| k.strip_prefix(&format!("{dev}/")).map(str::to_string))
                .collect(),
            _ => s
                .dropbox
                .keys()
                .filter_map(|k| k.strip_prefix(&format!("/{dev}/")).map(str::to_string))
                .collect(),
        };
        v.sort();
        v
    }

    fn delete(&self, provider: &str, dev: &str, name: &str) {
        let mut s = self.state.lock();
        match provider {
            "gdrive" => {
                let full = format!("{dev}__{name}");
                s.drive.retain(|_, (n, _)| *n != full);
            }
            "onedrive" => {
                s.graph.remove(&format!("{dev}/{name}"));
            }
            _ => {
                s.dropbox.remove(&format!("/{dev}/{name}"));
            }
        }
    }
}

fn query_param(path: &str, key: &str) -> Option<String> {
    let q = path.split_once('?')?.1;
    q.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == key).then(|| percent_decode(&v.replace('+', " ")))
    })
}

async fn api_conn(mut sock: TcpStream, st: Arc<Mutex<ApiState>>) {
    let mut buf = Vec::new();
    let mut tmpbuf = [0u8; 8192];
    let header_end = loop {
        let n = sock.read(&mut tmpbuf).await.unwrap_or(0);
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&tmpbuf[..n]);
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p + 4;
        }
    };
    let (method, path, headers) = {
        let mut hs = [httparse::EMPTY_HEADER; 32];
        let mut req = httparse::Request::new(&mut hs);
        let _ = req.parse(&buf[..header_end]);
        let headers: BTreeMap<String, String> = req
            .headers
            .iter()
            .map(|h| (h.name.to_ascii_lowercase(), String::from_utf8_lossy(h.value).to_string()))
            .collect();
        (
            req.method.unwrap_or("").to_string(),
            req.path.unwrap_or("/").to_string(),
            headers,
        )
    };
    let content_len = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0usize);
    let mut body = buf[header_end..].to_vec();
    while body.len() < content_len {
        let n = sock.read(&mut tmpbuf).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmpbuf[..n]);
    }
    let (status, extra, resp_body) = api_respond(&mut st.lock(), &method, &path, &headers, body);
    let head = format!(
        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nContent-Type: application/json\r\n{extra}Connection: close\r\n\r\n",
        resp_body.len()
    );
    let _ = sock.write_all(head.as_bytes()).await;
    let _ = sock.write_all(&resp_body).await;
    let _ = sock.shutdown().await;
}

fn api_respond(
    s: &mut ApiState,
    method: &str,
    raw: &str,
    headers: &BTreeMap<String, String>,
    body: Vec<u8>,
) -> (u16, String, Vec<u8>) {
    let path_only = raw.split('?').next().unwrap_or(raw).to_string();
    let path = percent_decode(&path_only);
    let ok = |b: serde_json::Value| (200u16, String::new(), b.to_string().into_bytes());
    if let Some(code) = s.force_status {
        return (code, String::new(), s.force_body.clone().into_bytes());
    }

    // Renovação do token (form urlencoded).
    if path == "/token" {
        if let Some(code) = s.token_status {
            return (code, String::new(), Vec::new());
        }
        let form = String::from_utf8_lossy(&body).to_string();
        if form.contains("grant_type=refresh_token") && form.contains("refresh_token=ref-ok") {
            s.refreshes += 1;
            s.valid_token = format!("tok-{}", s.refreshes + 1);
            let t = s.valid_token.clone();
            return ok(serde_json::json!({"access_token": t, "expires_in": 3600}));
        }
        return (400, String::new(), br#"{"error":"invalid_grant"}"#.to_vec());
    }
    // Link pré-assinado do OneDrive: sem Authorization.
    if let Some(rest) = path.strip_prefix("/dl/") {
        if headers.contains_key("authorization") {
            s.leaked_auth_on_download = true;
        }
        return match s.graph.get(rest) {
            Some(b) => (200, String::new(), b.clone()),
            None => (404, String::new(), Vec::new()),
        };
    }
    let expected = format!("Bearer {}", s.valid_token);
    if headers.get("authorization") != Some(&expected) {
        return (401, String::new(), Vec::new());
    }

    // ── Google Drive ──
    if path == "/gd/drive/v3/files" && method == "GET" {
        assert_eq!(query_param(raw, "spaces").as_deref(), Some("appDataFolder"));
        let q = query_param(raw, "q").unwrap_or_default();
        let exact = q
            .split_once("name = '")
            .and_then(|(_, r)| r.split_once('\''))
            .map(|(n, _)| n.to_string());
        let files: Vec<serde_json::Value> = s
            .drive
            .iter()
            .filter(|(_, (n, _))| exact.as_ref().is_none_or(|e| e == n))
            .map(|(id, (n, _))| serde_json::json!({"id": id, "name": n}))
            .collect();
        return ok(serde_json::json!({ "files": files }));
    }
    if path == "/gd/upload/drive/v3/files" && method == "POST" {
        assert_eq!(query_param(raw, "uploadType").as_deref(), Some("multipart"));
        let ct = headers.get("content-type").cloned().unwrap_or_default();
        let boundary = ct.split("boundary=").nth(1).unwrap_or("").to_string();
        let text = body.clone();
        let sep = format!("--{boundary}").into_bytes();
        let parts: Vec<&[u8]> = split_bytes(&text, &sep);
        // parts[1] = metadados, parts[2] = conteúdo.
        let meta_part = parts.get(1).copied().unwrap_or_default();
        let data_part = parts.get(2).copied().unwrap_or_default();
        let after_headers = |p: &[u8]| -> Vec<u8> {
            let i = p.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4).unwrap_or(0);
            let mut v = p[i..].to_vec();
            if v.ends_with(b"\r\n") {
                v.truncate(v.len() - 2);
            }
            v
        };
        let meta: serde_json::Value = serde_json::from_slice(&after_headers(meta_part)).unwrap();
        assert_eq!(meta["parents"][0], "appDataFolder");
        let name = meta["name"].as_str().unwrap().to_string();
        s.next_id += 1;
        let id = format!("id{}", s.next_id);
        s.drive.insert(id.clone(), (name, after_headers(data_part)));
        return ok(serde_json::json!({ "id": id }));
    }
    if let Some(id) = path.strip_prefix("/gd/upload/drive/v3/files/") {
        if method == "PATCH" {
            return match s.drive.get_mut(id) {
                Some(f) => {
                    f.1 = body;
                    ok(serde_json::json!({ "id": id }))
                }
                None => (404, String::new(), Vec::new()),
            };
        }
    }
    if let Some(id) = path.strip_prefix("/gd/drive/v3/files/") {
        if method == "GET" && query_param(raw, "alt").as_deref() == Some("media") {
            return match s.drive.get(id) {
                Some((_, b)) => (200, String::new(), b.clone()),
                None => (404, String::new(), Vec::new()),
            };
        }
    }

    // ── OneDrive (Graph, approot) ──
    if let Some(rest) = path.strip_prefix("/graph/approot:/") {
        if let Some(dev) = rest.strip_suffix(":/children") {
            let prefix = format!("{dev}/");
            let value: Vec<serde_json::Value> = s
                .graph
                .keys()
                .filter_map(|k| k.strip_prefix(&prefix))
                .map(|n| serde_json::json!({ "name": n }))
                .collect();
            if value.is_empty() {
                return (404, String::new(), br#"{"error":{"code":"itemNotFound"}}"#.to_vec());
            }
            return ok(serde_json::json!({ "value": value }));
        }
        if let Some(item) = rest.strip_suffix(":/content") {
            return match method {
                "PUT" => {
                    s.graph.insert(item.to_string(), body);
                    (201, String::new(), b"{}".to_vec())
                }
                "GET" if s.graph.contains_key(item) => (
                    302,
                    format!("Location: http://127.0.0.1:{}/dl/{item}\r\n", s.port),
                    Vec::new(),
                ),
                _ => (404, String::new(), Vec::new()),
            };
        }
    }

    // ── Dropbox ──
    let arg = || -> serde_json::Value {
        headers
            .get("dropbox-api-arg")
            .and_then(|a| serde_json::from_str(a).ok())
            .unwrap_or_default()
    };
    match path.as_str() {
        "/dbx/2/files/list_folder" => {
            let req: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            let folder = format!("{}/", req["path"].as_str().unwrap_or(""));
            let entries: Vec<serde_json::Value> = s
                .dropbox
                .keys()
                .filter_map(|k| k.strip_prefix(&folder))
                .map(|n| serde_json::json!({ ".tag": "file", "name": n }))
                .collect();
            if entries.is_empty() {
                return (409, String::new(), br#"{"error_summary":"path/not_found/"}"#.to_vec());
            }
            ok(serde_json::json!({ "entries": entries, "has_more": false, "cursor": "c" }))
        }
        "/dbxc/2/files/upload" => {
            let a = arg();
            assert_eq!(a["mode"], "overwrite");
            s.dropbox.insert(a["path"].as_str().unwrap().to_string(), body);
            ok(serde_json::json!({ "name": "x" }))
        }
        "/dbxc/2/files/download" => match s.dropbox.get(arg()["path"].as_str().unwrap_or("")) {
            Some(b) => (200, String::new(), b.clone()),
            None => (409, String::new(), br#"{"error_summary":"path/not_found/"}"#.to_vec()),
        },
        _ => (404, String::new(), Vec::new()),
    }
}

fn split_bytes<'a>(hay: &'a [u8], sep: &[u8]) -> Vec<&'a [u8]> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i + sep.len() <= hay.len() {
        if &hay[i..i + sep.len()] == sep {
            out.push(&hay[start..i]);
            i += sep.len();
            start = i;
        } else {
            i += 1;
        }
    }
    out.push(&hay[start..]);
    out
}

fn oauth_backend(api: &FakeApi, provider: &str, access: &str, expires_at: i64) -> CloudBackend {
    let account = CloudAccount {
        provider: provider.into(),
        label: provider.into(),
        access_token: access.into(),
        refresh_token: "ref-ok".into(),
        expires_at_utc: expires_at,
        ..Default::default()
    };
    CloudBackend::with_endpoints(account, None, api.endpoints())
}

/// Mesmo roteiro para cada provedor: troca entre dois aparelhos, lote apagado reenviado (tamper),
/// acesso revogado depois de funcionar = tamper.
fn exercise_oauth_provider(provider: &'static str) {
    let (a, b) = two_devices();
    add_rule(&a, "yt", 3600);
    add_usage(&a, "iv_a", "yt", "DEV-A", NOW - 500, NOW - 200);
    add_rule(&b, "yt", 3600);
    add_usage(&b, "iv_b", "yt", "DEV-B", NOW - 100, NOW - 40);
    let rt = rt();
    rt.block_on(async {
        let api = FakeApi::start().await;
        let be = oauth_backend(&api, provider, "tok-1", 0);
        assert!(be.probe().await.is_ok(), "{provider}: probe");

        let out = sync(&a, &be, NOW).await;
        assert!(out.ok(), "{provider} A: {:?}", out.error);
        assert!(sync(&b, &be, NOW + 1).await.ok());
        let out = sync(&a, &be, NOW + 2).await;
        assert!(out.ok(), "{provider} A2: {:?}", out.error);
        assert_eq!(usage_secs(&a, "yt"), 360, "{provider}: A uniu o uso dos dois");
        assert_eq!(usage_secs(&b, "yt"), 360, "{provider}: B uniu o uso dos dois");
        let names = api.names(provider, "DEV-A");
        assert!(!names.is_empty() && names.iter().all(|n| n.ends_with(".chronos")), "{names:?}");

        // Um lote apagado no provedor volta na próxima rodada e vira tamper.
        api.delete(provider, "DEV-A", &names[0]);
        let out = sync(&a, &be, NOW + 3).await;
        assert!(out.ok(), "{provider}: {:?}", out.error);
        assert_eq!(out.reuploaded_batches, 1, "{provider}");
        // Único lote do aparelho apagado = pasta zerada (`cloud_folder_wiped`).
        assert!(
            out.tamper_kinds.iter().any(|k| k == TAMPER_BATCH_MISSING || k == TAMPER_FOLDER_WIPED),
            "{:?}",
            out.tamper_kinds
        );
        assert!(api.names(provider, "DEV-A").contains(&names[0]));

        // Token vencido: renova com o refresh_token e continua.
        let expired = oauth_backend(&api, provider, "tok-velho", 1);
        let out = sync(&b, &expired, NOW + 4).await;
        assert!(out.ok(), "{provider} renovação: {:?}", out.error);
        assert_eq!(api.state.lock().refreshes, 1);
        assert!(expired.account_snapshot().access_token.starts_with("tok-"));

        // Acesso revogado no provedor depois de funcionar = tamper (não é só erro de rede).
        {
            let mut s = api.state.lock();
            s.valid_token = "revogado".into();
            s.token_status = Some(400); // revogado de verdade: a renovação também é recusada
        }
        let out = sync(&a, &be, NOW + 5).await;
        assert!(out.unauthorized, "{provider}");
        assert!(out.tamper_kinds.contains(&TAMPER_TOKEN_REVOKED.to_string()), "{:?}", out.tamper_kinds);

        assert!(!api.state.lock().leaked_auth_on_download, "token vazou para o link pré-assinado");
    });
    cleanup(&[&a, &b]);
}

#[test]
fn google_drive_appdata_roundtrip_reupload_refresh_and_revocation() {
    exercise_oauth_provider("gdrive");
}

#[test]
fn onedrive_approot_roundtrip_reupload_refresh_and_revocation() {
    exercise_oauth_provider("onedrive");
}

#[test]
fn dropbox_app_folder_roundtrip_reupload_refresh_and_revocation() {
    exercise_oauth_provider("dropbox");
}

// ───────────────────────── MULTI M1: grupo pela senha ─────────────────────────

pub(super) fn fresh_device(id: &'static str) -> Dev {
    let gk_dir = Arc::new(TempDirGuard::new("gk_fresh"));
    let gk_path = gk_dir.path("group_key.json");
    let (conn, path) = open_db(id);
    let db = Arc::new(Mutex::new(conn));
    Dev {
        id,
        ctx: SyncContext {
            db: SyncDb::Isolated(Arc::clone(&db)),
            keys: DeviceKeys::generate().unwrap(),
            live_keys: None,
            group_key_path: gk_path,
            listen_port: 0,
            on_remote_change: None,
        },
        db,
        path,
        _gk_dir: gk_dir,
    }
}

#[test]
fn multi_m1_create_group_join_with_password_and_sync_rules_over_cloud() {
    use crate::sync::registry::{cloud_has_group, create_group, join_group, known_devices, CFG_DEVICE_KIND};
    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let backend = backend_for(&dav);
    let a = fresh_device("DEV-A");
    let b = fresh_device("DEV-B");
    set_config(&a, CFG_DEVICE_KIND, "desktop");
    set_config(&b, CFG_DEVICE_KIND, "phone");

    // Sem grupo: B não tem como entrar.
    assert!(!rt.block_on(cloud_has_group(&backend)).unwrap());
    assert!(rt.block_on(join_group(&b.ctx, &backend, "segredo-123", NOW)).is_err());

    // Senha curta recusada; A cria o grupo.
    assert!(rt.block_on(create_group(&a.ctx, &backend, "123", NOW)).is_err());
    rt.block_on(create_group(&a.ctx, &backend, "segredo-123", NOW)).unwrap();
    assert!(rt.block_on(cloud_has_group(&backend)).unwrap());
    // Grupo já existe: criar de novo é recusado.
    assert!(rt.block_on(create_group(&b.ctx, &backend, "outra-senha", NOW)).is_err());

    // Senha errada não entra e não grava chave.
    let err = rt.block_on(join_group(&b.ctx, &backend, "errada-999", NOW)).unwrap_err();
    assert!(matches!(err, SyncError::Unauthorized(_)), "{err:?}");
    assert!(GroupKeyState::load_at(&b.ctx.group_key_path).unwrap().is_none());

    // Senha certa: B entra e já enxerga A.
    let added = rt.block_on(join_group(&b.ctx, &backend, "segredo-123", NOW + 5)).unwrap();
    assert_eq!(added, 1);
    let b_devices = known_devices(&b.db.lock()).unwrap();
    assert!(b_devices.iter().any(|d| d.0 == "DEV-A" && d.2 == "desktop" && !d.4));
    assert!(b_devices.iter().any(|d| d.0 == "DEV-B" && d.2 == "phone" && d.4));

    // A descobre B na próxima rodada e a regra de A chega a B só pela nuvem.
    add_rule(&a, "reddit.com", 1800);
    let out_a = rt.block_on(cloud_sync_once(&a.ctx, &backend, &HashSet::new(), NOW + 10));
    assert!(out_a.ok(), "{:?}", out_a.error);
    assert_eq!(out_a.new_devices, 1);
    let out_b = rt.block_on(cloud_sync_once(&b.ctx, &backend, &HashSet::new(), NOW + 20));
    assert!(out_b.ok(), "{:?}", out_b.error);
    let quota: i64 = b
        .db
        .lock()
        .query_row("SELECT daily_quota_seconds FROM rules WHERE entity_id = 'reddit.com'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(quota, 1800);

    // B renomeia A ("PC do quarto", notebook): A aplica em si e republica o registro.
    crate::sync::registry::label_device(&b.db.lock(), &b.ctx.keys, "DEV-A", Some("PC do quarto"), Some("laptop"), NOW + 30).unwrap();
    assert!(rt.block_on(cloud_sync_once(&b.ctx, &backend, &HashSet::new(), NOW + 31)).ok());
    assert!(rt.block_on(cloud_sync_once(&a.ctx, &backend, &HashSet::new(), NOW + 32)).ok());
    let a_self = known_devices(&a.db.lock()).unwrap().into_iter().find(|d| d.4).unwrap();
    assert_eq!((a_self.1.as_str(), a_self.2.as_str()), ("PC do quarto", "laptop"));
    // Tipo inválido recusado.
    assert!(crate::sync::registry::label_device(&b.db.lock(), &b.ctx.keys, "DEV-A", None, Some("geladeira"), NOW + 33).is_err());

    // O registro na nuvem é cifrado: o nome do aparelho não aparece em texto.
    let raw = dav.state.lock().files.iter().filter(|(k, _)| k.contains("_group/dev-")).map(|(_, v)| v.clone()).collect::<Vec<_>>();
    assert_eq!(raw.len(), 2);
    assert!(raw.iter().all(|v| !String::from_utf8_lossy(v).contains("DEV-")));

    for d in [a, b] {
        let _ = std::fs::remove_file(&d.path);
        let _ = std::fs::remove_file(&d.ctx.group_key_path);
    }
}

#[test]
fn multi_m1_stale_key_from_old_pairing_is_not_membership_until_join() {
    // Aparelho com chave que sobrou de um pareamento antigo (S2): não pode se achar "no grupo" da
    // nuvem nem publicar um registro que o grupo não lê; entra com a senha e vira membro.
    use crate::sync::registry::{cloud_group_membership, create_group, join_group, known_devices};
    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let backend = backend_for(&dav);
    let a = fresh_device("DEV-A");
    let w = fresh_device("DEV-W");
    GroupKeyState::generate_initial().unwrap().save_at(&w.ctx.group_key_path).unwrap();

    rt.block_on(create_group(&a.ctx, &backend, "segredo-123", NOW)).unwrap();
    assert_eq!(rt.block_on(cloud_group_membership(&a.ctx, &backend)).unwrap(), (true, true));
    assert_eq!(rt.block_on(cloud_group_membership(&w.ctx, &backend)).unwrap(), (true, false));

    // A rodada da nuvem de W não publica o registro com a chave errada.
    let out_w = rt.block_on(cloud_sync_once(&w.ctx, &backend, &HashSet::new(), NOW + 5));
    assert!(out_w.ok(), "{:?}", out_w.error);
    let recs = dav.state.lock().files.keys().filter(|k| k.contains("_group/dev-")).count();
    assert_eq!(recs, 1, "só o registro de A");

    // Com a senha, W entra (a chave antiga é trocada pela do grupo) e os dois se enxergam.
    assert_eq!(rt.block_on(join_group(&w.ctx, &backend, "segredo-123", NOW + 10)).unwrap(), 1);
    assert_eq!(rt.block_on(cloud_group_membership(&w.ctx, &backend)).unwrap(), (true, true));
    assert!(rt.block_on(cloud_sync_once(&a.ctx, &backend, &HashSet::new(), NOW + 20)).ok());
    assert!(known_devices(&a.db.lock()).unwrap().iter().any(|d| d.0 == "DEV-W"));

    for d in [a, w] {
        let _ = std::fs::remove_file(&d.path);
        let _ = std::fs::remove_file(&d.ctx.group_key_path);
    }
}

#[test]
fn webdav_put_recreates_missing_folder_when_server_resets_instead_of_409() {
    // Windows: o servidor recusa o PUT sem ler o corpo e o reset do TCP apaga o 409; o cliente só
    // via "os error 10054" e a pasta do aparelho nunca era criada.
    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    dav.state.lock().reset_put_missing_dir = true;
    let backend = backend_for(&dav);
    rt.block_on(backend.put("DEV-W", "1-1.chronos", vec![7u8; 4096])).expect("PUT depois de recriar a pasta");
    assert_eq!(dav.names("DEV-W"), vec!["1-1.chronos".to_string()]);
}

#[test]
fn multi_6_reset_rotates_identity_and_revoked_old_peer_stays_hidden() {
    use crate::sync::merge::{list_paired_devices, local_device_id_from_conn, revoke_paired_device};
    use crate::sync::registry::{create_group, join_group, known_devices};
    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let backend = backend_for(&dav);
    let mut a = fresh_device("DEV-A");
    let b = fresh_device("DEV-B");

    // A e B entram no grupo e B recebe a regra inicial de A.
    rt.block_on(create_group(&a.ctx, &backend, "segredo-123", NOW)).unwrap();
    rt.block_on(join_group(&b.ctx, &backend, "segredo-123", NOW + 1)).unwrap();
    add_rule(&a, "youtube.com", 1800);
    assert!(rt.block_on(cloud_sync_once(&a.ctx, &backend, &HashSet::new(), NOW + 2)).ok());
    assert!(rt.block_on(cloud_sync_once(&b.ctx, &backend, &HashSet::new(), NOW + 3)).ok());
    let q1: i64 = b
        .db
        .lock()
        .query_row("SELECT daily_quota_seconds FROM rules WHERE entity_id = 'youtube.com'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(q1, 1800);

    // A faz reset (chama a função real de banco + apaga chave do grupo + gera chaves novas).
    let new_id_a = crate::db::reset_onboarding_conn(&a.db.lock()).unwrap();
    assert_ne!(new_id_a, "DEV-A");
    assert!(new_id_a.starts_with("DEV-") && new_id_a.len() == 12, "id={new_id_a}");
    let _ = std::fs::remove_file(&a.ctx.group_key_path);
    a.ctx.keys = DeviceKeys::generate().unwrap();
    assert!(GroupKeyState::load_at(&a.ctx.group_key_path).unwrap().is_none());
    assert_eq!(load_state(&a.db.lock()), CloudState::default());
    assert_eq!(local_device_id_from_conn(&a.db.lock()), new_id_a);

    // A entra no grupo de novo com a senha e cria regra nova -> B recebe pelo id novo.
    rt.block_on(join_group(&a.ctx, &backend, "segredo-123", NOW + 10)).unwrap();
    add_rule(&a, "reddit.com", 900);
    let out_a2 = rt.block_on(cloud_sync_once(&a.ctx, &backend, &HashSet::new(), NOW + 11));
    assert!(out_a2.ok(), "{:?}", out_a2.error);
    let out_b2 = rt.block_on(cloud_sync_once(&b.ctx, &backend, &HashSet::new(), NOW + 12));
    assert!(out_b2.ok(), "{:?}", out_b2.error);
    assert!(out_b2.warnings.is_empty(), "{:?}", out_b2.warnings);
    let q2: i64 = b
        .db
        .lock()
        .query_row("SELECT daily_quota_seconds FROM rules WHERE entity_id = 'reddit.com'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(q2, 900);

    // B enxerga o id novo e o id antigo de A; depois de remover o id antigo, ele não volta.
    let devs_before = known_devices(&b.db.lock()).unwrap();
    assert!(devs_before.iter().any(|d| d.0 == new_id_a));
    assert!(devs_before.iter().any(|d| d.0 == "DEV-A"));
    assert!(revoke_paired_device(&b.db.lock(), "DEV-A").unwrap());
    assert!(!known_devices(&b.db.lock()).unwrap().iter().any(|d| d.0 == "DEV-A"));

    // Nova rodada lê _group/dev-DEV-A.chronos da nuvem, mas não pode reativar o par revogado.
    let out_b3 = rt.block_on(cloud_sync_once(&b.ctx, &backend, &HashSet::new(), NOW + 15));
    assert!(out_b3.ok(), "{:?}", out_b3.error);
    assert!(!known_devices(&b.db.lock()).unwrap().iter().any(|d| d.0 == "DEV-A"));
    assert!(list_paired_devices(&b.db.lock()).unwrap().iter().any(|p| p.device_id == "DEV-A" && p.revoked));

    for d in [a, b] {
        let _ = std::fs::remove_file(&d.path);
        let _ = std::fs::remove_file(&d.ctx.group_key_path);
    }
}

#[test]
fn multi_7_cloud_warnings_saved_and_equivocation_has_friendly_hint() {
    use crate::sync::registry::{create_group, join_group, label_device};
    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let backend = backend_for(&dav);
    let a = fresh_device("DEV-A");
    let b = fresh_device("DEV-B");

    rt.block_on(create_group(&a.ctx, &backend, "segredo-123", NOW)).unwrap();
    rt.block_on(join_group(&b.ctx, &backend, "segredo-123", NOW + 1)).unwrap();
    label_device(&b.db.lock(), &b.ctx.keys, "DEV-A", Some("PC da sala"), None, NOW + 2).unwrap();
    add_rule(&a, "youtube.com", 1800);
    assert!(rt.block_on(cloud_sync_once(&a.ctx, &backend, &HashSet::new(), NOW + 3)).ok());
    assert!(rt.block_on(cloud_sync_once(&b.ctx, &backend, &HashSet::new(), NOW + 4)).ok());

    // Simula aparelho A antigo sem trocar de id: apaga diário local de A e grava seq 1 conflitante.
    {
        let conn = a.db.lock();
        conn.execute("DELETE FROM sync_journal_local", []).unwrap();
        conn.execute("DELETE FROM sync_outbox_rules", []).unwrap();
    }
    add_rule(&a, "twitch.tv", 600);
    {
        let mut st = load_state(&a.db.lock());
        st.own_uploaded.clear();
        save_state(&a.db.lock(), &st, NOW + 5).unwrap();
    }
    assert!(rt.block_on(cloud_sync_once(&a.ctx, &backend, &HashSet::new(), NOW + 6)).ok());
    // Substitui o lote 1-1 antigo de A na nuvem pelo lote novo conflitante.
    let out_b = rt.block_on(cloud_sync_once(&b.ctx, &backend, &HashSet::new(), NOW + 7));
    assert!(out_b.ok());
    assert!(!out_b.warnings.is_empty());
    let w = &out_b.warnings[0];
    assert!(w.contains("PC da sala") && w.contains("DEV-A"), "aviso={w}");
    assert!(w.contains("peça para ele sair e entrar de novo no grupo"), "aviso={w}");
    let st_b = load_state(&b.db.lock());
    assert_eq!(st_b.last_warnings, out_b.warnings);

    // Mais de 5 avisos na rodada -> salvo no máximo 5 em CloudState.last_warnings.
    for i in 1..=6 {
        let id = format!("DEV-FAKE{i}");
        let k = DeviceKeys::generate().unwrap();
        crate::sync::merge::register_paired_device(&b.db.lock(), &id, &id, "PEER", &k.public_keys(), NOW).unwrap();
        // Pasta do par não existe + marcada como vista antes, ou erro de lista/lacuna:
        // força erro de GET colocando arquivo corrompido na nuvem para cada par.
        rt.block_on(backend.put(&id, "1-1.chronos", b"lixo".to_vec())).unwrap();
    }
    let out_many = rt.block_on(cloud_sync_once(&b.ctx, &backend, &HashSet::new(), NOW + 8));
    assert!(out_many.warnings.len() >= 6, "len={}", out_many.warnings.len());
    let st_many = load_state(&b.db.lock());
    assert_eq!(st_many.last_warnings.len(), 5);
    assert_eq!(st_many.last_warnings, out_many.warnings[..5]);

    for d in [a, b] {
        let _ = std::fs::remove_file(&d.path);
        let _ = std::fs::remove_file(&d.ctx.group_key_path);
    }
}

#[test]
fn multi_8_rename_peer_persists_across_cloud_rounds_before_peer_syncs() {
    use crate::sync::registry::{
        create_group, join_group, known_devices, label_device, open_record, CFG_DEVICE_KIND,
        CFG_DEVICE_NAME_USER,
    };
    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let backend = backend_for(&dav);
    let a = fresh_device("DEV-A");
    let b = fresh_device("DEV-B");
    set_config(&a, CFG_DEVICE_NAME_USER, "Nome Antigo");
    set_config(&a, CFG_DEVICE_KIND, "desktop");

    rt.block_on(create_group(&a.ctx, &backend, "segredo-123", NOW)).unwrap();
    rt.block_on(join_group(&b.ctx, &backend, "segredo-123", NOW + 1)).unwrap();

    // B renomeia A e troca o tipo em T0 (NOW + 10).
    label_device(&b.db.lock(), &b.ctx.keys, "DEV-A", Some("Notebook Novo"), Some("laptop"), NOW + 10).unwrap();

    // A faz rodada da nuvem em T1 (NOW + 11 > T0) ANTES de B subir o lote:
    // A republica o próprio registro com o nome antigo e updated_at_utc = NOW + 11, mas label_at_utc = 0.
    let out_a_early = rt.block_on(cloud_sync_once(&a.ctx, &backend, &HashSet::new(), NOW + 11));
    assert!(out_a_early.ok(), "{:?}", out_a_early.error);
    let group_b = GroupKeyState::load_at(&b.ctx.group_key_path).unwrap().unwrap();
    let raw_rec_a = dav.state.lock().files["dav/Chronos/_group/dev-DEV-A.chronos"].clone();
    let rec_a_early = open_record(&group_b, &raw_rec_a).unwrap();
    assert_eq!(rec_a_early.name, "Nome Antigo");
    assert_eq!(rec_a_early.updated_at_utc, NOW + 11);
    assert_eq!(rec_a_early.label_at_utc, 0);

    // B faz rodada (refresh_registry lê o registro de A com updated_at > T0, mas label_at_utc = 0):
    // B mantém o nome novo e sobe o lote com DeviceLabel.
    let out_b = rt.block_on(cloud_sync_once(&b.ctx, &backend, &HashSet::new(), NOW + 12));
    assert!(out_b.ok(), "{:?}", out_b.error);
    let a_in_b = known_devices(&b.db.lock()).unwrap().into_iter().find(|d| d.0 == "DEV-A").unwrap();
    assert_eq!((a_in_b.1.as_str(), a_in_b.2.as_str()), ("Notebook Novo", "laptop"));

    // Depois A aplica o lote de B, atualiza o próprio nome e republica o registro com label_at_utc = T0.
    let out_a = rt.block_on(cloud_sync_once(&a.ctx, &backend, &HashSet::new(), NOW + 13));
    assert!(out_a.ok(), "{:?}", out_a.error);
    let a_self = known_devices(&a.db.lock()).unwrap().into_iter().find(|d| d.4).unwrap();
    assert_eq!((a_self.1.as_str(), a_self.2.as_str()), ("Notebook Novo", "laptop"));

    // Nova rodada de B: tudo converge.
    assert!(rt.block_on(cloud_sync_once(&b.ctx, &backend, &HashSet::new(), NOW + 14)).ok());
    let a_in_b2 = known_devices(&b.db.lock()).unwrap().into_iter().find(|d| d.0 == "DEV-A").unwrap();
    assert_eq!((a_in_b2.1.as_str(), a_in_b2.2.as_str()), ("Notebook Novo", "laptop"));

    for d in [a, b] {
        let _ = std::fs::remove_file(&d.path);
        let _ = std::fs::remove_file(&d.ctx.group_key_path);
    }
}

#[test]
fn multi_11_12_reset_succession_hides_old_id_on_self_and_auto_revokes_on_peer() {
    use crate::sync::merge::{list_paired_devices, local_device_id_from_conn};
    use crate::sync::registry::{
        apply_records, create_group, join_group, known_devices, label_device, local_succession,
        open_record, previous_device_ids, CFG_DEVICE_KIND, CFG_DEVICE_NAME_USER,
    };
    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let backend = backend_for(&dav);
    let mut a = fresh_device("DEV-A");
    let b = fresh_device("DEV-B");
    set_config(&a, CFG_DEVICE_NAME_USER, "Celular Antigo");
    set_config(&a, CFG_DEVICE_KIND, "phone");

    rt.block_on(create_group(&a.ctx, &backend, "segredo-123", NOW)).unwrap();
    rt.block_on(join_group(&b.ctx, &backend, "segredo-123", NOW + 1)).unwrap();

    // B renomeia A antes de A sincronizar (B fica com rótulo mais novo em NOW + 5).
    label_device(
        &b.db.lock(),
        &b.ctx.keys,
        "DEV-A",
        Some("Celular do Daniel"),
        Some("phone"),
        NOW + 5,
    )
    .unwrap();

    // A faz reset assinando a sucessão com a chave antiga ANTES de trocar as chaves.
    let old_keys_a = a.ctx.keys.clone();
    let new_keys_a = DeviceKeys::generate().unwrap();
    let new_id_a = crate::db::reset_onboarding_conn_with_keys(
        &a.db.lock(),
        Some(&old_keys_a),
        &new_keys_a,
        NOW + 10,
    )
    .unwrap();
    assert_ne!(new_id_a, "DEV-A");
    assert_eq!(previous_device_ids(&a.db.lock()), vec!["DEV-A".to_string()]);
    assert!(local_succession(&a.db.lock()).is_some());
    let _ = std::fs::remove_file(&a.ctx.group_key_path);
    a.ctx.keys = new_keys_a;

    // A entra no grupo de novo e cria uma regra nova.
    rt.block_on(join_group(&a.ctx, &backend, "segredo-123", NOW + 11)).unwrap();
    add_rule(&a, "reddit.com", 900);
    let out_a = rt.block_on(cloud_sync_once(&a.ctx, &backend, &HashSet::new(), NOW + 12));
    assert!(out_a.ok(), "{:?}", out_a.error);

    // MULTI-11: o próprio aparelho A nunca vê DEV-A (apesar de dev-DEV-A.chronos seguir na nuvem).
    let devs_a = known_devices(&a.db.lock()).unwrap();
    assert!(!devs_a.iter().any(|d| d.0 == "DEV-A"), "A não pode listar o id antigo: {devs_a:?}");
    assert!(devs_a.iter().any(|d| d.0 == new_id_a && d.4));
    assert!(devs_a.iter().any(|d| d.0 == "DEV-B"));
    assert!(!list_paired_devices(&a.db.lock()).unwrap().iter().any(|p| p.device_id == "DEV-A"));

    // MULTI-12: B sincroniza e revoga DEV-A sozinho (sem "Remover da lista"), herdando o nome/tipo/rótulo.
    let out_b = rt.block_on(cloud_sync_once(&b.ctx, &backend, &HashSet::new(), NOW + 13));
    assert!(out_b.ok(), "{:?}", out_b.error);
    assert!(out_b.warnings.is_empty(), "{:?}", out_b.warnings);

    let devs_b = known_devices(&b.db.lock()).unwrap();
    assert!(!devs_b.iter().any(|d| d.0 == "DEV-A"), "B não pode manter cópia antiga: {devs_b:?}");
    let new_a_in_b = devs_b.iter().find(|d| d.0 == new_id_a).expect("id novo em B");
    assert_eq!((new_a_in_b.1.as_str(), new_a_in_b.2.as_str()), ("Celular do Daniel", "phone"));
    assert!(list_paired_devices(&b.db.lock())
        .unwrap()
        .iter()
        .any(|p| p.device_id == "DEV-A" && p.revoked));
    let q: i64 = b
        .db
        .lock()
        .query_row("SELECT daily_quota_seconds FROM rules WHERE entity_id = 'reddit.com'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(q, 900);

    // Nova rodada: A republica o registro com nome antigo (label_at=0) e B mantém o nome herdado.
    assert!(rt.block_on(cloud_sync_once(&a.ctx, &backend, &HashSet::new(), NOW + 14)).ok());
    assert!(rt.block_on(cloud_sync_once(&b.ctx, &backend, &HashSet::new(), NOW + 15)).ok());
    let devs_b2 = known_devices(&b.db.lock()).unwrap();
    assert!(!devs_b2.iter().any(|d| d.0 == "DEV-A"));
    let new_a_in_b2 = devs_b2.iter().find(|d| d.0 == new_id_a).unwrap();
    assert_eq!(new_a_in_b2.1, "Celular do Daniel");
    assert_eq!(local_device_id_from_conn(&a.db.lock()), new_id_a);

    // Um aparelho C entrando depois vê os registros fora de ordem (novo antes do antigo) e só fica com o novo.
    let c = fresh_device("DEV-C");
    let group = GroupKeyState::load_at(&b.ctx.group_key_path).unwrap().unwrap();
    let files = &dav.state.lock().files;
    let rec_old = open_record(&group, &files["dav/Chronos/_group/dev-DEV-A.chronos"]).unwrap();
    let rec_new = open_record(
        &group,
        &files[&format!("dav/Chronos/_group/dev-{new_id_a}.chronos")],
    )
    .unwrap();
    let added = apply_records(&c.db.lock(), &[rec_new, rec_old], NOW + 16).unwrap();
    assert_eq!(added, 1);
    let devs_c = known_devices(&c.db.lock()).unwrap();
    assert!(!devs_c.iter().any(|d| d.0 == "DEV-A"));
    assert!(devs_c.iter().any(|d| d.0 == new_id_a));

    for d in [a, b, c] {
        let _ = std::fs::remove_file(&d.path);
        let _ = std::fs::remove_file(&d.ctx.group_key_path);
    }
}

#[test]
fn multi_12_forged_or_mismatched_succession_does_not_revoke_old_peer() {
    use crate::sync::merge::list_paired_devices;
    use crate::sync::registry::{
        create_group, join_group, known_devices, seal_record, CFG_DEVICE_KIND, CFG_DEVICE_NAME_USER,
        DeviceRecord, DeviceSuccession, GROUP_FOLDER,
    };
    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let backend = backend_for(&dav);
    let a = fresh_device("DEV-A");
    let b = fresh_device("DEV-B");
    set_config(&a, CFG_DEVICE_NAME_USER, "Celular Real");
    set_config(&a, CFG_DEVICE_KIND, "phone");

    rt.block_on(create_group(&a.ctx, &backend, "segredo-123", NOW)).unwrap();
    rt.block_on(join_group(&b.ctx, &backend, "segredo-123", NOW + 1)).unwrap();

    // 1. Sucessão forjada: assinada por outra chave (não pela chave de DEV-A).
    let evil_keys = DeviceKeys::generate().unwrap();
    let other_keys = DeviceKeys::generate().unwrap();
    let forged = DeviceSuccession::create(
        "DEV-A",
        &other_keys,
        "DEV-EVIL",
        evil_keys.ed25519_public_bytes(),
        NOW + 5,
    )
    .unwrap();
    let evil_rec = DeviceRecord {
        device_id: "DEV-EVIL".into(),
        name: "Impostor".into(),
        kind: "desktop".into(),
        platform: "linux".into(),
        role: "PEER".into(),
        person_id: None,
        ed25519_public_hex: String::new(),
        x25519_public_hex: String::new(),
        updated_at_utc: NOW + 5,
        label_at_utc: 0,
        succession: Some(forged),
        sig_hex: String::new(),
    }
    .sign(&evil_keys)
    .unwrap();
    let group = GroupKeyState::load_at(&b.ctx.group_key_path).unwrap().unwrap();
    rt.block_on(backend.put(
        GROUP_FOLDER,
        "dev-DEV-EVIL.chronos",
        seal_record(&group, &evil_rec).unwrap(),
    ))
    .unwrap();

    // 2. Sucessão reaproveitada para outro device_id (assinada por DEV-A, mas apontando para DEV-TARGET).
    let target_keys = DeviceKeys::generate().unwrap();
    let copy_keys = DeviceKeys::generate().unwrap();
    let mismatched = DeviceSuccession::create(
        "DEV-A",
        &a.ctx.keys,
        "DEV-TARGET",
        target_keys.ed25519_public_bytes(),
        NOW + 6,
    )
    .unwrap();
    let copy_rec = DeviceRecord {
        device_id: "DEV-COPY".into(),
        name: "Copia".into(),
        kind: "desktop".into(),
        platform: "linux".into(),
        role: "PEER".into(),
        person_id: None,
        ed25519_public_hex: String::new(),
        x25519_public_hex: String::new(),
        updated_at_utc: NOW + 6,
        label_at_utc: 0,
        succession: Some(mismatched),
        sig_hex: String::new(),
    }
    .sign(&copy_keys)
    .unwrap();
    rt.block_on(backend.put(
        GROUP_FOLDER,
        "dev-DEV-COPY.chronos",
        seal_record(&group, &copy_rec).unwrap(),
    ))
    .unwrap();

    let out_b = rt.block_on(cloud_sync_once(&b.ctx, &backend, &HashSet::new(), NOW + 7));
    assert!(out_b.ok(), "{:?}", out_b.error);

    // DEV-A NÃO foi revogado e nenhum impostor herdou o nome dele.
    let devs_b = known_devices(&b.db.lock()).unwrap();
    assert!(devs_b.iter().any(|d| d.0 == "DEV-A" && d.1 == "Celular Real"));
    assert!(!list_paired_devices(&b.db.lock())
        .unwrap()
        .iter()
        .any(|p| p.device_id == "DEV-A" && p.revoked));
    let evil_in_b = devs_b.iter().find(|d| d.0 == "DEV-EVIL").unwrap();
    assert_eq!(evil_in_b.1, "Impostor");

    for d in [a, b] {
        let _ = std::fs::remove_file(&d.path);
        let _ = std::fs::remove_file(&d.ctx.group_key_path);
    }
}

#[test]
fn multi_13_stale_peer_record_and_cloud_batch_do_not_appear_online_now() {
    use crate::sync::registry::{create_group, join_group, known_devices};

    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let backend = backend_for(&dav);
    let a = fresh_device("DEV-OLD");
    let b = fresh_device("DEV-PHONE");

    // DEV-OLD cria o grupo e envia um lote às 19:30 (`NOW`).
    rt.block_on(create_group(&a.ctx, &backend, "segredo-123", NOW)).unwrap();
    add_rule(&a, "example.com", 600);
    let out_a = rt.block_on(cloud_sync_once(&a.ctx, &backend, &HashSet::new(), NOW));
    assert!(out_a.ok(), "{:?}", out_a.error);

    // 2h41 depois (22:11), DEV-PHONE entra no grupo após reset e baixa o registro e o lote antigo de DEV-OLD.
    let round_now = NOW + 2 * 3600 + 41 * 60;
    rt.block_on(join_group(&b.ctx, &backend, "segredo-123", round_now)).unwrap();
    let out_b = rt.block_on(cloud_sync_once(&b.ctx, &backend, &HashSet::new(), round_now));
    assert!(out_b.ok(), "{:?}", out_b.error);
    assert!(out_b.downloaded_entries > 0);

    // `last_seen_utc` de DEV-OLD deve refletir o sinal dele (`NOW`), nunca a hora da rodada (`round_now`).
    let devs_b = known_devices(&b.db.lock()).unwrap();
    let old_peer = devs_b.iter().find(|d| d.0 == "DEV-OLD").unwrap();
    assert_eq!(old_peer.5, NOW);
    // Mesmo critério de `get_my_devices`: `round_now - last_seen < 15 * 60` => online ("Online agora") vs "Visto há ...".
    let is_online_now = round_now - old_peer.5 < 15 * 60;
    assert!(
        !is_online_now,
        "aparelho parado de {NOW} não pode aparecer Online agora em {round_now}"
    );

    // Nova rodada minutos depois também não pode empurrar `last_seen_utc` para a hora local da rodada.
    let round_later = round_now + 300;
    let out_b2 = rt.block_on(cloud_sync_once(&b.ctx, &backend, &HashSet::new(), round_later));
    assert!(out_b2.ok(), "{:?}", out_b2.error);
    let devs_b2 = known_devices(&b.db.lock()).unwrap();
    let old_peer2 = devs_b2.iter().find(|d| d.0 == "DEV-OLD").unwrap();
    assert_eq!(old_peer2.5, NOW);

    for d in [a, b] {
        let _ = std::fs::remove_file(&d.path);
        let _ = std::fs::remove_file(&d.ctx.group_key_path);
    }
}

#[test]
fn sync1_desktop_usage_syncs_via_cloud_and_updates_peer_quota_by_device_scope() {
    use crate::sync::merge::consumed_seconds_for_entity;

    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let backend = backend_for(&dav);
    // DEV-A = Android, DEV-B = Desktop Windows/Linux
    let (a, b) = two_devices();

    // Regra compartilhada [DEV-A, DEV-B] e regra só de A [DEV-A] (em B há regra separada só de B)
    {
        let conn_a = a.db.lock();
        conn_a
            .execute(
                "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern, device_scope_json)
                 VALUES ('focus_shared', 'Sessão de Foco', 3600, 'SELF_CONTROL', ?1, 'SITE', 'neverssl.com', '[\"DEV-A\",\"DEV-B\"]')",
                [NOW],
            )
            .unwrap();
        conn_a
            .execute(
                "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern, device_scope_json)
                 VALUES ('solo_a', 'Só Android', 3600, 'SELF_CONTROL', ?1, 'SITE', 'example.com', '[\"DEV-A\"]')",
                [NOW],
            )
            .unwrap();
    }
    {
        let conn_b = b.db.lock();
        conn_b
            .execute(
                "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern, device_scope_json)
                 VALUES ('solo_a', 'Só Desktop', 3600, 'SELF_CONTROL', ?1, 'SITE', 'example.com', '[\"DEV-B\"]')",
                [NOW],
            )
            .unwrap();
    }

    // B recebe a regra compartilhada e mantém sua regra separada solo_a ([DEV-B]).
    let out_a0 = rt.block_on(cloud_sync_once(&a.ctx, &backend, &HashSet::new(), NOW));
    assert!(out_a0.ok(), "{:?}", out_a0.error);
    let out_b0 = rt.block_on(cloud_sync_once(&b.ctx, &backend, &HashSet::new(), NOW + 1));
    assert!(out_b0.ok(), "{:?}", out_b0.error);

    let (day_start, day_end) = {
        let conn_b = b.db.lock();
        let (ds, de, _) = crate::db::local_day_bounds_and_date(&conn_b, NOW + 100);
        // Desktop B registra um intervalo antigo 'local_device' de hoje + ticks novos, e outro fora do escopo em solo_a.
        conn_b
            .execute(
                "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                 VALUES ('focus_legacy_today', 'focus_shared', 'local_device', ?1, ?2, 0)",
                (ds + 100, ds + 130),
            )
            .unwrap();
        let t0 = ds + 200;
        assert_eq!(crate::engine::update_usage_for_tick(&conn_b, "focus_shared", t0, true), Some(31));
        assert_eq!(crate::engine::update_usage_for_tick(&conn_b, "focus_shared", t0 + 1, true), Some(32));
        assert_eq!(crate::engine::update_usage_for_tick(&conn_b, "solo_a", t0, true), Some(1));
        (ds, de)
    };

    // Rodada 1 da nuvem em B e A: B sobe os intervalos e A soma apenas o grupo com DEV-B no scope.
    let out_b1 = rt.block_on(cloud_sync_once(&b.ctx, &backend, &HashSet::new(), NOW + 10));
    assert!(out_b1.ok(), "{:?}", out_b1.error);
    assert!(out_b1.uploaded_entries >= 3);

    let out_a1 = rt.block_on(cloud_sync_once(&a.ctx, &backend, &HashSet::new(), NOW + 11));
    assert!(out_a1.ok(), "{:?}", out_a1.error);
    assert!(out_a1.downloaded_entries >= 3);

    {
        let conn_a = a.db.lock();
        let shared_consumed = consumed_seconds_for_entity(&conn_a, "focus_shared", day_start, day_end).unwrap();
        assert_eq!(shared_consumed, 32, "A deve somar os 30s migrados + 2s do tick de B");
        let solo_consumed = consumed_seconds_for_entity(&conn_a, "solo_a", day_start, day_end).unwrap();
        assert_eq!(solo_consumed, 0, "B não está no device_scope de solo_a, então A não deve somar");
    }

    // Extensão do intervalo em andamento em B (UPDATE de ended_at_utc) -> sai na próxima rodada e A atualiza para 34s.
    {
        let conn_b = b.db.lock();
        let t0 = day_start + 200;
        assert_eq!(crate::engine::update_usage_for_tick(&conn_b, "focus_shared", t0 + 2, true), Some(33));
        assert_eq!(crate::engine::update_usage_for_tick(&conn_b, "focus_shared", t0 + 3, true), Some(34));
    }
    let out_b2 = rt.block_on(cloud_sync_once(&b.ctx, &backend, &HashSet::new(), NOW + 20));
    assert!(out_b2.ok(), "{:?}", out_b2.error);
    assert_eq!(out_b2.uploaded_entries, 1);

    let out_a2 = rt.block_on(cloud_sync_once(&a.ctx, &backend, &HashSet::new(), NOW + 21));
    assert!(out_a2.ok(), "{:?}", out_a2.error);
    {
        let conn_a = a.db.lock();
        let shared_consumed = consumed_seconds_for_entity(&conn_a, "focus_shared", day_start, day_end).unwrap();
        assert_eq!(shared_consumed, 34, "A deve atualizar a cota com a extensão do intervalo em andamento");
    }

    for d in [a, b] {
        let _ = std::fs::remove_file(&d.path);
        let _ = std::fs::remove_file(&d.ctx.group_key_path);
    }
}

#[test]
fn sync2a_android_extension_marks_unsynced_and_resyncs_via_cloud() {
    use crate::sync::merge::consumed_seconds_for_entity;

    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let backend = backend_for(&dav);

    let _gk_dir = TempDirGuard::new("gk_sync2a_ext");
    let gk_path = _gk_dir.path("group_key.json");
    GroupKeyState::generate_initial().unwrap().save_at(&gk_path).unwrap();
    let ka = DeviceKeys::generate().unwrap();
    let kb = DeviceKeys::generate().unwrap();

    let pa = tmp("db_a_sync2a_ext", "sqlite");
    let _ = std::fs::remove_file(&pa);
    crate::db::init_db(pa.to_str().unwrap()).expect("init global db for A");
    crate::db::set_config("device_id", "DEV-A").unwrap();
    crate::db::set_config("app_mode", "SELF_CONTROL").unwrap();
    crate::db::set_config("device_role", "NONE").unwrap();

    let (cb, pb) = open_db("DEV-B");
    {
        let conn_a = crate::db::get_conn().lock();
        register_paired_device(&conn_a, "DEV-B", "W", "PEER", &kb.public_keys(), NOW).unwrap();
    }
    register_paired_device(&cb, "DEV-A", "A", "PEER", &ka.public_keys(), NOW).unwrap();
    let db_b = Arc::new(Mutex::new(cb));

    let ctx_a = SyncContext {
        db: SyncDb::Global,
        keys: ka,
        live_keys: None,
        group_key_path: gk_path.clone(),
        listen_port: 0,
        on_remote_change: None,
    };
    let ctx_b = SyncContext {
        db: SyncDb::Isolated(Arc::clone(&db_b)),
        keys: kb,
        live_keys: None,
        group_key_path: gk_path.clone(),
        listen_port: 0,
        on_remote_change: None,
    };

    crate::engine::save_rule(
        "grp_sync2a",
        "Pos Reset",
        3600,
        "SELF_CONTROL",
        "SITE",
        "youtube.com",
        None,
        None,
    )
    .unwrap();
    {
        let conn_a = crate::db::get_conn().lock();
        conn_a
            .execute(
                "UPDATE rules SET device_scope_json = '[\"DEV-A\",\"DEV-B\"]' WHERE entity_id = 'grp_sync2a'",
                [],
            )
            .unwrap();
    }

    let (day_start, day_end) = {
        let conn_a = crate::db::get_conn().lock();
        let (ds, de, _) = crate::db::local_day_bounds_and_date(&conn_a, NOW + 100);
        (ds, de)
    };
    let t0 = day_start + 100;

    // 1) A usa 30s contínuos via record_usage_interval (1 intervalo) e sobe para a nuvem.
    for i in 0..30 {
        assert!(crate::engine::record_usage_interval("m.youtube.com", t0 + i, t0 + i + 1));
    }
    let out_a1 = rt.block_on(cloud_sync_once(&ctx_a, &backend, &HashSet::new(), NOW + 10));
    assert!(out_a1.ok(), "{:?}", out_a1.error);
    let out_b1 = rt.block_on(cloud_sync_once(&ctx_b, &backend, &HashSet::new(), NOW + 11));
    assert!(out_b1.ok(), "{:?}", out_b1.error);
    {
        let conn_b = db_b.lock();
        assert_eq!(
            consumed_seconds_for_entity(&conn_b, "grp_sync2a", day_start, day_end).unwrap(),
            30
        );
    }

    // 2) A estende o mesmo intervalo por +30s contínuos -> synced deve voltar a 0 antes do reenvio.
    for i in 30..60 {
        assert!(crate::engine::record_usage_interval("m.youtube.com", t0 + i, t0 + i + 1));
    }
    {
        let conn_a = crate::db::get_conn().lock();
        let (cnt, synced, ended): (i64, i64, i64) = conn_a
            .query_row(
                "SELECT COUNT(*), MIN(synced), MAX(ended_at_utc)
                 FROM usage_intervals WHERE entity_id = 'grp_sync2a'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(cnt, 1, "deve continuar 1 intervalo estendido");
        assert_eq!(ended, t0 + 60);
        assert_eq!(synced, 0, "extensão de intervalo já sincronizado deve marcar synced = 0");
    }

    // 3) Próxima rodada da nuvem reenvia a extensão e B atualiza para 60s em 1 intervalo.
    let out_a2 = rt.block_on(cloud_sync_once(&ctx_a, &backend, &HashSet::new(), NOW + 20));
    assert!(out_a2.ok(), "{:?}", out_a2.error);
    assert_eq!(out_a2.uploaded_entries, 1);
    let out_b2 = rt.block_on(cloud_sync_once(&ctx_b, &backend, &HashSet::new(), NOW + 21));
    assert!(out_b2.ok(), "{:?}", out_b2.error);
    {
        let conn_b = db_b.lock();
        assert_eq!(
            consumed_seconds_for_entity(&conn_b, "grp_sync2a", day_start, day_end).unwrap(),
            60
        );
        let cnt_b: i64 = conn_b
            .query_row(
                "SELECT COUNT(*) FROM usage_intervals WHERE entity_id = 'grp_sync2a'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(cnt_b, 1);
    }

    let _ = std::fs::remove_file(&pa);
    let _ = std::fs::remove_file(&pb);
    let _ = std::fs::remove_file(&gk_path);
}

#[test]
fn sync2a_legacy_1s_intervals_still_count_and_sync_equally() {
    use crate::sync::merge::consumed_seconds_for_entity;

    let _lock = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let backend = backend_for(&dav);

    let _gk_dir = TempDirGuard::new("gk_sync2a_leg");
    let gk_path = _gk_dir.path("group_key.json");
    GroupKeyState::generate_initial().unwrap().save_at(&gk_path).unwrap();
    let ka = DeviceKeys::generate().unwrap();
    let kb = DeviceKeys::generate().unwrap();

    let pa = tmp("db_a_sync2a_leg", "sqlite");
    let _ = std::fs::remove_file(&pa);
    crate::db::init_db(pa.to_str().unwrap()).expect("init global db for A");
    crate::db::set_config("device_id", "DEV-A").unwrap();
    crate::db::set_config("app_mode", "SELF_CONTROL").unwrap();
    crate::db::set_config("device_role", "NONE").unwrap();

    let (cb, pb) = open_db("DEV-B");
    {
        let conn_a = crate::db::get_conn().lock();
        register_paired_device(&conn_a, "DEV-B", "W", "PEER", &kb.public_keys(), NOW).unwrap();
    }
    register_paired_device(&cb, "DEV-A", "A", "PEER", &ka.public_keys(), NOW).unwrap();
    let db_b = Arc::new(Mutex::new(cb));

    let ctx_a = SyncContext {
        db: SyncDb::Global,
        keys: ka,
        live_keys: None,
        group_key_path: gk_path.clone(),
        listen_port: 0,
        on_remote_change: None,
    };
    let ctx_b = SyncContext {
        db: SyncDb::Isolated(Arc::clone(&db_b)),
        keys: kb,
        live_keys: None,
        group_key_path: gk_path.clone(),
        listen_port: 0,
        on_remote_change: None,
    };

    crate::engine::save_rule(
        "grp_sync2a_leg",
        "Pos Reset",
        3600,
        "SELF_CONTROL",
        "SITE",
        "youtube.com",
        None,
        None,
    )
    .unwrap();
    let (day_start, day_end) = {
        let conn_a = crate::db::get_conn().lock();
        conn_a
            .execute(
                "UPDATE rules SET device_scope_json = '[\"DEV-A\",\"DEV-B\"]' WHERE entity_id = 'grp_sync2a_leg'",
                [],
            )
            .unwrap();
        let (ds, de, _) = crate::db::local_day_bounds_and_date(&conn_a, NOW + 100);
        let base = ds + 500;
        for i in 0..60 {
            let s = base + i;
            let iv_id = format!("grp_sync2a_leg_DEV-A_{s}");
            conn_a
                .execute(
                    "INSERT INTO usage_intervals (interval_id, entity_id, device_id, started_at_utc, ended_at_utc, synced)
                     VALUES (?1, 'grp_sync2a_leg', 'DEV-A', ?2, ?3, 0)",
                    (&iv_id, s, s + 1),
                )
                .unwrap();
        }
        (ds, de)
    };

    let d_before = crate::engine::evaluate_foreground("m.youtube.com", day_start + 560);
    assert_eq!(d_before.consumed_seconds, 60);

    let out_a1 = rt.block_on(cloud_sync_once(&ctx_a, &backend, &HashSet::new(), NOW + 10));
    assert!(out_a1.ok(), "{:?}", out_a1.error);
    let out_b1 = rt.block_on(cloud_sync_once(&ctx_b, &backend, &HashSet::new(), NOW + 11));
    assert!(out_b1.ok(), "{:?}", out_b1.error);
    {
        let conn_b = db_b.lock();
        assert_eq!(
            consumed_seconds_for_entity(&conn_b, "grp_sync2a_leg", day_start, day_end).unwrap(),
            60
        );
    }

    // Continua com mais 60s via record_usage_interval após intervalos antigos de 1s.
    let cont_base = day_start + 560;
    for i in 0..60 {
        assert!(crate::engine::record_usage_interval(
            "m.youtube.com",
            cont_base + i,
            cont_base + i + 1
        ));
    }
    let d_after = crate::engine::evaluate_foreground("m.youtube.com", cont_base + 60);
    assert_eq!(d_after.consumed_seconds, 120);

    let out_a2 = rt.block_on(cloud_sync_once(&ctx_a, &backend, &HashSet::new(), NOW + 20));
    assert!(out_a2.ok(), "{:?}", out_a2.error);
    let out_b2 = rt.block_on(cloud_sync_once(&ctx_b, &backend, &HashSet::new(), NOW + 21));
    assert!(out_b2.ok(), "{:?}", out_b2.error);
    {
        let conn_b = db_b.lock();
        assert_eq!(
            consumed_seconds_for_entity(&conn_b, "grp_sync2a_leg", day_start, day_end).unwrap(),
            120
        );
    }

    let _ = std::fs::remove_file(&pa);
    let _ = std::fs::remove_file(&pb);
    let _ = std::fs::remove_file(&gk_path);
}

// ───────────────────────── CLOUD-CRED (CA-13, decisão 4a) ─────────────────────────

#[test]
fn cloud_cred_child_saves_only_in_service_and_user_file_does_not_exist() {
    use super::guard_ipc::{
        start_test_guard_server, TestGuardScope,
    };

    let (a, b) = two_devices();
    set_config(&a, "app_mode", "PARENTAL");
    set_config(&a, "device_role", "CHILD");

    let srv_dir = TempDirGuard::new("cloud_cred_srv");
    let srv_handle = start_test_guard_server(srv_dir.0.clone(), "filho", a.path.clone());
    let _scope = TestGuardScope::install(srv_handle.client());

    let acc = CloudAccount::webdav("https://dav.exemplo.com/remote.php/dav", "pai", "segredo-super");
    let user_acc_path = account_path(&a.ctx.group_key_path);
    save_cloud_account_for_mode(&a.db.lock(), &a.ctx.group_key_path, &acc, NOW).unwrap();

    // O arquivo do usuário NÃO existe e o serviço tem a credencial em /var/lib/chronos/ (0600).
    assert!(!user_acc_path.exists(), "cloud_account.json do usuário não pode existir no modo filho");
    assert!(load_account(&user_acc_path).unwrap().is_none());
    assert!(srv_handle.cloud_account_file().exists(), "serviço deve guardar a credencial");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(srv_handle.cloud_account_file())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "arquivo do serviço deve ter permissão 0600");
    }

    // Status retornado para o app nunca contém a senha.
    let summary = resolve_cloud_status_for_mode(&a.db.lock(), &a.ctx.group_key_path, NOW)
        .unwrap()
        .expect("status deve indicar nuvem conectada");
    assert!(summary.connected);
    assert_eq!(summary.provider, "webdav");
    assert_eq!(summary.label, "dav.exemplo.com");
    assert!(!format!("{summary:?}").contains("segredo-super"));

    // O mesmo vale para autocontrole com Anti-Burla ligado.
    set_config(&b, "app_mode", "SELF_CONTROL");
    set_config(&b, "device_role", "NONE");
    set_config(&b, "anti_cheat_mode", "CHALLENGE");
    let srv_b_dir = TempDirGuard::new("cloud_cred_srv_ab");
    let srv_b = start_test_guard_server(srv_b_dir.0.clone(), "user_b", b.path.clone());
    let _scope_b = TestGuardScope::install(srv_b.client());
    save_cloud_account_for_mode(&b.db.lock(), &b.ctx.group_key_path, &acc, NOW).unwrap();
    assert!(!account_path(&b.ctx.group_key_path).exists());
    assert!(srv_b.cloud_account_file().exists());

    cleanup(&[&a, &b]);
}

#[test]
fn cloud_cred_app_requests_sync_and_service_uploads_and_downloads_batches() {
    use super::guard_ipc::{start_test_guard_server, TestGuardScope};

    let (a, b) = two_devices();
    add_rule(&a, "yt", 3600);
    add_rule(&b, "yt", 3600);
    add_usage(&a, "iv_child", "yt", "DEV-A", NOW - 120, NOW - 60);
    add_usage(&b, "iv_parent", "yt", "DEV-B", NOW - 300, NOW - 200);
    set_config(&a, "app_mode", "PARENTAL");
    set_config(&a, "device_role", "CHILD");

    let rt = rt();
    let dav = rt.block_on(FakeDav::start(Some(format!(
        "Basic {}",
        base64_encode(b"pai:senha-secreta")
    ))));

    // Pai (B) envia direto pela rota normal.
    let parent_be = CloudBackend::new(CloudAccount::webdav(&dav.url(), "pai", "senha-secreta"), None);
    assert!(rt.block_on(cloud_sync_once(&b.ctx, &parent_be, &HashSet::new(), NOW)).ok());
    assert!(!dav.names("DEV-B").is_empty());

    // Filho (A) entrega a credencial só ao serviço; arquivo do usuário não existe.
    let srv_dir = TempDirGuard::new("cloud_cred_sync_srv");
    let srv = start_test_guard_server(srv_dir.0.clone(), "filho", a.path.clone());
    let _scope = TestGuardScope::install(srv.client());
    let acc = CloudAccount::webdav(&dav.url(), "pai", "senha-secreta");
    save_cloud_account_for_mode(&a.db.lock(), &a.ctx.group_key_path, &acc, NOW).unwrap();
    assert!(!account_path(&a.ctx.group_key_path).exists());

    // App pede sincronização (sem ter a credencial) -> serviço envia o lote do filho e baixa o do pai.
    let out = rt.block_on(sync_with_cloud_for_mode(&a.ctx, &HashSet::new(), NOW + 5));
    assert!(out.ok(), "sync via serviço deve funcionar: {:?}", out.error);
    assert!(out.uploaded_batches >= 1);
    assert!(out.downloaded_entries >= 1);
    assert!(!dav.names("DEV-A").is_empty(), "serviço deve enviar lote do filho para a nuvem");
    assert_eq!(remote_journal_head(&a.db.lock(), "DEV-B").unwrap().0, 2);

    cleanup(&[&a, &b]);
}

#[test]
fn cloud_cred_absent_service_returns_clear_error_and_writes_nothing_to_user() {
    use super::guard_ipc::{AbsentGuardClient, TestGuardScope, GUARD_REQUIRED_CLOUD_MSG};

    let (a, b) = two_devices();
    set_config(&a, "app_mode", "PARENTAL");
    set_config(&a, "device_role", "CHILD");
    let _scope = TestGuardScope::install(Arc::new(AbsentGuardClient));

    let acc = CloudAccount::webdav("https://dav.exemplo.com/dav", "pai", "segredo");
    let user_path = account_path(&a.ctx.group_key_path);

    let err = save_cloud_account_for_mode(&a.db.lock(), &a.ctx.group_key_path, &acc, NOW).unwrap_err();
    assert!(
        err.to_string().contains(GUARD_REQUIRED_CLOUD_MSG),
        "erro esperado '{GUARD_REQUIRED_CLOUD_MSG}', veio: {err}"
    );
    assert!(!user_path.exists(), "nada pode ser gravado no usuário quando o serviço falta");

    // Mesmo se existir um blob antigo no usuário, não cai de volta nem sincroniza sem o serviço.
    save_account(&user_path, &acc).unwrap();
    let rt = rt();
    let out = rt.block_on(sync_with_cloud_for_mode(&a.ctx, &HashSet::new(), NOW + 1));
    assert_eq!(out.error.as_deref(), Some(GUARD_REQUIRED_CLOUD_MSG));
    assert_eq!(out.uploaded_batches, 0);

    cleanup(&[&a, &b]);
}

#[test]
fn cloud_cred_migration_moves_to_service_and_deletes_user_copy() {
    use super::guard_ipc::{start_test_guard_server, TestGuardScope};

    let (a, b) = two_devices();
    add_rule(&a, "yt", 3600);
    add_usage(&a, "iv_mig", "yt", "DEV-A", NOW - 60, NOW - 30);

    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let acc = CloudAccount::webdav(&dav.url(), "ana", "pw-mig");

    // 1) Aparelho já conectado em autocontrole sem AB (arquivo do usuário existe).
    let user_path = account_path(&a.ctx.group_key_path);
    save_account(&user_path, &acc).unwrap();
    assert!(user_path.exists());

    // 2) Entra em modo filho (ou liga AB): na 1ª execução, move para o serviço e apaga a cópia do usuário.
    set_config(&a, "app_mode", "PARENTAL");
    set_config(&a, "device_role", "CHILD");
    let srv_dir = TempDirGuard::new("cloud_cred_mig");
    let srv = start_test_guard_server(srv_dir.0.clone(), "filho", a.path.clone());
    let _scope = TestGuardScope::install(srv.client());

    let out = rt.block_on(sync_with_cloud_for_mode(&a.ctx, &HashSet::new(), NOW));
    assert!(out.ok(), "migração + sync deve passar: {:?}", out.error);
    assert!(!user_path.exists(), "cópia antiga do usuário deve ser apagada na migração");
    assert!(srv.cloud_account_file().exists(), "credencial deve ter sido movida ao serviço");
    assert!(!dav.names("DEV-A").is_empty());

    cleanup(&[&a, &b]);
}

#[test]
fn cloud_cred_corrupt_service_file_records_error_and_tamper_alert_without_user_fallback() {
    use super::guard_ipc::{start_test_guard_server, TestGuardScope};

    let (a, b) = two_devices();
    set_config(&a, "app_mode", "PARENTAL");
    set_config(&a, "device_role", "CHILD");

    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    // Decoy válido no usuário NÃO pode ser usado como fallback!
    let user_path = account_path(&a.ctx.group_key_path);
    save_account(&user_path, &CloudAccount::webdav(&dav.url(), "u", "p")).unwrap();

    let srv_dir = TempDirGuard::new("cloud_cred_corrupt");
    let srv = start_test_guard_server(srv_dir.0.clone(), "filho", a.path.clone());
    let _scope = TestGuardScope::install(srv.client());
    std::fs::create_dir_all(srv.cloud_account_file().parent().unwrap()).unwrap();
    std::fs::write(srv.cloud_account_file(), b"{corrupt json!!!").unwrap();

    let out = rt.block_on(sync_with_cloud_for_mode(&a.ctx, &HashSet::new(), NOW));
    assert!(!out.ok(), "arquivo corrompido no serviço deve falhar");
    assert!(out.error.is_some());
    assert!(
        out.tamper_kinds.contains(&TAMPER_CREDENTIAL_CORRUPT.to_string()),
        "deve gerar alerta cloud_credential_corrupt: {:?}",
        out.tamper_kinds
    );
    assert_eq!(dav.state.lock().requests, 0, "não pode cair de volta para a cópia do usuário");
    let state = load_state(&a.db.lock());
    assert!(state.last_error.is_some());
    assert_eq!(state.tamper_count, 1);
    assert!(tamper_kinds_in_local_journal(&a).contains(&TAMPER_CREDENTIAL_CORRUPT.to_string()));

    cleanup(&[&a, &b]);
}

#[test]
fn cloud_cred_parent_and_self_control_without_ab_keep_user_path_regression() {
    use super::guard_ipc::{AbsentGuardClient, TestGuardScope};

    let (a, b) = two_devices();
    set_config(&a, "app_mode", "PARENTAL");
    set_config(&a, "device_role", "PARENT");
    set_config(&a, "anti_cheat_mode", "OFF");
    // Mesmo sem guarda instalado, o responsável e autocontrole sem AB seguem no caminho atual.
    let _scope = TestGuardScope::install(Arc::new(AbsentGuardClient));

    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let acc = CloudAccount::webdav(&dav.url(), "pai", "pw-pai");
    save_cloud_account_for_mode(&a.db.lock(), &a.ctx.group_key_path, &acc, NOW).unwrap();
    assert!(account_path(&a.ctx.group_key_path).exists());

    add_rule(&a, "yt", 3600);
    add_usage(&a, "iv_p", "yt", "DEV-A", NOW - 30, NOW);
    let out = rt.block_on(sync_with_cloud_for_mode(&a.ctx, &HashSet::new(), NOW));
    assert!(out.ok(), "{:?}", out.error);
    assert!(!dav.names("DEV-A").is_empty());

    disconnect_account_with_password(&a.db.lock(), &a.ctx.keys, &a.ctx.group_key_path, None, NOW)
        .unwrap();
    assert!(!account_path(&a.ctx.group_key_path).exists());

    cleanup(&[&a, &b]);
}

#[test]
fn cloud_cred_child_disconnect_requires_guardian_password_and_clears_service() {
    use super::guard_ipc::{start_test_guard_server, TestGuardScope};
    use crate::sync::auth::{hash_guardian_password, store_guardian_password_hash};

    let (a, b) = two_devices();
    set_config(&a, "app_mode", "PARENTAL");
    set_config(&a, "device_role", "CHILD");
    {
        let conn = a.db.lock();
        let hash = hash_guardian_password("Guardi@o99").unwrap();
        store_guardian_password_hash(&conn, &hash, NOW).unwrap();
    }

    let srv_dir = TempDirGuard::new("cloud_cred_disc");
    let srv = start_test_guard_server(srv_dir.0.clone(), "filho", a.path.clone());
    let _scope = TestGuardScope::install(srv.client());
    let acc = CloudAccount::webdav("https://dav.exemplo.com/dav", "pai", "segredo");
    save_cloud_account_for_mode(&a.db.lock(), &a.ctx.group_key_path, &acc, NOW).unwrap();
    assert!(srv.cloud_account_file().exists());

    // Sem senha -> recusado e serviço mantém a credencial.
    assert!(disconnect_account_with_password(&a.db.lock(), &a.ctx.keys, &a.ctx.group_key_path, None, NOW).is_err());
    assert!(srv.cloud_account_file().exists());

    // Senha errada -> recusado e serviço mantém a credencial.
    assert!(disconnect_account_with_password(&a.db.lock(), &a.ctx.keys, &a.ctx.group_key_path, Some("errada"), NOW).is_err());
    assert!(srv.cloud_account_file().exists());

    // Senha certa do responsável -> apaga também no serviço!
    disconnect_account_with_password(
        &a.db.lock(),
        &a.ctx.keys,
        &a.ctx.group_key_path,
        Some("Guardi@o99"),
        NOW,
    )
    .unwrap();
    assert!(!srv.cloud_account_file().exists(), "credencial no serviço deve ser apagada");
    assert!(
        resolve_cloud_status_for_mode(&a.db.lock(), &a.ctx.group_key_path, NOW)
            .unwrap()
            .is_none()
    );

    cleanup(&[&a, &b]);
}

#[test]
fn cloud_cred_android_keeps_sandbox_storage() {
    assert!(!requires_privileged_cloud_storage_for(true, true, true));
    assert!(!requires_privileged_cloud_storage_for(true, true, false));
    assert!(!requires_privileged_cloud_storage_for(true, false, true));
    assert!(requires_privileged_cloud_storage_for(false, true, false));
    assert!(requires_privileged_cloud_storage_for(false, false, true));
    assert!(!requires_privileged_cloud_storage_for(false, false, false));
}

// ─────────────── ADVERSARIAIS (Claude 12/12): burlas na pasta da nuvem ───────────────
// Vermelho = bug real; conserte o app, não o teste.

pub(super) fn dav_file(dav: &FakeDav, dir: &str, name: &str) -> Vec<u8> {
    dav.state.lock().files.get(&format!("dav/Chronos/{dir}/{name}")).cloned().unwrap()
}
pub(super) fn dav_put(dav: &FakeDav, dir: &str, name: &str, bytes: Vec<u8>) {
    dav.state.lock().files.insert(format!("dav/Chronos/{dir}/{name}"), bytes);
}

/// BURLA "editar o lote": alguém troca bytes do lote de uso do A na nuvem. B NÃO pode aceitar nada dele
/// (nem uso a menos, nem regra), tem de avisar (warning/tamper), e a rodada seguinte não pode travar o resto.
#[test]
fn adv_cloud_tampered_batch_bytes_are_rejected_and_flagged() {
    let (a, b) = two_devices();
    add_rule(&a, "yt", 3600);
    add_usage(&a, "iv_a", "yt", "DEV-A", NOW - 500, NOW - 200);
    add_rule(&b, "yt", 3600);
    let rt = rt();
    rt.block_on(async {
        let dav = FakeDav::start(None).await;
        let be = backend_for(&dav);
        assert!(sync(&a, &be, NOW).await.ok());
        let name = dav.names("DEV-A").remove(0);
        let mut bytes = dav_file(&dav, "DEV-A", &name);
        let mid = bytes.len() / 2;
        bytes[mid] ^= 0xFF;
        dav_put(&dav, "DEV-A", &name, bytes);

        let out = sync(&b, &be, NOW + 5).await;
        assert_eq!(out.downloaded_entries, 0, "lote adulterado não pode ser aplicado");
        assert_eq!(usage_secs(&b, "yt"), 0);
        assert!(
            !out.warnings.is_empty() || !out.tamper_kinds.is_empty(),
            "adulteração silenciosa: B não avisou nada ({out:?})"
        );
        // A percebe que o próprio lote foi mexido e o repõe; B então recebe certinho.
        let _ = sync(&a, &be, NOW + 10).await;
        let _ = sync(&b, &be, NOW + 15).await;
        assert_eq!(usage_secs(&b, "yt"), 300, "depois de o A repor o lote, B recebe o uso correto");
    });
    cleanup(&[&a, &b]);
}

/// BURLA "lote de outro aparelho": copiar o lote do A para a pasta do B (fingir que o uso é de outro, ou duplicar).
/// O lote é assinado pelo A: na pasta do B tem de ser recusado, e o uso não pode contar em dobro.
#[test]
fn adv_cloud_batch_copied_into_other_device_folder_is_rejected() {
    let (a, b) = two_devices();
    add_rule(&a, "yt", 3600);
    add_usage(&a, "iv_a", "yt", "DEV-A", NOW - 500, NOW - 200);
    add_rule(&b, "yt", 3600);
    let rt = rt();
    rt.block_on(async {
        let dav = FakeDav::start(None).await;
        let be = backend_for(&dav);
        assert!(sync(&a, &be, NOW).await.ok());
        let name = dav.names("DEV-A").remove(0);
        let bytes = dav_file(&dav, "DEV-A", &name);
        dav_put(&dav, "DEV-B", "1-1.chronos", bytes);
        let _ = sync(&b, &be, NOW + 5).await;
        let _ = sync(&a, &be, NOW + 6).await;
        assert_eq!(usage_secs(&b, "yt"), 300, "B: uso do A conta uma vez só");
        assert_eq!(usage_secs(&a, "yt"), 300, "A: o lote 'do B' (cópia do A) não pode dobrar o uso");
    });
    cleanup(&[&a, &b]);
}

/// EC-N6 / PB-2: A fica 3 dias sem rede acumulando uso (vários intervalos por dia, inclusive atravessando a meia-noite).
/// Quando volta, tudo chega no B, sem buraco e sem contar em dobro, mesmo sincronizando 2× seguidas.
#[test]
fn adv_cloud_three_days_offline_backlog_syncs_without_gaps() {
    let (a, b) = two_devices();
    add_rule(&a, "yt", 3600);
    add_rule(&b, "yt", 3600);
    let mut expected = 0;
    for day in 0..3i64 {
        for k in 0..20i64 {
            let start = NOW - (3 - day) * 86_400 + k * 600;
            add_usage(&a, &format!("off_{day}_{k}"), "yt", "DEV-A", start, start + 120);
            expected += 120;
        }
    }
    // atravessa a meia-noite (NOW é 2033-05-18 03:33 UTC; usa NOW - 3h33 como “meia-noite UTC”)
    let midnight = NOW - (NOW % 86_400);
    add_usage(&a, "off_midnight", "yt", "DEV-A", midnight - 300, midnight + 300);
    expected += 600;
    let rt = rt();
    rt.block_on(async {
        let dav = FakeDav::start(None).await;
        let be = backend_for(&dav);
        let out = sync(&a, &be, NOW).await;
        assert!(out.ok(), "{:?}", out.error);
        assert!(sync(&b, &be, NOW + 1).await.ok());
        assert!(sync(&b, &be, NOW + 2).await.ok());
        assert_eq!(usage_secs(&b, "yt"), expected, "3 dias de uso offline têm de chegar inteiros e uma vez só");
    });
    cleanup(&[&a, &b]);
}

#[test]
fn cloud_owner_repairs_truncated_own_batch_without_tamper_flag() {
    let (a, b) = two_devices();
    add_rule(&a, "yt", 3600);
    add_usage(&a, "iv_a", "yt", "DEV-A", NOW - 500, NOW - 200);
    add_rule(&b, "yt", 3600);
    let rt = rt();
    rt.block_on(async {
        let dav = FakeDav::start(None).await;
        let be = backend_for(&dav);
        assert!(sync(&a, &be, NOW).await.ok());
        let name = dav.names("DEV-A").remove(0);
        let full = dav_file(&dav, "DEV-A", &name);
        dav_put(&dav, "DEV-A", &name, full[..full.len() / 2].to_vec());

        let out_a = sync(&a, &be, NOW + 5).await;
        assert!(out_a.ok(), "{:?}", out_a.error);
        assert_eq!(out_a.reuploaded_batches, 1);
        assert!(!out_a.tamper_kinds.contains(&TAMPER_BATCH_CORRUPT.to_string()));
        assert!(!out_a.warnings.is_empty());

        let out_b = sync(&b, &be, NOW + 10).await;
        assert!(out_b.ok(), "{:?}", out_b.error);
        assert_eq!(usage_secs(&b, "yt"), 300);
    });
    cleanup(&[&a, &b]);
}

#[test]
fn cloud_tampered_length_field_still_flags_corrupt_not_truncated() {
    // Outro teste pode definir CHRONOS_VAULT_DIR, que desvia o tamper.log.
    let _env = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (a, b) = two_devices();
    add_rule(&a, "yt", 3600);
    add_usage(&a, "iv_a", "yt", "DEV-A", NOW - 500, NOW - 200);
    add_rule(&b, "yt", 3600);
    let rt = rt();
    rt.block_on(async {
        let dav = FakeDav::start(None).await;
        let be = backend_for(&dav);
        assert!(sync(&a, &be, NOW).await.ok());
        let name = dav.names("DEV-A").remove(0);
        let mut bytes = dav_file(&dav, "DEV-A", &name);
        // Adultera o campo total_len no cabeçalho (bytes 13..17) para tentar simular truncamento.
        bytes[13] ^= 0x10;
        dav_put(&dav, "DEV-A", &name, bytes);

        let out_b = sync(&b, &be, NOW + 5).await;
        assert_eq!(out_b.downloaded_entries, 0);
        assert!(
            out_b.tamper_kinds.contains(&TAMPER_BATCH_CORRUPT.to_string()),
            "adulteração de total_len tem de gerar TAMPER_BATCH_CORRUPT: {:?}",
            out_b
        );
    });
    cleanup(&[&a, &b]);
}

fn open_isolated_dev(id: &'static str, gk_dir: &Arc<TempDirGuard>, db_dir: &TempDirGuard) -> Dev {
    let db_path = db_dir.path(&format!("{id}.sqlite"));
    let _ = std::fs::remove_file(&db_path);
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         CREATE TABLE app_config (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at_utc INTEGER NOT NULL);
         CREATE TABLE rules (
            entity_id TEXT PRIMARY KEY, display_name TEXT NOT NULL, daily_quota_seconds INTEGER NOT NULL,
            is_blocked_completely INTEGER NOT NULL DEFAULT 0, mode TEXT NOT NULL, ratchet_locked_until_utc INTEGER,
            updated_at_utc INTEGER NOT NULL, target_type TEXT NOT NULL DEFAULT 'APP', pattern TEXT,
            weekend_quota_seconds INTEGER, schedule_json TEXT, reason TEXT, icon TEXT);
         CREATE TABLE usage_intervals (
            interval_id TEXT PRIMARY KEY, entity_id TEXT NOT NULL, device_id TEXT NOT NULL,
            started_at_utc INTEGER NOT NULL, ended_at_utc INTEGER NOT NULL, synced INTEGER NOT NULL DEFAULT 0,
            FOREIGN KEY (entity_id) REFERENCES rules (entity_id));
         CREATE TABLE open_attempts (
            id TEXT PRIMARY KEY, entity TEXT NOT NULL, rule_id TEXT NOT NULL, kind TEXT NOT NULL,
            ts_utc INTEGER NOT NULL, device_id TEXT NOT NULL);",
    )
    .unwrap();
    crate::db::migrate_sync_tables(&conn).unwrap();
    for (k, v) in [
        ("device_id", id),
        ("app_mode", "SELF_CONTROL"),
        ("device_role", "NONE"),
    ] {
        conn.execute(
            "INSERT INTO app_config (key, value, updated_at_utc) VALUES (?1, ?2, 1000)",
            [k, v],
        )
        .unwrap();
    }
    let db = Arc::new(Mutex::new(conn));
    Dev {
        id,
        ctx: SyncContext {
            db: SyncDb::Isolated(Arc::clone(&db)),
            keys: DeviceKeys::generate().unwrap(),
            live_keys: None,
            group_key_path: gk_dir.path(&format!("gk_{id}.json")),
            listen_port: 0,
            on_remote_change: None,
        },
        db,
        path: db_path,
        _gk_dir: Arc::clone(gk_dir),
    }
}

fn pair_parent_child_isolated(p: &Dev, c: &Dev) {
    set_config(p, "app_mode", "PARENTAL");
    set_config(p, "device_role", "PARENT");
    register_paired_device(&p.db.lock(), c.id, "Filho", "CHILD", &c.ctx.keys.public_keys(), NOW)
        .unwrap();

    set_config(c, "app_mode", "PARENTAL");
    set_config(c, "device_role", "CHILD");
    set_config(c, "anti_cheat_mode", "CHALLENGE");
    register_paired_device(&c.db.lock(), p.id, "Pai", "PARENT", &p.ctx.keys.public_keys(), NOW)
        .unwrap();
}

fn read_tamper_log(db_dir: &TempDirGuard) -> String {
    std::fs::read_to_string(db_dir.path("tamper.log")).unwrap_or_default()
}

fn add_parental_rule(dev: &Dev, entity: &str, quota: i64) {
    dev.db
        .lock()
        .execute(
            "INSERT OR REPLACE INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern)
             VALUES (?1, ?1, ?2, 'PARENTAL', ?3, 'SITE', ?1)",
            rusqlite::params![entity, quota, NOW],
        )
        .unwrap();
}

#[test]
fn adv_cloud_stale_epoch_inflated_range_does_not_swallow_real_batches() {
    // Outro teste pode definir CHRONOS_VAULT_DIR, que desvia o tamper.log.
    let _env = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gk_dir = Arc::new(TempDirGuard::new("stale_a_gk"));
    let db_dir_a = TempDirGuard::new("stale_a_dba");
    let db_dir_b = TempDirGuard::new("stale_a_dbb");
    let p = open_isolated_dev("DEV-A", &gk_dir, &db_dir_a);
    let c = open_isolated_dev("DEV-B", &gk_dir, &db_dir_b);
    pair_parent_child_isolated(&p, &c);

    let gk1 = GroupKeyState::generate_initial().unwrap();
    let gk2 = gk1.rotated().unwrap();
    gk1.save_at(&p.ctx.group_key_path).unwrap();
    gk1.save_at(&c.ctx.group_key_path).unwrap();

    // Fase 1 (época 1): pai cria regra inicial + 3 usos (seq 1..=4) e filho sincroniza.
    p.db.lock()
        .execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern)
             VALUES ('base', 'Base', 3600, 'PARENTAL', ?1, 'SITE', 'base.example')",
            [NOW - 1000],
        )
        .unwrap();
    for i in 1..=3 {
        add_usage(&p, &format!("iv_b_{i}"), "base", "DEV-A", NOW - 900 + i * 10, NOW - 895 + i * 10);
    }

    let rt = rt();
    rt.block_on(async {
        let dav = FakeDav::start(None).await;
        let be = backend_for(&dav);
        assert!(sync(&p, &be, NOW - 500).await.ok());
        assert!(sync(&c, &be, NOW - 490).await.ok());
        assert_eq!(remote_journal_head(&c.db.lock(), "DEV-A").unwrap().0, 4);

        // Rotação para época 2.
        gk2.save_at(&p.ctx.group_key_path).unwrap();
        gk2.save_at(&c.ctx.group_key_path).unwrap();

        // Lote falso de época 1 com nome inflado 5-1000.chronos na pasta do pai.
        let fake_batch = crate::sync::merge::export_local_batch_range(&p.db.lock(), "DEV-A", 1, 4, 1)
            .unwrap()
            .unwrap();
        let fake_sealed = crate::sync::packet::seal_batch(&gk1.group_key, &fake_batch).unwrap();
        dav_put(&dav, "DEV-A", "5-1000.chronos", fake_sealed);

        // Pai gera lotes reais na época 2: 5-10 (regra rígida 1) e 11-20 (regra rígida 2 + uso).
        p.db.lock()
            .execute(
                "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern)
                 VALUES ('strict1', 'Strict1', 300, 'PARENTAL', ?1, 'SITE', 'strict1.example')",
                [NOW],
            )
            .unwrap();
        for i in 1..=5 {
            add_usage(&p, &format!("iv_s1_{i}"), "strict1", "DEV-A", NOW + i * 20, NOW + i * 20 + 10);
        }
        {
            let conn = p.db.lock();
            crate::sync::merge::capture_local_outbox(&conn, &p.ctx.keys, "DEV-A", NOW + 200).unwrap();
            let b1 = crate::sync::merge::export_local_batch_range(&conn, "DEV-A", 5, 10, 2)
                .unwrap()
                .unwrap();
            be.put("DEV-A", "5-10.chronos", crate::sync::packet::seal_batch(&gk2.group_key, &b1).unwrap())
                .await
                .unwrap();
        }

        p.db.lock()
            .execute(
                "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern)
                 VALUES ('strict2', 'Strict2', 120, 'PARENTAL', ?1, 'SITE', 'strict2.example')",
                [NOW + 300],
            )
            .unwrap();
        for i in 1..=9 {
            add_usage(&p, &format!("iv_s2_{i}"), "strict2", "DEV-A", NOW + 300 + i * 20, NOW + 300 + i * 20 + 10);
        }
        {
            let conn = p.db.lock();
            crate::sync::merge::capture_local_outbox(&conn, &p.ctx.keys, "DEV-A", NOW + 500).unwrap();
            let b2 = crate::sync::merge::export_local_batch_range(&conn, "DEV-A", 11, 20, 2)
                .unwrap()
                .unwrap();
            be.put("DEV-A", "11-20.chronos", crate::sync::packet::seal_batch(&gk2.group_key, &b2).unwrap())
                .await
                .unwrap();
        }

        // Filho sincroniza: 5-10 e 11-20 NÃO podem ser engolidos por 5-1000!
        let out = sync(&c, &be, NOW + 600).await;
        assert!(out.ok(), "{:?}", out.error);
        let q1: i64 = c
            .db
            .lock()
            .query_row("SELECT daily_quota_seconds FROM rules WHERE entity_id = 'strict1'", [], |r| r.get(0))
            .unwrap();
        let q2: i64 = c
            .db
            .lock()
            .query_row("SELECT daily_quota_seconds FROM rules WHERE entity_id = 'strict2'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(q1, 300);
        assert_eq!(q2, 120);
        assert_eq!(remote_journal_head(&c.db.lock(), "DEV-A").unwrap().0, 20);
        assert!(
            out.tamper_kinds.contains(&TAMPER_STALE_EPOCH_SKIP.to_string()),
            "esperado TAMPER_STALE_EPOCH_SKIP: {:?}",
            out.tamper_kinds
        );
        assert!(out.reserve_engaged, "com AB ativo, pulo por época antiga deve acionar reserva");
        assert!(!out.warnings.is_empty());
        let log = read_tamper_log(&db_dir_b);
        assert!(
            log.contains(TAMPER_STALE_EPOCH_SKIP) && log.contains("DEV-A"),
            "tamper.log deveria registrar TAMPER_STALE_EPOCH_SKIP e aparelho: {log}"
        );

        // Próximo lote real (21-21) chega depois: head NÃO pode ter ficado preso em 1000.
        p.db.lock()
            .execute(
                "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern)
                 VALUES ('strict3', 'Strict3', 60, 'PARENTAL', ?1, 'SITE', 'strict3.example')",
                [NOW + 700],
            )
            .unwrap();
        {
            let conn = p.db.lock();
            crate::sync::merge::capture_local_outbox(&conn, &p.ctx.keys, "DEV-A", NOW + 710).unwrap();
            let b3 = crate::sync::merge::export_local_batch_range(&conn, "DEV-A", 21, 21, 2)
                .unwrap()
                .unwrap();
            be.put("DEV-A", "21-21.chronos", crate::sync::packet::seal_batch(&gk2.group_key, &b3).unwrap())
                .await
                .unwrap();
        }
        let out2 = sync(&c, &be, NOW + 720).await;
        assert!(out2.ok(), "{:?}", out2.error);
        let q3: i64 = c
            .db
            .lock()
            .query_row("SELECT daily_quota_seconds FROM rules WHERE entity_id = 'strict3'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(q3, 60);
    });
}

#[test]
fn adv_cloud_stale_epoch_without_readable_version_skips_flags_and_reanchors() {
    // Outro teste pode definir CHRONOS_VAULT_DIR, que desvia o tamper.log.
    let _env = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gk_dir = Arc::new(TempDirGuard::new("stale_b_gk"));
    let db_dir_a = TempDirGuard::new("stale_b_dba");
    let db_dir_b = TempDirGuard::new("stale_b_dbb");
    let p = open_isolated_dev("DEV-A", &gk_dir, &db_dir_a);
    let c = open_isolated_dev("DEV-B", &gk_dir, &db_dir_b);
    pair_parent_child_isolated(&p, &c);

    let gk1 = GroupKeyState::generate_initial().unwrap();
    let gk2 = gk1.rotated().unwrap();
    gk1.save_at(&p.ctx.group_key_path).unwrap();
    gk1.save_at(&c.ctx.group_key_path).unwrap();

    p.db.lock()
        .execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern)
             VALUES ('yt', 'yt', 3600, 'PARENTAL', ?1, 'SITE', 'youtube.com')",
            [NOW - 500],
        )
        .unwrap();
    add_usage(&p, "iv_old", "yt", "DEV-A", NOW - 400, NOW - 300);

    let rt = rt();
    rt.block_on(async {
        let dav = FakeDav::start(None).await;
        let be = backend_for(&dav);
        assert!(sync(&p, &be, NOW - 200).await.ok());
        assert_eq!(dav.names("DEV-A"), vec!["1-2.chronos"]);

        gk2.save_at(&p.ctx.group_key_path).unwrap();
        gk2.save_at(&c.ctx.group_key_path).unwrap();

        add_usage(&p, "iv_new", "yt", "DEV-A", NOW - 100, NOW + 80);
        {
            let conn = p.db.lock();
            crate::sync::merge::capture_local_outbox(&conn, &p.ctx.keys, "DEV-A", NOW).unwrap();
            let batch3 = crate::sync::merge::export_local_batch_range(&conn, "DEV-A", 3, 3, 2)
                .unwrap()
                .unwrap();
            be.put("DEV-A", "3-3.chronos", crate::sync::packet::seal_batch(&gk2.group_key, &batch3).unwrap())
                .await
                .unwrap();
        }
        add_rule(&c, "yt", 3600);

        let out = sync(&c, &be, NOW + 10).await;
        assert!(out.ok(), "{:?}", out.error);
        assert!(!out.warnings.iter().any(|w| w.contains("lacuna")), "{:?}", out.warnings);
        assert_eq!(usage_secs(&c, "yt"), 180);
        assert!(out.tamper_kinds.contains(&TAMPER_STALE_EPOCH_SKIP.to_string()));
        assert!(out.reserve_engaged);
        assert!(
            out.warnings.iter().any(|w| w.contains("DEV-A") && w.contains("1-2")),
            "aviso deveria citar aparelho e intervalo pulado: {:?}",
            out.warnings
        );
        let log = read_tamper_log(&db_dir_b);
        assert!(
            log.contains(TAMPER_STALE_EPOCH_SKIP) && log.contains("DEV-A") && log.contains("1-2"),
            "tamper.log: {log}"
        );

        // Segunda rodada não duplica o tamper depois que head avançou para 3.
        let out2 = sync(&c, &be, NOW + 20).await;
        assert!(out2.ok(), "{:?}", out2.error);
        assert!(!out2.tamper_kinds.contains(&TAMPER_STALE_EPOCH_SKIP.to_string()));
    });
}

/// M35-STALE-SPAM (tela 17/12): lote de época antiga SEM lote legível depois (a cabeça não avança) gerava um alerta novo
/// de adulteração a cada rodada (50 alertas "Sincronização adulterada" no pai). Avisar uma vez por aparelho+faixa.
#[test]
fn m35_stale_epoch_without_newer_batch_alerts_only_once() {
    let gk_dir = Arc::new(TempDirGuard::new("stale_s_gk"));
    let db_dir_a = TempDirGuard::new("stale_s_dba");
    let db_dir_b = TempDirGuard::new("stale_s_dbb");
    let p = open_isolated_dev("DEV-A", &gk_dir, &db_dir_a);
    let c = open_isolated_dev("DEV-B", &gk_dir, &db_dir_b);
    pair_parent_child_isolated(&p, &c);

    let gk1 = GroupKeyState::generate_initial().unwrap();
    let gk2 = gk1.rotated().unwrap();
    gk1.save_at(&p.ctx.group_key_path).unwrap();
    gk1.save_at(&c.ctx.group_key_path).unwrap();
    p.db.lock()
        .execute(
            "INSERT INTO rules (entity_id, display_name, daily_quota_seconds, mode, updated_at_utc, target_type, pattern)
             VALUES ('yt', 'yt', 3600, 'PARENTAL', ?1, 'SITE', 'youtube.com')",
            [NOW - 500],
        )
        .unwrap();
    add_usage(&p, "iv_old", "yt", "DEV-A", NOW - 400, NOW - 300);

    let rt = rt();
    rt.block_on(async {
        let dav = FakeDav::start(None).await;
        let be = backend_for(&dav);
        assert!(sync(&p, &be, NOW - 200).await.ok());
        gk2.save_at(&c.ctx.group_key_path).unwrap();
        add_rule(&c, "yt", 3600);

        let out = sync(&c, &be, NOW + 10).await;
        assert!(out.ok(), "{:?}", out.error);
        assert!(out.tamper_kinds.contains(&TAMPER_STALE_EPOCH_SKIP.to_string()));
        let tampers = |c: &Dev| -> i64 {
            c.db.lock()
                .query_row("SELECT COUNT(*) FROM sync_journal_local WHERE payload_type = 'tamper_event'", [], |r| r.get(0))
                .unwrap()
        };
        let after_first = tampers(&c);
        for i in 0..3 {
            let out2 = sync(&c, &be, NOW + 20 + i * 300).await;
            assert!(out2.ok(), "{:?}", out2.error);
            assert!(!out2.tamper_kinds.contains(&TAMPER_STALE_EPOCH_SKIP.to_string()), "rodada {i}: {:?}", out2.tamper_kinds);
        }
        assert_eq!(tampers(&c), after_first);
    });
}

#[test]
fn adv_cloud_stale_epoch_consecutive_blobs_coalesce_into_one_tamper() {
    // Outro teste pode definir CHRONOS_VAULT_DIR, que desvia o tamper.log.
    let _env = crate::tests::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let gk_dir = Arc::new(TempDirGuard::new("stale_c_gk"));
    let db_dir_a = TempDirGuard::new("stale_c_dba");
    let db_dir_b = TempDirGuard::new("stale_c_dbb");
    let p = open_isolated_dev("DEV-A", &gk_dir, &db_dir_a);
    let c = open_isolated_dev("DEV-B", &gk_dir, &db_dir_b);
    pair_parent_child_isolated(&p, &c);

    let gk1 = GroupKeyState::generate_initial().unwrap();
    let gk2 = gk1.rotated().unwrap();
    gk1.save_at(&p.ctx.group_key_path).unwrap();
    gk1.save_at(&c.ctx.group_key_path).unwrap();

    let rt = rt();
    rt.block_on(async {
        let dav = FakeDav::start(None).await;
        let be = backend_for(&dav);

        add_parental_rule(&p, "yt", 3600);
        add_usage(&p, "iv_1", "yt", "DEV-A", NOW - 500, NOW - 400);
        {
            let conn = p.db.lock();
            crate::sync::merge::capture_local_outbox(&conn, &p.ctx.keys, "DEV-A", NOW - 350).unwrap();
            let b1 = crate::sync::merge::export_local_batch_range(&conn, "DEV-A", 1, 2, 1)
                .unwrap()
                .unwrap();
            be.put("DEV-A", "1-2.chronos", crate::sync::packet::seal_batch(&gk1.group_key, &b1).unwrap())
                .await
                .unwrap();
        }
        add_usage(&p, "iv_2", "yt", "DEV-A", NOW - 300, NOW - 200);
        add_usage(&p, "iv_3", "yt", "DEV-A", NOW - 190, NOW - 100);
        {
            let conn = p.db.lock();
            crate::sync::merge::capture_local_outbox(&conn, &p.ctx.keys, "DEV-A", NOW - 50).unwrap();
            let b2 = crate::sync::merge::export_local_batch_range(&conn, "DEV-A", 3, 4, 1)
                .unwrap()
                .unwrap();
            be.put("DEV-A", "3-4.chronos", crate::sync::packet::seal_batch(&gk1.group_key, &b2).unwrap())
                .await
                .unwrap();
        }

        gk2.save_at(&p.ctx.group_key_path).unwrap();
        gk2.save_at(&c.ctx.group_key_path).unwrap();
        add_usage(&p, "iv_4", "yt", "DEV-A", NOW - 40, NOW + 60);
        {
            let conn = p.db.lock();
            crate::sync::merge::capture_local_outbox(&conn, &p.ctx.keys, "DEV-A", NOW).unwrap();
            let b3 = crate::sync::merge::export_local_batch_range(&conn, "DEV-A", 5, 5, 2)
                .unwrap()
                .unwrap();
            be.put("DEV-A", "5-5.chronos", crate::sync::packet::seal_batch(&gk2.group_key, &b3).unwrap())
                .await
                .unwrap();
        }
        add_parental_rule(&c, "yt", 3600);

        let out = sync(&c, &be, NOW + 10).await;
        assert!(out.ok(), "{:?}", out.error);
        assert_eq!(usage_secs(&c, "yt"), 100);
        let skip_count = out
            .tamper_kinds
            .iter()
            .filter(|k| k.as_str() == TAMPER_STALE_EPOCH_SKIP)
            .count();
        assert_eq!(skip_count, 1, "dois blobs seguidos devem gerar 1 único tamper: {:?}", out.tamper_kinds);
        let log = read_tamper_log(&db_dir_b);
        assert!(
            log.contains(TAMPER_STALE_EPOCH_SKIP) && log.contains("1-4"),
            "tamper.log deve conter intervalo total 1-4: {log}"
        );
        assert!(
            out.warnings.iter().any(|w| w.contains("DEV-A") && w.contains("1-4")),
            "aviso deve citar intervalo total 1-4: {:?}",
            out.warnings
        );
    });
}

#[test]
fn adv_cloud_stale_epoch_malformed_filename_ignored_with_warning() {
    let gk_dir = Arc::new(TempDirGuard::new("stale_d_gk"));
    let db_dir_a = TempDirGuard::new("stale_d_dba");
    let db_dir_b = TempDirGuard::new("stale_d_dbb");
    let p = open_isolated_dev("DEV-A", &gk_dir, &db_dir_a);
    let c = open_isolated_dev("DEV-B", &gk_dir, &db_dir_b);
    pair_parent_child_isolated(&p, &c);

    let gk1 = GroupKeyState::generate_initial().unwrap();
    let gk2 = gk1.rotated().unwrap();
    gk2.save_at(&p.ctx.group_key_path).unwrap();
    gk2.save_at(&c.ctx.group_key_path).unwrap();

    add_parental_rule(&p, "yt", 1200);
    add_usage(&p, "iv_1", "yt", "DEV-A", NOW - 200, NOW - 50);

    let rt = rt();
    rt.block_on(async {
        let dav = FakeDav::start(None).await;
        let be = backend_for(&dav);
        assert!(sync(&p, &be, NOW).await.ok());

        // Blob antigo com nomes mal formados na pasta do pai.
        let fake_batch = crate::sync::merge::export_local_batch_range(&p.db.lock(), "DEV-A", 1, 2, 1)
            .unwrap()
            .unwrap();
        let fake_sealed = crate::sync::packet::seal_batch(&gk1.group_key, &fake_batch).unwrap();
        dav_put(&dav, "DEV-A", "DEV-A-5-1000.chronos", fake_sealed.clone());
        dav_put(&dav, "DEV-A", "10-5.chronos", fake_sealed);

        let out = sync(&c, &be, NOW + 10).await;
        assert!(out.ok(), "{:?}", out.error);
        assert_eq!(usage_secs(&c, "yt"), 150);
        assert!(
            out.warnings.iter().any(|w| w.contains("DEV-A-5-1000.chronos")),
            "esperado aviso para nome mal formado: {:?}",
            out.warnings
        );
        assert!(
            out.warnings.iter().any(|w| w.contains("10-5.chronos")),
            "esperado aviso para intervalo invertido mal formado: {:?}",
            out.warnings
        );
    });
}

/// PARENTAL-GROUP-JOIN (Claude 14/12), nível API: C1 (DEV-A) foi pareado com o pai e deixou o convite na nuvem do grupo;
/// na rodada seguinte de C2 (DEV-B, ainda com a chave antiga) ele entra no controle parental sozinho. Um 3º aparelho que
/// não é do grupo não entra, e o arquivo de convite não atrapalha a rodada de quem não é convidado.
#[test]
fn pgj_sibling_joins_parental_from_invite_in_real_cloud_round() {
    use crate::sync::journal::encode_hex;
    use crate::sync::pgj::{invite_file, seal_invite, ParentalInvite};
    use crate::sync::registry::{create_group, join_group, GROUP_FOLDER};
    let rt = rt();
    let dav = rt.block_on(FakeDav::start(None));
    let backend = backend_for(&dav);
    let a = fresh_device("DEV-A");
    let b = fresh_device("DEV-B");
    rt.block_on(create_group(&a.ctx, &backend, "segredo-123", NOW)).unwrap();
    rt.block_on(join_group(&b.ctx, &backend, "segredo-123", NOW + 1)).unwrap();
    let out = rt.block_on(cloud_sync_once(&a.ctx, &backend, &HashSet::new(), NOW + 2));
    assert!(out.ok(), "{:?}", out.error);
    let old_group = GroupKeyState::load_at(&a.ctx.group_key_path).unwrap().unwrap();

    let parent = DeviceKeys::generate().unwrap();
    let invite = ParentalInvite {
        inviter_device_id: "DEV-A".into(),
        parent_device_id: "DEV-PAI".into(),
        parent_display_name: "PC do pai".into(),
        parent_platform: "linux".into(),
        parent_ed25519_public_hex: encode_hex(&parent.ed25519_public_bytes()),
        parent_x25519_public_hex: encode_hex(&parent.x25519_public_bytes()),
        group_key_hex: encode_hex(&[0x42u8; 32]),
        key_epoch: 9,
        guardian_password_hash: "pbkdf2-sha256:1000:abcd:ef01".into(),
        cloud_account: None,
        created_at_utc: NOW + 3,
        parent_now_utc: Some(NOW + 3),
    };
    let blob = seal_invite(&old_group, &a.ctx.keys, &invite).unwrap();
    rt.block_on(backend.put(GROUP_FOLDER, &invite_file("DEV-A"), blob)).unwrap();

    let out_b = rt.block_on(cloud_sync_once(&b.ctx, &backend, &HashSet::new(), NOW + 4));
    assert!(out_b.ok(), "{:?}", out_b.error);
    let cfg = |d: &Dev, k: &str| -> String {
        d.db.lock().query_row("SELECT value FROM app_config WHERE key=?1", [k], |r| r.get(0)).unwrap_or_default()
    };
    assert_eq!(cfg(&b, "app_mode"), "PARENTAL");
    assert_eq!(cfg(&b, "device_role"), "CHILD");
    let gb = GroupKeyState::load_at(&b.ctx.group_key_path).unwrap().unwrap();
    assert_eq!((gb.group_key.as_bytes(), gb.key_epoch), (&[0x42u8; 32], 9));
    let parent_row = crate::sync::merge::get_paired_device(&b.db.lock(), "DEV-PAI").unwrap().unwrap();
    assert_eq!(parent_row.role, "PARENT");

    // Um aparelho de fora do grupo (sem a chave antiga) não abre o convite e segue como estava.
    let x = fresh_device("DEV-X");
    rt.block_on(create_group(&x.ctx, &backend_for(&rt.block_on(FakeDav::start(None))), "outra-senha-9", NOW)).unwrap();
    let out_x = rt.block_on(cloud_sync_once(&x.ctx, &backend, &HashSet::new(), NOW + 5));
    let _ = out_x;
    assert_ne!(cfg(&x, "app_mode"), "PARENTAL");

    for d in [a, b, x] {
        let _ = std::fs::remove_file(&d.path);
    }
}

fn no_client_endpoints(api: &FakeApi) -> super::backend::Endpoints {
    let mut ep = api.endpoints();
    ep.client = None;
    ep.disable_embedded_client = true;
    ep
}

fn save_oauth_account(dev: &Dev, provider: &str, access: &str, refresh: &str, expires_at: i64) -> PathBuf {
    let path = account_path(&dev.ctx.group_key_path);
    let acc = CloudAccount {
        provider: provider.into(),
        label: super::account::provider_display_name(provider).into(),
        access_token: access.into(),
        refresh_token: refresh.into(),
        expires_at_utc: expires_at,
        ..Default::default()
    };
    save_account(&path, &acc).unwrap();
    path
}

#[test]
fn cloud_no_client_id_gdrive_expired_token_does_not_tamper_and_keeps_account() {
    let (a, _b) = two_devices();
    add_rule(&a, "yt", 3600);
    let rt = rt();
    rt.block_on(async {
        let api = FakeApi::start().await;
        let acc_path = save_oauth_account(&a, "gdrive", "tok-1", "ref-ok", 0);
        let be_ok = CloudBackend::with_endpoints(
            load_account(&acc_path).unwrap().unwrap(),
            Some(acc_path.clone()),
            api.endpoints(),
        );
        assert!(sync(&a, &be_ok, NOW).await.ok());
        assert!(load_state(&a.db.lock()).verified);

        // Build sem client ID + token vencido na conta salva anteriormente.
        save_oauth_account(&a, "gdrive", "tok-velho", "ref-ok", 1);
        let be_no_id = CloudBackend::with_endpoints(
            load_account(&acc_path).unwrap().unwrap(),
            Some(acc_path.clone()),
            no_client_endpoints(&api),
        );
        let out = sync(&a, &be_no_id, NOW + 10).await;
        assert!(!out.ok());
        assert!(!out.unauthorized, "provedor sem client ID não é credencial revogada: {:?}", out.error);
        assert!(out.tamper_kinds.is_empty(), "{:?}", out.tamper_kinds);
        assert!(!out.reserve_engaged);
        assert_eq!(
            out.error.as_deref(),
            Some("Google Drive não está disponível nesta versão do Chronos. Atualize o app ou conecte outra nuvem.")
        );
        assert!(tamper_kinds_in_local_journal(&a).is_empty());
        assert_eq!(load_state(&a.db.lock()).tamper_count, 0);

        let kept = load_account(&acc_path).unwrap().expect("conta deve permanecer intacta");
        assert_eq!(kept.provider, "gdrive");
        assert_eq!(kept.refresh_token, "ref-ok");

        // Volta sozinho num build com client ID usando a conta intacta.
        let be_back = CloudBackend::with_endpoints(kept, Some(acc_path), api.endpoints());
        let out_back = sync(&a, &be_back, NOW + 20).await;
        assert!(out_back.ok(), "{:?}", out_back.error);
        assert!(load_state(&a.db.lock()).last_error.is_none());
        assert_eq!(load_state(&a.db.lock()).tamper_count, 0);
    });
    cleanup(&[&a, &_b]);
}

#[test]
fn cloud_no_client_id_with_anti_cheat_does_not_engage_reserve_and_keeps_protections() {
    let (a, b) = two_devices();
    add_rule(&a, "yt", 3600);
    add_rule(&b, "yt", 3600);
    add_usage(&b, "iv_b", "yt", "DEV-B", NOW - 3000, NOW - 1000);
    set_config(&a, "anti_cheat_mode", "CHALLENGE");
    let rt = rt();
    rt.block_on(async {
        let api = FakeApi::start().await;
        let acc_path = save_oauth_account(&a, "gdrive", "tok-1", "ref-ok", 0);
        let be_ok = CloudBackend::with_endpoints(
            load_account(&acc_path).unwrap().unwrap(),
            Some(acc_path.clone()),
            api.endpoints(),
        );
        assert!(sync(&a, &be_ok, NOW).await.ok());

        save_oauth_account(&a, "gdrive", "tok-velho", "ref-ok", 1);
        let be_no_id = CloudBackend::with_endpoints(
            load_account(&acc_path).unwrap().unwrap(),
            Some(acc_path.clone()),
            no_client_endpoints(&api),
        );
        for i in 1..=5 {
            let out = sync(&a, &be_no_id, NOW + i * 60).await;
            assert!(!out.unauthorized);
            assert!(out.tamper_kinds.is_empty(), "{:?}", out.tamper_kinds);
            assert!(!out.reserve_engaged, "sem client ID nunca aciona reserva");
        }
        assert_eq!(load_state(&a.db.lock()).tamper_count, 0);
        assert!(tamper_kinds_in_local_journal(&a).is_empty());
        assert!(load_account(&acc_path).unwrap().is_some());

        // Proteções locais seguem ativas sob Anti-Burla.
        assert!(crate::sync::merge::local_anti_cheat_active(&a.db.lock(), NOW + 300));
        let err = disconnect_account(&a.db.lock(), &a.ctx.keys, &a.ctx.group_key_path, NOW + 300).unwrap_err();
        assert!(matches!(err, SyncError::LooseningRejected { .. }), "{err:?}");
        let quota: i64 = a
            .db
            .lock()
            .query_row("SELECT daily_quota_seconds FROM rules WHERE entity_id = 'yt'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(quota, 3600);
    });
    cleanup(&[&a, &b]);
}

#[test]
fn cloud_revoked_invalid_grant_records_one_tamper() {
    let (a, _b) = two_devices();
    add_rule(&a, "yt", 3600);
    set_config(&a, "anti_cheat_mode", "CHALLENGE");
    let rt = rt();
    rt.block_on(async {
        let api = FakeApi::start().await;
        let be_ok = oauth_backend(&api, "gdrive", "tok-1", 0);
        assert!(sync(&a, &be_ok, NOW).await.ok());

        let be_revoked = CloudBackend::with_endpoints(
            CloudAccount {
                provider: "gdrive".into(),
                label: "Google Drive".into(),
                access_token: "tok-velho".into(),
                refresh_token: "revoked-ref".into(),
                expires_at_utc: 1,
                ..Default::default()
            },
            None,
            api.endpoints(),
        );
        let out = sync(&a, &be_revoked, NOW + 10).await;
        assert!(out.unauthorized);
        assert_eq!(out.tamper_kinds, vec![TAMPER_TOKEN_REVOKED.to_string()]);
        assert!(out.reserve_engaged);
        assert_eq!(load_state(&a.db.lock()).tamper_count, 1);
        assert_eq!(tamper_kinds_in_local_journal(&a), vec![TAMPER_TOKEN_REVOKED.to_string()]);
    });
    cleanup(&[&a, &_b]);
}

#[test]
fn cloud_revoked_10_rounds_records_only_one_tamper() {
    let (a, _b) = two_devices();
    add_rule(&a, "yt", 3600);
    set_config(&a, "anti_cheat_mode", "CHALLENGE");
    let rt = rt();
    rt.block_on(async {
        let api = FakeApi::start().await;
        let be_ok = oauth_backend(&api, "gdrive", "tok-1", 0);
        assert!(sync(&a, &be_ok, NOW).await.ok());

        let be_revoked = CloudBackend::with_endpoints(
            CloudAccount {
                provider: "gdrive".into(),
                label: "Google Drive".into(),
                access_token: "tok-velho".into(),
                refresh_token: "revoked-ref".into(),
                expires_at_utc: 1,
                ..Default::default()
            },
            None,
            api.endpoints(),
        );
        for round in 1..=10 {
            let out = sync(&a, &be_revoked, NOW + round * 60).await;
            assert!(out.unauthorized, "round {round}");
            if round == 1 {
                assert_eq!(out.tamper_kinds, vec![TAMPER_TOKEN_REVOKED.to_string()]);
                assert!(out.reserve_engaged);
            } else {
                assert!(out.tamper_kinds.is_empty(), "round {round} repetiu tamper: {:?}", out.tamper_kinds);
            }
        }
        assert_eq!(load_state(&a.db.lock()).tamper_count, 1);
        assert_eq!(tamper_kinds_in_local_journal(&a).len(), 1);
    });
    cleanup(&[&a, &_b]);
}

#[test]
fn cloud_revoked_recovers_then_revokes_again_records_two_tampers() {
    let (a, _b) = two_devices();
    add_rule(&a, "yt", 3600);
    let rt = rt();
    rt.block_on(async {
        let api = FakeApi::start().await;
        let be_ok = oauth_backend(&api, "gdrive", "tok-1", 0);
        assert!(sync(&a, &be_ok, NOW).await.ok());

        let be_revoked = CloudBackend::with_endpoints(
            CloudAccount {
                provider: "gdrive".into(),
                label: "Google Drive".into(),
                access_token: "tok-velho".into(),
                refresh_token: "revoked-ref".into(),
                expires_at_utc: 1,
                ..Default::default()
            },
            None,
            api.endpoints(),
        );
        for r in 1..=3 {
            let out = sync(&a, &be_revoked, NOW + r * 10).await;
            assert!(out.unauthorized);
        }
        assert_eq!(load_state(&a.db.lock()).tamper_count, 1);

        // Recupera com refresh válido.
        let be_recover = oauth_backend(&api, "gdrive", "tok-velho", 1);
        let out_ok = sync(&a, &be_recover, NOW + 100).await;
        assert!(out_ok.ok(), "{:?}", out_ok.error);
        assert!(load_state(&a.db.lock()).last_error.is_none());

        // Revoga de novo → segundo tamper (e não mais que 2 em rodadas seguintes).
        for r in 1..=3 {
            let out = sync(&a, &be_revoked, NOW + 200 + r * 10).await;
            assert!(out.unauthorized);
        }
        assert_eq!(load_state(&a.db.lock()).tamper_count, 2);
        assert_eq!(tamper_kinds_in_local_journal(&a).len(), 2);
    });
    cleanup(&[&a, &_b]);
}

#[test]
fn cloud_valid_token_without_client_id_still_works() {
    let (a, _b) = two_devices();
    add_rule(&a, "yt", 3600);
    let rt = rt();
    rt.block_on(async {
        let api = FakeApi::start().await;
        let be = CloudBackend::with_endpoints(
            CloudAccount {
                provider: "gdrive".into(),
                label: "Google Drive".into(),
                access_token: "tok-1".into(),
                refresh_token: "ref-ok".into(),
                expires_at_utc: 0,
                ..Default::default()
            },
            None,
            no_client_endpoints(&api),
        );
        let out = sync(&a, &be, NOW).await;
        assert!(out.ok(), "{:?}", out.error);
        assert!(out.tamper_kinds.is_empty());
    });
    cleanup(&[&a, &_b]);
}

#[test]
fn cloud_empty_refresh_token_expired_access_returns_reconnect_message() {
    let (a, _b) = two_devices();
    add_rule(&a, "yt", 3600);
    let rt = rt();
    rt.block_on(async {
        let api = FakeApi::start().await;
        assert!(sync(&a, &oauth_backend(&api, "gdrive", "tok-1", 0), NOW).await.ok());

        let be_empty_ref = CloudBackend::with_endpoints(
            CloudAccount {
                provider: "gdrive".into(),
                label: "Google Drive".into(),
                access_token: "tok-velho".into(),
                refresh_token: String::new(),
                expires_at_utc: 1,
                ..Default::default()
            },
            None,
            no_client_endpoints(&api),
        );
        let out = sync(&a, &be_empty_ref, NOW + 10).await;
        assert!(out.unauthorized);
        assert_eq!(
            out.error.as_deref(),
            Some("Sessão da nuvem expirada: conecte a conta de novo.")
        );
    });
    cleanup(&[&a, &_b]);
}

#[test]
fn cloud_webdav_unchanged_and_401_tamper_once_per_state_change() {
    let (a, _b) = two_devices();
    add_rule(&a, "yt", 3600);
    let rt = rt();
    rt.block_on(async {
        let dav = FakeDav::start(None).await;
        let be = backend_for(&dav);
        assert!(sync(&a, &be, NOW).await.ok());

        dav.state.lock().reject = Some(401);
        for r in 1..=5 {
            let out = sync(&a, &be, NOW + r * 10).await;
            assert!(out.unauthorized);
        }
        assert_eq!(load_state(&a.db.lock()).tamper_count, 1);

        dav.state.lock().reject = None;
        assert!(sync(&a, &be, NOW + 100).await.ok());

        dav.state.lock().reject = Some(401);
        let out2 = sync(&a, &be, NOW + 200).await;
        assert!(out2.unauthorized);
        assert_eq!(out2.tamper_kinds, vec![TAMPER_TOKEN_REVOKED.to_string()]);
        assert_eq!(load_state(&a.db.lock()).tamper_count, 2);
    });
    cleanup(&[&a, &_b]);
}

#[test]
fn cloud_no_client_id_dropbox_and_onedrive_match_gdrive() {
    for (provider, expected_msg) in [
        (
            "dropbox",
            "Dropbox não está disponível nesta versão do Chronos. Atualize o app ou conecte outra nuvem.",
        ),
        (
            "onedrive",
            "OneDrive não está disponível nesta versão do Chronos. Atualize o app ou conecte outra nuvem.",
        ),
    ] {
        let (a, _b) = two_devices();
        add_rule(&a, "yt", 3600);
        let rt = rt();
        rt.block_on(async {
            let api = FakeApi::start().await;
            let acc_path = save_oauth_account(&a, provider, "tok-1", "ref-ok", 0);
            let be_ok = CloudBackend::with_endpoints(
                load_account(&acc_path).unwrap().unwrap(),
                Some(acc_path.clone()),
                api.endpoints(),
            );
            assert!(sync(&a, &be_ok, NOW).await.ok(), "{provider}");

            save_oauth_account(&a, provider, "tok-velho", "ref-ok", 1);
            let be_no_id = CloudBackend::with_endpoints(
                load_account(&acc_path).unwrap().unwrap(),
                Some(acc_path.clone()),
                no_client_endpoints(&api),
            );
            let out = sync(&a, &be_no_id, NOW + 10).await;
            assert!(!out.ok(), "{provider}");
            assert!(!out.unauthorized, "{provider}");
            assert!(out.tamper_kinds.is_empty(), "{provider}: {:?}", out.tamper_kinds);
            assert!(!out.reserve_engaged, "{provider}");
            assert_eq!(out.error.as_deref(), Some(expected_msg), "{provider}");
            assert_eq!(load_state(&a.db.lock()).tamper_count, 0, "{provider}");
            assert_eq!(load_account(&acc_path).unwrap().unwrap().provider, provider);
        });
        cleanup(&[&a, &_b]);
    }
}

#[test]
fn cloud_network_error_is_not_tamper() {
    let (a, _b) = two_devices();
    add_rule(&a, "yt", 3600);
    set_config(&a, "anti_cheat_mode", "CHALLENGE");
    let rt = rt();
    rt.block_on(async {
        let api = FakeApi::start().await;
        let be = oauth_backend(&api, "gdrive", "tok-1", 0);
        assert!(sync(&a, &be, NOW).await.ok());

        api.state.lock().force_status = Some(500);
        let out = sync(&a, &be, NOW + 10).await;
        assert!(!out.ok());
        assert!(!out.unauthorized);
        assert!(out.tamper_kinds.is_empty(), "{:?}", out.tamper_kinds);
        assert!(!out.reserve_engaged);
        assert_eq!(load_state(&a.db.lock()).tamper_count, 0);
        assert!(tamper_kinds_in_local_journal(&a).is_empty());
    });
    cleanup(&[&a, &_b]);
}

#[test]
fn cloud_guard_ipc_preserves_provider_unavailable_without_tamper() {
    use super::guard_ipc::{
        decode_cloud_ipc_response, CloudIpcResponse, GuardClientError,
    };
    let msg = super::account::provider_unavailable_message("gdrive");
    let resp = CloudIpcResponse::err_kind("provider_unavailable", msg.clone());
    let client_err = decode_cloud_ipc_response(resp).unwrap_err();
    assert_eq!(client_err, GuardClientError::ProviderUnavailable(msg.clone()));
    let sync_err = SyncError::from(client_err);
    assert_eq!(sync_err, SyncError::ProviderUnavailable(msg));
}

// ───────────── SWARM 23/12 (G-sync): defeitos provados na caça a bugs ─────────────

/// Drive responde 403 também para cota/limite de uso: não é acesso revogado (nem adulteração).
#[test]
fn gsync_drive_403_quota_or_rate_limit_is_not_token_revoked() {
    for reason in ["storageQuotaExceeded", "userRateLimitExceeded"] {
        let (a, b) = two_devices();
        add_rule(&a, "yt", 3600);
        set_config(&a, "anti_cheat_mode", "CHALLENGE");
        rt().block_on(async {
            let api = FakeApi::start().await;
            let be = oauth_backend(&api, "gdrive", "tok-1", 0);
            assert!(sync(&a, &be, NOW).await.ok());
            {
                let mut s = api.state.lock();
                s.force_status = Some(403);
                s.force_body = format!(r#"{{"error":{{"code":403,"errors":[{{"reason":"{reason}"}}]}}}}"#);
            }
            let out = sync(&a, &be, NOW + 10).await;
            assert!(!out.ok(), "{reason}");
            assert!(!out.unauthorized, "{reason}: {:?}", out.error);
            assert!(out.tamper_kinds.is_empty(), "{reason}: {:?}", out.tamper_kinds);
            assert!(!out.reserve_engaged, "{reason}");

            // 403 sem motivo de cota continua sendo acesso recusado.
            api.state.lock().force_body = r#"{"error":{"errors":[{"reason":"insufficientPermissions"}]}}"#.into();
            let out = sync(&a, &be, NOW + 20).await;
            assert!(out.unauthorized && out.tamper_kinds == vec![TAMPER_TOKEN_REVOKED.to_string()]);
        });
        cleanup(&[&a, &b]);
    }
}

/// 408/429 na renovação do token é falha passageira do provedor, não `invalid_grant`.
#[test]
fn gsync_token_refresh_throttled_is_not_token_revoked() {
    for status in [408u16, 429] {
        let (a, b) = two_devices();
        add_rule(&a, "yt", 3600);
        set_config(&a, "anti_cheat_mode", "CHALLENGE");
        rt().block_on(async {
            let api = FakeApi::start().await;
            assert!(sync(&a, &oauth_backend(&api, "dropbox", "tok-1", 0), NOW).await.ok());
            api.state.lock().token_status = Some(status);
            let out = sync(&a, &oauth_backend(&api, "dropbox", "tok-velho", 1), NOW + 10).await;
            assert!(!out.ok() && !out.unauthorized, "HTTP {status}: {:?}", out.error);
            assert!(out.tamper_kinds.is_empty(), "HTTP {status}: {:?}", out.tamper_kinds);
        });
        cleanup(&[&a, &b]);
    }
}

/// Relógio errado: o token parece válido aqui, mas o provedor responde 401. Renova e segue.
#[test]
fn gsync_401_with_token_that_looks_valid_refreshes_before_giving_up() {
    let (a, b) = two_devices();
    add_rule(&a, "yt", 3600);
    set_config(&a, "anti_cheat_mode", "CHALLENGE");
    rt().block_on(async {
        let api = FakeApi::start().await;
        assert!(sync(&a, &oauth_backend(&api, "gdrive", "tok-1", 0), NOW).await.ok());
        let far = crate::trusted_time::now_secs() + 10 * 86_400;
        let be = oauth_backend(&api, "gdrive", "tok-vencido", far);
        let out = sync(&a, &be, NOW + 10).await;
        assert!(out.ok(), "{:?}", out.error);
        assert!(out.tamper_kinds.is_empty(), "{:?}", out.tamper_kinds);
        assert_eq!(api.state.lock().refreshes, 1, "uma renovação só");
    });
    cleanup(&[&a, &b]);
}

/// Renovação de uma rodada em andamento não recria a conta desconectada nem troca a conta nova.
#[test]
fn gsync_token_refresh_does_not_resurrect_removed_or_replaced_account() {
    let (a, b) = two_devices();
    rt().block_on(async {
        let api = FakeApi::start().await;
        let path = save_oauth_account(&a, "gdrive", "tok-velho", "ref-ok", 1);
        let mk = || CloudBackend::with_endpoints(load_account(&path).unwrap().unwrap(), Some(path.clone()), api.endpoints());

        // Conta intacta: o token novo é gravado.
        mk().probe().await.unwrap();
        assert!(load_account(&path).unwrap().unwrap().access_token.starts_with("tok-"));
        assert_ne!(load_account(&path).unwrap().unwrap().access_token, "tok-velho");

        save_oauth_account(&a, "gdrive", "tok-velho", "ref-ok", 1);
        let running = mk();
        super::account::clear_account(&path).unwrap();
        running.probe().await.unwrap();
        assert!(load_account(&path).unwrap().is_none(), "conta desconectada voltou ao disco");

        save_oauth_account(&a, "gdrive", "tok-velho", "ref-ok", 1);
        let running = mk();
        save_oauth_account(&a, "dropbox", "tok-novo", "ref-novo", 0);
        running.probe().await.unwrap();
        assert_eq!(load_account(&path).unwrap().unwrap().provider, "dropbox", "conta trocada foi desfeita");
    });
    cleanup(&[&a, &b]);
}

/// Trocar de conta no meio de uma rodada: o estado da nuvem antiga não pode voltar, senão a conta
/// nova (vazia) parece uma pasta apagada.
#[test]
fn gsync_round_in_progress_does_not_restore_state_after_account_switch() {
    let (a, b) = two_devices();
    add_rule(&a, "yt", 3600);
    set_config(&a, "anti_cheat_mode", "CHALLENGE");
    rt().block_on(async {
        let old = FakeDav::start(None).await;
        let started = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        assert!(sync(&a, &backend_for(&old), NOW).await.ok());
        add_usage(&a, "iv1", "yt", "DEV-A", NOW + 10, NOW + 60);
        old.state.lock().hold_first_put = Some((Arc::clone(&started), Arc::clone(&release)));
        let ctx = a.ctx.clone();
        let be_old = backend_for(&old);
        let round = tokio::spawn(async move { cloud_sync_once(&ctx, &be_old, &HashSet::new(), NOW + 100).await });
        started.notified().await;
        clear_state(&a.db.lock());
        release.notify_one();
        round.await.unwrap();
        assert!(load_state(&a.db.lock()).own_uploaded.is_empty(), "estado da nuvem antiga voltou");

        let new = FakeDav::start(None).await;
        let out = sync(&a, &backend_for(&new), NOW + 200).await;
        assert!(out.ok(), "{:?}", out.error);
        assert!(out.tamper_kinds.is_empty(), "{:?}", out.tamper_kinds);
        assert!(!new.names("DEV-A").is_empty());
    });
    cleanup(&[&a, &b]);
}

/// Lote de par sumido e sem cópia local: alerta uma vez, não a cada rodada. Se voltar e sumir de
/// novo, alerta de novo.
#[test]
fn gsync_missing_peer_batch_without_local_copy_alerts_once_per_disappearance() {
    let (a, b) = two_devices();
    add_rule(&a, "yt", 3600);
    set_config(&a, "anti_cheat_mode", "CHALLENGE");
    rt().block_on(async {
        let dav = FakeDav::start(None).await;
        let be = backend_for(&dav);
        be.put("DEV-B", "1-3.chronos", b"ilegivel".to_vec()).await.unwrap();
        sync(&a, &be, NOW).await;
        dav.delete_file("DEV-B", "1-3.chronos");
        let missing = |o: &CloudSyncOutcome| {
            o.tamper_kinds.iter().filter(|k| *k == TAMPER_BATCH_MISSING || *k == TAMPER_FOLDER_WIPED).count()
        };
        let out = sync(&a, &be, NOW + 60).await;
        assert_eq!(missing(&out), 1, "{:?}", out.tamper_kinds);
        for i in 2..5 {
            let out = sync(&a, &be, NOW + i * 60).await;
            assert_eq!(missing(&out), 0, "rodada {i} repetiu o alerta");
            assert!(out.warnings.iter().any(|w| w.contains("sem cópia local")), "{:?}", out.warnings);
        }
        be.put("DEV-B", "1-3.chronos", b"ilegivel".to_vec()).await.unwrap();
        sync(&a, &be, NOW + 400).await;
        dav.delete_file("DEV-B", "1-3.chronos");
        assert_eq!(missing(&sync(&a, &be, NOW + 460).await), 1, "segundo sumiço também alerta");
    });
    cleanup(&[&a, &b]);
}

/// O alerta de lote sumido sai uma vez, mas a reserva de tempo continua valendo enquanto ele não volta.
#[test]
fn gsync2_missing_batch_keeps_reserve_engaged_every_round() {
    for (mode, engaged) in [("CHALLENGE", true), ("OFF", false)] {
        let (a, b) = two_devices();
        add_rule(&a, "yt", 3600);
        set_config(&a, "anti_cheat_mode", mode);
        rt().block_on(async {
            let dav = FakeDav::start(None).await;
            let be = backend_for(&dav);
            be.put("DEV-B", "1-3.chronos", b"ilegivel".to_vec()).await.unwrap();
            sync(&a, &be, NOW).await;
            dav.delete_file("DEV-B", "1-3.chronos");
            for i in 1..5 {
                let out = sync(&a, &be, NOW + i * 60).await;
                assert_eq!(out.reserve_engaged, engaged, "{mode}, rodada {i}");
            }
            be.put("DEV-B", "1-3.chronos", b"ilegivel".to_vec()).await.unwrap();
            sync(&a, &be, NOW + 400).await;
            assert!(load_state(&a.db.lock()).reported_missing.is_empty(), "{mode}: lote voltou, a pendência acaba");
        });
        cleanup(&[&a, &b]);
    }
}

/// Renovação de token em andamento no serviço não recria a conta desconectada nem desfaz a troca.
#[cfg(target_os = "linux")]
#[test]
fn gsync2_guard_save_hook_only_overwrites_the_same_account() {
    use super::account::CloudAccount;
    use super::guard_ipc::{LinuxVaultCloudStore, PrivilegedCloudStore};
    let dir = std::env::temp_dir().join(format!("chronos_gsync2_hook_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let store = LinuxVaultCloudStore {
        user: "alice".into(),
        db_path: dir.join("x.db"),
        account_file_override: Some(dir.join("conta.json")),
    };
    let acc = |provider: &str, access: &str, refresh: &str| CloudAccount {
        provider: provider.into(),
        access_token: access.into(),
        refresh_token: refresh.into(),
        ..CloudAccount::webdav("https://x", "", "")
    };
    let disk = || store.load_account().unwrap().map(|a| (a.provider.clone(), a.access_token.clone()));

    store.save_account(&acc("gdrive", "velho", "r1")).unwrap();
    let hook = store.save_hook();
    hook(&acc("gdrive", "t2", "r2")).unwrap();
    hook(&acc("gdrive", "t3", "r3")).unwrap();
    assert_eq!(disk(), Some(("gdrive".into(), "t3".into())), "renovações seguidas gravam, mesmo trocando o refresh");

    store.save_account(&acc("dropbox", "novo", "outro")).unwrap();
    let _ = hook(&acc("gdrive", "t4", "r3"));
    assert_eq!(disk(), Some(("dropbox".into(), "novo".into())), "conta trocada foi desfeita");

    store.clear_account().unwrap();
    let _ = hook(&acc("gdrive", "t5", "r3"));
    assert_eq!(disk(), None, "conta desconectada voltou ao disco");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Guard que demora a responder e conta a hora em que a chamada começou.
struct SlowGuard {
    connected: bool,
    entered: std::sync::mpsc::Sender<()>,
}

const SLOW_GUARD: std::time::Duration = std::time::Duration::from_millis(1500);

impl SlowGuard {
    fn wait(&self) {
        let _ = self.entered.send(());
        std::thread::sleep(SLOW_GUARD);
    }
}

impl super::guard_ipc::CloudGuardClient for SlowGuard {
    fn status(&self) -> Result<super::account::CloudAccountSummary, super::guard_ipc::GuardClientError> {
        self.wait();
        Ok(super::account::CloudAccountSummary { connected: self.connected, provider: "webdav".into(), ..Default::default() })
    }
    fn set_account(&self, _: &CloudAccount) -> Result<(), super::guard_ipc::GuardClientError> {
        self.wait();
        Ok(())
    }
    fn disconnect(&self, _: Option<&str>, _: bool) -> Result<(), super::guard_ipc::GuardClientError> {
        self.wait();
        Ok(())
    }
    fn probe(&self) -> Result<(), super::guard_ipc::GuardClientError> {
        Ok(())
    }
    fn list(&self, _: &str) -> Result<super::backend::ListOutcome, super::guard_ipc::GuardClientError> {
        Err(super::guard_ipc::GuardClientError::ServiceAbsent("teste".into()))
    }
    fn put(&self, _: &str, _: &str, _: &[u8]) -> Result<(), super::guard_ipc::GuardClientError> {
        Err(super::guard_ipc::GuardClientError::ServiceAbsent("teste".into()))
    }
    fn get(&self, _: &str, _: &str) -> Result<Vec<u8>, super::guard_ipc::GuardClientError> {
        Err(super::guard_ipc::GuardClientError::ServiceAbsent("teste".into()))
    }
}

/// Roda `op` com o Guard lento e confere que o banco continua livre (é dele que o `/api/check` depende).
fn assert_db_free_during_slow_guard(label: &str, ctx: &SyncContext, connected: bool, op: impl FnOnce(&SyncContext) + Send + 'static) {
    let (tx, rx) = std::sync::mpsc::channel();
    let worker_ctx = ctx.clone();
    let worker = std::thread::spawn(move || {
        let _scope = super::guard_ipc::TestGuardScope::install(Arc::new(SlowGuard { connected, entered: tx }));
        op(&worker_ctx);
    });
    let mut calls = 0;
    while rx.recv_timeout(SLOW_GUARD * 4).is_ok() {
        calls += 1;
        let t = std::time::Instant::now();
        ctx.db.with_conn(|c| Ok(load_state(c))).unwrap();
        assert!(t.elapsed().as_millis() < 500, "{label}: banco preso por {:?} esperando o Guard", t.elapsed());
    }
    worker.join().unwrap();
    assert!(calls > 0, "{label}: o Guard nem foi chamado");
}

#[test]
fn gsync2_slow_guard_does_not_hold_the_database() {
    let (a, b) = two_devices();
    let acc = CloudAccount::webdav("https://dav.exemplo.com", "u", "s");
    for mode in ["OFF", "CHALLENGE"] {
        set_config(&a, "anti_cheat_mode", mode);
        if mode == "CHALLENGE" {
            super::account::save_account(&account_path(&a.ctx.group_key_path), &acc).unwrap();
        }
        assert_db_free_during_slow_guard(&format!("rodada, {mode}"), &a.ctx, false, |ctx| {
            rt().block_on(async { sync_with_cloud_for_mode(ctx, &HashSet::new(), NOW).await });
        });
    }
    assert!(!account_path(&a.ctx.group_key_path).exists(), "conta migrada para o serviço");
    let acc2 = acc.clone();
    assert_db_free_during_slow_guard("gravar conta", &a.ctx, false, move |ctx| {
        save_cloud_account(&ctx.db, &ctx.group_key_path, &acc2, NOW).unwrap();
    });
    assert_db_free_during_slow_guard("estado", &a.ctx, true, |ctx| {
        assert!(resolve_cloud_status(&ctx.db, &ctx.group_key_path, NOW).unwrap().is_some());
    });
    cleanup(&[&a, &b]);
}
