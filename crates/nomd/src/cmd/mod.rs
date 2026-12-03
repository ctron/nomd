pub mod agent;
pub mod config;
pub mod hook;
pub mod login;
pub mod report;
pub mod resume;
pub mod serve;
pub mod sessions;
pub mod start;
pub mod user;

use nomd_common::config::{self as cfg, ServerConfig};
use std::path::PathBuf;

/// Load the server config, falling back to defaults if the file does not exist.
pub fn load_server_config(path: Option<PathBuf>) -> anyhow::Result<ServerConfig> {
    let explicit = path.is_some();
    let path = path.unwrap_or_else(cfg::default_server_config_path);
    let (config, found) = cfg::load::<ServerConfig>(&path)?;
    if found {
        if let Some(w) = cfg::permission_warning(&path) {
            eprintln!("warning: {w}");
        }
    } else if explicit {
        anyhow::bail!("config file {} not found", path.display());
    } else {
        eprintln!(
            "note: no config file at {}, using defaults (create one with `nomd config init --server`)",
            path.display()
        );
    }
    Ok(config)
}

pub fn init_logging(level: &str) -> anyhow::Result<()> {
    let filter = tracing_subscriber::EnvFilter::try_new(level)
        .map_err(|e| anyhow::anyhow!("invalid log.level {level:?}: {e}"))?;
    tracing_subscriber::fmt().with_env_filter(filter).init();
    Ok(())
}
