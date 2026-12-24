#!/usr/bin/env bash
# scripts/qa/test_w_dev_extensao.sh — testes de nível script para W-DEV-EXTENSAO (sem VM).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PREP="$ROOT/scripts/qa/prep-dev-extension.sh"
VMRUN="$ROOT/scripts/vm-windows-run.sh"

PASS=0
FAIL=0

ok() {
  echo "  [OK] $1"
  PASS=$((PASS + 1))
}

fail() {
  echo "  [FAIL] $1" >&2
  FAIL=$((FAIL + 1))
}

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

hash_tree() {
  local dir="$1"
  (cd "$dir" && find . -type f | LC_ALL=C sort | xargs -r sha256sum)
}

echo "=== Test 1: bash -n nos scripts ==="
if bash -n "$VMRUN" && { [ -f "$PREP" ] && bash -n "$PREP"; }; then
  ok "bash -n válido"
else
  fail "bash -n falhou ou $PREP ausente"
fi

echo "=== Test 2: preparar cópia dev (Chrome + Firefox) em pasta com espaço + arquivo velho ==="
BEFORE_CHROME="$(hash_tree "$ROOT/chronos_extension")"
BEFORE_FF="$(hash_tree "$ROOT/chronos_extension_firefox")"

DEST_SPACED="$TMP_DIR/pasta com espaco/dev ext"
mkdir -p "$DEST_SPACED/chrome" "$DEST_SPACED/firefox"
echo "velho" > "$DEST_SPACED/chrome/arquivo_velho.txt"
echo "velho" > "$DEST_SPACED/firefox/arquivo_velho.txt"

if [ -x "$PREP" ] && "$PREP" --mode profile "$DEST_SPACED"; then
  ok "prep-dev-extension.sh executou em caminho com espaço"
else
  fail "prep-dev-extension.sh falhou ou não existe"
fi

AFTER_CHROME="$(hash_tree "$ROOT/chronos_extension")"
AFTER_FF="$(hash_tree "$ROOT/chronos_extension_firefox")"
if [ "$BEFORE_CHROME" = "$AFTER_CHROME" ] && [ "$BEFORE_FF" = "$AFTER_FF" ]; then
  ok "extensões originais idênticas antes e depois (sha256)"
else
  fail "extensões originais foram alteradas!"
fi

if [ ! -e "$DEST_SPACED/chrome/arquivo_velho.txt" ] && [ ! -e "$DEST_SPACED/firefox/arquivo_velho.txt" ]; then
  ok "pasta de destino existente com arquivo velho foi refeita"
else
  fail "arquivo velho permaneceu na pasta de destino"
fi

for variant in chrome firefox; do
  VDIR="$DEST_SPACED/$variant"
  if [ ! -f "$VDIR/manifest.json" ]; then
    fail "$variant: manifest.json ausente"
    continue
  fi

  # Nenhuma 4545/4546 (127.0.0.1:4545 ou 127.0.0.1:4546)
  if grep -rnE --include='*.js' --include='*.json' --include='*.html' '127\.0\.0\.1:454[56]' "$VDIR" >/dev/null 2>&1; then
    fail "$variant: ainda contém 127.0.0.1:4545/4546"
  else
    ok "$variant: nenhuma 127.0.0.1:4545/4546"
  fi

  # Contém 5545/5546
  if grep -rn --include='*.js' '127\.0\.0\.1:5545' "$VDIR" >/dev/null 2>&1 && \
     grep -rn --include='*.js' '127\.0\.0\.1:5546' "$VDIR" >/dev/null 2>&1; then
    ok "$variant: contém 127.0.0.1:5545 e 5546"
  else
    fail "$variant: não contém 127.0.0.1:5545/5546"
  fi

  # manifest.json: nome com (DEV) e sem update_url
  if python3 - "$VDIR/manifest.json" <<'PY'
import json, sys
m = json.load(open(sys.argv[1], encoding="utf-8"))
assert m.get("name", "").endswith(" (DEV)"), f"name={m.get('name')}"
assert "update_url" not in m, "top-level update_url present"
gecko = m.get("browser_specific_settings", {}).get("gecko", {})
assert "update_url" not in gecko, "gecko.update_url present"
PY
  then
    ok "$variant: manifest.json com (DEV) e sem update_url"
  else
    fail "$variant: manifest.json inválido para DEV"
  fi

  # Nenhum .pem / .crx / .xpi
  BAD_FILES="$(find "$VDIR" -type f \( -name '*.pem' -o -name '*.crx' -o -name '*.xpi' \))"
  if [ -z "$BAD_FILES" ]; then
    ok "$variant: nenhum .pem/.crx/.xpi"
  else
    fail "$variant: encontrou arquivos proibidos: $BAD_FILES"
  fi

  # node --check nos .js gerados
  JS_ERR=0
  while IFS= read -r -d '' jsf; do
    if ! node --check "$jsf" >/dev/null 2>&1; then
      echo "    node --check falhou em: $jsf" >&2
      JS_ERR=1
    fi
  done < <(find "$VDIR" -type f -name '*.js' -print0)
  if [ "$JS_ERR" -eq 0 ]; then
    ok "$variant: node --check passou em todos os .js"
  else
    fail "$variant: node --check falhou em algum .js"
  fi
done

echo "=== Test 3: modo release não gera cópia dev ==="
DEST_REL="$TMP_DIR/release_dest"
if [ -x "$PREP" ] && "$PREP" --mode release "$DEST_REL"; then
  if [ ! -e "$DEST_REL/chrome" ] && [ ! -e "$DEST_REL/firefox" ]; then
    ok "prep-dev-extension.sh --mode release não gerou cópia dev"
  else
    fail "prep-dev-extension.sh --mode release gerou arquivos!"
  fi
else
  fail "prep-dev-extension.sh --mode release falhou"
fi

echo "=== Test 4: vm-windows-run.sh --dry-run (--profile vs --release) ==="
DRY_PROF="$("$VMRUN" --profile --dry-run 2>&1 || true)"
if echo "$DRY_PROF" | grep -q "chronos-dev-ext" && echo "$DRY_PROF" | grep -q -- "--load-extension="; then
  ok "vm-windows-run.sh --profile --dry-run mostra pasta dev e --load-extension"
else
  fail "vm-windows-run.sh --profile --dry-run não menciona pasta dev / --load-extension"
fi

DRY_REL="$("$VMRUN" --release --dry-run 2>&1 || true)"
if ! echo "$DRY_REL" | grep -q "chronos-dev-ext"; then
  ok "vm-windows-run.sh --release --dry-run não gera cópia dev"
else
  fail "vm-windows-run.sh --release --dry-run mencionou cópia dev"
fi

echo ""
echo "Resumo: $PASS passaram, $FAIL falharam"
[ "$FAIL" -eq 0 ]
