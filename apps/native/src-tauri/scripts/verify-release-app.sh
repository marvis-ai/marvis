#!/usr/bin/env bash
set -euo pipefail

APP_PATH="${1:-}"
TARGET="${2:-}"

fail() {
  echo "verify-release-app.sh: $*" >&2
  exit 1
}

[[ -n "$APP_PATH" && -n "$TARGET" ]] || fail "usage: verify-release-app.sh APP_PATH TARGET"
[[ -d "$APP_PATH" ]] || fail "missing app bundle: $APP_PATH"
[[ "$TARGET" == "aarch64-apple-darwin" || "$TARGET" == "x86_64-apple-darwin" ]] || fail "unsupported target: $TARGET"

case "$TARGET" in
  aarch64-apple-darwin) expected_arch=arm64 ;;
  x86_64-apple-darwin) expected_arch=x86_64 ;;
esac

main="$APP_PATH/Contents/MacOS/Marvis"
whisper="$APP_PATH/Contents/MacOS/whisper-cli"
shim="$APP_PATH/Contents/MacOS/marvis_mcp_shim"
[[ -x "$main" ]] || fail "missing executable app binary: $main"
[[ -x "$whisper" ]] || fail "missing executable bundled whisper-cli: $whisper"
[[ -x "$shim" ]] || fail "missing executable bundled marvis_mcp_shim: $shim"

main_description="$(file -b "$main")"
whisper_description="$(file -b "$whisper")"
shim_description="$(file -b "$shim")"
[[ "$main_description" == *"$expected_arch"* ]] || fail "app architecture mismatch: $main_description"
[[ "$whisper_description" == *"$expected_arch"* ]] || fail "whisper architecture mismatch: $whisper_description"
[[ "$shim_description" == *"$expected_arch"* ]] || fail "shim architecture mismatch: $shim_description"

# Never report a release as signed based only on a signing identity setting;
# codesign performs the verification of the produced app contents. A real
# Developer ID identity gets the strict deep check; ad-hoc (`-`, used for
# unsigned test builds) only proves the bundle is sealed — `--deep --strict`
# would reject an ad-hoc seal outright.
if [[ "${APPLE_SIGNING_IDENTITY:-}" == "-" || -z "${APPLE_SIGNING_IDENTITY:-}" ]]; then
  codesign --verify --verbose=2 "$APP_PATH"
  echo "Ad-hoc signature and ${expected_arch} app/Whisper/shim architecture verification passed"
else
  codesign --verify --deep --strict --verbose=2 "$APP_PATH"
  echo "Strict signature and ${expected_arch} app/Whisper/shim architecture verification passed"
fi

# The bundler seals every signature with the hardened runtime — ad-hoc
# included — under which AVCaptureDevice mic access requires the
# audio-input entitlement; without it requestAccess is denied at the
# signature level and dictation can never start.
entitlements="$(codesign -d --entitlements - "$APP_PATH" 2>/dev/null)" \
  || fail "could not read signed entitlements"
# Current codesign dumps a "[Dict]/[Key]/[Value]/[Bool]" text form; older
# releases emit plist XML. Match either key spelling plus its value lines,
# then require a boolean true — a string containing "true" must not pass.
audio_input="$(grep -A2 -E '^[[:space:]]*(\[Key\] com\.apple\.security\.device\.audio-input|<key>com\.apple\.security\.device\.audio-input</key>)[[:space:]]*$' <<<"$entitlements" || true)"
{ grep -qE '^[[:space:]]*\[Bool\] true[[:space:]]*$' <<<"$audio_input" \
  || grep -qE '^[[:space:]]*<true/>[[:space:]]*$' <<<"$audio_input"; } \
  || fail "com.apple.security.device.audio-input entitlement must be true"
