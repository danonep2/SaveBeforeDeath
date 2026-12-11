//! Coloca e tira a pasta do `sbdeath` do PATH do usuário no Windows.
//!
//! Chamado pelo instalador NSIS (`sbdeath __installer path-add|path-remove`).
//! Feito aqui, e não em NSIS puro, porque o NSIS corta textos em 1024
//! caracteres e um PATH longo seria truncado. O valor é lido cru do registro,
//! então entradas como `%USERPROFILE%\bin` continuam sem expandir.

/// Compara entradas do PATH: sem diferenciar maiúsculas, ignorando a barra final.
fn same_entry(a: &str, b: &str) -> bool {
    let norm = |s: &str| s.trim().trim_end_matches(['\\', '/']).to_lowercase();
    !a.trim().is_empty() && norm(a) == norm(b)
}

/// PATH com `dir` no final, ou `None` se ele já estiver lá.
pub fn path_with(current: &str, dir: &str) -> Option<String> {
    if current.split(';').any(|e| same_entry(e, dir)) {
        return None;
    }
    let base = current.trim_end_matches(';');
    Some(if base.trim().is_empty() { dir.to_string() } else { format!("{base};{dir}") })
}

/// PATH sem `dir`, ou `None` se ele não estiver lá. As outras entradas ficam como estão.
pub fn path_without(current: &str, dir: &str) -> Option<String> {
    let entries: Vec<&str> = current.split(';').collect();
    if !entries.iter().any(|e| same_entry(e, dir)) {
        return None;
    }
    Some(entries.into_iter().filter(|e| !same_entry(e, dir)).collect::<Vec<_>>().join(";"))
}

#[cfg(windows)]
mod imp {
    use windows_registry::{Type, CURRENT_USER};

    /// Lê o PATH do usuário sem expandir variáveis. Devolve o texto e se era REG_EXPAND_SZ.
    fn read(key: &windows_registry::Key) -> Result<(String, bool), String> {
        match key.get_type("Path") {
            Ok(ty) => {
                let v = key.get_string("Path").map_err(|e| sbd_core::t!("cli.err.path_read", error = e))?;
                Ok((v, ty == Type::ExpandString))
            }
            // Sem PATH de usuário ainda.
            Err(_) => Ok((String::new(), true)),
        }
    }

    fn write(key: &windows_registry::Key, value: &str, expand: bool) -> Result<(), String> {
        let r = if value.is_empty() {
            key.remove_value("Path")
        } else if expand {
            key.set_expand_string("Path", value)
        } else {
            key.set_string("Path", value)
        };
        r.map_err(|e| sbd_core::t!("cli.err.path_write", error = e))?;
        broadcast();
        Ok(())
    }

    /// Avisa o Explorer e os terminais novos que o ambiente mudou.
    fn broadcast() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
        };
        let env: Vec<u16> = "Environment\0".encode_utf16().collect();
        let mut result = 0usize;
        unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                0,
                env.as_ptr() as isize,
                SMTO_ABORTIFHUNG,
                5000,
                &mut result,
            );
        }
    }

    /// Devolve `true` se o PATH mudou.
    pub fn add(dir: &str) -> Result<bool, String> {
        let key = CURRENT_USER.create("Environment").map_err(|e| e.to_string())?;
        let (current, expand) = read(&key)?;
        match super::path_with(&current, dir) {
            Some(new) => write(&key, &new, expand).map(|_| true),
            None => Ok(false),
        }
    }

    pub fn remove(dir: &str) -> Result<bool, String> {
        let key = CURRENT_USER.create("Environment").map_err(|e| e.to_string())?;
        let (current, expand) = read(&key)?;
        match super::path_without(&current, dir) {
            Some(new) => write(&key, &new, expand).map(|_| true),
            None => Ok(false),
        }
    }
}

#[cfg(windows)]
pub use imp::{add, remove};

#[cfg(not(windows))]
pub fn add(_dir: &str) -> Result<bool, String> {
    Err(sbd_core::t!("cli.err.windows_only"))
}

#[cfg(not(windows))]
pub fn remove(_dir: &str) -> Result<bool, String> {
    Err(sbd_core::t!("cli.err.windows_only"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIR: &str = r"C:\Users\eu\AppData\Local\SaveBeforeDeath";

    #[test]
    fn adds_once() {
        assert_eq!(path_with("", DIR).unwrap(), DIR);
        assert_eq!(path_with(r"C:\a;%USERPROFILE%\bin", DIR).unwrap(), format!(r"C:\a;%USERPROFILE%\bin;{DIR}"));
        assert_eq!(path_with(r"C:\a;", DIR).unwrap(), format!(r"C:\a;{DIR}"));
        assert!(path_with(&format!(r"C:\a;{DIR}"), DIR).is_none());
        assert!(path_with(&format!(r"C:\a;{}\", DIR.to_uppercase()), DIR).is_none(), "maiúsculas e barra final");
    }

    #[test]
    fn removes_only_ours() {
        let p = format!(r"C:\a;{DIR};%USERPROFILE%\bin");
        assert_eq!(path_without(&p, DIR).unwrap(), r"C:\a;%USERPROFILE%\bin");
        assert_eq!(path_without(&format!(r"{DIR}\"), DIR).unwrap(), "");
        assert!(path_without(r"C:\a;C:\SaveBeforeDeathOutro", DIR).is_none());
    }

    #[test]
    fn roundtrip_keeps_original() {
        let original = r"C:\a;;%JAVA_HOME%\bin;D:\tools";
        let added = path_with(original, DIR).unwrap();
        assert_eq!(path_without(&added, DIR).unwrap(), original);
    }
}
