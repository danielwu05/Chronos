#!/usr/bin/env bash
# Resolves CI release version metadata from a git tag and pubspec.yaml.
# Usage: scripts/ci-version.sh <tag-or-empty> <pubspec-path>
# Emits KEY=VALUE lines suitable for $GITHUB_OUTPUT:
#   version=<X.Y.Z or X.Y.Z-rc.N>
#   build_name=<X.Y.Z>
#   prerelease=<true|false>
set -euo pipefail

TAG="${1:-}"
PUBSPEC_PATH="${2:-pubspec.yaml}"

[ -f "$PUBSPEC_PATH" ] || {
  echo "::error::pubspec não encontrado em $PUBSPEC_PATH." >&2
  exit 1
}

PUBSPEC_LINE="$(grep -E '^version:[[:space:]]*' "$PUBSPEC_PATH" | head -n 1 || true)"
if [[ ! "$PUBSPEC_LINE" =~ ^version:[[:space:]]*([0-9]+\.[0-9]+\.[0-9]+)(\+[0-9]+)?([[:space:]]*(#.*)?)?$ ]]; then
  echo "::error::Versão inválida em $PUBSPEC_PATH: '$PUBSPEC_LINE'." >&2
  exit 1
fi
PUBSPEC_BASE="${BASH_REMATCH[1]}"

if [ -z "$TAG" ]; then
  echo "version=$PUBSPEC_BASE"
  echo "build_name=$PUBSPEC_BASE"
  echo "prerelease=false"
  exit 0
fi

if [[ ! "$TAG" =~ ^v([0-9]+\.[0-9]+\.[0-9]+)(-rc\.[0-9]+)?$ ]]; then
  echo "::error::Tag '$TAG' inválida. Esperado vX.Y.Z ou vX.Y.Z-rc.N." >&2
  exit 1
fi

TAG_BASE="${BASH_REMATCH[1]}"
TAG_SUFFIX="${BASH_REMATCH[2]:-}"

if [ "$TAG_BASE" != "$PUBSPEC_BASE" ]; then
  echo "::error::Tag $TAG (base $TAG_BASE) não confere com $PUBSPEC_PATH ($PUBSPEC_BASE). Use scripts/release.sh." >&2
  exit 1
fi

PRERELEASE="false"
if [ -n "$TAG_SUFFIX" ]; then
  PRERELEASE="true"
fi

echo "version=${TAG_BASE}${TAG_SUFFIX}"
echo "build_name=$TAG_BASE"
echo "prerelease=$PRERELEASE"
