#!/usr/bin/env bash
set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
EXPORT_SCRIPT="$ROOT/scripts/lib/export-head.sh"

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

PASS=0
FAIL=0

report_case() {
  local id="$1"
  local ok="$2"
  local msg="$3"
  if [ "$ok" -eq 1 ]; then
    echo "PASS [$id] $msg"
    PASS=$((PASS + 1))
  else
    echo "FAIL [$id] $msg"
    FAIL=$((FAIL + 1))
  fi
}

if [ ! -f "$EXPORT_SCRIPT" ]; then
  echo "INFO: $EXPORT_SCRIPT ainda não existe."
fi

REPO="$WORK/repo"
mkdir -p "$REPO/sub dir"
git init -q "$REPO"
git -C "$REPO" config user.email "test@example.com"
git -C "$REPO" config user.name "Test"

printf '*.pem\n' > "$REPO/.gitignore"
printf 'v1-head\n' > "$REPO/tracked.txt"
printf 'keep-in-head\n' > "$REPO/to-delete.txt"
printf 'spaced-content\n' > "$REPO/sub dir/file with spaces.txt"

git -C "$REPO" add .
git -C "$REPO" commit -q -m "init"

# g1: árvore limpa com --require-clean -> saída 0
g1_ok=0
if [ -f "$EXPORT_SCRIPT" ]; then
  if bash "$EXPORT_SCRIPT" --require-clean "$REPO" "$WORK/dest_g_clean" >/dev/null 2>&1; then
    g1_ok=1
  fi
fi

# Suja o repositório para os testes a, b, c, d, e, g
printf 'secret\n' > "$REPO/chronos_extension.pem"
printf 'untracked\n' > "$REPO/untracked.txt"
printf 'v2-dirty\n' > "$REPO/tracked.txt"
rm -f "$REPO/to-delete.txt"

dirty_rc=1
dirty_out=""
if [ -f "$EXPORT_SCRIPT" ]; then
  dirty_out="$(bash "$EXPORT_SCRIPT" "$REPO" "$WORK/dest_dirty" 2>&1)"
  dirty_rc=$?
fi

# a) arquivo ignorado (*.pem no .gitignore) presente na pasta -> AUSENTE no destino
a_ok=0
if [ "$dirty_rc" -eq 0 ] && [ -d "$WORK/dest_dirty" ] && [ ! -e "$WORK/dest_dirty/chronos_extension.pem" ]; then
  a_ok=1
fi
report_case "a" "$a_ok" "arquivo ignorado (*.pem) ausente no destino"

# b) arquivo não rastreado e não ignorado -> ausente
b_ok=0
if [ "$dirty_rc" -eq 0 ] && [ -d "$WORK/dest_dirty" ] && [ ! -e "$WORK/dest_dirty/untracked.txt" ]; then
  b_ok=1
fi
report_case "b" "$b_ok" "arquivo não rastreado ausente no destino"

# c) arquivo rastreado com mudança não commitada -> destino tem a versão do HEAD
c_ok=0
if [ "$dirty_rc" -eq 0 ] && [ -f "$WORK/dest_dirty/tracked.txt" ]; then
  c_val="$(cat "$WORK/dest_dirty/tracked.txt")"
  if [ "$c_val" = "v1-head" ]; then
    c_ok=1
  fi
fi
report_case "c" "$c_ok" "arquivo rastreado modificado localmente mantém versão do HEAD"

# d) arquivo apagado localmente mas no HEAD -> presente no destino
d_ok=0
if [ "$dirty_rc" -eq 0 ] && [ -f "$WORK/dest_dirty/to-delete.txt" ]; then
  d_val="$(cat "$WORK/dest_dirty/to-delete.txt")"
  if [ "$d_val" = "keep-in-head" ]; then
    d_ok=1
  fi
fi
report_case "d" "$d_ok" "arquivo apagado localmente mas no HEAD presente no destino"

# e) nome com espaço e subpasta -> preservado
e_ok=0
if [ "$dirty_rc" -eq 0 ] && [ -f "$WORK/dest_dirty/sub dir/file with spaces.txt" ]; then
  e_val="$(cat "$WORK/dest_dirty/sub dir/file with spaces.txt")"
  if [ "$e_val" = "spaced-content" ]; then
    e_ok=1
  fi
fi
report_case "e" "$e_ok" "nome com espaço e subpasta preservado"

# f) repo sem commits -> erro claro, saída != 0
EMPTY_REPO="$WORK/empty_repo"
git init -q "$EMPTY_REPO"
f_ok=0
if [ -f "$EXPORT_SCRIPT" ]; then
  f_out="$(bash "$EXPORT_SCRIPT" "$EMPTY_REPO" "$WORK/dest_empty" 2>&1)"
  f_rc=$?
  if [ "$f_rc" -ne 0 ] && echo "$f_out" | grep -qiE 'commit|HEAD'; then
    f_ok=1
  fi
fi
report_case "f" "$f_ok" "repo sem commits retorna erro claro e saída != 0"

# g) --require-clean com árvore suja -> saída != 0; árvore limpa -> 0; sem opção e suja -> 0 + aviso
g_dirty_req_ok=0
if [ -f "$EXPORT_SCRIPT" ]; then
  if ! bash "$EXPORT_SCRIPT" --require-clean "$REPO" "$WORK/dest_g_dirty" >/dev/null 2>&1; then
    g_dirty_req_ok=1
  fi
fi
g_dirty_warn_ok=0
if [ "$dirty_rc" -eq 0 ] && echo "$dirty_out" | grep -qiE 'aviso|suja|não testad'; then
  g_dirty_warn_ok=1
fi
g_ok=0
if [ "$g1_ok" -eq 1 ] && [ "$g_dirty_req_ok" -eq 1 ] && [ "$g_dirty_warn_ok" -eq 1 ]; then
  g_ok=1
fi
report_case "g" "$g_ok" "--require-clean (suja!=0, limpa=0) e sem opção com suja (0 + aviso)"

TOTAL=$((PASS + FAIL))
echo "TOTAL: $PASS/$TOTAL PASS ($FAIL FAIL)"
[ "$FAIL" -eq 0 ]
