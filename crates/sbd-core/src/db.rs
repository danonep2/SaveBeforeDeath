//! Persistência em SQLite (`savebeforedeath.db` na pasta de dados).
//!
//! O banco é a fonte da verdade: o app e o CLI abrem o mesmo arquivo e cada
//! operação altera só as linhas que precisa, dentro de uma transação. Assim os
//! dois podem rodar ao mesmo tempo sem um apagar o que o outro gravou.
//!
//! - Modo WAL: leituras não bloqueiam escritas e vice-versa.
//! - Escritas usam `BEGIN IMMEDIATE`: quem chega depois espera (`busy_timeout`).
//! - A sincronização de um repositório é reservada com uma "concessão"
//!   (`sync_owner` / `sync_until`) renovada enquanto o git roda. Se o processo
//!   morrer, a concessão vence sozinha e outro processo pode sincronizar.
//! - Na primeira abertura, os antigos `repos.json`, `activity.json` e
//!   `settings.json` são importados e renomeados para `.json.bak`.

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{params, OptionalExtension, Row, Transaction, TransactionBehavior};
use serde_json::Value;

use crate::store::{CommitInfo, Event, EventKind, Repo, Settings, Status};

/// A conexão, para quem lê várias tabelas de uma vez (`Db::call`, `Db::with`).
pub use rusqlite::Connection;

pub const FILE_NAME: &str = "savebeforedeath.db";

/// Eventos mantidos no histórico (os mais antigos são descartados).
const MAX_EVENTS: i64 = 5000;

/// Validade da concessão de sincronização. É renovada a cada [`LEASE_RENEW`].
pub const LEASE: Duration = Duration::from_secs(120);
pub const LEASE_RENEW: Duration = Duration::from_secs(30);

/// Migrações em ordem. `PRAGMA user_version` guarda quantas já foram aplicadas.
const MIGRATIONS: &[&str] = &[
    // v1
    "CREATE TABLE repos (
        id                TEXT PRIMARY KEY,
        name              TEXT NOT NULL,
        description       TEXT,
        url               TEXT NOT NULL,
        branch            TEXT,
        path              TEXT NOT NULL,
        interval_minutes  INTEGER NOT NULL,
        paused            INTEGER NOT NULL DEFAULT 0,
        created_at        TEXT NOT NULL,
        status            TEXT NOT NULL DEFAULT 'idle',
        remote_online     INTEGER,
        last_seen_online  TEXT,
        offline_since     TEXT,
        last_sync         TEXT,
        last_attempt      TEXT,
        last_error        TEXT,
        commit_hash       TEXT,
        commit_short_hash TEXT,
        commit_message    TEXT,
        commit_author     TEXT,
        commit_date       TEXT,
        current_branch    TEXT,
        last_pulled       INTEGER NOT NULL DEFAULT 0,
        total_pulled      INTEGER NOT NULL DEFAULT 0,
        sync_owner        TEXT,
        sync_until        INTEGER
    );
    CREATE TABLE activity (
        id        TEXT PRIMARY KEY,
        repo_id   TEXT NOT NULL,
        repo_name TEXT NOT NULL,
        kind      TEXT NOT NULL,
        message   TEXT NOT NULL,
        commits   INTEGER NOT NULL DEFAULT 0,
        at        TEXT NOT NULL
    );
    CREATE INDEX activity_at ON activity(at DESC);
    CREATE INDEX activity_repo ON activity(repo_id, at DESC);
    CREATE TABLE settings (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );",
];

// ───────────────────────── erro ─────────────────────────

/// Erro do banco ou de uma regra verificada dentro da transação.
/// Vira `String` para os comandos da interface.
#[derive(Debug)]
pub struct Error(pub String);

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error(crate::t!("db.error", error = e))
    }
}
impl From<String> for Error {
    fn from(e: String) -> Self {
        Error(e)
    }
}
impl From<&str> for Error {
    fn from(e: &str) -> Self {
        Error(e.to_string())
    }
}
impl From<Error> for String {
    fn from(e: Error) -> Self {
        e.0
    }
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

// ───────────────────────── conexão ─────────────────────────

/// Conexão compartilhada. As consultas rodam fora das threads assíncronas
/// (`spawn_blocking`), porque uma escrita pode esperar outro processo.
#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
    pub path: PathBuf,
}

impl Db {
    /// Abre (ou cria) o banco na pasta de dados e aplica as migrações.
    pub fn open(data_dir: &Path) -> Result<Db> {
        std::fs::create_dir_all(data_dir).map_err(|e| crate::t!("db.create_dir", path = data_dir.display(), error = e))?;
        let path = data_dir.join(FILE_NAME);
        let mut conn = Connection::open(&path)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        migrate(&mut conn, Some(data_dir))?;
        Ok(Db { conn: Arc::new(Mutex::new(conn)), path })
    }

    /// Banco temporário em memória: o app usa quando o arquivo não abre, para
    /// ainda abrir a janela e mostrar o erro em vez de fechar sem explicação.
    pub fn open_memory() -> Result<Db> {
        let mut conn = Connection::open_in_memory()?;
        migrate(&mut conn, None)?;
        Ok(Db { conn: Arc::new(Mutex::new(conn)), path: PathBuf::from(":memory:") })
    }

    /// Executa `f` na thread atual, esperando a conexão. Só para leituras rápidas
    /// fora do tokio (a primeira pintura da janela).
    pub fn with<T>(&self, f: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        f(&mut self.lock())
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Executa `f` com a conexão numa thread de bloqueio.
    pub async fn call<T, F>(&self, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    {
        let db = self.clone();
        tokio::task::spawn_blocking(move || f(&mut db.lock()))
            .await
            .map_err(|e| Error(crate::t!("db.task_failed", error = e)))?
    }

    /// Leitura rápida sem esperar: usada pela thread da janela, que não pode travar.
    pub fn try_settings(&self) -> Option<Settings> {
        let conn = self.conn.try_lock().ok()?;
        settings(&conn).ok()
    }
}

/// Transação `BEGIN IMMEDIATE`: reserva a escrita já no início, então a
/// leitura feita dentro dela não fica desatualizada antes do `COMMIT`.
pub fn immediate<T>(conn: &mut Connection, f: impl FnOnce(&Transaction) -> Result<T>) -> Result<T> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let out = f(&tx)?;
    tx.commit()?;
    Ok(out)
}

/// Muda sempre que *outra* conexão (ex.: o CLI) grava no banco.
pub fn data_version(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("PRAGMA data_version", [], |r| r.get(0))?)
}

// ───────────────────────── migrações ─────────────────────────

/// `legacy_dir`: onde procurar os JSON antigos para importar (`None`: não importa).
fn migrate(conn: &mut Connection, legacy_dir: Option<&Path>) -> Result<()> {
    let imported = immediate(conn, |tx| {
        let version: usize = tx.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? as usize;
        if version > MIGRATIONS.len() {
            return Err(Error(crate::t!("db.newer_schema", version = version)));
        }
        for sql in &MIGRATIONS[version..] {
            tx.execute_batch(sql)?;
        }
        let imported = match legacy_dir {
            Some(dir) if version == 0 => import_json(tx, dir)?,
            _ => Vec::new(),
        };
        tx.pragma_update(None, "user_version", MIGRATIONS.len() as i64)?;
        Ok(imported)
    })?;

    // Só depois do COMMIT: se algo falhar antes, a importação é refeita na próxima abertura.
    for file in imported {
        let bak = file.with_extension("json.bak");
        if let Err(e) = std::fs::rename(&file, &bak) {
            eprintln!("⚠  {}", crate::t!("db.rename_failed", path = file.display(), error = e));
        }
    }
    Ok(())
}

/// Importa os arquivos JSON das versões anteriores. Devolve os arquivos importados.
fn import_json(tx: &Transaction, dir: &Path) -> Result<Vec<PathBuf>> {
    let mut done = Vec::new();

    let file = dir.join("repos.json");
    if let Some(repos) = read_json::<Vec<Repo>>(&file) {
        for mut r in repos {
            if r.status == Status::Syncing {
                r.status = Status::Idle;
            }
            insert_repo(tx, &r)?;
        }
        done.push(file);
    }

    let file = dir.join("activity.json");
    if let Some(events) = read_json::<VecDeque<Event>>(&file) {
        // O arquivo guarda os mais recentes primeiro; insere do mais antigo para o mais novo.
        for e in events.iter().rev() {
            insert_event(tx, e)?;
        }
        done.push(file);
    }

    let file = dir.join("settings.json");
    if let Some(s) = read_json::<Settings>(&file) {
        save_settings(tx, &s)?;
        done.push(file);
    }
    Ok(done)
}

fn read_json<T: for<'de> serde::Deserialize<'de>>(path: &Path) -> Option<T> {
    let text = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str(&text) {
        Ok(v) => Some(v),
        Err(e) => {
            // Mantém o arquivo como está para não perder nada.
            eprintln!("⚠  {}", crate::t!("db.import_failed", path = path.display(), error = e));
            None
        }
    }
}

// ───────────────────────── datas ─────────────────────────

/// Formato fixo (UTC, milissegundos) para que a ordem do texto seja a ordem no tempo.
fn ts(d: &DateTime<Utc>) -> String {
    d.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn opt_ts(d: &Option<DateTime<Utc>>) -> Option<String> {
    d.as_ref().map(ts)
}

fn get_ts(row: &Row, col: &str) -> rusqlite::Result<Option<DateTime<Utc>>> {
    let Some(text) = row.get::<_, Option<String>>(col)? else { return Ok(None) };
    DateTime::parse_from_rfc3339(&text)
        .map(|d| Some(d.with_timezone(&Utc)))
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e)))
}

fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

// ───────────────────────── repositórios ─────────────────────────

const REPO_COLS: &str = "id, name, description, url, branch, path, interval_minutes, paused, created_at, \
    status, remote_online, last_seen_online, offline_since, last_sync, last_attempt, last_error, \
    commit_hash, commit_short_hash, commit_message, commit_author, commit_date, current_branch, \
    last_pulled, total_pulled, sync_until";

fn repo_from_row(row: &Row) -> rusqlite::Result<Repo> {
    let mut status = Status::parse(&row.get::<_, String>("status")?).unwrap_or_default();
    // Uma concessão vencida significa que o processo que sincronizava morreu.
    if status == Status::Syncing {
        let until: Option<i64> = row.get("sync_until")?;
        if until.is_none_or(|u| u < now_ms()) {
            status = Status::Idle;
        }
    }
    let last_commit = match row.get::<_, Option<String>>("commit_hash")? {
        Some(hash) => Some(CommitInfo {
            hash,
            short_hash: row.get::<_, Option<String>>("commit_short_hash")?.unwrap_or_default(),
            message: row.get::<_, Option<String>>("commit_message")?.unwrap_or_default(),
            author: row.get::<_, Option<String>>("commit_author")?.unwrap_or_default(),
            date: row.get::<_, Option<String>>("commit_date")?.unwrap_or_default(),
        }),
        None => None,
    };
    Ok(Repo {
        id: row.get("id")?,
        name: row.get("name")?,
        description: row.get("description")?,
        url: row.get("url")?,
        branch: row.get("branch")?,
        path: row.get("path")?,
        interval_minutes: row.get::<_, i64>("interval_minutes")?.max(1) as u64,
        paused: row.get("paused")?,
        created_at: get_ts(row, "created_at")?.unwrap_or_else(Utc::now),
        status,
        remote_online: row.get("remote_online")?,
        last_seen_online: get_ts(row, "last_seen_online")?,
        offline_since: get_ts(row, "offline_since")?,
        last_sync: get_ts(row, "last_sync")?,
        last_attempt: get_ts(row, "last_attempt")?,
        last_error: row.get("last_error")?,
        last_commit,
        current_branch: row.get("current_branch")?,
        last_pulled: row.get::<_, i64>("last_pulled")?.max(0) as u32,
        total_pulled: row.get::<_, i64>("total_pulled")?.max(0) as u64,
    })
}

/// Todos os repositórios, na ordem em que foram cadastrados.
pub fn list_repos(conn: &Connection) -> Result<Vec<Repo>> {
    let mut stmt = conn.prepare_cached(&format!("SELECT {REPO_COLS} FROM repos ORDER BY created_at, rowid"))?;
    let rows = stmt.query_map([], repo_from_row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn get_repo(conn: &Connection, id: &str) -> Result<Option<Repo>> {
    let mut stmt = conn.prepare_cached(&format!("SELECT {REPO_COLS} FROM repos WHERE id = ?1"))?;
    Ok(stmt.query_row([id], repo_from_row).optional()?)
}

pub fn insert_repo(conn: &Connection, r: &Repo) -> Result<()> {
    conn.execute("INSERT INTO repos (id, name, url, path, interval_minutes, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![r.id, r.name, r.url, r.path, r.interval_minutes as i64, ts(&r.created_at)])?;
    save_repo(conn, r)
}

/// Grava todos os campos do repositório, exceto a concessão de sincronização.
pub fn save_repo(conn: &Connection, r: &Repo) -> Result<()> {
    let c = r.last_commit.as_ref();
    conn.execute(
        "UPDATE repos SET
            name = ?2, description = ?3, url = ?4, branch = ?5, path = ?6, interval_minutes = ?7,
            paused = ?8, created_at = ?9, status = ?10, remote_online = ?11, last_seen_online = ?12,
            offline_since = ?13, last_sync = ?14, last_attempt = ?15, last_error = ?16,
            commit_hash = ?17, commit_short_hash = ?18, commit_message = ?19, commit_author = ?20,
            commit_date = ?21, current_branch = ?22, last_pulled = ?23, total_pulled = ?24
         WHERE id = ?1",
        params![
            r.id,
            r.name,
            r.description,
            r.url,
            r.branch,
            r.path,
            r.interval_minutes as i64,
            r.paused,
            ts(&r.created_at),
            r.status.as_str(),
            r.remote_online,
            opt_ts(&r.last_seen_online),
            opt_ts(&r.offline_since),
            opt_ts(&r.last_sync),
            opt_ts(&r.last_attempt),
            r.last_error,
            c.map(|c| &c.hash),
            c.map(|c| &c.short_hash),
            c.map(|c| &c.message),
            c.map(|c| &c.author),
            c.map(|c| &c.date),
            r.current_branch,
            r.last_pulled as i64,
            r.total_pulled.min(i64::MAX as u64) as i64,
        ],
    )?;
    Ok(())
}

/// Remove e devolve o repositório.
pub fn delete_repo(conn: &Connection, id: &str) -> Result<Option<Repo>> {
    let repo = get_repo(conn, id)?;
    if repo.is_some() {
        conn.execute("DELETE FROM repos WHERE id = ?1", [id])?;
    }
    Ok(repo)
}

// ───────────────────────── concessão de sincronização ─────────────────────────

/// Reserva a sincronização do repositório para `owner`. Devolve o repositório
/// (já como `Syncing`) ou `None` se não existe ou outro processo está sincronizando.
pub fn claim_sync(conn: &mut Connection, id: &str, owner: &str) -> Result<Option<Repo>> {
    immediate(conn, |tx| {
        let now = Utc::now();
        let changed = tx.execute(
            "UPDATE repos SET status = 'syncing', last_attempt = ?2, sync_owner = ?3, sync_until = ?4
             WHERE id = ?1 AND (sync_until IS NULL OR sync_until < ?5)",
            params![id, ts(&now), owner, now.timestamp_millis() + LEASE.as_millis() as i64, now.timestamp_millis()],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        get_repo(tx, id)
    })
}

/// Estende a concessão enquanto o git ainda está rodando.
pub fn renew_sync(conn: &Connection, id: &str, owner: &str) -> Result<bool> {
    let until = now_ms() + LEASE.as_millis() as i64;
    let n = conn.execute("UPDATE repos SET sync_until = ?3 WHERE id = ?1 AND sync_owner = ?2", params![id, owner, until])?;
    Ok(n > 0)
}

/// Grava o resultado da sincronização e libera a concessão. Devolve o
/// repositório atualizado e o evento registrado. Se a concessão não for mais
/// de `owner` (venceu e outro processo assumiu) nada é gravado e volta `None`.
pub fn finish_sync(
    conn: &mut Connection,
    id: &str,
    owner: &str,
    apply: impl FnOnce(&mut Repo) -> Option<Event>,
) -> Result<Option<(Repo, Option<Event>)>> {
    immediate(conn, |tx| {
        let current: Option<Option<String>> =
            tx.query_row("SELECT sync_owner FROM repos WHERE id = ?1", [id], |r| r.get(0)).optional()?;
        if current.flatten().as_deref() != Some(owner) {
            return Ok(None);
        }
        let Some(mut repo) = get_repo(tx, id)? else { return Ok(None) };
        let event = apply(&mut repo);
        save_repo(tx, &repo)?;
        tx.execute("UPDATE repos SET sync_owner = NULL, sync_until = NULL WHERE id = ?1", [id])?;
        if let Some(e) = &event {
            push_event(tx, e)?;
        }
        Ok(Some((repo, event)))
    })
}

// ───────────────────────── atividade ─────────────────────────

fn insert_event(conn: &Connection, e: &Event) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO activity (id, repo_id, repo_name, kind, message, commits, at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![e.id, e.repo_id, e.repo_name, e.kind.as_str(), e.message, e.commits as i64, ts(&e.at)],
    )?;
    Ok(())
}

/// Registra um evento e descarta os mais antigos além de [`MAX_EVENTS`].
pub fn push_event(conn: &Connection, e: &Event) -> Result<()> {
    insert_event(conn, e)?;
    conn.execute(
        "DELETE FROM activity WHERE rowid IN
            (SELECT rowid FROM activity ORDER BY at DESC, rowid DESC LIMIT -1 OFFSET ?1)",
        [MAX_EVENTS],
    )?;
    Ok(())
}

/// Eventos mais recentes primeiro.
pub fn recent_activity(conn: &Connection, limit: usize) -> Result<Vec<Event>> {
    query_activity(conn, None, None, limit)
}

/// Eventos mais recentes primeiro, opcionalmente de um repositório e/ou de um tipo.
pub fn query_activity(
    conn: &Connection,
    repo_id: Option<&str>,
    kind: Option<EventKind>,
    limit: usize,
) -> Result<Vec<Event>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, repo_id, repo_name, kind, message, commits, at FROM activity
         WHERE (?1 IS NULL OR repo_id = ?1) AND (?2 IS NULL OR kind = ?2)
         ORDER BY at DESC, rowid DESC LIMIT ?3",
    )?;
    let rows = stmt.query_map(params![repo_id, kind.map(EventKind::as_str), limit as i64], |row| {
        Ok(Event {
            id: row.get("id")?,
            repo_id: row.get("repo_id")?,
            repo_name: row.get("repo_name")?,
            kind: EventKind::parse(&row.get::<_, String>("kind")?).unwrap_or(EventKind::Error),
            message: row.get("message")?,
            commits: row.get::<_, i64>("commits")?.max(0) as u32,
            at: get_ts(row, "at")?.unwrap_or_else(Utc::now),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

// ───────────────────────── configurações ─────────────────────────

/// Cada campo de [`Settings`] é uma linha (`key`, valor em JSON). Campos
/// ausentes usam o padrão, então novas opções não exigem migração.
pub fn settings(conn: &Connection) -> Result<Settings> {
    let mut stmt = conn.prepare_cached("SELECT key, value FROM settings")?;
    let mut map = serde_json::Map::new();
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (k, v) = row?;
        if let Ok(v) = serde_json::from_str::<Value>(&v) {
            map.insert(k, v);
        }
    }
    Ok(serde_json::from_value(Value::Object(map)).unwrap_or_default())
}

/// Grava uma opção. `Value::Null` volta ao padrão.
pub fn set_setting(conn: &Connection, key: &str, value: &Value) -> Result<()> {
    if value.is_null() {
        conn.execute("DELETE FROM settings WHERE key = ?1", [key])?;
    } else {
        conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value.to_string()],
        )?;
    }
    Ok(())
}

/// Lê só o idioma gravado, sem criar a pasta nem o banco e sem migrar: o CLI
/// precisa dele antes de montar a ajuda. `None` se não houver banco ou escolha.
pub fn read_language(data_dir: &Path) -> Option<String> {
    let path = data_dir.join(FILE_NAME);
    if !path.is_file() {
        return None;
    }
    let conn = Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    let _ = conn.busy_timeout(Duration::from_secs(2));
    let raw: String = conn
        .query_row("SELECT value FROM settings WHERE key = 'language'", [], |r| r.get(0))
        .optional()
        .ok()??;
    serde_json::from_str::<Value>(&raw).ok()?.as_str().map(str::to_string)
}

fn save_settings(conn: &Connection, s: &Settings) -> Result<()> {
    if let Value::Object(map) = serde_json::to_value(s).map_err(|e| e.to_string())? {
        for (k, v) in map {
            set_setting(conn, &k, &v)?;
        }
    }
    Ok(())
}

// ───────────────────────── testes ─────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sbd-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn repo(name: &str) -> Repo {
        Repo::new(name.into(), format!("https://example.com/{name}.git"), None, format!("/tmp/{name}"), 15)
    }

    #[test]
    fn repo_roundtrip() {
        let dir = temp_dir();
        let db = Db::open(&dir).unwrap();
        let mut conn = db.lock();
        let mut r = repo("a");
        r.description = Some("desc".into());
        r.last_commit = Some(CommitInfo {
            hash: "abc".into(),
            short_hash: "a".into(),
            message: "msg".into(),
            author: "eu".into(),
            date: "2026-01-01T00:00:00Z".into(),
        });
        r.mark_offline(Utc::now());
        immediate(&mut conn, |tx| insert_repo(tx, &r)).unwrap();

        let back = get_repo(&conn, &r.id).unwrap().unwrap();
        assert_eq!(back.name, "a");
        assert_eq!(back.description.as_deref(), Some("desc"));
        assert_eq!(back.remote_online, Some(false));
        assert!(back.offline_since.is_some());
        assert_eq!(back.last_commit.unwrap().message, "msg");
        assert_eq!(ts(&back.created_at), ts(&r.created_at));

        assert!(delete_repo(&conn, &r.id).unwrap().is_some());
        assert!(list_repos(&conn).unwrap().is_empty());
        drop(conn);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn lease_is_exclusive_across_connections() {
        let dir = temp_dir();
        let a = Db::open(&dir).unwrap();
        let b = Db::open(&dir).unwrap(); // simula o CLI
        let r = repo("x");
        immediate(&mut a.lock(), |tx| insert_repo(tx, &r)).unwrap();

        let got = claim_sync(&mut a.lock(), &r.id, "app").unwrap();
        assert_eq!(got.unwrap().status, Status::Syncing);
        assert!(claim_sync(&mut b.lock(), &r.id, "cli").unwrap().is_none());
        assert!(renew_sync(&a.lock(), &r.id, "app").unwrap());
        assert!(!renew_sync(&b.lock(), &r.id, "cli").unwrap());

        // Só o dono grava o resultado.
        assert!(finish_sync(&mut b.lock(), &r.id, "cli", |_| None).unwrap().is_none());
        let ok = finish_sync(&mut a.lock(), &r.id, "app", |r| {
            r.status = Status::Ok;
            Some(Event::new(&r.id, &r.name, EventKind::Pull, "1 novo commit".into(), 1))
        })
        .unwrap();
        assert_eq!(ok.unwrap().1.unwrap().message, "1 novo commit");
        assert_eq!(get_repo(&b.lock(), &r.id).unwrap().unwrap().status, Status::Ok);
        assert_eq!(recent_activity(&b.lock(), 10).unwrap().len(), 1);

        // Liberada: o outro processo consegue reservar.
        assert!(claim_sync(&mut b.lock(), &r.id, "cli").unwrap().is_some());
        drop((a, b));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn expired_lease_reads_as_idle_and_can_be_taken() {
        let dir = temp_dir();
        let db = Db::open(&dir).unwrap();
        let r = repo("y");
        let mut conn = db.lock();
        immediate(&mut conn, |tx| insert_repo(tx, &r)).unwrap();
        claim_sync(&mut conn, &r.id, "morto").unwrap().unwrap();
        conn.execute("UPDATE repos SET sync_until = 0 WHERE id = ?1", [&r.id]).unwrap();

        assert_eq!(get_repo(&conn, &r.id).unwrap().unwrap().status, Status::Idle);
        assert!(claim_sync(&mut conn, &r.id, "novo").unwrap().is_some());
        drop(conn);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn data_version_sees_other_connection() {
        let dir = temp_dir();
        let a = Db::open(&dir).unwrap();
        let b = Db::open(&dir).unwrap();
        let v0 = data_version(&a.lock()).unwrap();
        set_setting(&a.lock(), "close_to_tray", &Value::Bool(false)).unwrap();
        assert_eq!(data_version(&a.lock()).unwrap(), v0, "a própria escrita não conta");
        set_setting(&b.lock(), "close_to_tray", &Value::Bool(true)).unwrap();
        assert_ne!(data_version(&a.lock()).unwrap(), v0);
        drop((a, b));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn settings_defaults_and_reset() {
        let dir = temp_dir();
        let db = Db::open(&dir).unwrap();
        let conn = db.lock();
        let s = settings(&conn).unwrap();
        assert!(s.close_to_tray);
        assert!(s.repos_dir.is_none());
        set_setting(&conn, "repos_dir", &Value::String("C:\\x".into())).unwrap();
        assert_eq!(settings(&conn).unwrap().repos_dir.as_deref(), Some("C:\\x"));
        set_setting(&conn, "repos_dir", &Value::Null).unwrap();
        assert!(settings(&conn).unwrap().repos_dir.is_none());
        drop(conn);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn imports_legacy_json_once() {
        let dir = temp_dir();
        let mut r = repo("legado");
        r.status = Status::Syncing;
        let e1 = Event::new(&r.id, &r.name, EventKind::Added, "antigo".into(), 0);
        let mut e2 = Event::new(&r.id, &r.name, EventKind::Pull, "novo".into(), 2);
        e2.at = e1.at + chrono::Duration::seconds(5);
        std::fs::write(dir.join("repos.json"), serde_json::to_string(&vec![&r]).unwrap()).unwrap();
        std::fs::write(dir.join("activity.json"), serde_json::to_string(&vec![&e2, &e1]).unwrap()).unwrap();
        std::fs::write(dir.join("settings.json"), r#"{"repos_dir":"D:\\repos","close_to_tray":false}"#).unwrap();

        let db = Db::open(&dir).unwrap();
        {
            let conn = db.lock();
            let repos = list_repos(&conn).unwrap();
            assert_eq!(repos.len(), 1);
            assert_eq!(repos[0].status, Status::Idle);
            let ev = recent_activity(&conn, 10).unwrap();
            assert_eq!(ev.iter().map(|e| e.message.as_str()).collect::<Vec<_>>(), ["novo", "antigo"]);
            let s = settings(&conn).unwrap();
            assert_eq!(s.repos_dir.as_deref(), Some("D:\\repos"));
            assert!(!s.close_to_tray);
        }
        assert!(!dir.join("repos.json").exists());
        assert!(dir.join("repos.json.bak").exists());

        // Reabrir não importa de novo.
        drop(db);
        std::fs::write(dir.join("repos.json"), serde_json::to_string(&vec![&repo("outro")]).unwrap()).unwrap();
        let db = Db::open(&dir).unwrap();
        assert_eq!(list_repos(&db.lock()).unwrap().len(), 1);
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn corrupt_json_is_kept() {
        let dir = temp_dir();
        std::fs::write(dir.join("repos.json"), "{ quebrado").unwrap();
        let db = Db::open(&dir).unwrap();
        assert!(list_repos(&db.lock()).unwrap().is_empty());
        assert!(dir.join("repos.json").exists());
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }
}
