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
    #[cfg(feature = "server")]
    #[command(flatten)]
    Server(cmd::server::ServerCommand),
    /// Manage configuration files
    #[command(subcommand)]
    Config(cmd::config::ConfigCmd),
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
    /// Resume a session, or continue its card with a new agent session
    Resume {
        /// Session id (see `nomd sessions` or the web UI)
        id: i64,
        /// Start a new session with this agent from the current directory
        #[arg(long, value_parser = agent_parser(), requires = "card")]
        agent: Option<nomd_common::api::StartAgent>,
        /// Card to hand off (must still be linked to the source session)
        #[arg(long, requires = "agent")]
        card: Option<i64>,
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
        #[cfg(feature = "server")]
        Command::Server(command) => command.run(cli.config).await,
        Command::Config(c) => c.run(cli.config),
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
        Command::Start { card, agent, force, print } => cmd::start::launch(cli.config, card, agent, force, None, print).await,
        Command::Resume { id, agent: Some(agent), card: Some(card), print } => {
            cmd::start::launch(cli.config, card, agent, false, Some(id), print).await
        }
        Command::Resume { id, print, .. } => cmd::resume::run(cli.config, id, print).await,
    }
}

#[test]
fn server_commands_follow_feature() {
    use clap::CommandFactory;

    let cli = Cli::command();
    assert!(cli.find_subcommand("login").is_some());
    for name in ["setup", "serve", "service", "doctor", "repair", "user", "backup"] {
        assert_eq!(cli.find_subcommand(name).is_some(), cfg!(feature = "server"), "{name}");
    }
}
