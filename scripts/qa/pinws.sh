#!/bin/bash
# pinws.sh <pid>: enquanto o processo <pid> viver, mantém VM no ws 10 (0) e emulador no ws 8.
while kill -0 "$1" 2>/dev/null; do
  hyprctl clients -j | python3 -c "
import json,sys
for c in json.load(sys.stdin):
    cl=(c['class'] or '').lower(); t=(c['title'] or '').lower(); ws=c['workspace']['id']
    if cl=='virt-viewer' and ws!=10: print(c['address'],10)
    elif ('emulator' in cl or t.startswith('android emulator')) and ws!=8: print(c['address'],8)
" | while read a w; do hyprctl dispatch "hl.dsp.window.move({ workspace = \"$w\", follow = false, window = \"address:$a\" })" >/dev/null; done
  sleep 0.5
done
