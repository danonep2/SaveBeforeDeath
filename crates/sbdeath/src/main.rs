//! `sbdeath` — CLI do SaveBeforeDeath.
//!
//! Faz as mesmas ações da interface, no mesmo banco SQLite. Pode rodar com o
//! app aberto ou fechado: as gravações são transações e a sincronização de
//! cada repositório é reservada no banco, então os dois não se atropelam. O
//! app percebe as mudanças em até 2 segundos e atualiza a janela.

mod fmt;
mod system;
mod winpath;

use std::{
    io::{IsTerminal, Write},
    path::PathBuf,
    process::ExitCode,
};

use clap::{builder::PossibleValue, Arg, ArgAction, Command, CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum};
use sbd_core::{
    db::{self, Db},
    git, i18n, paths, remote,
    service::{self, CreateRepo, UpdateRepo},
    store::{self, EventKind, Repo, Status},
};
use sbd_core::t;
use serde_json::{json, Value};

// ───────────────────────── argumentos ─────────────────────────
//
// Os nomes dos comandos e opções são fixos; as descrições da ajuda vêm do
// catálogo de idioma (`cli.*` em `crates/sbd-core/locales`), aplicadas por
// [`localize`]: `cli.<comando>.about` e `cli.<comando>.arg.<id do argumento>`.

#[derive(Parser)]
#[command(name = "sbdeath", version)]
struct Cli {
    #[arg(long, global = true)]
    json: bool,

    #[arg(long, global = true, value_name = "PASTA")]
    data_dir: Option<PathBuf>,

    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    #[command(visible_alias = "ls")]
    List {
        #[arg(long, short, value_enum)]
        status: Option<StatusFilter>,
        #[arg(long, short = 'q')]
        search: Option<String>,
    },
    Offline,
    Show { repo: String },
    Inspect { url: String },
    Add {
        url: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        description: Option<String>,
        #[arg(long, short)]
        branch: Option<String>,
        #[arg(long)]
        path: Option<PathBuf>,
        #[arg(long, short, value_parser = parse_interval)]
        interval: Option<u64>,
        #[arg(long)]
        no_sync: bool,
    },
    Edit {
        repo: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        description: Option<String>,
        #[arg(long)]
        url: Option<String>,
        #[arg(long, short)]
        branch: Option<String>,
        #[arg(long, short, value_parser = parse_interval)]
        interval: Option<u64>,
    },
    Pause { repo: String },
    Resume { repo: String },
    Sync {
        repos: Vec<String>,
        #[arg(long, short, conflicts_with = "repos")]
        all: bool,
    },
    #[command(visible_alias = "rm")]
    Remove {
        repo: String,
        #[arg(long)]
        delete_files: bool,
        #[arg(long, short)]
        yes: bool,
    },
    Open {
        #[arg(required_unless_present_any = ["repos", "data"])]
        repo: Option<String>,
        #[arg(long, conflicts_with_all = ["repo", "data"])]
        repos: bool,
        #[arg(long, conflicts_with_all = ["repo", "repos"])]
        data: bool,
    },
    Path { repo: String },
    Activity {
        #[arg(long, short)]
        repo: Option<String>,
        #[arg(long, short, value_enum)]
        kind: Option<KindFilter>,
        #[arg(long, short = 'n', default_value_t = 20)]
        limit: usize,
    },
    Config {
        #[command(subcommand)]
        action: Option<ConfigCmd>,
    },
    Doctor {
        #[arg(long)]
        download: bool,
    },
    Gui,
    Lang {
        #[arg(value_name = "LANG")]
        language: Option<String>,
    },
    #[command(name = "__installer", hide = true)]
    Installer {
        #[command(subcommand)]
        action: InstallerCmd,
    },
}

#[derive(Subcommand)]
enum InstallerCmd {
    PathAdd {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    PathRemove {
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum ConfigCmd {
    Set { key: ConfigKey, value: String },
    Reset { key: ConfigKey },
}

#[derive(Clone, Copy)]
enum ConfigKey {
    ReposDir,
    CloseToTray,
    Autostart,
    AutoUpdate,
}

/// Feito à mão (e não com `derive`) para a descrição de cada chave vir do catálogo.
impl ValueEnum for ConfigKey {
    fn value_variants<'a>() -> &'a [Self] {
        &[ConfigKey::ReposDir, ConfigKey::CloseToTray, ConfigKey::Autostart, ConfigKey::AutoUpdate]
    }

    fn to_possible_value(&self) -> Option<PossibleValue> {
        let (name, help) = match self {
            ConfigKey::ReposDir => ("repos-dir", t!("cli.config_key.repos_dir")),
            ConfigKey::CloseToTray => ("close-to-tray", t!("cli.config_key.close_to_tray")),
            ConfigKey::Autostart => ("autostart", t!("cli.config_key.autostart")),
            ConfigKey::AutoUpdate => ("auto-update", t!("cli.config_key.auto_update")),
        };
        Some(PossibleValue::new(name).help(help))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum StatusFilter {
    Online,
    Offline,
    Error,
    Paused,
    Syncing,
    Pending,
}

#[derive(Clone, Copy, ValueEnum)]
enum KindFilter {
    Added,
    Removed,
    Clone,
    Pull,
    Error,
    Offline,
}

impl From<KindFilter> for EventKind {
    fn from(k: KindFilter) -> Self {
        match k {
            KindFilter::Added => EventKind::Added,
            KindFilter::Removed => EventKind::Removed,
            KindFilter::Clone => EventKind::Clone,
            KindFilter::Pull => EventKind::Pull,
            KindFilter::Error => EventKind::Error,
            KindFilter::Offline => EventKind::Offline,
        }
    }
}

/// `15` / `15m` = minutos, `2h` = horas, `1d` = dias.
fn parse_interval(s: &str) -> Result<u64, String> {
    let s = s.trim().to_lowercase();
    let (num, mult) = match s.chars().last() {
        Some('m') => (&s[..s.len() - 1], 1),
        Some('h') => (&s[..s.len() - 1], 60),
        Some('d') => (&s[..s.len() - 1], 1440),
        _ => (s.as_str(), 1),
    };
    let n: u64 = num.trim().parse().map_err(|_| t!("cli.err.interval_format"))?;
    let total = n * mult;
    if total == 0 || total > service::MAX_INTERVAL_MINUTES {
        return Err(t!("cli.err.interval_range"));
    }
    Ok(total)
}

fn parse_bool(s: &str) -> Result<bool, Fail> {
    match s.trim().to_lowercase().as_str() {
        "on" | "true" | "1" | "sim" | "s" | "yes" | "y" => Ok(true),
        "off" | "false" | "0" | "não" | "nao" | "n" | "no" => Ok(false),
        _ => Err(Fail::usage(t!("cli.err.invalid_bool", value = s))),
    }
}

// ───────────────────────── erros e saída ─────────────────────────

struct Fail {
    code: u8,
    msg: String,
}

impl Fail {
    fn usage(msg: impl Into<String>) -> Self {
        Fail { code: 2, msg: msg.into() }
    }
}

impl From<String> for Fail {
    fn from(msg: String) -> Self {
        Fail { code: 1, msg }
    }
}
impl From<&str> for Fail {
    fn from(msg: &str) -> Self {
        Fail { code: 1, msg: msg.into() }
    }
}
impl From<db::Error> for Fail {
    fn from(e: db::Error) -> Self {
        Fail { code: 1, msg: e.0 }
    }
}

const EXIT_NO_GIT: u8 = 3;
const EXIT_SYNC_FAILED: u8 = 4;

type CliResult = Result<(), Fail>;

fn print_json(v: &impl serde::Serialize) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_else(|_| "null".into()));
}

/// Repositório em JSON com o campo `health` (a situação que a interface mostra).
fn repo_json(r: &Repo) -> Value {
    let mut v = serde_json::to_value(r).unwrap_or(Value::Null);
    v["health"] = json!(fmt::health(r).0);
    v
}

// ───────────────────────── contexto ─────────────────────────

struct Ctx {
    db: Db,
    data_dir: PathBuf,
    default_repos_dir: PathBuf,
    owner: String,
    json: bool,
}

impl Ctx {
    async fn repos(&self) -> Result<Vec<Repo>, Fail> {
        Ok(service::list_repos(&self.db).await?)
    }

    async fn find(&self, query: &str) -> Result<Repo, Fail> {
        resolve(&self.repos().await?, query).cloned()
    }

    async fn repos_dir(&self) -> Result<PathBuf, Fail> {
        Ok(service::repos_dir(&self.db, &self.default_repos_dir).await?)
    }
}

/// Acha um repositório por id, nome (sem diferenciar maiúsculas), nome da
/// pasta, começo do id ou parte do nome, nessa ordem. Se mais de um combinar,
/// pede para ser mais específico.
fn resolve<'a>(repos: &'a [Repo], query: &str) -> Result<&'a Repo, Fail> {
    let q = query.trim();
    let ql = q.to_lowercase();
    let slug = store::slug(q);
    let tiers: [&dyn Fn(&Repo) -> bool; 5] = [
        &|r| r.id == q,
        &|r| r.name.to_lowercase() == ql,
        &|r| store::slug(&r.name) == slug || PathBuf::from(&r.path).file_name().is_some_and(|f| f.to_string_lossy().to_lowercase() == ql),
        &|r| q.len() >= 4 && r.id.starts_with(&ql),
        &|r| !ql.is_empty() && r.name.to_lowercase().contains(&ql),
    ];
    for matches in tiers {
        let found: Vec<&Repo> = repos.iter().filter(|r| matches(r)).collect();
        match found.len() {
            0 => continue,
            1 => return Ok(found[0]),
            _ => {
                let list = found.iter().map(|r| format!("  {}  {}", fmt::short_id(&r.id), r.name)).collect::<Vec<_>>();
                return Err(format!("{}\n{}", t!("cli.err.ambiguous", query = q), list.join("\n")).into());
            }
        }
    }
    Err(t!("cli.err.not_found", query = q).into())
}

async fn ensure_git() -> CliResult {
    if git::check().await.is_some() {
        return Ok(());
    }
    Err(Fail {
        code: EXIT_NO_GIT,
        msg: t!("cli.err.no_git", url = git::DOWNLOAD_URL),
    })
}

// ───────────────────────── main ─────────────────────────

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    // O idioma vem antes da leitura dos argumentos: a ajuda já sai traduzida.
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let data_dir = data_dir_arg(&args).unwrap_or_else(paths::data_dir);
    i18n::apply(db::read_language(&data_dir).as_deref());

    let matches = localize(Cli::command(), "cli").get_matches_from(args);
    let cli = Cli::from_arg_matches(&matches).unwrap_or_else(|e| e.exit());
    match run(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(f) => {
            if !f.msg.is_empty() {
                eprintln!("{}", t!("cli.error_prefix", message = f.msg));
            }
            ExitCode::from(f.code)
        }
    }
}

/// `--data-dir PASTA` / `--data-dir=PASTA`, lido antes do clap (veja `main`).
fn data_dir_arg(args: &[std::ffi::OsString]) -> Option<PathBuf> {
    let mut it = args.iter().skip(1).map(|a| a.to_string_lossy().into_owned());
    while let Some(a) = it.next() {
        if a == "--" {
            break;
        }
        if a == "--data-dir" {
            return it.next().map(PathBuf::from);
        }
        if let Some(v) = a.strip_prefix("--data-dir=") {
            return Some(PathBuf::from(v));
        }
    }
    None
}

/// Aplica as descrições do catálogo de idioma a um comando e aos seus
/// subcomandos: `<caminho>.about`, `<caminho>.after_help`,
/// `<caminho>.arg.<id>` e `<caminho>.value.<id>` (o nome do valor, ex.: `<PASTA>`).
/// Os nomes dos comandos e das opções não mudam.
fn localize(cmd: Command, path: &str) -> Command {
    let key = |s: &str| format!("{path}.{s}");
    let opt = |k: String| i18n::has(&k).then(|| i18n::tr(&k, &[]));
    let mut cmd = cmd;
    if let Some(about) = opt(key("about")) {
        cmd = cmd.about(about);
    }
    if let Some(after) = opt(key("after_help")) {
        cmd = cmd.after_help(after);
    }
    cmd = cmd.mut_args(|a| {
        let id = a.get_id().to_string();
        let mut a = a;
        if let Some(help) = opt(key(&format!("arg.{id}"))) {
            a = a.help(help);
        }
        if let Some(v) = opt(key(&format!("value.{id}"))) {
            a = a.value_name(v);
        }
        if a.is_global_set() {
            a = a.display_order(900); // as globais vão para o fim da lista, antes de -h/-V
        }
        let heading = if a.is_positional() { t!("cli.heading.arguments") } else { t!("cli.heading.options") };
        a.help_heading(heading)
    });
    // -h/--help e -V/--version do próprio clap, com o texto traduzido.
    cmd = cmd.disable_help_flag(true).arg(
        Arg::new("help").short('h').long("help").action(ArgAction::Help).help(t!("cli.help")).help_heading(t!("cli.heading.options")).display_order(1000),
    );
    if cmd.get_version().is_some() {
        cmd = cmd.disable_version_flag(true).arg(
            Arg::new("version")
                .short('V')
                .long("version")
                .action(ArgAction::Version)
                .help(t!("cli.version"))
                .help_heading(t!("cli.heading.options"))
                .display_order(1001),
        );
    }
    cmd = cmd
        .subcommand_help_heading(t!("cli.heading.commands"))
        .help_template(format!(
            "{{before-help}}{{about-with-newline}}\n{} {{usage}}\n\n{{all-args}}{{after-help}}",
            t!("cli.heading.usage")
        ));
    let subs: Vec<String> = cmd.get_subcommands().map(|s| s.get_name().to_string()).collect();
    for name in subs {
        let sub_path = format!("{path}.{}", name.replace('-', "_"));
        cmd = cmd.mut_subcommand(&name, |s| localize(s, &sub_path));
    }
    cmd
}

async fn run(cli: Cli) -> CliResult {
    // `doctor` e `gui` funcionam mesmo se o banco não abrir.
    let data_dir = cli.data_dir.clone().unwrap_or_else(paths::data_dir);
    match &cli.cmd {
        Cmd::Doctor { download } => return doctor(&data_dir, *download, cli.json).await,
        // O instalador não deve criar pasta de dados nem banco.
        Cmd::Installer { action } => return installer(action),
        Cmd::Lang { language: None } => return show_language(&data_dir, cli.json),
        Cmd::Gui => {
            let exe = system::launch_gui()?;
            if !cli.json {
                println!("{}", t!("cli.opening", target = exe.display()));
            }
            return Ok(());
        }
        _ => {}
    }

    let db = Db::open(&data_dir)?;
    let ctx = Ctx {
        db,
        default_repos_dir: paths::default_repos_dir(&data_dir),
        data_dir,
        owner: service::new_owner("cli"),
        json: cli.json,
    };

    match cli.cmd {
        Cmd::List { status, search } => list(&ctx, status, search).await,
        Cmd::Offline => list(&ctx, Some(StatusFilter::Offline), None).await,
        Cmd::Show { repo } => show(&ctx, &repo).await,
        Cmd::Inspect { url } => inspect(&ctx, &url).await,
        Cmd::Add { url, name, description, branch, path, interval, no_sync } => {
            let input = CreateRepo {
                url,
                name,
                description,
                branch,
                path: path.map(|p| p.display().to_string()),
                parent_dir: None,
                interval_minutes: interval,
            };
            add(&ctx, input, no_sync).await
        }
        Cmd::Edit { repo, name, description, url, branch, interval } => {
            let input = UpdateRepo { name, description, url, branch, interval_minutes: interval, paused: None };
            if input.name.is_none()
                && input.description.is_none()
                && input.url.is_none()
                && input.branch.is_none()
                && input.interval_minutes.is_none()
            {
                return Err(Fail::usage(t!("cli.err.nothing_to_edit")));
            }
            edit(&ctx, &repo, input, t!("cli.done.updated")).await
        }
        Cmd::Pause { repo } => {
            edit(&ctx, &repo, UpdateRepo { paused: Some(true), ..Default::default() }, t!("cli.done.paused")).await
        }
        Cmd::Resume { repo } => {
            edit(&ctx, &repo, UpdateRepo { paused: Some(false), ..Default::default() }, t!("cli.done.resumed")).await
        }
        Cmd::Lang { language: Some(language) } => set_language(&ctx, &language).await,
        Cmd::Sync { repos, all } => sync(&ctx, repos, all).await,
        Cmd::Remove { repo, delete_files, yes } => remove(&ctx, &repo, delete_files, yes).await,
        Cmd::Open { repo, repos, data } => open(&ctx, repo, repos, data).await,
        Cmd::Path { repo } => {
            let r = ctx.find(&repo).await?;
            if ctx.json {
                print_json(&json!({ "path": r.path }));
            } else {
                println!("{}", r.path);
            }
            Ok(())
        }
        Cmd::Activity { repo, kind, limit } => activity(&ctx, repo, kind, limit).await,
        Cmd::Config { action } => config(&ctx, action).await,
        Cmd::Doctor { .. } | Cmd::Gui | Cmd::Installer { .. } | Cmd::Lang { language: None } => unreachable!(),
    }
}

// ───────────────────────── comandos ─────────────────────────

async fn list(ctx: &Ctx, status: Option<StatusFilter>, search: Option<String>) -> CliResult {
    let q = search.unwrap_or_default().trim().to_lowercase();
    let repos: Vec<Repo> = ctx
        .repos()
        .await?
        .into_iter()
        .filter(|r| match status {
            None => true,
            // Mesmos filtros da interface.
            Some(StatusFilter::Online) => r.remote_online == Some(true),
            Some(StatusFilter::Offline) => r.remote_online == Some(false),
            Some(StatusFilter::Error) => fmt::health(r).0 == "error",
            Some(StatusFilter::Paused) => r.paused,
            Some(StatusFilter::Syncing) => r.status == Status::Syncing,
            Some(StatusFilter::Pending) => fmt::health(r).0 == "pending",
        })
        .filter(|r| {
            q.is_empty()
                || [Some(&r.name), Some(&r.url), r.branch.as_ref(), r.current_branch.as_ref(), r.last_commit.as_ref().map(|c| &c.message)]
                    .into_iter()
                    .flatten()
                    .any(|v| v.to_lowercase().contains(&q))
        })
        .collect();

    if ctx.json {
        print_json(&repos.iter().map(repo_json).collect::<Vec<_>>());
        return Ok(());
    }
    if repos.is_empty() {
        let any = !ctx.repos().await?.is_empty();
        println!(
            "{}",
            if any { t!("cli.list.empty_filter") } else { t!("cli.list.empty") }
        );
        return Ok(());
    }
    let rows: Vec<Vec<String>> = repos
        .iter()
        .map(|r| {
            let commit = r
                .last_commit
                .as_ref()
                .map(|c| format!("{} {}", c.short_hash, fmt::truncate(&c.message, 40)))
                .unwrap_or_else(|| "—".into());
            vec![
                r.name.clone(),
                fmt::health(r).1,
                r.current_branch.clone().or(r.branch.clone()).unwrap_or_else(|| "—".into()),
                commit,
                fmt::ago(r.last_sync),
                fmt::short_id(&r.id).to_string(),
            ]
        })
        .collect();
    let headers = [
        t!("cli.list.col.name"),
        t!("cli.list.col.health"),
        "BRANCH".into(),
        t!("cli.list.col.last_commit"),
        t!("cli.list.col.synced"),
        "ID".into(),
    ];
    println!("{}", fmt::table(&headers, &rows));
    Ok(())
}

async fn show(ctx: &Ctx, query: &str) -> CliResult {
    let r = ctx.find(query).await?;
    let events = {
        let id = r.id.clone();
        ctx.db.call(move |c| db::query_activity(c, Some(&id), None, 5)).await?
    };
    if ctx.json {
        let mut v = repo_json(&r);
        v["activity"] = events_json(&events);
        print_json(&v);
        return Ok(());
    }

    let mut pairs: Vec<(String, String)> = vec![("ID".into(), r.id.clone()), ("URL".into(), r.url.clone())];
    if let Some(d) = &r.description {
        pairs.push((t!("drawer.description"), d.clone()));
    }
    let branch = match (&r.current_branch, &r.branch) {
        (Some(cur), Some(cfg)) if cur != cfg => t!("cli.show.branch_configured", branch = cur, configured = cfg),
        (Some(cur), None) => format!("{cur} ({})", t!("common.remote_default")),
        (cur, cfg) => cur.clone().or(cfg.clone()).unwrap_or_else(|| t!("common.remote_default")),
    };
    pairs.push((t!("drawer.branch"), branch));
    pairs.push((t!("cli.show.folder"), r.path.clone()));
    let interval = fmt::interval(r.interval_minutes);
    pairs.push((
        t!("form.interval"),
        if r.paused { format!("{interval} ({})", t!("health.paused").to_lowercase()) } else { interval },
    ));
    if let Some(c) = &r.last_commit {
        let when = chrono::DateTime::parse_from_rfc3339(&c.date)
            .map(|d| fmt::ago(Some(d.with_timezone(&chrono::Utc))))
            .unwrap_or_else(|_| c.date.clone());
        pairs.push((t!("drawer.last_commit"), format!("{} {} — {}, {}", c.short_hash, fmt::truncate(&c.message, 60), c.author, when)));
    }
    pairs.push((
        t!("drawer.last_sync"),
        r.last_sync.map(|d| format!("{} ({})", fmt::ago(Some(d)), fmt::local(d))).unwrap_or_else(|| t!("time.never")),
    ));
    if !r.paused && r.status != Status::Syncing {
        let next = r.last_attempt.map(|t| t + chrono::Duration::minutes(r.interval_minutes as i64));
        let when = match next {
            Some(n) if n > chrono::Utc::now() => fmt::ago(Some(n)),
            _ => t!("cli.show.next_check"),
        };
        pairs.push((t!("cli.show.next"), when));
    }
    pairs.push((
        t!("drawer.remote"),
        match r.remote_online {
            Some(true) => t!("drawer.remote_ok"),
            Some(false) => t!("drawer.remote_down", time = fmt::ago(r.offline_since)),
            None => t!("drawer.remote_unknown"),
        },
    ));
    if let Some(e) = &r.last_error {
        pairs.push((t!("health.error"), git::first_line(e)));
    }
    pairs.push((t!("overview.pulled"), r.total_pulled.to_string()));
    pairs.push((t!("drawer.added"), fmt::local(r.created_at)));

    println!("{}  [{}]", r.name, fmt::health(&r).1);
    println!("{}", fmt::kv(&pairs));
    if !events.is_empty() {
        println!("\n  {}", t!("repos.recent_activity"));
        for e in events {
            println!("    {}  {}", fmt::local(e.at), e.text());
        }
    }
    Ok(())
}

async fn inspect(ctx: &Ctx, url: &str) -> CliResult {
    let url = url.trim();
    service::validate_url(url)?;
    ensure_git().await?;
    let info = remote::inspect(url).await;
    let registered = ctx.repos().await?.into_iter().find(|r| r.url == url).map(|r| r.name);
    if ctx.json {
        let mut v = serde_json::to_value(&info).unwrap_or_default();
        v["registered_as"] = json!(registered);
        print_json(&v);
        return Ok(());
    }
    print_remote(&info);
    if let Some(name) = registered {
        println!("\n  {}", t!("form.already_registered", name = format!("\"{name}\"")));
    }
    if !info.reachable {
        return Err(Fail { code: 1, msg: String::new() });
    }
    Ok(())
}

fn print_remote(info: &remote::RemoteInfo) {
    let title = info.full_name.clone().or(info.host.clone()).unwrap_or_else(|| info.name.clone());
    println!("{title}  [{}]", info.provider_label);
    let mut pairs: Vec<(String, String)> = Vec::new();
    if let Some(d) = &info.description {
        pairs.push((t!("drawer.description"), d.clone()));
    }
    let mut tags = Vec::new();
    match info.private {
        Some(true) => tags.push(t!("remote.private").to_lowercase()),
        Some(false) => tags.push(t!("remote.public").to_lowercase()),
        None => {}
    }
    if info.archived == Some(true) {
        tags.push(t!("remote.archived").to_lowercase());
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
    if !tags.is_empty() {
        pairs.push((t!("cli.inspect.details"), tags.join(" · ")));
    }
    if let Some(u) = &info.updated_at {
        let when = chrono::DateTime::parse_from_rfc3339(u).map(|d| fmt::ago(Some(d.with_timezone(&chrono::Utc)))).unwrap_or(u.clone());
        pairs.push((t!("cli.inspect.updated"), when));
    }
    if let Some(w) = &info.web_url {
        pairs.push((t!("cli.inspect.page"), w.clone()));
    }
    if info.reachable {
        let n = info.branches.len();
        let mut b = t!("cli.inspect.on_remote", count = n);
        if let Some(d) = &info.default_branch {
            b.push_str(&format!(" · {}", t!("remote.default_branch", branch = d)));
        }
        if n == 0 {
            b.push_str(&format!(" · {}", t!("remote.empty")));
        }
        pairs.push(("Branches".into(), b));
        if n > 0 {
            let mut shown: Vec<&str> = info.branches.iter().take(15).map(String::as_str).collect();
            if n > 15 {
                shown.push("…");
            }
            pairs.push((String::new(), shown.join(", ")));
        }
    } else {
        pairs.push((t!("cli.inspect.access"), info.error.clone().unwrap_or_else(|| t!("common.unknown_error"))));
    }
    println!("{}", fmt::kv(&pairs));
}

async fn add(ctx: &Ctx, mut input: CreateRepo, no_sync: bool) -> CliResult {
    let url = input.url.trim().to_string();
    service::validate_url(&url)?;
    ensure_git().await?;

    // Como na interface: consulta a origin para sugerir nome e descrição.
    if input.name.is_none() || input.description.is_none() {
        if !ctx.json {
            println!("{}", t!("cli.add.inspecting", url = url));
        }
        let info = remote::inspect(&url).await;
        if input.name.is_none() {
            input.name = Some(info.name.clone());
        }
        if input.description.is_none() {
            input.description = info.description.clone();
        }
        if !info.reachable && !ctx.json {
            let error = info.error.clone().unwrap_or_else(|| t!("common.unknown_error"));
            println!("{}", t!("cli.add.unreachable", error = error));
        }
    }

    let repo = service::create_repo(&ctx.db, ctx.default_repos_dir.clone(), input).await?;
    if !ctx.json {
        println!("✓ {}", t!("cli.add.done", name = repo.name, path = repo.path));
    }
    if no_sync {
        if ctx.json {
            print_json(&repo_json(&repo));
        } else {
            println!("{}", t!("cli.add.no_sync", id = fmt::short_id(&repo.id)));
        }
        return Ok(());
    }
    let results = run_syncs(ctx, vec![repo]).await;
    finish_syncs(ctx, results)
}

async fn edit(ctx: &Ctx, query: &str, input: UpdateRepo, verb: String) -> CliResult {
    let r = ctx.find(query).await?;
    let updated = service::update_repo(&ctx.db, r.id, input).await?;
    if ctx.json {
        print_json(&repo_json(&updated));
    } else {
        println!("✓ {verb}: {}", updated.name);
    }
    Ok(())
}

async fn remove(ctx: &Ctx, query: &str, delete_files: bool, yes: bool) -> CliResult {
    let r = ctx.find(query).await?;
    if !yes {
        if !std::io::stdin().is_terminal() {
            return Err(Fail::usage(t!("cli.remove.need_yes")));
        }
        let what = if delete_files {
            t!("cli.remove.ask_delete", name = r.name, path = r.path)
        } else {
            t!("cli.remove.ask_keep", name = r.name, path = r.path)
        };
        print!("{what} ");
        let _ = std::io::stdout().flush();
        let mut answer = String::new();
        std::io::stdin().read_line(&mut answer).map_err(|e| e.to_string())?;
        if !matches!(answer.trim().to_lowercase().as_str(), "s" | "sim" | "y" | "yes") {
            println!("{}", t!("cli.remove.cancelled"));
            return Ok(());
        }
    }
    let (removed, files_deleted) = service::delete_repo(&ctx.db, r.id, delete_files).await?;
    if ctx.json {
        print_json(&json!({ "removed": repo_json(&removed), "files_deleted": files_deleted }));
        return Ok(());
    }
    println!("✓ {}", t!("cli.remove.done", name = removed.name));
    if delete_files {
        if files_deleted {
            println!("  {}", t!("cli.remove.folder_deleted", path = removed.path));
        } else {
            println!("  {}", t!("cli.remove.folder_kept", path = removed.path));
        }
    }
    Ok(())
}

async fn open(ctx: &Ctx, repo: Option<String>, repos: bool, data: bool) -> CliResult {
    let path = if repos {
        ctx.repos_dir().await?
    } else if data {
        ctx.data_dir.clone()
    } else {
        PathBuf::from(ctx.find(repo.as_deref().unwrap_or_default()).await?.path)
    };
    if !path.exists() {
        return Err(t!("cli.err.folder_missing", path = path.display()).into());
    }
    system::open(&path.display().to_string())?;
    if ctx.json {
        print_json(&json!({ "opened": path }));
    }
    Ok(())
}

async fn activity(ctx: &Ctx, repo: Option<String>, kind: Option<KindFilter>, limit: usize) -> CliResult {
    let repo_id = match repo {
        Some(q) => Some(ctx.find(&q).await?.id),
        None => None,
    };
    let kind = kind.map(EventKind::from);
    let events = ctx.db.call(move |c| db::query_activity(c, repo_id.as_deref(), kind, limit.max(1))).await?;
    if ctx.json {
        print_json(&events_json(&events));
        return Ok(());
    }
    if events.is_empty() {
        println!("{}", t!("activity.empty"));
        return Ok(());
    }
    let rows: Vec<Vec<String>> = events
        .iter()
        .map(|e| vec![fmt::local(e.at), e.kind.as_str().to_string(), e.repo_name.clone(), fmt::truncate(&e.text(), 80)])
        .collect();
    let headers = [
        t!("cli.activity.col.when"),
        t!("cli.activity.col.kind"),
        t!("cli.activity.col.repo"),
        t!("cli.activity.col.message"),
    ];
    println!("{}", fmt::table(&headers, &rows));
    Ok(())
}

// ───────────────────────── sincronização ─────────────────────────

#[allow(clippy::large_enum_variant)] // poucos itens, vida curta
enum SyncResult {
    /// Sincronizou; `event` é o que foi registrado na atividade (se houve mudança).
    Done { after: Repo, event: Option<sbd_core::store::Event> },
    /// Outro processo (o app, por exemplo) já está sincronizando.
    Busy(Repo),
    /// Removido ou reserva perdida no meio do caminho.
    Gone(Repo),
    Failed(Repo, String),
}

async fn sync(ctx: &Ctx, queries: Vec<String>, all: bool) -> CliResult {
    let repos = ctx.repos().await?;
    let targets: Vec<Repo> = if all {
        repos.into_iter().filter(|r| !r.paused).collect()
    } else if queries.is_empty() {
        return Err(Fail::usage(t!("cli.sync.need_repos")));
    } else {
        let mut out: Vec<Repo> = Vec::new();
        for q in &queries {
            let r = resolve(&repos, q)?;
            if !out.iter().any(|o| o.id == r.id) {
                out.push(r.clone());
            }
        }
        out
    };
    if targets.is_empty() {
        if !ctx.json {
            println!("{}", t!("cli.sync.nothing"));
        } else {
            print_json(&Vec::<Value>::new());
        }
        return Ok(());
    }
    ensure_git().await?;
    let results = run_syncs(ctx, targets).await;
    finish_syncs(ctx, results)
}

/// Sincroniza em paralelo e mostra cada resultado assim que termina.
async fn run_syncs(ctx: &Ctx, repos: Vec<Repo>) -> Vec<SyncResult> {
    let mut set = tokio::task::JoinSet::new();
    for repo in repos {
        let (db, owner, quiet) = (ctx.db.clone(), ctx.owner.clone(), ctx.json);
        set.spawn(async move {
            let claimed = match service::claim_sync(&db, &repo.id, &owner).await {
                Ok(Some(c)) => c,
                Ok(None) => {
                    let exists = db.call({
                        let id = repo.id.clone();
                        move |c| db::get_repo(c, &id)
                    });
                    return match exists.await {
                        Ok(Some(_)) => SyncResult::Busy(repo),
                        _ => SyncResult::Gone(repo),
                    };
                }
                Err(e) => return SyncResult::Failed(repo, e),
            };
            if !quiet {
                let what = if claimed.last_commit.is_none() { t!("cli.sync.cloning") } else { t!("cli.sync.syncing") };
                println!("→ {}: {what}", repo.name);
            }
            match service::run_claimed_sync(&db, claimed, &owner).await {
                Ok(Some((after, event))) => SyncResult::Done { after, event },
                Ok(None) => SyncResult::Gone(repo),
                Err(e) => SyncResult::Failed(repo, e),
            }
        });
    }
    let mut results = Vec::new();
    while let Some(joined) = set.join_next().await {
        let Ok(result) = joined else { continue };
        if !ctx.json {
            println!("{}", describe(&result));
        }
        results.push(result);
    }
    results
}

fn describe(result: &SyncResult) -> String {
    match result {
        SyncResult::Done { after, event } => match after.status {
            Status::Ok => {
                // Mesmo texto que aparece na atividade da interface.
                let what = event.as_ref().map(|e| e.text()).unwrap_or_else(|| t!("cli.sync.up_to_date"));
                format!("✓ {}: {what}", after.name)
            }
            Status::Offline => format!(
                "✗ {}: {}",
                after.name,
                t!("event.offline", detail = git::first_line(after.last_error.as_deref().unwrap_or_default()))
            ),
            _ => format!(
                "✗ {}: {} — {}",
                after.name,
                t!("health.error").to_lowercase(),
                git::first_line(after.last_error.as_deref().unwrap_or_default())
            ),
        },
        SyncResult::Busy(r) => format!("⋯ {}: {}", r.name, t!("cli.sync.busy")),
        SyncResult::Gone(r) => format!("✗ {}: {}", r.name, t!("cli.sync.gone")),
        SyncResult::Failed(r, e) => format!("✗ {}: {e}", r.name),
    }
}

fn finish_syncs(ctx: &Ctx, results: Vec<SyncResult>) -> CliResult {
    let failed = results.iter().any(|r| match r {
        SyncResult::Done { after, .. } => after.status != Status::Ok,
        SyncResult::Busy(_) => false,
        SyncResult::Gone(_) | SyncResult::Failed(..) => true,
    });
    if ctx.json {
        let out: Vec<Value> = results
            .iter()
            .map(|r| match r {
                SyncResult::Done { after, event } => json!({
                    "id": after.id, "name": after.name,
                    "result": after.status.as_str(),
                    "pulled": after.last_pulled,
                    "cloned": event.as_ref().is_some_and(|e| matches!(e.kind, EventKind::Clone)),
                    "message": event.as_ref().map(|e| e.text()),
                    "error": after.last_error,
                    "repo": repo_json(after),
                }),
                SyncResult::Busy(r) => json!({ "id": r.id, "name": r.name, "result": "busy" }),
                SyncResult::Gone(r) => json!({ "id": r.id, "name": r.name, "result": "gone" }),
                SyncResult::Failed(r, e) => json!({ "id": r.id, "name": r.name, "result": "error", "error": e }),
            })
            .collect();
        print_json(&out);
    }
    if failed {
        Err(Fail { code: EXIT_SYNC_FAILED, msg: String::new() })
    } else {
        Ok(())
    }
}

// ───────────────────────── configurações ─────────────────────────

async fn config(ctx: &Ctx, action: Option<ConfigCmd>) -> CliResult {
    match action {
        None => show_config(ctx).await,
        Some(ConfigCmd::Set { key, value }) => {
            match key {
                ConfigKey::ReposDir => {
                    if value.trim().is_empty() {
                        return Err(Fail::usage(t!("cli.config.use_reset")));
                    }
                    let abs = std::path::absolute(value.trim()).map_err(|e| e.to_string())?;
                    service::set_repos_dir(&ctx.db, &abs.display().to_string()).await?;
                }
                ConfigKey::CloseToTray => service::set_close_to_tray(&ctx.db, parse_bool(&value)?).await?,
                ConfigKey::Autostart => system::set_autostart(parse_bool(&value)?)?,
                ConfigKey::AutoUpdate => service::set_auto_update(&ctx.db, parse_bool(&value)?).await?,
            }
            show_config(ctx).await
        }
        Some(ConfigCmd::Reset { key }) => {
            match key {
                ConfigKey::ReposDir => service::set_repos_dir(&ctx.db, "").await?,
                ConfigKey::CloseToTray => service::set_close_to_tray(&ctx.db, true).await?,
                ConfigKey::Autostart => system::set_autostart(false)?,
                ConfigKey::AutoUpdate => service::set_auto_update(&ctx.db, true).await?,
            }
            show_config(ctx).await
        }
    }
}

async fn show_config(ctx: &Ctx) -> CliResult {
    let settings = ctx.db.call(|c| db::settings(c)).await?;
    let repos_dir = ctx.repos_dir().await?;
    let autostart = system::autostart_enabled().ok();
    if ctx.json {
        print_json(&json!({
            "repos_dir": repos_dir,
            "repos_dir_is_default": settings.repos_dir.is_none(),
            "close_to_tray": settings.close_to_tray,
            "autostart": autostart,
            "auto_update": settings.auto_update,
            "language": settings.language,
            "data_dir": ctx.data_dir,
            "db_path": ctx.db.path,
        }));
        return Ok(());
    }
    let yes_no = |b: bool| if b { t!("common.yes") } else { t!("common.no") };
    let default = if settings.repos_dir.is_none() { format!(" ({})", t!("common.default")) } else { String::new() };
    println!(
        "{}",
        fmt::kv(&[
            ("repos-dir".to_string(), format!("{}{default}", repos_dir.display())),
            ("close-to-tray".into(), yes_no(settings.close_to_tray)),
            ("autostart".into(), autostart.map(yes_no).unwrap_or_else(|| t!("common.unknown"))),
            ("auto-update".into(), yes_no(settings.auto_update)),
            ("lang".into(), language_label(settings.language.as_deref())),
            (t!("cli.config.data_dir"), ctx.data_dir.display().to_string()),
            (t!("cli.config.db"), ctx.db.path.display().to_string()),
        ])
    );
    Ok(())
}

// ───────────────────────── idioma ─────────────────────────

/// "English (en)" ou "automático: English (en)".
fn language_label(preference: Option<&str>) -> String {
    let l = i18n::resolve(preference);
    let name = format!("{} ({})", l.name, l.code);
    match preference {
        Some(_) => name,
        None => t!("cli.lang.auto_label", language = name),
    }
}

/// `sbdeath lang`: o idioma atual e os disponíveis. Não cria o banco.
fn show_language(data_dir: &std::path::Path, json_out: bool) -> CliResult {
    let preference = db::read_language(data_dir);
    let current = i18n::resolve(preference.as_deref());
    if json_out {
        print_json(&json!({
            "language": current.code,
            "preference": preference.as_deref().unwrap_or(i18n::AUTO),
            "available": i18n::LANGUAGES.iter().map(|l| json!({ "code": l.code, "name": l.name })).collect::<Vec<_>>(),
        }));
        return Ok(());
    }
    println!("{}", t!("cli.lang.current", language = language_label(preference.as_deref())));
    println!("\n{}", t!("cli.lang.available"));
    let mut rows = vec![vec![i18n::AUTO.to_string(), t!("cli.lang.auto_desc", language = i18n::system_language().name)]];
    rows.extend(i18n::LANGUAGES.iter().map(|l| vec![l.code.to_string(), l.name.to_string()]));
    for line in fmt::table(&["", ""], &rows).lines().skip(1) {
        println!("  {line}");
    }
    println!("\n{}", t!("cli.lang.hint"));
    Ok(())
}

/// `sbdeath lang <idioma>`: grava no banco (o app aberto troca junto).
async fn set_language(ctx: &Ctx, value: &str) -> CliResult {
    let code = i18n::parse_preference(value).map_err(Fail::usage)?;
    service::set_language(&ctx.db, code).await?;
    if ctx.json {
        print_json(&json!({ "language": i18n::current().code, "preference": code.unwrap_or(i18n::AUTO) }));
    } else {
        println!("✓ {}", t!("cli.lang.changed", language = language_label(code)));
    }
    Ok(())
}

/// Eventos em JSON, com `text` (no idioma atual) além dos campos gravados.
fn events_json(events: &[sbd_core::store::Event]) -> Value {
    Value::Array(
        events
            .iter()
            .map(|e| {
                let mut v = serde_json::to_value(e).unwrap_or(Value::Null);
                v["text"] = json!(e.text());
                v
            })
            .collect(),
    )
}

// ───────────────────────── doctor ─────────────────────────

async fn doctor(data_dir: &std::path::Path, download: bool, json_out: bool) -> CliResult {
    if download {
        system::open(git::DOWNLOAD_URL)?;
        if !json_out {
            println!("{}", t!("cli.opening", target = git::DOWNLOAD_URL));
        }
    }
    let git_version = git::check().await;
    let db = Db::open(data_dir);
    let (db_ok, repo_count, repos_dir) = match &db {
        Ok(db) => {
            let count = service::list_repos(db).await.map(|r| r.len()).ok();
            let dir = service::repos_dir(db, &paths::default_repos_dir(data_dir)).await.ok();
            (true, count, dir)
        }
        Err(_) => (false, None, None),
    };
    let gui = system::gui_exe();

    if json_out {
        print_json(&json!({
            "version": env!("CARGO_PKG_VERSION"),
            "git": git_version,
            "git_download_url": git::DOWNLOAD_URL,
            "data_dir": data_dir,
            "db_ok": db_ok,
            "db_error": db.as_ref().err().map(|e| e.0.clone()),
            "repos": repo_count,
            "repos_dir": repos_dir,
            "app": gui,
        }));
    } else {
        let ok = |b: bool| if b { "✓" } else { "✗" };
        println!("sbdeath {}", env!("CARGO_PKG_VERSION"));
        println!(
            "{}",
            fmt::kv(&[
                (
                    "Git".to_string(),
                    match &git_version {
                        Some(v) => format!("{} {v}", ok(true)),
                        None => format!("{} {}", ok(false), t!("cli.doctor.no_git", url = git::DOWNLOAD_URL)),
                    }
                ),
                (t!("cli.config.data_dir"), format!("{} {}", ok(data_dir.exists()), data_dir.display())),
                (
                    t!("cli.config.db"),
                    match &db {
                        Ok(db) => format!(
                            "{} {} ({})",
                            ok(true),
                            db.path.display(),
                            t!("cli.doctor.repos", count = repo_count.unwrap_or(0))
                        ),
                        Err(e) => format!("{} {e}", ok(false)),
                    }
                ),
                (
                    t!("settings.repos_dir"),
                    repos_dir
                        .map(|d| {
                            let note = if d.exists() { String::new() } else { format!(" ({})", t!("cli.doctor.created_on_clone")) };
                            format!("{} {}{note}", ok(true), d.display())
                        })
                        .unwrap_or_else(|| "—".into())
                ),
                (
                    t!("cli.doctor.app"),
                    gui.map(|p| format!("{} {}", ok(true), p.display()))
                        .unwrap_or_else(|| format!("{} {}", ok(false), t!("cli.doctor.app_missing")))
                ),
                ("lang".to_string(), i18n::current().code.to_string()),
            ])
        );
    }

    if git_version.is_none() {
        return Err(Fail { code: EXIT_NO_GIT, msg: String::new() });
    }
    if let Err(e) = db {
        return Err(e.into());
    }
    Ok(())
}

// ───────────────────────── instalador ─────────────────────────

fn installer(action: &InstallerCmd) -> CliResult {
    let here = || -> Result<PathBuf, Fail> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        Ok(exe.parent().ok_or_else(|| t!("cli.err.exe_dir"))?.to_path_buf())
    };
    let (dir, add) = match action {
        InstallerCmd::PathAdd { dir } => (dir.clone().map_or_else(here, Ok)?, true),
        InstallerCmd::PathRemove { dir } => (dir.clone().map_or_else(here, Ok)?, false),
    };
    let dir = dir.display().to_string();
    let changed = if add { winpath::add(&dir)? } else { winpath::remove(&dir)? };
    let what = match (add, changed) {
        (true, true) => t!("cli.installer.added"),
        (true, false) => t!("cli.installer.already"),
        (false, true) => t!("cli.installer.removed"),
        (false, false) => t!("cli.installer.absent"),
    };
    println!("PATH: {what} {dir}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intervals_parse() {
        assert_eq!(parse_interval("15").unwrap(), 15);
        assert_eq!(parse_interval("30m").unwrap(), 30);
        assert_eq!(parse_interval("2h").unwrap(), 120);
        assert_eq!(parse_interval("1D").unwrap(), 1440);
        assert!(parse_interval("0").is_err());
        assert!(parse_interval("8d").is_err());
        assert!(parse_interval("abc").is_err());
    }

    fn repo(id: &str, name: &str) -> Repo {
        let mut r = Repo::new(name.into(), "u".into(), None, format!("/x/{}", store::slug(name)), 15);
        r.id = id.into();
        r
    }

    #[test]
    fn resolves_by_id_name_slug_and_prefix() {
        let repos = vec![repo("aaaa1111-x", "Readme Pessoal"), repo("bbbb2222-y", "Teste Gitlab"), repo("aaaa3333-z", "outro")];
        assert_eq!(resolve(&repos, "bbbb2222-y").ok().unwrap().name, "Teste Gitlab");
        assert_eq!(resolve(&repos, "readme pessoal").ok().unwrap().id, "aaaa1111-x");
        assert_eq!(resolve(&repos, "teste-gitlab").ok().unwrap().id, "bbbb2222-y");
        assert_eq!(resolve(&repos, "bbbb").ok().unwrap().id, "bbbb2222-y");
        assert!(resolve(&repos, "aaaa").is_err(), "prefixo ambíguo");
        assert!(resolve(&repos, "aa").is_err(), "prefixo curto demais");
        assert!(resolve(&repos, "nada").is_err());
        assert_eq!(resolve(&repos, "readme").ok().unwrap().id, "aaaa1111-x", "parte do nome");
        assert!(resolve(&repos, "e").is_err(), "parte do nome ambígua");
    }
}
