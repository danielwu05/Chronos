#!/bin/bash
# agy-status.sh: uma linha por agy lançado com agy-run.sh (+ comandos negados, para ampliar scripts/agy-settings.json).
S=/home/dwu/Downloads/Faculdade/misc/chronos/build/agy
for f in "$S"/*.status; do [ -e "$f" ] || continue; n=$(basename "$f" .status)
  p=$(cat "$S/$n.pid" 2>/dev/null); kill -0 "$p" 2>/dev/null && v=vivo || v=parado
  printf '%-10s %-6s %s\n' "$n" "$v" "$(cat "$f")"; done
[ -s "$S/negados.txt" ] && { echo "-- negados:"; tail -5 "$S/negados.txt"; }
true
