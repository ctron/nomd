# nomd

A personal work desk: tasks and notes as connected nodes, with references to
JIRA / GitHub and linked AI coding-assistant sessions (what's left to do, on
which machine, how to resume).

Rust everywhere: Leptos (CSR, WASM via trunk) frontend, Actix + SeaORM backend,
SQLite. Everything ships as one `nomd` binary.

## Install

Prebuilt binaries for Linux (x86_64, aarch64), macOS (Apple silicon) and Windows (x86_64)
are attached to each [GitHub release](https://github.com/ctron/nomd/releases), with the web UI
embedded. On Linux and macOS, download the one for your platform and run `setup`:

```sh
chmod +x nomd-x86_64-unknown-linux-gnu
./nomd-x86_64-unknown-linux-gnu setup
```

`setup` creates the server configuration and the initial user, installs the binary to
`~/.local/bin`, runs the server as a background service that starts when you log in, logs this
computer in, and sets up Claude Code and Codex. Run it again to change settings, and
`nomd doctor` / `nomd repair` to check and fix an installation. [INSTALL.md](INSTALL.md) has
the details: network access, connecting more machines, upgrading, backup and uninstalling.

Open http://localhost:8080.

## Using the desk

- Double-click the canvas (or use **+ Node**) to add a node; click it to edit it in the side panel.
- Drag the dot on a node's right edge onto another node to connect them. The toolbar picks
  *depends on* (arrow, checked for cycles) or *relates to* (dashed).
  Dropping the dot on empty canvas creates a new connected node.
- Each node has a status you set yourself: todo, doing, blocked or done.
- **Hide** (side panel) puts a card away, whatever its status. The toolbar's **Show: done · hidden**
  filters choose whether done cards and hidden cards appear on the desk (a view setting per desk).
- **+ Desk link** adds a card that stands for another desk (e.g. an *Archive*). Drop a card on it to
  move the card there; double-click it to open that desk. Connections to cards that stay behind
  attach to the desk link, or become card links (`#12`) on both cards, or both (see **Settings**).
  When the cards meet again on one desk, their connection comes back and those stand-ins go.
- **Move to desk** in the side panel moves a card to any desk: through a desk link to that desk if
  there is one on this desk (as if dropped on it), otherwise its connections are only remembered.
  The side panel lists a card's **connections on other desks** (click to open the other card, × to forget).
- Every open tab is updated live; concurrent edits of the same node are detected (no silent overwrite).

## GitHub and JIRA

References to GitHub issues/PRs and JIRA issues show their state on the card (open, draft, merged,
the JIRA status) and, in the side panel, their title. Add a connection per system under
**Settings → GitHub and JIRA**, any number of JIRA instances included:

- **GitHub** (github.com or GitHub Enterprise): a fine-grained token with read access to issues and
  pull requests, or a classic token with `repo`.
- **JIRA Cloud**: your Atlassian account email and an API token.
- **JIRA Server / Data Center**: a personal access token.
- A JIRA whose REST API is not under its web address (e.g. behind a gateway) takes an **API
  address** as well; it can be changed later.
- **No token**: only public issues. GitHub then allows 60 requests an hour; nomd waits when the
  limit is reached.

Tokens are stored encrypted (the key is `data_dir/secrets.key`) and never shown again. References are
matched to a connection by host. They are fetched when added, with **↻ refresh** in the side panel,
and in the background (open cards every `[integrations] refresh`, 15 minutes by default; done
cards daily).

- **Import** (toolbar) searches a connection (GitHub search syntax, or JQL) and makes cards from
  the results, with their kind (bug, feature, task) and status taken from the issue. Issues that a
  card references already are marked and skipped.
- When everything a card references is closed or merged, the card shows a **✓** chip and the side
  panel offers **Mark done**. nomd never writes to GitHub or JIRA.

## Coding-agent sessions

On each machine where you run coding agents:

```sh
nomd login --server https://your-nomd-server   # registers the machine, stores a token
```

Then connect the agents, see [adapters](adapters):

```sh
nomd agent init claude   # Claude Code: hooks + MCP server, see `--help` for scopes
nomd agent init codex    # OpenAI Codex CLI: the same (then trust the hooks with /hooks in codex)
```
New sessions appear in the **Sessions** inbox of a desk; place them on the desk
and connect them to the work they belong to. Their state, todos, machine,
directory and branch update live. The agent's own recap of the session (for
Claude Code, the recap it shows when you come back) is kept as the session's
**last known state**, so you can see where it stood even after the machine is off.
Without a recap, the agent's last message (when it stopped) is shown instead,
while the agent is not working.

### Starting work from a card

The side panel of a card offers a command to start an agent for it, e.g.

```sh
nomd start 42 --agent claude   # or --agent codex; run it in the project's directory
```

The agent gets the card (title, notes, references and the handoff notes of the
cards it depends on) as its first prompt, the card is set to *doing*, and once
the agent reports, the card becomes the session's card: same card, kind and
connections, now with the session's state, todos and summary. Through MCP the
agent can set the card to done or blocked. Running the command again for that
card is refused, with how to resume the running session instead; `--force`
starts a new one (the card then follows it, the old session goes back to the
inbox). A running session can also be dragged from the Sessions inbox onto a
card, and a session card already on the desk can be dropped onto a card: the
card takes the session, and the session card's connections and references move
to it. How each agent is started is `start_cmd` in the client config
(`{prompt}`, and `{session_id}` for agents that accept a preset session id).

nomd knows the started session by the session id it preset (Claude Code), by a
token in the environment (`NOMD_START`, passed on by `nomd hook`), or by its first
prompt: within ten minutes, from the same machine and agent. Codex needs the
last one, as it runs its hooks in a shared background process that doesn't see
the environment of the `codex` you started.

```sh
nomd sessions        # list sessions
nomd resume 12       # resume session 12 here, or print the ssh command for its machine
nomd report --agent myagent --session-id abc --state idle   # report manually
nomd mcp             # MCP server (stdio) for agents: desk tools and handoff notes
```

## Development

See [DEVELOPMENT.md](DEVELOPMENT.md) for building, testing and releasing.

## Configuration

All configuration lives in TOML files: no environment variables. `--config <path>`
picks the file.

| | default location | create with |
|---|---|---|
| server | `./nomd.toml`, else `~/.config/nomd/server.toml` | `nomd setup`, or `nomd config init --server` |
| client | `~/.config/nomd/config.toml` | `nomd config init --client` |

`nomd config check --server|--client` validates a file. Unknown keys are errors.

The server keeps its database and keys in `~/.local/share/nomd` (macOS:
`~/Library/Application Support/nomd`), unless `data_dir` in the server config says otherwise.
Relative paths in a config file are relative to that file.

## Users

```sh
nomd user create <name>
nomd user passwd <name>
```
