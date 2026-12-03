//! Mapping the hook payloads of coding agents to session reports.

use chrono::{DateTime, Utc};
use nomd_common::api::{SessionReport, SessionState, Todo, TodoStatus};
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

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
    fn recap(&self, _payload: &Value) -> Option<(String, DateTime<Utc>)> {
        None
    }
    /// What the agent expects on stdout for this payload, if anything.
    fn reply(&self, _payload: &Value) -> Option<&'static str> {
        None
    }
}

pub fn adapter(name: &str) -> Option<Box<dyn AgentAdapter>> {
    match name {
        "claude" | "claude-code" => Some(Box::new(ClaudeCode)),
        "codex" => Some(Box::new(Codex)),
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

/// Claude Code hooks: SessionStart, UserPromptSubmit, PostToolUse (todo
/// list updates), Notification, Stop, SessionEnd, PreCompact.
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
                if opts.send_prompts {
                    r.prompt = str_field(v, "prompt");
                }
            }
            "PreToolUse" | "PostToolUse" => {
                // only todo list updates are interesting
                let todos = v.get("tool_input").and_then(|i| i.get("todos")).and_then(parse_todos)?;
                r.state = Some(SessionState::Active);
                r.todos = Some(todos);
                r.event = Some("todos".into());
            }
            "Notification" => {
                r.state = Some(SessionState::Waiting);
                r.event = Some("notification".into());
            }
            "Stop" => {
                r.state = Some(SessionState::Idle);
                r.event = Some("stop".into());
                if opts.send_messages {
                    r.last_message = str_field(v, "last_assistant_message");
                }
            }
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
    fn recap(&self, v: &Value) -> Option<(String, DateTime<Utc>)> {
        claude_recap(Path::new(&str_field(v, "transcript_path")?))
    }
}

/// OpenAI Codex CLI hooks (0.124+): SessionStart, UserPromptSubmit,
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
                if opts.send_prompts {
                    r.prompt = str_field(v, "prompt");
                }
            }
            "PreToolUse" | "PostToolUse" => {
                // the plan: {"explanation": .., "plan": [{"step": .., "status": ..}]}
                let input = v.get("tool_input")?;
                let todos = parse_todos(input.get("plan").or_else(|| input.get("todos"))?)?;
                r.state = Some(SessionState::Active);
                r.todos = Some(todos);
                r.event = Some("todos".into());
            }
            "PermissionRequest" => {
                r.state = Some(SessionState::Waiting);
                r.event = Some("permission".into());
            }
            "Stop" => {
                r.state = Some(SessionState::Idle);
                r.event = Some("stop".into());
                if opts.send_messages {
                    r.last_message = str_field(v, "last_assistant_message");
                }
            }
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

/// How much of the end of a transcript is searched for the latest recap.
const TRANSCRIPT_TAIL: u64 = 2 * 1024 * 1024;

/// The latest `away_summary` in the tail of a Claude Code transcript.
pub fn claude_recap(path: &Path) -> Option<(String, DateTime<Utc>)> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(TRANSCRIPT_TAIL))).ok()?;
    let mut buf = Vec::new();
    f.take(TRANSCRIPT_TAIL).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    text.lines().rev().filter(|l| l.contains("away_summary")).find_map(|line| {
        let e: Value = serde_json::from_str(line).ok()?;
        if e.get("type")?.as_str()? != "system" || e.get("subtype")?.as_str()? != "away_summary" {
            return None;
        }
        let content = str_field(&e, "content")?.trim().to_string();
        let at = str_field(&e, "timestamp")?.parse().ok()?;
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

        // other tools are not reported
        assert!(parse(with(json!({"hook_event_name": "PostToolUse", "tool_name": "Bash", "tool_input": {"command": "ls"}}))).is_none());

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
        assert!(p(with("PostToolUse", json!({"tool_name": "Bash", "tool_input": {"command": "ls"}}))).is_none());

        assert_eq!(p(with("PermissionRequest", json!({"tool_name": "Bash", "tool_input": {}}))).unwrap().state, Some(SessionState::Waiting));
        let r = p(with("Stop", json!({"stop_hook_active": false, "last_assistant_message": "done"}))).unwrap();
        assert_eq!((r.state, r.last_message.as_deref()), (Some(SessionState::Idle), Some("done")));
        assert_eq!(p(with("SessionEnd", json!({"reason": "other"}))).unwrap().state, Some(SessionState::Ended));
        assert!(p(with("SubagentStop", json!({}))).is_none());

        assert_eq!(Codex.reply(&base("Stop")), Some("{}"));
        assert_eq!(Codex.reply(&base("UserPromptSubmit")), None);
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
        assert_eq!(at.to_rfc3339(), "2026-12-02T15:16:37.207+00:00");
        let payload = json!({"transcript_path": path});
        assert_eq!(ClaudeCode.recap(&payload).unwrap().0, text);

        std::fs::write(&path, lines[0]).unwrap();
        assert!(claude_recap(&path).is_none());
        assert!(claude_recap(&dir.join("missing.jsonl")).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
