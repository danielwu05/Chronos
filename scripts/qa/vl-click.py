#!/usr/bin/env python3
"""vl-click.py X Y [right] — clique na VM Linux (coordenadas da captura reduzida para 960 px de largura)."""
import json, subprocess, sys, time
W, H = 960, 600  # captura 1280x800 reduzida a 960x600
def ev(e):
    subprocess.run(['virsh', '-c', 'qemu:///system', 'qemu-monitor-command', 'chronos-linux',
                    json.dumps({"execute": "input-send-event", "arguments": {"events": e}})], check=True, capture_output=True)
x, y = float(sys.argv[1]), float(sys.argv[2]); b = 'right' if len(sys.argv) > 3 else 'left'
ev([{"type": "abs", "data": {"axis": "x", "value": int(x / W * 32767)}}, {"type": "abs", "data": {"axis": "y", "value": int(y / H * 32767)}}])
time.sleep(0.05); ev([{"type": "btn", "data": {"down": True, "button": b}}]); time.sleep(0.08); ev([{"type": "btn", "data": {"down": False, "button": b}}])
