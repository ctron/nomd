//! `nomd setup`: install nomd for the current user, or change an existing
//! installation. Every step compares with what is there and only changes
//! what differs.

use super::agent::{self, Agent, Scope};
use super::firewall::{self, Firewall};
use super::service::{self, Backend, Installed, Spec};
use super::{Prompt, find_on_path, program_exists};
use crate::client::{self, TokenState};
use anyhow::Context;
use clap::Args;
use nomd_common::config::{self as cfg, ClientConfig, ServerConfig};
use std::path::{Path, PathBuf};

#[derive(Args, Default)]
pub struct SetupArgs {
    /// Connect this computer to the nomd server at this URL, instead of
    /// running a server here
    #[arg(long, value_name = "URL")]
    connect: Option<String>,
    /// Only this computer can reach the server (listen on 127.0.0.1)
    #[arg(long, conflicts_with = "network")]
    local: bool,
    /// Other devices on the network can reach the server (listen on 0.0.0.0)
    #[arg(long)]
    network: bool,
    /// The server's port
    #[arg(long)]
    port: Option<u16>,
    /// Name of the initial user, or of the user to log this machine in as
    #[arg(long)]
    username: Option<String>,
    /// Set up a new server with the data of a backup (`nomd backup
    /// create`) instead of creating an initial user
    #[arg(long, value_name = "FILE", conflicts_with = "connect")]
    restore: Option<PathBuf>,
    /// Don't install the background service
    #[arg(long)]
    no_service: bool,
    /// Don't set up coding agents
    #[arg(long)]
    no_agents: bool,
    /// Accept the defaults instead of asking. Passwords are still asked for,
    /// or read as one line from stdin when it is not a terminal
    #[arg(short, long)]
    yes: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reach {
    Local,
    Network,
}

const DEFAULT_PORT: u16 = 8080;

/// Who can reach a server listening on `bind`, and its port.
fn parse_bind(bind: &str) -> (Reach, u16) {
    let (host, port) = bind.rsplit_once(':').unwrap_or((bind, ""));
    let reach = match host {
        "127.0.0.1" | "localhost" | "[::1]" => Reach::Local,
        _ => Reach::Network,
    };
    (reach, port.parse().unwrap_or(DEFAULT_PORT))
}

fn bind_for(reach: Reach, port: u16) -> String {
    match reach {
        Reach::Local => format!("127.0.0.1:{port}"),
        Reach::Network => format!("0.0.0.0:{port}"),
    }
}

fn public_url_for(reach: Reach, port: u16, hostname: &str) -> String {
    match reach {
        Reach::Local => format!("http://localhost:{port}"),
        Reach::Network => format!("http://{hostname}:{port}"),
    }
}

/// Set `bind` and `public_url` in a server config, keeping everything else
/// (comments included).
fn edit_server_config(text: &str, bind: &str, public_url: &str) -> anyhow::Result<String> {
    let mut doc: toml_edit::DocumentMut = text.parse().context("parsing the server config")?;
    if !doc.contains_key("server") {
        doc.insert("server", toml_edit::Item::Table(toml_edit::Table::new()));
    }
    for (key, value) in [("bind", bind), ("public_url", public_url)] {
        let item = &mut doc["server"][key];
        if item.as_str() != Some(value) {
            // keep the comment and formatting around the value
            match item.as_value_mut() {
                Some(v) => {
                    let decor = v.decor().clone();
                    *v = value.into();
                    *v.decor_mut() = decor;
                }
                None => *item = toml_edit::value(value),
            }
        }
    }
    Ok(doc.to_string())
}

fn port_free(port: u16) -> bool {
    std::net::TcpListener::bind(("0.0.0.0", port)).is_ok() && std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()
}

fn next_free_port(from: u16) -> Option<u16> {
    (from..from.saturating_add(100)).find(|p| port_free(*p))
}

fn section(title: &str) {
    println!("\n== {title}");
}

pub async fn run(config: Option<PathBuf>, args: SetupArgs) -> anyhow::Result<()> {
    let prompt = Prompt { yes: args.yes };
    let server_path = std::path::absolute(config.unwrap_or_else(cfg::user_server_config_path))?;
    let client_path = cfg::default_client_config_path();
    let backend = Backend::detect();

    // what is there already
    let server_found = server_path.exists();
    let installed = backend.as_ref().ok().and_then(|b| b.installed().ok().flatten());
    let (client_config, client_found) = cfg::load::<ClientConfig>(&client_path)?;
    if server_found || installed.is_some() || client_found {
        section("Current installation");
        if server_found {
            let (c, _) = super::read_server_config(&server_path)?;
            println!("Server config: {} (listens on {}, {})", server_path.display(), c.server.bind, c.server.public_url);
            println!("Data: {}", c.server.data_dir.display());
        }
        if let Some((path, _)) = &installed {
            println!("Service: {}", path.display());
        }
        if client_found && client_config.token.is_some() {
            println!("This computer reports to {} as \"{}\"", client_config.server_url, client::machine_name(&client_config));
        }
    }

    let connect = match &args.connect {
        Some(url) => Some(url.clone()),
        // server options or an existing server: set up the server
        None if server_found
            || installed.is_some()
            || args.local
            || args.network
            || args.port.is_some()
            || args.restore.is_some() =>
        {
            None
        }
        None if client_found && client_config.token.is_some() => {
            // a machine connected to a server elsewhere: keep it that way unless asked
            let i = prompt.choose(
                "What do you want to set up?",
                &[
                    &format!("Keep reporting to {}", client_config.server_url),
                    "Run a nomd server on this computer",
                ],
                0,
            )?;
            (i == 0).then(|| client_config.server_url.clone())
        }
        None => {
            let i = prompt.choose(
                "What do you want to set up?",
                &[
                    "Run the nomd server on this computer",
                    "Connect this computer to a nomd server running elsewhere",
                ],
                0,
            )?;
            if i == 1 { Some(prompt.text("Server URL:", None)?) } else { None }
        }
    };

    match connect {
        Some(url) => connect_machine(&prompt, &args, &client_path, url.trim_end_matches('/')).await,
        None => run_server(&prompt, &args, &server_path, &client_path, backend).await,
    }
}

/// Set up this computer to report to a server elsewhere.
async fn connect_machine(prompt: &Prompt, args: &SetupArgs, client_path: &Path, url: &str) -> anyhow::Result<()> {
    section("Logging in");
    login(prompt, args, client_path, url, None).await?;
    if !args.no_agents {
        setup_agents(prompt, &service::current_exe()?)?;
    }
    section("Done");
    println!("This computer reports to {url}. Open it in a browser to see your desk.");
    println!("Check the installation any time with `nomd doctor`.");
    Ok(())
}

async fn run_server(
    prompt: &Prompt,
    args: &SetupArgs,
    server_path: &Path,
    client_path: &Path,
    backend: anyhow::Result<Backend>,
) -> anyhow::Result<()> {
    // ---- server config
    section("Server");
    let existing = match std::fs::read_to_string(server_path) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e).with_context(|| format!("reading {}", server_path.display())),
    };
    let (current, _) = super::read_server_config(server_path)?;
    if let Some(file) = &args.restore {
        // check the backup and the target before changing anything
        nomd_server::backup::inspect(file)?;
        if let Some(db) = nomd_server::db::sqlite_file(&current.database_url()).filter(|f| f.exists()) {
            anyhow::bail!(
                "this server has data already ({}); `setup --restore` only sets up a new server. To replace \
                 its data, stop it and run `nomd backup restore --force {}`",
                db.display(),
                client::sh_quote(&file.display().to_string())
            );
        }
    }
    let (cur_reach, cur_port) = parse_bind(&current.server.bind);
    let hostname = client::hostname();
    let asked = args.local || args.network || args.port.is_some();
    let change = existing.is_none() || asked || prompt.confirm("Change the server settings?", false)?;

    let (reach, port) = if change {
        let reach = if args.local {
            Reach::Local
        } else if args.network {
            Reach::Network
        } else {
            let i = prompt.choose(
                "Who should be able to reach the server?",
                &["Only this computer", "Other devices on the network, too"],
                if cur_reach == Reach::Local { 0 } else { 1 },
            )?;
            if i == 0 { Reach::Local } else { Reach::Network }
        };
        let suggested = if existing.is_none() && !port_free(cur_port) {
            next_free_port(cur_port).unwrap_or(cur_port)
        } else {
            cur_port
        };
        let mut port = match args.port {
            Some(p) => p,
            None => prompt.port("Port:", suggested)?,
        };
        // the running server holds its own port
        let ours = existing.is_some() && port == cur_port && service::is_up(&current).await;
        if !ours && !port_free(port)
            && let Some(free) = next_free_port(port)
            && prompt.confirm(&format!("Port {port} is in use. Use port {free} instead?"), true)?
        {
            port = free;
        }
        (reach, port)
    } else {
        (cur_reach, cur_port)
    };

    let bind = bind_for(reach, port);
    let generated_before = public_url_for(cur_reach, cur_port, &hostname);
    let public_url = if existing.is_none() || current.server.public_url == generated_before {
        public_url_for(reach, port, &hostname)
    } else {
        if current.server.bind != bind {
            println!(
                "Keeping public_url = \"{}\", which you set yourself; change it in {} if needed.",
                current.server.public_url,
                server_path.display()
            );
        }
        current.server.public_url.clone()
    };

    let text = edit_server_config(existing.as_deref().unwrap_or(cfg::SERVER_TEMPLATE), &bind, &public_url)?;
    let config_changed = existing.as_deref() != Some(text.as_str());
    if config_changed {
        match &existing {
            Some(old) => {
                println!("Changes to {}:\n{}", server_path.display(), service::diff(old, &text));
                if !prompt.confirm("Write these changes?", true)? {
                    println!("Nothing changed.");
                    return Ok(());
                }
            }
            None => println!("Writing {}", server_path.display()),
        }
        super::write_private(server_path, &text)?;
    } else {
        println!("Server config: {} (unchanged)", server_path.display());
    }
    let (config, _) = super::read_server_config(server_path)?;
    println!("Data directory: {}", config.server.data_dir.display());

    // ---- data from a backup
    if let Some(file) = &args.restore {
        section("Restoring the backup");
        let manifest = super::backup::restore(&config, file, false).await?;
        super::backup::describe(&manifest);
        println!("Restored into {}.", config.server.data_dir.display());
    }

    // ---- initial user
    let db = super::open_db(&config).await?;
    let mut credentials = None;
    if nomd_server::service::users::count(&db).await? == 0 {
        section("Initial user");
        println!("Create the user for the web UI.");
        let default_user = std::env::var("USER").ok();
        let username = match &args.username {
            Some(u) => u.clone(),
            None => prompt.text("Username:", default_user.as_deref())?,
        };
        let password = prompt.password("Password:", true)?;
        nomd_server::service::users::create(&db, &username, &password).await?;
        println!("Created user {username}.");
        credentials = Some((username, password));
    }
    db.close().await.ok();

    // ---- binary
    let exe = install_binary(prompt)?;

    // ---- service
    let running = match backend {
        Err(e) => {
            section("Background service");
            println!("Not available: {e:#}");
            false
        }
        Ok(_) if args.no_service => false,
        Ok(backend) => setup_service(prompt, backend, &exe, server_path, &config, config_changed).await?,
    };
    if !running && !service::is_up(&config).await {
        section("Done");
        println!("Start the server with `nomd serve --config {}`,", client::sh_quote(&server_path.display().to_string()));
        println!("then run `nomd setup` again to log this computer in and set up the agents.");
        network_notes(reach, port, &exe);
        return Ok(());
    }

    // ---- this machine
    section("This computer");
    let url = if service::is_up_at(&config.server.public_url).await {
        config.server.public_url.clone()
    } else {
        service::local_url(&config)
    };
    login(prompt, args, client_path, &url, credentials).await?;

    // ---- agents
    if !args.no_agents {
        setup_agents(prompt, &exe)?;
    }

    // ---- summary
    section("Done");
    println!("Open {} in your browser.", config.server.public_url);
    network_notes(reach, port, &exe);
    println!();
    println!("Server config: {}", server_path.display());
    println!("Data:          {}", config.server.data_dir.display());
    println!("Service:       nomd service status | logs | restart");
    println!("Check things:  nomd doctor (and `nomd doctor --repair` to fix them)");
    println!("Change things: nomd setup");
    Ok(())
}

/// How to open the firewall, for a server on the network.
fn network_notes(reach: Reach, port: u16, exe: &Path) {
    if reach == Reach::Network {
        println!();
        print!("{}", firewall::instructions(Firewall::detect(), port, exe));
        println!("{}", firewall::PLAIN_HTTP_WARNING);
    }
}

/// Offer to copy the running binary to `~/.local/bin/nomd`, if it is not the
/// `nomd` on the PATH. Returns the binary to use from now on.
fn install_binary(prompt: &Prompt) -> anyhow::Result<PathBuf> {
    let exe = service::current_exe()?;
    let on_path = find_on_path("nomd");
    if on_path.as_deref() == Some(exe.as_path()) {
        return Ok(exe);
    }
    let home = directories::BaseDirs::new().context("cannot determine the home directory")?;
    let bin = home.home_dir().join(".local/bin");
    let target = bin.join("nomd");
    if target == exe {
        return Ok(exe);
    }
    section("Binary");
    let question = if target.exists() {
        format!("Replace {} with this binary ({})?", target.display(), exe.display())
    } else {
        format!("Install this binary as {}?", target.display())
    };
    if !prompt.confirm(&question, true)? {
        return Ok(exe);
    }
    std::fs::create_dir_all(&bin)?;
    let tmp = target.with_extension("nomd-tmp");
    std::fs::copy(&exe, &tmp).with_context(|| format!("copying to {}", tmp.display()))?;
    #[cfg(unix)]
    std::fs::set_permissions(&tmp, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
    std::fs::rename(&tmp, &target)?;
    println!("Installed {}", target.display());
    let bin_on_path = std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d == bin));
    if !bin_on_path {
        println!(
            "{} is not on your PATH. Add it, e.g. in ~/.profile or ~/.zshrc:\n  export PATH=\"$HOME/.local/bin:$PATH\"",
            bin.display()
        );
    } else if let Some(other) = find_on_path("nomd").filter(|p| *p != target) {
        println!("Note: `nomd` on your PATH is {}, which comes first.", other.display());
    }
    Ok(target)
}

/// Install or update the service; returns whether the server is running.
async fn setup_service(
    prompt: &Prompt,
    backend: Backend,
    exe: &Path,
    server_path: &Path,
    config: &ServerConfig,
    config_changed: bool,
) -> anyhow::Result<bool> {
    section("Background service");
    let spec = Spec {
        exe: exe.to_path_buf(),
        config: server_path.to_path_buf(),
    };
    let wanted = backend.render(&spec)?;
    let installed = backend.installed()?;
    let force = match &installed {
        None => {
            if !prompt.confirm("Install the background service (starts nomd now and whenever you log in)?", true)? {
                return Ok(false);
            }
            false
        }
        Some((path, old)) if *old != wanted => {
            println!("Changes to {}:\n{}", path.display(), service::diff(old, &wanted));
            if !prompt.confirm("Update the service?", true)? {
                return Ok(backend.running());
            }
            true
        }
        Some(_) => false,
    };
    let was_running = installed.is_some() && backend.running();
    match service::install(backend, &spec, force, true)? {
        Installed::Unchanged(path) => {
            println!("Service: {} (unchanged)", path.display());
            if config_changed && was_running {
                println!("Restarting the server for the new settings.");
                backend.restart()?;
            }
        }
        Installed::Written(path) => println!("Service: {}", path.display()),
    }
    service::wait_ready(backend, config).await?;
    println!("The server is running.");
    if backend == Backend::Systemd
        && let Some(h) = service::systemd::linger_hint()
    {
        println!("{h}");
    }
    Ok(true)
}

/// Log this computer in to `url`, unless its token already works there.
async fn login(
    prompt: &Prompt,
    args: &SetupArgs,
    client_path: &Path,
    url: &str,
    credentials: Option<(String, String)>,
) -> anyhow::Result<()> {
    let (config, _) = cfg::load::<ClientConfig>(client_path)?;
    if config.token.is_some() && config.server_url.trim_end_matches('/') == url {
        match client::Client::new(config.clone())?.check_token().await {
            TokenState::Valid { username } => {
                println!("This computer is logged in to {url} (user {username}).");
                return Ok(());
            }
            TokenState::Rejected => println!("The server no longer accepts this computer's token."),
            TokenState::Unreachable(e) => anyhow::bail!("cannot reach {url}: {e}"),
        }
    } else if config.token.is_some() {
        // the same server at a new address (e.g. another port) still knows the token
        let mut moved = config.clone();
        moved.server_url = url.to_string();
        if let TokenState::Valid { username } = client::Client::new(moved)?.check_token().await {
            super::login::set_server_url(client_path, url)?;
            println!(
                "This computer now reports to {url} instead of {} (user {username}).",
                config.server_url
            );
            return Ok(());
        }
        println!("This computer reports to {} now.", config.server_url);
        if !prompt.confirm(&format!("Log it in to {url} instead?"), true)? {
            return Ok(());
        }
    }
    let (username, password) = match credentials {
        Some(c) => c,
        None => {
            println!("Log this computer in to {url}, so the command line and the agents can use it.");
            let default_user = args.username.clone().or_else(|| std::env::var("USER").ok());
            let username = prompt.text("Username:", default_user.as_deref())?;
            (username, prompt.password("Password:", false)?)
        }
    };
    super::login::login(client_path, url, None, username, password).await
}

/// Set up the installed coding agents; repoint hooks calling a missing nomd.
fn setup_agents(prompt: &Prompt, exe: &Path) -> anyhow::Result<()> {
    // hooks call plain `nomd` if that is this binary
    let program = if find_on_path("nomd").as_deref() == Some(exe) {
        "nomd".to_string()
    } else {
        exe.display().to_string()
    };
    let mut first = true;
    for agent in Agent::ALL {
        if find_on_path(agent.name()).is_none() {
            continue;
        }
        if first {
            section("Coding agents");
            first = false;
        }
        let path = agent::hooks_path(agent, Scope::User)?;
        let programs = agent::hook_programs(agent, &path)?;
        if !programs.is_empty() {
            if programs.iter().all(|p| program_exists(p)) {
                println!("{}: set up ({})", agent.title(), path.display());
            } else if prompt.confirm(
                &format!("{}'s hooks call {}, which is missing. Point them to {program}?", agent.title(), programs.join(", ")),
                true,
            )? {
                agent::repoint_hooks(agent, &path, &program)?;
                if agent::mcp_program(agent).is_some_and(|p| !program_exists(&p)) {
                    agent::reregister_mcp(agent, std::slice::from_ref(&program))?;
                }
                println!("{}: updated {}", agent.title(), path.display());
            }
            continue;
        }
        if prompt.confirm(&format!("Set up {} to report its sessions to nomd?", agent.title()), true)? {
            let nomd = (program != "nomd").then(|| program.clone());
            agent::init(agent, None, Scope::User, true, nomd, false)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binds() {
        assert_eq!(parse_bind("127.0.0.1:8080"), (Reach::Local, 8080));
        assert_eq!(parse_bind("[::1]:6060"), (Reach::Local, 6060));
        assert_eq!(parse_bind("0.0.0.0:9000"), (Reach::Network, 9000));
        assert_eq!(parse_bind("[::]:9000"), (Reach::Network, 9000));
        assert_eq!(bind_for(Reach::Network, 9000), "0.0.0.0:9000");
        assert_eq!(public_url_for(Reach::Network, 9000, "box"), "http://box:9000");
    }

    #[test]
    fn edit_keeps_the_rest() {
        let text = edit_server_config(cfg::SERVER_TEMPLATE, "0.0.0.0:9000", "http://box:9000").unwrap();
        assert!(text.contains("bind = \"0.0.0.0:9000\""));
        assert!(text.contains("public_url = \"http://box:9000\""));
        assert!(text.contains("# Address to listen on"));
        assert!(text.contains("# data_dir = "));
        let c: ServerConfig = cfg::parse(Path::new("t"), &text).unwrap();
        assert_eq!(c.server.bind, "0.0.0.0:9000");
        assert_eq!(c.server.public_url, "http://box:9000");
        assert_eq!(c.auth, ServerConfig::default().auth);

        // unchanged values: the text stays as it is
        assert_eq!(edit_server_config(&text, "0.0.0.0:9000", "http://box:9000").unwrap(), text);

        // custom settings and a missing [server] section
        let mine = "# mine\n[log]\nlevel = \"debug\" # chatty\n";
        let text = edit_server_config(mine, "127.0.0.1:1", "http://localhost:1").unwrap();
        assert!(text.starts_with("# mine\n[log]\nlevel = \"debug\" # chatty\n"));
        assert!(text.contains("\n[server]\nbind = \"127.0.0.1:1\"\n"));
        let c: ServerConfig = cfg::parse(Path::new("t"), &text).unwrap();
        assert_eq!(c.server.bind, "127.0.0.1:1");
    }
}
