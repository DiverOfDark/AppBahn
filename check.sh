#!/bin/sh
# Every check a change passes: formatting, lints with no warnings, type
# checks, builds and tests. Run it from anywhere after
# `pnpm install --frozen-lockfile`.
set -eu
cd "$(dirname "$0")"

(
  cd backend
  cargo fmt --all --check
  cargo clippy --locked --all-targets -- -D warnings
  cargo test --locked
  cargo build --locked --bin appbahn
)

# The curated templates and contracts, as the catalog's chart renders them:
# every one lints.
catalog=$(mktemp)
helm template appbahn-templates catalog > "$catalog"
backend/target/debug/appbahn lint "$catalog"
rm -f "$catalog"

pnpm exec prettier --check frontend packages/design
pnpm exec eslint --max-warnings 0 frontend packages/design
pnpm exec stylelint --allow-empty-input --max-warnings 0 "frontend/**/*.{css,svelte,astro,html}"
pnpm --filter @appbahn/design check
pnpm --filter frontend check
# The web app's form evaluates CEL with the engine's WebAssembly module,
# which `cargo test` built here already.
(
  cd backend
  cargo build --locked --profile wasm -p appbahn-cel-wasm --target wasm32-unknown-unknown --target-dir target/tmp/wasm
)
APPBAHN_CEL_WASM="$PWD/backend/target/tmp/wasm/wasm32-unknown-unknown/wasm/appbahn_cel_wasm.wasm" \
  pnpm --filter frontend build

echo "check: every check passed"
