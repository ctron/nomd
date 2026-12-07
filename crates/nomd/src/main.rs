mod client;
mod cmd;

use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "nomd", version, about)]
struct Cli {
    /// Configuration file (server commands: server config, client commands: client config)
    #[arg(long, global = true)]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Set up nomd on this computer (server, service, login, agents), or
    /// change an existing installation. `--config` names the server config.
    Setup(cmd::setup::SetupArgs),
    /// Run the server (API + web UI)
    Serve,
    /// Manage the background service running the server
    #[command(subcommand)]
    Service(cmd::service::ServiceCmd),
    /// Check the installation (service, server, login, agents)
    Doctor,
    /// Check the installation and fix what can be fixed
    Repair {
        /// Fix without asking
        #[arg(short, long)]
        yes: bool,
    },
    /// Manage configuration files
    #[command(subcommand)]
    Config(cmd::config::ConfigCmd),
    /// Manage users (server side, works directly on the database)
    #[command(subcommand)]
    User(cmd::user::UserCmd),
    /// Back up the server, or restore a backup (server side, works directly
    /// on the data directory)
    #[command(subcommand)]
    Backup(cmd::backup::BackupCmd),
    /// Register this machine with a nomd server and store its token
    Login {
        /// Server URL, e.g. https://nomd.example.com
        #[arg(long)]
        server: String,
        /// Name of this machine (default: the host name)
        #[arg(long)]
        machine: Option<String>,
        #[arg(long)]
        username: Option<String>,
    },
    /// Report the state of a coding-agent session
    Report(cmd::report::ReportArgs),
    /// Handle a coding-agent hook (reads the hook payload from stdin; never fails)
    Hook {
        /// claude, codex, or generic (stdin is a session report as JSON)
        agent: String,
    },
    /// List coding-agent sessions
    Sessions {
        /// Include archived sessions
        #[arg(long)]
        all: bool,
    },
    /// Run an MCP server on stdio, for coding agents to use the desk
    Mcp,
    /// Set up coding agents to report to nomd
    #[command(subcommand)]
    Agent(cmd::agent::AgentCmd),
    /// Start an agent session for a card, in the current directory; the card
    /// becomes the session's card
    Start {
        /// Card id (shown in the web UI's side panel)
        card: i64,
        /// Agent to start (its `start_cmd` in the client config is used)
        #[arg(long, value_parser = agent_parser())]
        agent: nomd_common::api::StartAgent,
        /// Start even if the card has a session, or one is just starting
        #[arg(long)]
        force: bool,
        /// Only print the command
        #[arg(long)]
        print: bool,
    },
    /// Resume a session in its directory (or print how to, on another machine)
    Resume {
        /// Session id (see `nomd sessions` or the web UI)
        id: i64,
        /// Only print the command
        #[arg(long)]
        print: bool,
    },
}

/// `--agent`: one of the agents that can be started.
fn agent_parser() -> impl clap::builder::TypedValueParser<Value = nomd_common::api::StartAgent> {
    use clap::builder::TypedValueParser;
    let names: Vec<&'static str> = nomd_common::api::StartAgent::ALL.iter().map(|a| a.as_str()).collect();
    clap::builder::PossibleValuesParser::new(names).map(|s| s.parse().expect("listed as possible value"))
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Setup(args) => cmd::setup::run(cli.config, args).await,
        Command::Serve => cmd::serve::run(cli.config).await,
        Command::Service(c) => c.run(cli.config).await,
        Command::Doctor => cmd::repair::run(cli.config, false, false).await,
        Command::Repair { yes } => cmd::repair::run(cli.config, true, yes).await,
        Command::Config(c) => c.run(cli.config),
        Command::User(c) => c.run(cli.config).await,
        Command::Backup(c) => c.run(cli.config).await,
        Command::Login { server, machine, username } => {
            cmd::login::run(cli.config, server, machine, username).await
        }
        Command::Report(args) => cmd::report::run(cli.config, args).await,
        Command::Hook { agent } => cmd::hook::run(cli.config, agent).await,
        Command::Sessions { all } => cmd::sessions::list(cli.config, all).await,
        Command::Agent(c) => c.run(cli.config),
        Command::Mcp => {
            let path = client::config_path(cli.config);
            let c = client::Client::new(client::load_config(&path)?)?;
            client::mcp::serve(c).await
        }
        Command::Start { card, agent, force, print } => cmd::start::run(cli.config, card, agent, force, print).await,
        Command::Resume { id, print } => cmd::resume::run(cli.config, id, print).await,
    }
}
