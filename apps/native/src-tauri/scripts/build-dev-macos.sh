#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

if [[ "$(uname -s)" != "Darwin" ]]; then
  exec tauri dev
fi

TAURI_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
# Run metadata in the same directory as Tauri so relative overrides resolve alike.
target_dir="$(cd "$TAURI_DIR" && cargo metadata --no-deps --format-version 1 |
  bun -e 'console.log(JSON.parse(await Bun.stdin.text()).target_directory)')"
APP_DIR="${target_dir}/debug/bundle/macos/Marvis Dev.app"

# Keep development grants separate from /Applications/Marvis.app.
config='{"productName":"Marvis Dev","identifier":"com.getmarvis.marvis.dev"}'
host="$(rustc -vV | awk '/^host: / { print $2 }')"
helpers=(marvis_mcp_shim)
if [[ -f "${TAURI_DIR}/binaries/whisper-cli-${host}" ]]; then
  helpers=(whisper-cli "${helpers[@]}")
else
  # Leave the release bundle strict; development can use a local Whisper CLI.
  config='{"productName":"Marvis Dev","identifier":"com.getmarvis.marvis.dev","bundle":{"externalBin":[]}}'
fi
tauri build --debug --bundles app --config "$config"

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
  for helper in "${helpers[@]}"; do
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
