#!/usr/bin/env bash
set -euo pipefail

version=$(cargo metadata --no-deps --format-version 1 | jq -er '.packages[] | select(.name == "nomd") | .version')
for crate in nomd-common nomd-entity nomd-migration nomd-server nomd; do
    # Query the registry outside the checkout so a retry can resume.
    if info=$(cd "${RUNNER_TEMP:-/tmp}" && CARGO_TERM_COLOR=never cargo info --registry crates-io "$crate@$version"); then
        if ! grep -Fxq 'repository: https://github.com/ctron/nomd' <<< "$info"; then
            echo "$crate $version is already published under a different repository" >&2
            exit 1
        fi
        echo "$crate $version is already published"
        continue
    fi

    flags=()
    if [[ "$crate" == nomd-server ]]; then
        bash scripts/stage-frontend.sh "$version"
        # Cargo includes the generated source archive from this checkout.
        flags+=(--allow-dirty)
    fi
    cargo publish --locked --registry crates-io -p "$crate" "${flags[@]}"
done
