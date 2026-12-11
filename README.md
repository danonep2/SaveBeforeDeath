# SaveBeforeDeath

![SaveBeforeDeath: local copies of your Git repositories, always up to date](assets/banner.png)

Desktop app for Windows and Linux that keeps **local copies of Git repositories always up to date**.
You register the origins and the app runs `fetch`/`pull` periodically in the background. If a repository
disappears from the remote, your local copy stays safe and it shows up as **Offline**.

Runs 100% locally: no server, no account, no cloud. The only outside traffic is `git fetch` itself
(and, when you register a GitHub/GitLab origin, a public query to the platform's API).

The interface is native (Win32 on Windows, GTK 4 on Linux), built with [Native Shell (nsh)](https://nsh.dev/)
in Rust: no WebView, a single process and about 60 MB of memory.

## Features

- Register many origins (HTTPS, SSH or a local path), each with its own branch, folder and interval; when you paste
  the URL the app inspects the origin (platform, description, visibility, stars, branches)
- Automatic sync: `git fetch` → `git merge --ff-only` (never overwrites local changes)
- Status per repository: **Online**, **Offline** (fetch failed: remote removed, no access or no network) and **Error** (the remote answered, but the merge failed)
- Cards in the style of the Vercel dashboard, with the platform icon (GitHub, GitLab, Git, local folder), last commit,
  branch, date of the last commit and last sync; search, filters and grid or list layout
- Details panel, pause/resume, edit and remove (optionally deleting the local copy)
- Activity history (clones, new commits, errors, repositories that went offline)
- System tray icon: closing the window keeps the sync running
- Option to start with the system (minimized to the tray)
- Single instance
- Interface and CLI in English and Portuguese (Settings → Language, or `sbdeath lang`); on automatic it follows the
  system language (see [Languages](#languages))
- Automatic updates: every 30 min the app checks the GitHub releases and shows an **Update available** bar with an
  **Update** button (see [Updates](#updates))
- Lock screen with instructions when Git is not installed
- `sbdeath` CLI with the same actions as the interface, on the same database (see [`sbdeath` CLI](#sbdeath-cli)); works
  with the app open or closed

## `sbdeath` CLI

`sbdeath` does from the terminal everything the interface does. Both use the same database, so the CLI can run
while the app is open: the window refreshes by itself within 2 seconds.

| Command | What it does |
| --- | --- |
| `sbdeath list [--status online\|offline\|error\|paused\|syncing\|pending] [-q text]` | Lists the repositories (alias `ls`) |
| `sbdeath offline` | Lists the repositories whose remote is unreachable |
| `sbdeath show <repo>` | Details and recent activity of a repository |
| `sbdeath inspect <url>` | Inspects the origin: platform, branches, description |
| `sbdeath add <url> [--name] [--description] [-b branch] [--path] [-i 30m\|2h\|1d] [--no-sync]` | Registers it and runs the first clone |
| `sbdeath edit <repo> [--name] [--description] [--url] [-b branch] [-i interval]` | Changes a repository (`--branch=` goes back to the default branch) |
| `sbdeath pause <repo>` / `sbdeath resume <repo>` | Pauses or resumes the automatic sync |
| `sbdeath sync <repo>...` / `sbdeath sync --all` | Syncs now, in parallel |
| `sbdeath remove <repo> [--delete-files] [-y]` | Removes it (and the folder, if asked); alias `rm` |
| `sbdeath open <repo>` / `--repos` / `--data` | Opens the folder in the file manager |
| `sbdeath path <repo>` | Prints the folder path |
| `sbdeath activity [-r repo] [-k pull\|clone\|error\|offline\|added\|removed] [-n 20]` | Activity history |
| `sbdeath config` / `config set <key> <value>` / `config reset <key>` | Keys: `repos-dir`, `close-to-tray`, `autostart`, `auto-update` |
| `sbdeath doctor [--download]` | Checks git, folders and database; `--download` opens the Git download page |
| `sbdeath gui` | Opens the app (or brings its window to the front) |
| `sbdeath lang` / `sbdeath lang <en\|ptbr\|auto>` | Shows or changes the language of the app and the CLI |

- `<repo>` accepts the name, part of the name, the folder name, the id or the beginning of the id.
- `--json` on any command prints output for scripts; `--data-dir` changes the data folder.
- Exit codes: `0` ok, `1` error, `2` wrong usage, `3` git not found, `4` some sync failed.

**Where `sbdeath` comes from:**

- **Windows, installer:** it sits in the app folder (`%LOCALAPPDATA%\Programs\SaveBeforeDeath`), which the installer
  adds to the user `PATH` and removes on uninstall. Open a new terminal and run `sbdeath doctor`.
- **Windows, portable `.zip`:** `sbdeath.exe` is in the folder, next to the app; the `PATH` is up to you.
- **Linux, `.tar.gz`:** `sbdeath` is in the folder, next to the app. To use it from anywhere:
  `ln -s "$PWD/sbdeath" ~/.local/bin/sbdeath`. The AppImage ships only the app.

`sbdeath gui` and `sbdeath config set autostart` look for the app in the same folder as `sbdeath`.

## Requirements

- **Windows** 10 (1809+) or 11, x64
- **Linux** x86_64 with glibc 2.39+ and GTK 4.14+: Ubuntu 24.04+, Debian 13+, Fedora 40+ or equivalent
  (the nsh runtime does not run on older distros, such as Ubuntu 22.04)
- [Git](https://git-scm.com/) installed (on Linux: `sudo apt install git`, `sudo dnf install git`…)
- For private repositories, credentials must already be set up in Git (Git Credential Manager, SSH key
  or another credential helper). The app never asks for a password.

### Linux

- **Packages:** `SaveBeforeDeath-<version>-x86_64.AppImage` (runs without installing: `chmod +x` and open it) and
  `SaveBeforeDeath-<version>-linux-x86_64.tar.gz` (folder with the executable, the `.desktop` file and the AppStream metainfo).
  GTK 4 and WebKitGTK 6.0 are not bundled: they must be installed on the system (the nsh runtime
  uses both). On Ubuntu/Debian: `sudo apt install libgtk-4-1 libwebkitgtk-6.0-4`; on Fedora: `sudo dnf install gtk4 webkitgtk6.0`.
  Without FUSE, run the AppImage with `APPIMAGE_EXTRACT_AND_RUN=1`.
- **Tray:** the icon uses StatusNotifierItem. KDE, XFCE, Cinnamon and Ubuntu show it by default; plain GNOME
  (e.g. Fedora) needs the *AppIndicator and KStatusNotifierItem Support* extension. Without it, closing the window
  keeps the app running: open it again from the applications menu to bring the window back, or turn off
  **Keep running in the tray when closed** in Settings.
- **Credentials:** there is usually no Git Credential Manager. For private repositories, use an SSH key
  (with `ssh-agent`) or set up a credential helper (`libsecret`, `store`…).
- **Start with the system** creates `~/.config/autostart/SaveBeforeDeath.desktop` (in an AppImage, it points to the
  `.AppImage` itself).

## Development

Prerequisites: [Rust](https://rustup.rs/) and [nsh](https://nsh.dev/docs/installation) 0.7.2.

On **Windows**, also the MSVC toolchain and the Visual Studio Build Tools (C++):

```powershell
$env:NSH_VERSION = 'v0.7.2'; irm https://nsh.dev/install.ps1 | iex
```

On **Linux** (Ubuntu 24.04+/Debian), the GTK 4 development files and clang:

```bash
sudo apt install build-essential libgtk-4-dev libwebkitgtk-6.0-dev clang
curl -fsSL https://nsh.dev/install.sh | NSH_VERSION=v0.7.2 sh
```

**Testing on Linux from Windows:** use WSL2 with WSLg and Ubuntu 24.04, with the dependencies above and Rust
installed inside WSL, and run `cargo run --release` in the project folder: the window opens on Windows. Use
`CARGO_TARGET_DIR=~/sbd-target` to build outside `/mnt/c` (much faster, and it does not mix with the Windows
`target`). Tray and autostart are not representative in WSL: test those in a VM.

Run:

```powershell
cargo run --release
```

Run the CLI:

```powershell
cargo run -p sbdeath -- list
```

Tests (Rust tests of the app, the core and the CLI, and the headless interface test in `App.test.tsx`):

```powershell
cargo test --workspace
nsh test
```

`App.test.tsx` looks for Portuguese texts: run `nsh test` with the app in Portuguese (`SBD_LANG=ptbr`).

Build the Windows installer and portable version (requires [Inno Setup 6](https://jrsoftware.org/isdl.php)):

```powershell
./.github/scripts/package.ps1 -Version 1.0.0
```

Build the Linux AppImage and `.tar.gz` (requires
[appimagetool](https://github.com/AppImage/appimagetool/releases) on the `PATH` or in `NSH_APPIMAGETOOL`):

```bash
./.github/scripts/package-linux.sh 1.0.0
```

The files go to `dist/`. Each system builds only its own packages.

### Data

Everything lives in a SQLite database, `savebeforedeath.db`, in the data folder (`SBD_DATA_DIR`). It uses WAL mode, so
the app and `sbdeath` can read and write at the same time:

- each change is a transaction that touches only the rows it needs, so nothing is overwritten;
- the sync of a repository is reserved in the database and renewed while git runs; if the process dies,
  the reservation expires within 2 minutes;
- every 2 seconds the app checks whether another process wrote something and refreshes the window.

On first launch, the `repos.json`, `activity.json` and `settings.json` files of earlier versions are imported and
renamed to `.json.bak`. A file that cannot be read is left as it is.

### Languages

Texts live in JSON catalogs, one per language, in `crates/sbd-core/locales/` (`ptbr.json`, `en.json`), used by both
the app and the CLI. In the code, `t!("settings.title")` looks the key up in the current language; `{name}` is a placeholder
(`t!("confirm.body", name = r.name)`) and an object `{"one": …, "other": …}` is a plural picked by the `count` argument.
`ptbr` is the reference catalog: a key missing in another language falls back to it.
The chosen language is stored in the database (the `language` setting): changing it in the app or with `sbdeath lang` applies to both.
CLI command and option names are not translated, only the messages and the help.

**To add a language:**

1. Copy `crates/sbd-core/locales/ptbr.json` to `<code>.json` (e.g. `es.json`) and translate the values, keeping the
   keys and the placeholders.
2. Add an entry to `LANGUAGES` (`crates/sbd-core/src/i18n.rs`): code, ISO language (to match the system
   language), name in the language itself, plural rule and date format.
3. Run `cargo test`: the tests report keys that are missing, extra or with placeholders different from `ptbr`.

The selector in Settings and `sbdeath lang` start offering the new language on their own.

### Environment variables (optional, useful for tests)

| Variable         | Default on Windows                       | Default on Linux                                   |
| ---------------- | ---------------------------------------- | -------------------------------------------------- |
| `SBD_DATA_DIR`   | `%APPDATA%\com.savebeforedeath.desktop`  | `~/.local/share/com.savebeforedeath.desktop`       |
| `SBD_REPOS_DIR`  | `Documents\SaveBeforeDeath`              | `<XDG Documents folder>/SaveBeforeDeath` (without it, `~/SaveBeforeDeath`) |
| `SBD_LANG`       | the one chosen in Settings / `sbdeath lang` | same (forces `en` or `ptbr`, over the saved choice) |

## CI and releases

- **CI** ([`ci.yml`](.github/workflows/ci.yml)): on every PR and push to `main`, runs the tests and builds the
  Windows and Linux (Ubuntu 24.04) packages, available as artifacts of the run.
- **Release** ([`release.yml`](.github/workflows/release.yml)): **manual only**.
  1. On GitHub, open **Actions → Release → Run workflow**
  2. Pick the branch (usually `main`) and fill in:
     - **Version**: `1.0.0` (without the `v`). For a pre-release use a numeric suffix, e.g. `1.1.0-1`
     - **Draft**: checked by default. The release stays a draft for you to review and publish
     - **Pre-release**: marks the release as a pre-release
  3. The workflow validates the version and, in parallel on Windows and Linux, updates `nsh.json`, `Cargo.toml` and
     `Cargo.lock`, runs the tests and builds `SaveBeforeDeath-<version>-setup.exe`, `SaveBeforeDeath-<version>-portable.zip`,
     `SaveBeforeDeath-<version>-x86_64.AppImage` and `SaveBeforeDeath-<version>-linux-x86_64.tar.gz`. Then it gathers everything
     with a `SHA256SUMS.txt` and, **only if both builds succeed**, commits `chore(release): vX.Y.Z`, creates the tag and the release. The text of
     [`.github/release-notes.md`](.github/release-notes.md) goes at the top of the notes; edit it before each release.

### Updates

The app queries `https://api.github.com/repos/danonep2/SabeBeforeDeath/releases/latest` on launch and every 30 min
(it can be turned off in **Settings → Check for updates automatically**). That endpoint ignores drafts and
pre-releases, so **a version only reaches users once the release is published** and not marked as a pre-release.

When you click **Update**, the app downloads `SaveBeforeDeath-<version>-setup.exe`, checks its hash against the release's
`SHA256SUMS.txt`, runs the installer silently and closes. The app reopens by itself when the installation ends. In the Windows
portable version, on Linux (AppImage and `.tar.gz`) and with `cargo run`, the notice shows the same way, but the button only opens the release page. For this to work:

- the repository must be public (the query is anonymous: 60 requests/hour per IP);
- the asset names (`*-setup.exe` and `SHA256SUMS.txt`) must not change;
- versions are compared by semver: `1.1.0-1` comes before `1.1.0`. The repository and the interval live in [`src/update.rs`](src/update.rs).

To change the version locally without publishing:

```powershell
./.github/scripts/set-version.ps1 -Version 1.0.0
```

## Structure

```
nsh.json           App metadata for nsh (id, version, single instance)
assets/icon.png    App icon (1024×1024)
assets/banner.png  README banner (2560×1280)
src/               The app (nsh interface)
  main.rs          `cargo run`: opens the app straight on the native backend (Win32 or GTK 4)
  lib.rs           Interface root: state, window and tray
  views.rs         Screens: repositories, activity, offline and settings
  dialogs.rs       Details, form, removal and the no-Git lock screen
  ui.rs            Components, icons and formatting
  sync.rs          Scheduler, notices to the interface and interface commands
  update.rs        Automatic updates from the GitHub releases
crates/sbd-core/   Core without interface, used by the app and the CLI
  db.rs            SQLite database: tables, migrations, import of the old JSON files, sync reservation
  service.rs       Rules: register, edit, remove, configure and sync
  git.rs           Running git (fetch, merge, clone)
  remote.rs        Inspecting the origin before registering it
  store.rs         Models (repository, event, settings)
  paths.rs         Data and repositories folders
  autostart.rs     Start with the system (registry on Windows, .desktop on Linux)
  i18n.rs          Languages: catalogs, `t!`, plurals, system language
  locales/         Text catalogs (ptbr.json, en.json)
crates/sbdeath/    `sbdeath` CLI
.github/scripts/sbdeath.iss  Installer section that adds sbdeath to the PATH
App.test.tsx       Headless interface test (`nsh test`)
```
