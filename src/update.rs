//! Atualização automática pelas releases do GitHub.
//!
//! - [`check`] consulta a release mais recente **publicada** (`releases/latest`
//!   ignora rascunhos e pré-releases) e diz se ela é mais nova que esta versão.
//! - [`download`] baixa o instalador (`SaveBeforeDeath-<versão>-setup.exe`) e confere
//!   o SHA-256 com o `SHA256SUMS.txt` da mesma release.
//! - [`launch_installer`] roda o instalador em modo silencioso e reabre o app
//!   quando ele termina; quem chama encerra o app em seguida.
//!
//! A versão portátil, o Linux (AppImage/.tar.gz) e o `cargo run` não têm
//! instalador: lá o botão só abre a página da release ([`is_installed`]).

use std::{io::Read, path::PathBuf, time::Duration};

use sbd_core::t;
use serde::Deserialize;
use sha2::{Digest, Sha256};

/// `dono/repositório` das releases.
pub const REPO: &str = "danonep2/SabeBeforeDeath";
/// De quanto em quanto tempo procurar uma versão nova.
pub const CHECK_EVERY: Duration = Duration::from_secs(30 * 60);
/// Esta versão (o workflow de release grava a mesma em `Cargo.toml` e `nsh.json`).
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// Uma versão mais nova, pronta para baixar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    /// Sem o `v`, ex.: `1.1.0`.
    pub version: String,
    /// Página da release (notas, downloads).
    pub page: String,
    /// Instalador `.exe`; `None` se a release não tiver um.
    pub setup_url: Option<String>,
    pub setup_name: Option<String>,
    /// `SHA256SUMS.txt`, para conferir o instalador.
    pub sums_url: Option<String>,
}

/// O que o botão "Atualizar" está fazendo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Downloading,
    Installing,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .user_agent(&format!("SaveBeforeDeath/{CURRENT}"))
        .build()
}

/// Procura uma versão nova. `Ok(None)`: já está na mais recente.
pub async fn check() -> Result<Option<Update>, String> {
    tokio::task::spawn_blocking(|| {
        let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
        let resp = agent()
            .get(&url)
            .set("Accept", "application/vnd.github+json")
            .timeout(Duration::from_secs(15))
            .call()
            .map_err(|e| match e {
                ureq::Error::Status(404, _) => t!("update.err_no_release"),
                ureq::Error::Status(403 | 429, _) => t!("update.err_rate_limit"),
                other => t!("update.err_query", error = other),
            })?;
        let release: Release = resp.into_json().map_err(|e| t!("update.err_response", error = e))?;
        Ok(evaluate(release, CURRENT))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Decide, a partir da release, se há o que atualizar.
fn evaluate(release: Release, current: &str) -> Option<Update> {
    if release.draft || release.prerelease || !is_newer(&release.tag_name, current) {
        return None;
    }
    let setup = release.assets.iter().find(|a| {
        let n = a.name.to_ascii_lowercase();
        n.ends_with("-setup.exe")
    });
    let sums = release.assets.iter().find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt"));
    Some(Update {
        version: strip_v(&release.tag_name).to_string(),
        page: release.html_url,
        setup_url: setup.map(|a| a.browser_download_url.clone()),
        setup_name: setup.map(|a| a.name.clone()),
        sums_url: sums.map(|a| a.browser_download_url.clone()),
    })
}

fn strip_v(tag: &str) -> &str {
    let t = tag.trim();
    t.strip_prefix('v').or_else(|| t.strip_prefix('V')).unwrap_or(t)
}

/// `tag` (ex.: `v1.2.0`, `1.2.0-1`) é mais nova que `current`? Segue o semver:
/// `1.2.0-1` (pré-release) vem antes de `1.2.0`. Tags fora do padrão nunca são "mais novas".
pub fn is_newer(tag: &str, current: &str) -> bool {
    match (semver::Version::parse(strip_v(tag)), semver::Version::parse(strip_v(current))) {
        (Ok(new), Ok(cur)) => new > cur,
        _ => false,
    }
}

/// O app em execução veio do instalador do Windows? (o Inno Setup deixa
/// `unins000.exe` ao lado do `.exe`). No Linux, sempre `false`.
#[cfg(windows)]
pub fn is_installed() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join("unins000.exe").is_file()))
        .unwrap_or(false)
}

#[cfg(not(windows))]
pub fn is_installed() -> bool {
    false
}

/// Baixa o instalador para a pasta temporária e confere o SHA-256. Devolve o caminho.
pub async fn download(update: Update) -> Result<PathBuf, String> {
    tokio::task::spawn_blocking(move || {
        let url = update.setup_url.as_deref().ok_or_else(|| t!("update.err_no_installer"))?;
        let name = update.setup_name.clone().unwrap_or_else(|| format!("SaveBeforeDeath-{}-setup.exe", update.version));
        let agent = agent();

        let expected = match &update.sums_url {
            Some(u) => {
                let sums = agent
                    .get(u)
                    .timeout(Duration::from_secs(30))
                    .call()
                    .map_err(|e| t!("update.err_sums_download", error = e))?
                    .into_string()
                    .map_err(|e| e.to_string())?;
                Some(checksum_for(&sums, &name).ok_or_else(|| t!("update.err_not_in_sums", file = name))?)
            }
            None => None,
        };
        let Some(expected) = expected else {
            return Err(t!("update.err_no_sums"));
        };

        let resp = agent
            .get(url)
            .timeout(Duration::from_secs(15 * 60))
            .call()
            .map_err(|e| t!("update.err_download", error = e))?;
        let mut bytes = Vec::new();
        resp.into_reader()
            .take(512 * 1024 * 1024)
            .read_to_end(&mut bytes)
            .map_err(|e| t!("update.err_download", error = e))?;

        let got = hex(&Sha256::digest(&bytes));
        if !got.eq_ignore_ascii_case(&expected) {
            return Err(t!("update.err_checksum"));
        }

        let dir = std::env::temp_dir().join("SaveBeforeDeath-update");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = dir.join(sanitize(&name));
        std::fs::write(&path, &bytes).map_err(|e| t!("update.err_save", error = e))?;
        Ok(path)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Roda o instalador em modo silencioso (só a barra de progresso) e, quando ele
/// termina, reabre o app. O script lê os caminhos de variáveis de ambiente,
/// então espaços e acentos não precisam de escape. Quem chama deve encerrar o app logo depois.
#[cfg(windows)]
pub fn launch_installer(setup: &std::path::Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;

    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let script = setup.with_extension("cmd");
    std::fs::write(
        &script,
        "@echo off\r\n\
         \"%SBD_SETUP%\" /SILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS\r\n\
         start \"\" \"%SBD_EXE%\"\r\n",
    )
    .map_err(|e| e.to_string())?;
    std::process::Command::new("cmd")
        .args(["/d", "/c"])
        .arg(&script)
        .env("SBD_SETUP", setup)
        .env("SBD_EXE", exe)
        // CREATE_NO_WINDOW | DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP: sobrevive ao app.
        .creation_flags(0x0800_0000 | 0x0000_0008 | 0x0000_0200)
        .spawn()
        .map_err(|e| t!("update.err_launch", error = e))?;
    Ok(())
}

#[cfg(not(windows))]
pub fn launch_installer(_setup: &std::path::Path) -> Result<(), String> {
    Err(t!("update.err_windows_only"))
}

/// O hash de `name` num `SHA256SUMS.txt` (`<hash>  <arquivo>` por linha).
fn checksum_for(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let line = line.trim_start_matches('\u{feff}').trim();
        let (hash, file) = line.split_once(char::is_whitespace)?;
        let file = file.trim().trim_start_matches('*');
        (file.eq_ignore_ascii_case(name) && hash.len() == 64).then(|| hash.to_ascii_lowercase())
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sanitize(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, assets: &[&str]) -> Release {
        Release {
            tag_name: tag.into(),
            html_url: format!("https://github.com/{REPO}/releases/tag/{tag}"),
            draft: false,
            prerelease: false,
            assets: assets
                .iter()
                .map(|n| Asset { name: (*n).into(), browser_download_url: format!("https://example.com/{n}") })
                .collect(),
        }
    }

    #[test]
    fn compares_versions() {
        assert!(is_newer("v1.0.1", "1.0.0"));
        assert!(is_newer("v1.1.0", "1.0.9"));
        assert!(is_newer("2.0.0", "1.99.99"));
        assert!(!is_newer("v1.0.0", "1.0.0"));
        assert!(!is_newer("v0.9.0", "1.0.0"));
        // Pré-release numérico do workflow: 1.1.0-1 < 1.1.0, mas > 1.0.0.
        assert!(is_newer("v1.1.0-1", "1.0.0"));
        assert!(!is_newer("v1.1.0-1", "1.1.0"));
        assert!(is_newer("v1.1.0", "1.1.0-1"));
        assert!(is_newer("v1.1.0-2", "1.1.0-1"));
        assert!(!is_newer("nightly", "1.0.0"));
    }

    #[test]
    fn picks_assets() {
        let r = release("v1.2.0", &["SaveBeforeDeath-1.2.0-portable.zip", "SaveBeforeDeath-1.2.0-setup.exe", "SHA256SUMS.txt"]);
        let u = evaluate(r, "1.0.0").unwrap();
        assert_eq!(u.version, "1.2.0");
        assert_eq!(u.setup_name.as_deref(), Some("SaveBeforeDeath-1.2.0-setup.exe"));
        assert_eq!(u.sums_url.as_deref(), Some("https://example.com/SHA256SUMS.txt"));

        assert!(evaluate(release("v1.0.0", &[]), "1.0.0").is_none());
        let mut draft = release("v9.0.0", &[]);
        draft.draft = true;
        assert!(evaluate(draft, "1.0.0").is_none());
        let mut pre = release("v9.0.0", &[]);
        pre.prerelease = true;
        assert!(evaluate(pre, "1.0.0").is_none());
        // Sem instalador: ainda avisa (o botão abre a página da release).
        assert_eq!(evaluate(release("v1.2.0", &[]), "1.0.0").unwrap().setup_url, None);
    }

    #[test]
    fn reads_checksums() {
        let h = "a".repeat(64);
        let sums = format!("\u{feff}{h}  SaveBeforeDeath-1.2.0-setup.exe\r\n{}  SaveBeforeDeath-1.2.0-portable.zip\r\n", "b".repeat(64));
        assert_eq!(checksum_for(&sums, "SaveBeforeDeath-1.2.0-setup.exe"), Some(h));
        assert_eq!(checksum_for(&sums, "outro.exe"), None);
        assert_eq!(hex(&Sha256::digest(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    /// Consulta real ao GitHub (rede): `cargo test -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn checks_github() {
        assert!(check().await.is_ok());
    }
}
