use std::path::PathBuf;

use clap::Subcommand;

use super::{backup, repair, serve, service, setup, user};

#[derive(Subcommand)]
pub enum ServerCommand {
    /// Set up nomd on this computer (server, service, login, agents), or
    /// change an existing installation. `--config` names the server config.
    Setup(setup::SetupArgs),
    /// Run the server (API + web UI)
    Serve,
    /// Manage the background service running the server
    #[command(subcommand)]
    Service(service::ServiceCmd),
    /// Check the installation (service, server, login, agents)
    Doctor,
    /// Check the installation and fix what can be fixed
    Repair {
        /// Fix without asking
        #[arg(short, long)]
        yes: bool,
    },
    /// Manage users (server side, works directly on the database)
    #[command(subcommand)]
    User(user::UserCmd),
    /// Back up the server, or restore a backup (server side, works directly
    /// on the data directory)
    #[command(subcommand)]
    Backup(backup::BackupCmd),
}

impl ServerCommand {
    pub async fn run(self, config: Option<PathBuf>) -> anyhow::Result<()> {
        match self {
            Self::Setup(args) => setup::run(config, args).await,
            Self::Serve => serve::run(config).await,
            Self::Service(command) => command.run(config).await,
            Self::Doctor => repair::run(config, false, false).await,
            Self::Repair { yes } => repair::run(config, true, yes).await,
            Self::User(command) => command.run(config).await,
            Self::Backup(command) => command.run(config).await,
        }
    }
}
