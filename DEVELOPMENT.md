# Development

```sh
just dev-frontend   # trunk serve with live reload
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

`cargo run` and `just install` build the client. To run the server, install
Trunk and the `wasm32-unknown-unknown` Rust target, then enable `server`.

```sh
cargo run --features server -- serve
cargo install --locked --path crates/nomd --features server
```

Install `cargo-all-features` with `cargo binstall cargo-all-features`
to run `just test` across all feature combinations.

`./nomd.toml` takes precedence over `~/.config/nomd/server.toml` when nomd is started in the
checkout. `nomd setup` and `nomd service` always use the user config, so a development server
and an installed one don't get mixed up.

## Testing the installation

The CI job `install` runs `scripts/test-install.sh` on Linux (systemd --user) and macOS
(launchd): it runs `nomd setup`, changes the settings, stops and starts the service, moves the
binary and runs `nomd doctor --repair`, and uninstalls the service. It installs into the real home
directory, so it refuses to run outside CI. To run it locally, use a throwaway machine or a
container with systemd, and set `NOMD_INSTALL_TEST=1`.

## Releasing

Releases are built by `.github/workflows/release.yaml` when a version tag is pushed.
Use `cargo release version` to bump the workspace version and update the
internal dependency pins, refresh the lock file with `cargo update`, run
`just check test` on the result, then commit, tag and push. Use a pre-release
suffix for a release candidate.

```sh
cargo binstall cargo-release@1.1.7
cargo release version 0.1.0 --workspace
cargo release version 0.1.0 --workspace --execute
cargo update
just check test
git commit -m "Release 0.1.0" Cargo.toml Cargo.lock
cargo release tag --workspace --execute
git push --atomic origin main refs/tags/v0.1.0
```

The first `cargo release version` command previews the changes. It only edits
the manifests and the lock file: nothing is committed, tagged, pushed or
published until the later steps. Pushing the tag starts the release workflow.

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

The GitHub builds reuse the Trunk output in `crates/server/dist`. A source
install with `--features server` builds the UI from the tracked sources
distributed by the `nomd-frontend` crate.

### First crates.io release

Leave the GitHub Actions repository variable `CRATES_IO_TRUSTED_PUBLISHING`
unset for the first tag. Once the GitHub release and its binaries are
available, use a clean checkout of that tag and run the local publication
with a crates.io token that can publish new crates.

```sh
cargo login --registry crates-io
PUBLISH_GRACE_SLEEP=120 cargo release publish --workspace --execute
```

One invocation publishes `nomd-common`, `nomd-entity`, `nomd-migration`,
`nomd-frontend`, `nomd-server`, and `nomd` in dependency order. The initial
release spaces out the six uploads to stay within the
[crates.io new-crate rate limit](https://crates.io/docs/rate-limits). If
publication stops partway through, rerun the same command from the same
commit. cargo-release skips versions already in the registry.

### Subsequent crates.io releases

In the settings for each of the six crates, add a
[GitHub Actions trusted publisher](https://crates.io/docs/trusted-publishing)
with repository owner `ctron`, repository `nomd`, and workflow filename
`release.yaml`, and the environment `release` (the publish job runs in it). Enable **Require Trusted
Publishing** for each crate to enforce this for future releases.

Set the GitHub Actions repository variable `CRATES_IO_TRUSTED_PUBLISHING` to
`true` after configuring all six crates. Subsequent tags publish through
GitHub Actions using a short-lived crates.io token after the GitHub release
is available.

### Checking the packages

To check the registry archives locally, use a clean checkout and Cargo 1.90
or later.

```sh
cargo package --locked --workspace --no-verify
```

Cargo can create these archives offline with a populated cache.
The publish workflow verifies each crate in order using registry dependencies,
which avoids Cargo's
[`no hash listed`](https://github.com/rust-lang/cargo/issues/14396) error
when verifying workspace crates together before they exist in the registry.

After publication, verify the release asset through crates.io with
`cargo binstall --dry-run --strategies crate-meta-data nomd@VERSION`, replacing
`VERSION` with the published version.

`cargo binstall` finds the assets through `[package.metadata.binstall]` in
`crates/nomd/Cargo.toml`. If you rename the assets, update both places.
