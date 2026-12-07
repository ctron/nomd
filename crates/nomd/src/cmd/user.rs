use clap::Subcommand;
use sea_orm_conn::DatabaseConnection;
use std::io::Write;
use std::path::PathBuf;

// re-exported through the server crate to keep one sea-orm version
use nomd_server::sea_orm as sea_orm_conn;

#[derive(Subcommand)]
pub enum UserCmd {
    /// Create a user (prompts for the password)
    Create { username: Option<String> },
    /// Change a user's password
    Passwd { username: String },
}

impl UserCmd {
    pub async fn run(self, config: Option<PathBuf>) -> anyhow::Result<()> {
        let config = super::load_server_config(config)?;
        let db = super::open_db(&config).await?;
        match self {
            Self::Create { username } => create_interactive(&db, username).await.map(|_| ()),
            Self::Passwd { username } => {
                let pw = read_new_password()?;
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
        None => {
            print!("username: ");
            std::io::stdout().flush()?;
            let mut s = String::new();
            std::io::stdin().read_line(&mut s)?;
            s.trim().to_string()
        }
    };
    let pw = read_new_password()?;
    let u = nomd_server::service::users::create(db, &username, &pw).await?;
    println!("created user {}", u.username);
    Ok((u.username, pw))
}

pub fn read_new_password() -> anyhow::Result<String> {
    let pw = rpassword::prompt_password("password: ")?;
    let again = rpassword::prompt_password("repeat password: ")?;
    if pw != again {
        anyhow::bail!("passwords do not match");
    }
    Ok(pw)
}
