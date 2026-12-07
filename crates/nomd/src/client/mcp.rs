//! `nomd mcp`: an MCP server (stdio) that lets a coding agent read and update
//! the desk, and leave a handoff note on its own session.

use super::Client;
use nomd_common::api::{
    DeskSnapshot, EdgeKind, NewEdge, NewNode, Node, NodeKind, NodeStatus, Session, SessionReport,
    SessionState, UpdateNode,
};
use rmcp::{
    ServiceExt,
    handler::server::wrapper::Parameters,
    schemars::{self, JsonSchema},
    tool, tool_handler, tool_router,
};
use serde::Deserialize;
use std::fmt::Write;
use std::sync::Arc;
use time::macros::format_description;

type ToolResult = Result<String, String>;

fn err(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}

#[derive(Clone)]
pub struct NomdMcp {
    client: Arc<Client>,
    cwd: String,
    tool_router: rmcp::handler::server::router::tool::ToolRouter<Self>,
}

#[derive(Deserialize, JsonSchema)]
pub struct DeskArg {
    /// Desk id; all desks when omitted
    pub desk: Option<i64>,
}

#[derive(Deserialize, JsonSchema)]
pub struct CreateNodeArgs {
    pub desk: i64,
    pub title: String,
    /// task (default), bug, feature or note
    pub kind: Option<String>,
    /// Notes (Markdown)
    pub body: Option<String>,
    /// Ids of nodes this new node depends on
    #[serde(default)]
    pub depends_on: Vec<i64>,
    /// Links to GitHub issues/PRs, JIRA issues or other URLs
    #[serde(default)]
    pub refs: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct UpdateNodeArgs {
    pub node: i64,
    pub title: Option<String>,
    /// Replaces the notes
    pub body: Option<String>,
    /// todo, doing, blocked or done
    pub status: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct ConnectArgs {
    /// The node that depends on / relates to `to`
    pub from: i64,
    pub to: i64,
    /// depends_on (default) or relates_to
    pub kind: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct AddRefArgs {
    pub node: i64,
    /// GitHub issue/PR URL, JIRA URL, owner/repo#123 or any http(s) link
    pub url: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct SummaryArgs {
    /// Where the work stands and what is next: shown on the desk, read when resuming
    pub summary: String,
    /// Optional new title for the session
    pub title: Option<String>,
}

fn describe_desk(out: &mut String, snap: &DeskSnapshot, sessions: &[Session]) {
    let title = |id: i64| {
        snap.nodes
            .iter()
            .find(|n| n.id == id)
            .map(|n| format!("#{id} {}", n.title))
            .unwrap_or_else(|| format!("#{id}"))
    };
    let _ = writeln!(out, "## Desk #{} {}", snap.desk.id, snap.desk.name);
    if snap.nodes.is_empty() {
        let _ = writeln!(out, "(empty)");
    }
    let mut nodes: Vec<&Node> = snap.nodes.iter().collect();
    nodes.sort_by_key(|n| (n.hidden, n.status == NodeStatus::Done, n.id));
    for n in nodes {
        let mut line = format!("- #{} [{}] {}", n.id, n.status, n.title);
        if matches!(n.kind, NodeKind::Bug | NodeKind::Feature | NodeKind::Note) {
            line = format!("- #{} [{}] {}: {}", n.id, n.status, n.kind, n.title);
        }
        if n.hidden {
            line.push_str(" (hidden by the user)");
        }
        if let Some(s) = n.session_id.and_then(|id| sessions.iter().find(|s| s.id == id)) {
            let (done, total) = s.todo_progress();
            let _ = write!(
                line,
                " — {} session {} on {}, {}, todos {done}/{total}",
                s.agent, s.id, s.machine, s.state
            );
        }
        let deps: Vec<String> = snap
            .edges
            .iter()
            .filter(|e| e.from == n.id)
            .map(|e| match e.kind {
                EdgeKind::DependsOn => format!("depends on {}", title(e.to)),
                EdgeKind::RelatesTo => format!("relates to {}", title(e.to)),
            })
            .collect();
        if !deps.is_empty() {
            let _ = write!(line, "; {}", deps.join(", "));
        }
        let refs: Vec<&str> = snap
            .refs
            .iter()
            .filter(|r| r.node_id == n.id)
            .map(|r| r.key.as_str())
            .collect();
        if !refs.is_empty() {
            let _ = write!(line, "; refs: {}", refs.join(", "));
        }
        let _ = writeln!(out, "{line}");
        if let Some(first) = n.body.lines().find(|l| !l.trim().is_empty()) {
            let _ = writeln!(out, "    {}", first.chars().take(160).collect::<String>());
        }
    }
}

impl NomdMcp {
    /// The session this agent runs in.
    async fn current_session(&self) -> Result<Session, String> {
        let machine = super::machine_name(&self.client.config);
        let sessions = self.client.sessions().await.map_err(err)?;
        pick_session(sessions, &machine, &self.cwd, &agent_session_ids()).ok_or_else(|| {
            format!(
                "no session reported for {} on machine {machine}; are the agent hooks set up?",
                self.cwd
            )
        })
    }
}

#[tool_router]
impl NomdMcp {
    pub fn new(client: Client, cwd: String) -> Self {
        Self {
            client: Arc::new(client),
            cwd,
            tool_router: Self::tool_router(),
        }
    }

    #[tool(description = "Overview of the user's work: the nodes (tasks, notes, agent sessions) of one or all desks, with their status (set by the user), dependencies and references. Node ids are shown as #id.")]
    async fn desk_overview(&self, Parameters(arg): Parameters<DeskArg>) -> ToolResult {
        let desks = self.client.desks().await.map_err(err)?;
        let sessions = self.client.sessions().await.map_err(err)?;
        let mut out = String::new();
        for d in desks.iter().filter(|d| arg.desk.is_none_or(|id| id == d.id)) {
            let snap = self.client.snapshot(d.id).await.map_err(err)?;
            describe_desk(&mut out, &snap, &sessions);
            out.push('\n');
        }
        if out.is_empty() {
            out = "No desks.".into();
        }
        Ok(out)
    }

    #[tool(description = "Create a node (task, bug, feature or note) on a desk, optionally depending on other nodes and with references.")]
    async fn create_node(&self, Parameters(a): Parameters<CreateNodeArgs>) -> ToolResult {
        let kind = match a.kind.as_deref().map(str::parse::<NodeKind>) {
            None => NodeKind::Task,
            Some(Ok(k)) if NodeKind::PLAIN.contains(&k) => k,
            Some(_) => return Err(format!("unknown kind {:?}: use task, bug, feature or note", a.kind.unwrap_or_default())),
        };
        let new = NewNode {
            kind,
            title: a.title,
            body: a.body.unwrap_or_default(),
            ..Default::default()
        };
        let n = self.client.create_node(a.desk, &new).await.map_err(err)?;
        let mut out = format!("Created node #{} on desk #{}.", n.id, n.desk_id);
        // created in a session that has a card on this desk: hang it off that card
        if let Ok(s) = self.current_session().await
            && let Ok(snap) = self.client.snapshot(a.desk).await
            && let Some(card) = snap.nodes.iter().find(|c| c.session_id == Some(s.id))
        {
            let e = NewEdge { from: n.id, to: card.id, kind: EdgeKind::RelatesTo };
            if self.client.create_edge(a.desk, &e).await.is_ok() {
                let _ = write!(out, " Relates to #{} (this session's card).", card.id);
            }
        }
        for to in a.depends_on {
            let e = NewEdge { from: n.id, to, kind: EdgeKind::DependsOn };
            match self.client.create_edge(a.desk, &e).await {
                Ok(_) => { let _ = write!(out, " Depends on #{to}."); }
                Err(e) => { let _ = write!(out, " Could not add dependency on #{to}: {e:#}."); }
            }
        }
        for url in a.refs {
            if let Err(e) = self.client.add_ref(n.id, &url).await {
                let _ = write!(out, " Could not add reference {url}: {e:#}.");
            }
        }
        Ok(out)
    }

    #[tool(description = "Update a node's title, notes or status (todo, doing, blocked, done). Set the card you worked on to done when finished, or to blocked with the reason in its notes.")]
    async fn update_node(&self, Parameters(a): Parameters<UpdateNodeArgs>) -> ToolResult {
        let status = match a.status.as_deref().map(str::parse::<NodeStatus>) {
            None => None,
            Some(Ok(s)) => Some(s),
            Some(Err(_)) => return Err(format!("unknown status {:?}: use todo, doing, blocked or done", a.status.unwrap_or_default())),
        };
        let current = self.client.node(a.node).await.map_err(err)?;
        let upd = UpdateNode {
            version: Some(current.version),
            title: a.title,
            body: a.body,
            status,
            ..Default::default()
        };
        let n = self.client.update_node(a.node, &upd).await.map_err(err)?;
        Ok(format!("Node #{} is now: [{}] {}.", n.id, n.status, n.title))
    }

    #[tool(description = "Connect two nodes on the same desk: `from` depends on `to` (default), or relates to it.")]
    async fn connect_nodes(&self, Parameters(a): Parameters<ConnectArgs>) -> ToolResult {
        let kind = match a.kind.as_deref() {
            None | Some("depends_on") => EdgeKind::DependsOn,
            Some("relates_to") => EdgeKind::RelatesTo,
            Some(other) => return Err(format!("unknown kind {other:?}")),
        };
        let from = self.client.node(a.from).await.map_err(err)?;
        let e = NewEdge { from: a.from, to: a.to, kind };
        self.client.create_edge(from.desk_id, &e).await.map_err(err)?;
        Ok(format!("Connected #{} {} #{}.", a.from, kind, a.to))
    }

    #[tool(description = "Add a reference (GitHub issue/PR, JIRA issue, link) to a node.")]
    async fn add_reference(&self, Parameters(a): Parameters<AddRefArgs>) -> ToolResult {
        let r = self.client.add_ref(a.node, &a.url).await.map_err(err)?;
        Ok(format!("Added {} {} to #{}.", r.kind, r.key, a.node))
    }

    #[tool(description = "Show the nomd record of this agent session: state, todos, summary, and how to resume it.")]
    async fn current_session_info(&self) -> ToolResult {
        let s = self.current_session().await?;
        let mut out = format!(
            "Session {} ({} on {}), {}: {}\nResume: nomd resume {}\n",
            s.id, s.agent, s.machine, s.state, s.display_title(), s.id
        );
        // the cards showing this session (e.g. the card it was started for)
        if let Ok(desks) = self.client.desks().await {
            for d in desks {
                if let Ok(snap) = self.client.snapshot(d.id).await {
                    for c in snap.nodes.iter().filter(|c| c.session_id == Some(s.id)) {
                        let _ = writeln!(out, "Card: #{} [{}] {} (desk \"{}\")", c.id, c.status, c.title, d.name);
                    }
                }
            }
        }
        if let Some(l) = s.last_state() {
            let at = l.at.and_then(|t| t.to_offset(time::UtcOffset::UTC).format(format_description!(" ([year]-[month]-[day] [hour]:[minute] UTC)")).ok()).unwrap_or_default();
            let _ = writeln!(out, "{}{at}: {}", l.label, l.text);
        }
        if let Some(summary) = &s.summary {
            let _ = writeln!(out, "Summary: {summary}");
        }
        for t in &s.todos {
            let _ = writeln!(out, "- [{}] {}", t.status, t.content);
        }
        Ok(out)
    }

    #[tool(description = "Record where the work of this session stands and what comes next (a handoff note). Call it before stopping, so the work can be resumed later, also on another machine.")]
    async fn set_session_summary(&self, Parameters(a): Parameters<SummaryArgs>) -> ToolResult {
        let s = self.current_session().await?;
        let report = SessionReport {
            agent: s.agent.clone(),
            external_id: s.external_id.clone(),
            summary: Some(a.summary),
            title: a.title,
            event: Some("summary".into()),
            ..Default::default()
        };
        self.client.report(&report).await.map_err(|e| e.to_string())?;
        Ok(format!("Saved the summary of session {}.", s.id))
    }
}

/// Session ids the agent puts into the environment of its MCP servers:
/// (agent, id). Codex: the session id if set, else the thread id (which is
/// the session id on the main thread).
fn agent_session_ids() -> Vec<(&'static str, String)> {
    let var = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
    let mut ids = Vec::new();
    if let Some(id) = var("CLAUDE_CODE_SESSION_ID") {
        ids.push(("claude", id));
    }
    for k in ["CODEX_SESSION_ID", "CODEX_THREAD_ID"] {
        if let Some(id) = var(k) {
            ids.push(("codex", id));
        }
    }
    ids
}

/// The session of this agent: the one with the agent's own session id; else
/// (other agents, older versions, a subagent) the most recent one on this
/// machine in the current directory.
fn pick_session(sessions: Vec<Session>, machine: &str, cwd: &str, ids: &[(&str, String)]) -> Option<Session> {
    let mine = |s: &&Session| s.machine == machine;
    if let Some(s) = sessions
        .iter()
        .filter(mine)
        .find(|s| ids.iter().any(|(agent, id)| s.agent == *agent && s.external_id == *id))
    {
        return Some(s.clone());
    }
    let mut candidates: Vec<Session> = sessions
        .into_iter()
        .filter(|s| s.machine == machine && s.cwd.as_deref() == Some(cwd))
        .collect();
    candidates.sort_by_key(|s| {
        (
            !matches!(s.state, SessionState::Active | SessionState::Waiting | SessionState::FollowUp | SessionState::Idle),
            std::cmp::Reverse(s.last_activity_at),
        )
    });
    candidates.into_iter().next()
}

#[tool_handler(
    router = self.tool_router,
    name = "nomd",
    instructions = "nomd is the user's personal work desk: tasks and notes as nodes with dependencies, references to GitHub/JIRA, and the coding-agent sessions working on them. Use desk_overview to see what the user is working on; before finishing, record a handoff note with set_session_summary."
)]
impl rmcp::ServerHandler for NomdMcp {}

pub async fn serve(client: Client) -> anyhow::Result<()> {
    let cwd = std::env::current_dir()?.display().to_string();
    let service = NomdMcp::new(client, cwd).serve(rmcp::transport::stdio()).await?;
    service.waiting().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::{Duration, OffsetDateTime};

    fn session(id: i64, agent: &str, ext: &str, cwd: &str, minutes_ago: i64) -> Session {
        let at = (OffsetDateTime::now_utc() - Duration::minutes(minutes_ago)).format(&time::format_description::well_known::Rfc3339).unwrap();
        serde_json::from_value(serde_json::json!({
            "id": id, "machine_id": 1, "machine": "laptop", "agent": agent, "external_id": ext,
            "cwd": cwd, "git_repo": null, "git_branch": null, "title": null, "summary": null,
            "last_prompt": null, "state": "active", "resume_cmd": null, "started_at": at,
            "last_activity_at": at, "todos": [], "version": 1
        }))
        .unwrap()
    }

    #[test]
    fn picks_by_the_agents_session_id_then_by_directory() {
        // two sessions in the same directory: the id decides, not recency
        let list = vec![session(1, "claude", "aaa", "/src", 10), session(2, "claude", "bbb", "/src", 1)];
        let ids = vec![("claude", "aaa".to_string())];
        assert_eq!(pick_session(list.clone(), "laptop", "/src", &ids).map(|s| s.id), Some(1));
        // unknown id (e.g. a subagent's thread): the most recent one in the directory
        let ids = vec![("codex", "zzz".to_string())];
        assert_eq!(pick_session(list.clone(), "laptop", "/src", &ids).map(|s| s.id), Some(2));
        // another machine never matches
        assert_eq!(pick_session(list, "server", "/src", &[]).map(|s| s.id), None);
    }
}
