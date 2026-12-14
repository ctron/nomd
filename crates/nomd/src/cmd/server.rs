use std::path::PathBuf;

use clap::Subcommand;

use super::{backup, doctor, serve, service, setup, user};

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
    /// Check the installation (service, server, login, agents), and with
    /// `--repair` fix what can be fixed
    Doctor {
        /// Fix what can be fixed, asking before each fix
        #[arg(long)]
        repair: bool,
        /// With `--repair`: fix without asking
        #[arg(short, long, requires = "repair")]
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
            Self::Doctor { repair, yes } => doctor::run(config, repair, yes).await,
            Self::User(command) => command.run(config).await,
            Self::Backup(command) => command.run(config).await,
        }
    }
}
