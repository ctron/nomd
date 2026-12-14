# ![NOMD](docs/nomd-logo.svg)

A personal work desk for people who work with coding agents. Tasks and notes are cards on a
canvas, connected by what depends on what. Cards reference GitHub and JIRA issues and show their
state, and the sessions of your coding agents (Claude Code, Codex, opencode, …) sit right next to the work
they belong to: what they are doing, what's left, on which machine, and how to resume them.

![A nomd desk: cards, their dependencies and agent sessions](docs/screenshot-1.png)

- **A desk, not a list**: cards with a status (todo, doing, blocked, done), *depends on* and
  *relates to* connections, any number of desks, live updates in every open tab.
- **Agent sessions on the desk**: state, todos, branch and the agent's last recap, kept even when
  the machine is off. Start an agent from a card and it gets the card as its prompt.
- **Handoffs**: agents read the desk and write handoff notes through MCP, and can set their card
  to done or blocked.
- **GitHub and JIRA**: issue and PR state on the card, import from a search, read-only.
- **One binary**: server, web UI, CLI, agent hooks and MCP server. Rust (Leptos, Actix, SQLite).

## Getting started

Download the binary for your platform from the
[latest release](https://github.com/ctron/nomd/releases) (Linux, macOS and Windows; `setup` is
for Linux and macOS) and run it:

```sh
chmod +x nomd-x86_64-unknown-linux-gnu
./nomd-x86_64-unknown-linux-gnu setup
```

`setup` creates the configuration and your user, installs nomd to `~/.local/bin`, runs the server
as a background service, logs this computer in, and connects Claude Code, Codex and opencode. Then open
http://localhost:8080. See [INSTALL.md](INSTALL.md) for network access, more machines, upgrading
and backup.

## Examples

Start an agent on card #42, in the project's directory:

```sh
nomd start 42 --agent claude
```

See your sessions and pick one up again, here or on the machine it ran on:

```sh
nomd sessions
nomd resume 12
```

Connect another machine and its agents:

```sh
nomd login --server https://your-nomd-server
nomd agent init claude
```

Check and fix an installation:

```sh
nomd doctor
nomd doctor --repair
```

## Documentation

- [Installing](INSTALL.md)
- [Deploying a server with Ansible](deploy/ansible/README.md)
- [Using the desk](docs/desk.md)
- [Coding-agent sessions](docs/agents.md)
- [GitHub and JIRA](docs/integrations.md)
- [Configuration](docs/configuration.md)
- [Agent adapters](adapters)
- [Development](DEVELOPMENT.md)

## License

Apache License 2.0, see [LICENSE](LICENSE).
