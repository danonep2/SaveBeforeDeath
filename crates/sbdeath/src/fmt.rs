//! Formatação da saída no terminal (mesmos textos da interface).

use chrono::{DateTime, Utc};
use sbd_core::store::{Repo, Status};
use sbd_core::{i18n, t};

/// Situação mostrada para o usuário, na mesma ordem de prioridade da interface.
/// Devolve (chave estável para `--json`, rótulo no idioma atual).
pub fn health(r: &Repo) -> (&'static str, String) {
    let key = if r.status == Status::Syncing {
        "syncing"
    } else if r.remote_online == Some(false) {
        "offline"
    } else if r.status == Status::Error {
        "error"
    } else if r.paused {
        "paused"
    } else if r.remote_online == Some(true) {
        "online"
    } else {
        "pending"
    };
    (key, i18n::tr(&format!("health.{key}"), &[]).to_lowercase())
}

/// "há 5 min", "em 2 h", "agora" (no idioma atual).
pub fn ago(date: Option<DateTime<Utc>>) -> String {
    let Some(d) = date else { return t!("time.never") };
    let s = (d - Utc::now()).num_seconds();
    let a = s.unsigned_abs();
    if a < 45 {
        return if s <= 0 { t!("time.now") } else { t!("time.soon") };
    }
    let units: [(u64, &str); 5] =
        [(60, "time.minutes"), (3600, "time.hours"), (86_400, "time.days"), (2_592_000, "time.months"), (31_536_000, "time.years")];
    let (size, key) = units.iter().rev().find(|u| a >= u.0).copied().unwrap_or(units[0]);
    let n = ((a as f64) / (size as f64)).round().max(1.0) as u64;
    let amount = i18n::tr(key, &[("count", &n)]);
    if s < 0 { t!("time.ago", time = amount) } else { t!("time.in", time = amount) }
}

pub fn local(date: DateTime<Utc>) -> String {
    i18n::datetime(date)
}

pub fn interval(min: u64) -> String {
    i18n::interval(min)
}

pub fn short_id(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

pub fn truncate(s: &str, max: usize) -> String {
    let s = s.lines().next().unwrap_or("");
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(max.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}

/// Tabela simples alinhada por colunas.
pub fn table(headers: &[impl AsRef<str>], rows: &[Vec<String>]) -> String {
    let headers: Vec<&str> = headers.iter().map(AsRef::as_ref).collect();
    let mut widths: Vec<usize> = headers.iter().map(|h| h.chars().count()).collect();
    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            widths[i] = widths[i].max(cell.chars().count());
        }
    }
    let line = |cells: Vec<&str>| {
        let mut out = String::new();
        for (i, c) in cells.iter().enumerate() {
            if i + 1 == cells.len() {
                out.push_str(c);
            } else {
                out.push_str(c);
                out.push_str(&" ".repeat(widths[i] - c.chars().count() + 2));
            }
        }
        out.trim_end().to_string()
    };
    let mut out = line(headers);
    for row in rows {
        out.push('\n');
        out.push_str(&line(row.iter().map(String::as_str).collect()));
    }
    out
}

/// Pares "rótulo  valor" alinhados.
pub fn kv(pairs: &[(impl AsRef<str>, String)]) -> String {
    let w = pairs.iter().map(|(k, _)| k.as_ref().chars().count()).max().unwrap_or(0);
    pairs
        .iter()
        .map(|(k, v)| format!("  {}{}  {v}", k.as_ref(), " ".repeat(w - k.as_ref().chars().count())))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    // Os testes trocam o idioma do processo: rodam juntos num só teste.
    #[test]
    fn relative_times_and_intervals() {
        let now = Utc::now();
        i18n::apply(Some("ptbr"));
        assert_eq!(ago(None), "nunca");
        assert_eq!(ago(Some(now)), "agora");
        assert_eq!(ago(Some(now - chrono::Duration::minutes(5))), "há 5 min");
        assert_eq!(ago(Some(now - chrono::Duration::hours(3))), "há 3 h");
        assert_eq!(ago(Some(now - chrono::Duration::days(1))), "há 1 dia");
        assert_eq!(ago(Some(now + chrono::Duration::minutes(10) + chrono::Duration::seconds(5))), "em 10 min");
        assert_eq!(interval(15), "A cada 15 min");
        assert_eq!(interval(120), "A cada 2 h");
        assert_eq!(interval(1440), "A cada 1 dia");
        assert_eq!(interval(2880), "A cada 2 dias");

        i18n::apply(Some("en"));
        assert_eq!(ago(None), "never");
        assert_eq!(ago(Some(now - chrono::Duration::days(1))), "1 day ago");
        assert_eq!(ago(Some(now - chrono::Duration::days(3))), "3 days ago");
        assert_eq!(ago(Some(now + chrono::Duration::minutes(10) + chrono::Duration::seconds(5))), "in 10 min");
        assert_eq!(interval(1440), "Every 1 day");
        assert_eq!(interval(2880), "Every 2 days");
    }

    #[test]
    fn table_aligns_unicode() {
        let t = table(&["NOME", "X"], &[vec!["ação".into(), "1".into()], vec!["ab".into(), "2".into()]]);
        assert_eq!(t, "NOME  X\nação  1\nab    2");
    }
}
