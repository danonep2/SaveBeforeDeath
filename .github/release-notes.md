## SaveBeforeDeath 1.0

First stable version. The interface was rewritten with [Native Shell](https://nsh.dev/): it is now a **native Windows** app, with no WebView2, running in **a single process** and using about **60 MB of memory** (before it was 7 processes and about 300 MB).

### Downloads

- **`SaveBeforeDeath-<version>-setup.exe`**: installer. Installs only for your user (no administrator prompt) in `%LOCALAPPDATA%\Programs\SaveBeforeDeath`.
- **`SaveBeforeDeath-<version>-portable.zip`**: portable version; unzip it and run `SaveBeforeDeath.exe`.
- **`SHA256SUMS.txt`**: checksums of the files.

The executable is not digitally signed yet, so Windows SmartScreen may warn you on first run ("More info" → "Run anyway").

### Coming from version 0.x (Tauri)

- Your registered repositories, history and settings are kept: v1 uses the same data folder (`%APPDATA%\com.savebeforedeath.desktop`).
- **Uninstall version 0.x** in Settings → Apps before or after installing v1; the two installers are different and 0.x is not removed automatically.
- If "Start with Windows" was on, open v1 and turn the option on again in Settings so it points to the new executable.

### Requirements

- Windows 10 (1809+) or 11, x64.
- [Git](https://git-scm.com/downloads) installed. Without it the app shows how to install it and stays locked until Git is found.
