#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -ne 1 ] || [ -z "$1" ]; then
  echo "Uso: $0 <arquivo.tar.gz>" >&2
  exit 1
fi

ARCHIVE="$1"
if [ ! -f "$ARCHIVE" ]; then
  echo "::error::Pacote não encontrado: $ARCHIVE" >&2
  exit 1
fi

LIST_FILE="$(mktemp)"
trap 'rm -f "$LIST_FILE"' EXIT

tar -tzf "$ARCHIVE" > "$LIST_FILE"

if ! grep -q 'data/chronos_assets/chronos_extension\.crx$' "$LIST_FILE"; then
  echo "::error::chronos_extension.crx ausente no pacote $ARCHIVE" >&2
  exit 1
fi

if grep -qi '\.pem$' "$LIST_FILE"; then
  echo "::error::Arquivo .pem encontrado no pacote $ARCHIVE" >&2
  exit 1
fi
