#!/usr/bin/env bash
# Builds and signs latest.json for a release (publish job of .github/workflows/release.yml).
# Usage: SIGNING_KEY=<Ed25519 PEM> scripts/ci-manifest.sh <version> <dist-dir> <windows-job-result> <android-job-result>
#
# Reads from <dist-dir>: chronos-linux-x64-<version>.tar.gz, notes.md and, when their jobs succeeded,
# Chronos-Setup-<version>.exe and chronos-android-<version>.apk. Writes latest.json and latest.json.sig there.
# A platform whose job did not succeed stays out of the manifest: the others keep updating and it is offered nothing.
# "Re-run failed jobs" then publishes the complete manifest.
set -euo pipefail

VERSION="$1" DIST="$2" WINDOWS_RESULT="$3" ANDROID_RESULT="${4:-}"
fail() { echo "::error::$*" >&2; exit 1; }

rm -f "$DIST/latest.json" "$DIST/latest.json.sig"
[ -n "${SIGNING_KEY:-}" ] || fail "Secret CHRONOS_UPDATE_SIGNING_KEY ausente"

ASSETS='{}'
add_asset() { # <platform> <file name>
  [ -s "$DIST/$2" ] || fail "Pacote de $1 ausente: $2"
  ASSETS="$(jq -c --arg p "$1" --arg name "$2" \
    --arg sha "$(sha256sum "$DIST/$2" | cut -d' ' -f1)" --argjson size "$(stat -c %s "$DIST/$2")" \
    '.[$p] = {name:$name, sha256:$sha, size:$size}' <<<"$ASSETS")"
}
add_asset linux-x64 "chronos-linux-x64-$VERSION.tar.gz"
if [ "$WINDOWS_RESULT" = success ]; then
  add_asset windows-x64 "Chronos-Setup-$VERSION.exe"
else
  echo "::warning::Job do Windows: $WINDOWS_RESULT. Manifesto só com linux-x64; refaça os jobs que falharam para incluir o Windows."
fi

# Same key the Android app looks for (lib/services/update_service.dart).
if [ "$ANDROID_RESULT" = success ]; then
  add_asset android-apk "chronos-android-$VERSION.apk"
else
  echo "::warning::Job do Android: ${ANDROID_RESULT:-sem resultado}. Manifesto sem o APK; refaça os jobs que falharam para incluir o Android."
fi

GUARD_SHA="$(sha256sum "$(dirname "$0")/../system/guard/chronos-guard" | cut -d' ' -f1)"
WORK="$(mktemp -d -p "${RUNNER_TEMP:-/tmp}")"
trap 'rm -rf "$WORK"' EXIT

jq -n \
  --arg version "$VERSION" \
  --arg published "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
  --rawfile notes "$DIST/notes.md" \
  --argjson assets "$ASSETS" \
  --arg guard "$GUARD_SHA" \
  '{version:$version, published_at:$published, notes:$notes, assets:$assets, guard_sha256:$guard}' > "$WORK/latest.json"

(umask 077; printf '%s\n' "$SIGNING_KEY" > "$WORK/signing.pem")
openssl pkeyutl -sign -inkey "$WORK/signing.pem" -rawin -in "$WORK/latest.json" -out "$WORK/sig.bin"
base64 -w0 "$WORK/sig.bin" > "$WORK/latest.json.sig"

# Both files or none: a manifest without its signature must never reach the release.
mv "$WORK/latest.json" "$WORK/latest.json.sig" "$DIST/"
