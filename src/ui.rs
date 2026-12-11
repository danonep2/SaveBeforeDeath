//! Formatação e componentes visuais reaproveitados pelas telas.

use chrono::{DateTime, Utc};
use nsh_base::theme;
use nsh_core::element::{FontWeight, ImageSrc};
use nsh_core::prelude::*;

use crate::store::{EventKind, Repo, Status};
use sbd_core::{i18n, t};

// ───────────────────────── Cores ─────────────────────────

pub const GREEN: u32 = 0x22c55e;
pub const AMBER: u32 = 0xf59e0b;
pub const RED: u32 = 0xef4444;
pub const BLUE: u32 = 0x3b82f6;
pub const GRAY: u32 = 0x737373;

// ───────────────────────── Estado de um repositório ─────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Health {
    Syncing,
    Offline,
    Error,
    Paused,
    Online,
    Pending,
}

/// Mesma regra do `health()` do app.js.
pub fn health(r: &Repo) -> Health {
    if r.status == Status::Syncing {
        Health::Syncing
    } else if r.remote_online == Some(false) {
        Health::Offline
    } else if r.status == Status::Error {
        Health::Error
    } else if r.paused {
        Health::Paused
    } else if r.remote_online == Some(true) {
        Health::Online
    } else {
        Health::Pending
    }
}

pub fn health_label(h: Health) -> String {
    match h {
        Health::Syncing => t!("health.syncing"),
        Health::Offline => t!("health.offline"),
        Health::Error => t!("health.error"),
        Health::Paused => t!("health.paused"),
        Health::Online => t!("health.online"),
        Health::Pending => t!("health.pending"),
    }
}

pub fn health_color(h: Health) -> u32 {
    match h {
        Health::Syncing => BLUE,
        Health::Offline => AMBER,
        Health::Error => RED,
        Health::Online => GREEN,
        Health::Paused | Health::Pending => GRAY,
    }
}

pub fn event_color(k: EventKind) -> u32 {
    match k {
        EventKind::Clone | EventKind::Pull => GREEN,
        EventKind::Offline => AMBER,
        EventKind::Error => RED,
        EventKind::Added => BLUE,
        EventKind::Removed => GRAY,
    }
}

/// Próxima sincronização (`None` = pausado).
pub fn next_run(r: &Repo) -> Option<DateTime<Utc>> {
    if r.paused {
        return None;
    }
    Some(match r.last_attempt {
        None => Utc::now(),
        Some(t) => t + chrono::Duration::minutes(r.interval_minutes as i64),
    })
}

// ───────────────────────── Formatação ─────────────────────────

pub fn time_ago(t: Option<DateTime<Utc>>, now: DateTime<Utc>) -> String {
    let Some(t) = t else { return t!("time.never") };
    let s = (now - t).num_seconds();
    let future = s < 0;
    let a = s.unsigned_abs();
    let txt = match a {
        // Pequenas diferenças de relógio entre o `now` da UI e o backend contam como "agora".
        0..=44 => return t!("time.just_now"),
        45..=3599 => t!("time.minutes", count = (a / 60).max(1)),
        3600..=86_399 => t!("time.hours", count = a / 3600),
        86_400..=2_591_999 => t!("time.days_short", count = a / 86_400),
        _ => return fmt_date(Some(t)),
    };
    if future { t!("time.in", time = txt) } else { t!("time.ago", time = txt) }
}

pub fn parse_date(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s).ok().map(|d| d.with_timezone(&Utc))
}

pub fn fmt_date(t: Option<DateTime<Utc>>) -> String {
    t.map(i18n::datetime).unwrap_or_else(|| "—".into())
}

pub fn fmt_interval(min: u64) -> String {
    i18n::interval(min)
}

/// Origem de um repositório: provedor (mesma detecção do `remote.rs`) e rótulo
/// `host/caminho`, como o `parseSource()` do app.js.
pub fn source(url: &str) -> (&'static str, String, String) {
    let parsed = crate::remote::parse(url.trim());
    let (provider, provider_label) = crate::remote::provider_for(parsed.host.as_deref());
    let path = parsed.path.unwrap_or_else(|| url.to_string());
    let label = match parsed.host {
        Some(h) => format!("{h}/{path}"),
        None => path,
    };
    (provider, provider_label, label)
}

pub fn source_label(url: &str) -> String {
    source(url).2
}

// ───────────────────────── Ícones (os mesmos SVGs do app.js) ─────────────────────────

const STROKE: &str = r#"fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round""#;

pub fn icon_markup(provider: &str) -> String {
    match provider {
        "github" => r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor"><path d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27s1.36.09 2 .27c1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.01 8.01 0 0 0 16 8c0-4.42-3.58-8-8-8"/></svg>"#.into(),
        "gitlab" => r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="currentColor"><path d="m15.7 6.3-.02-.06-2.1-5.5a.55.55 0 0 0-1.04.04l-1.42 4.35H4.88L3.46.78A.55.55 0 0 0 2.42.74L.32 6.24l-.02.06a3.9 3.9 0 0 0 1.3 4.5l.01.01 3.2 2.4 1.58 1.2.96.72a.65.65 0 0 0 .78 0l.96-.73 1.59-1.2 3.21-2.4.01-.01a3.9 3.9 0 0 0 1.3-4.49"/></svg>"#.into(),
        "local" => format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" {STROKE}><path d="M1.5 4.5a1 1 0 0 1 1-1h3.5l1.5 1.5h6a1 1 0 0 1 1 1v6.5a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1z"/></svg>"#),
        // bitbucket, gitea, azure e servidores próprios: o ícone genérico do Git (como no app.js).
        _ => format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" {STROKE}><circle cx="5" cy="4" r="1.5"/><circle cx="5" cy="12" r="1.5"/><circle cx="11" cy="8" r="1.5"/><path d="M5 5.5v5M6.3 4.8 9.7 7.2"/></svg>"#),
    }
}

pub fn branch_markup() -> String {
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" {STROKE}><circle cx="4.5" cy="3.5" r="1.5"/><circle cx="4.5" cy="12.5" r="1.5"/><circle cx="11.5" cy="5" r="1.5"/><path d="M4.5 5v6M11.5 6.5c0 3-7 2.5-7 4.5"/></svg>"#)
}

/// Ícone SVG na cor do texto.
pub fn icon(markup: impl Fn() -> String + 'static, size: f32) -> impl IntoElement {
    svg(move || ImageSrc::svg_markup(&markup()))
        .size(px(size))
        .text_color(move || theme().foreground)
}

/// O círculo com o ícone do provedor (cards, detalhes, formulário).
pub fn provider_badge(provider: impl Fn() -> &'static str + 'static, size: f32) -> impl IntoElement {
    view()
        .size(px(size))
        .flex_shrink_0()
        .rounded_full()
        .border_1()
        .border_color(move || theme().border)
        .items_center()
        .justify_center()
        .child(icon(move || icon_markup(provider()), size * 0.5))
}

pub fn first_line(s: &str) -> String {
    crate::sync::first_line(s)
}

// ───────────────────────── Componentes ─────────────────────────

pub fn muted() -> impl Fn() -> AdaptiveColor + Copy {
    move || theme().muted_foreground
}

pub fn label(t: impl IntoReactive<SharedString>) -> Text {
    text(t).text_size(px(13.0))
}

pub fn small(t: impl IntoReactive<SharedString>) -> Text {
    text(t).text_size(px(12.0)).text_color(muted())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Primary,
    Default,
    Danger,
}

pub fn button(t: impl IntoReactive<SharedString>, kind: Kind, on_press: impl Fn() + 'static) -> View {
    let base = view()
        .px_3()
        .py(px(6.0))
        .rounded(px(6.0))
        .border_1()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .active(|s| s.opacity(0.7))
        .on_press(on_press);
    let (bg, fg): (Box<dyn Fn() -> AdaptiveColor>, Box<dyn Fn() -> AdaptiveColor>) = match kind {
        Kind::Primary => (Box::new(|| theme().foreground), Box::new(|| theme().background)),
        Kind::Default => (Box::new(|| theme().background), Box::new(|| theme().foreground)),
        Kind::Danger => (Box::new(|| rgb(RED).into()), Box::new(|| rgb(0xffffff).into())),
    };
    let border: Box<dyn Fn() -> AdaptiveColor> = match kind {
        Kind::Default => Box::new(|| theme().border),
        _ => Box::new(|| rgba(0x00000000).into()),
    };
    base.bg(bg).border_color(border).child(text(t).text_size(px(13.0)).text_color(fg))
}

/// Pílula com bolinha colorida.
pub fn pill(t: impl IntoReactive<SharedString>, color: impl Fn() -> u32 + 'static) -> View {
    let color = std::rc::Rc::new(color);
    let c2 = color.clone();
    view()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px_2()
        .py(px(2.0))
        .rounded_full()
        .border_1()
        .border_color(move || theme().border)
        .child(view().size(px(7.0)).rounded_full().bg(move || rgb(c2())))
        .child(text(t).text_size(px(12.0)).text_color(move || {
            let _ = color();
            theme().foreground
        }))
}

/// Pílula sem cor (metadados).
pub fn tag(t: impl IntoReactive<SharedString>) -> View {
    view()
        .px_2()
        .py(px(2.0))
        .rounded_full()
        .border_1()
        .border_color(move || theme().border)
        .child(text(t).text_size(px(12.0)).text_color(muted()))
}

/// Caixa com borda (os "panels" do layout web).
pub fn panel() -> View {
    view()
        .rounded(px(10.0))
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().card)
        .overflow_hidden()
}

/// Linha chave/valor (detalhes e configurações).
pub fn kv(key: impl IntoReactive<SharedString>, value: impl IntoElement) -> View {
    view()
        .flex_row()
        .gap_3()
        .py(px(5.0))
        .child(view().w(px(150.0)).flex_shrink_0().child(small(key)))
        .child(view().flex_1().child(value))
}

/// Interruptor liga/desliga (sem componente pronto: dois views).
pub fn toggle(on: impl Fn() -> bool + Copy + 'static, on_press: impl Fn() + 'static) -> View {
    view()
        .w(px(36.0))
        .h(px(20.0))
        .rounded_full()
        .p(px(2.0))
        .cursor_pointer()
        .bg(move || if on() { rgb(GREEN).into() } else { theme().muted })
        .items_start()
        .on_press(on_press)
        .child(
            view()
                .size(px(16.0))
                .rounded_full()
                .bg(rgb(0xffffff))
                .ml(move || if on() { px(16.0) } else { px(0.0) }),
        )
}

/// Campo de texto controlado por um signal.
pub fn text_field(value: Signal<String>, placeholder: impl Into<String>) -> impl IntoElement {
    nsh_core::element::input()
        .px_3()
        .py_2()
        .rounded(px(6.0))
        .border_1()
        .border_color(move || theme().input)
        .bg(move || theme().background)
        .value(move || value.get())
        .placeholder(placeholder.into())
        .on_change(move |v: &str| value.set(v.to_owned()))
}

/// Uma linha do feed de atividade.
pub fn feed_item(ui: crate::Ui, e: ReadSignal<crate::store::Event>) -> impl IntoElement {
    view()
        .flex_row()
        .items_start()
        .gap_3()
        .px_4()
        .py(px(10.0))
        .border_b_1()
        .border_color(move || theme().border)
        .cursor_pointer()
        .on_press(move || {
            let id = e.with(|e| e.repo_id.clone());
            if ui.repo(&id).is_some() {
                ui.drawer.set(Some(id));
            }
        })
        .child(view().mt(px(5.0)).size(px(8.0)).rounded_full().bg(move || e.with(|e| rgb(event_color(e.kind)))))
        .child(
            view()
                .flex_1()
                .gap(px(2.0))
                .child(
                    text(move || e.with(|e| e.repo_name.clone()))
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM),
                )
                .child(small(move || e.with(|e| e.text())).number_of_lines(2)),
        )
        .child(small(move || {
            let n = ui.now.get();
            e.with(|e| time_ago(Some(e.at), n))
        }))
}

pub fn empty(msg: impl IntoReactive<SharedString>) -> impl IntoElement {
    view().p_6().items_center().child(small(msg).text_center())
}
