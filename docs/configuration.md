# Configuration

All configuration lives in TOML files: no environment variables. `--config <path>` picks the file.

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

Both ask for the password; when stdin is not a terminal they read it as one line from stdin
instead (`printf '%s\n' "$pw" | nomd user create alice`). With `--password-env <VAR>` they take
it from the environment variable you name (`NOMD_PASSWORD=… nomd user create alice
--password-env NOMD_PASSWORD`); nothing is read from the environment unless you ask for it.
