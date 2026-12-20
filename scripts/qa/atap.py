#!/usr/bin/env python3
"""atap.py "texto" -> toca no centro do 1º nó cujo text/content-desc contém o texto; atap.py -x "texto" = texto EXATO;
sem argumento lista o texto da tela."""
import re, subprocess, sys
x = subprocess.run("adb exec-out uiautomator dump /dev/tty", shell=True, capture_output=True, text=True).stdout
nodes = re.findall(r'<node [^>]*>', x)
def attr(n, a):
    m = re.search(a + r'="([^"]*)"', n)
    return m.group(1) if m else ''
if len(sys.argv) < 2:
    for n in nodes:
        t = attr(n, 'text') or attr(n, 'content-desc')
        if t:
            print(repr(t[:70]), attr(n, 'bounds'))
    sys.exit()
exact = sys.argv[1] == '-x'
want = sys.argv[2] if exact else sys.argv[1]
for n in nodes:
    t = attr(n, 'text') + ' ' + attr(n, 'content-desc')
    if (want in (attr(n, 'text'), attr(n, 'content-desc'))) if exact else (want in t):
        b = list(map(int, re.findall(r'\d+', attr(n, 'bounds'))))
        cx, cy = (b[0] + b[2]) // 2, (b[1] + b[3]) // 2
        subprocess.run(['adb', 'shell', 'input', 'tap', str(cx), str(cy)])
        print('tap', cx, cy, repr(t.strip()[:50]))
        sys.exit()
print('NOT FOUND')
sys.exit(1)
