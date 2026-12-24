#!/usr/bin/env bash
# scripts/qa/prep-dev-extension.sh — gera cópia DEV das extensões (Chrome e Firefox)
# reaproveitando o trecho de preparação do scripts/dev.sh (fonte única).
# Uso: prep-dev-extension.sh [--mode debug|profile|release] <dest_dir>
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
MODE="profile"
DEST_DIR=""

while [ "$#" -gt 0 ]; do
  case "$1" in
    --mode)
      MODE="${2:?--mode requer valor}"
      shift 2
      ;;
    -h|--help)
      echo "Uso: $0 [--mode debug|profile|release] <dest_dir>"
      exit 0
      ;;
    *)
      DEST_DIR="$1"
      shift
      ;;
  esac
done

if [ -z "$DEST_DIR" ]; then
  echo "ERRO: informe o diretório de destino." >&2
  exit 2
fi

case "${MODE,,}" in
  release)
    exit 0
    ;;
  debug|profile)
    ;;
  *)
    echo "ERRO: modo inválido '$MODE' (use debug, profile ou release)." >&2
    exit 2
    ;;
esac

SNIPPET="$(sed -n '/^# Dev extension/,/^PY$/p' "$ROOT/scripts/dev.sh")"
if [ -z "$SNIPPET" ]; then
  echo "ERRO: trecho '# Dev extension' não encontrado em $ROOT/scripts/dev.sh" >&2
  exit 1
fi

STAGE_BASE="$(mktemp -d)"
trap 'rm -rf "$STAGE_BASE"' EXIT

build_variant() {
  local variant="$1"
  local src_dir="$2"
  local target_dir="$DEST_DIR/$variant"
  local stage_dir="$STAGE_BASE/stage_$variant"
  local work_root="$STAGE_BASE/work_$variant"

  mkdir -p "$stage_dir" "$work_root"
  ln -s "$src_dir" "$work_root/chronos_extension"
  ln -s "$ROOT/pubspec.yaml" "$work_root/pubspec.yaml"
  if [ -f "$ROOT/chronos_extension.pem" ]; then
    ln -s "$ROOT/chronos_extension.pem" "$work_root/chronos_extension.pem"
  fi

  (
    cd "$work_root"
    ROOT="$work_root" DEV_DIR="$stage_dir" bash -c "set -euo pipefail; ROOT='$work_root'; DEV_DIR='$stage_dir'; $SNIPPET"
  ) >/dev/null

  local ext_out="$stage_dir/extension"
  find "$ext_out" -type f \( -name '*.pem' -o -name '*.crx' -o -name '*.xpi' \) -delete

  if [ "$variant" = "firefox" ]; then
    python3 - "$ext_out/manifest.json" <<'PY'
import json, sys
p = sys.argv[1]
m = json.load(open(p, encoding="utf-8"))
m.pop("key", None)
m.pop("update_url", None)
gecko = m.get("browser_specific_settings", {}).get("gecko")
if isinstance(gecko, dict):
    gecko.pop("update_url", None)
json.dump(m, open(p, "w", encoding="utf-8"), indent=2, ensure_ascii=False)
PY
  fi

  rm -rf "$target_dir"
  mkdir -p "$DEST_DIR"
  mv "$ext_out" "$target_dir"
}

build_variant "chrome" "$ROOT/chronos_extension"
build_variant "firefox" "$ROOT/chronos_extension_firefox"
