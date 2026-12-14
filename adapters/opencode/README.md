# opencode (v2) → nomd

Reports opencode sessions to nomd: their start, prompts (used for the title),
the todo list (`todowrite`), the tool in use, and whether opencode is working,
waiting for you (a permission or a question), or idle. nomd stores how to
resume the session (`opencode --session <id>`) and where it ran.

opencode v2 has no hook commands. Instead, nomd installs a small plugin that
follows opencode's event stream and pipes the events of its sessions into
`nomd hook opencode`, one at a time per session. The plugin runs in opencode's
background service, one instance per project directory; each instance reports
only the sessions of its own directory, and skips subagent sessions.

Needs opencode 2 (the background service, `opencode service`).

## Setup

1. Put `nomd` on the `PATH` of the machine and register it:

   ```sh
   nomd login --server https://your-nomd-server
   ```

2. Set up opencode:

   ```sh
   nomd agent init opencode                  # plugin in ~/.config/opencode/plugins/nomd + MCP server
   nomd agent init opencode --scope project  # or in .opencode/plugins/nomd of the current project
   nomd agent init opencode --dry-run        # show what would change
   ```

   This writes the plugin ([`index.js`](../../crates/nomd/src/hooks/opencode.js))
   and `nomd.json` next to it, which holds the command the plugin calls
   (honouring `OPENCODE_CONFIG_DIR` and `XDG_CONFIG_HOME`). It also registers
   `nomd mcp` with `opencode mcp add` (`--global` for the user scope).

3. Restart the background service, so that it loads the plugin:

   ```sh
   opencode service restart
   ```

## How events map

| opencode event | nomd |
|---|---|
| `session.created` | session active (title, if given) |
| `session.renamed` | title |
| `session.inbox.enqueued` (user) | active; the first prompt names the session |
| `session.execution.started` | active |
| `session.tool.called` | current tool; `todowrite` sets the todo list |
| `session.tool.success`, `session.tool.failed` | completes an approval |
| `permission.asked` | waiting (for your approval) |
| `form.created` | waiting (a question) |
| `permission.replied`, `form.replied`, `form.cancelled` | active |
| `session.execution.succeeded` | idle, or a follow-up when the last message ends with a question |
| `session.execution.failed` | idle, with the error as last message |
| `session.execution.interrupted` | idle |
| `session.archived`, `session.deleted` | ended |

## Starting from a card

`nomd start <card> --agent opencode` runs
`opencode --session ses_<id> --prompt <prompt>`, with a session id chosen by
nomd, so that the session is known as soon as it reports. Because the
plugin runs in the shared background service, it doesn't see the
`NOMD_START` token in the environment of the `opencode` you started. As with
Codex, the first prompt also identifies the session.

## Notes

- The plugin reads `nomd.json` for every event, so `nomd doctor --repair`
  can point it to another nomd without a restart. Updating the plugin itself
  (`nomd agent init opencode` again) needs `opencode service restart`.
- The latest assistant text of a turn is sent along with each event while
  the agent works, and as the last message when it stops. Set
  `send_messages = false` to keep messages on the machine. The agent can
  leave a handoff note with the MCP tool `set_session_summary`.
- A session that started before the plugin of its directory was loaded is
  reported from its first prompt on.
- `nomd hook opencode` never fails or blocks opencode. It gives up after the
  `timeout` of the client config, and queues reports while the server is
  unreachable.
