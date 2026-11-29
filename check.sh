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
)

pnpm exec prettier --check frontend packages/design
pnpm exec eslint --max-warnings 0 frontend packages/design
pnpm exec stylelint --allow-empty-input --max-warnings 0 "frontend/**/*.{css,svelte,astro,html}"
pnpm --filter @appbahn/design check
pnpm --filter frontend check
pnpm --filter frontend build

echo "check: every check passed"
