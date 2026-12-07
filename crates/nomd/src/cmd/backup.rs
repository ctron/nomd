//! `nomd backup`: save the server's data to one file, and restore it, on
//! this or a new server.

use clap::Subcommand;
use nomd_common::config::ServerConfig;
use nomd_server::backup::{self, Manifest};
use std::path::{Path, PathBuf};

#[derive(Subcommand)]
pub enum BackupCmd {
    /// Write a backup of the server (database and keys) to a file. The
    /// server may keep running
    Create {
        /// The file to write (default: nomd-backup-<date>-<time>.tar.gz)
        #[arg(short, long, value_name = "FILE")]
        output: Option<PathBuf>,
        /// Overwrite the file if it exists
        #[arg(long)]
        force: bool,
    },
    /// Restore a backup into the server's data directory. The server must
    /// be stopped
    Restore {
        file: PathBuf,
        /// Replace an existing database (all its data is lost)
        #[arg(long)]
        force: bool,
    },
    /// Show what a backup holds
    Show { file: PathBuf },
}

impl BackupCmd {
    pub async fn run(self, config: Option<PathBuf>) -> anyhow::Result<()> {
        match self {
            Self::Create { output, force } => {
                let config = super::load_server_config(config)?;
                let out = output.unwrap_or_else(default_file_name);
                if out.exists() && !force {
                    anyhow::bail!("{} exists (use --force to overwrite it)", out.display());
                }
                let manifest = backup::create(&config, &out).await?;
                println!("wrote {}", out.display());
                describe(&manifest);
                println!("It holds the keys that decrypt the stored GitHub and JIRA tokens: keep it safe.");
                Ok(())
            }
            Self::Restore { file, force } => {
                let config = super::load_server_config(config)?;
                let manifest = restore(&config, &file, force).await?;
                println!("restored {} into {}", file.display(), config.server.data_dir.display());
                describe(&manifest);
                println!("Start the server now (e.g. `nomd service start`).");
                Ok(())
            }
            Self::Show { file } => {
                describe(&backup::inspect(&file)?);
                Ok(())
            }
        }
    }
}

/// Restore a backup, unless a server is running on this config.
pub async fn restore(config: &ServerConfig, file: &Path, force: bool) -> anyhow::Result<Manifest> {
    if super::service::is_up(config).await {
        anyhow::bail!(
            "a server is running at {}; stop it first (`nomd service stop`, or `systemctl stop nomd`)",
            super::service::local_url(config)
        );
    }
    super::ensure_data_dir(config)?;
    backup::restore(config, file, force).await
}

pub fn describe(m: &Manifest) {
    let created = m
        .created
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| m.created.to_string());
    println!("Backup of nomd {}, made {created}", m.version);
}

fn default_file_name() -> PathBuf {
    let now = time::OffsetDateTime::now_utc();
    let fmt = time::macros::format_description!("[year][month][day]-[hour][minute][second]");
    PathBuf::from(format!("nomd-backup-{}.tar.gz", now.format(&fmt).unwrap_or_default()))
}
