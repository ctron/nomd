# nomd

A personal work desk: tasks and notes as connected nodes, with references to
JIRA / GitHub and linked AI coding-assistant sessions (what's left to do, on
which machine, how to resume).

Rust everywhere: Leptos (CSR, WASM via trunk) frontend, Actix + SeaORM backend,
SQLite. Everything ships as one `nomd` binary.

## Quickstart

```sh
just build                      # trunk build + cargo build --release
./target/release/nomd config init --server   # writes ./nomd.toml
./target/release/nomd serve     # asks for the initial user on first start
```

Open http://localhost:8080.

## Development

```sh
just dev-frontend   # trunk watch → crates/frontend/dist (served from disk in debug builds)
just dev-server     # cargo watch, restarts `nomd serve`
just test
```

## Configuration

All configuration lives in TOML files: no environment variables. `--config <path>`
picks the file.

| | default location | create with |
|---|---|---|
| server | `./nomd.toml`, else `~/.config/nomd/server.toml` | `nomd config init --server` |
| client | `~/.config/nomd/config.toml` | `nomd config init --client` |

`nomd config check --server|--client` validates a file. Unknown keys are errors.

## Users

```sh
nomd user create <name>
nomd user passwd <name>
```
