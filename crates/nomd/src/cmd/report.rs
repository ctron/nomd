use crate::client::{self, Client, hooks, spool};
use clap::Args;
use nomd_common::api::{SessionReport, SessionState};
use std::io::Read;
use std::path::PathBuf;

#[derive(Args)]
pub struct ReportArgs {
    /// Agent name (claude, opencode, codex, vibe, ...)
    #[arg(long)]
    agent: String,
    /// The agent's own session id (used to resume it)
    #[arg(long)]
    session_id: String,
    /// Working directory (default: current directory)
    #[arg(long)]
    cwd: Option<PathBuf>,
    #[arg(long)]
    state: Option<SessionState>,
    #[arg(long)]
    title: Option<String>,
    #[arg(long)]
    summary: Option<String>,
    #[arg(long)]
    prompt: Option<String>,
    /// Event name for the activity log
    #[arg(long)]
    event: Option<String>,
    /// JSON file with the todo list (`[{"content": "...", "status": "pending"}]`), `-` for stdin
    #[arg(long)]
    todos: Option<PathBuf>,
}

pub async fn run(config_path: Option<PathBuf>, args: ReportArgs) -> anyhow::Result<()> {
    let client = Client::new(client::load_config(&client::config_path(config_path))?)?;
    let todos = match &args.todos {
        None => None,
        Some(p) => {
            let text = if p.as_os_str() == "-" {
                let mut s = String::new();
                std::io::stdin().read_to_string(&mut s)?;
                s
            } else {
                std::fs::read_to_string(p)?
            };
            let v: serde_json::Value = serde_json::from_str(&text)?;
            Some(hooks::parse_todos(&v).ok_or_else(|| anyhow::anyhow!("todos must be a JSON array"))?)
        }
    };
    let report = SessionReport {
        agent: args.agent,
        external_id: args.session_id,
        cwd: args.cwd.map(|p| p.display().to_string()),
        state: args.state,
        title: args.title,
        summary: args.summary,
        prompt: args.prompt,
        event: args.event,
        todos,
        ..Default::default()
    };
    spool::deliver(&client, enrich(&client, report)).await
}

/// Fill in what the agent did not tell (working directory, git, resume
/// command), and cut oversized text such as a pasted log in the prompt.
pub fn enrich(client: &Client, mut r: SessionReport) -> SessionReport {
    r.clip_text();
    let cwd = r
        .cwd
        .clone()
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok());
    if let Some(cwd) = cwd {
        r.cwd = Some(cwd.display().to_string());
        if r.git_repo.is_none() && r.git_branch.is_none() {
            let (repo, branch) = client::git::info(&cwd);
            r.git_repo = repo;
            r.git_branch = branch;
        }
    }
    if r.resume_cmd.is_none() {
        r.resume_cmd = client.resume_cmd(&r.agent, &r.external_id);
    }
    r
}
