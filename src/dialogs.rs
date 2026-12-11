//! Camadas sobre a janela: painel de detalhes, formulário e confirmação de remoção.

use std::time::Duration;

use nsh_base::theme;
use nsh_core::element::FontWeight;
use nsh_core::file_dialog::OpenDialog;
use nsh_core::element::{open_url, pick_paths, set_clipboard};
use nsh_core::prelude::*;

use crate::remote::RemoteInfo;
use crate::store::Repo;
use crate::sync::{self, RepoInput};
use crate::ui::{self, Kind, button, health, kv, label, panel, small, tag, text_field};
use crate::views::{open_repo_folder, sync_now};
use crate::{FormMode, Ui, command};
use sbd_core::t;

/// Fundo escurecido que fecha a camada ao ser clicado.
fn scrim(on_press: impl Fn() + 'static) -> impl IntoElement {
    view().absolute().inset(px(0.0)).bg(rgba(0x0000_0099)).on_press(on_press)
}

// ───────────────────────── Detalhes (drawer) ─────────────────────────

pub fn drawer(ui: Ui) -> impl IntoElement {
    dynamic(move || {
        let id = ui.drawer.get()?;
        // O repositório pode ter sido removido.
        ui.repo_untracked(&id)?;
        Some(
            view()
                .absolute()
                .inset(px(0.0))
                .z_index(10)
                .child(scrim(move || ui.drawer.set(None)))
                .child(
                    view()
                        .absolute()
                        .top(px(0.0))
                        .right(px(0.0))
                        .bottom(px(0.0))
                        .w(px(460.0))
                        .border_l_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().background)
                        .child(scroll().flex_1().child(drawer_body(ui, id))),
                ),
        )
    })
}

fn drawer_body(ui: Ui, id: String) -> impl IntoElement {
    let id2 = id.clone();
    let r = move || ui.repo(&id2).unwrap_or_else(|| Repo::new(String::new(), String::new(), None, String::new(), 15));
    let r = std::rc::Rc::new(r);
    let section = |title: String| {
        view()
            .px_5()
            .py_4()
            .gap(px(2.0))
            .border_b_1()
            .border_color(move || theme().border)
            .child(text(title).text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(ui::muted()).mb_2())
    };
    macro_rules! rv {
        ($f:expr) => {{
            let r = r.clone();
            move || {
                let _ = ui.now.get();
                let rr = r();
                ($f)(&rr)
            }
        }};
    }
    let events = {
        let id = id.clone();
        move || ui.activity.with(|a| a.iter().filter(|e| e.repo_id == id).take(15).cloned().collect::<Vec<_>>())
    };
    let idc = id.clone();
    let idp = id.clone();
    let ide = id.clone();
    let idd = id.clone();
    let id_path = id.clone();

    view()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_3()
                .px_5()
                .py_4()
                .border_b_1()
                .border_color(move || theme().border)
                .child(ui::provider_badge(rv!(|r: &Repo| ui::source(&r.url).0), 36.0))
                .child(
                    view()
                        .flex_1()
                        .child(text(rv!(|r: &Repo| r.name.clone())).text_size(px(17.0)).font_weight(FontWeight::SEMIBOLD))
                        .child(small(rv!(|r: &Repo| {
                            let (_, provider, label) = ui::source(&r.url);
                            format!("{provider} · {label}")
                        }))),
                )
                .child(button("✕", Kind::Default, move || ui.drawer.set(None))),
        )
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .gap_2()
                .px_5()
                .py_4()
                .border_b_1()
                .border_color(move || theme().border)
                .child(button(t!("drawer.sync_now"), Kind::Primary, move || sync_now(ui, idc.clone())))
                .child(button(rv!(|r: &Repo| if r.paused { t!("drawer.resume") } else { t!("drawer.pause") }), Kind::Default, move || {
                    let paused = ui.repo(&idp).is_some_and(|r| r.paused);
                    command(ui, sync::set_paused(sync::shared(), idp.clone(), !paused), None, move |_| {
                        ui.toast(if paused { t!("toast.resumed") } else { t!("toast.paused") }, false)
                    });
                }))
                .child(button(t!("drawer.open_folder"), Kind::Default, {
                    let r = r.clone();
                    move || open_repo_folder(ui, r().path)
                }))
                .child(button(t!("drawer.edit"), Kind::Default, move || ui.form.set(Some(FormMode::Edit(ide.clone())))))
                .child(button(t!("action.remove"), Kind::Default, move || ui.confirm.set(Some(idd.clone())))),
        )
        .child(
            section(t!("drawer.section_status"))
                .child(kv(t!("drawer.health"), {
                    let r = r.clone();
                    view().flex_row().child(ui::pill(
                        { let r = r.clone(); move || ui::health_label(health(&r())) },
                        move || ui::health_color(health(&r())),
                    ))
                }))
                .child(kv(t!("drawer.remote"), label(rv!(|r: &Repo| match r.remote_online {
                    Some(true) => t!("drawer.remote_ok"),
                    Some(false) => t!("drawer.remote_down", time = ui::time_ago(r.offline_since, ui.now.get_untracked())),
                    None => t!("drawer.remote_unknown"),
                }))))
                .child(kv(t!("drawer.last_contact"), label(rv!(|r: &Repo| ui::fmt_date(r.last_seen_online)))))
                .child(kv(t!("drawer.last_sync"), label(rv!(|r: &Repo| ui::fmt_date(r.last_sync)))))
                .child(kv(t!("drawer.next"), label(rv!(|r: &Repo| {
                    let now = ui.now.get_untracked();
                    let when = match ui::next_run(r) {
                        None => t!("health.paused"),
                        Some(t) if t <= now => t!("time.now"),
                        Some(t) => ui::time_ago(Some(t), now),
                    };
                    format!("{when} · {}", ui::fmt_interval(r.interval_minutes))
                }))))
                .child(kv(t!("overview.pulled"), label(rv!(|r: &Repo| r.total_pulled.to_string()))))
                .child(when(rv!(|r: &Repo| r.last_error.is_some()), {
                    let r = r.clone();
                    move || {
                        let r = r.clone();
                        view()
                            .mt_2()
                            .p_3()
                            .rounded(px(6.0))
                            .bg(move || theme().muted)
                            .child(text(move || r().last_error.unwrap_or_default()).text_size(px(12.0)).font_family("Consolas"))
                    }
                })),
        )
        .child(
            section(t!("drawer.section_repo"))
                .child(when(rv!(|r: &Repo| r.description.is_some()), {
                    let r = r.clone();
                    move || {
                        let r = r.clone();
                        kv(t!("drawer.description"), label(move || r().description.unwrap_or_default()))
                    }
                }))
                .child(kv(t!("drawer.origin"), label(rv!(|r: &Repo| r.url.clone())).font_family("Consolas")))
                .child(kv(t!("drawer.branch"), label(rv!(|r: &Repo| r.current_branch.clone().or(r.branch.clone()).unwrap_or_else(|| t!("common.remote_default"))))))
                .child(kv(
                    t!("drawer.local_folder"),
                    view()
                        .gap_1()
                        .child(label(rv!(|r: &Repo| r.path.clone())).font_family("Consolas"))
                        .child(view().flex_row().child(button(t!("drawer.copy"), Kind::Default, move || {
                            if let Some(r) = ui.repo(&id_path) {
                                crate::spawn_root(async move {
                                    let _ = set_clipboard(r.path).await;
                                    ui.toast(t!("toast.path_copied"), false);
                                });
                            }
                        }))),
                ))
                .child(when(rv!(|r: &Repo| r.last_commit.is_some()), {
                    let r = r.clone();
                    move || {
                        let (r1, r2, r3) = (r.clone(), r.clone(), r.clone());
                        view()
                            .child(kv(t!("drawer.last_commit"), label(move || r1().last_commit.map(|c| c.message).unwrap_or_default())))
                            .child(kv(t!("drawer.author"), label(move || {
                                let now = ui.now.get();
                                r2().last_commit
                                    .map(|c| format!("{} · {}", c.author, ui::time_ago(ui::parse_date(&c.date), now)))
                                    .unwrap_or_default()
                            })))
                            .child(kv(t!("drawer.hash"), label(move || r3().last_commit.map(|c| c.short_hash).unwrap_or_default()).font_family("Consolas")))
                    }
                }))
                .child(kv(t!("drawer.added"), label(rv!(|r: &Repo| ui::fmt_date(Some(r.created_at)))))),
        )
        .child(
            view()
                .py_4()
                .child(text(t!("drawer.section_activity")).text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(ui::muted()).px_5().mb_2())
                .child(
                    when({ let e = events.clone(); move || e().is_empty() }, || ui::empty(t!("drawer.no_activity")))
                        .otherwise(move || each(events.clone(), |e| e.id.clone(), move |e, _| ui::feed_item(ui, e))),
                ),
        )
}

// ───────────────────────── Formulário (adicionar / editar) ─────────────────────────

const INTERVALS: [(u64, &str); 6] = [(5, "5 min"), (15, "15 min"), (30, "30 min"), (60, "1 h"), (360, "6 h"), (1440, "24 h")];

#[derive(Clone, PartialEq)]
enum Lookup {
    Idle,
    Loading,
    Done(Box<RemoteInfo>, Option<String>),
    Failed(String),
}

pub fn form(ui: Ui) -> impl IntoElement {
    dynamic(move || {
        let mode = ui.form.get()?;
        let editing = match &mode {
            FormMode::Edit(id) => Some(ui.repo_untracked(id)?),
            FormMode::Add => None,
        };
        Some(form_dialog(ui, mode, editing))
    })
}

fn form_dialog(ui: Ui, mode: FormMode, editing: Option<Repo>) -> impl IntoElement {
    let is_edit = editing.is_some();
    let e = editing.clone();
    let url = signal(e.as_ref().map(|r| r.url.clone()).unwrap_or_default());
    let name = signal(e.as_ref().map(|r| r.name.clone()).unwrap_or_default());
    let name_touched = signal(is_edit);
    let description = signal(e.as_ref().and_then(|r| r.description.clone()));
    let branch = signal(e.as_ref().and_then(|r| r.branch.clone()).unwrap_or_default());
    let path = signal(e.as_ref().map(|r| r.path.clone()).unwrap_or_default());
    let interval = signal(e.as_ref().map(|r| r.interval_minutes).unwrap_or(15));
    let lookup = signal(Lookup::Idle);
    let seq = signal(0u64);
    let error = signal(Option::<String>::None);
    let busy = signal(false);
    let last_url = signal(String::new());

    // Consulta a origin (com o mesmo "debounce" de 600 ms do app.js).
    let inspect = move |value: String, delay: Duration, keep_branch: bool| {
        let value = value.trim().to_string();
        if value == last_url.get_untracked() {
            return;
        }
        seq.update(|n| *n += 1);
        let my = seq.get_untracked();
        if value.len() < 4 || value.contains(char::is_whitespace) {
            last_url.set(String::new());
            lookup.set(Lookup::Idle);
            return;
        }
        set_timeout(delay, move || {
            if seq.get_untracked() != my {
                return;
            }
            last_url.set(value.clone());
            lookup.set(Lookup::Loading);
            spawn(async move {
                let res = background(sync::inspect_remote(sync::shared(), value)).await;
                if seq.get_untracked() != my {
                    return; // chegou uma resposta mais nova
                }
                match res {
                    Ok(Ok((info, registered))) => {
                        if !name_touched.get_untracked() && !info.name.is_empty() {
                            name.set(info.name.clone());
                        }
                        if !is_edit {
                            description.set(info.description.clone());
                        }
                        if !keep_branch && branch.get_untracked().is_empty() {
                            if let Some(d) = &info.default_branch {
                                branch.set(d.clone());
                            }
                        }
                        lookup.set(Lookup::Done(Box::new(info), registered));
                    }
                    Ok(Err(e)) => lookup.set(Lookup::Failed(e)),
                    Err(e) => lookup.set(Lookup::Failed(e.to_string())),
                }
            });
        });
    };
    if let Some(r) = &editing {
        inspect(r.url.clone(), Duration::ZERO, true);
    }

    let pick_folder = move || {
        spawn(async move {
            let mut d = OpenDialog::folders();
            d.title = Some(t!("form.folder_dialog"));
            match pick_paths(d).await {
                Ok(Some(p)) => {
                    if let Some(p) = p.into_iter().next() {
                        path.set(p.display().to_string());
                    }
                }
                Ok(None) => {}
                Err(e) => ui.toast(e, true),
            }
        });
    };

    let submit = move || {
        if busy.get_untracked() {
            return;
        }
        let input = RepoInput {
            url: url.get_untracked(),
            name: Some(name.get_untracked()),
            description: description.get_untracked(),
            branch: Some(branch.get_untracked()),
            path: Some(path.get_untracked()),
            interval_minutes: interval.get_untracked(),
        };
        busy.set(true);
        let mode = mode.clone();
        spawn(async move {
            let st = sync::shared();
            let res = match mode {
                FormMode::Add => background(sync::create_repo(st, input)).await,
                FormMode::Edit(id) => background(sync::update_repo(st, id, input)).await,
            };
            busy.set(false);
            match res {
                Ok(Ok(())) => {
                    ui.toast(if is_edit { t!("toast.repo_updated") } else { t!("toast.repo_added") }, false);
                    ui.form.set(None); // por último: descarta esta região
                }
                Ok(Err(e)) => error.set(Some(e)),
                Err(e) => error.set(Some(e.to_string())),
            }
        });
    };

    // `flex_1` só na linha Nome/Pasta: numa coluna ele zera a altura-base e o
    // conteúdo (ex.: muitas branches) transborda por cima do campo seguinte.
    let field = |title: String, content: AnyElement| view().gap(px(6.0)).child(small(title)).child(content);
    // Mesma regra de `service::create_repo` (`parent_dir`), sem o sufixo de desempate (`-2`…).
    let target = move || {
        let root = path.with(|p| p.trim().to_string());
        let root = if root.is_empty() { ui.info.with(|i| i.repos_dir.clone()) } else { root };
        let n = name.with(|n| n.trim().to_string());
        let n = if n.is_empty() { crate::store::name_from_url(url.with(|u| u.trim().to_string()).as_str()) } else { n };
        std::path::Path::new(&root).join(crate::store::folder_name(&n)).display().to_string()
    };

    view()
        .absolute()
        .inset(px(0.0))
        .z_index(20)
        .items_center()
        .justify_center()
        .p_4()
        .child(scrim(move || ui.form.set(None)))
        .child(
            // Nunca passa da altura da janela: o corpo rola e o rodapé com as
            // ações fica sempre visível (ex.: origin com muitas branches).
            panel()
                .w(px(600.0))
                .max_w(relative(1.0))
                .max_h(relative(1.0))
                .bg(move || theme().background)
                .child(scroll().flex_shrink(1.0).min_h(px(0.0)).child(
                    view()
                        .p_6()
                        .gap_4()
                        .child(
                            view()
                                .gap_1()
                                .child(text(if is_edit { t!("form.edit_title") } else { t!("form.add_title") }).text_size(px(18.0)).font_weight(FontWeight::SEMIBOLD))
                                .child(small(if is_edit { t!("form.edit_desc") } else { t!("form.add_desc") })),
                        )
                        .child(field(
                            t!("form.url"),
                            nsh_core::element::input()
                                .px_3()
                                .py_2()
                                .rounded(px(6.0))
                                .border_1()
                                .border_color(move || theme().input)
                                .bg(move || theme().background)
                                .value(move || url.get())
                                .placeholder(t!("form.url_placeholder"))
                                .on_change(move |v: &str| {
                                    url.set(v.to_owned());
                                    inspect(v.to_owned(), Duration::from_millis(600), false);
                                })
                                .into_element(),
                        ))
                        .child(remote_box(lookup, is_edit))
                        .child(
                            view()
                                .flex_row()
                                .gap_3()
                                .child(field(
                                    t!("form.name"),
                                    nsh_core::element::input()
                                        .px_3()
                                        .py_2()
                                        .rounded(px(6.0))
                                        .border_1()
                                        .border_color(move || theme().input)
                                        .bg(move || theme().background)
                                        .value(move || name.get())
                                        .placeholder(t!("form.name_placeholder"))
                                        .on_change(move |v: &str| {
                                            name_touched.set(true);
                                            name.set(v.to_owned());
                                        })
                                        .into_element(),
                                ).flex_1())
                                .child(field(
                                    t!("drawer.local_folder"),
                                    view()
                                        .flex_row()
                                        .gap_2()
                                        .opacity(if is_edit { 0.6 } else { 1.0 })
                                        .child(view().flex_1().child(text_field(path, t!("form.path_placeholder"))))
                                        .child(when(!is_edit, move || button(t!("form.choose"), Kind::Default, pick_folder)))
                                        .into_element(),
                                ).flex_1()),
                        )
                        .child(when(!is_edit, move || small(move || t!("form.clone_target", path = target()))))
                        // Linha própria: com muitas branches os chips precisam da largura toda.
                        .child(field(t!("drawer.branch"), branch_picker(lookup, branch).into_element()))
                        .child(field(
                            t!("form.interval"),
                            view()
                                .flex_row()
                                .flex_wrap()
                                .gap(px(6.0))
                                .children(INTERVALS.map(|(m, t)| {
                                    view()
                                        .px_2()
                                        .py(px(5.0))
                                        .rounded(px(6.0))
                                        .border_1()
                                        .cursor_pointer()
                                        .border_color(move || theme().border)
                                        .bg(move || if interval.get() == m { theme().accent } else { rgba(0x00000000).into() })
                                        .on_press(move || interval.set(m))
                                        .child(text(t).text_size(px(12.0)))
                                }))
                                .into_element(),
                        ))
                        .child(when(move || error.get().is_some(), move || {
                            text(move || error.get().unwrap_or_default()).text_size(px(13.0)).text_color(rgb(ui::RED))
                        })),
                ))
                .child(
                    view()
                        .flex_row()
                        .flex_shrink_0()
                        .justify_end()
                        .gap_2()
                        .px_6()
                        .py_4()
                        .border_t_1()
                        .border_color(move || theme().border)
                        .bg(move || theme().card)
                        .child(button(t!("action.cancel"), Kind::Default, move || ui.form.set(None)))
                        .child(button(
                            move || if busy.get() { t!("form.saving") } else if is_edit { t!("form.save") } else { t!("action.add") },
                            Kind::Primary,
                            submit,
                        )),
                ),
        )
}

/// Com branches conhecidas → chips para escolher; sem → campo livre.
fn branch_picker(lookup: Signal<Lookup>, branch: Signal<String>) -> impl IntoElement {
    dynamic(move || {
        let branches = lookup.with(|l| match l {
            Lookup::Done(info, _) if !info.branches.is_empty() => Some((info.branches.clone(), info.default_branch.clone())),
            _ => None,
        });
        match branches {
            None => text_field(branch, t!("form.remote_default")).into_element(),
            // Altura limitada com rolagem própria: o modal não cresce com muitas
            // branches e todas continuam selecionáveis.
            Some((list, default)) => scroll().max_h(px(150.0)).child(view()
                .flex_row()
                .flex_wrap()
                .gap(px(6.0))
                .child(
                    // Vazio = segue a branch padrão do remoto (como o campo vazio no app web).
                    view()
                        .px_2()
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .border_1()
                        .border_dashed()
                        .cursor_pointer()
                        .border_color(move || theme().border)
                        .bg(move || if branch.get().is_empty() { theme().accent } else { rgba(0x00000000).into() })
                        .on_press(move || branch.set(String::new()))
                        .child(text(t!("form.remote_default")).text_size(px(12.0))),
                )
                .children(list.into_iter().map(|b| {
                    let b2 = b.clone();
                    let b3 = b.clone();
                    let is_default = default.as_deref() == Some(b.as_str());
                    view()
                        .px_2()
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .border_1()
                        .cursor_pointer()
                        .border_color(move || theme().border)
                        .bg(move || if branch.get() == b2 { theme().accent } else { rgba(0x00000000).into() })
                        .on_press(move || branch.set(b3.clone()))
                        .child(text(if is_default { format!("{b} ({})", t!("common.default")) } else { b }).text_size(px(12.0)))
                }))
                ).into_element(),
        }
    })
}

fn remote_box(lookup: Signal<Lookup>, is_edit: bool) -> impl IntoElement {
    dynamic(move || {
        let l = lookup.get();
        let body: AnyElement = match l {
            Lookup::Idle => return None,
            Lookup::Loading => small(t!("form.inspecting")).into_element(),
            Lookup::Failed(e) => text(e).text_size(px(12.0)).text_color(rgb(ui::RED)).into_element(),
            Lookup::Done(info, registered) => {
                let title = info.full_name.clone().or(info.host.clone()).unwrap_or(info.name.clone());
                let provider = match (&info.host, info.provider.as_str()) {
                    (Some(h), p) if p != "local" => format!("{} · {h}", info.provider_label),
                    _ => info.provider_label.clone(),
                };
                let mut tags: Vec<String> = Vec::new();
                match info.private {
                    Some(true) => tags.push(format!("🔒 {}", t!("remote.private"))),
                    Some(false) => tags.push(t!("remote.public")),
                    None => {}
                }
                if info.archived == Some(true) {
                    tags.push(t!("remote.archived"));
                }
                if let Some(l) = &info.language {
                    tags.push(l.clone());
                }
                if let Some(s) = info.stars {
                    tags.push(format!("★ {s}"));
                }
                if let Some(f) = info.forks {
                    tags.push(t!("remote.forks", count = f));
                }
                if let Some(u) = info.updated_at.as_deref().and_then(ui::parse_date) {
                    tags.push(t!("remote.updated", time = ui::time_ago(Some(u), chrono::Utc::now())));
                }
                let foot = if info.reachable {
                    let n = info.branches.len();
                    let mut s = format!("✓ {}", t!("form.reachable", count = n));
                    if let Some(d) = &info.default_branch {
                        s.push_str(&format!(" · {}", t!("remote.default_branch", branch = d)));
                    }
                    if n == 0 {
                        s.push_str(&format!(" · {}", t!("remote.empty")));
                    }
                    text(s).text_size(px(12.0)).text_color(rgb(ui::GREEN)).into_element()
                } else {
                    let err = info.error.clone().unwrap_or_else(|| t!("common.unknown_error"));
                    text(t!("form.unreachable", error = err))
                    .text_size(px(12.0))
                    .text_color(rgb(ui::AMBER))
                    .into_element()
                };
                let kind = info.provider.clone();
                let kind: &'static str = match kind.as_str() {
                    "github" => "github",
                    "gitlab" => "gitlab",
                    "local" => "local",
                    _ => "git",
                };
                view()
                    .gap_2()
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_3()
                            .child(ui::provider_badge(move || kind, 32.0))
                            .child(view().flex_1().child(small(provider)).child(label(title).font_weight(FontWeight::MEDIUM))),
                    )
                    .child(info.description.clone().map(|d| small(d).number_of_lines(3)))
                    .child(view().flex_row().flex_wrap().gap(px(6.0)).children(tags.into_iter().map(tag)))
                    .child(foot)
                    .child(registered.filter(|_| !is_edit).map(|n| {
                        text(t!("form.already_registered", name = n)).text_size(px(12.0)).text_color(rgb(ui::AMBER))
                    }))
                    .into_element()
            }
        };
        Some(view().p_3().rounded(px(8.0)).border_1().border_color(move || theme().border).bg(move || theme().card).child(body))
    })
}

// ───────────────────────── Confirmação de remoção ─────────────────────────

pub fn confirm(ui: Ui) -> impl IntoElement {
    dynamic(move || {
        let id = ui.confirm.get()?;
        let repo = ui.repo_untracked(&id)?;
        let delete_files = signal(false);
        let do_delete = move || {
            let id = id.clone();
            let files = delete_files.get_untracked();
            ui.confirm.set(None);
            ui.drawer.set(None);
            command(ui, sync::delete_repo(sync::shared(), id, files), None, move |deleted| {
                ui.toast(
                    if deleted { t!("toast.repo_removed_files") } else { t!("toast.repo_removed") },
                    false,
                )
            });
        };
        Some(
            view()
                .absolute()
                .inset(px(0.0))
                .z_index(30)
                .items_center()
                .justify_center()
                .child(scrim(move || ui.confirm.set(None)))
                .child(
                    panel()
                        .w(px(480.0))
                        .bg(move || theme().background)
                        .child(
                            view()
                                .p_6()
                                .gap_3()
                                .child(text(t!("confirm.title")).text_size(px(18.0)).font_weight(FontWeight::SEMIBOLD))
                                .child(label(t!("confirm.body", name = repo.name)).text_color(ui::muted()))
                                .child(
                                    view()
                                        .flex_row()
                                        .items_start()
                                        .gap_3()
                                        .cursor_pointer()
                                        .on_press(move || delete_files.update(|v| *v = !*v))
                                        .child(
                                            view()
                                                .mt(px(2.0))
                                                .size(px(16.0))
                                                .rounded(px(4.0))
                                                .border_1()
                                                .border_color(move || theme().border)
                                                .items_center()
                                                .justify_center()
                                                .bg(move || if delete_files.get() { rgb(ui::RED) } else { rgba(0x00000000) })
                                                .child(when(move || delete_files.get(), || text("✓").text_size(px(11.0)).text_color(rgb(0xffffff)))),
                                        )
                                        .child(label(t!("confirm.delete_files", path = repo.path)).flex_1()),
                                ),
                        )
                        .child(
                            view()
                                .flex_row()
                                .justify_end()
                                .gap_2()
                                .px_6()
                                .py_4()
                                .border_t_1()
                                .border_color(move || theme().border)
                                .bg(move || theme().card)
                                .child(button(t!("action.cancel"), Kind::Default, move || ui.confirm.set(None)))
                                .child(button(t!("action.remove"), Kind::Danger, do_delete)),
                        ),
                ),
        )
    })
}


// ───────────────────────── Bloqueio: git não encontrado ─────────────────────────

/// Sem git o app não funciona: cobre a janela até o git ser instalado
/// (a mesma tela da versão web). Na primeira verificação ainda não mostra nada.
pub fn git_gate(ui: Ui) -> impl IntoElement {
    use crate::GitState;
    let blocked = move || match ui.git.get() {
        GitState::Found => false,
        GitState::Missing => true,
        // Verificando: mantém a tela só se ela já estava aberta (git ausente antes).
        GitState::Checking => ui.info.with(|i| i.git_missing),
    };
    when(blocked, move || {
        let step = |n: &'static str, t: String| {
            view()
                .flex_row()
                .gap_2()
                .child(label(n).text_color(ui::muted()))
                .child(label(t).flex_1())
        };
        view()
            .absolute()
            .inset(px(0.0))
            .z_index(50)
            .items_center()
            .justify_center()
            // Bloqueia: o fundo não fecha nada (diferente dos outros diálogos).
            .child(view().absolute().inset(px(0.0)).bg(rgba(0x0000_00cc)).on_press(|| {}))
            .child(
                panel()
                    .w(px(520.0))
                    .bg(move || theme().background)
                    .child(
                        view()
                            .p_6()
                            .gap_3()
                            .child(
                                view()
                                    .size(px(40.0))
                                    .rounded_full()
                                    .border_1()
                                    .border_color(rgb(ui::AMBER))
                                    .items_center()
                                    .justify_center()
                                    .child(text("!").text_size(px(18.0)).font_weight(FontWeight::BOLD).text_color(rgb(ui::AMBER))),
                            )
                            .child(text(t!("gate.title")).text_size(px(18.0)).font_weight(FontWeight::SEMIBOLD))
                            .child(
                                label(t!("gate.body"))
                                .text_color(ui::muted()),
                            )
                            .child(
                                view()
                                    .gap_1()
                                    .child(step("1.", if cfg!(windows) { t!("gate.step1_windows") } else { t!("gate.step1_linux") }))
                                    .child(step("2.", if cfg!(windows) { t!("gate.step2_windows") } else { t!("gate.step2_linux") }))
                                    .child(step("3.", t!("gate.step3"))),
                            )
                            .child(when(move || ui.git_retry_failed.get(), || {
                                text(t!("gate.still_missing"))
                                .text_size(px(13.0))
                                .text_color(rgb(ui::RED))
                            })),
                    )
                    .child(
                        view()
                            .flex_row()
                            .justify_end()
                            .gap_2()
                            .px_6()
                            .py_4()
                            .border_t_1()
                            .border_color(move || theme().border)
                            .bg(move || theme().card)
                            .child(button(
                                move || if ui.git.get() == GitState::Checking { t!("common.checking") } else { t!("gate.retry") },
                                Kind::Default,
                                move || ui.check_git(true),
                            ))
                            .child(button(if cfg!(windows) { t!("gate.download") } else { t!("gate.instructions") }, Kind::Primary, move || {
                                crate::spawn_root(async move {
                                    if !open_url(sync::GIT_DOWNLOAD_URL).await {
                                        ui.toast(t!("toast.browser_failed"), true);
                                    }
                                });
                            })),
                    ),
            )
    })
}
