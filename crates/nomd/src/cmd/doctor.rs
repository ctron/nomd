//! `nomd doctor` (check the installation), with `--repair` also fix it.

use super::agent::{self, Agent, Scope};
use super::service::{self, Backend, Spec};
use super::{Prompt, find_on_path, program_exists};
use crate::client::{self, TokenState};
use nomd_common::config::{self as cfg, ClientConfig};
use std::path::PathBuf;

struct Report {
    fix: bool,
    prompt: Prompt,
    problems: usize,
    fixed: usize,
}

impl Report {
    fn ok(&self, msg: &str) {
        println!("  ok       {msg}");
    }

    fn info(&self, msg: &str) {
        println!("  info     {msg}");
    }

    /// Report a problem; returns whether to fix it (`--repair`, and confirmed).
    fn problem(&mut self, msg: &str, fix: Option<&str>) -> anyhow::Result<bool> {
        self.problems += 1;
        println!("  PROBLEM  {msg}");
        match fix {
            Some(question) if self.fix => self.prompt.confirm(question, true),
            Some(_) => Ok(false),
            None => Ok(false),
        }
    }

    fn fixed(&mut self, msg: &str) {
        self.fixed += 1;
        println!("  fixed    {msg}");
    }
}

pub async fn run(config: Option<PathBuf>, fix: bool, yes: bool) -> anyhow::Result<()> {
    let mut r = Report {
        fix,
        prompt: Prompt { yes },
        problems: 0,
        fixed: 0,
    };
    let exe = service::current_exe()?;

    // ---- service
    println!("Service");
    let backend = Backend::detect();
    let installed = match &backend {
        Ok(b) => b.installed()?,
        Err(e) => {
            r.info(&format!("not available: {e:#}"));
            None
        }
    };
    let mut server_path = config.clone();
    if let (Ok(backend), Some((path, text))) = (&backend, &installed) {
        let backend = *backend;
        r.ok(&format!("installed: {}", path.display()));
        match backend.parse(text) {
            None => {
                r.problem(
                    &format!("{} was not written by nomd", path.display()),
                    None,
                )?;
                r.info("replace it with `nomd service install --force`");
            }
            Some(spec) => {
                server_path.get_or_insert(spec.config.clone());
                check_service(&mut r, backend, spec, &exe).await?;
            }
        }
    } else if backend.is_ok() {
        r.info("not installed (`nomd setup` or `nomd service install`)");
    }

    // ---- server config
    println!("Server");
    let server_path = server_path.unwrap_or_else(cfg::user_server_config_path);
    if server_path.exists() {
        match super::read_server_config(&server_path) {
            Err(e) => {
                r.problem(&format!("{}: {e:#}", server_path.display()), None)?;
            }
            Ok((config, _)) => {
                r.ok(&format!("config: {}", server_path.display()));
                if let Some(w) = cfg::permission_warning(&server_path) {
                    r.problem(&w, None)?;
                }
                let dir = &config.server.data_dir;
                let probe = dir.join(".nomd-doctor");
                match std::fs::write(&probe, b"") {
                    Ok(()) => {
                        std::fs::remove_file(&probe).ok();
                        r.ok(&format!("data directory: {}", dir.display()));
                    }
                    Err(_) if !dir.exists() => r.info(&format!("data directory {} is created on the first start", dir.display())),
                    Err(e) => {
                        r.problem(&format!("data directory {} is not writable: {e}", dir.display()), None)?;
                    }
                }
            }
        }
    } else if installed.is_some() {
        // reported with the service
    } else {
        r.info("no server on this computer");
    }

    // ---- this machine
    println!("This computer");
    let client_path = cfg::default_client_config_path();
    let (client_config, found) = cfg::load::<ClientConfig>(&client_path)?;
    if !found || client_config.token.is_none() {
        r.info("not logged in to a server (`nomd setup` or `nomd login`)");
    } else {
        let url = client_config.server_url.clone();
        match client::Client::new(client_config.clone())?.check_token().await {
            TokenState::Valid { username } => r.ok(&format!("logged in to {url} as user {username}")),
            TokenState::Unreachable(e) => {
                r.problem(&format!("cannot reach {url}: {e}"), None)?;
                r.info("is the server running? (`nomd service status`, or `server_url` in the client config)");
            }
            TokenState::Rejected => {
                if r.problem(&format!("{url} rejects this computer's token"), Some("Log in again?"))? {
                    let username = r.prompt.text("Username:", std::env::var("USER").ok().as_deref())?;
                    let password = r.prompt.password("Password:", false)?;
                    super::login::login(&client_path, &url, None, username, password).await?;
                    r.fixed("logged in again");
                }
            }
        }
    }

    // ---- agents
    println!("Coding agents");
    let program = if find_on_path("nomd").as_deref() == Some(exe.as_path()) {
        "nomd".to_string()
    } else {
        exe.display().to_string()
    };
    let mut any = false;
    for agent in Agent::ALL {
        let path = agent::hooks_path(agent, Scope::User)?;
        let programs = agent::hook_programs(agent, &path).unwrap_or_default();
        if programs.is_empty() {
            continue;
        }
        any = true;
        let missing: Vec<&String> = programs.iter().filter(|p| !program_exists(p)).collect();
        if missing.is_empty() {
            r.ok(&format!("{}: hooks in {}", agent.title(), path.display()));
        } else if r.problem(
            &format!(
                "{}: the hooks in {} call {}, which is missing",
                agent.title(),
                path.display(),
                missing.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
            ),
            Some(&format!("Point them to {program}?")),
        )? {
            agent::repoint_hooks(agent, &path, &program)?;
            r.fixed(&format!("{}: hooks call {program}", agent.title()));
        }
        if let Some(mcp) = agent::mcp_program(agent) {
            if program_exists(&mcp) {
                r.ok(&format!("{}: MCP server", agent.title()));
            } else if r.problem(
                &format!("{}: the MCP server calls {mcp}, which is missing", agent.title()),
                Some(&format!("Register it again with {program}?")),
            )? {
                agent::reregister_mcp(agent, std::slice::from_ref(&program))?;
                r.fixed(&format!("{}: MCP server calls {program}", agent.title()));
            }
        }
    }
    if !any {
        r.info("no agent is set up to report to nomd (`nomd setup` or `nomd agent init`)");
    }

    println!();
    let open = r.problems - r.fixed;
    match (r.problems, open) {
        (0, _) => println!("No problems found."),
        (_, 0) => println!("Fixed {} problem(s).", r.fixed),
        _ if fix => anyhow::bail!("{open} problem(s) left"),
        _ => anyhow::bail!("{open} problem(s) found; `nomd doctor --repair` fixes what it can"),
    }
    Ok(())
}

async fn check_service(r: &mut Report, backend: Backend, spec: Spec, exe: &PathBuf) -> anyhow::Result<()> {
    let mut wanted = spec.clone();
    let mut problem = false;

    if !spec.exe.exists() {
        if r.problem(
            &format!("the service runs {}, which is missing", spec.exe.display()),
            Some(&format!("Point it to {}?", exe.display())),
        )? {
            wanted.exe = exe.clone();
        }
        problem = true;
    } else if spec.exe != *exe {
        r.ok(&format!("binary: {}", spec.exe.display()));
        r.info(&format!("this is {}, not the binary the service runs", exe.display()));
        if r.fix && r.prompt.confirm(&format!("Point the service to {} instead?", exe.display()), false)? {
            wanted.exe = exe.clone();
        }
    } else {
        r.ok(&format!("binary: {}", spec.exe.display()));
    }

    if !spec.config.exists() {
        let default = std::path::absolute(cfg::user_server_config_path())?;
        let fix = (default != spec.config && default.exists()).then(|| format!("Use {} instead?", default.display()));
        if r.problem(&format!("the service's config {} is missing", spec.config.display()), fix.as_deref())? {
            wanted.config = default;
        }
        problem = true;
    } else {
        r.ok(&format!("config: {}", spec.config.display()));
    }

    if wanted != spec {
        service::install(backend, &wanted, true, true)?;
        r.fixed(&format!("the service runs {} with {}", wanted.exe.display(), wanted.config.display()));
        problem = false;
        // it was (re)started: give it the time to come up before checking it
        if let Ok((config, _)) = super::read_server_config(&wanted.config) {
            let _ = service::wait_ready(backend, &config).await;
        }
    }
    if problem {
        return Ok(());
    }

    // enabled and running
    let (config, _) = super::read_server_config(&wanted.config)?;
    if !backend.enabled() || !backend.running() {
        let what = if backend.enabled() { "not running" } else { "not enabled (no start at login)" };
        if r.problem(&format!("the service is {what}"), Some("Start it?"))? {
            service::install(backend, &wanted, true, true)?;
            match service::wait_ready(backend, &config).await {
                Ok(()) => r.fixed("the service is running"),
                Err(e) => println!("  failed   {e:#}"),
            }
        } else if !backend.running() {
            let log = backend.recent_log(10);
            if !log.trim().is_empty() {
                println!("           last log lines:\n{}", indent(&log));
            }
        }
        return Ok(());
    }
    match service::server_version(&config).await {
        None => {
            r.problem(&format!("the service runs, but the server does not answer at {}", service::local_url(&config)), None)?;
            println!("           last log lines:\n{}", indent(&backend.recent_log(10)));
        }
        Some(version) if version != env!("CARGO_PKG_VERSION") && wanted.exe == *exe => {
            if r.problem(
                &format!(
                    "the server runs version {version}, the binary is {}",
                    env!("CARGO_PKG_VERSION")
                ),
                Some("Restart it?"),
            )? {
                backend.restart()?;
                service::wait_ready(backend, &config).await?;
                r.fixed("restarted the server");
            }
        }
        Some(version) => r.ok(&format!("running version {version} at {}", config.server.public_url)),
    }
    Ok(())
}

fn indent(text: &str) -> String {
    text.lines().map(|l| format!("           {l}")).collect::<Vec<_>>().join("\n")
}
