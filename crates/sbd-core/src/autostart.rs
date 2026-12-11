//! Iniciar com o sistema.
//!
//! O `set_launch_at_login` do nsh grava só o caminho do executável, sem
//! argumentos — não dá para iniciar com `--minimized`. Então gravamos a
//! entrada nós mesmos, como o tauri-plugin-autostart fazia: no Windows o valor
//! em `Run` do registro, no Linux um `.desktop` em `~/.config/autostart`.
//!
//! Recebe o executável do app: o próprio app passa o dele ([`app_exe`]); o CLI
//! passa o do app instalado ao lado dele.

use std::path::{Path, PathBuf};

#[cfg(not(windows))]
use crate::paths::env_path;
use crate::paths::MINIMIZED_ARG;

#[cfg(windows)]
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
/// O mesmo nome que o tauri-plugin-autostart usava: atualizar substitui a entrada antiga.
#[cfg(windows)]
const RUN_VALUE: &str = "SaveBeforeDeath";

#[cfg(windows)]
fn reg(args: &[&str]) -> std::io::Result<std::process::Output> {
    let mut cmd = std::process::Command::new("reg");
    cmd.args(args).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd.output()
}

#[cfg(windows)]
pub fn enabled(exe: &Path) -> bool {
    reg(&["query", RUN_KEY, "/v", RUN_VALUE])
        .map(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains(&*exe.to_string_lossy()))
        .unwrap_or(false)
}

#[cfg(windows)]
pub fn set(exe: &Path, on: bool) -> Result<(), String> {
    let out = if on {
        let command = format!("\"{}\" {MINIMIZED_ARG}", exe.display());
        reg(&["add", RUN_KEY, "/v", RUN_VALUE, "/t", "REG_SZ", "/d", &command, "/f"])
    } else {
        reg(&["delete", RUN_KEY, "/v", RUN_VALUE, "/f"])
    }
    .map_err(|e| e.to_string())?;
    if out.status.success() || !on {
        Ok(())
    } else {
        Err(crate::t!("autostart.failed", error = String::from_utf8_lossy(&out.stderr).trim()))
    }
}

/// `~/.config/autostart/SaveBeforeDeath.desktop` (XDG Autostart).
#[cfg(not(windows))]
fn autostart_file() -> Option<PathBuf> {
    let config = env_path("XDG_CONFIG_HOME").or_else(|| env_path("HOME").map(|h| h.join(".config")))?;
    Some(config.join("autostart").join("SaveBeforeDeath.desktop"))
}

/// `Exec` da entrada: caminho entre aspas, com `\`, `"`, `` ` `` e `$` escapados (Desktop Entry Spec).
#[cfg(not(windows))]
fn autostart_exec(exe: &Path) -> String {
    let mut quoted = String::from('"');
    for c in exe.to_string_lossy().chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    quoted.push('"');
    // O próprio arquivo é lido com escapes de string: cada `\` vira `\\`.
    format!("{} {MINIMIZED_ARG}", quoted.replace('\\', "\\\\"))
}

#[cfg(not(windows))]
pub fn enabled(exe: &Path) -> bool {
    let Some(file) = autostart_file() else { return false };
    std::fs::read_to_string(file)
        .map(|s| s.lines().any(|l| l.strip_prefix("Exec=") == Some(autostart_exec(exe).as_str())))
        .unwrap_or(false)
}

#[cfg(not(windows))]
pub fn set(exe: &Path, on: bool) -> Result<(), String> {
    let file = autostart_file().ok_or_else(|| crate::t!("autostart.no_home"))?;
    let fail = |e: std::io::Error| crate::t!("autostart.failed", error = e);
    if !on {
        return match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(fail(e)),
            _ => Ok(()),
        };
    }
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=SaveBeforeDeath\nComment={}\n\
         Exec={}\nIcon=com.savebeforedeath.desktop\nTerminal=false\nStartupNotify=false\nX-GNOME-Autostart-enabled=true\n",
        crate::t!("autostart.comment"),
        autostart_exec(exe)
    );
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(fail)?;
    }
    std::fs::write(&file, entry).map_err(fail)
}


/// O executável que o autostart deve abrir quando quem chama é o próprio app.
/// Num AppImage é o próprio `.AppImage` (o `current_exe` fica numa montagem
/// temporária que some quando o app fecha).
pub fn app_exe() -> Result<PathBuf, String> {
    #[cfg(not(windows))]
    if let Some(p) = env_path("APPIMAGE") {
        return Ok(p);
    }
    std::env::current_exe().map_err(|e| e.to_string())
}
