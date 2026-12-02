# Claude Code → nomd

Reports Claude Code sessions to nomd: session start/end, prompts (used for the
title), the todo list, and whether Claude is working, waiting for you, or done.
nomd stores how to resume the session (`claude --resume <id>`) and where it ran.

## Setup

1. Put `nomd` on the `PATH` of the machine and register it:

   ```sh
   nomd login --server https://your-nomd-server
   ```

2. Merge the `hooks` from [`hooks.json`](hooks.json) into your Claude Code
   settings: `~/.claude/settings.json` for all projects, or
   `.claude/settings.json` in a project.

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
- Resume a session from any machine: `nomd resume <id>` runs it in place when
  it is on this machine, and prints the `ssh` command otherwise.

## MCP: let Claude use the desk

`nomd mcp` is an MCP server (stdio) with tools to read the desk
(`desk_overview`), create and update nodes, connect them, add references, and
record a handoff note on the current session (`set_session_summary`).

```sh
claude mcp add nomd -- nomd mcp
```

The tools find "their" session by machine and working directory, so the hooks
above should be set up too.
