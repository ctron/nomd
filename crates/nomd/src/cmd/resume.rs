use crate::client::{self, Client};
use std::path::PathBuf;

/// Quote for a POSIX shell.
fn sh_quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+=:@,".contains(c)) {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', r"'\''"))
}

pub async fn run(config_path: Option<PathBuf>, id: i64, print_only: bool) -> anyhow::Result<()> {
    let client = Client::new(client::load_config(&client::config_path(config_path))?)?;
    let s = client.session(id).await?;
    let cmd = s
        .resume_cmd
        .clone()
        .or_else(|| client.resume_cmd(&s.agent, &s.external_id))
        .ok_or_else(|| anyhow::anyhow!("don't know how to resume a {} session", s.agent))?;
    let local = s.machine == client::machine_name(&client.config);

    let line = match (&s.cwd, local) {
        (Some(cwd), true) => format!("cd {} && {cmd}", sh_quote(cwd)),
        (None, true) => cmd.clone(),
        (Some(cwd), false) => format!(
            "ssh -t {} {}",
            sh_quote(&s.machine),
            sh_quote(&format!("cd {} && {cmd}", sh_quote(cwd)))
        ),
        (None, false) => format!("ssh -t {} {}", sh_quote(&s.machine), sh_quote(&cmd)),
    };

    if let Some(l) = s.last_state() {
        eprintln!("{}: {}", l.label, l.text);
    }
    if print_only || !local {
        if !local {
            eprintln!("Session {id} ran on \"{}\"; resume it there:", s.machine);
        }
        println!("{line}");
        return Ok(());
    }

    eprintln!("Resuming {} session \"{}\"…", s.agent, s.display_title());
    let mut command = std::process::Command::new("sh");
    command.arg("-c").arg(&cmd);
    if let Some(cwd) = &s.cwd {
        command.current_dir(cwd);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = command.exec();
        anyhow::bail!("starting {cmd}: {err}");
    }
    #[cfg(not(unix))]
    {
        let status = command.status()?;
        std::process::exit(status.code().unwrap_or(1));
    }
}

#[cfg(test)]
mod tests {
    use super::sh_quote;

    #[test]
    fn quoting() {
        assert_eq!(sh_quote("/src/nomd"), "/src/nomd");
        assert_eq!(sh_quote("a b"), "'a b'");
        assert_eq!(sh_quote("it's"), r"'it'\''s'");
        assert_eq!(sh_quote(""), "''");
    }
}
