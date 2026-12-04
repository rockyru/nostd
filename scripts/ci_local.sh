#!/usr/bin/env bash
# Run the same checks as .github/workflows/ci.yml on this machine.
# Keep the step list in sync with ci.yml when either changes.
#
# Usage: pnpm ci:local            # everything
#        pnpm ci:local frontend   # only the frontend job
#        pnpm ci:local rust       # only the Rust job
# Every scope also runs the SBOM/license check (it covers npm and Cargo).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

# Toolchains are often missing from non-interactive shells on macOS.
for dir in "$HOME/.cargo/bin" "$HOME/Library/pnpm/bin" /opt/homebrew/bin; do
  case ":$PATH:" in *":$dir:"*) ;; *) [ -d "$dir" ] && PATH="$dir:$PATH" ;; esac
done
export PATH

SCOPE="${1:-all}"
case "$SCOPE" in all | frontend | rust) ;; *)
  echo "usage: $0 [all|frontend|rust]" >&2
  exit 2
  ;;
esac

MANIFEST=src-tauri/Cargo.toml
START=$SECONDS
CURRENT=""

step() {
  CURRENT="$1"
  shift
  printf '\n\033[1;36m▶ %s\033[0m\n' "$CURRENT"
  "$@"
}

on_exit() {
  local code=$?
  if [ "$code" -ne 0 ] && [ -n "$CURRENT" ]; then
    printf '\n\033[1;31m✗ Failed: %s\033[0m\n' "$CURRENT" >&2
  fi
}
trap on_exit EXIT

# CI checks out committed files only; warn when local state differs.
if [ -n "$(git status --porcelain)" ]; then
  printf '\033[1;33m! Working tree has uncommitted or untracked changes; CI will not see them.\033[0m\n'
fi

step "Install dependencies (frozen lockfile)" pnpm install --frozen-lockfile

if [ "$SCOPE" != rust ]; then
  step "Typecheck" pnpm typecheck
  step "Lint" pnpm lint
  step "Unit tests" pnpm test
fi

# The Rust job also builds the frontend, because Tauri embeds dist/.
step "Build bundle" pnpm build

if [ "$SCOPE" != frontend ]; then
  step "Check Rust formatting" cargo fmt --manifest-path "$MANIFEST" --all -- --check
  step "Run Clippy" cargo clippy --manifest-path "$MANIFEST" --all-targets --locked -- -D warnings
  step "Run Rust tests" cargo test --manifest-path "$MANIFEST" --locked
fi

# CI runs this in the frontend job (and the manual Rust job): the SBOM covers
# npm and cargo packages, so any dependency bump can make it stale.
step "Verify SBOM and license compliance" python3 scripts/generate_sbom.py --check

CURRENT=""
printf '\n\033[1;32m✓ CI checks passed (%s) in %ss\033[0m\n' "$SCOPE" "$((SECONDS - START))"
