#!/bin/bash
# agy-wait-any.sh: sai assim que QUALQUER agy de build/agy/*.pid terminar (para o Claude ser acordado e dar a próxima tarefa).
S=/home/dwu/Downloads/Faculdade/misc/chronos/build/agy
while :; do
  for f in "$S"/*.pid; do p=$(cat "$f"); n=$(basename "$f" .pid)
    [ -f "$S/$n.waited" ] && [ "$(cat "$S/$n.waited")" = "$p" ] && continue
    if ! [ -e "/proc/$p" ] || grep -q ') Z' "/proc/$p/stat"; then echo "$p" > "$S/$n.waited"; echo "TERMINOU: $n ($(cat "$S/$n.status" 2>/dev/null))"; exit 0; fi
  done; sleep 20
done
