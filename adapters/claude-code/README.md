# Claude Code → nomd

Reports Claude Code sessions to nomd: session start/end, prompts (used for the
title), the todo list, and whether Claude is working, waiting for you, or idle.
nomd stores how to resume the session (`claude --resume <id>`) and where it ran.

"Waiting for you" (shown as *needs input*) means a permission prompt, a
question asked with the agent's question tool, or a turn that ends with a
question; a finished turn without one is *idle*. Hooks installed by an older
nomd: run `nomd agent init` again to add the newer ones.

## Setup

1. Put `nomd` on the `PATH` of the machine and register it:

   ```sh
   nomd login --server https://your-nomd-server
   ```

2. Set up Claude Code:

   ```sh
   nomd agent init claude                  # hooks in ~/.claude/settings.json + MCP server
   nomd agent init claude --scope project  # or only for the current project
   nomd agent init claude --dry-run        # show what would change
   ```

   This merges the hooks from [`hooks.json`](hooks.json) into the settings
   (other settings and hooks are kept, running it again changes nothing) and
   registers `nomd mcp` with `claude mcp add`. You can also merge
   `hooks.json` by hand.

3. Start `claude`. The session shows up in the session inbox of your desks;
   place it on a desk and link it to the work it belongs to.

## Notes

- `nomd hook claude` never fails or blocks Claude: it prints nothing on stdout,
  always exits 0, and gives up after the `timeout` of the client config (2s by default).
- While the server is unreachable, reports are queued in `~/.cache/nomd/spool`
  and sent with the next hook call.
- Prompts are sent truncated (500 characters) to name the session. Set
  `send_prompts = false` in the client config to keep them on the machine.
- The todo list comes from Claude's `TodoWrite` tool calls (`PostToolUse`
  with matcher `TodoWrite`). If your Claude Code version uses a different todo
  tool, add its name to the matcher; any tool input with a `todos` array
  (`content` + `status`) is understood.
- `PreToolUse` reports the tool in use without its arguments. The text of
  `AskUserQuestion` follows `send_messages`. Rerun `nomd agent init claude`
  to update an existing hook installation.
- The last known state is Claude's recap (the summary shown when you return to
  a session; `away_summary` entries in the transcript). Session events read
  the newest one from the end of the transcript, so it reaches nomd with the
  next event (a notification, your next prompt, or the end of the session).
  Set `send_recaps = false` to keep recaps on the machine.
- Until there is a recap, the desk shows Claude's last message, sent by the
  `Stop` hook (`last_assistant_message`). Set `send_messages = false` to keep
  messages on the machine.
- Resume a session from any machine: `nomd resume <id>` runs it in place when
  it is on this machine, and prints the `ssh` command otherwise.

## MCP: let Claude use the desk

`nomd mcp` is an MCP server (stdio) with tools to read the desk
(`desk_overview`), create and update nodes, connect them, add references, and
record a handoff note on the current session (`set_session_summary`).

`nomd agent init claude` registers it; by hand: `claude mcp add nomd -- nomd mcp`.
The tools find "their" session by machine and working directory, so the hooks
above should be set up too.
