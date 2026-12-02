//! `nomd hook <agent>`: called by coding agents. Must be fast, quiet on
//! stdout (agents may treat it as model context) and never fail the agent.

use crate::client::{self, Client, hooks, spool};
use std::io::Read;
use std::path::PathBuf;

const MAX_INPUT: u64 = 8 * 1024 * 1024;

pub async fn run(config_path: Option<PathBuf>, agent: String) -> anyhow::Result<()> {
    if let Err(e) = handle(config_path, &agent).await {
        eprintln!("nomd hook {agent}: {e:#}");
    }
    // whatever happened, do not disturb the agent
    Ok(())
}

async fn handle(config_path: Option<PathBuf>, agent: &str) -> anyhow::Result<()> {
    let mut input = String::new();
    std::io::stdin().take(MAX_INPUT).read_to_string(&mut input)?;
    let client = Client::new(client::load_config(&client::config_path(config_path))?)?;

    let report = if agent == "generic" {
        // a SessionReport as JSON, for agents without a native adapter
        serde_json::from_str(&input)?
    } else {
        let adapter = hooks::adapter(agent)
            .ok_or_else(|| anyhow::anyhow!("unknown agent {agent:?} (known: claude, generic)"))?;
        let payload: serde_json::Value = serde_json::from_str(&input)?;
        let opts = hooks::HookOptions {
            send_prompts: client.config.send_prompts,
        };
        let Some(mut r) = adapter.parse(&payload, &opts) else {
            return Ok(());
        };
        if client.config.send_recaps
            && let Some((recap, at)) = adapter.recap(&payload)
        {
            r.recap = Some(recap);
            r.recap_at = Some(at);
        }
        r
    };
    spool::deliver(&client, super::report::enrich(&client, report)).await
}
