#!/usr/bin/env bash
set -euo pipefail

version=$1
shift
cargo package --locked --no-verify -p nomd-frontend "$@"
target=$(cargo metadata --no-deps --format-version 1 | jq -r .target_directory)
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
tar -xzf "$target/package/nomd-frontend-$version.crate" --strip-components=1 -C "$stage"
# Cargo strips workspace profiles from the normalized manifest.
{
    printf '\n[workspace]\n'
    sed -n '/^\[profile\.wasm-release\]/,/^$/p' Cargo.toml
} >> "$stage/Cargo.toml"
# Cargo excludes nested packages from its file list.
tar -czf crates/server/frontend.tar.gz -C "$stage" .
