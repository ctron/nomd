use crate::client;
use nomd_common::{
    api::MachineLogin,
    config::{self as cfg, ClientConfig},
};
use std::io::Write;
use std::path::PathBuf;

pub async fn run(
    config_path: Option<PathBuf>,
    server: String,
    machine: Option<String>,
    username: Option<String>,
) -> anyhow::Result<()> {
    let path = client::config_path(config_path);
    // keep other settings (agent templates, ...) of an existing config
    let (mut config, _) = cfg::load::<ClientConfig>(&path)?;

    let username = match username {
        Some(u) => u,
        None => {
            print!("username: ");
            std::io::stdout().flush()?;
            let mut s = String::new();
            std::io::stdin().read_line(&mut s)?;
            s.trim().to_string()
        }
    };
    let password = rpassword::prompt_password("password: ")?;
    let machine = machine.unwrap_or_else(|| client::machine_name(&config));

    let created = client::machine_login(
        &server,
        &MachineLogin {
            username,
            password,
            machine: machine.clone(),
            hostname: Some(client::hostname()),
        },
    )
    .await?;

    config.server_url = server.trim_end_matches('/').to_string();
    config.token = Some(created.secret);
    config.machine = created.machine.name.clone();
    write_config(&path, &config)?;
    println!(
        "Logged in as machine \"{}\". Configuration written to {}",
        created.machine.name,
        path.display()
    );
    Ok(())
}

fn write_config(path: &std::path::Path, config: &ClientConfig) -> anyhow::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let text = format!(
        "# nomd client configuration (see `nomd config init --client` for all options)\n\n{}",
        toml::to_string_pretty(config)?
    );
    let tmp = path.with_extension("toml.tmp");
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(&tmp)?.write_all(text.as_bytes())?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}
