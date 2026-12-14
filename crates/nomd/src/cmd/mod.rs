pub mod agent;
#[cfg(feature = "server")]
pub mod backup;
pub mod config;
#[cfg(feature = "server")]
pub mod doctor;
#[cfg(feature = "server")]
pub mod firewall;
pub mod hook;
pub mod login;
pub mod report;
pub mod resume;
#[cfg(feature = "server")]
pub mod serve;
#[cfg(feature = "server")]
pub mod server;
#[cfg(feature = "server")]
pub mod service;
#[cfg(feature = "server")]
pub mod setup;
pub mod sessions;
pub mod start;
#[cfg(feature = "server")]
pub mod user;

#[cfg(feature = "server")]
use nomd_common::config::{self as cfg, ServerConfig};
#[cfg(feature = "server")]
use std::path::{Path, PathBuf};

#[cfg(feature = "server")]
/// Load the server config, falling back to defaults if the file does not exist.
pub fn load_server_config(path: Option<PathBuf>) -> anyhow::Result<ServerConfig> {
    let explicit = path.is_some();
    let path = path.unwrap_or_else(cfg::default_server_config_path);
    let (config, found) = read_server_config(&path)?;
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

#[cfg(feature = "server")]
/// Read a server config (defaults if missing), with relative paths resolved
/// against the file's directory. Returns whether the file exists.
pub fn read_server_config(path: &Path) -> anyhow::Result<(ServerConfig, bool)> {
    let (mut config, found) = cfg::load::<ServerConfig>(path)?;
    let base = std::path::absolute(path)?;
    config.resolve_paths(base.parent().unwrap_or(Path::new("/")));
    Ok((config, found))
}

#[cfg(feature = "server")]
/// Create the data directory (only accessible by the user) if missing.
pub fn ensure_data_dir(config: &ServerConfig) -> anyhow::Result<()> {
    let dir = &config.server.data_dir;
    if !dir.exists() {
        if let Some(parent) = dir.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder
            .create(dir)
            .map_err(|e| anyhow::anyhow!("cannot create the data directory {}: {e}", dir.display()))?;
    }
    Ok(())
}

#[cfg(feature = "server")]
/// Open (and migrate) the server's database.
pub async fn open_db(config: &ServerConfig) -> anyhow::Result<nomd_server::sea_orm::DatabaseConnection> {
    ensure_data_dir(config)?;
    nomd_server::db::connect(&config.database_url()).await
}

#[cfg(feature = "server")]
/// Write a file only the user can read, atomically.
pub fn write_private(path: &Path, text: &str) -> anyhow::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("nomd-tmp");
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(&tmp)?.write_all(text.as_bytes())?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(feature = "server")]
/// Where `name` is found on the `PATH` (canonicalized).
pub fn find_on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
        .map(|p| p.canonicalize().unwrap_or(p))
}

#[cfg(feature = "server")]
/// Does the program of a command exist (a path, or a name on the `PATH`)?
pub fn program_exists(program: &str) -> bool {
    if program.contains('/') {
        Path::new(program).is_file()
    } else {
        find_on_path(program).is_some()
    }
}

#[cfg(feature = "server")]
pub fn init_logging(level: &str) -> anyhow::Result<()> {
    let filter = tracing_subscriber::EnvFilter::try_new(level)
        .map_err(|e| anyhow::anyhow!("invalid log.level {level:?}: {e}"))?;
    tracing_subscriber::fmt().with_env_filter(filter).init();
    Ok(())
}

#[cfg(feature = "server")]
/// Questions on the terminal (inquire). With `yes`, every question takes
/// its default without asking (passwords are always asked).
pub struct Prompt {
    pub yes: bool,
}

#[cfg(feature = "server")]
impl Prompt {
    pub fn confirm(&self, question: &str, default: bool) -> anyhow::Result<bool> {
        if self.yes {
            println!("{question} {}", if default { "yes" } else { "no" });
            return Ok(default);
        }
        Ok(inquire::Confirm::new(question).with_default(default).prompt()?)
    }

    /// Pick one of `options`; returns its index.
    pub fn choose(&self, question: &str, options: &[&str], default: usize) -> anyhow::Result<usize> {
        if self.yes {
            println!("{question} {}", options[default]);
            return Ok(default);
        }
        Ok(inquire::Select::new(question, options.to_vec())
            .with_starting_cursor(default)
            .raw_prompt()?
            .index)
    }

    /// A text answer; empty takes the default (if there is one).
    pub fn text(&self, question: &str, default: Option<&str>) -> anyhow::Result<String> {
        if self.yes
            && let Some(d) = default
        {
            println!("{question} {d}");
            return Ok(d.to_string());
        }
        let mut t = inquire::Text::new(question).with_validator(inquire::validator::ValueRequiredValidator::default());
        if let Some(d) = default {
            t = t.with_default(d);
        }
        Ok(t.prompt()?.trim().to_string())
    }

    pub fn port(&self, question: &str, default: u16) -> anyhow::Result<u16> {
        if self.yes {
            println!("{question} {default}");
            return Ok(default);
        }
        Ok(inquire::CustomType::<u16>::new(question)
            .with_default(default)
            .with_error_message("Please enter a port number (1-65535)")
            .prompt()?)
    }

    /// A password, typed twice when `confirm` (a new one).
    ///
    /// When stdin isn't a terminal, the password is read as one line from it
    /// instead, for scripts (`printf '%s\n' "$pw" | nomd setup --yes`).
    pub fn password(&self, question: &str, confirm: bool) -> anyhow::Result<String> {
        use std::io::{BufRead, IsTerminal};
        if !std::io::stdin().is_terminal() {
            let mut line = String::new();
            std::io::stdin().lock().read_line(&mut line)?;
            let pw = line.trim_end_matches(['\r', '\n']).to_string();
            let min = nomd_server::service::users::MIN_PASSWORD_LEN;
            if pw.is_empty() {
                anyhow::bail!("{question} expected a password on stdin");
            }
            if confirm && pw.len() < min {
                anyhow::bail!("The password needs at least {min} characters");
            }
            println!("{question} (read from stdin)");
            return Ok(pw);
        }
        let mut p = inquire::Password::new(question)
            .with_display_mode(inquire::PasswordDisplayMode::Hidden)
            .with_validator(inquire::validator::ValueRequiredValidator::default());
        if confirm {
            let min = nomd_server::service::users::MIN_PASSWORD_LEN;
            p = p
                .with_validator(inquire::validator::MinLengthValidator::new(min).with_message(format!(
                    "The password needs at least {min} characters"
                )))
                .with_custom_confirmation_message("Repeat the password:")
                .with_custom_confirmation_error_message("The passwords don't match");
        } else {
            p = p.without_confirmation();
        }
        Ok(p.prompt()?)
    }
}
