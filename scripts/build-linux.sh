#!/usr/bin/env bash
# Rebuild the local launcher and any requested Tauri bundles.
set -euo pipefail
umask 022
cd "$(dirname "$0")/.."
if [[ -f "$HOME/.cargo/env" ]]; then source "$HOME/.cargo/env"; fi
export PATH="$PWD/.local-tools/node_modules/.bin:$PATH"
if ! command -v pnpm >/dev/null; then
  npm install --prefix .local-tools pnpm@10.34.10
fi
pnpm install --frozen-lockfile
pnpm worker:build
pnpm licenses:check
worker/.venv/bin/python scripts/distribution-licenses.py
pnpm tauri build --ci --bundles deb
if command -v makepkg >/dev/null; then
  (cd packaging/arch && makepkg --nodeps --force)
  ./scripts/release-arch.sh
fi
