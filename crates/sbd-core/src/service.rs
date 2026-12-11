//! Regras de negócio compartilhadas pelo app e pelo CLI: cadastrar, editar,
//! remover, configurar e sincronizar. Nada aqui conhece a interface.

use std::path::{Path, PathBuf};

use chrono::Utc;
use serde::Deserialize;
use serde_json::Value;

use crate::t;

use crate::{
    db::{self, Db},
    git, i18n,
    store::{self, Event, EventKind, Repo, Status},
};

pub type Result<T> = std::result::Result<T, String>;

/// Intervalo máximo entre sincronizações: 7 dias.
pub const MAX_INTERVAL_MINUTES: u64 = 7 * 24 * 60;
pub const DEFAULT_INTERVAL_MINUTES: u64 = 15;

/// Identifica um processo nas reservas de sincronização (`app:…` ou `cli:…`).
pub fn new_owner(kind: &str) -> String {
    format!("{kind}:{}:{}", std::process::id(), uuid::Uuid::new_v4())
}

// ───────────────────────── validação ─────────────────────────

pub fn clean(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

pub fn validate_url(url: &str) -> Result<()> {
    if url.starts_with('-') || url.contains(char::is_whitespace) || url.contains("::") {
        return Err(t!("error.invalid_url"));
    }
    Ok(())
}

pub fn validate_branch(b: Option<&str>) -> Result<()> {
    match b {
        Some(b) if b.starts_with('-') || b.contains(char::is_whitespace) || b.contains("..") => {
            Err(t!("error.invalid_branch"))
        }
        _ => Ok(()),
    }
}

pub fn require_git() -> Result<()> {
    if git::is_available() {
        Ok(())
    } else {
        Err(t!("error.git_missing"))
    }
}

fn unique_dir(root: &Path, base: &str, repos: &[Repo]) -> PathBuf {
    let taken = |p: &Path| p.exists() || repos.iter().any(|r| Path::new(&r.path) == p);
    let mut candidate = root.join(base);
    let mut n = 2;
    while taken(&candidate) {
        candidate = root.join(format!("{base}-{n}"));
        n += 1;
    }
    candidate
}

// ───────────────────────── repositórios ─────────────────────────

#[derive(Debug, Default, Deserialize)]
pub struct CreateRepo {
    pub url: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub branch: Option<String>,
    /// Pasta exata do clone (relativa à pasta dos repositórios ou absoluta).
    pub path: Option<String>,
    /// Sem `path`: pasta-mãe onde o clone ganha uma pasta com o nome do repositório
    /// (`<pasta>/<nome>`, com `-2`, `-3`… se já existir). Vazia = pasta dos repositórios.
    pub parent_dir: Option<String>,
    pub interval_minutes: Option<u64>,
}

/// Cadastra o repositório. Não sincroniza: quem chama decide quando.
pub async fn create_repo(db: &Db, default_repos_dir: PathBuf, input: CreateRepo) -> Result<Repo> {
    let url = input.url.trim().to_string();
    if url.is_empty() {
        return Err(t!("error.url_required"));
    }
    validate_url(&url)?;
    let name = clean(input.name).unwrap_or_else(|| store::name_from_url(&url));
    let branch = clean(input.branch);
    validate_branch(branch.as_deref())?;
    let interval = input.interval_minutes.unwrap_or(DEFAULT_INTERVAL_MINUTES).clamp(1, MAX_INTERVAL_MINUTES);
    let (path, parent_dir, description) = (clean(input.path), clean(input.parent_dir), clean(input.description));

    // Tudo numa transação: as checagens de duplicidade valem mesmo com outro processo gravando.
    let repo = db
        .call(move |c| {
            db::immediate(c, |tx| {
                let repos_dir = db::settings(tx)?.repos_dir.map(PathBuf::from).unwrap_or(default_repos_dir);
                let repos = db::list_repos(tx)?;
                if repos.iter().any(|r| r.url == url && r.branch == branch) {
                    return Err(t!("error.already_registered").into());
                }
                let resolve = |p: String| {
                    let p = PathBuf::from(p);
                    if p.is_absolute() { p } else { repos_dir.join(p) }
                };
                let path = match path {
                    Some(p) => resolve(p),
                    None => {
                        let root = parent_dir.map(resolve).unwrap_or_else(|| repos_dir.clone());
                        unique_dir(&root, &store::folder_name(&name), &repos)
                    }
                };
                if repos.iter().any(|r| Path::new(&r.path) == path) {
                    return Err(t!("error.folder_in_use").into());
                }
                let mut repo = Repo::new(name, url, branch, path.display().to_string(), interval);
                repo.description = description;
                db::insert_repo(tx, &repo)?;
                db::push_event(tx, &Event::new(&repo.id, &repo.name, EventKind::Added, String::new(), 0))?;
                Ok(repo)
            })
        })
        .await?;
    Ok(repo)
}

/// Campos ausentes ficam como estão. Texto vazio em `description` ou `branch`
/// limpa o campo (branch vazia = branch padrão do remoto).
#[derive(Debug, Default, Deserialize)]
pub struct UpdateRepo {
    pub name: Option<String>,
    pub description: Option<String>,
    pub url: Option<String>,
    pub branch: Option<String>,
    pub interval_minutes: Option<u64>,
    pub paused: Option<bool>,
}

pub async fn update_repo(db: &Db, id: String, input: UpdateRepo) -> Result<Repo> {
    let repo = db
        .call(move |c| {
            db::immediate(c, |tx| {
                let mut repo = db::get_repo(tx, &id)?.ok_or_else(|| t!("error.repo_not_found"))?;
                if let Some(name) = clean(input.name) {
                    repo.name = name;
                }
                if let Some(d) = input.description {
                    repo.description = clean(Some(d));
                }
                if let Some(url) = clean(input.url) {
                    validate_url(&url)?;
                    repo.url = url;
                }
                if let Some(b) = input.branch {
                    let b = clean(Some(b));
                    validate_branch(b.as_deref())?;
                    repo.branch = b;
                }
                if let Some(i) = input.interval_minutes {
                    repo.interval_minutes = i.clamp(1, MAX_INTERVAL_MINUTES);
                }
                if let Some(p) = input.paused {
                    repo.paused = p;
                }
                db::save_repo(tx, &repo)?;
                Ok(repo)
            })
        })
        .await?;
    Ok(repo)
}

/// Remove o cadastro e, se pedido, a pasta. Devolve o repositório removido e
/// se a pasta foi apagada. Por segurança só apaga uma pasta que tenha `.git`.
pub async fn delete_repo(db: &Db, id: String, delete_files: bool) -> Result<(Repo, bool)> {
    let removed = db
        .call(move |c| {
            db::immediate(c, |tx| {
                let removed = db::delete_repo(tx, &id)?.ok_or_else(|| t!("error.repo_not_found"))?;
                db::push_event(
                    tx,
                    &Event::new(&removed.id, &removed.name, EventKind::Removed, String::new(), 0),
                )?;
                Ok(removed)
            })
        })
        .await?;

    let mut files_deleted = false;
    if delete_files {
        let path = PathBuf::from(&removed.path);
        if path.join(".git").exists() {
            files_deleted = git::force_remove(&path).await;
        }
    }
    Ok((removed, files_deleted))
}

pub async fn set_paused(db: &Db, id: String, paused: bool) -> Result<Repo> {
    update_repo(db, id, UpdateRepo { paused: Some(paused), ..Default::default() }).await
}

pub async fn list_repos(db: &Db) -> Result<Vec<Repo>> {
    Ok(db.call(|c| db::list_repos(c)).await?)
}

// ───────────────────────── configurações ─────────────────────────

pub async fn repos_dir(db: &Db, default_repos_dir: &Path) -> Result<PathBuf> {
    let s = db.call(|c| db::settings(c)).await?;
    Ok(s.repos_dir.map(PathBuf::from).unwrap_or_else(|| default_repos_dir.to_path_buf()))
}

/// Muda a pasta onde novos repositórios são clonados. Texto vazio volta ao padrão.
pub async fn set_repos_dir(db: &Db, dir: &str) -> Result<()> {
    let dir = dir.trim().to_string();
    let value = if dir.is_empty() {
        Value::Null
    } else {
        let p = PathBuf::from(&dir);
        if !p.is_absolute() {
            return Err(t!("error.absolute_path"));
        }
        std::fs::create_dir_all(&p).map_err(|e| t!("error.create_folder", error = e))?;
        Value::String(dir)
    };
    Ok(db.call(move |c| db::set_setting(c, "repos_dir", &value)).await?)
}

pub async fn set_close_to_tray(db: &Db, on: bool) -> Result<()> {
    Ok(db.call(move |c| db::set_setting(c, "close_to_tray", &Value::Bool(on))).await?)
}

pub async fn set_auto_update(db: &Db, on: bool) -> Result<()> {
    Ok(db.call(move |c| db::set_setting(c, "auto_update", &Value::Bool(on))).await?)
}

/// Grava o idioma (`None` = o do sistema) e passa a usá-lo neste processo.
pub async fn set_language(db: &Db, code: Option<&str>) -> Result<()> {
    let code = match code {
        Some(c) => i18n::parse_preference(c)?,
        None => None,
    };
    let value = code.map_or(Value::Null, |c| Value::String(c.into()));
    let pref = code.map(str::to_string);
    db.call(move |c| db::set_setting(c, "language", &value)).await?;
    i18n::apply(pref.as_deref());
    Ok(())
}

// ───────────────────────── sincronização ─────────────────────────

/// Reserva a sincronização. `None`: não existe ou outro processo já está sincronizando.
pub async fn claim_sync(db: &Db, id: &str, owner: &str) -> Result<Option<Repo>> {
    let (id, owner) = (id.to_string(), owner.to_string());
    Ok(db.call(move |c| db::claim_sync(c, &id, &owner)).await?)
}

/// Roda o git num repositório já reservado, renovando a reserva enquanto ele
/// trabalha, e grava o resultado. Devolve o repositório atualizado e o evento
/// registrado (o texto vem de [`Event::text`]), ou `None` se ele foi removido ou
/// a reserva foi perdida no meio do caminho.
pub async fn run_claimed_sync(db: &Db, repo: Repo, owner: &str) -> Result<Option<(Repo, Option<Event>)>> {
    let result = {
        let work = git::sync(&repo);
        tokio::pin!(work);
        let mut renew = tokio::time::interval(db::LEASE_RENEW);
        renew.tick().await;
        loop {
            tokio::select! {
                r = &mut work => break r,
                _ = renew.tick() => {
                    let (id, owner) = (repo.id.clone(), owner.to_string());
                    let _ = db.call(move |c| db::renew_sync(c, &id, &owner)).await;
                }
            }
        }
    };

    let (id, owner) = (repo.id.clone(), owner.to_string());
    Ok(db.call(move |c| db::finish_sync(c, &id, &owner, move |r| apply_result(r, result))).await?)
}

/// Aplica o resultado do git no repositório e devolve o evento a registrar.
fn apply_result(r: &mut Repo, result: std::result::Result<git::SyncOutcome, git::SyncError>) -> Option<Event> {
    let now = Utc::now();
    let event = match result {
        Ok(out) => {
            r.status = Status::Ok;
            r.last_sync = Some(now);
            r.last_error = None;
            r.mark_online(now);
            r.last_pulled = out.pulled;
            r.total_pulled += out.pulled as u64;
            if out.commit.is_some() {
                r.last_commit = out.commit;
            }
            r.current_branch = out.branch.or(r.current_branch.take());

            if out.cloned {
                Some((EventKind::Clone, String::new(), out.pulled))
            } else if out.pulled > 0 {
                Some((EventKind::Pull, String::new(), out.pulled))
            } else {
                None
            }
        }
        Err(git::SyncError::Offline(msg)) => {
            let was_offline = r.remote_online == Some(false);
            r.status = Status::Offline;
            r.last_error = Some(msg.clone());
            r.mark_offline(now);
            (!was_offline)
                .then(|| (EventKind::Offline, git::first_line(&msg), 0))
        }
        Err(git::SyncError::Failed(msg)) => {
            // O remoto respondeu (fetch ok), mas aplicar os commits falhou.
            r.status = Status::Error;
            r.last_error = Some(msg.clone());
            r.mark_online(now);
            Some((EventKind::Error, git::first_line(&msg), 0))
        }
    };
    event.map(|(kind, message, commits)| Event::new(&r.id, &r.name, kind, message, commits))
}
