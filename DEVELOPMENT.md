# Development

```sh
just dev-frontend   # trunk watch → crates/frontend/dist (served from disk in debug builds)
just dev-server     # cargo watch, restarts `nomd serve`
just test
```

## Releasing

Releases are built by `.github/workflows/release.yaml` when a version tag is pushed.

1. Set the version in `Cargo.toml` (`[workspace.package]`), run `cargo check` so `Cargo.lock`
   follows, and commit.
2. Push a matching tag, e.g. `git tag v0.1.0 && git push origin v0.1.0`. The workflow fails if
   the tag does not match the version of the `nomd` crate.

The workflow builds the web UI once, then a plain `nomd` binary (no archive) for each target:

| Target | Asset |
| --- | --- |
| Linux x86_64 | `nomd-x86_64-unknown-linux-gnu` |
| Linux aarch64 | `nomd-aarch64-unknown-linux-gnu` |
| macOS x86_64 | `nomd-x86_64-apple-darwin` |
| macOS Apple silicon | `nomd-aarch64-apple-darwin` |
| Windows x86_64 | `nomd-x86_64-pc-windows-msvc.exe` |

It then creates the GitHub release with notes generated from the merged pull requests and
commits, and a `SHA256SUMS` file. A tag with a pre-release suffix (`v0.1.0-rc.1`) is marked as a
pre-release; any other tag becomes the latest release.

`cargo binstall` finds the assets through `[package.metadata.binstall]` in
`crates/nomd/Cargo.toml`. If you rename the assets, update both places.
