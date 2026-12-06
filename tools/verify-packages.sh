#!/usr/bin/env bash
set -euo pipefail

repository=$(git rev-parse --show-toplevel)
cd "${repository}"

packages=${1:?usage: verify-packages.sh CRATE_DIRECTORY}
packages=$(realpath "${packages}")
version=$(cargo metadata --locked --offline --no-deps --format-version 1 \
  | jq -er '[.packages[].version] | unique | if length == 1 then .[0]
    else error("content-toolkit crates do not share one version") end')
verification=$(mktemp -d /tmp/atrinik-content-toolkit-crates.XXXXXX)
trap 'rm -rf -- "${verification}"' EXIT

crates=(
  atrinik-artifact
  atrinik-diagnostics
  atrinik-source
  atrinik-catalog
  atrinik-classic-adapter
  atrinik-schema
  atrinik-transaction
  atrinik-content
  atrinik-content-mcp
  atrinik-testkit
)

for crate in "${crates[@]}"; do
  tar -xzf "${packages}/${crate}-${version}.crate" -C "${verification}"
done

# A library's embedded Cargo.lock is not release content, so a reused published
# archive may lock versions that this offline cache no longer holds. Build each
# library against the workspace lock; a crate with a bin target keeps its own.
# crate_prepare.py's builds_binary is the one bin-target rule (also used by
# release_content and check-version).
for crate in "${crates[@]}"; do
  extracted="${verification}/${crate}-${version}"
  builds_binary=$(python3 tools/crate_prepare.py builds-binary --directory "${extracted}")
  if [[ ${builds_binary} == false ]]; then
    cp Cargo.lock "${extracted}/Cargo.lock"
  fi
done

# These authored contracts must exist in the exact archives, including when
# published library assets are omitted from a later source release.
test -s "${verification}/atrinik-testkit-${version}/fixtures/minimal.arc"
test -s "${verification}/atrinik-schema-${version}/schemas/foundation-artifact.schema.json"

patches=()
for crate in "${crates[@]}"; do
  patches+=(
    --config
    "patch.crates-io.${crate}.path='${verification}/${crate}-${version}'"
  )
done

export CARGO_TARGET_DIR="${verification}/target"
for crate in "${crates[@]}"; do
  cargo test --quiet --offline --all-features --no-run \
    --manifest-path "${verification}/${crate}-${version}/Cargo.toml" \
    "${patches[@]}"
done
