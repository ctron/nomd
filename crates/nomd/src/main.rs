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
    /// Run the server (API + web UI)
    Serve,
    /// Manage configuration files
    #[command(subcommand)]
    Config(cmd::config::ConfigCmd),
    /// Manage users (server side, works directly on the database)
    #[command(subcommand)]
    User(cmd::user::UserCmd),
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
    /// Resume a session in its directory (or print how to, on another machine)
    Resume {
        /// Session id (see `nomd sessions` or the web UI)
        id: i64,
        /// Only print the command
        #[arg(long)]
        print: bool,
    },
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let rt = tokio::runtime::Runtime::new()?;
    match cli.command {
        Command::Serve => rt.block_on(cmd::serve::run(cli.config)),
        Command::Config(c) => c.run(cli.config),
        Command::User(c) => rt.block_on(c.run(cli.config)),
        Command::Login { server, machine, username } => {
            rt.block_on(cmd::login::run(cli.config, server, machine, username))
        }
        Command::Report(args) => rt.block_on(cmd::report::run(cli.config, args)),
        Command::Hook { agent } => rt.block_on(cmd::hook::run(cli.config, agent)),
        Command::Sessions { all } => rt.block_on(cmd::sessions::list(cli.config, all)),
        Command::Agent(c) => c.run(cli.config),
        Command::Mcp => rt.block_on(async {
            let path = client::config_path(cli.config);
            let c = client::Client::new(client::load_config(&path)?)?;
            client::mcp::serve(c).await
        }),
        Command::Resume { id, print } => rt.block_on(cmd::resume::run(cli.config, id, print)),
    }
}
