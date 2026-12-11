//! Modelo de dados. A persistência fica em `db.rs` (SQLite).

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// Ainda não sincronizado.
    #[default]
    Idle,
    Syncing,
    /// Última sincronização deu certo.
    Ok,
    /// O remoto respondeu, mas aplicar as mudanças falhou (conflito, pasta suja…).
    Error,
    /// O `fetch` falhou: remoto removido, sem acesso ou sem rede.
    Offline,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Idle => "idle",
            Status::Syncing => "syncing",
            Status::Ok => "ok",
            Status::Error => "error",
            Status::Offline => "offline",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "idle" => Status::Idle,
            "syncing" => Status::Syncing,
            "ok" => Status::Ok,
            "error" => Status::Error,
            "offline" => Status::Offline,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CommitInfo {
    pub hash: String,
    pub short_hash: String,
    pub message: String,
    pub author: String,
    pub date: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Repo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    pub url: String,
    pub branch: Option<String>,
    pub path: String,
    pub interval_minutes: u64,
    #[serde(default)]
    pub paused: bool,
    pub created_at: DateTime<Utc>,

    #[serde(default)]
    pub status: Status,
    /// `Some(true)` = último fetch funcionou; `Some(false)` = remoto inacessível.
    #[serde(default)]
    pub remote_online: Option<bool>,
    /// Última vez em que o remoto respondeu.
    #[serde(default)]
    pub last_seen_online: Option<DateTime<Utc>>,
    /// Desde quando o remoto está offline (limpo quando volta).
    #[serde(default)]
    pub offline_since: Option<DateTime<Utc>>,
    #[serde(default)]
    pub last_sync: Option<DateTime<Utc>>,
    #[serde(default)]
    pub last_attempt: Option<DateTime<Utc>>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub last_commit: Option<CommitInfo>,
    #[serde(default)]
    pub current_branch: Option<String>,
    #[serde(default)]
    pub last_pulled: u32,
    #[serde(default)]
    pub total_pulled: u64,
}

impl Repo {
    pub fn new(name: String, url: String, branch: Option<String>, path: String, interval_minutes: u64) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name,
            description: None,
            url,
            branch,
            path,
            interval_minutes,
            paused: false,
            created_at: Utc::now(),
            status: Status::Idle,
            remote_online: None,
            last_seen_online: None,
            offline_since: None,
            last_sync: None,
            last_attempt: None,
            last_error: None,
            last_commit: None,
            current_branch: None,
            last_pulled: 0,
            total_pulled: 0,
        }
    }

    pub fn mark_online(&mut self, now: DateTime<Utc>) {
        self.remote_online = Some(true);
        self.last_seen_online = Some(now);
        self.offline_since = None;
    }

    pub fn mark_offline(&mut self, now: DateTime<Utc>) {
        if self.remote_online != Some(false) || self.offline_since.is_none() {
            self.offline_since = Some(now);
        }
        self.remote_online = Some(false);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EventKind {
    Added,
    Removed,
    Clone,
    Pull,
    Error,
    Offline,
}

impl EventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EventKind::Added => "added",
            EventKind::Removed => "removed",
            EventKind::Clone => "clone",
            EventKind::Pull => "pull",
            EventKind::Error => "error",
            EventKind::Offline => "offline",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "added" => EventKind::Added,
            "removed" => EventKind::Removed,
            "clone" => EventKind::Clone,
            "pull" => EventKind::Pull,
            "error" => EventKind::Error,
            "offline" => EventKind::Offline,
            _ => return None,
        })
    }
}

/// Um item do histórico. `message` guarda só o detalhe que não dá para
/// traduzir (a linha de erro do git); o texto mostrado vem de [`Event::text`],
/// no idioma atual.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub id: String,
    pub repo_id: String,
    pub repo_name: String,
    pub kind: EventKind,
    pub message: String,
    pub commits: u32,
    pub at: DateTime<Utc>,
}

impl Event {
    pub fn new(repo_id: &str, repo_name: &str, kind: EventKind, message: String, commits: u32) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            repo_id: repo_id.to_string(),
            repo_name: repo_name.to_string(),
            kind,
            message,
            commits,
            at: Utc::now(),
        }
    }

    /// Texto do evento no idioma atual ("3 novos commits", "Remoto indisponível — …").
    pub fn text(&self) -> String {
        match self.kind {
            EventKind::Added => crate::t!("event.added"),
            EventKind::Removed => crate::t!("event.removed"),
            EventKind::Clone => crate::t!("event.cloned", count = self.commits),
            EventKind::Pull => crate::t!("event.pulled", count = self.commits),
            EventKind::Offline => {
                // Versões até a 1.1 gravavam a frase pronta, em português.
                let detail = self.message.strip_prefix("Remoto indisponível — ").unwrap_or(&self.message);
                crate::t!("event.offline", detail = detail)
            }
            EventKind::Error => self.message.clone(),
        }
    }
}

/// Preferências do usuário (tabela `settings`, uma linha por chave).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// Pasta onde novos repositórios são clonados. `None` = padrão (Documentos/SaveBeforeDeath).
    #[serde(default)]
    pub repos_dir: Option<String>,
    /// Ao fechar a janela, continua rodando na bandeja.
    #[serde(default = "yes")]
    pub close_to_tray: bool,
    /// Procura atualizações nas releases do GitHub a cada 30 min.
    #[serde(default = "yes")]
    pub auto_update: bool,
    /// Idioma (`ptbr`, `en`…). `None` = o do sistema (veja `i18n`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { repos_dir: None, close_to_tray: true, auto_update: true, language: None }
    }
}

fn yes() -> bool {
    true
}

/// `https://github.com/dono/projeto.git` → `projeto`
pub fn name_from_url(url: &str) -> String {
    let trimmed = url.trim_end_matches('/').trim_end_matches(".git");
    trimmed
        .rsplit(['/', ':', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("repositorio")
        .to_string()
}

/// Forma normalizada do nome, para buscas (`sbdeath <repo>`).
pub fn slug(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c.to_ascii_lowercase() } else { '-' })
        .collect();
    let s = s.trim_matches(|c| c == '-' || c == '.').to_string();
    if s.is_empty() { "repositorio".into() } else { s }
}

/// Nome de pasta a partir do nome do repositório: mantém o que o usuário digitou
/// e troca só o que nenhum sistema aceita (`<>:"/\|?*`, controles, pontos/espaços
/// nas pontas, nomes reservados do Windows).
pub fn folder_name(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') { '-' } else { c })
        .collect();
    let s = s.trim_matches(|c: char| c == '.' || c.is_whitespace()).to_string();
    let stem = s.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit());
    if s.is_empty() {
        "repositorio".into()
    } else if reserved {
        format!("_{s}")
    } else {
        s
    }
}
