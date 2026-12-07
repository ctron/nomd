# Development

```sh
just dev-frontend   # trunk watch → crates/frontend/dist (served from disk in debug builds)
just dev-server     # cargo watch, restarts `nomd serve`
just test
```

With Node.js 20 or newer, Trunk, and the Rust WASM target installed, run:

```sh
cd e2e
npm ci
npx playwright install chromium
npm test
```

Playwright starts Trunk and intercepts the API requests used by the tests.
A running nomd server and user account are unnecessary.

## Running from the checkout

```sh
just install    # builds the web UI, installs nomd into ~/.cargo/bin
nomd serve      # uses ./nomd.toml (data in ./data), asks for the initial user on first start
```

`./nomd.toml` takes precedence over `~/.config/nomd/server.toml` when nomd is started in the
checkout. `nomd setup` and `nomd service` always use the user config, so a development server
and an installed one don't get mixed up.

## Testing the installation

The CI job `install` runs `scripts/test-install.sh` on Linux (systemd --user) and macOS
(launchd): it runs `nomd setup`, changes the settings, stops and starts the service, moves the
binary and runs `nomd repair`, and uninstalls the service. It installs into the real home
directory, so it refuses to run outside CI. To run it locally, use a throwaway machine or a
container with systemd, and set `NOMD_INSTALL_TEST=1`.

## Releasing

Releases are built by `.github/workflows/release.yaml` when a version tag is pushed.

1. Uptick the version in `Cargo.toml` (`[workspace.package]`). All crates, the frontend
   included, inherit it.
2. Refresh the dependencies:

   ```sh
   cargo update
   ```

   Then run the tests (`just test`) and commit `Cargo.toml` and `Cargo.lock`.
3. Tag that commit with the version, prefixed by `v`. Use a pre-release suffix for a release
   candidate:

   ```sh
   git tag v0.1.0        # or v0.1.0-rc.1
   ```

   The tag must match the version in `Cargo.toml`: the workflow fails otherwise, before it builds
   anything.
4. Push the commit together with the tag:

   ```sh
   git push --atomic origin main v0.1.0
   ```

The workflow builds the web UI once, then a plain `nomd` binary (no archive) for each target:

| Target | Asset |
| --- | --- |
| Linux x86_64 | `nomd-x86_64-unknown-linux-gnu` |
| Linux aarch64 | `nomd-aarch64-unknown-linux-gnu` |
| macOS Apple silicon | `nomd-aarch64-apple-darwin` |
| Windows x86_64 | `nomd-x86_64-pc-windows-msvc.exe` |

It then creates the GitHub release with notes generated from the merged pull requests and
commits, and a `SHA256SUMS` file. A tag with a pre-release suffix (`v0.1.0-rc.1`) is marked as a
pre-release; any other tag becomes the latest release.

`cargo binstall` finds the assets through `[package.metadata.binstall]` in
`crates/nomd/Cargo.toml`. If you rename the assets, update both places.
