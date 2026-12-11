//! SaveBeforeDeath — app desktop que mantém cópias locais de repositórios Git
//! sempre atualizadas. Roda 100% local: sem servidor, sem conta, sem nuvem.
//!
//! A interface usa o Native Shell (nsh): Rust puro desenhado com views nativas
//! (Win32/Direct2D), sem WebView nem QuickJS.

mod dialogs;
mod sync;
mod ui;
mod update;
mod views;

// O núcleo (banco, git, regras) é compartilhado com o CLI `sbdeath`.
use sbd_core::{i18n, remote, store, t};

use chrono::{DateTime, Utc};
use nsh_core::desktop::WindowAttributes;
use nsh_core::element::desktop::{MenuItem, WindowRef, current_window, quit, set_tray, tray, window as app_window};
use nsh_core::prelude::*;

use store::{Event, Repo, Status};

#[native_module("savebeforedeath/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Repos,
    Activity,
    Offline,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    All,
    Online,
    Offline,
    Error,
    Paused,
}

#[derive(Clone, PartialEq)]
pub enum FormMode {
    Add,
    Edit(String),
}

/// O git foi encontrado? Sem ele o app fica bloqueado (tela "Git não encontrado").
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum GitState {
    Checking,
    Found,
    Missing,
}

/// Dados de "Configurações".
#[derive(Clone, Default, PartialEq)]
pub struct Info {
    pub repos_dir: String,
    pub default_repos_dir: String,
    pub data_dir: String,
    pub close_to_tray: bool,
    pub autostart: bool,
    pub auto_update: bool,
    /// Idioma escolhido (`None` = o do sistema).
    pub language: Option<String>,
    pub git_version: String,
    /// A última verificação não achou o git.
    pub git_missing: bool,
}

/// Todo o estado da interface: signals são `Copy`, então o `Ui` também.
#[derive(Clone, Copy)]
pub struct Ui {
    pub repos: Signal<Vec<Repo>>,
    pub activity: Signal<Vec<Event>>,
    pub info: Signal<Info>,
    pub now: Signal<DateTime<Utc>>,
    pub view: Signal<Page>,
    pub query: Signal<String>,
    pub filter: Signal<Filter>,
    pub list_layout: Signal<bool>,
    pub drawer: Signal<Option<String>>,
    pub form: Signal<Option<FormMode>>,
    pub confirm: Signal<Option<String>>,
    pub toast: Signal<Option<(String, bool)>>,
    toast_seq: Signal<u64>,
    pub git: Signal<GitState>,
    /// A última verificação manual não achou o git (mostra a mensagem de erro).
    pub git_retry_failed: Signal<bool>,
    /// Versão nova disponível nas releases do GitHub.
    pub update: Signal<Option<update::Update>>,
    pub update_phase: Signal<update::Phase>,
    /// "Verificar agora" em andamento (Configurações).
    pub update_checking: Signal<bool>,
    /// Código do idioma em uso: a janela é refeita quando ele muda.
    pub lang: Signal<&'static str>,
}

impl Ui {
    pub fn repo(&self, id: &str) -> Option<Repo> {
        self.repos.with(|rs| rs.iter().find(|r| r.id == id).cloned())
    }

    /// Sem assinar o signal: para regiões (`dynamic`) que não devem ser
    /// recriadas a cada sincronização (o formulário perderia o que foi digitado).
    pub fn repo_untracked(&self, id: &str) -> Option<Repo> {
        self.repos.with_untracked(|rs| rs.iter().find(|r| r.id == id).cloned())
    }

    pub fn toast(&self, msg: impl Into<String>, error: bool) {
        let this = *self;
        this.toast.set(Some((msg.into(), error)));
        this.toast_seq.update(|n| *n += 1);
        let seq = this.toast_seq.get_untracked();
        // Sob a raiz: o timer não pode morrer com a região que pediu o toast.
        in_root(|| {
            set_timeout(std::time::Duration::from_secs(4), move || {
                if this.toast_seq.get_untracked() == seq {
                    this.toast.set(None);
                }
            });
        });
    }

    /// Troca o idioma (`None` = o do sistema): aplica já e grava no banco.
    pub fn set_language(&self, code: Option<&'static str>) {
        let lang = i18n::apply(code);
        self.info.update(|i| i.language = code.map(str::to_string));
        self.lang.set(lang.code);
        run_bg(sync::set_language(sync::shared(), code));
        self.toast(t!("toast.saved"), false);
    }

    /// Procura o git e atualiza o bloqueio. `manual`: o usuário clicou em "Verificar novamente".
    pub fn check_git(&self, manual: bool) {
        let ui = *self;
        if ui.git.get_untracked() == GitState::Checking
            && !manual
            && !ui.info.with_untracked(|i| i.git_version.is_empty() && !i.git_missing)
        {
            return;
        }
        ui.git.set(GitState::Checking);
        spawn_root(async move {
            let found = background(sync::check_git()).await.ok().flatten();
            match found {
                Some(v) => {
                    ui.info.update(|i| {
                        i.git_version = v;
                        i.git_missing = false;
                    });
                    ui.git.set(GitState::Found);
                    ui.git_retry_failed.set(false);
                    if manual {
                        ui.toast(t!("toast.git_found"), false);
                    }
                    // O agendador volta a rodar sozinho; sincroniza já o que venceu.
                    run_bg(sync::sync_all(sync::shared()));
                }
                None => {
                    ui.info.update(|i| {
                        i.git_version.clear();
                        i.git_missing = true;
                    });
                    ui.git.set(GitState::Missing);
                    ui.git_retry_failed.set(manual);
                }
            }
        });
    }

    /// Procura uma versão nova. `manual`: o usuário clicou em "Verificar agora"
    /// (mostra o resultado num toast; a verificação automática falha em silêncio).
    pub fn check_updates(&self, manual: bool) {
        let ui = *self;
        if !manual && !ui.info.with_untracked(|i| i.auto_update) {
            return;
        }
        if ui.update_checking.get_untracked() || ui.update_phase.get_untracked() != update::Phase::Idle {
            return;
        }
        ui.update_checking.set(true);
        spawn_root(async move {
            let result = background(update::check()).await.unwrap_or_else(|e| Err(e.to_string()));
            ui.update_checking.set(false);
            match result {
                Ok(Some(u)) => {
                    if manual {
                        ui.toast(t!("toast.update_available", version = u.version), false);
                    }
                    ui.update.set(Some(u));
                }
                Ok(None) => {
                    ui.update.set(None);
                    if manual {
                        ui.toast(t!("toast.up_to_date", version = update::CURRENT), false);
                    }
                }
                Err(e) => {
                    if manual {
                        ui.toast(e, true);
                    }
                }
            }
        });
    }

    /// "Atualizar": baixa e roda o instalador e encerra o app (ele reabre ao fim
    /// da instalação). Na versão portátil, abre a página da release.
    pub fn apply_update(&self) {
        let ui = *self;
        let Some(u) = ui.update.get_untracked() else { return };
        if ui.update_phase.get_untracked() != update::Phase::Idle {
            return;
        }
        if !update::is_installed() || u.setup_url.is_none() {
            open_release_page(ui, u.page);
            return;
        }
        ui.update_phase.set(update::Phase::Downloading);
        spawn_root(async move {
            match background(update::download(u)).await.unwrap_or_else(|e| Err(e.to_string())) {
                Ok(setup) => {
                    ui.update_phase.set(update::Phase::Installing);
                    match update::launch_installer(&setup) {
                        Ok(()) => quit(),
                        Err(e) => {
                            ui.update_phase.set(update::Phase::Idle);
                            ui.toast(e, true);
                        }
                    }
                }
                Err(e) => {
                    ui.update_phase.set(update::Phase::Idle);
                    ui.toast(e, true);
                }
            }
        });
    }

    /// Mostra o que foi lido do banco (o equivalente ao `refresh()` do app.js).
    fn reload(&self, snap: sync::Snapshot, st: &sync::AppState) {
        self.repos.set(snap.repos);
        self.activity.set(snap.activity);
        let mut info = self.info.get_untracked();
        info.repos_dir = snap.repos_dir;
        info.default_repos_dir = st.default_repos_dir.display().to_string();
        info.data_dir = st.data_dir.display().to_string();
        info.close_to_tray = snap.settings.close_to_tray;
        info.auto_update = snap.settings.auto_update;
        // O idioma pode ter sido trocado pelo CLI (`sbdeath lang`).
        let lang = i18n::apply(snap.settings.language.as_deref());
        info.language = snap.settings.language;
        self.info.set(info);
        if self.lang.get_untracked() != lang.code {
            self.lang.set(lang.code);
        }
    }
}

/// Roda `f` sob o dono da raiz do app. No nsh uma task (`spawn`) ou timer
/// termina junto com o dono atual: uma ação que fecha o próprio diálogo
/// (`ui.confirm.set(None)`) cancelaria a task que ela acabou de criar.
pub fn in_root<R>(f: impl FnOnce() -> R) -> R {
    match ROOT.with(|r| r.borrow().clone()) {
        Some(owner) if owner.is_live() => owner.run(f),
        _ => f(),
    }
}

/// `spawn` sob a raiz (veja [`in_root`]).
pub fn spawn_root(fut: impl std::future::Future<Output = ()> + 'static) {
    in_root(|| {
        spawn(fut);
    });
}

/// Roda um future `Send` nas threads do tokio a partir de qualquer handler.
pub fn run_bg(fut: impl std::future::Future<Output = ()> + Send + 'static) {
    spawn_root(async move {
        let _ = background(fut).await;
    });
}

/// Roda um comando do backend e mostra o erro (ou `ok`) num toast.
pub fn command<T: Send + 'static>(
    ui: Ui,
    fut: impl std::future::Future<Output = Result<T, String>> + Send + 'static,
    ok: Option<String>,
    after: impl FnOnce(T) + 'static,
) {
    spawn_root(async move {
        match background(fut).await {
            Ok(Ok(v)) => {
                if let Some(msg) = ok {
                    ui.toast(msg, false);
                }
                after(v);
            }
            Ok(Err(e)) => ui.toast(e, true),
            Err(e) => ui.toast(e.to_string(), true),
        }
    });
}

thread_local! {
    /// A janela "main". `main_window()` é o host oculto do app (não a janela),
    /// então guardamos o `current_window()` capturado ao renderizar o conteúdo.
    static MAIN: std::cell::RefCell<Option<WindowRef>> = const { std::cell::RefCell::new(None) };
    /// A janela existe? (`--minimized` começa sem ela.)
    static OPEN: std::cell::Cell<Option<Signal<bool>>> = const { std::cell::Cell::new(None) };
    /// O dono da raiz (o componente `App`), para tasks que sobrevivem aos diálogos.
    static ROOT: std::cell::RefCell<Option<Owner>> = const { std::cell::RefCell::new(None) };
}

fn with_main(f: impl FnOnce(&WindowRef)) {
    MAIN.with(|m| {
        if let Some(w) = m.borrow().as_ref() {
            f(w)
        }
    });
}

fn show_main() {
    if let Some(open) = OPEN.with(|o| o.get()) {
        if !open.get_untracked() {
            open.set(true);
            return;
        }
    }
    with_main(|w| {
        w.show();
        w.restore();
        w.focus();
    });
}

fn open_release_page(ui: Ui, url: String) {
    spawn_root(async move {
        if !open_url(url.clone()).await {
            ui.toast(t!("toast.download_at", url = url), false);
        }
    });
}

fn tooltip(repos: &[Repo]) -> String {
    let total = repos.len();
    let offline = repos.iter().filter(|r| r.remote_online == Some(false)).count();
    let errors = repos.iter().filter(|r| r.status == Status::Error).count();
    let syncing = repos.iter().filter(|r| r.status == Status::Syncing).count();
    let mut tip = format!("SaveBeforeDeath — {}", t!("tray.repos", count = total));
    if syncing > 0 {
        tip.push_str(&format!("\n{}", t!("sidebar.syncing", count = syncing)));
    }
    if offline > 0 {
        tip.push_str(&format!("\n{}", t!("tray.offline", count = offline)));
    }
    if errors > 0 {
        tip.push_str(&format!("\n{}", t!("tray.errors", count = errors)));
    }
    tip
}

/// Raiz do app: janela principal + bandeja + agendador.
#[component]
pub fn App() -> impl IntoElement {
    ROOT.with(|r| *r.borrow_mut() = Some(Owner::current()));
    let st = sync::shared();
    let ui = Ui {
        repos: signal(Vec::new()),
        activity: signal(Vec::new()),
        info: signal(Info::default()),
        now: signal(Utc::now()),
        view: signal(Page::Repos),
        query: signal(String::new()),
        filter: signal(Filter::All),
        list_layout: signal(false),
        drawer: signal(None),
        form: signal(None),
        confirm: signal(None),
        toast: signal(None),
        toast_seq: signal(0),
        git: signal(GitState::Checking),
        git_retry_failed: signal(false),
        update: signal(None),
        update_phase: signal(update::Phase::Idle),
        update_checking: signal(false),
        lang: signal(i18n::current().code),
    };
    if let Some(snap) = st.snapshot_now() {
        ui.reload(snap, &st);
    }
    if let Some(e) = st.startup_error.clone() {
        ui.toast(e, true);
    }

    // Iniciado junto com o sistema (autostart) → fica só na bandeja.
    let open = signal(!std::env::args().any(|a| a == sync::MINIMIZED_ARG));
    OPEN.with(|o| o.set(Some(open)));

    // Agendador em segundo plano (threads do tokio) e o aviso de mudanças
    // feitas por outro processo (o CLI `sbdeath`) no mesmo banco.
    run_bg(sync::scheduler(st.clone()));
    run_bg(sync::watch_external_changes(st.clone()));

    // "state-changed": relê o banco sempre que o backend avisa. A leitura roda
    // nas threads do tokio; a interface só recebe o resultado.
    {
        let st = st.clone();
        spawn(async move {
            let mut rx = st.subscribe();
            while rx.changed().await.is_ok() {
                let s = st.clone();
                match background(async move { s.snapshot().await }).await {
                    Ok(Ok(snap)) => ui.reload(snap, &st),
                    Ok(Err(e)) => log::error!("{e}"),
                    Err(e) => log::error!("{e}"),
                }
            }
        });
    }
    // Git instalado? E o estado do autostart (lidos fora da thread da UI).
    ui.check_git(false);
    spawn(async move {
        let a = blocking(sync::autostart_enabled).await.unwrap_or(false);
        ui.info.update(|i| i.autostart = a);
    });
    // Atualizações: agora e a cada 30 min (respeita "Verificar automaticamente").
    ui.check_updates(false);
    set_interval(update::CHECK_EVERY, move || ui.check_updates(false));

    // Atualiza os "há N min".
    set_interval(std::time::Duration::from_secs(15), move || ui.now.set(Utc::now()));

    // Bandeja: o tooltip segue os repositórios.
    effect(move || {
        let st = sync::shared();
        let _ = ui.lang.get(); // refaz o menu ao trocar de idioma
        let mut menu = vec![
            MenuItem::new(t!("tray.open")).on_select(show_main),
            MenuItem::new(t!("tray.sync_all")).on_select(move || run_bg(sync::sync_all(st.clone()))),
        ];
        if let Some(u) = ui.update.get() {
            menu.push(MenuItem::separator());
            menu.push(MenuItem::new(t!("update.update_to", version = u.version)).on_select(move || ui.apply_update()));
        }
        menu.push(MenuItem::separator());
        menu.push(MenuItem::new(t!("tray.quit")).on_select(quit));
        set_tray(
            tray()
                .tooltip(ui.repos.with(|r| tooltip(r)))
                .menu(menu)
                .on_click(|_| show_main()),
        );
    });

    app_window()
        .id("main")
        .title("SaveBeforeDeath")
        .default_size(size(px(1280.0), px(820.0)))
        .open(open)
        .attributes({
            let mut a = WindowAttributes::default();
            a.close_on_press = Some(false);
            a.min_size = Some(Some(size(px(860.0), px(560.0))));
            a
        })
        // Fechar a janela: esconde (continua na bandeja) ou encerra, conforme a configuração.
        .on_close_press(move |_| {
            if ui.info.get_untracked().close_to_tray {
                with_main(|w| w.hide());
            } else {
                quit();
            }
        })
        .content(move || {
            let w = current_window();
            // Ao voltar do instalador do Git, verifica de novo automaticamente.
            w.on_focus_change(move |focused| {
                if focused && ui.git.get_untracked() == GitState::Missing {
                    ui.check_git(false);
                }
            });
            MAIN.with(|m| *m.borrow_mut() = Some(w));
            // Trocar o idioma refaz a janela inteira (o estado fica nos signals do `Ui`).
            view().flex_1().child(dynamic(move || {
                let _ = ui.lang.get();
                views::shell(ui).into_element()
            }))
        })
}
