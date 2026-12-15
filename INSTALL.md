# Installing nomd

nomd is a single binary: it is the server (API and web UI), the command line client, the hook
that coding agents call, and their MCP server. This guide covers Linux and macOS.

- [Download](#download)
- [Personal install](#personal-install)
- [The background service](#the-background-service)
- [Exposing nomd on the network](#exposing-nomd-on-the-network)
- [A public server with Ansible](#a-public-server-with-ansible)
- [Connecting another machine](#connecting-another-machine)
- [Changing settings later](#changing-settings-later)
- [Doctor and repair](#doctor-and-repair)
- [Upgrading](#upgrading)
- [Backup](#backup)
- [Uninstall](#uninstall)
- [Manual setup](#manual-setup)

## Download

Each [GitHub release](https://github.com/ctron/nomd/releases) has a plain binary per platform,
with the web UI embedded, and a `SHA256SUMS` file:

| Platform | Asset |
| --- | --- |
| Linux x86_64 | `nomd-x86_64-unknown-linux-gnu` |
| Linux aarch64 | `nomd-aarch64-unknown-linux-gnu` |
| macOS Apple silicon | `nomd-aarch64-apple-darwin` |

```sh
# pick the asset for your platform
curl -LO https://github.com/ctron/nomd/releases/latest/download/nomd-x86_64-unknown-linux-gnu
curl -LO https://github.com/ctron/nomd/releases/latest/download/SHA256SUMS
sha256sum --ignore-missing -c SHA256SUMS     # macOS: shasum -a 256 --ignore-missing -c SHA256SUMS
mv nomd-x86_64-unknown-linux-gnu nomd
chmod +x nomd
```

On macOS, a binary downloaded with a browser is quarantined and Gatekeeper refuses to start it.
Remove the quarantine flag (not needed when downloaded with `curl`):

```sh
xattr -d com.apple.quarantine nomd
```

Alternatively, [cargo binstall](https://github.com/cargo-bins/cargo-binstall) downloads it into
`~/.cargo/bin`:

```sh
cargo binstall nomd
```

To select a specific pre-release, use `cargo binstall nomd@VERSION` with the
published version and its suffix, such as `0.1.0-rc.1`.

The GitHub binary includes the server and web UI. For a source install, choose
the client or enable the `server` feature:

```sh
cargo install --locked nomd

# Install the tools needed to build the server's web UI.
rustup target add wasm32-unknown-unknown
cargo binstall trunk@0.22.2
cargo install --locked nomd --features server
```

For a pre-release source install, also pass `--version VERSION` with its suffix.

With the client, use `nomd login --server URL` to connect to an existing server
and `nomd agent init claude`, `nomd agent init codex` or `nomd agent init opencode` to configure
your agent.

## Personal install

```sh
./nomd setup
```

`setup` asks a few questions, shows what it is about to do, and does it:

1. **Run the server here, or connect to an existing one.** For the latter see
   [Connecting another machine](#connecting-another-machine).
2. **Who can reach the server:** only this computer (the default, listening on `127.0.0.1`), or
   other devices on the network too (see [Exposing nomd on the network](#exposing-nomd-on-the-network)).
3. **The port** (default 8080; if that is taken, the next free one is offered).
4. **The initial user** (name and password) for the web UI.
5. **Installing the binary** to `~/.local/bin/nomd`, if `nomd` is not on your `PATH` yet.
6. **Installing the background service**, which starts the server now and whenever you log in.
7. **Logging this machine in**, so the command line client and the agents can talk to the server
   (uses the user from step 4, without asking again).
8. **Setting up coding agents** that are installed (Claude Code, Codex, opencode): the hooks that report
   their sessions, and the nomd MCP server.

At the end it prints the URL to open, usually http://localhost:8080.

For a scripted or repeated run, these options skip questions: `--local` or `--network`,
`--port <port>`, `--username <name>`, `--no-service`, `--no-agents`, and `--yes` to accept the
defaults for everything else. `--restore <file>` sets up the server with the data of a
[backup](#backup) instead of creating an initial user. Passwords are never taken from options or the environment: they
are asked for, or, when stdin is not a terminal, read as one line from it:

```sh
printf '%s\n' "$password" | nomd setup --local --username alice --yes
```

### Where things go

| | Linux | macOS |
| --- | --- | --- |
| Server config | `~/.config/nomd/server.toml` | `~/Library/Application Support/nomd/server.toml` |
| Client config (token) | `~/.config/nomd/config.toml` | `~/Library/Application Support/nomd/config.toml` |
| Data: database, keys | `~/.local/share/nomd/` | `~/Library/Application Support/nomd/` |
| Service | `~/.config/systemd/user/nomd.service` | `~/Library/LaunchAgents/io.github.ctron.nomd.plist` |
| Server log | the journal: `journalctl --user -u nomd` | `~/Library/Logs/nomd/server.log` |
| Reports queued while the server is down | `~/.cache/nomd/spool/` | `~/Library/Caches/nomd/spool/` |

On Linux the `XDG_CONFIG_HOME`, `XDG_DATA_HOME` and `XDG_CACHE_HOME` variables are respected.
`nomd config path --server` and `nomd config path --client` print the config locations.

## The background service

`setup` installs a per-user service: it runs as you, starts when you log in, and is restarted
if it fails. It is managed with:

```sh
nomd service status
nomd service logs [-f]
nomd service stop
nomd service start
nomd service restart       # e.g. after editing server.toml
nomd service install       # what setup does: install, enable and start
nomd service uninstall     # stop and remove the service (keeps config and data)
```

The service runs the binary at the path it was installed from, with an explicit
`--config <path to server.toml>`. Moving the binary afterwards breaks it, see
[Doctor and repair](#doctor-and-repair).

`nomd service install` on an existing installation changes nothing if the service is already
the same, and refuses to replace a different one without `--force`.

### Linux (systemd)

The service is a systemd user unit, `~/.config/systemd/user/nomd.service`, so plain
`systemctl --user` works as well:

```sh
systemctl --user status nomd
journalctl --user -u nomd -f
```

A user unit runs while you are logged in (in any session, also over SSH) and stops after your
last session ends. To keep nomd running without being logged in, enable lingering once:

```sh
loginctl enable-linger "$USER"
```

### macOS (launchd)

The service is a launch agent, `~/Library/LaunchAgents/io.github.ctron.nomd.plist`, started
when you log in. `launchctl` works as well:

```sh
launchctl print "gui/$(id -u)/io.github.ctron.nomd"
tail -f ~/Library/Logs/nomd/server.log
```

## Exposing nomd on the network

By default nomd only listens on `127.0.0.1`: nothing outside your computer can reach it.
Answering "other devices on the network" in `setup` (or `nomd setup --network`) sets these
options in `server.toml`:

```toml
[server]
bind = "0.0.0.0:8080"                     # listen on all interfaces
public_url = "http://myhost:8080"         # the URL used in links and by agents
```

`setup` then prints the command to open the port in the firewall. It never changes the firewall
itself, as that needs administrator rights. For reference:

```sh
# Fedora, RHEL, openSUSE (firewalld)
sudo firewall-cmd --permanent --add-port=8080/tcp && sudo firewall-cmd --reload

# Ubuntu, Debian (ufw)
sudo ufw allow 8080/tcp
```

On macOS the application firewall is off by default. If it is on, macOS asks whether to accept
incoming connections the first time a device connects; or allow nomd up front:

```sh
sudo /usr/libexec/ApplicationFirewall/socketfilterfw --add ~/.local/bin/nomd
sudo /usr/libexec/ApplicationFirewall/socketfilterfw --unblockapp ~/.local/bin/nomd
```

**nomd itself speaks plain HTTP.** On the network, passwords, cookies and tokens travel
unencrypted. That is acceptable on a network you trust; anywhere else put a TLS reverse proxy in
front, keep nomd on `127.0.0.1`, and tell nomd about it. With [Caddy](https://caddyserver.com),
for example:

```
# /etc/caddy/Caddyfile
nomd.example.com {
    reverse_proxy 127.0.0.1:8080
}
```

```toml
# server.toml
[server]
bind = "127.0.0.1:8080"
public_url = "https://nomd.example.com"

[auth]
cookie_secure = true
```

The web UI gets live updates over a WebSocket (`/api/events`). Caddy passes it through; other
proxies may have to be told to forward the `Upgrade` and `Connection` headers. `public_url` must be
the address used in the browser if the proxy replaces the `Host` header.

## A public server with Ansible

To run nomd on a server of its own, for example reachable from the internet, the Ansible
playbook in [deploy/ansible](deploy/ansible) installs a release binary as a system service and,
with a domain name, Caddy in front of it with a Let's Encrypt certificate. See its
[README](deploy/ansible/README.md).

## Connecting another machine

Agents on other machines report to the same server. On each of them, download nomd and run:

```sh
nomd setup     # choose "connect to an existing server", enter its URL
```

This logs the machine in (stores a token in the client config) and sets up the agents, without
running a server. The same by hand:

```sh
nomd login --server http://myhost:8080
nomd agent init claude
nomd agent init codex
nomd agent init opencode
```

## Changing settings later

Run `setup` again. It shows the current installation and asks whether to change anything. The
questions are pre-filled with the current values, so Enter keeps them; options change only what
they name:

```sh
nomd setup --network --port 9000
```

Before writing, `setup` shows the changes and asks for confirmation. It only touches `bind` and
`public_url` in `server.toml`, so your comments and other settings stay. A `public_url` you
changed yourself (e.g. for a reverse proxy) is kept. The service is restarted when something
changed.

Re-running `setup` never creates the initial user again, never replaces the keys or the
database, and only logs this machine in again if its token no longer works or the server URL
changed. Answering "no" to "change settings" only fixes what is missing or broken, like
`nomd doctor --repair`.

All other options are changed by editing `server.toml` (`nomd config path --server` shows where
it is), then:

```sh
nomd config check --server
nomd service restart
```

## Doctor and repair

```sh
nomd doctor             # check the installation, change nothing
nomd doctor --repair    # fix what can be fixed, asking before each fix (--yes: don't ask)
```

They check:

- **The service's binary and config.** After moving the binary, run `nomd doctor --repair` with
  the binary at its new location: it points the service at it and restarts the service.
- **That the service is enabled and running.** If it does not come up, the last lines of its log
  are shown.
- **The agent hooks and MCP server.** Agents set up with an explicit path to nomd
  (`nomd agent init --nomd <path>`) are set up again with the current one. Agents calling plain
  `nomd` from the `PATH` are fine as long as nomd is on the `PATH`.
- **This machine's login.** If the server rejects the token (e.g. the machine was removed in the
  web UI), `--repair` offers to log in again.
- **The server config** is valid and the data directory is writable (reported only).

## Upgrading

Replace the binary with the new one, then let `nomd doctor --repair` restart the service:

```sh
mv nomd-new ~/.local/bin/nomd      # or wherever the old one is
nomd doctor --repair
```

The database is migrated automatically when the new version starts.

## Backup

```sh
nomd backup create                    # writes nomd-backup-<date>-<time>.tar.gz
nomd backup create -o nomd.tar.gz
```

writes the server's data to one file: a consistent copy of the database (the server can keep
running) with `session.key` (browser logins) and `secrets.key`, which decrypts the GitHub and
JIRA tokens stored in the database. Keep the file safe. `nomd backup show <file>` tells which
version made it, and when.

To move to a new computer, or set up a new server with the data, start from the backup:

```sh
nomd setup --restore nomd-backup-20261207-120000.tar.gz
```

This works like a fresh `setup`, but restores the backup instead of creating the initial user;
log in with the users from the backup. For a server deployed with Ansible, see
[its README](deploy/ansible/README.md#backup-and-moving-a-server).

To replace the data of an existing installation with a backup:

```sh
nomd service stop
nomd backup restore --force nomd-backup-20261207-120000.tar.gz
nomd service start
```

A backup can be restored by the version of nomd that made it or any newer one; the database is
migrated when it is restored. Restoring refuses while the server is running.

## Uninstall

```sh
nomd service uninstall
```

stops and removes the service. Config and data are kept; to remove them as well:

```sh
# Linux
rm -r ~/.config/nomd ~/.local/share/nomd ~/.cache/nomd
# macOS
rm -r ~/Library/'Application Support'/nomd ~/Library/Caches/nomd ~/Library/Logs/nomd
```

Then delete the binary (`~/.local/bin/nomd`), remove the `nomd` hook entries from the agents'
settings (`~/.claude/settings.json`, `~/.codex/hooks.json`), nomd's opencode plugin
(`~/.config/opencode/plugins/nomd`) and the MCP server (`claude mcp remove nomd`,
`codex mcp remove nomd`, `"nomd"` under `mcp.servers` in `~/.config/opencode/opencode.json`).

## Manual setup

Everything `setup` does is also available step by step:

```sh
nomd config init --server --config ~/.config/nomd/server.toml   # commented defaults; edit them
nomd user create alice
nomd serve                                    # in the foreground, or:
nomd service install
nomd login --server http://localhost:8080
nomd agent init claude
```

Without a `data_dir` in `server.toml`, the server keeps its data in the platform's data directory
(see [Where things go](#where-things-go)). Relative paths in `server.toml` are relative to the
directory of that file.

To run nomd under a service manager of your own, run `nomd serve --config <absolute path>`; it
logs to stdout and stops gracefully on `SIGTERM`.
