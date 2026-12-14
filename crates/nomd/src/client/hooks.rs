//! Mapping the hook payloads of coding agents to session reports.

use nomd_common::api::{APPROVAL_NEEDED, SessionReport, SessionState, Todo, TodoStatus};
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use time::format_description::well_known::Rfc3339;
use time::{OffsetDateTime, UtcOffset};

/// Options that affect what is reported.
pub struct HookOptions {
    pub send_prompts: bool,
    pub send_messages: bool,
}

/// Agents with native hook support. Others can pipe a `SessionReport` as
/// JSON into `nomd hook generic`.
pub trait AgentAdapter {
    fn agent(&self) -> &'static str;
    /// `None`: nothing worth reporting.
    fn parse(&self, payload: &Value, opts: &HookOptions) -> Option<SessionReport>;
    /// The agent's latest own recap of the session ("last known state"),
    /// with the time it was written.
    fn recap(&self, _payload: &Value) -> Option<(String, OffsetDateTime)> {
        None
    }
    /// What the agent expects on stdout for this payload, if anything.
    fn reply(&self, _payload: &Value) -> Option<&'static str> {
        None
    }
    /// The latest user-visible assistant message, with the time it was written.
    fn message(&self, payload: &Value) -> Option<(String, OffsetDateTime)> {
        last_assistant_message(self.agent(), payload)
    }
}

pub fn adapter(name: &str) -> Option<Box<dyn AgentAdapter>> {
    match name {
        "claude" | "claude-code" => Some(Box::new(ClaudeCode)),
        "codex" => Some(Box::new(Codex)),
        "opencode" => Some(Box::new(Opencode)),
        _ => None,
    }
}

fn str_field(v: &Value, key: &str) -> Option<String> {
    v.get(key)?.as_str().map(str::to_string).filter(|s| !s.is_empty())
}

/// A `todos` array as written by todo tools (`content` + `status`).
pub fn parse_todos(v: &Value) -> Option<Vec<Todo>> {
    let items = v.as_array()?;
    Some(
        items
            .iter()
            .filter_map(|t| {
                let content = str_field(t, "content")
                    .or_else(|| str_field(t, "step"))
                    .or_else(|| str_field(t, "subject"))?;
                let status = match t.get("status").and_then(Value::as_str) {
                    Some("completed" | "done") => TodoStatus::Completed,
                    Some("in_progress" | "in-progress" | "active") => TodoStatus::InProgress,
                    _ => TodoStatus::Pending,
                };
                Some(Todo { content, status })
            })
            .collect(),
    )
}

/// Claude Code hooks: SessionStart, UserPromptSubmit, PreToolUse, PostToolUse
/// (todo list updates and answered questions), Notification, Stop, SessionEnd, PreCompact.
pub struct ClaudeCode;

impl AgentAdapter for ClaudeCode {
    fn agent(&self) -> &'static str {
        "claude"
    }

    fn parse(&self, v: &Value, opts: &HookOptions) -> Option<SessionReport> {
        let external_id = str_field(v, "session_id")?;
        let event = str_field(v, "hook_event_name").unwrap_or_default();
        let mut r = SessionReport {
            agent: self.agent().into(),
            external_id,
            cwd: str_field(v, "cwd"),
            ..Default::default()
        };

        match event.as_str() {
            "SessionStart" => {
                r.state = Some(SessionState::Active);
                r.event = Some(match str_field(v, "source") {
                    Some(src) => format!("start:{src}"),
                    None => "start".into(),
                });
            }
            "UserPromptSubmit" => {
                r.state = Some(SessionState::Active);
                r.event = Some("prompt".into());
                let prompt = str_field(v, "prompt");
                // recognizes the first prompt of `nomd start`, even when prompts aren't sent
                r.prompt_hash = prompt.as_deref().map(nomd_common::start::prompt_hash);
                if opts.send_prompts {
                    r.prompt = prompt;
                }
            }
            // the agent asks the user with its question tool; answered when it returns
            "PreToolUse" if is_question_tool(v) => {
                asking(&mut r, v, opts);
            }
            "PostToolUse" if is_question_tool(v) => {
                r.state = Some(SessionState::Active);
                r.event = Some("answered".into());
            }
            "PreToolUse" => tool_activity(&mut r, v)?,
            "PostToolUse" => {
                tool_finished(&mut r, v.get("tool_input").and_then(|i| i.get("todos")));
            }
            "Notification" => match str_field(v, "notification_type").as_deref() {
                Some("permission_prompt") => {
                    r.state = Some(SessionState::Waiting);
                    r.event = Some("permission".into());
                    r.activity = Some(APPROVAL_NEEDED.into());
                }
                Some("elicitation_dialog" | "elicitation_url_dialog") => {
                    r.state = Some(SessionState::Waiting);
                    r.event = Some("elicitation".into());
                }
                Some("elicitation_complete" | "elicitation_response") => {
                    r.state = Some(SessionState::Active);
                    r.event = Some("answered".into());
                }
                // "idle_prompt" is a reminder of a finished turn (the state
                // is already known from Stop); "auth_success" doesn't matter
                Some(_) => return None,
                // older versions don't tell the type
                None => {
                    r.state = Some(SessionState::Waiting);
                    r.event = Some("notification".into());
                }
            },
            "Stop" => stopped(&mut r, v, opts),
            "SubagentStop" => return None,
            "SessionEnd" => {
                r.state = Some(SessionState::Ended);
                r.event = Some(match str_field(v, "reason") {
                    Some(reason) => format!("end:{reason}"),
                    None => "end".into(),
                });
            }
            "PreCompact" => r.event = Some("compact".into()),
            "" => return None,
            other => r.event = Some(other.to_ascii_lowercase()),
        }
        Some(r)
    }

    /// Claude Code writes its recap ("while you were away") into the
    /// transcript as a `system` entry with subtype `away_summary`.
    fn recap(&self, v: &Value) -> Option<(String, OffsetDateTime)> {
        claude_recap(Path::new(&str_field(v, "transcript_path")?))
    }
}

/// OpenAI Codex CLI hooks (0.124+): SessionStart, UserPromptSubmit, PreToolUse,
/// PostToolUse (plan updates via `update_plan`), PermissionRequest, Stop,
/// Interrupt, SessionEnd.
pub struct Codex;

impl AgentAdapter for Codex {
    fn agent(&self) -> &'static str {
        "codex"
    }

    fn parse(&self, v: &Value, opts: &HookOptions) -> Option<SessionReport> {
        let external_id = str_field(v, "session_id")?;
        let event = str_field(v, "hook_event_name").unwrap_or_default();
        let mut r = SessionReport {
            agent: self.agent().into(),
            external_id,
            cwd: str_field(v, "cwd"),
            ..Default::default()
        };
        match event.as_str() {
            "SessionStart" => {
                r.state = Some(SessionState::Active);
                r.event = Some(match str_field(v, "source") {
                    Some(src) => format!("start:{src}"),
                    None => "start".into(),
                });
            }
            "UserPromptSubmit" => {
                r.state = Some(SessionState::Active);
                r.event = Some("prompt".into());
                let prompt = str_field(v, "prompt");
                // recognizes the first prompt of `nomd start`, even when prompts aren't sent
                r.prompt_hash = prompt.as_deref().map(nomd_common::start::prompt_hash);
                if opts.send_prompts {
                    r.prompt = prompt;
                }
            }
            // the agent asks the user (request_user_input); answered when it returns
            "PreToolUse" if is_question_tool(v) => {
                asking(&mut r, v, opts);
            }
            "PostToolUse" if is_question_tool(v) => {
                r.state = Some(SessionState::Active);
                r.event = Some("answered".into());
            }
            "PreToolUse" => tool_activity(&mut r, v)?,
            "PostToolUse" => {
                // the plan: {"explanation": .., "plan": [{"step": .., "status": ..}]}
                tool_finished(&mut r, v.get("tool_input").and_then(|i| i.get("plan").or_else(|| i.get("todos"))));
            }
            "PermissionRequest" => {
                r.state = Some(SessionState::Waiting);
                r.event = Some("permission".into());
                r.activity = Some(APPROVAL_NEEDED.into());
            }
            "Stop" => stopped(&mut r, v, opts),
            "Interrupt" => {
                r.state = Some(SessionState::Idle);
                r.event = Some("interrupt".into());
            }
            "SessionEnd" => {
                r.state = Some(SessionState::Ended);
                r.event = Some("end".into());
            }
            // subagents report with the parent's session id
            "SubagentStart" | "SubagentStop" | "" => return None,
            "PreCompact" | "PostCompact" => r.event = Some("compact".into()),
            _ => return None,
        }
        Some(r)
    }

    /// Stop and SubagentStop expect JSON on stdout; `{}` lets Codex stop.
    fn reply(&self, v: &Value) -> Option<&'static str> {
        matches!(v.get("hook_event_name").and_then(Value::as_str), Some("Stop" | "SubagentStop")).then_some("{}")
    }
}

/// opencode (v2): the events of its sessions, forwarded by nomd's opencode
/// plugin (`hooks/opencode.js`). Besides the event (`type`, `created` in
/// milliseconds, `data`), the plugin adds `session_id`, `cwd`, `tool_name`
/// (tool events) and `last_assistant_message` (the latest text of the turn).
pub struct Opencode;

impl AgentAdapter for Opencode {
    fn agent(&self) -> &'static str {
        "opencode"
    }

    fn parse(&self, v: &Value, opts: &HookOptions) -> Option<SessionReport> {
        let external_id = str_field(v, "session_id")?;
        let event = str_field(v, "type")?;
        let data = v.get("data").unwrap_or(&Value::Null);
        let mut r = SessionReport {
            agent: self.agent().into(),
            external_id,
            cwd: str_field(v, "cwd"),
            ..Default::default()
        };
        match event.as_str() {
            "session.created" => {
                r.state = Some(SessionState::Active);
                r.event = Some("start".into());
                r.title = str_field(data, "title");
            }
            "session.renamed" => r.title = Some(str_field(data, "title")?),
            "session.inbox.enqueued" => {
                let item = data.get("item")?;
                if item.get("type").and_then(Value::as_str) != Some("user") {
                    return None;
                }
                r.state = Some(SessionState::Active);
                r.event = Some("prompt".into());
                let prompt = item.get("payload").and_then(|p| str_field(p, "text"));
                // recognizes the first prompt of `nomd start`, even when prompts aren't sent
                r.prompt_hash = prompt.as_deref().map(nomd_common::start::prompt_hash);
                if opts.send_prompts {
                    r.prompt = prompt;
                }
            }
            "session.execution.started" => {
                r.state = Some(SessionState::Active);
                r.event = Some("busy".into());
            }
            "session.tool.called" => {
                let tool = str_field(v, "tool_name")?;
                match data.pointer("/input/todos").and_then(parse_todos) {
                    Some(todos) if tool == "todowrite" => {
                        r.state = Some(SessionState::Active);
                        r.todos = Some(todos);
                        r.event = Some("todos".into());
                    }
                    // the question tool asks with a form (see below)
                    _ if tool == "question" => return None,
                    _ => {
                        r.state = Some(SessionState::Active);
                        r.activity = Some(opencode_tool_activity(&tool));
                    }
                }
            }
            // lets the server clear a pending approval
            "session.tool.success" | "session.tool.failed" => r.event = Some("tool_finished".into()),
            "permission.asked" => {
                r.state = Some(SessionState::Waiting);
                r.event = Some("permission".into());
                r.activity = Some(APPROVAL_NEEDED.into());
            }
            "permission.replied" | "form.replied" | "form.cancelled" => {
                r.state = Some(SessionState::Active);
                r.event = Some("answered".into());
            }
            "form.created" => {
                r.state = Some(SessionState::Waiting);
                r.event = Some("question".into());
                if opts.send_messages {
                    let form = data.get("form")?;
                    let fields: Vec<String> = form
                        .get("fields")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter(|f| f.get("hidden") != Some(&Value::Bool(true)))
                        .filter_map(|f| str_field(f, "title").or_else(|| str_field(f, "description")))
                        .collect();
                    r.activity = if fields.is_empty() { str_field(form, "title") } else { Some(fields.join("\n")) };
                }
            }
            "session.execution.succeeded" => stopped(&mut r, v, opts),
            "session.execution.failed" => {
                r.state = Some(SessionState::Idle);
                r.event = Some("failed".into());
                if opts.send_messages {
                    r.last_message = data.pointer("/error/message").and_then(Value::as_str).map(str::to_string);
                }
            }
            "session.execution.interrupted" => {
                r.state = Some(SessionState::Idle);
                r.event = Some("interrupt".into());
            }
            "session.archived" | "session.deleted" => {
                r.state = Some(SessionState::Ended);
                r.event = Some(format!("end:{}", event.trim_start_matches("session.")));
            }
            "session.compaction.started" => r.event = Some("compact".into()),
            _ => return None,
        }
        Some(r)
    }

    /// The plugin sends the latest text of the turn along.
    fn message(&self, v: &Value) -> Option<(String, OffsetDateTime)> {
        let text = str_field(v, "last_assistant_message")?;
        let ms = v.get("created")?.as_i64()?;
        let at = OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000).ok()?;
        (!text.trim().is_empty()).then_some((text, at))
    }
}

fn opencode_tool_activity(tool: &str) -> String {
    match tool {
        "shell" | "execute" => "Running a command".into(),
        "read" => "Reading a file".into(),
        "edit" | "write" | "patch" => "Editing files".into(),
        "grep" | "glob" => "Searching files".into(),
        "webfetch" | "websearch" => "Searching the web".into(),
        "subagent" => "Running a subagent".into(),
        "todowrite" => "Updating the plan".into(),
        _ => format!("Using {tool}"),
    }
}

/// The agents' tools for asking the user a question (with choices).
fn is_question_tool(v: &Value) -> bool {
    matches!(v.get("tool_name").and_then(Value::as_str), Some("AskUserQuestion" | "request_user_input"))
}

fn tool_activity(r: &mut SessionReport, v: &Value) -> Option<()> {
    let tool = str_field(v, "tool_name")?;
    r.state = Some(SessionState::Active);
    r.activity = Some(match tool.as_str() {
        "Bash" | "exec_command" => "Running a command".into(),
        "Read" => "Reading a file".into(),
        "Edit" | "Write" | "apply_patch" => "Editing files".into(),
        "Grep" | "Glob" => "Searching files".into(),
        "TodoWrite" | "update_plan" => "Updating the plan".into(),
        _ => format!("Using {tool}"),
    });
    Some(())
}

fn tool_finished(r: &mut SessionReport, todos: Option<&Value>) {
    if let Some(todos) = todos.and_then(parse_todos) {
        r.state = Some(SessionState::Active);
        r.todos = Some(todos);
        r.event = Some("todos".into());
    } else {
        r.event = Some("tool_finished".into());
    }
}

fn asking(r: &mut SessionReport, v: &Value, opts: &HookOptions) {
    r.state = Some(SessionState::Waiting);
    r.event = Some("question".into());
    if opts.send_messages
        && let Some(questions) = v.pointer("/tool_input/questions").and_then(Value::as_array)
    {
        r.activity = Some(questions.iter().filter_map(|q| str_field(q, "question")).collect::<Vec<_>>().join("\n"));
    }
}

/// End of a turn: a follow-up when the agent's last message ends with a
/// question (the agent isn't blocked, the user may answer), otherwise idle
/// (nothing more to do until the next prompt). Only the question tool and
/// permission prompts make a session wait for input.
fn stopped(r: &mut SessionReport, v: &Value, opts: &HookOptions) {
    let message = str_field(v, "last_assistant_message");
    match message.as_deref().and_then(trailing_question) {
        Some(question) => {
            r.state = Some(SessionState::FollowUp);
            r.event = Some("follow_up".into());
            if opts.send_messages {
                r.activity = Some(question.to_string());
            }
        }
        None => {
            r.state = Some(SessionState::Idle);
            r.event = Some("stop".into());
        }
    }
    if opts.send_messages {
        r.last_message = message;
    }
}

/// The question the message ends with: its last line, when that (without
/// trailing markdown emphasis, closing brackets or quotes) ends with `?`.
fn trailing_question(message: &str) -> Option<&str> {
    let last = message.lines().map(str::trim).rfind(|l| !l.is_empty())?;
    last.trim_end_matches(['*', '_', '`', ')', ']', '"', '\'', '”', '’', ' '])
        .ends_with(['?', '？'])
        .then(|| last.trim_matches(['*', '_']).trim())
}

/// How much of the end of a transcript is searched for messages and recaps.
const TRANSCRIPT_TAIL: u64 = 2 * 1024 * 1024;

fn transcript_tail(path: &Path) -> Option<Vec<u8>> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(TRANSCRIPT_TAIL))).ok()?;
    let mut buf = Vec::new();
    f.take(TRANSCRIPT_TAIL).read_to_end(&mut buf).ok()?;
    Some(buf)
}

/// An RFC 3339 timestamp, in UTC.
fn parse_rfc3339(s: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(s, &Rfc3339).ok().map(|t| t.to_offset(UtcOffset::UTC))
}

/// The latest user-visible assistant message from a native hook's transcript.
pub fn last_assistant_message(agent: &str, payload: &Value) -> Option<(String, OffsetDateTime)> {
    let buf = transcript_tail(Path::new(payload.get("transcript_path")?.as_str()?))?;
    transcript_message(agent, &String::from_utf8_lossy(&buf))
}

fn transcript_message(agent: &str, text: &str) -> Option<(String, OffsetDateTime)> {
    text.lines().rev().filter(|line| line.contains("\"assistant\"")).find_map(|line| {
        let entry: Value = serde_json::from_str(line).ok()?;
        let (message, text_type) = match (agent, entry.get("type")?.as_str()?) {
            ("claude", "assistant") if entry.get("isSidechain") != Some(&Value::Bool(true)) => (entry.get("message")?, "text"),
            ("codex", "response_item") if entry.pointer("/payload/type")?.as_str()? == "message" => (entry.get("payload")?, "output_text"),
            _ => return None,
        };
        if message.get("role")?.as_str()? != "assistant" {
            return None;
        }
        let text = message.get("content")?.as_array()?.iter().filter_map(|block| {
            if block.get("type")?.as_str()? == text_type { block.get("text")?.as_str() } else { None }
        }).filter(|text| !text.trim().is_empty()).collect::<Vec<_>>().join("\n");
        let at = entry.get("timestamp")?.as_str().and_then(parse_rfc3339)?;
        (!text.is_empty()).then_some((text, at))
    })
}

/// The latest `away_summary` in the tail of a Claude Code transcript.
pub fn claude_recap(path: &Path) -> Option<(String, OffsetDateTime)> {
    let buf = transcript_tail(path)?;
    let text = String::from_utf8_lossy(&buf);
    text.lines().rev().filter(|l| l.contains("away_summary")).find_map(|line| {
        let e: Value = serde_json::from_str(line).ok()?;
        if e.get("type")?.as_str()? != "system" || e.get("subtype")?.as_str()? != "away_summary" {
            return None;
        }
        let content = str_field(&e, "content")?.trim().to_string();
        let at = parse_rfc3339(&str_field(&e, "timestamp")?)?;
        (!content.is_empty()).then_some((content, at))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const OPTS: HookOptions = HookOptions { send_prompts: true, send_messages: true };

    fn parse(v: Value) -> Option<SessionReport> {
        ClaudeCode.parse(&v, &OPTS)
    }

    #[test]
    fn transcript_reports_only_visible_assistant_text() {
        let at = "2026-01-01T00:00:00Z";
        let codex = [
            json!({"timestamp":at,"type":"response_item","payload":{"type":"message","role":"assistant","phase":"commentary","content":[{"type":"output_text","text":"Checking the tests."}]}}),
            json!({"timestamp":at,"type":"response_item","payload":{"type":"reasoning","role":"assistant","content":[{"type":"output_text","text":"private"}]}}),
            json!({"timestamp":at,"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"user text"}]}}),
        ];
        let claude = [
            json!({"timestamp":at,"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"Checking the tests."},{"type":"thinking","text":"private"}]}}),
            json!({"timestamp":at,"type":"assistant","isSidechain":true,"message":{"role":"assistant","content":[{"type":"text","text":"sidechain"}]}}),
        ];
        for (agent, lines) in [("codex", codex.as_slice()), ("claude", claude.as_slice())] {
            let transcript = lines.iter().map(Value::to_string).collect::<Vec<_>>().join("\n");
            assert_eq!(transcript_message(agent, &transcript), Some(("Checking the tests.".into(), parse_rfc3339(at).unwrap())));
        }
    }

    #[test]
    fn claude_session_lifecycle() {
        let base = json!({"session_id": "s-1", "transcript_path": "/t.jsonl", "cwd": "/src/x"});
        let with = |extra: Value| {
            let mut v = base.clone();
            v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            v
        };

        let r = parse(with(json!({"hook_event_name": "SessionStart", "source": "resume"}))).unwrap();
        assert_eq!((r.state, r.event.as_deref(), r.cwd.as_deref()), (Some(SessionState::Active), Some("start:resume"), Some("/src/x")));

        let r = parse(with(json!({"hook_event_name": "UserPromptSubmit", "prompt": "fix the bug"}))).unwrap();
        assert_eq!(r.prompt.as_deref(), Some("fix the bug"));
        let r = ClaudeCode
            .parse(&with(json!({"hook_event_name": "UserPromptSubmit", "prompt": "secret"})), &HookOptions { send_prompts: false, send_messages: true })
            .unwrap();
        assert_eq!(r.prompt, None);
        // the hash is sent anyway: it recognizes the first prompt of `nomd start`
        assert_eq!(r.prompt_hash, Some(nomd_common::start::prompt_hash("secret")));

        let r = parse(with(json!({
            "hook_event_name": "PostToolUse", "tool_name": "TodoWrite",
            "tool_input": {"todos": [
                {"content": "a", "status": "completed", "activeForm": "Doing a"},
                {"content": "b", "status": "in_progress", "activeForm": "Doing b"},
                {"content": "c", "status": "pending", "activeForm": "Doing c"}
            ]},
            "tool_response": {}
        }))).unwrap();
        let todos = r.todos.unwrap();
        assert_eq!(todos.len(), 3);
        assert_eq!(todos[1], Todo { content: "b".into(), status: TodoStatus::InProgress });

        // A normal completion lets the server clear a pending approval.
        let r = parse(with(json!({"hook_event_name": "PostToolUse", "tool_name": "Bash", "tool_input": {"command": "ls"}}))).unwrap();
        assert_eq!((r.state, r.event.as_deref()), (None, Some("tool_finished")));
        let r = parse(with(json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": "ls"}}))).unwrap();
        assert_eq!((r.state, r.activity.as_deref()), (Some(SessionState::Active), Some("Running a command")));

        assert_eq!(parse(with(json!({"hook_event_name": "Notification", "message": "needs permission"}))).unwrap().state, Some(SessionState::Waiting));
        assert_eq!(parse(with(json!({"hook_event_name": "Stop", "stop_hook_active": false}))).unwrap().state, Some(SessionState::Idle));
        let stop = with(json!({"hook_event_name": "Stop", "stop_hook_active": false, "last_assistant_message": "All tests pass."}));
        assert_eq!(parse(stop.clone()).unwrap().last_message.as_deref(), Some("All tests pass."));
        let quiet = HookOptions { send_prompts: true, send_messages: false };
        assert_eq!(ClaudeCode.parse(&stop, &quiet).unwrap().last_message, None);
        let r = parse(with(json!({"hook_event_name": "SessionEnd", "reason": "logout"}))).unwrap();
        assert_eq!((r.state, r.event.as_deref()), (Some(SessionState::Ended), Some("end:logout")));
        assert!(parse(json!({"hook_event_name": "Stop"})).is_none(), "no session id");
    }

    #[test]
    fn claude_waiting_or_idle() {
        let ev = |extra: Value| {
            let mut v = json!({"session_id": "s-1", "cwd": "/src/x"});
            v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            parse(v).map(|r| (r.state, r.event))
        };
        let waiting = |e: &str| Some((Some(SessionState::Waiting), Some(e.to_string())));
        let note = |t: &str| ev(json!({"hook_event_name": "Notification", "notification_type": t, "message": "x"}));
        assert_eq!(note("permission_prompt"), waiting("permission"));
        assert_eq!(note("elicitation_dialog"), waiting("elicitation"));
        assert_eq!(note("elicitation_complete"), Some((Some(SessionState::Active), Some("answered".into()))));
        // the reminder a minute after a finished turn doesn't make it waiting
        assert_eq!(note("idle_prompt"), None);
        assert_eq!(note("auth_success"), None);

        let ask = json!({"tool_name": "AskUserQuestion", "tool_input": {"questions": []}});
        let mut pre = ask.clone();
        pre["hook_event_name"] = json!("PreToolUse");
        assert_eq!(ev(pre), waiting("question"));
        let mut post = ask;
        post["hook_event_name"] = json!("PostToolUse");
        assert_eq!(ev(post), Some((Some(SessionState::Active), Some("answered".into()))));

        let stop = |m: &str| ev(json!({"hook_event_name": "Stop", "last_assistant_message": m}));
        let follow_up = Some((Some(SessionState::FollowUp), Some("follow_up".into())));
        assert_eq!(stop("Shall I commit?"), follow_up);
        assert_eq!(stop("Done.\n\n**Which one do you prefer?**\n"), follow_up);
        assert_eq!(stop("Is it (a) or (b?)"), follow_up);
        assert_eq!(stop("What does `x?` do: it unwraps."), Some((Some(SessionState::Idle), Some("stop".into()))));
        assert_eq!(stop("All tests pass."), Some((Some(SessionState::Idle), Some("stop".into()))));
        // detected even when messages aren't sent
        let quiet = HookOptions { send_prompts: true, send_messages: false };
        let r = ClaudeCode.parse(&json!({"session_id": "s", "hook_event_name": "Stop", "last_assistant_message": "OK?"}), &quiet).unwrap();
        assert_eq!((r.state, r.last_message, r.activity), (Some(SessionState::FollowUp), None, None));
        // the question itself is shown, not the start of the message
        let loud = HookOptions { send_prompts: true, send_messages: true };
        let m = "The change is in two files.\n\n**Should I commit it to main?**";
        let r = ClaudeCode.parse(&json!({"session_id": "s", "hook_event_name": "Stop", "last_assistant_message": m}), &loud).unwrap();
        assert_eq!(r.activity.as_deref(), Some("Should I commit it to main?"));
        assert_eq!(r.last_message.as_deref(), Some(m));
    }

    #[test]
    fn codex_session_lifecycle() {
        let p = |v: Value| Codex.parse(&v, &OPTS);
        let base = |event: &str| json!({
            "session_id": "019a-uuid", "transcript_path": null, "cwd": "/src/x",
            "hook_event_name": event, "model": "gpt-5", "turn_id": "t1"
        });
        let with = |event: &str, extra: Value| {
            let mut v = base(event);
            v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            v
        };

        let r = p(with("SessionStart", json!({"source": "startup"}))).unwrap();
        assert_eq!((r.agent.as_str(), r.state, r.event.as_deref()), ("codex", Some(SessionState::Active), Some("start:startup")));
        assert_eq!(p(with("UserPromptSubmit", json!({"prompt": "add codex"}))).unwrap().prompt.as_deref(), Some("add codex"));
        assert_eq!(p(with("UserPromptSubmit", json!({"prompt": "add codex"}))).unwrap().prompt_hash, Some(nomd_common::start::prompt_hash("add codex")));

        let r = p(with("PostToolUse", json!({
            "tool_name": "update_plan", "tool_use_id": "c1",
            "tool_input": {"explanation": "x", "plan": [
                {"step": "Read docs", "status": "completed"},
                {"step": "Write adapter", "status": "in_progress"},
                {"step": "Test", "status": "pending"}
            ]},
            "tool_response": "Plan updated"
        }))).unwrap();
        let todos = r.todos.unwrap();
        assert_eq!(todos[1], Todo { content: "Write adapter".into(), status: TodoStatus::InProgress });
        let r = p(with("PostToolUse", json!({"tool_name": "Bash", "tool_input": {"command": "ls"}}))).unwrap();
        assert_eq!((r.state, r.event.as_deref()), (None, Some("tool_finished")));

        assert_eq!(p(with("PermissionRequest", json!({"tool_name": "Bash", "tool_input": {}}))).unwrap().state, Some(SessionState::Waiting));
        let r = p(with("Stop", json!({"stop_hook_active": false, "last_assistant_message": "done"}))).unwrap();
        assert_eq!((r.state, r.last_message.as_deref()), (Some(SessionState::Idle), Some("done")));
        assert_eq!(p(with("SessionEnd", json!({"reason": "other"}))).unwrap().state, Some(SessionState::Ended));
        assert!(p(with("SubagentStop", json!({}))).is_none());
        let question = with("PreToolUse", json!({"tool_name": "request_user_input", "tool_input": {"questions": [{"question": "Which version?"}, {"question": "Which target?"}]}}));
        let r = p(question.clone()).unwrap();
        assert_eq!((r.state, r.event.as_deref()), (Some(SessionState::Waiting), Some("question")));
        assert_eq!(r.activity.as_deref(), Some("Which version?\nWhich target?"));
        let quiet = HookOptions { send_prompts: true, send_messages: false };
        assert_eq!(Codex.parse(&question, &quiet).unwrap().activity, None);
        let r = p(with("PreToolUse", json!({"tool_name": "apply_patch", "tool_input": {"patch": "private"}}))).unwrap();
        assert_eq!(r.activity.as_deref(), Some("Editing files"));
        let r = p(with("PostToolUse", json!({"tool_name": "request_user_input", "tool_input": {}, "tool_response": "a"}))).unwrap();
        assert_eq!(r.state, Some(SessionState::Active));
        let r = p(with("Stop", json!({"stop_hook_active": false, "last_assistant_message": "Which port should it use?"}))).unwrap();
        assert_eq!((r.state, r.event.as_deref()), (Some(SessionState::FollowUp), Some("follow_up")));

        assert_eq!(Codex.reply(&base("Stop")), Some("{}"));
        assert_eq!(Codex.reply(&base("UserPromptSubmit")), None);
    }

    #[test]
    fn opencode_session_lifecycle() {
        let ev = |kind: &str, data: Value| json!({
            "id": "evt_1", "created": 1_797_265_322_441_i64, "type": kind, "data": data,
            "session_id": "ses_1", "cwd": "/src/x"
        });
        let p = |v: Value| Opencode.parse(&v, &OPTS);
        let quiet = HookOptions { send_prompts: false, send_messages: false };

        let r = p(ev("session.created", json!({"sessionID": "ses_1", "slug": "brave-orchid", "title": "Port it"}))).unwrap();
        assert_eq!((r.agent.as_str(), r.external_id.as_str(), r.cwd.as_deref()), ("opencode", "ses_1", Some("/src/x")));
        assert_eq!((r.state, r.event.as_deref(), r.title.as_deref()), (Some(SessionState::Active), Some("start"), Some("Port it")));
        assert_eq!(p(ev("session.renamed", json!({"sessionID": "ses_1", "title": "Better"}))).unwrap().title.as_deref(), Some("Better"));

        let prompt = ev("session.inbox.enqueued", json!({"sessionID": "ses_1", "item": {"type": "user", "payload": {"text": "fix it", "files": []}, "delivery": "steer"}}));
        let r = p(prompt.clone()).unwrap();
        assert_eq!((r.state, r.event.as_deref(), r.prompt.as_deref()), (Some(SessionState::Active), Some("prompt"), Some("fix it")));
        let r = Opencode.parse(&prompt, &quiet).unwrap();
        assert_eq!((r.prompt, r.prompt_hash), (None, Some(nomd_common::start::prompt_hash("fix it"))));
        assert!(p(ev("session.inbox.enqueued", json!({"sessionID": "ses_1", "item": {"type": "synthetic", "payload": {}}}))).is_none());

        let tool = |kind: &str, name: &str, data: Value| {
            let mut v = ev(kind, data);
            v["tool_name"] = json!(name);
            p(v)
        };
        let r = tool("session.tool.called", "shell", json!({"id": "c1", "input": {"command": "ls"}})).unwrap();
        assert_eq!((r.state, r.activity.as_deref()), (Some(SessionState::Active), Some("Running a command")));
        let r = tool("session.tool.called", "todowrite", json!({"id": "c2", "input": {"todos": [
            {"content": "Read docs", "status": "completed"},
            {"content": "Write adapter", "status": "in_progress"},
            {"content": "Dropped", "status": "cancelled"}
        ]}})).unwrap();
        let todos = r.todos.unwrap();
        assert_eq!(todos[1], Todo { content: "Write adapter".into(), status: TodoStatus::InProgress });
        assert!(tool("session.tool.called", "question", json!({"id": "c3", "input": {}})).is_none());
        let r = tool("session.tool.success", "shell", json!({"id": "c1", "content": []})).unwrap();
        assert_eq!((r.state, r.event.as_deref()), (None, Some("tool_finished")));
        assert!(p(ev("session.tool.called", json!({"id": "c9"}))).is_none(), "no tool name");

        let r = p(ev("permission.asked", json!({"id": "per_1", "sessionID": "ses_1", "action": "bash", "resources": ["ls"]}))).unwrap();
        assert_eq!((r.state, r.activity.as_deref()), (Some(SessionState::Waiting), Some(APPROVAL_NEEDED)));
        assert_eq!(p(ev("permission.replied", json!({"sessionID": "ses_1", "requestID": "per_1", "reply": "once"}))).unwrap().state, Some(SessionState::Active));

        let form = ev("form.created", json!({"form": {"id": "frm_1", "sessionID": "ses_1", "title": "Questions", "fields": [
            {"key": "a", "type": "string", "title": "Which version?"},
            {"key": "b", "type": "string", "title": "Hidden", "hidden": true},
            {"key": "c", "type": "multiselect", "title": "Which targets?", "options": []}
        ]}}));
        let r = p(form.clone()).unwrap();
        assert_eq!((r.state, r.event.as_deref()), (Some(SessionState::Waiting), Some("question")));
        assert_eq!(r.activity.as_deref(), Some("Which version?\nWhich targets?"));
        assert_eq!(Opencode.parse(&form, &quiet).unwrap().activity, None);
        assert_eq!(p(ev("form.replied", json!({"id": "frm_1", "sessionID": "ses_1", "answer": {}}))).unwrap().event.as_deref(), Some("answered"));

        let mut done = ev("session.execution.succeeded", json!({"sessionID": "ses_1"}));
        done["last_assistant_message"] = json!("All tests pass.");
        let r = p(done.clone()).unwrap();
        assert_eq!((r.state, r.last_message.as_deref()), (Some(SessionState::Idle), Some("All tests pass.")));
        let (text, at) = Opencode.message(&done).unwrap();
        assert_eq!((text.as_str(), at.unix_timestamp()), ("All tests pass.", 1_797_265_322));
        done["last_assistant_message"] = json!("Shall I commit?");
        assert_eq!(p(done).unwrap().state, Some(SessionState::FollowUp));

        let r = p(ev("session.execution.failed", json!({"sessionID": "ses_1", "error": {"type": "provider.auth", "message": "key expired"}}))).unwrap();
        assert_eq!((r.state, r.last_message.as_deref()), (Some(SessionState::Idle), Some("key expired")));
        let r = p(ev("session.execution.interrupted", json!({"sessionID": "ses_1", "reason": "user"}))).unwrap();
        assert_eq!((r.state, r.event.as_deref()), (Some(SessionState::Idle), Some("interrupt")));
        let r = p(ev("session.archived", json!({"sessionID": "ses_1"}))).unwrap();
        assert_eq!((r.state, r.event.as_deref()), (Some(SessionState::Ended), Some("end:archived")));
        assert!(p(ev("session.step.started", json!({"sessionID": "ses_1"}))).is_none());
        assert!(adapter("opencode").is_some());
    }

    #[test]
    fn claude_recap_from_transcript() {
        let dir = std::env::temp_dir().join(format!("nomd-recap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.jsonl");
        let lines = [
            r#"{"type":"user","message":{"content":"talk about away_summary"}}"#,
            r#"{"type":"system","subtype":"away_summary","content":"Old recap.","timestamp":"2026-12-02T15:10:56.781Z"}"#,
            r#"{"type":"system","subtype":"away_summary","content":"Building nomd; next: adapters.","timestamp":"2026-12-02T15:16:37.207Z"}"#,
            r#"{"type":"assistant","message":{"content":"mentions away_summary too"}}"#,
            "{broken",
        ];
        std::fs::write(&path, lines.join("\n")).unwrap();
        let (text, at) = claude_recap(&path).unwrap();
        assert_eq!(text, "Building nomd; next: adapters.");
        assert_eq!(at.format(&Rfc3339).unwrap(), "2026-12-02T15:16:37.207Z");
        let payload = json!({"transcript_path": path});
        assert_eq!(ClaudeCode.recap(&payload).unwrap().0, text);

        std::fs::write(&path, lines[0]).unwrap();
        assert!(claude_recap(&path).is_none());
        assert!(claude_recap(&dir.join("missing.jsonl")).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
