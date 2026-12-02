# Coding agent adapters

| Agent | How | Status |
|---|---|---|
| Claude Code | hooks → `nomd hook claude` | [ready](claude-code) |
| OpenAI Codex CLI | hooks → `nomd hook codex` | [ready](codex) |
| any | `nomd report …` or a `SessionReport` JSON piped into `nomd hook generic` | ready |
| any MCP client | `nomd mcp` (stdio): desk tools + session handoff notes | ready |
| opencode, Mistral Vibe | planned | – |

A `SessionReport` (all fields but `agent` and `external_id` are optional):

```json
{
  "agent": "myagent",
  "external_id": "the agent's session id",
  "cwd": "/path/to/work",
  "title": "…",
  "summary": "…",
  "state": "active | waiting | idle | ended",
  "todos": [{ "content": "…", "status": "pending | in_progress | completed" }],
  "resume_cmd": "myagent --resume …",
  "event": "free-form name for the activity log"
}
```
