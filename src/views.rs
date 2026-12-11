//! Telas: estrutura (sidebar + conteúdo), repositórios, atividade, offline e configurações.

use nsh_base::{SelectItem, SelectValue, select, theme};
use nsh_core::element::FontWeight;
use nsh_core::file_dialog::OpenDialog;
use nsh_core::element::{open_path, pick_paths};
use nsh_core::prelude::*;

use crate::store::{EventKind, Repo};
use crate::ui::{self, Health, Kind, button, health, label, panel, small, tag};
use crate::{Filter, FormMode, Page, Ui, command, run_bg, sync, update};
use sbd_core::{i18n, t};

/// Janela inteira: sidebar, conteúdo e as camadas (detalhes, formulário, confirmação, toast).
pub fn shell(ui: Ui) -> impl IntoElement {
    view()
        .flex_1()
        .relative()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(
            view()
                .flex_1()
                .flex_row()
                .child(sidebar(ui))
                .child(
                    view()
                        .flex_1()
                        .child(topbar(ui))
                        .child(update_banner(ui))
                        .child(scroll().flex_1().child(dynamic(move || match ui.view.get() {
                            Page::Repos => repos_page(ui).into_element(),
                            Page::Activity => activity_page(ui).into_element(),
                            Page::Offline => offline_page(ui).into_element(),
                            Page::Settings => settings_page(ui).into_element(),
                        }))),
                ),
        )
        .child(crate::dialogs::drawer(ui))
        .child(crate::dialogs::form(ui))
        .child(crate::dialogs::confirm(ui))
        .child(crate::dialogs::git_gate(ui))
        .child(toast(ui))
}

fn open_folder(ui: Ui, path: String) {
    crate::spawn_root(async move {
        let st = sync::shared();
        let p = path.clone();
        match background(async move { sync::known_folder(&st, &p).await }).await {
            Ok(Ok(())) => {
                if let Err(e) = open_path(path).await {
                    ui.toast(e, true);
                }
            }
            Ok(Err(e)) => ui.toast(e, true),
            Err(e) => ui.toast(e.to_string(), true),
        }
    });
}

pub fn open_repo_folder(ui: Ui, path: String) {
    open_folder(ui, path)
}

pub fn sync_now(ui: Ui, id: String) {
    // Mostra "Sincronizando" já, como o app.js faz.
    ui.repos.update(|rs| {
        if let Some(r) = rs.iter_mut().find(|r| r.id == id) {
            r.status = crate::store::Status::Syncing;
        }
    });
    run_bg(sync::sync_repo(sync::shared(), id));
}

pub fn sync_all(ui: Ui) {
    let n = ui.repos.with(|rs| rs.iter().filter(|r| !r.paused).count());
    run_bg(sync::sync_all(sync::shared()));
    ui.toast(if n == 0 { t!("toast.no_active_repos") } else { t!("toast.syncing_repos", count = n) }, false);
}

// ───────────────────────── Sidebar e topo ─────────────────────────

fn sidebar(ui: Ui) -> impl IntoElement {
    let nav = move |page: Page, title: String| {
        let count = move || {
            if page == Page::Offline {
                ui.repos.with(|rs| rs.iter().filter(|r| r.remote_online == Some(false)).count())
            } else {
                0
            }
        };
        view()
            .flex_row()
            .items_center()
            .justify_between()
            .px_3()
            .py(px(7.0))
            .rounded(px(6.0))
            .cursor_pointer()
            .bg(move || if ui.view.get() == page { theme().accent } else { rgba(0x00000000).into() })
            .hover(|s| s.opacity(0.85))
            .on_press(move || {
                ui.view.set(page);
                ui.drawer.set(None);
            })
            .child(label(title).text_color(move || {
                if ui.view.get() == page { theme().foreground } else { theme().muted_foreground }
            }))
            .child(when(move || count() > 0, move || {
                view()
                    .px(px(6.0))
                    .rounded_full()
                    .bg(rgb(ui::AMBER))
                    .child(text(move || count().to_string()).text_size(px(11.0)).text_color(rgb(0x000000)))
            }))
    };

    view()
        .w(px(230.0))
        .flex_shrink_0()
        .border_r_1()
        .border_color(move || theme().border)
        .bg(move || theme().sidebar)
        .p_3()
        .gap_1()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .px_2()
                .pb_3()
                .child(view().size(px(18.0)).rounded_full().bg(rgb(0x6366f1)))
                .child(text("SaveBeforeDeath").text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD))
                .child(tag(t!("sidebar.local"))),
        )
        .child(nav(Page::Repos, t!("nav.repos")))
        .child(nav(Page::Activity, t!("nav.activity")))
        .child(nav(Page::Offline, t!("nav.offline")))
        .child(view().h(px(1.0)).my_2().bg(move || theme().border))
        .child(nav(Page::Settings, t!("nav.settings")))
        .child(view().flex_1())
        .child(
            panel()
                .p_3()
                .gap_2()
                .child(small(t!("sidebar.next_sync")))
                .child(label(move || {
                    let now = ui.now.get();
                    ui.repos.with(|rs| {
                        rs.iter()
                            .filter_map(|r| ui::next_run(r).map(|t| (t, r.name.clone())))
                            .min_by_key(|(t, _)| *t)
                            .map(|(t, name)| {
                                if t <= now { format!("{name} · {}", t!("time.now")) } else { format!("{name} · {}", ui::time_ago(Some(t), now)) }
                            })
                            .unwrap_or_else(|| "—".into())
                    })
                }))
                .child(button(t!("action.sync_all"), Kind::Default, move || sync_all(ui))),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .px_2()
                .pt_3()
                .child(view().size(px(8.0)).rounded_full().bg(move || {
                    let syncing = ui.repos.with(|rs| rs.iter().any(|r| health(r) == Health::Syncing));
                    rgb(if syncing { ui::BLUE } else { ui::GREEN })
                }))
                .child(small(move || {
                    ui.repos.with(|rs| {
                        let n = rs.iter().filter(|r| health(r) == Health::Syncing).count();
                        if n > 0 { t!("sidebar.syncing", count = n) } else { t!("sidebar.watching", count = rs.len()) }
                    })
                })),
        )
}

fn topbar(ui: Ui) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .justify_between()
        .h(px(56.0))
        .px_6()
        .border_b_1()
        .border_color(move || theme().border)
        .child(text(move || match ui.view.get() {
            Page::Repos => t!("topbar.all_repos"),
            Page::Activity => t!("nav.activity"),
            Page::Offline => t!("nav.offline"),
            Page::Settings => t!("nav.settings"),
        })
        .text_size(px(14.0))
        .font_weight(FontWeight::MEDIUM))
        .child(button(t!("topbar.add"), Kind::Default, move || ui.form.set(Some(FormMode::Add))))
}

/// Faixa "Atualização disponível" com o botão "Atualizar" (some quando não há versão nova).
fn update_banner(ui: Ui) -> impl IntoElement {
    when(move || ui.update.with(|u| u.is_some()), move || {
        let version = move || ui.update.with(|u| u.as_ref().map(|u| u.version.clone()).unwrap_or_default());
        let busy = move || ui.update_phase.get() != update::Phase::Idle;
        view()
            .flex_row()
            .items_center()
            .gap_3()
            .px_6()
            .py(px(10.0))
            .border_b_1()
            .border_color(move || theme().border)
            .bg(AdaptiveColor::from(rgb(ui::BLUE)).opacity(0.12))
            .child(view().size(px(8.0)).rounded_full().bg(rgb(ui::BLUE)))
            .child(
                view()
                    .flex_1()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(label(t!("update.available")).font_weight(FontWeight::SEMIBOLD))
                    .child(small(move || format!("v{} → v{}", update::CURRENT, version()))),
            )
            .child(when(move || !busy(), move || {
                button(t!("update.whats_new"), Kind::Default, move || {
                    if let Some(u) = ui.update.get_untracked() {
                        crate::spawn_root(async move {
                            let _ = open_url(u.page).await;
                        });
                    }
                })
            }))
            .child(
                button(
                    move || match ui.update_phase.get() {
                        update::Phase::Idle => t!("update.update"),
                        update::Phase::Downloading => t!("update.downloading"),
                        update::Phase::Installing => t!("update.installing"),
                    },
                    Kind::Primary,
                    move || ui.apply_update(),
                )
                .opacity(move || if busy() { 0.6_f32 } else { 1.0 }),
            )
    })
}

// ───────────────────────── Repositórios ─────────────────────────

fn matches(r: &Repo, query: &str, filter: Filter) -> bool {
    let q = query.trim().to_lowercase();
    if !q.is_empty() && !r.name.to_lowercase().contains(&q) && !r.url.to_lowercase().contains(&q) {
        return false;
    }
    match filter {
        Filter::All => true,
        Filter::Online => r.remote_online == Some(true),
        Filter::Offline => r.remote_online == Some(false),
        Filter::Error => health(r) == Health::Error,
        Filter::Paused => r.paused,
    }
}

fn section_title(t: String) -> impl IntoElement {
    text(t).text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).mb_2()
}

fn repos_page(ui: Ui) -> impl IntoElement {
    let filtered = move || {
        let q = ui.query.get();
        let f = ui.filter.get();
        ui.repos.with(|rs| rs.iter().filter(|r| matches(r, &q, f)).cloned().collect::<Vec<_>>())
    };

    view()
        .p_6()
        .gap_4()
        .child(toolbar(ui))
        .child(
            view()
                .flex_row()
                .items_start()
                .gap_6()
                .child(
                    view()
                        .w(px(320.0))
                        .flex_shrink_0()
                        .gap_2()
                        .child(section_title(t!("repos.overview")))
                        .child(overview(ui))
                        .child(view().h(px(8.0)))
                        .child(section_title(t!("repos.alerts")))
                        .child(alerts(ui))
                        .child(view().h(px(8.0)))
                        .child(section_title(t!("repos.recent_activity")))
                        .child(
                            panel().child(
                                when(move || ui.activity.with(|a| a.is_empty()), || ui::empty(t!("repos.recent_activity_empty")))
                                    .otherwise(move || {
                                        each(
                                            move || ui.activity.with(|a| a.iter().take(6).cloned().collect::<Vec<_>>()),
                                            |e| e.id.clone(),
                                            move |e, _| ui::feed_item(ui, e),
                                        )
                                    }),
                            ),
                        ),
                )
                .child(
                    view()
                        .flex_1()
                        .gap_2()
                        .child(section_title(t!("nav.repos")))
                        .child(
                            view()
                                .flex_row()
                                .flex_wrap()
                                .gap_4()
                                .child(each(filtered, |r| r.id.clone(), move |r, _| card(ui, r)))
                                .child(when(move || filtered().is_empty() && !ui.repos.with(|r| r.is_empty()), || {
                                    panel().p_6().w_full().child(small(t!("repos.no_match")))
                                }))
                                .child(when(move || ui.query.get().trim().is_empty() && ui.filter.get() == Filter::All, move || {
                                    view()
                                        .w(move || if ui.list_layout.get() { relative(1.0) } else { px(300.0).into() })
                                        .min_h(px(120.0))
                                        .rounded(px(10.0))
                                        .border_1()
                                        .border_dashed()
                                        .border_color(move || theme().border)
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.opacity(0.8))
                                        .on_press(move || ui.form.set(Some(FormMode::Add)))
                                        .child(label(t!("repos.add_card")).text_color(ui::muted()))
                                })),
                        ),
                ),
        )
}

fn toolbar(ui: Ui) -> impl IntoElement {
    let chip = move |f: Filter, t: String| {
        view()
            .px_3()
            .py(px(5.0))
            .rounded_full()
            .border_1()
            .cursor_pointer()
            .border_color(move || theme().border)
            .bg(move || if ui.filter.get() == f { theme().accent } else { rgba(0x00000000).into() })
            .on_press(move || ui.filter.set(f))
            .child(text(t).text_size(px(12.0)))
    };
    let layout = move |list: bool, t: String| {
        view()
            .px_3()
            .py(px(5.0))
            .cursor_pointer()
            .bg(move || if ui.list_layout.get() == list { theme().accent } else { rgba(0x00000000).into() })
            .on_press(move || ui.list_layout.set(list))
            .child(text(t).text_size(px(12.0)))
    };
    view()
        .flex_row()
        .items_center()
        .gap_2()
        .child(view().flex_1().child(ui::text_field(ui.query, t!("repos.search"))))
        .child(chip(Filter::All, t!("filter.all")))
        .child(chip(Filter::Online, t!("filter.online")))
        .child(chip(Filter::Offline, t!("filter.offline")))
        .child(chip(Filter::Error, t!("filter.error")))
        .child(chip(Filter::Paused, t!("filter.paused")))
        .child(
            view()
                .flex_row()
                .rounded(px(6.0))
                .border_1()
                .border_color(move || theme().border)
                .overflow_hidden()
                .child(layout(false, t!("repos.grid")))
                .child(layout(true, t!("repos.list"))),
        )
        .child(button(t!("action.sync_all"), Kind::Primary, move || sync_all(ui)))
}

fn overview(ui: Ui) -> impl IntoElement {
    let stat = move |t: String, color: u32, value: Box<dyn Fn() -> (usize, Option<usize>)>| {
        let value = std::rc::Rc::new(value);
        let v2 = value.clone();
        view()
            .flex_row()
            .items_center()
            .gap_3()
            .px_4()
            .py(px(10.0))
            .border_b_1()
            .border_color(move || theme().border)
            .child(
                // "Anel" simplificado: uma barra de progresso.
                view()
                    .w(px(48.0))
                    .h(px(6.0))
                    .rounded_full()
                    .bg(move || theme().muted)
                    .overflow_hidden()
                    .child(view().h_full().bg(rgb(color)).w(move || {
                        let (v, total) = value();
                        let pct = match total {
                            Some(0) => 0.0,
                            Some(t) => v as f32 / t as f32,
                            None => if v > 0 { 1.0 } else { 0.0 },
                        };
                        relative(pct.min(1.0))
                    })),
            )
            .child(label(t).flex_1().text_color(ui::muted()))
            .child(label(move || {
                let (v, total) = v2();
                match total {
                    Some(t) => format!("{v} / {t}"),
                    None => v.to_string(),
                }
            }))
    };
    let since = move || ui.now.get() - chrono::Duration::hours(24);
    panel()
        .child(
            view()
                .flex_row()
                .justify_between()
                .items_center()
                .px_4()
                .py(px(10.0))
                .border_b_1()
                .border_color(move || theme().border)
                .child(small(t!("overview.last_24h")))
                .child(button(t!("action.add"), Kind::Primary, move || ui.form.set(Some(FormMode::Add)))),
        )
        .child(stat(t!("health.online"), ui::GREEN, Box::new(move || ui.repos.with(|r| (r.iter().filter(|r| r.remote_online == Some(true)).count(), Some(r.len()))))))
        .child(stat(t!("health.offline"), ui::AMBER, Box::new(move || ui.repos.with(|r| (r.iter().filter(|r| r.remote_online == Some(false)).count(), Some(r.len()))))))
        .child(stat(t!("filter.error"), ui::RED, Box::new(move || ui.repos.with(|r| (r.iter().filter(|r| health(r) == Health::Error).count(), Some(r.len()))))))
        .child(stat(t!("overview.checked"), ui::BLUE, Box::new(move || {
            let s = since();
            ui.repos.with(|r| (r.iter().filter(|r| r.last_attempt.is_some_and(|t| t >= s)).count(), Some(r.len())))
        })))
        .child(stat(t!("overview.pulled"), ui::BLUE, Box::new(move || {
            let s = since();
            let n = ui.activity.with(|a| {
                a.iter()
                    .filter(|e| matches!(e.kind, EventKind::Pull | EventKind::Clone) && e.at >= s)
                    .map(|e| e.commits as usize)
                    .sum()
            });
            (n, None)
        })))
}

fn alerts(ui: Ui) -> impl IntoElement {
    let problems = move || {
        ui.repos.with(|rs| {
            rs.iter().filter(|r| r.remote_online == Some(false) || health(r) == Health::Error).cloned().collect::<Vec<_>>()
        })
    };
    panel().child(
        when(move || problems().is_empty(), move || {
            ui::empty(if ui.repos.with(|r| r.is_empty()) {
                t!("alerts.empty_no_repos")
            } else {
                t!("alerts.all_good")
            })
        })
        .otherwise(move || {
            each(problems, |r| r.id.clone(), move |r, _| {
                view()
                    .flex_row()
                    .gap_3()
                    .px_4()
                    .py(px(10.0))
                    .border_b_1()
                    .border_color(move || theme().border)
                    .cursor_pointer()
                    .on_press(move || ui.drawer.set(Some(r.with(|r| r.id.clone()))))
                    .child(view().mt(px(5.0)).size(px(8.0)).rounded_full().bg(move || {
                        r.with(|r| rgb(if r.remote_online == Some(false) { ui::AMBER } else { ui::RED }))
                    }))
                    .child(
                        view()
                            .flex_1()
                            .gap(px(2.0))
                            .child(label(move || r.with(|r| r.name.clone())).font_weight(FontWeight::MEDIUM))
                            .child(small(move || {
                                let n = ui.now.get();
                                r.with(|r| {
                                    if r.remote_online == Some(false) {
                                        t!("card.offline_since", time = ui::time_ago(r.offline_since, n))
                                    } else {
                                        ui::first_line(r.last_error.as_deref().unwrap_or(""))
                                    }
                                })
                            }).number_of_lines(2)),
                    )
            })
        }),
    )
}

/// Card no estilo do dashboard da Vercel.
pub fn card(ui: Ui, r: ReadSignal<Repo>) -> impl IntoElement {
    let h = move || r.with(health);
    view()
        .w(move || if ui.list_layout.get() { relative(1.0) } else { px(300.0).into() })
        .p_4()
        .gap_2()
        .rounded(px(10.0))
        .border_1()
        .border_color(move || if h() == Health::Offline { AdaptiveColor::from(rgb(ui::AMBER)).opacity(0.5) } else { theme().border })
        .bg(move || theme().card)
        .opacity(move || if r.with(|r| r.paused) { 0.7_f32 } else { 1.0 })
        // O card inteiro abre os detalhes; o botão de sincronizar, por ser o
        // alvo de clique mais interno, continua com a própria ação.
        .cursor_pointer()
        .on_press(move || ui.drawer.set(Some(r.with(|r| r.id.clone()))))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_3()
                .child(ui::provider_badge(move || r.with(|r| ui::source(&r.url).0), 32.0))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(text(move || r.with(|r| r.name.clone())).text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).number_of_lines(1))
                        .child(small(move || r.with(|r| ui::source_label(&r.url))).number_of_lines(1)),
                )
                .child(
                    view()
                        .size(px(28.0))
                        .rounded_full()
                        .border_1()
                        .border_color(move || theme().border)
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .active(|s| s.opacity(0.6))
                        .on_press(move || sync_now(ui, r.with(|r| r.id.clone())))
                        .child(text(move || match h() {
                            Health::Syncing => "…",
                            Health::Online => "✓",
                            Health::Offline | Health::Error => "!",
                            _ => "↻",
                        }).text_size(px(13.0)).text_color(move || rgb(ui::health_color(h())))),
                ),
        )
        .child(
            label(move || {
                r.with(|r| match &r.last_commit {
                    Some(c) => c.message.clone(),
                    None if r.status == crate::store::Status::Syncing => t!("card.cloning"),
                    None => t!("card.waiting_first_sync"),
                })
            })
            .number_of_lines(1),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .child(view().opacity(0.6).child(ui::icon(ui::branch_markup, 12.0)))
                .child(small(move || {
                    let n = ui.now.get();
                    r.with(|r| {
                        let branch = r.current_branch.clone().or(r.branch.clone()).unwrap_or_else(|| "—".into());
                        let hash = r.last_commit.as_ref().map(|c| format!(" · {}", c.short_hash)).unwrap_or_default();
                        let sync = match r.last_sync {
                            Some(t) => t!("card.synced", time = ui::time_ago(Some(t), n)),
                            None => t!("card.never_synced"),
                        };
                        format!("{branch}{hash} · {sync}")
                    })
                })),
        )
        .child(when(move || r.with(|r| r.remote_online == Some(false) || health(r) == Health::Error), move || {
            text(move || {
                let n = ui.now.get();
                r.with(|r| {
                    if r.remote_online == Some(false) {
                        let seen = match r.last_seen_online {
                            Some(t) => t!("card.last_contact", time = ui::time_ago(Some(t), n)),
                            None => t!("card.never_responded"),
                        };
                        format!("{} · {seen}", t!("card.offline_since", time = ui::time_ago(r.offline_since, n)))
                    } else {
                        ui::first_line(r.last_error.as_deref().unwrap_or(""))
                    }
                })
            })
            .text_size(px(12.0))
            .number_of_lines(2)
            .text_color(move || rgb(if h() == Health::Offline { ui::AMBER } else { ui::RED }))
        }))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .gap(px(6.0))
                .pt_1()
                .child(ui::pill(move || ui::health_label(h()), move || ui::health_color(h())))
                .child(when(move || r.with(|r| r.paused) && h() != Health::Paused, || tag(t!("health.paused"))))
                .child(when(move || r.with(|r| r.last_commit.is_some()), move || {
                    tag(move || {
                        let n = ui.now.get();
                        r.with(|r| {
                            let d = r.last_commit.as_ref().and_then(|c| ui::parse_date(&c.date));
                            t!("card.last_commit", time = ui::time_ago(d, n))
                        })
                    })
                }))
                .child(tag(move || r.with(|r| ui::fmt_interval(r.interval_minutes)))),
        )
}

// ───────────────────────── Atividade e Offline ─────────────────────────

fn page_header(title: String, sub: String) -> impl IntoElement {
    view()
        .gap_1()
        .mb_4()
        .child(text(title).text_size(px(24.0)).font_weight(FontWeight::SEMIBOLD))
        .child(small(sub).text_size(px(13.0)))
}

fn activity_page(ui: Ui) -> impl IntoElement {
    view()
        .p_6()
        .max_w(px(900.0))
        .child(page_header(t!("nav.activity"), t!("activity.subtitle")))
        .child(panel().child(
            when(move || ui.activity.with(|a| a.is_empty()), || ui::empty(t!("activity.empty")))
                .otherwise(move || each(move || ui.activity.get(), |e| e.id.clone(), move |e, _| ui::feed_item(ui, e))),
        ))
}

fn offline_page(ui: Ui) -> impl IntoElement {
    let list = move || ui.repos.with(|rs| rs.iter().filter(|r| r.remote_online == Some(false)).cloned().collect::<Vec<_>>());
    view()
        .p_6()
        .child(page_header(t!("nav.offline"), t!("offline.subtitle")))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .gap_4()
                .child(each(list, |r| r.id.clone(), move |r, _| card(ui, r)))
                .child(when(move || list().is_empty(), || panel().w_full().child(ui::empty(t!("offline.empty"))))),
        )
}

// ───────────────────────── Configurações ─────────────────────────

fn setting(title: String, desc: impl IntoElement, action: impl IntoElement) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap_4()
        .px_5()
        .py_4()
        .border_b_1()
        .border_color(move || theme().border)
        .child(view().flex_1().gap_1().child(label(title).font_weight(FontWeight::MEDIUM)).child(desc))
        .child(view().flex_row().gap_2().child(action))
}

fn settings_page(ui: Ui) -> impl IntoElement {
    let info = ui.info;
    let pick_dir = move || {
        crate::spawn_root(async move {
            let mut dialog = OpenDialog::folders();
            dialog.title = Some(t!("settings.repos_dir_dialog"));
            match pick_paths(dialog).await {
                Ok(Some(paths)) => {
                    if let Some(p) = paths.into_iter().next() {
                        let dir = p.display().to_string();
                        command(ui, sync::set_repos_dir(sync::shared(), dir), Some(t!("toast.saved")), |_| {});
                    }
                }
                Ok(None) => {}
                Err(e) => ui.toast(e, true),
            }
        });
    };
    let toggle_autostart = move || {
        let on = !info.get_untracked().autostart;
        crate::spawn_root(async move {
            match blocking(move || sync::set_autostart(on)).await {
                Ok(Ok(())) => {
                    let actual = blocking(sync::autostart_enabled).await.unwrap_or(on);
                    info.update(|i| i.autostart = actual);
                    ui.toast(t!("toast.saved"), false);
                }
                Ok(Err(e)) => ui.toast(e, true),
                Err(e) => ui.toast(e.to_string(), true),
            }
        });
    };

    view()
        .p_6()
        .max_w(px(900.0))
        .child(page_header(t!("nav.settings"), t!("settings.subtitle")))
        .child(
            panel()
                .child(language_setting(ui))
                .child(setting(
                    t!("settings.repos_dir"),
                    view()
                        .gap_1()
                        .child(small(move || info.with(|i| {
                            let custom = i.repos_dir != i.default_repos_dir;
                            if custom { i.repos_dir.clone() } else { format!("{} ({})", i.repos_dir, t!("common.default")) }
                        })))
                        .child(small(t!("settings.repos_dir_desc"))),
                    view()
                        .flex_row()
                        .gap_2()
                        .child(button(t!("action.open"), Kind::Default, move || open_folder(ui, info.get_untracked().repos_dir)))
                        .child(when(move || info.with(|i| i.repos_dir != i.default_repos_dir), move || {
                            button(t!("settings.use_default"), Kind::Default, move || {
                                command(ui, sync::set_repos_dir(sync::shared(), String::new()), Some(t!("toast.saved")), |_| {})
                            })
                        }))
                        .child(button(t!("settings.change"), Kind::Primary, pick_dir)),
                ))
                .child(setting(
                    if cfg!(windows) { t!("settings.autostart_windows") } else { t!("settings.autostart_linux") },
                    small(if cfg!(windows) { t!("settings.autostart_windows_desc") } else { t!("settings.autostart_linux_desc") }),
                    ui::toggle(move || info.with(|i| i.autostart), toggle_autostart),
                ))
                .child(setting(
                    t!("settings.tray"),
                    small(if cfg!(windows) {
                        t!("settings.tray_desc")
                    } else {
                        format!("{} {}", t!("settings.tray_desc"), t!("settings.tray_desc_linux"))
                    }),
                    ui::toggle(move || info.with(|i| i.close_to_tray), move || {
                        let on = !info.get_untracked().close_to_tray;
                        info.update(|i| i.close_to_tray = on);
                        run_bg(sync::set_close_to_tray(sync::shared(), on));
                        ui.toast(t!("toast.saved"), false);
                    }),
                ))
                .child(setting(
                    t!("settings.auto_update"),
                    small(t!("settings.auto_update_desc")),
                    ui::toggle(move || info.with(|i| i.auto_update), move || {
                        let on = !info.get_untracked().auto_update;
                        info.update(|i| i.auto_update = on);
                        run_bg(sync::set_auto_update(sync::shared(), on));
                        ui.toast(t!("toast.saved"), false);
                        if on {
                            ui.check_updates(false);
                        }
                    }),
                ))
                .child(setting(
                    t!("settings.data"),
                    small(move || info.with(|i| i.data_dir.clone())),
                    button(t!("action.open"), Kind::Default, move || open_folder(ui, info.get_untracked().data_dir)),
                ))
                .child(setting(
                    t!("settings.how"),
                    small(t!("settings.how_desc")),
                    view(),
                ))
                .child(setting(
                    t!("settings.version"),
                    small(move || {
                        let (g, missing) = info.with(|i| (i.git_version.clone(), i.git_missing));
                        let git = if missing {
                            t!("git.not_found")
                        } else if g.is_empty() {
                            t!("settings.checking_git")
                        } else {
                            g
                        };
                        format!("SaveBeforeDeath {} · {git}", env!("CARGO_PKG_VERSION"))
                    }),
                    view()
                        .flex_row()
                        .gap_2()
                        .child(when(move || ui.update.with(|u| u.is_some()), move || {
                            button(
                                move || t!("update.update_to", version = ui.update.with(|u| u.as_ref().map(|u| u.version.clone()).unwrap_or_default())),
                                Kind::Primary,
                                move || ui.apply_update(),
                            )
                        }))
                        .child(button(
                            move || if ui.update_checking.get() { t!("common.checking") } else { t!("settings.check_updates") },
                            Kind::Default,
                            move || ui.check_updates(true),
                        )),
                )),
        )
}

/// Idioma: um select com "Automático" (segue o sistema) e os idiomas de `i18n::LANGUAGES`.
fn language_setting(ui: Ui) -> impl IntoElement {
    let mut items = vec![SelectItem::new(
        i18n::AUTO,
        t!("settings.language_auto", language = i18n::system_language().name),
    )];
    items.extend(i18n::LANGUAGES.iter().map(|l| SelectItem::new(l.code, l.name)));
    let titles = items.clone();
    let chosen = move || ui.info.with(|i| i.language.clone()).unwrap_or_else(|| i18n::AUTO.to_string());
    let title = move || {
        let v = chosen();
        titles.iter().find(|i| i.value.as_ref() == v).map(|i| i.title.to_string()).unwrap_or(v)
    };
    setting(
        t!("settings.language"),
        small(t!("settings.language_desc")),
        select()
            .items(items)
            .value(move || SelectValue::from(chosen()))
            .accessibility_label(t!("settings.language"))
            .popup_class("bg-popover text-popover-foreground border border-border rounded-md p-1 shadow-md")
            .item_class("px-2 py-1.5 rounded-sm text-sm focus:bg-accent selected:font-medium")
            .trigger(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .w(px(220.0))
                    .px_3()
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(move || theme().input)
                    .bg(move || theme().background)
                    .cursor_pointer()
                    .child(label(title))
                    .child(text("▾").text_size(px(11.0)).text_color(ui::muted())),
            )
            .on_change(move |v: &Option<SharedString>| {
                // "auto" (ou nada) = o idioma do sistema.
                let code = v.as_ref().and_then(|v| i18n::LANGUAGES.iter().find(|l| l.code == v.as_ref())).map(|l| l.code);
                ui.set_language(code);
            }),
    )
}

// ───────────────────────── Toast ─────────────────────────

fn toast(ui: Ui) -> impl IntoElement {
    when(move || ui.toast.with(|t| t.is_some()), move || {
        view()
            .absolute()
            .z_index(40)
            .right(px(20.0))
            .bottom(px(20.0))
            .max_w(px(420.0))
            .px_4()
            .py_3()
            .rounded(px(8.0))
            .border_1()
            .border_color(move || {
                if ui.toast.with(|t| t.as_ref().is_some_and(|t| t.1)) { rgb(ui::RED).into() } else { theme().border }
            })
            .bg(move || theme().popover)
            .child(label(move || ui.toast.with(|t| t.as_ref().map(|t| t.0.clone()).unwrap_or_default())))
    })
}
