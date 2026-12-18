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
pnpm --filter frontend build

echo "check: every check passed"
