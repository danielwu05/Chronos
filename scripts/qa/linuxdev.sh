#!/bin/bash
# (Re)abre o Chronos dev (padrão: cópia ../chronos-qa) e move para o workspace 9 depois do 1º quadro.
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
BIN="${1:-$ROOT/../chronos-qa/build/linux/x64/debug/bundle/chronos_app}"
mkdir -p "$ROOT/build/qa"
for p in $(ps -eo pid,args | awk -v b="$BIN" '$2==b {print $1}'); do kill "$p"; done; sleep 2
setsid -f "$BIN" > "$ROOT/build/qa/linux-dev.log" 2>&1
for _ in $(seq 30); do
  sleep 1
  a=$(hyprctl clients -j | python3 -c "
import json,os,sys
for c in json.load(sys.stdin):
    try: e=os.readlink('/proc/%d/exe'%c['pid'])
    except OSError: continue
    if '/debug/bundle/' in e: print(c['address'])")
  [ -n "$a" ] && break
done
sleep 6
hyprctl dispatch "hl.dsp.window.move({ workspace = \"9\", follow = false, window = \"address:$a\" })" >/dev/null
