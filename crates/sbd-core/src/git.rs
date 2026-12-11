//! Execução dos comandos `git`. Usa sempre lista de argumentos (sem shell).

#[cfg(windows)]
use std::path::PathBuf;
use std::{
    path::Path,
    process::Stdio,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use tokio::process::Command;

use crate::store::{CommitInfo, Repo};

const GIT_TIMEOUT: Duration = Duration::from_secs(10 * 60);

pub struct SyncOutcome {
    pub cloned: bool,
    pub pulled: u32,
    pub commit: Option<CommitInfo>,
    pub branch: Option<String>,
}

pub enum SyncError {
    /// Não foi possível falar com o remoto (fetch/clone falhou).
    Offline(String),
    /// O remoto respondeu, mas algo local deu errado.
    Failed(String),
}

async fn git(args: &[&str], cwd: Option<&Path>) -> Result<String, String> {
    git_timeout(args, cwd, GIT_TIMEOUT).await
}

async fn git_timeout(args: &[&str], cwd: Option<&Path>, limit: Duration) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.args(args)
        // Nunca pedir credenciais interativamente — o processo roda em segundo plano.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .env("GIT_ASKPASS", "")
        .env("SSH_ASKPASS", "")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW

    let out = tokio::time::timeout(limit, cmd.output())
        .await
        .map_err(|_| crate::t!("git.timeout", seconds = limit.as_secs()))?
        .map_err(|e| crate::t!("git.spawn_failed", error = e))?;

    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if out.status.success() {
        Ok(stdout)
    } else if stderr.is_empty() {
        Err(if stdout.is_empty() { crate::t!("git.exit_status", status = out.status) } else { stdout })
    } else {
        Err(stderr)
    }
}

pub async fn version() -> Result<String, String> {
    git(&["--version"], None).await
}

/// Página oficial de download do Git (no Linux, a de instalação pelos gerenciadores de pacotes).
#[cfg(target_os = "linux")]
pub const DOWNLOAD_URL: &str = "https://git-scm.com/download/linux";
#[cfg(not(target_os = "linux"))]
pub const DOWNLOAD_URL: &str = "https://git-scm.com/downloads";

/// Se o git foi encontrado na última verificação. Sem git o app fica bloqueado.
static AVAILABLE: AtomicBool = AtomicBool::new(false);

pub fn is_available() -> bool {
    AVAILABLE.load(Ordering::Relaxed)
}

/// Procura o git no sistema e guarda o resultado. Devolve a versão encontrada.
pub async fn check() -> Option<String> {
    let mut found = version().await.ok();
    if found.is_none() && add_known_install_to_path() {
        found = version().await.ok();
    }
    AVAILABLE.store(found.is_some(), Ordering::Relaxed);
    found
}

/// O instalador do Git altera o PATH do sistema, mas um processo que já estava
/// aberto continua com o PATH antigo. Procura nas pastas padrão de instalação
/// para que "Verificar novamente" funcione sem reiniciar o app.
fn add_known_install_to_path() -> bool {
    #[cfg(windows)]
    {
        let mut candidates = Vec::new();
        for var in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"] {
            if let Some(base) = std::env::var_os(var) {
                candidates.push(PathBuf::from(base).join("Git").join("cmd"));
            }
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            candidates.push(PathBuf::from(local).join("Programs").join("Git").join("cmd"));
        }
        if let Some(dir) = candidates.into_iter().find(|d| d.join("git.exe").is_file()) {
            let mut paths = vec![dir];
            if let Some(current) = std::env::var_os("PATH") {
                paths.extend(std::env::split_paths(&current));
            }
            if let Ok(joined) = std::env::join_paths(paths) {
                std::env::set_var("PATH", joined);
                return true;
            }
        }
    }
    false
}

/// Consulta o remoto sem clonar: branch padrão (HEAD) e lista de branches.
pub async fn ls_remote(url: &str) -> Result<(Option<String>, Vec<String>), String> {
    let out = git_timeout(
        &["ls-remote", "--symref", url, "HEAD", "refs/heads/*"],
        None,
        Duration::from_secs(30),
    )
    .await?;

    let mut default = None;
    let mut branches = Vec::new();
    for line in out.lines() {
        if let Some(rest) = line.strip_prefix("ref: ") {
            // "ref: refs/heads/main\tHEAD"
            if let Some((target, "HEAD")) = rest.split_once('\t') {
                default = target.strip_prefix("refs/heads/").map(str::to_string);
            }
        } else if let Some((_, name)) = line.split_once('\t') {
            if let Some(b) = name.strip_prefix("refs/heads/") {
                branches.push(b.to_string());
            }
        }
    }
    branches.sort_by_key(|b| (Some(b) != default.as_ref(), b.to_lowercase()));
    branches.dedup();
    Ok((default, branches))
}

pub fn first_error_line(err: &str) -> String {
    first_line(err)
}

pub async fn sync(repo: &Repo) -> Result<SyncOutcome, SyncError> {
    let path = Path::new(&repo.path);
    if path.join(".git").exists() {
        update(repo, path).await
    } else {
        clone(repo, path).await
    }
}

async fn clone(repo: &Repo, path: &Path) -> Result<SyncOutcome, SyncError> {
    let non_empty = std::fs::read_dir(path).map(|mut d| d.next().is_some()).unwrap_or(false);
    if non_empty {
        return Err(SyncError::Failed(crate::t!("git.folder_not_repo", path = path.display())));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| SyncError::Failed(e.to_string()))?;
    }

    let dest = path.display().to_string();
    let mut args = vec!["clone", "--no-progress"];
    if let Some(b) = &repo.branch {
        args.extend(["--branch", b.as_str()]);
    }
    args.extend(["--", repo.url.as_str(), dest.as_str()]);

    if let Err(e) = git(&args, None).await {
        return Err(if looks_unreachable(&e) { SyncError::Offline(e) } else { SyncError::Failed(e) });
    }

    let pulled = git(&["rev-list", "--count", "HEAD"], Some(path))
        .await
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);

    Ok(SyncOutcome { cloned: true, pulled, commit: last_commit(path).await, branch: current_branch(path).await })
}

async fn update(repo: &Repo, path: &Path) -> Result<SyncOutcome, SyncError> {
    // Mantém o origin igual ao cadastrado (a URL pode ter sido editada).
    if git(&["remote", "set-url", "origin", &repo.url], Some(path)).await.is_err() {
        let _ = git(&["remote", "add", "origin", &repo.url], Some(path)).await;
    }

    // 1) fetch → define online/offline
    git(&["fetch", "--prune", "--no-progress", "origin"], Some(path))
        .await
        .map_err(SyncError::Offline)?;

    // 2) garante a branch configurada
    let mut branch = current_branch(path).await;
    if let Some(wanted) = &repo.branch {
        if branch.as_deref() != Some(wanted.as_str()) {
            git(&["checkout", wanted], Some(path)).await.map_err(SyncError::Failed)?;
            branch = Some(wanted.clone());
        }
    }

    // 3) descobre o alvo do merge
    let target = match &repo.branch {
        Some(b) => Some(format!("origin/{b}")),
        None => match git(&["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"], Some(path)).await {
            Ok(u) if !u.is_empty() => Some(u),
            _ => branch.as_ref().map(|b| format!("origin/{b}")),
        },
    };
    let Some(target) = target else {
        // Repositório remoto vazio ou HEAD destacado: nada para aplicar.
        return Ok(SyncOutcome { cloned: false, pulled: 0, commit: last_commit(path).await, branch });
    };
    if git(&["rev-parse", "--verify", "--quiet", &target], Some(path)).await.is_err() {
        return Err(SyncError::Failed(crate::t!("git.branch_gone", branch = target)));
    }

    // 4) fast-forward
    let before = git(&["rev-parse", "HEAD"], Some(path)).await.ok();
    git(&["merge", "--ff-only", "--no-edit", &target], Some(path)).await.map_err(SyncError::Failed)?;
    let after = git(&["rev-parse", "HEAD"], Some(path)).await.ok();

    let pulled = match (before, after) {
        (Some(b), Some(a)) if a != b => git(&["rev-list", "--count", &format!("{b}..{a}")], Some(path))
            .await
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0),
        (None, Some(a)) => git(&["rev-list", "--count", &a], Some(path)).await.ok().and_then(|s| s.parse().ok()).unwrap_or(0),
        _ => 0,
    };

    Ok(SyncOutcome { cloned: false, pulled, commit: last_commit(path).await, branch })
}

async fn current_branch(path: &Path) -> Option<String> {
    git(&["rev-parse", "--abbrev-ref", "HEAD"], Some(path)).await.ok().filter(|b| !b.is_empty() && b != "HEAD")
}

async fn last_commit(path: &Path) -> Option<CommitInfo> {
    let out = git(&["log", "-1", "--format=%H%x1f%h%x1f%s%x1f%an%x1f%cI"], Some(path)).await.ok()?;
    let mut parts = out.split('\u{1f}');
    Some(CommitInfo {
        hash: parts.next()?.to_string(),
        short_hash: parts.next()?.to_string(),
        message: parts.next()?.to_string(),
        author: parts.next()?.to_string(),
        date: parts.next()?.to_string(),
    })
}

fn looks_unreachable(err: &str) -> bool {
    let e = err.to_lowercase();
    [
        "not found",
        "does not appear to be a git repository",
        "could not read from remote",
        "could not resolve",
        "unable to access",
        "authentication failed",
        "permission denied",
        "connection",
        "timed out",
        "no such device or address",
        "terminal prompts disabled",
    ]
    .iter()
    .any(|p| e.contains(p))
}

/// Apaga a pasta do repositório. No Windows os objetos do git são somente-leitura e
/// impedem a remoção, então o atributo é retirado antes. No Linux/macOS apagar depende
/// só da permissão da pasta, e mexer no modo dos arquivos daria escrita para todos.
pub async fn force_remove(path: &Path) -> bool {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        #[cfg(windows)]
        fn clear_readonly(p: &Path) {
            if let Ok(entries) = std::fs::read_dir(p) {
                for e in entries.flatten() {
                    let ep = e.path();
                    if ep.is_dir() {
                        clear_readonly(&ep);
                    } else if let Ok(meta) = ep.metadata() {
                        let mut perm = meta.permissions();
                        #[allow(clippy::permissions_set_readonly_false)]
                        perm.set_readonly(false);
                        let _ = std::fs::set_permissions(&ep, perm);
                    }
                }
            }
        }
        #[cfg(windows)]
        clear_readonly(&path);
        std::fs::remove_dir_all(&path).is_ok()
    })
    .await
    .unwrap_or(false)
}

/// Linha mais útil da saída do git: prefere `fatal:`/`error:` à primeira linha.
pub fn first_line(s: &str) -> String {
    if s.trim().is_empty() {
        return crate::t!("common.unknown_error");
    }
    let lines: Vec<&str> = s.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    lines
        .iter()
        .find(|l| l.starts_with("fatal:") || l.starts_with("error:"))
        .or_else(|| lines.iter().find(|l| !l.starts_with("Cloning into")))
        .or(lines.first())
        .copied()
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect()
}
