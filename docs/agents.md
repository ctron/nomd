# Coding-agent sessions

nomd tracks the sessions of coding agents (Claude Code, OpenAI Codex CLI, opencode, or anything
that can report) next to the work they belong to: their state, todos, machine, directory and branch, and how
to resume them.

## Connecting a machine

`nomd setup` connects the machine it runs on. On each other machine where you run coding agents:

```sh
nomd login --server https://your-nomd-server   # registers the machine, stores a token
```

Then connect the agents (see [adapters](../adapters) for the details and other agents):

```sh
nomd agent init claude   # Claude Code: hooks + MCP server, see `--help` for scopes
nomd agent init codex    # OpenAI Codex CLI: the same (then trust the hooks with /hooks in codex)
nomd agent init opencode # opencode (v2): a plugin + MCP server (then `opencode service restart`)
```

## Sessions on the desk

New sessions appear in the **Sessions** inbox of a desk; place them on the desk and connect them to
the work they belong to. Their state, todos, machine, directory and branch update live.

The agent's own recap of the session (for Claude Code, the recap it shows when you come back) is
kept as the session's **last known state**, so you can see where it stood even after the machine is
off. Without a recap, the agent's last message (when it stopped) is shown instead, while the agent
is not working.

## Starting work from a card

The side panel of a card offers a command to start an agent for it, e.g.

```sh
nomd start 42 --agent claude   # or --agent codex, opencode; run it in the project's directory
```

The agent gets the card (title, notes, references and the handoff notes of the cards it depends on)
as its first prompt, the card is set to *doing*, and once the agent reports, the card becomes the
session's card: same card, kind and connections, now with the session's state, todos and summary.
Through MCP the agent can set the card to done or blocked.

- Running the command again for that card is refused, with how to resume the running session
  instead; `--force` starts a new one (the card then follows it, the old session goes back to the
  inbox).
- A running session can also be dragged from the Sessions inbox onto a card, and a session card
  already on the desk can be dropped onto a card: the card takes the session, and the session
  card's connections and references move to it.
- How each agent is started is `start_cmd` in the client config (`{prompt}`, and `{session_id}` for
  agents that accept a preset session id).

nomd knows the started session by the session id it preset (Claude Code, opencode), by a token in the
environment (`NOMD_START`, passed on by `nomd hook`), or by its first prompt: within ten minutes,
from the same machine and agent. Codex needs the last one, as it runs its hooks in a shared
background process that doesn't see the environment of the `codex` you started.

## Hand off a card

Save a handoff note on the card's **Agent** tab, or have the current agent save it
with `set_session_summary`. Under **Resume**, select Claude, Codex or opencode and copy the
command. Run it in the project checkout on a machine connected to the same NOMD
server. For example, to continue card 42 from session 12 with Codex:

```sh
nomd resume 12 --agent codex --card 42
```

The new session receives the card and the handoff note. If there is no note, NOMD
uses the previous session's last known state when available. The card follows the
new session once it reports. Choose **Original session** to resume the existing
conversation on its original machine.

## Commands

```sh
nomd sessions        # list sessions
nomd resume 12       # resume session 12 here, or print the ssh command for its machine
nomd report --agent myagent --session-id abc --state idle   # report manually
nomd mcp             # MCP server (stdio) for agents: desk tools and handoff notes
```
