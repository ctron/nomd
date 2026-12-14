# OpenAI Codex CLI → nomd

Reports Codex sessions to nomd: session start/end, prompts (used for the
title), the plan (`update_plan`) as the todo list, and whether Codex is working,
waiting for you (an approval, a question), or idle. nomd stores how to resume the session
(`codex resume <id>`) and where it ran.

"Waiting for you" (shown as *needs input*) means a permission prompt, a
question asked with the agent's question tool, or a turn that ends with a
question; a finished turn without one is *idle*. Hooks installed by an older
nomd: run `nomd agent init` again to add the newer ones.

`nomd start <card> --agent codex` ties the new session to its card by the first
prompt (only a hash of it is sent, also with `send_prompts = false`): Codex runs
hooks in its shared app-server daemon, which doesn't see the environment of the
`codex` process, so the `NOMD_START` token can't reach them.

Needs Codex CLI 0.124 or later (hooks).

## Setup

1. Put `nomd` on the `PATH` of the machine and register it:

   ```sh
   nomd login --server https://your-nomd-server
   ```

2. Set up Codex:

   ```sh
   nomd agent init codex                  # hooks in ~/.codex/hooks.json + MCP server
   nomd agent init codex --scope project  # or in .codex/hooks.json of the current project
   nomd agent init codex --dry-run        # show what would change
   ```

   This merges the hooks from [the Codex template](../../crates/nomd/src/hooks/codex.json) into Codex's
   `hooks.json` (honouring `CODEX_HOME`; other hooks are kept, running it again
   changes nothing) and registers `nomd mcp` with `codex mcp add`. Codex keeps
   MCP servers in its user config, whatever the scope.

3. Start `codex` and trust the new hooks: Codex runs new or changed hooks only
   after you have reviewed them with `/hooks`.

## How events map

| Codex hook | nomd |
|---|---|
| `SessionStart` | session active |
| `UserPromptSubmit` | active; the first prompt names the session |
| `PreToolUse` | current tool, or a question from `request_user_input` |
| `PostToolUse` | plan steps, answered questions, and completed approvals |
| `PermissionRequest` | waiting (for your approval) |
| `Stop`, `Interrupt` | idle |
| `SessionEnd` | ended |

## Notes

- Rerun `nomd agent init codex` to update an existing hook installation.
  Tool activity reports the tool name without arguments. Question text
  follows `send_messages`.

- `nomd hook codex` never fails or blocks Codex: it exits 0, gives up after the
  `timeout` of the client config, and queues reports while the server is
  unreachable. For `Stop` it answers `{}` on stdout, as Codex expects JSON there.
- During work, the desk shows the latest assistant text available in the
  transcript when a hook runs. `Stop` reports the final message. Set
  `send_messages = false` to keep messages on the machine. The agent can
  leave a handoff note with the MCP tool `set_session_summary`.
- Subagent hooks carry the parent's session id and are not reported.
