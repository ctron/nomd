# Development

```sh
just dev-frontend   # trunk watch → crates/frontend/dist (served from disk in debug builds)
just dev-server     # cargo watch, restarts `nomd serve`
just test
```

## Releasing

Releases are built by `.github/workflows/release.yaml` when a version tag is pushed.

1. Uptick the version in `Cargo.toml` (`[workspace.package]`). The frontend is a separate crate:
   set the same version in `crates/frontend/Cargo.toml`.
2. Refresh the dependencies, for the workspace and the frontend (it has its own `Cargo.lock`):

   ```sh
   cargo update
   cargo update --manifest-path crates/frontend/Cargo.toml
   ```

   Then run the tests (`just test`) and commit the version and lock files.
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
