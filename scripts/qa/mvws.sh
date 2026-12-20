#!/bin/bash
# mvws.sh <classe> <workspace>: move as janelas da classe para o workspace, sem seguir (Hyprland 0.56, sintaxe Lua).
# Mover só depois do 1º quadro (~6 s), senão a janela Flutter fica preta.
hyprctl clients -j | python3 -c "import json,sys;[print(c['address']) for c in json.load(sys.stdin) if c['class']=='$1']" |
while read -r a; do
  hyprctl dispatch "hl.dsp.window.move({ workspace = \"$2\", follow = false, window = \"address:$a\" })" >/dev/null
done
