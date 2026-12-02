use std::io::IsTerminal;
use std::path::PathBuf;

pub async fn run(config_path: Option<PathBuf>) -> anyhow::Result<()> {
    let config = super::load_server_config(config_path)?;
    super::init_logging(&config.log.level)?;

    let db = nomd_server::db::connect(&config.database.url).await?;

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
