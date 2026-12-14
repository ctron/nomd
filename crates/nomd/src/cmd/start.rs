use crate::client::{self, Client, sh_quote};
use nomd_common::api::{NewStart, StartAgent};
use rand::RngCore;
use std::path::PathBuf;

/// A random (version 4) UUID, for agents that let us choose the session id.
fn new_uuid() -> String {
    let mut b = [0u8; 16];
    rand::rng().fill_bytes(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

/// A new session id for the agent: opencode's start with `ses_`.
fn new_session_id(agent: StartAgent) -> String {
    match agent {
        StartAgent::Opencode => format!("ses_{}", new_uuid().replace('-', "")),
        _ => new_uuid(),
    }
}

/// The command line from the agent's `start_cmd` template.
fn command(template: &str, prompt: &str, session_id: Option<&str>) -> String {
    template
        .replace("{session_id}", session_id.unwrap_or_default())
        .replace("{prompt}", &sh_quote(prompt))
}

pub async fn launch(
    config_path: Option<PathBuf>, card: i64, agent: StartAgent, force: bool, from_session: Option<i64>, print: bool,
) -> anyhow::Result<()> {
    let client = Client::new(client::load_config(&client::config_path(config_path))?)?;
    // configs written before `start_cmd` existed: the built-in default
    let template = client
        .config
        .agents
        .get(agent.as_str())
        .and_then(|a| a.start_cmd.clone())
        .or_else(|| nomd_common::config::ClientConfig::default().agents.get(agent.as_str())?.start_cmd.clone())
        .ok_or_else(|| anyhow::anyhow!("don't know how to start {agent}: set agents.{agent}.start_cmd in the client config"))?;
    let session_id = template.contains("{session_id}").then(|| new_session_id(agent));
    let new = NewStart { agent, session_id: session_id.clone(), force, from_session };
    // refused when the card has a session (or one is starting); the message says what to do
    let ticket = client.start(card, &new).await?;
    let cmd = command(&template, &ticket.prompt, session_id.as_deref());

    if print {
        println!("NOMD_START={} {cmd}", ticket.token);
        return Ok(());
    }
    eprintln!("Starting {agent} for card #{card}…");
    let mut command = std::process::Command::new("sh");
    command.arg("-c").arg(&cmd).env("NOMD_START", &ticket.token);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = command.exec();
        anyhow::bail!("starting {agent}: {err}");
    }
    #[cfg(not(unix))]
    {
        let status = command.status()?;
        std::process::exit(status.code().unwrap_or(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuid_v4() {
        let u = new_uuid();
        assert_eq!(u.len(), 36);
        assert_eq!(&u[14..15], "4");
        assert!(u.chars().all(|c| c.is_ascii_hexdigit() || c == '-'));
        assert_ne!(u, new_uuid());
    }

    #[test]
    fn opencode_session_ids() {
        let id = new_session_id(StartAgent::Opencode);
        assert!(id.starts_with("ses_") && id.len() == 36, "{id}");
        assert!(id[4..].chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(new_session_id(StartAgent::Claude).len(), 36);
    }

    #[test]
    fn fills_the_template() {
        let c = command("claude --session-id {session_id} {prompt}", "fix it's bug", Some("u-1"));
        assert_eq!(c, r"claude --session-id u-1 'fix it'\''s bug'");
        assert_eq!(command("codex {prompt}", "x", None), "codex x");
    }
}
