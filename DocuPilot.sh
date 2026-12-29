#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")"
export DOCUPILOT_LANGUAGE="${DOCUPILOT_LANGUAGE:-es}"
if [[ -d "$PWD/.local-tools/runtime/usr/bin" ]]; then
  export DOCUPILOT_TOOLS="$PWD/.local-tools/runtime/usr"
fi
exec "$PWD/src-tauri/target/release/docupilot" "$@"
