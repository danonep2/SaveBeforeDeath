//! Estado do app, agendador e os comandos da interface.
//!
//! As regras e o banco ficam no `sbd-core` (compartilhado com o CLI `sbdeath`).
//! Aqui fica só o que é do app: o agendador, o aviso para a interface (um
//! `tokio::sync::watch` que a UI escuta) e a verificação de mudanças feitas
//! por outro processo. Tudo roda nas threads do tokio (`nsh_core::prelude::background`).

use std::{
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};

use chrono::Utc;
use sbd_core::{
    autostart,
    db::{self, Db},
    git, paths,
    remote::RemoteInfo,
    service::{self, CreateRepo, UpdateRepo},
    store::{Event, Repo, Settings, Status},
};
use tokio::sync::watch;

pub use sbd_core::git::first_line;
pub use sbd_core::paths::MINIMIZED_ARG;

pub const GIT_DOWNLOAD_URL: &str = git::DOWNLOAD_URL;

/// Intervalo em que o agendador verifica quais repositórios estão "vencidos".
const SCHEDULER_TICK: Duration = Duration::from_secs(10);
/// Intervalo em que o app procura mudanças feitas por outro processo (o CLI).
const WATCH_TICK: Duration = Duration::from_secs(2);
/// Eventos enviados para a interface (o banco guarda mais).
const ACTIVITY_LIMIT: usize = 300;

pub struct AppState {
    pub db: Db,
    pub data_dir: PathBuf,
    pub default_repos_dir: PathBuf,
    /// Erro ao abrir o banco: o app abre com um banco vazio em memória e avisa.
    pub startup_error: Option<String>,
    /// Identifica este processo nas reservas de sincronização.
    owner: String,
    /// Incrementado a cada mudança; a UI relê o banco quando ele muda.
    changed: watch::Sender<u64>,
}

pub type Shared = Arc<AppState>;

/// Estado único do processo.
pub fn shared() -> Shared {
    static STATE: OnceLock<Shared> = OnceLock::new();
    STATE
        .get_or_init(|| {
            let data_dir = paths::data_dir();
            let default_repos_dir = paths::default_repos_dir(&data_dir);
            let _ = std::fs::create_dir_all(&data_dir);
            let _ = std::fs::create_dir_all(&default_repos_dir);
            let (db, startup_error) = match Db::open(&data_dir) {
                Ok(db) => (db, None),
                Err(e) => {
                    log::error!("{e}");
                    (Db::open_memory().expect("banco em memória"), Some(sbd_core::t!("app.data_open_failed", error = e)))
                }
            };
            Arc::new(AppState {
                db,
                data_dir,
                default_repos_dir,
                startup_error,
                owner: service::new_owner("app"),
                changed: watch::channel(0).0,
            })
        })
        .clone()
}

/// Tudo o que a interface mostra, lido de uma vez.
pub struct Snapshot {
    pub repos: Vec<Repo>,
    pub activity: Vec<Event>,
    pub settings: Settings,
    pub repos_dir: String,
}

impl AppState {
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    fn notify(&self) {
        self.changed.send_modify(|v| *v += 1);
    }

    fn read(&self, c: &mut db::Connection) -> db::Result<Snapshot> {
        let settings = db::settings(c)?;
        let repos_dir = settings
            .repos_dir
            .clone()
            .unwrap_or_else(|| self.default_repos_dir.display().to_string());
        Ok(Snapshot { repos: db::list_repos(c)?, activity: db::recent_activity(c, ACTIVITY_LIMIT)?, settings, repos_dir })
    }

    /// Leitura nas threads do tokio.
    pub async fn snapshot(self: &Arc<Self>) -> Result<Snapshot, String> {
        let st = self.clone();
        Ok(self.db.call(move |c| st.read(c)).await?)
    }

    /// Leitura na thread atual (primeira pintura da janela).
    pub fn snapshot_now(&self) -> Option<Snapshot> {
        self.db.with(|c| self.read(c)).ok()
    }

    pub async fn repos_dir(&self) -> PathBuf {
        service::repos_dir(&self.db, &self.default_repos_dir).await.unwrap_or_else(|_| self.default_repos_dir.clone())
    }

    async fn repos(&self) -> Vec<Repo> {
        service::list_repos(&self.db).await.unwrap_or_else(|e| {
            log::error!("{e}");
            Vec::new()
        })
    }
}

pub async fn scheduler(st: Shared) {
    git::check().await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    loop {
        // Sem git o app fica bloqueado; a interface refaz a verificação.
        if !git::is_available() {
            tokio::time::sleep(SCHEDULER_TICK).await;
            continue;
        }
        let now = Utc::now();
        // Lido do banco a cada volta: pausas e intervalos alterados pelo CLI valem na hora.
        let due: Vec<String> = st
            .repos()
            .await
            .into_iter()
            .filter(|r| !r.paused && r.status != Status::Syncing)
            .filter(|r| match r.last_attempt {
                None => true,
                Some(t) => (now - t).num_seconds() >= (r.interval_minutes as i64) * 60,
            })
            .map(|r| r.id)
            .collect();
        for id in due {
            tokio::spawn(sync_repo(st.clone(), id));
        }
        tokio::time::sleep(SCHEDULER_TICK).await;
    }
}

/// Avisa a interface quando outro processo (o CLI) grava no banco.
pub async fn watch_external_changes(st: Shared) {
    let mut last = None;
    loop {
        tokio::time::sleep(WATCH_TICK).await;
        let Ok(v) = st.db.call(|c| db::data_version(c)).await else { continue };
        if last.is_some_and(|l| l != v) {
            st.notify();
        }
        last = Some(v);
    }
}

pub async fn sync_all(st: Shared) {
    if !git::is_available() {
        return;
    }
    for r in st.repos().await.into_iter().filter(|r| !r.paused) {
        tokio::spawn(sync_repo(st.clone(), r.id));
    }
}

pub async fn sync_repo(st: Shared, id: String) {
    if !git::is_available() {
        return;
    }
    // Reserva no banco: se outro processo (ou outra tarefa) já está sincronizando, desiste.
    let repo = match service::claim_sync(&st.db, &id, &st.owner).await {
        Ok(Some(repo)) => repo,
        Ok(None) => return,
        Err(e) => {
            log::error!("{e}");
            return;
        }
    };
    st.notify();
    if let Err(e) = service::run_claimed_sync(&st.db, repo, &st.owner).await {
        log::error!("{e}");
    }
    st.notify();
}

// ───────────── Comandos da interface ─────────────

/// Dados do formulário de cadastro/edição.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RepoInput {
    pub url: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub branch: Option<String>,
    pub path: Option<String>,
    pub interval_minutes: u64,
}

/// Consulta a origin antes do cadastro (plataforma, branches, descrição…).
pub async fn inspect_remote(st: Shared, url: String) -> Result<(RemoteInfo, Option<String>), String> {
    let url = url.trim().to_string();
    service::validate_url(&url)?;
    let info = sbd_core::remote::inspect(&url).await;
    let registered = st.repos().await.into_iter().find(|r| r.url == url).map(|r| r.name);
    Ok((info, registered))
}

pub async fn create_repo(st: Shared, input: RepoInput) -> Result<(), String> {
    service::require_git()?;
    // "Pasta local" do formulário é a pasta-mãe: o clone vai para `<pasta>/<nome>`.
    let input = CreateRepo {
        url: input.url,
        name: input.name,
        description: input.description,
        branch: input.branch,
        path: None,
        parent_dir: input.path,
        interval_minutes: Some(input.interval_minutes),
    };
    let repo = service::create_repo(&st.db, st.default_repos_dir.clone(), input).await?;
    st.notify();
    tokio::spawn(sync_repo(st, repo.id));
    Ok(())
}

/// O formulário de edição sempre manda todos os campos: vazio limpa descrição e branch.
pub async fn update_repo(st: Shared, id: String, input: RepoInput) -> Result<(), String> {
    let input = UpdateRepo {
        name: input.name,
        description: Some(input.description.unwrap_or_default()),
        url: Some(input.url),
        branch: Some(input.branch.unwrap_or_default()),
        interval_minutes: Some(input.interval_minutes),
        paused: None,
    };
    service::update_repo(&st.db, id, input).await?;
    st.notify();
    Ok(())
}

pub async fn set_paused(st: Shared, id: String, paused: bool) -> Result<(), String> {
    service::set_paused(&st.db, id, paused).await?;
    st.notify();
    Ok(())
}

/// Remove do cadastro; com `delete_files`, apaga a cópia local (só se for um repositório git).
pub async fn delete_repo(st: Shared, id: String, delete_files: bool) -> Result<bool, String> {
    let (_, files_deleted) = service::delete_repo(&st.db, id, delete_files).await?;
    st.notify();
    Ok(files_deleted)
}

/// `""` volta para a pasta padrão.
pub async fn set_repos_dir(st: Shared, dir: String) -> Result<(), String> {
    service::set_repos_dir(&st.db, &dir).await?;
    st.notify();
    Ok(())
}

pub async fn set_close_to_tray(st: Shared, on: bool) {
    if let Err(e) = service::set_close_to_tray(&st.db, on).await {
        log::error!("{e}");
    }
    st.notify();
}

/// `None` = o idioma do sistema.
pub async fn set_language(st: Shared, code: Option<&'static str>) {
    if let Err(e) = service::set_language(&st.db, code).await {
        log::error!("{e}");
    }
    st.notify();
}

pub async fn set_auto_update(st: Shared, on: bool) {
    if let Err(e) = service::set_auto_update(&st.db, on).await {
        log::error!("{e}");
    }
    st.notify();
}

/// Pastas que "Abrir pasta" aceita: só as que o app conhece.
pub async fn known_folder(st: &Shared, path: &str) -> Result<(), String> {
    let known = st.repos().await.iter().any(|r| r.path == path)
        || Path::new(path) == st.data_dir
        || Path::new(path) == st.repos_dir().await;
    if !known {
        return Err(sbd_core::t!("app.unknown_folder"));
    }
    if !Path::new(path).exists() {
        return Err(sbd_core::t!("app.folder_missing"));
    }
    Ok(())
}

/// Procura o git (inclusive nas pastas padrão de instalação). `None` = não instalado.
pub async fn check_git() -> Option<String> {
    git::check().await
}

// ───────────── Iniciar com o sistema (veja `sbd_core::autostart`) ─────────────

pub fn autostart_enabled() -> bool {
    autostart::app_exe().map(|exe| autostart::enabled(&exe)).unwrap_or(false)
}

pub fn set_autostart(on: bool) -> Result<(), String> {
    autostart::set(&autostart::app_exe()?, on)
}
