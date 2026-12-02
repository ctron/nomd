use clap::{Args, Subcommand};
use nomd_common::config::{self as cfg, ClientConfig, ServerConfig};
use std::io::Write;
use std::path::PathBuf;

#[derive(Subcommand)]
pub enum ConfigCmd {
    /// Write a commented default configuration file
    Init {
        #[command(flatten)]
        kind: Kind,
        /// Overwrite an existing file
        #[arg(long)]
        force: bool,
    },
    /// Validate a configuration file
    Check {
        #[command(flatten)]
        kind: Kind,
    },
    /// Print the default location of the configuration file
    Path {
        #[command(flatten)]
        kind: Kind,
    },
}

#[derive(Args)]
#[group(required = true, multiple = false)]
pub struct Kind {
    /// The server configuration
    #[arg(long)]
    server: bool,
    /// The client (machine/agent reporter) configuration
    #[arg(long)]
    client: bool,
}

impl Kind {
    fn path(&self, explicit: Option<PathBuf>) -> PathBuf {
        explicit.unwrap_or_else(|| {
            if self.server {
                cfg::default_server_config_path()
            } else {
                cfg::default_client_config_path()
            }
        })
    }
}

impl ConfigCmd {
    pub fn run(self, explicit: Option<PathBuf>) -> anyhow::Result<()> {
        match self {
            Self::Init { kind, force } => {
                let path = if kind.server {
                    explicit.unwrap_or_else(|| PathBuf::from("nomd.toml"))
                } else {
                    kind.path(explicit)
                };
                let template = if kind.server {
                    cfg::SERVER_TEMPLATE
                } else {
                    cfg::CLIENT_TEMPLATE
                };
                if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                    std::fs::create_dir_all(parent)?;
                }
                let mut opts = std::fs::OpenOptions::new();
                opts.write(true);
                if force {
                    opts.create(true).truncate(true);
                } else {
                    opts.create_new(true);
                }
                #[cfg(unix)]
                std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
                let mut f = opts.open(&path).map_err(|e| {
                    anyhow::anyhow!("cannot create {}: {e} (use --force to overwrite)", path.display())
                })?;
                f.write_all(template.as_bytes())?;
                println!("wrote {}", path.display());
            }
            Self::Check { kind } => {
                let path = kind.path(explicit);
                let text = std::fs::read_to_string(&path)
                    .map_err(|e| anyhow::anyhow!("cannot read {}: {e}", path.display()))?;
                if kind.server {
                    cfg::parse::<ServerConfig>(&path, &text)?;
                } else {
                    cfg::parse::<ClientConfig>(&path, &text)?;
                }
                if let Some(w) = cfg::permission_warning(&path) {
                    eprintln!("warning: {w}");
                }
                println!("{}: ok", path.display());
            }
            Self::Path { kind } => println!("{}", kind.path(explicit).display()),
        }
        Ok(())
    }
}
