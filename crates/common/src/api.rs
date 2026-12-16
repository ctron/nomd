//! JSON request/response bodies of the REST API.

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub remember_me: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Me {
    pub id: i64,
    pub username: String,
    #[serde(default)]
    pub move_links: MoveLinks,
}

/// User settings that can be changed.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UpdateMe {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub move_links: Option<MoveLinks>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ErrorBody {
    pub error: String,
}

/// Header carrying the id of the browser tab (or client) that made a change.
/// Change events carry it back, so a client can skip its own echoes.
pub const ORIGIN_HEADER: &str = "x-nomd-origin";

// ---------------------------------------------------------------- desks

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Desk {
    pub id: i64,
    pub name: String,
    pub version: i64,
    /// View setting: done cards are not shown
    #[serde(default)]
    pub hide_done: bool,
    /// View setting: hidden cards are shown (faded)
    #[serde(default)]
    pub show_hidden: bool,
    /// Shown in the navigation bar and first in the desk list
    #[serde(default)]
    pub pinned: bool,
    /// Number of cards on the desk (only in desk lists)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cards: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NewDesk {
    pub name: String,
}

/// Partial update. A rename needs `version` (409 if the desk changed meanwhile).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UpdateDesk {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hide_done: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_hidden: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned: Option<bool>,
}

// ---------------------------------------------------------------- nodes

macro_rules! string_enum {
    ($(#[$m:meta])* $name:ident { $($(#[$vm:meta])* $variant:ident = $s:literal),+ $(,)? } default $default:ident) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($(#[$vm])* $variant),+ }

        impl $name {
            pub const ALL: &[Self] = &[$(Self::$variant),+];
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $s),+ }
            }
        }

        impl Default for $name {
            fn default() -> Self { Self::$default }
        }

        impl std::str::FromStr for $name {
            type Err = String;
            fn from_str(s: &str) -> Result<Self, String> {
                match s {
                    $($s => Ok(Self::$variant),)+
                    _ => Err(format!("invalid {}: {s:?}", stringify!($name))),
                }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

string_enum!(NodeKind {
    Task = "task",
    Note = "note",
    Bug = "bug",
    Feature = "feature",
    Session = "session",
    /// Stands for another desk: cards dropped on it move there
    Portal = "portal",
} default Task);

impl NodeKind {
    /// The kinds a user can pick for a card (sessions and portals come from
    /// what they stand for).
    pub const PLAIN: [NodeKind; 4] = [NodeKind::Task, NodeKind::Bug, NodeKind::Feature, NodeKind::Note];
}

string_enum!(
    /// What happens to the connections of a card that moves to another desk.
    MoveLinks {
        /// They attach to the portal the card was dropped on
        Portal = "portal",
        /// They become card-link references on both cards
        Reference = "reference",
        Both = "both",
    } default Portal
);
string_enum!(NodeStatus { Todo = "todo", Doing = "doing", Blocked = "blocked", Done = "done" } default Todo);
string_enum!(
    /// `DependsOn`: `from` depends on `to`.
    EdgeKind { DependsOn = "depends_on", RelatesTo = "relates_to" } default DependsOn
);

pub const DEFAULT_NODE_W: f64 = 220.0;
pub const DEFAULT_NODE_H: f64 = 96.0;
pub const SESSION_NODE_H: f64 = 172.0;
pub const PORTAL_NODE_W: f64 = 180.0;
pub const PORTAL_NODE_H: f64 = 84.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: i64,
    pub desk_id: i64,
    pub kind: NodeKind,
    pub title: String,
    pub body: String,
    pub status: NodeStatus,
    pub color: Option<String>,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// For session nodes: the linked coding-assistant session
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<i64>,
    /// For portals: the desk they lead to
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_desk_id: Option<i64>,
    /// Put away by the user (independent of the status)
    #[serde(default)]
    pub hidden: bool,
    #[serde(default, with = "time::serde::rfc3339::option", skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<OffsetDateTime>,
    pub version: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct NewNode {
    #[serde(default)]
    pub kind: NodeKind,
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub status: NodeStatus,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    /// Creates a session node (kind must be `session`)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<i64>,
    /// Creates a portal to this desk (kind must be `portal`)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_desk_id: Option<i64>,
}

/// Move a card to another desk: dropped on a portal, or picked from a list
/// (`desk`; through a portal to that desk on this desk, if there is one).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MoveNode {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub portal: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desk: Option<i64>,
}

/// A connection of a card to a card on another desk, remembered when one of
/// them moved; it comes back when they are on one desk again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemoteLink {
    pub id: i64,
    pub kind: EdgeKind,
    /// this card -> the other one (else the other way round)
    pub outgoing: bool,
    pub node_id: i64,
    pub title: String,
    pub desk_id: i64,
    pub desk: String,
}

/// For `Option<Option<T>>` fields: a `null` in the JSON is `Some(None)`, and
/// not, as by default, the same as a missing field.
fn present<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(d).map(Some)
}

/// Partial update. When `version` is given, the update fails with 409 if the
/// node changed meanwhile; without it, last write wins (used for moving nodes).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UpdateNode {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<NodeKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<NodeStatus>,
    /// `Some(None)` clears the color
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub color: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub w: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub h: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    /// Make a plain card the card of this session (a session dropped on it)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<i64>,
}

string_enum!(
    /// Agents a session can be started for, from a card (`nomd start`)
    StartAgent {
        Claude = "claude",
        Codex = "codex",
        Opencode = "opencode",
    } default Claude
);

/// `POST /api/nodes/{id}/start`: an agent session is about to be started for
/// this card (`nomd start`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NewStart {
    pub agent: StartAgent,
    /// The session id given to the agent, if it lets us choose one
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Start even if the card has a session (it then follows the new one)
    #[serde(default)]
    pub force: bool,
    /// Continue the card from this session, using its saved handoff note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_session: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StartTicket {
    /// Passed to the agent as `NOMD_START`; its hooks send it back
    pub token: String,
    /// First prompt for the agent
    pub prompt: String,
}

// ---------------------------------------------------------------- edges

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Edge {
    pub id: i64,
    pub desk_id: i64,
    pub from: i64,
    pub to: i64,
    pub kind: EdgeKind,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NewEdge {
    pub from: i64,
    pub to: i64,
    #[serde(default)]
    pub kind: EdgeKind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeskSnapshot {
    pub desk: Desk,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    #[serde(default)]
    pub refs: Vec<Ref>,
}

// ---------------------------------------------------------------- live events

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum Change {
    Desk(Desk),
    DeskDeleted { id: i64 },
    Node(Node),
    /// Edges of the node are deleted with it, without separate events.
    NodeDeleted { id: i64, desk_id: i64 },
    Edge(Edge),
    EdgeDeleted { id: i64, desk_id: i64 },
    Ref(Ref),
    RefDeleted { id: i64, node_id: i64, desk_id: i64 },
    /// Sessions are not bound to a desk.
    Session(Box<Session>),
    SessionDeleted { id: i64 },
}

impl Change {
    /// The desk a change belongs to, `None` for user-wide changes (sessions).
    pub fn desk_id(&self) -> Option<i64> {
        Some(match self {
            Self::Desk(d) => d.id,
            Self::DeskDeleted { id } => *id,
            Self::Node(n) => n.desk_id,
            Self::NodeDeleted { desk_id, .. }
            | Self::EdgeDeleted { desk_id, .. }
            | Self::RefDeleted { desk_id, .. } => *desk_id,
            Self::Ref(r) => r.desk_id,
            Self::Edge(e) => e.desk_id,
            Self::Session(_) | Self::SessionDeleted { .. } => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChangeEvent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    #[serde(flatten)]
    pub change: Change,
}

/// Messages on the `/api/events` stream.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum ServerEvent {
    /// Sent first on every (re)connect; clients load or reload their state after it.
    Hello,
    /// Events were dropped (slow client); reload the state.
    Resync,
    Change(Box<ChangeEvent>),
}

// ---------------------------------------------------------------- references

string_enum!(RefKind {
    GithubIssue = "github_issue",
    GithubPr = "github_pr",
    Jira = "jira",
    Url = "url",
    /// Another nomd card (`#<id>`)
    Card = "card",
} default Url);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Ref {
    pub id: i64,
    pub node_id: i64,
    pub desk_id: i64,
    pub kind: RefKind,
    pub key: String,
    pub url: String,
    /// Fetched from GitHub/JIRA (for card links: the card's title)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// As GitHub/JIRA names it: `open`, `merged`, `draft`, `In Review`, ...
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// The state, normalized
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<RefStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
    /// CI and merge readiness of an open GitHub PR
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci: Option<CiStatus>,
    /// Why the last fetch failed (no connection for the host, not visible, ...)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetch_error: Option<String>,
    #[serde(default, with = "time::serde::rfc3339::option", skip_serializing_if = "Option::is_none")]
    pub fetched_at: Option<OffsetDateTime>,
}

impl RefKind {
    /// GitHub issues/PRs and JIRA issues: fetched from their system
    pub fn is_remote(self) -> bool {
        matches!(self, Self::GithubIssue | Self::GithubPr | Self::Jira)
    }
}

string_enum!(
    /// A referenced item's state, normalized: `Active` is in progress (a JIRA
    /// status of that category, a draft PR), `Closed` also means merged/done.
    RefStatus { Open = "open", Active = "active", Closed = "closed" } default Open
);

string_enum!(
    /// Combined check result and merge readiness for a pull request.
    CiStatus { Success = "success", Pending = "pending", Failure = "failure", Ready = "ready", NeedsUpdate = "needs_update" } default Pending
);

/// Should the card be offered to be set done: it isn't, and everything it
/// references on GitHub/JIRA (at least one) is closed.
pub fn all_refs_closed<'a>(refs: impl IntoIterator<Item = &'a Ref>) -> bool {
    let mut any = false;
    for r in refs.into_iter().filter(|r| r.kind.is_remote()) {
        if r.status != Some(RefStatus::Closed) {
            return false;
        }
        any = true;
    }
    any
}

// ---------------------------------------------------------------- integrations

string_enum!(IntegrationKind { Github = "github", Jira = "jira" } default Github);
string_enum!(
    /// `Basic`: user name (the JIRA Cloud account email) and API token;
    /// `Token`: a bearer token (GitHub token, JIRA Server/DC personal access
    /// token); `None`: anonymous, only what is public.
    IntegrationAuth { None = "none", Token = "token", Basic = "basic" } default None
);

/// A connection to GitHub or a JIRA instance. The secret is never sent back.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Integration {
    pub id: i64,
    pub kind: IntegrationKind,
    pub name: String,
    /// Web address; references are matched to the connection by its host
    pub base_url: String,
    pub api_url: String,
    pub auth: IntegrationAuth,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    pub has_secret: bool,
    /// Who the connection acts as, from the last check
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    #[serde(default, with = "time::serde::rfc3339::option", skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<OffsetDateTime>,
    /// The search the import starts with, if there is a sensible one
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_query: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct NewIntegration {
    pub kind: IntegrationKind,
    /// Defaults to "GitHub" or the JIRA host
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Defaults to https://github.com for GitHub
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// Defaults to https://api.github.com (GitHub Enterprise: <base>/api/v3),
    /// for JIRA the base URL
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_url: Option<String>,
    #[serde(default)]
    pub auth: IntegrationAuth,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
}

/// Only the fields that are set change; a new secret replaces the old one.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UpdateIntegration {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<IntegrationAuth>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    /// Where the API is, when not where the web address says; empty: the default again
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_url: Option<String>,
}

/// A search result, to be imported as a card.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportItem {
    pub url: String,
    pub key: String,
    pub title: String,
    pub state: String,
    pub status: RefStatus,
    /// The kind the card gets
    pub kind: NodeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
    /// One of the user's cards references it already
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_desk: Option<DeskName>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeskName {
    pub id: i64,
    pub name: String,
}

/// The cards made by an import, with their references.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Imported {
    pub nodes: Vec<Node>,
    pub refs: Vec<Ref>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ImportRequest {
    pub urls: Vec<String>,
    /// Where the first card goes; the others are laid out in a grid
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NewRef {
    /// A URL or `owner/repo#123`
    pub url: String,
}

// ---------------------------------------------------------------- machines & tokens

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Machine {
    pub id: i64,
    pub name: String,
    pub hostname: Option<String>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub last_seen_at: Option<OffsetDateTime>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ApiToken {
    pub id: i64,
    pub name: String,
    pub machine_id: Option<i64>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub last_used_at: Option<OffsetDateTime>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NewToken {
    pub name: String,
    /// Name of the machine the token is for; created if missing.
    pub machine: String,
}

/// Returned once on token creation.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CreatedToken {
    pub token: ApiToken,
    pub machine: Machine,
    /// The secret; it cannot be retrieved later.
    pub secret: String,
}

/// `nomd login`: exchange credentials for a machine token.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MachineLogin {
    pub username: String,
    pub password: String,
    pub machine: String,
    #[serde(default)]
    pub hostname: Option<String>,
}

// ---------------------------------------------------------------- sessions

string_enum!(SessionState {
    /// The agent is working
    Active = "active",
    /// The agent needs input or a permission decision
    Waiting = "waiting",
    /// Turn finished with a question the user may follow up on (e.g. "Shall
    /// I commit?"); nothing is blocked
    FollowUp = "follow_up",
    /// Turn finished, waiting for the next prompt
    Idle = "idle",
    /// The agent process exited (the session can be resumed)
    Ended = "ended",
    /// Done with, hidden by default
    Archived = "archived",
} default Active);

pub const APPROVAL_NEEDED: &str = "Approval needed";

impl SessionState {
    /// For people: waiting means the agent needs the user (a question, a
    /// permission), idle that its turn is finished. `Display` stays the wire
    /// name, so it parses back (`--state`, the API).
    pub fn label(self) -> &'static str {
        match self {
            Self::Waiting => "needs input",
            Self::FollowUp => "follow-up",
            other => other.as_str(),
        }
    }
}

string_enum!(TodoStatus {
    Pending = "pending",
    InProgress = "in_progress",
    Completed = "completed",
} default Pending);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Todo {
    pub content: String,
    #[serde(default)]
    pub status: TodoStatus,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub id: i64,
    pub machine_id: i64,
    pub machine: String,
    /// claude, opencode, codex, vibe, ...
    pub agent: String,
    pub external_id: String,
    pub cwd: Option<String>,
    pub git_repo: Option<String>,
    pub git_branch: Option<String>,
    pub title: Option<String>,
    pub summary: Option<String>,
    /// When the handoff was last saved or cleared.
    #[serde(default, with = "time::serde::rfc3339::option", skip_serializing_if = "Option::is_none")]
    pub summary_at: Option<OffsetDateTime>,
    pub last_prompt: Option<String>,
    /// What the agent is doing or asking about in its current state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
    pub state: SessionState,
    pub resume_cmd: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub last_activity_at: OffsetDateTime,
    pub todos: Vec<Todo>,
    /// Last known state: the agent's own recap of the session (e.g. Claude
    /// Code's "recap" shown when returning to a session)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recap: Option<String>,
    #[serde(default, with = "time::serde::rfc3339::option", skip_serializing_if = "Option::is_none")]
    pub recap_at: Option<OffsetDateTime>,
    /// The agent's latest message
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_message: Option<String>,
    #[serde(default, with = "time::serde::rfc3339::option", skip_serializing_if = "Option::is_none")]
    pub last_message_at: Option<OffsetDateTime>,
    /// When the user dealt with the session (placed it on a desk or ticked it
    /// off); unseen sessions are listed in the desks' session inbox
    #[serde(default, with = "time::serde::rfc3339::option", skip_serializing_if = "Option::is_none")]
    pub seen_at: Option<OffsetDateTime>,
    pub version: i64,
}

/// What [`Session::last_state`] shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LastState<'a> {
    /// "Last known state" or "Last message"
    pub label: &'static str,
    pub text: &'a str,
    pub at: Option<OffsetDateTime>,
}

impl Session {
    pub fn display_title(&self) -> String {
        self.title
            .clone()
            .or_else(|| self.git_branch.as_ref().map(|b| format!("{} @ {b}", self.agent)))
            .unwrap_or_else(|| format!("{} session", self.agent))
    }

    /// Where the session stands, in the agent's words: its recap, or, when
    /// there is none, its last message once it is no longer working.
    pub fn last_state(&self) -> Option<LastState<'_>> {
        if let Some(text) = &self.recap {
            return Some(LastState { label: "Last known state", text, at: self.recap_at });
        }
        let working = matches!(self.state, SessionState::Active | SessionState::Waiting);
        match &self.last_message {
            Some(text) if !working => Some(LastState { label: "Last message", text, at: self.last_message_at }),
            _ => None,
        }
    }

    pub fn todo_progress(&self) -> (usize, usize) {
        let done = self.todos.iter().filter(|t| t.status == TodoStatus::Completed).count();
        (done, self.todos.len())
    }
}

/// What agents report (via hooks, the CLI or MCP). Only fields that are set
/// are changed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionReport {
    pub agent: String,
    pub external_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// Current action or question. A report that sets the state replaces it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<SessionState>,
    /// Replaces the todo list when present
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub todos: Option<Vec<Todo>>,
    /// The agent's latest recap; only stored if newer than the current one
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recap: Option<String>,
    /// When the recap was written (default: the time of the report)
    #[serde(default, with = "time::serde::rfc3339::option", skip_serializing_if = "Option::is_none")]
    pub recap_at: Option<OffsetDateTime>,
    /// The agent's latest message, dated by `last_message_at` or `at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_message: Option<String>,
    #[serde(default, with = "time::serde::rfc3339::option", skip_serializing_if = "Option::is_none")]
    pub last_message_at: Option<OffsetDateTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_cmd: Option<String>,
    /// Name of the reported event, for the activity log (e.g. `prompt`, `stop`)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
    /// When it happened (reports may be delivered late from the offline queue)
    #[serde(default, with = "time::serde::rfc3339::option", skip_serializing_if = "Option::is_none")]
    pub at: Option<OffsetDateTime>,
    /// From `nomd start` (env `NOMD_START`): ties the session to its card
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_token: Option<String>,
    /// [`crate::start::prompt_hash`] of a submitted prompt (sent even when the
    /// prompt itself is not): the first prompt of a started session ties it to
    /// its card when the token can't reach the hook
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_hash: Option<String>,
}

impl SessionReport {
    /// Cut free text to the limits in [`crate::text`].
    pub fn clip_text(&mut self) {
        use crate::text::{MAX_ACTIVITY, MAX_MESSAGE, MAX_PROMPT, MAX_RECAP, MAX_SUMMARY, clip};
        for (field, max) in [
            (&mut self.prompt, MAX_PROMPT),
            (&mut self.activity, MAX_ACTIVITY),
            (&mut self.recap, MAX_RECAP),
            (&mut self.last_message, MAX_MESSAGE),
            (&mut self.summary, MAX_SUMMARY),
        ] {
            if let Some(v) = field {
                *v = clip(v, max);
            }
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UpdateSession {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<SessionState>,
    /// Replaces the handoff note; an empty text removes it
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Mark the session as seen (true) or put it back into the inbox (false)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<bool>,
}
