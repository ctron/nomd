use nomd_common::config as cfg;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

pub async fn run(config_path: Option<PathBuf>) -> anyhow::Result<()> {
    let path = config_path.clone().unwrap_or_else(cfg::default_server_config_path);
    let config = super::load_server_config(config_path)?;
    super::init_logging(&config.log.level)?;

    tracing::info!(
        config = %path.display(),
        data_dir = %config.server.data_dir.display(),
        database = %config.database_url(),
        "configuration"
    );
    if let Some(hint) = old_data_dir_hint(&path, Path::new("data/nomd.db")) {
        tracing::warn!("{hint}");
    }

    let db = super::open_db(&config).await?;

    if nomd_server::service::users::count(&db).await? == 0 {
        if std::io::stdin().is_terminal() {
            println!("No user exists yet, creating the initial user.");
            super::user::create_interactive(&db, None).await?;
        } else {
            tracing::warn!("no user exists yet; create one with `nomd user create <name>`");
        }
    }

    nomd_server::run(config, db).await
}

/// Older versions kept their data in `./data` by default. If the config does
/// not choose a data directory but such a database exists in the working
/// directory, say how to keep using it.
fn old_data_dir_hint(config_path: &Path, old_db: &Path) -> Option<String> {
    if !old_db.exists() {
        return None;
    }
    let text = std::fs::read_to_string(config_path).unwrap_or_default();
    let table: toml::Table = toml::from_str(&text).ok()?;
    let sets = |section: &str, key: &str| {
        table.get(section).and_then(|s| s.as_table()).is_some_and(|s| s.contains_key(key))
    };
    if sets("server", "data_dir") || sets("database", "url") {
        return None;
    }
    let dir = std::path::absolute(old_db.parent()?).ok()?;
    Some(format!(
        "found a database in {}, which is no longer the default data directory; to keep using it, \
         set `data_dir = \"{}\"` in the [server] section of {}",
        dir.display(),
        dir.display(),
        config_path.display()
    ))
}
