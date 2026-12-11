//! Idiomas da interface e do CLI.
//!
//! Cada idioma é um catálogo JSON em `crates/sbd-core/locales/<código>.json`,
//! embutido no executável. As chaves podem ser aninhadas (`"settings": {"title": …}`
//! vira `settings.title`) e os textos aceitam:
//!
//! - **placeholders** `{nome}`, preenchidos pelos argumentos de [`t!`]
//!   (`t!("confirm.body", name = r.name)`); `{{` e `}}` escrevem chaves literais;
//! - **plurais**: um objeto com as categorias do CLDR (`zero`, `one`, `two`,
//!   `few`, `many`, `other`) no lugar do texto. A categoria vem do argumento
//!   `count` e da regra de plural do idioma ([`Language::plural`]).
//!
//! O português (`ptbr`) é o catálogo de referência: uma chave que falte em
//! outro idioma cai nele. Os testes conferem que todos os catálogos têm as
//! mesmas chaves e os mesmos placeholders, e que toda chave usada no código existe.
//!
//! **Adicionar um idioma:** crie `locales/<código>.json` (copie o `ptbr.json`
//! e traduza os valores) e acrescente uma entrada em [`LANGUAGES`]. A tela de
//! Configurações e o `sbdeath lang` passam a oferecê-lo sozinhos.
//!
//! O idioma escolhido fica na configuração `language` do banco (compartilhada
//! pelo app e pelo CLI). Sem escolha (`auto`), segue o idioma do sistema;
//! a variável `SBD_LANG` sobrepõe os dois.

use std::{
    collections::HashMap,
    fmt::Display,
    sync::{
        atomic::{AtomicUsize, Ordering},
        OnceLock,
    },
};

use serde_json::Value;

/// Um idioma disponível.
pub struct Language {
    /// Código curto (`ptbr`, `en`): é o valor gravado na configuração e o que
    /// se digita em `sbdeath lang`.
    pub code: &'static str,
    /// Língua ISO 639-1 (`pt`, `en`): casa com o idioma do sistema quando a
    /// variante exata não existe (ex.: `pt-PT` → `ptbr`).
    pub iso: &'static str,
    /// Nome no próprio idioma, para o seletor ("English", "Português (Brasil)").
    pub name: &'static str,
    /// Conteúdo do catálogo JSON.
    source: &'static str,
    /// Categoria de plural (CLDR) de um número: `"one"`, `"other"`…
    pub plural: fn(u64) -> &'static str,
    /// Formato de data e hora (`chrono::format::strftime`).
    pub datetime_format: &'static str,
}

/// Idiomas disponíveis, na ordem em que aparecem no seletor.
pub static LANGUAGES: &[Language] = &[
    Language {
        code: "ptbr",
        iso: "pt",
        name: "Português (Brasil)",
        source: include_str!("../locales/ptbr.json"),
        plural: plural_one_upto_1,
        datetime_format: "%d/%m/%Y %H:%M",
    },
    Language {
        code: "en",
        iso: "en",
        name: "English",
        source: include_str!("../locales/en.json"),
        plural: plural_one_is_1,
        datetime_format: "%Y-%m-%d %H:%M",
    },
];

/// Catálogo de referência: completo, e para onde cai uma chave que falte.
pub const REFERENCE: &str = "ptbr";
/// Idioma usado quando o do sistema não tem tradução.
pub const SYSTEM_FALLBACK: &str = "en";
/// Valor da configuração que segue o idioma do sistema.
pub const AUTO: &str = "auto";
/// Variável de ambiente que força um idioma (útil em scripts e testes).
pub const ENV_VAR: &str = "SBD_LANG";

/// Regra do português (CLDR): 0 e 1 usam a forma singular.
fn plural_one_upto_1(n: u64) -> &'static str {
    if n <= 1 { "one" } else { "other" }
}

/// Só 1 é singular: regra do inglês.
fn plural_one_is_1(n: u64) -> &'static str {
    if n == 1 { "one" } else { "other" }
}

const PLURAL_CATEGORIES: [&str; 6] = ["zero", "one", "two", "few", "many", "other"];

// ───────────────────────── idioma atual ─────────────────────────

static CURRENT: AtomicUsize = AtomicUsize::new(usize::MAX);

fn index_of(code: &str) -> Option<usize> {
    LANGUAGES.iter().position(|l| l.code == code)
}

fn reference_index() -> usize {
    index_of(REFERENCE).expect("REFERENCE está em LANGUAGES")
}

/// O idioma em uso. Antes de [`apply`], o do sistema.
pub fn current() -> &'static Language {
    let i = CURRENT.load(Ordering::Relaxed);
    if let Some(l) = LANGUAGES.get(i) {
        return l;
    }
    // Só grava o idioma do sistema se ninguém escolheu um enquanto ele era
    // descoberto: um `apply` feito por outra thread nesse meio-tempo vence.
    let system = index_of(system_language().code).unwrap_or(0);
    let i = match CURRENT.compare_exchange(usize::MAX, system, Ordering::Relaxed, Ordering::Relaxed) {
        Ok(_) => system,
        Err(chosen) => chosen,
    };
    &LANGUAGES[i]
}

/// Acha o idioma para um código ou etiqueta do sistema: `ptbr`, `pt-BR`,
/// `pt_BR.UTF-8` (sem diferenciar maiúsculas) ou só pela língua (`pt-PT` → `ptbr`).
pub fn find(tag: &str) -> Option<&'static Language> {
    let tag = tag.trim().split('.').next().unwrap_or("").to_ascii_lowercase();
    if tag.is_empty() {
        return None;
    }
    let compact: String = tag.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    if let Some(l) = LANGUAGES.iter().find(|l| l.code == compact) {
        return Some(l);
    }
    let lang = tag.split(['-', '_']).next().unwrap_or("");
    LANGUAGES.iter().find(|l| l.iso == lang)
}

/// Idioma do sistema operacional (ou [`SYSTEM_FALLBACK`] se não houver tradução).
pub fn system_language() -> &'static Language {
    sys_locale::get_locales()
        .find_map(|tag| find(&tag))
        .or_else(|| find(SYSTEM_FALLBACK))
        .unwrap_or(&LANGUAGES[0])
}

/// Resolve a preferência gravada (`None` ou `"auto"` = sistema). `SBD_LANG` tem prioridade.
pub fn resolve(preference: Option<&str>) -> &'static Language {
    let forced = std::env::var(ENV_VAR).ok().filter(|v| !v.trim().is_empty() && v.trim() != AUTO);
    forced
        .as_deref()
        .or(preference.filter(|p| *p != AUTO))
        .and_then(find)
        .unwrap_or_else(system_language)
}

/// Passa a usar o idioma da preferência. Devolve o idioma escolhido.
pub fn apply(preference: Option<&str>) -> &'static Language {
    let l = resolve(preference);
    CURRENT.store(index_of(l.code).unwrap_or(0), Ordering::Relaxed);
    l
}

/// Valida uma preferência digitada (CLI): devolve o código canônico, `None` para `auto`.
pub fn parse_preference(value: &str) -> Result<Option<&'static str>, String> {
    let v = value.trim();
    if v.is_empty() || v.eq_ignore_ascii_case(AUTO) {
        return Ok(None);
    }
    find(v).map(|l| Some(l.code)).ok_or_else(|| {
        let codes: Vec<&str> = std::iter::once(AUTO).chain(LANGUAGES.iter().map(|l| l.code)).collect();
        crate::t!("lang.invalid", value = v, options = codes.join(", "))
    })
}

// ───────────────────────── catálogos ─────────────────────────

enum Entry {
    Text(String),
    /// Categoria de plural → texto.
    Plural(HashMap<String, String>),
}

type Catalog = HashMap<String, Entry>;

fn catalogs() -> &'static [Catalog] {
    static CATALOGS: OnceLock<Vec<Catalog>> = OnceLock::new();
    CATALOGS.get_or_init(|| LANGUAGES.iter().map(|l| parse_catalog(l.code, l.source)).collect())
}

fn parse_catalog(code: &str, source: &str) -> Catalog {
    let value: Value = serde_json::from_str(source).unwrap_or_else(|e| panic!("locales/{code}.json inválido: {e}"));
    let mut out = Catalog::new();
    flatten("", &value, &mut out);
    out
}

fn is_plural(map: &serde_json::Map<String, Value>) -> bool {
    map.contains_key("other") && map.iter().all(|(k, v)| PLURAL_CATEGORIES.contains(&k.as_str()) && v.is_string())
}

fn flatten(prefix: &str, value: &Value, out: &mut Catalog) {
    match value {
        Value::String(s) => {
            out.insert(prefix.to_string(), Entry::Text(s.clone()));
        }
        Value::Object(map) if !prefix.is_empty() && is_plural(map) => {
            let forms = map.iter().map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string())).collect();
            out.insert(prefix.to_string(), Entry::Plural(forms));
        }
        Value::Object(map) => {
            for (k, v) in map {
                let key = if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") };
                flatten(&key, v, out);
            }
        }
        // Comentários e afins: só textos e objetos contam.
        _ => {}
    }
}

/// A chave existe no idioma atual ou no de referência?
pub fn has(key: &str) -> bool {
    let i = index_of(current().code).unwrap_or(0);
    catalogs()[i].contains_key(key) || catalogs()[reference_index()].contains_key(key)
}

/// Traduz `key` no idioma atual. Prefira a macro [`t!`].
pub fn tr(key: &str, args: &[(&str, &dyn Display)]) -> String {
    tr_in(current(), key, args)
}

/// Traduz `key` num idioma específico.
pub fn tr_in(lang: &Language, key: &str, args: &[(&str, &dyn Display)]) -> String {
    let all = catalogs();
    let i = index_of(lang.code).unwrap_or(0);
    let (entry, plural) = match all[i].get(key) {
        Some(e) => (e, lang.plural),
        None => match all[reference_index()].get(key) {
            Some(e) => (e, LANGUAGES[reference_index()].plural),
            None => return key.to_string(),
        },
    };
    let template = match entry {
        Entry::Text(s) => s.as_str(),
        Entry::Plural(forms) => {
            let n = args
                .iter()
                .find(|(k, _)| *k == "count")
                .and_then(|(_, v)| v.to_string().parse::<u64>().ok())
                .unwrap_or(0);
            forms.get(plural(n)).or_else(|| forms.get("other")).map(String::as_str).unwrap_or_default()
        }
    };
    fill(template, args)
}

/// Troca `{nome}` pelo argumento; `{{`/`}}` viram `{`/`}`. Placeholder sem argumento fica como está.
fn fill(template: &str, args: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(pos) = rest.find(['{', '}']) {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        if tail.starts_with("{{") || tail.starts_with("}}") {
            out.push_str(&tail[..1]);
            rest = &tail[2..];
            continue;
        }
        if let (true, Some(end)) = (tail.starts_with('{'), tail.find('}')) {
            let name = &tail[1..end];
            match args.iter().find(|(k, _)| *k == name) {
                Some((_, v)) => out.push_str(&v.to_string()),
                None => out.push_str(&tail[..=end]),
            }
            rest = &tail[end + 1..];
        } else {
            out.push_str(&tail[..1]);
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

/// Data e hora local no formato do idioma atual.
pub fn datetime(d: chrono::DateTime<chrono::Utc>) -> String {
    d.with_timezone(&chrono::Local).format(current().datetime_format).to_string()
}

/// "A cada 15 min", "A cada 2 h", "A cada 1 dia".
pub fn interval(min: u64) -> String {
    if min > 0 && min.is_multiple_of(1440) {
        crate::t!("interval.days", count = min / 1440)
    } else if min > 0 && min.is_multiple_of(60) {
        crate::t!("interval.hours", count = min / 60)
    } else {
        crate::t!("interval.minutes", count = min)
    }
}

/// Traduz uma chave do catálogo: `t!("chave")` ou `t!("chave", nome = valor, count = n)`.
#[macro_export]
macro_rules! t {
    ($key:expr $(,)?) => {
        $crate::i18n::tr($key, &[])
    };
    ($key:expr, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::i18n::tr($key, &[$((stringify!($name), &$value as &dyn ::std::fmt::Display)),+])
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn lang(code: &str) -> &'static Language {
        find(code).unwrap()
    }

    /// Placeholders `{nome}` de um texto (ignorando `{{`).
    fn placeholders(s: &str) -> BTreeSet<String> {
        let s = s.replace("{{", "").replace("}}", "");
        s.split('{').skip(1).filter_map(|p| p.split_once('}').map(|(n, _)| n.to_string())).collect()
    }

    fn entry_placeholders(e: &Entry) -> BTreeSet<String> {
        match e {
            Entry::Text(s) => placeholders(s),
            Entry::Plural(forms) => forms.values().flat_map(|s| placeholders(s)).collect(),
        }
    }

    #[test]
    fn catalogs_have_the_same_keys_and_placeholders() {
        let reference = &catalogs()[reference_index()];
        for (l, cat) in LANGUAGES.iter().zip(catalogs()) {
            let missing: Vec<_> = reference.keys().filter(|k| !cat.contains_key(*k)).collect();
            assert!(missing.is_empty(), "{}: faltam chaves {missing:?}", l.code);
            let extra: Vec<_> = cat.keys().filter(|k| !reference.contains_key(*k)).collect();
            assert!(extra.is_empty(), "{}: chaves que não existem em {REFERENCE}: {extra:?}", l.code);
            for (k, e) in cat {
                let (mine, theirs) = (entry_placeholders(e), entry_placeholders(&reference[k]));
                assert_eq!(mine, theirs, "{}: placeholders diferentes em {k}", l.code);
                if let Entry::Plural(forms) = e {
                    assert!(forms.contains_key("other"), "{}: {k} sem a forma \"other\"", l.code);
                }
            }
        }
    }

    /// Toda chave literal usada com `t!("…")` no código existe no catálogo de referência.
    #[test]
    fn keys_used_in_code_exist() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let dirs = ["src", "crates/sbd-core/src", "crates/sbdeath/src"];
        let reference = &catalogs()[reference_index()];
        let mut checked = 0;
        for dir in dirs {
            for file in std::fs::read_dir(root.join(dir)).unwrap().flatten() {
                let text = std::fs::read_to_string(file.path()).unwrap_or_default();
                let mut pieces = text.split("t!(\"");
                let mut before = pieces.next().unwrap_or_default();
                for chunk in pieces {
                    // `format!("…` também termina em `t!("`: só vale `t!` solto.
                    let standalone = !before.ends_with(|c: char| c.is_alphanumeric() || c == '_');
                    before = chunk;
                    if !standalone {
                        continue;
                    }
                    let key = chunk.split('"').next().unwrap();
                    // Exemplos genéricos da documentação ("chave", "…").
                    if key == "chave" || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.') {
                        continue;
                    }
                    assert!(reference.contains_key(key), "{}: chave inexistente {key}", file.path().display());
                    checked += 1;
                }
            }
        }
        assert!(checked > 50, "só {checked} chaves encontradas: o padrão de busca mudou?");
    }

    #[test]
    fn finds_languages_by_tag() {
        assert_eq!(find("ptbr").unwrap().code, "ptbr");
        assert_eq!(find("pt-BR").unwrap().code, "ptbr");
        assert_eq!(find("pt_BR.UTF-8").unwrap().code, "ptbr");
        assert_eq!(find("pt-PT").unwrap().code, "ptbr");
        assert_eq!(find("EN-us").unwrap().code, "en");
        assert!(find("xx").is_none());
        assert!(find("").is_none());
        assert_eq!(parse_preference("auto").unwrap(), None);
        assert_eq!(parse_preference("en-GB").unwrap(), Some("en"));
        assert_eq!(parse_preference("PTBR").unwrap(), Some("ptbr"));
        assert!(parse_preference("klingon").is_err());
    }

    #[test]
    fn fills_placeholders_and_plurals() {
        let pt = lang("ptbr");
        let en = lang("en");
        assert_eq!(tr_in(en, "event.pulled", &[("count", &1)]), "1 new commit");
        assert_eq!(tr_in(en, "event.pulled", &[("count", &3)]), "3 new commits");
        assert_eq!(tr_in(pt, "event.pulled", &[("count", &1)]), "1 novo commit");
        assert_eq!(tr_in(pt, "event.pulled", &[("count", &3)]), "3 novos commits");
        assert_eq!(tr_in(en, "nao.existe", &[]), "nao.existe");
        assert_eq!(fill("{a} {{x}} {b}", &[("a", &"1")]), "1 {x} {b}");
    }
}
