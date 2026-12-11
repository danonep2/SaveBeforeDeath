//! Consulta informações de uma origin antes de cadastrá-la:
//! plataforma (GitHub, GitLab…), branches via `git ls-remote` e, quando a
//! plataforma tem API pública, descrição, visibilidade, estrelas etc.

use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use crate::git;

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct RemoteInfo {
    /// github | gitlab | bitbucket | gitea | azure | local | git
    pub provider: String,
    pub provider_label: String,
    pub host: Option<String>,
    /// Caminho `dono/projeto` (pode ter subgrupos no GitLab).
    pub full_name: Option<String>,
    pub name: String,

    /// `git ls-remote` respondeu.
    pub reachable: bool,
    pub error: Option<String>,
    pub default_branch: Option<String>,
    pub branches: Vec<String>,

    /// Dados da API da plataforma (best effort; `None` se privado/sem API).
    pub api: bool,
    pub description: Option<String>,
    pub private: Option<bool>,
    pub archived: Option<bool>,
    pub stars: Option<u64>,
    pub forks: Option<u64>,
    pub language: Option<String>,
    pub updated_at: Option<String>,
    pub web_url: Option<String>,
}

pub struct Parsed {
    pub host: Option<String>,
    pub path: Option<String>,
}

/// Aceita `https://host/dono/repo(.git)`, `ssh://git@host:porta/dono/repo`,
/// `git@host:dono/repo.git` e caminhos locais.
pub fn parse(url: &str) -> Parsed {
    let clean = |p: &str| {
        let p = p.trim_matches('/').trim_end_matches(".git").trim_matches('/').to_string();
        (!p.is_empty()).then_some(p)
    };
    if let Some((scheme, rest)) = url.split_once("://") {
        if scheme.eq_ignore_ascii_case("file") {
            return Parsed { host: None, path: clean(rest) };
        }
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        let host = authority.rsplit('@').next().unwrap_or(authority);
        let host = host.split(':').next().unwrap_or(host).to_lowercase();
        return Parsed { host: Some(host), path: clean(path) };
    }
    // scp-like: user@host:path  (mas não "C:\..." do Windows)
    if let Some((left, path)) = url.split_once(':') {
        if left.contains('@') && !path.starts_with('\\') {
            let host = left.rsplit('@').next().unwrap_or(left).to_lowercase();
            return Parsed { host: Some(host), path: clean(path) };
        }
    }
    Parsed { host: None, path: clean(url) }
}

/// Plataforma de um host: (id estável, nome para mostrar no idioma atual).
pub fn provider_for(host: Option<&str>) -> (&'static str, String) {
    let (id, label) = match host {
        None => ("local", ""),
        Some(h) if h == "github.com" || h.ends_with(".github.com") || h.contains("github") => ("github", "GitHub"),
        Some(h) if h.contains("gitlab") => ("gitlab", "GitLab"),
        Some(h) if h.contains("bitbucket") => ("bitbucket", "Bitbucket"),
        Some(h) if h == "codeberg.org" || h.contains("gitea") || h.contains("forgejo") => ("gitea", "Gitea / Codeberg"),
        Some(h) if h.contains("dev.azure.com") || h.contains("visualstudio.com") => ("azure", "Azure DevOps"),
        Some(_) => ("git", ""),
    };
    match id {
        "local" => (id, crate::t!("provider.local")),
        "git" => (id, crate::t!("provider.git")),
        _ => (id, label.to_string()),
    }
}

pub async fn inspect(url: &str) -> RemoteInfo {
    let parsed = parse(url);
    let (provider, label) = provider_for(parsed.host.as_deref());
    let mut info = RemoteInfo {
        provider: provider.into(),
        provider_label: label,
        host: parsed.host.clone(),
        full_name: parsed.path.clone().filter(|_| parsed.host.is_some()),
        name: crate::store::name_from_url(url),
        ..Default::default()
    };

    let api_url = api_endpoint(provider, parsed.host.as_deref(), parsed.path.as_deref());
    let (ls, api) = tokio::join!(git::ls_remote(url), fetch_api(api_url));

    match ls {
        Ok((default, branches)) => {
            info.reachable = true;
            info.default_branch = default;
            info.branches = branches;
        }
        Err(e) => info.error = Some(explain(&git::first_error_line(&e))),
    }
    if let Some(v) = api {
        apply_api(&mut info, provider, &v);
    }
    info
}

/// Traduz os erros mais comuns do git numa dica, no idioma atual.
fn explain(err: &str) -> String {
    let e = err.to_lowercase();
    let hint = if e.contains("cannot prompt") || e.contains("terminal prompts disabled") || e.contains("authentication failed") {
        crate::t!("remote.hint_auth")
    } else if e.contains("could not read from remote") || e.contains("permission denied (publickey)") || e.contains("host key verification") {
        crate::t!("remote.hint_ssh")
    } else if e.contains("not found") || e.contains("does not appear to be a git repository") || e.contains("does not exist") {
        crate::t!("remote.hint_not_found")
    } else if e.contains("could not resolve host") || e.contains("unable to access") || e.contains("timed out") {
        crate::t!("remote.hint_network")
    } else {
        return err.to_string();
    };
    format!("{hint} [{err}]")
}

fn api_endpoint(provider: &str, host: Option<&str>, path: Option<&str>) -> Option<String> {
    let (host, path) = (host?, path?);
    match provider {
        "github" if host == "github.com" => {
            let mut it = path.splitn(3, '/');
            let (o, r) = (it.next()?, it.next()?);
            Some(format!("https://api.github.com/repos/{o}/{r}"))
        }
        "gitlab" => Some(format!("https://{host}/api/v4/projects/{}", path.replace('/', "%2F"))),
        "bitbucket" if host == "bitbucket.org" => {
            let mut it = path.splitn(3, '/');
            let (o, r) = (it.next()?, it.next()?);
            Some(format!("https://api.bitbucket.org/2.0/repositories/{o}/{r}"))
        }
        "gitea" => {
            let mut it = path.splitn(3, '/');
            let (o, r) = (it.next()?, it.next()?);
            Some(format!("https://{host}/api/v1/repos/{o}/{r}"))
        }
        _ => None,
    }
}

async fn fetch_api(url: Option<String>) -> Option<Value> {
    let url = url?;
    tokio::task::spawn_blocking(move || {
        ureq::get(&url)
            .set("User-Agent", "SaveBeforeDeath")
            .set("Accept", "application/json")
            .timeout(Duration::from_secs(8))
            .call()
            .ok()?
            .into_json::<Value>()
            .ok()
    })
    .await
    .ok()
    .flatten()
}

fn apply_api(info: &mut RemoteInfo, provider: &str, v: &Value) {
    let s = |k: &str| v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    let n = |k: &str| v.get(k).and_then(Value::as_u64);
    let b = |k: &str| v.get(k).and_then(Value::as_bool);

    match provider {
        "github" | "gitea" => {
            info.description = s("description");
            info.private = b("private");
            info.archived = b("archived");
            info.stars = n("stargazers_count").or(n("stars_count"));
            info.forks = n("forks_count");
            info.language = s("language");
            info.updated_at = s("pushed_at").or(s("updated_at"));
            info.web_url = s("html_url");
            info.full_name = s("full_name").or(info.full_name.take());
            if info.default_branch.is_none() {
                info.default_branch = s("default_branch");
            }
            if let Some(name) = s("name") {
                info.name = name;
            }
        }
        "gitlab" => {
            info.description = s("description");
            info.private = s("visibility").map(|x| x != "public");
            info.archived = b("archived");
            info.stars = n("star_count");
            info.forks = n("forks_count");
            info.updated_at = s("last_activity_at");
            info.web_url = s("web_url");
            info.full_name = s("path_with_namespace").or(info.full_name.take());
            if info.default_branch.is_none() {
                info.default_branch = s("default_branch");
            }
            if let Some(name) = s("path") {
                info.name = name;
            }
        }
        "bitbucket" => {
            info.description = s("description");
            info.private = b("is_private");
            info.language = s("language");
            info.updated_at = s("updated_on");
            info.web_url = v.pointer("/links/html/href").and_then(Value::as_str).map(str::to_string);
            info.full_name = s("full_name").or(info.full_name.take());
            if info.default_branch.is_none() {
                info.default_branch = v.pointer("/mainbranch/name").and_then(Value::as_str).map(str::to_string);
            }
            if let Some(name) = s("slug") {
                info.name = name;
            }
        }
        _ => return,
    }
    info.api = true;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_urls() {
        let p = parse("https://github.com/dono/repo.git");
        assert_eq!((p.host.as_deref(), p.path.as_deref()), (Some("github.com"), Some("dono/repo")));
        let p = parse("git@gitlab.com:grupo/sub/repo.git");
        assert_eq!((p.host.as_deref(), p.path.as_deref()), (Some("gitlab.com"), Some("grupo/sub/repo")));
        let p = parse("ssh://git@bitbucket.org:7999/time/app");
        assert_eq!((p.host.as_deref(), p.path.as_deref()), (Some("bitbucket.org"), Some("time/app")));
        let p = parse("C:\\repos\\projeto");
        assert_eq!(p.host, None);
        let p = parse("C:/repos/projeto.git");
        assert_eq!(p.host, None);
    }

    /// Usa a rede: `cargo test -- --ignored --nocapture`
    /// (SBD_TEST_URLS="url1 url2" para testar outras origins).
    #[tokio::test]
    #[ignore]
    async fn inspect_real_remotes() {
        let urls = std::env::var("SBD_TEST_URLS").unwrap_or_else(|_| {
            "https://github.com/octocat/Hello-World.git https://gitlab.com/gitlab-org/gitlab-test.git \
             https://github.com/octocat/nao-existe-xyz-123.git"
                .into()
        });
        for url in urls.split_whitespace() {
            let i = inspect(url).await;
            println!(
                "\n{url}\n  {} | {:?} | nome={} | ok={} | api={} | padrão={:?} | {} branches {:?}\n  desc={:?} privado={:?} ★={:?} atualizado={:?}\n  erro={:?}",
                i.provider_label, i.full_name, i.name, i.reachable, i.api, i.default_branch,
                i.branches.len(), i.branches.iter().take(5).collect::<Vec<_>>(),
                i.description, i.private, i.stars, i.updated_at, i.error
            );
        }
    }
}
