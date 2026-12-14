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
binary and runs `nomd repair`, and uninstalls the service. It installs into the real home
directory, so it refuses to run outside CI. To run it locally, use a throwaway machine or a
container with systemd, and set `NOMD_INSTALL_TEST=1`.

## Releasing

Releases are built by `.github/workflows/release.yaml` when a version tag is pushed.

1. Update the version in `Cargo.toml` under `[workspace.package]` and update each
   `nomd-*` version pin under `[workspace.dependencies]` to match. All crates
   inherit the workspace version, including the frontend.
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

The GitHub builds reuse the Trunk output in `crates/server/dist`. The server
crate bundles the frontend sources so a source install with `--features server`
can run Trunk.

### First crates.io release

Leave the GitHub Actions repository variable `CRATES_IO_TRUSTED_PUBLISHING`
unset for the first tag. Once the GitHub release and its binaries are
available, use a clean checkout of that tag and run the local publication
with a crates.io token that can publish new crates.

```sh
cargo login --registry crates-io
bash scripts/publish-crates.sh
```

The script publishes `nomd-common`, `nomd-entity`, `nomd-migration`,
`nomd-server`, and `nomd` in that order. If a release stops partway through,
rerun it from the same commit to publish the remaining crates.

### Subsequent crates.io releases

In the settings for each of the five crates, add a
[GitHub Actions trusted publisher](https://crates.io/docs/trusted-publishing)
with repository owner `ctron`, repository `nomd`, and workflow filename
`release.yaml`. Leave the environment field empty. Enable **Require Trusted
Publishing** for each crate to enforce this for future releases.

Set the GitHub Actions repository variable `CRATES_IO_TRUSTED_PUBLISHING` to
`true` after configuring all five crates. Subsequent tags publish through
GitHub Actions using a short-lived crates.io token after the GitHub release
is available.

### Checking the packages

To check the registry packages locally, stage the frontend and verify all five
publishable crates together with Cargo 1.90 or later.

```sh
version=$(cargo metadata --no-deps --format-version 1 | jq -r '.packages[] | select(.name == "nomd") | .version')
bash scripts/stage-frontend.sh "$version" -p nomd-common --allow-dirty
cargo publish --dry-run --locked --workspace --exclude nomd-frontend --allow-dirty
```

`cargo package --locked --workspace --exclude nomd-frontend --allow-dirty` can run offline
with a populated Cargo cache. If Cargo reports
[`no hash listed`](https://github.com/rust-lang/cargo/issues/14396) for a
workspace dependency, use `--no-verify` to create the archives and build
from the extracted archives with local Cargo patches for the unpublished
`nomd-*` dependencies.

After publication, verify the release asset through crates.io with
`cargo binstall --dry-run --strategies crate-meta-data nomd@VERSION`, replacing
`VERSION` with the published version.

`cargo binstall` finds the assets through `[package.metadata.binstall]` in
`crates/nomd/Cargo.toml`. If you rename the assets, update both places.
