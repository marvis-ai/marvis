#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
APP_DIR="${SCRIPT_DIR}/../target/debug/bundle/macos/Marvis Dev.app"

if [[ "$(uname -s)" != "Darwin" ]]; then
  exec tauri dev
fi

# Keep development grants separate from /Applications/Marvis.app.
# Apply the override at build time so Rust and Info.plist agree.
tauri build --debug --bundles app --config '{"productName":"Marvis Dev","identifier":"com.getmarvis.marvis.dev"}'

[[ -d "${APP_DIR}" ]] || {
  echo "build-dev-macos.sh: missing ${APP_DIR}" >&2
  exit 1
}

# The linker signs only the executable. Seal the complete bundle so
# macOS sees its Info.plist identifier. Keep certificate signatures intact.
signature="$(codesign -dv "${APP_DIR}" 2>&1 || true)"
if [[ "${signature}" == *"Signature=adhoc"* || "${signature}" == *"not signed at all"* ]]; then
  identity="${MARVIS_DEV_SIGNING_IDENTITY:--}"
  if [[ "$identity" == "-" ]]; then
    echo "Ad-hoc build: screen recording grants may expire after rebuilding. Set MARVIS_DEV_SIGNING_IDENTITY to an Apple Development certificate to reuse its identity." >&2
  fi
  for helper in whisper-cli marvis_mcp_shim; do
    codesign --force --sign "$identity" "${APP_DIR}/Contents/MacOS/${helper}"
  done
  codesign --force --sign "$identity" --entitlements "${SCRIPT_DIR}/../Entitlements.plist" "${APP_DIR}"
fi
codesign --verify --deep --strict "${APP_DIR}"
[[ "$(plutil -extract CFBundleIdentifier raw "${APP_DIR}/Contents/Info.plist")" == "com.getmarvis.marvis.dev" ]] || {
  echo "Unexpected Marvis Dev bundle identifier" >&2
  exit 1
}
open "${APP_DIR}"
