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
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let rt = tokio::runtime::Runtime::new()?;
    match cli.command {
        Command::Serve => rt.block_on(cmd::serve::run(cli.config)),
        Command::Config(c) => c.run(cli.config),
        Command::User(c) => rt.block_on(c.run(cli.config)),
    }
}
