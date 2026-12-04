//! `nomd hook <agent>`: called by coding agents. Must be fast, quiet on
//! stdout (agents may treat it as model context) and never fail the agent.

use crate::client::{self, Client, hooks, spool};
use std::io::Read;
use std::path::PathBuf;

const MAX_INPUT: u64 = 8 * 1024 * 1024;

pub async fn run(config_path: Option<PathBuf>, agent: String) -> anyhow::Result<()> {
    let mut input = String::new();
    let read = std::io::stdin().take(MAX_INPUT).read_to_string(&mut input);
    let payload: Option<serde_json::Value> = serde_json::from_str(&input).ok();
    let adapter = hooks::adapter(&agent);
    let result = match read {
        Err(e) => Err(e.into()),
        Ok(_) => handle(config_path, &agent, adapter.as_deref(), &input, payload.as_ref()).await,
    };
    if let Err(e) = result {
        eprintln!("nomd hook {agent}: {e:#}");
    }
    // some agents expect an answer on stdout, whatever happened here
    if let (Some(a), Some(p)) = (&adapter, &payload)
        && let Some(reply) = a.reply(p)
    {
        println!("{reply}");
    } else if let Some(p) = &payload
        && let Some(warning) = outdated_hooks_warning(&agent, p)
    {
        // shown to the user, not to the model
        println!("{}", serde_json::json!({ "systemMessage": warning }));
    }
    // do not disturb the agent
    Ok(())
}

async fn handle(
    config_path: Option<PathBuf>,
    agent: &str,
    adapter: Option<&dyn hooks::AgentAdapter>,
    input: &str,
    payload: Option<&serde_json::Value>,
) -> anyhow::Result<()> {
    let client = Client::new(client::load_config(&client::config_path(config_path))?)?;

    let report = if agent == "generic" {
        // a SessionReport as JSON, for agents without a native adapter
        serde_json::from_str(input)?
    } else {
        let adapter = adapter
            .ok_or_else(|| anyhow::anyhow!("unknown agent {agent:?} (known: claude, codex, generic)"))?;
        let payload = payload.ok_or_else(|| anyhow::anyhow!("the hook input is not JSON"))?;
        let opts = hooks::HookOptions {
            send_prompts: client.config.send_prompts,
            send_messages: client.config.send_messages,
        };
        let Some(mut r) = adapter.parse(payload, &opts) else {
            return Ok(());
        };
        if opts.send_messages
            && r.state == Some(nomd_common::api::SessionState::Active)
            && let Some((message, at)) = hooks::last_assistant_message(adapter.agent(), payload)
        {
            r.last_message = Some(message);
            r.last_message_at = Some(at);
        }
        if client.config.send_recaps
            && r.event.is_some()
            && r.event.as_deref() != Some("tool_finished")
            && let Some((recap, at)) = adapter.recap(payload)
        {
            r.recap = Some(recap);
            r.recap_at = Some(at);
        }
        r
    };
    let mut report: nomd_common::api::SessionReport = report;
    // started by `nomd start`: the token ties the session to its card
    if report.start_token.is_none() {
        report.start_token = std::env::var("NOMD_START").ok().filter(|t| !t.is_empty());
    }
    spool::deliver(&client, super::report::enrich(&client, report)).await
}

/// At the start of a Claude Code session: a hint when nomd's hooks were
/// installed by an older version and miss the agent's tool use.
fn outdated_hooks_warning(agent: &str, payload: &serde_json::Value) -> Option<String> {
    if !matches!(agent, "claude" | "claude-code")
        || payload.get("hook_event_name").and_then(serde_json::Value::as_str) != Some("SessionStart")
    {
        return None;
    }
    let cwd = payload
        .get("cwd")
        .and_then(serde_json::Value::as_str)
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())?;
    let outdated = super::agent::outdated_claude_hooks(&cwd);
    (!outdated.is_empty()).then(|| {
        let files = outdated.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ");
        format!(
            "nomd: the hooks in {files} are outdated and don't report tool use; \
             run `nomd agent init claude` (with the same --scope) to update them"
        )
    })
}
