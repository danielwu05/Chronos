#!/usr/bin/env bash
# Manda texto/teclas para a janela do app dev do Linux SEM focar (Hyprland send_shortcut).
# Uso: lkeys.sh "texto"   |  lkeys.sh -k Return
A=$(hyprctl clients -j | python3 -c "
import json,os,sys
for c in json.load(sys.stdin):
    try: e=os.readlink('/proc/%d/exe'%c['pid'])
    except OSError: continue
    if '/debug/bundle/' in e: print(c['address'])")
send(){ hyprctl dispatch "hl.dsp.send_shortcut({ mods = \"$2\", key = \"$1\", window = \"address:$A\" })" >/dev/null; }
if [ "$1" = -k ]; then send "$2" "$3"; exit; fi
s="$1"
for ((i=0;i<${#s};i++)); do
  c="${s:i:1}"; m=""
  case "$c" in
    .) k=period;; /) k=slash;; -) k=minus;; :) k=semicolon; m=SHIFT;; ' ') k=space;; _) k=minus; m=SHIFT;;
    [A-Z]) k="${c,,}"; m=SHIFT;; *) k="$c";;
  esac
  send "$k" "$m"
done
