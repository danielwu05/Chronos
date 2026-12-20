#!/usr/bin/env bash
# Packages store-ready ZIP files for Chrome Web Store and Microsoft Edge Add-ons.
# Usage:
#   scripts/package-store-extensions.sh [VERSION]
# Output:
#   dist/chronos-chrome-web-store-<versão>.zip
#   dist/chronos-edge-addons-<versão>.zip

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

# Resolve version from argument or pubspec.yaml
if [ "${1:-}" != "" ]; then
  VERSION="$1"
else
  VERSION="$(grep -E '^version:' "$ROOT_DIR/pubspec.yaml" | head -n 1 | sed -E 's/^version: *([0-9]+\.[0-9]+\.[0-9]+).*/\1/')"
fi

if [ -z "$VERSION" ]; then
  echo "Erro: Não foi possível determinar a versão do aplicativo." >&2
  exit 1
fi

SRC_DIR="$ROOT_DIR/chronos_extension"
if [ ! -f "$SRC_DIR/manifest.json" ]; then
  echo "Erro: Pasta da extensão '$SRC_DIR' não encontrada ou sem manifest.json." >&2
  exit 1
fi

DIST_DIR="$ROOT_DIR/dist"
mkdir -p "$DIST_DIR"

STAGE_DIR="$(mktemp -d -t chronos-store-pkg-XXXXXX)"
trap 'rm -rf "$STAGE_DIR"' EXIT

# Copy extension source to clean staging directory
cp -a "$SRC_DIR/." "$STAGE_DIR/"

# Remove developer-only documentation and files
rm -f "$STAGE_DIR/README.md"
rm -f "$STAGE_DIR"/*.pem "$STAGE_DIR"/*.crx "$STAGE_DIR"/*.zip "$STAGE_DIR"/update.xml 2>/dev/null || true
find "$STAGE_DIR" -type f -name ".DS_Store" -delete 2>/dev/null || true
find "$STAGE_DIR" -type f -name "*~" -delete 2>/dev/null || true

# Transform manifest.json:
# 1. Update version to match app version
# 2. Ensure NO "key" field exists (stores sign with their own key)
# 3. Ensure NO "update_url" field exists (stores handle updates)
python3 - <<PY
import json
from pathlib import Path

manifest_path = Path("$STAGE_DIR") / "manifest.json"
with open(manifest_path, "r", encoding="utf-8") as f:
    data = json.load(f)

data["version"] = "$VERSION"
data.pop("key", None)
data.pop("update_url", None)

with open(manifest_path, "w", encoding="utf-8") as f:
    json.dump(data, f, indent=2, ensure_ascii=False)
    f.write("\n")
PY

CHROME_ZIP="$DIST_DIR/chronos-chrome-web-store-$VERSION.zip"
EDGE_ZIP="$DIST_DIR/chronos-edge-addons-$VERSION.zip"

rm -f "$CHROME_ZIP" "$EDGE_ZIP"

# Package Chrome Web Store ZIP
(cd "$STAGE_DIR" && zip -rq -X "$CHROME_ZIP" . -x "*.git*" "*.DS_Store*" "*~*")

# Package Microsoft Edge Add-ons ZIP (identical clean package)
cp "$CHROME_ZIP" "$EDGE_ZIP"

echo "=== Pacotes das Lojas Gerados com Sucesso ==="
echo "Versão: $VERSION"
echo "Chrome Web Store: $CHROME_ZIP ($(du -h "$CHROME_ZIP" | cut -f1))"
echo "Edge Add-ons:     $EDGE_ZIP ($(du -h "$EDGE_ZIP" | cut -f1))"
