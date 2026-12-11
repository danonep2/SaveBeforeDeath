//! Integração com o sistema: abrir pastas e links, achar o app desktop e
//! ligar/desligar a inicialização automática (a mesma entrada que o app grava).

use std::{
    path::PathBuf,
    process::{Command, Stdio},
};

use sbd_core::{autostart, t};

/// Abre uma pasta no gerenciador de arquivos ou uma URL no navegador.
pub fn open(target: &str) -> Result<(), String> {
    #[cfg(windows)]
    let mut cmd = {
        let mut c = Command::new("explorer.exe");
        c.arg(target);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = Command::new("open");
        c.arg(target);
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = {
        let mut c = Command::new("xdg-open");
        c.arg(target);
        c
    };
    // O explorer.exe devolve código 1 mesmo quando dá certo: não esperar o resultado.
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    cmd.spawn().map(|_| ()).map_err(|e| t!("cli.err.open_failed", target = target, error = e))
}

/// O executável do app desktop, instalado ao lado do `sbdeath`.
pub fn gui_exe() -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?;
    let dir = me.parent()?;
    let names: &[&str] = if cfg!(windows) {
        &["SaveBeforeDeath.exe", "save-before-death.exe"]
    } else {
        &["SaveBeforeDeath", "save-before-death", "savebeforedeath"]
    };
    names.iter().map(|n| dir.join(n)).find(|p| p.is_file())
}

/// Abre o app desktop (se já estiver aberto, ele só vem para a frente).
pub fn launch_gui() -> Result<PathBuf, String> {
    let exe = gui_exe().ok_or_else(|| t!("cli.doctor.app_missing"))?;
    let mut cmd = Command::new(&exe);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Grupo próprio: fechar o terminal não fecha o app.
        cmd.process_group(0);
    }
    cmd.spawn().map_err(|e| t!("cli.err.open_failed", target = exe.display(), error = e))?;
    Ok(exe)
}

/// Inicialização automática do app (não do CLI): a mesma entrada que o app
/// grava em Configurações, apontando para o executável do app ao lado do sbdeath.
pub fn autostart_enabled() -> Result<bool, String> {
    let exe = gui_exe().ok_or_else(|| t!("cli.doctor.app_missing"))?;
    Ok(autostart::enabled(&exe))
}

pub fn set_autostart(on: bool) -> Result<(), String> {
    let exe = gui_exe().ok_or_else(|| t!("cli.err.autostart_no_app"))?;
    autostart::set(&exe, on)
}
