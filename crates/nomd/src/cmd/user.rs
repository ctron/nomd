use clap::{Args, Subcommand};
use sea_orm_conn::DatabaseConnection;
use std::io::Write;
use std::path::PathBuf;

// re-exported through the server crate to keep one sea-orm version
use nomd_server::sea_orm as sea_orm_conn;

#[derive(Subcommand)]
pub enum UserCmd {
    /// Create a user (prompts for the password; when stdin is not a
    /// terminal, reads it as one line from stdin)
    Create {
        username: Option<String>,
        #[command(flatten)]
        password: PasswordArgs,
    },
    /// Change a user's password (prompts, or reads one line from stdin)
    Passwd {
        username: String,
        #[command(flatten)]
        password: PasswordArgs,
    },
}

#[derive(Args)]
pub struct PasswordArgs {
    /// Take the password from this environment variable instead of asking
    /// for it, e.g. `--password-env NOMD_PASSWORD`
    #[arg(long, value_name = "VAR")]
    password_env: Option<String>,
}

impl PasswordArgs {
    fn read(&self) -> anyhow::Result<String> {
        match &self.password_env {
            Some(var) => password_from_env(var),
            None => read_new_password(),
        }
    }
}

fn password_from_env(var: &str) -> anyhow::Result<String> {
    match std::env::var(var) {
        Ok(pw) if !pw.is_empty() => Ok(pw),
        Ok(_) => anyhow::bail!("the environment variable {var} is empty"),
        Err(std::env::VarError::NotPresent) => anyhow::bail!("the environment variable {var} is not set"),
        Err(std::env::VarError::NotUnicode(_)) => anyhow::bail!("the environment variable {var} is not valid UTF-8"),
    }
}

impl UserCmd {
    pub async fn run(self, config: Option<PathBuf>) -> anyhow::Result<()> {
        let config = super::load_server_config(config)?;
        let db = super::open_db(&config).await?;
        match self {
            Self::Create { username, password } => {
                let username = match username {
                    Some(u) => u,
                    None => ask_username()?,
                };
                let pw = password.read()?;
                let u = nomd_server::service::users::create(&db, &username, &pw).await?;
                println!("created user {}", u.username);
                Ok(())
            }
            Self::Passwd { username, password } => {
                let pw = password.read()?;
                nomd_server::service::users::set_password(&db, &username, &pw).await?;
                println!("password changed");
                Ok(())
            }
        }
    }
}

/// Create a user, asking for what is missing. Returns the name and password.
pub async fn create_interactive(
    db: &DatabaseConnection,
    username: Option<String>,
) -> anyhow::Result<(String, String)> {
    let username = match username {
        Some(u) => u,
        None => ask_username()?,
    };
    let pw = read_new_password()?;
    let u = nomd_server::service::users::create(db, &username, &pw).await?;
    println!("created user {}", u.username);
    Ok((u.username, pw))
}

fn ask_username() -> anyhow::Result<String> {
    print!("username: ");
    std::io::stdout().flush()?;
    let mut s = String::new();
    std::io::stdin().read_line(&mut s)?;
    Ok(s.trim().to_string())
}

/// Ask for a new password twice, or, when stdin is not a terminal (scripts,
/// Ansible), read it as one line from stdin.
pub fn read_new_password() -> anyhow::Result<String> {
    use std::io::{BufRead, IsTerminal};
    if !std::io::stdin().is_terminal() {
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line)?;
        let pw = line.trim_end_matches(['\r', '\n']).to_string();
        if pw.is_empty() {
            anyhow::bail!("expected the password as one line on stdin");
        }
        return Ok(pw);
    }
    let pw = rpassword::prompt_password("password: ")?;
    let again = rpassword::prompt_password("repeat password: ")?;
    if pw != again {
        anyhow::bail!("passwords do not match");
    }
    Ok(pw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_from_env_needs_a_value() {
        // unique names: tests run in parallel in one process
        let set = "NOMD_TEST_PW_SET_7F4B";
        let empty = "NOMD_TEST_PW_EMPTY_7F4B";
        // SAFETY: only these tests use these variables
        unsafe {
            std::env::set_var(set, "correct-horse-battery");
            std::env::set_var(empty, "");
        }
        assert_eq!(password_from_env(set).unwrap(), "correct-horse-battery");
        assert!(password_from_env(empty).unwrap_err().to_string().contains("is empty"));
        assert!(password_from_env("NOMD_TEST_PW_UNSET_7F4B").unwrap_err().to_string().contains("not set"));
    }
}
