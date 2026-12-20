#!/usr/bin/env python3
"""vl-type.py "texto" [enter] — digita na VM Linux (virsh send-key, teclado US). Só ASCII simples."""
import subprocess, sys
M = {' ': 'KEY_SPACE', '.': 'KEY_DOT', '-': 'KEY_MINUS', '/': 'KEY_SLASH', ',': 'KEY_COMMA', ':': ('KEY_LEFTSHIFT', 'KEY_SEMICOLON'),
     '_': ('KEY_LEFTSHIFT', 'KEY_MINUS'), '@': ('KEY_LEFTSHIFT', 'KEY_2'), '\n': 'KEY_ENTER'}
def keys(c):
    if c.isalpha():
        return ('KEY_LEFTSHIFT', 'KEY_' + c.upper()) if c.isupper() else ('KEY_' + c.upper(),)
    if c.isdigit():
        return ('KEY_' + c,)
    k = M[c]; return k if isinstance(k, tuple) else (k,)
for c in sys.argv[1] + ('\n' if len(sys.argv) > 2 and sys.argv[2] == 'enter' else ''):
    subprocess.run(['virsh', '-c', 'qemu:///system', 'send-key', 'chronos-linux', '--holdtime', '30', *keys(c)], check=True, capture_output=True)
