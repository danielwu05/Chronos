#!/usr/bin/env python3
"""vm.py click X Y | rclick X Y | key k1[+k2] | type "texto" — entrada na VM Windows via QMP.
Coordenadas X Y são da captura reduzida (60%) feita por vshot.sh; o tamanho real vem de build/qa/v.ppm."""
import json, os, struct, subprocess, sys, time
DOM = os.environ.get('VM_DOMAIN', 'chronos-win11')
SC = 0.6
SHOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', '..', 'build', 'qa', 'v.ppm')
def dims():
    d = open(SHOT, 'rb').read(32)
    if d[1:4] == b'PNG':
        return struct.unpack('>II', d[16:24])
    t = d.split()
    return int(t[1]), int(t[2])
def qmp(cmd):
    subprocess.run(['virsh', '-c', 'qemu:///system', 'qemu-monitor-command', DOM, json.dumps(cmd)],
                   check=True, capture_output=True)
def ev(events):
    qmp({"execute": "input-send-event", "arguments": {"events": events}})
def click(x, y, btn='left'):
    W, H = dims()
    ax = int(x / SC / W * 32767); ay = int(y / SC / H * 32767)
    ev([{"type": "abs", "data": {"axis": "x", "value": ax}}, {"type": "abs", "data": {"axis": "y", "value": ay}}])
    time.sleep(0.1)
    ev([{"type": "btn", "data": {"down": True, "button": btn}}]); time.sleep(0.08)
    ev([{"type": "btn", "data": {"down": False, "button": btn}}])
def drag(x1, y1, x2, y2, steps=25):
    """Pixels reais da VM (sem a escala de 60%); W H vêm do ambiente VM_W/VM_H."""
    W, H = int(os.environ['VM_W']), int(os.environ['VM_H'])
    def mv(x, y):
        ev([{"type": "abs", "data": {"axis": "x", "value": int(x / (W - 1) * 32767)}}, {"type": "abs", "data": {"axis": "y", "value": int(y / (H - 1) * 32767)}}])
    mv(x1, y1); time.sleep(0.2)
    ev([{"type": "btn", "data": {"down": True, "button": "left"}}]); time.sleep(0.15)
    for i in range(1, steps + 1):
        mv(x1 + (x2 - x1) * i / steps, y1 + (y2 - y1) * i / steps); time.sleep(0.03)
    time.sleep(0.2)
    ev([{"type": "btn", "data": {"down": False, "button": "left"}}])
def key(combo):
    ks = combo.split('+')
    ev([{"type": "key", "data": {"down": True, "key": {"type": "qcode", "data": k}}} for k in ks]); time.sleep(0.06)
    ev([{"type": "key", "data": {"down": False, "key": {"type": "qcode", "data": k}}} for k in reversed(ks)])
M = {'\\': 'backslash', ' ': 'spc', '-': 'minus', '.': 'dot', '/': 'slash', ':': 'shift+semicolon',
     '_': 'shift+minus', '@': 'shift+2', '?': 'shift+slash', '=': 'equal', '&': 'shift+7',
     '(': 'shift+9', ')': 'shift+0', '>': 'shift+dot', '<': 'shift+comma', ',': 'comma', '"': 'shift+apostrophe',
     "'": 'apostrophe', '|': 'shift+backslash', '{': 'shift+bracket_left', '}': 'shift+bracket_right', '[': 'bracket_left',
     ']': 'bracket_right', ';': 'semicolon', '+': 'shift+equal', '*': 'shift+8', '!': 'shift+1', '$': 'shift+4', '%': 'shift+5', '^': 'shift+6', '#': 'shift+3', '~': 'shift+grave_accent', '`': 'grave_accent'}
def altcode(c):
    # Windows: Alt + 0NNN no teclado numérico (caracteres fora do ASCII, ex. ç é ã)
    ds = ['kp_%s' % d for d in '0%d' % ord(c)]
    ev([{"type": "key", "data": {"down": True, "key": {"type": "qcode", "data": "alt"}}}]); time.sleep(0.03)
    for d in ds:
        key(d); time.sleep(0.02)
    ev([{"type": "key", "data": {"down": False, "key": {"type": "qcode", "data": "alt"}}}])
def typ(t):
    for c in t:
        if ord(c) > 127:
            altcode(c)
        elif c.isalpha() and c.isupper():
            key('shift+' + c.lower())
        elif c.isalnum():
            key(c.lower())
        else:
            key(M[c])
        time.sleep(0.03)
a = sys.argv
if a[1] == 'click':
    click(float(a[2]), float(a[3]))
elif a[1] == 'move':     # move X Y (só passa o mouse; ex.: abrir tooltip)
    W, H = dims()
    ev([{"type": "abs", "data": {"axis": "x", "value": int(float(a[2]) / SC / W * 32767)}}, {"type": "abs", "data": {"axis": "y", "value": int(float(a[3]) / SC / H * 32767)}}])
elif a[1] == 'drag':     # drag X1 Y1 X2 Y2 (pixels reais; exige VM_W e VM_H)
    drag(*map(float, a[2:6]))
elif a[1] == 'rclick':   # clique direito
    click(float(a[2]), float(a[3]), 'right')
elif a[1] == 'scroll':   # scroll X Y N  (N>0 desce, N<0 sobe)
    W, H = dims(); x, y, n = float(a[2]), float(a[3]), int(a[4])
    ev([{"type": "abs", "data": {"axis": "x", "value": int(x / SC / W * 32767)}}, {"type": "abs", "data": {"axis": "y", "value": int(y / SC / H * 32767)}}])
    b = 'wheel-down' if n > 0 else 'wheel-up'
    for _ in range(abs(n)):
        ev([{"type": "btn", "data": {"down": True, "button": b}}]); ev([{"type": "btn", "data": {"down": False, "button": b}}]); time.sleep(0.05)
elif a[1] == 'key':
    key(a[2])
elif a[1] == 'type':
    typ(a[2])
