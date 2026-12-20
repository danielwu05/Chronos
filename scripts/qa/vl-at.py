#!/usr/bin/env python3
"""vl-at.py — tela do Chronos na VM Linux por AT-SPI (roda DENTRO da VM; use via scripts/qa/vl.sh).
  dump [app]            árvore de texto (papel|nome) do app (padrão: chronos)
  click "texto" [n]     doAction no n-ésimo (0) elemento cujo nome CONTÉM o texto (botão, aba, item…)
  focus "campo"         põe o foco no campo (depois digite com scripts/qa/vl-type.py "texto")
  set "texto" "valor"   escreve no n-ésimo campo editável cujo nome/descrição contém o texto ("" = 1º campo)
"""
import sys, pyatspi

APP = 'chronos'

def nodes(n, dep=0):
    try:
        yield n, dep
        for i in range(min(n.childCount, 400)):
            yield from nodes(n.getChildAtIndex(i), dep + 1)
    except Exception:
        return

def app_root(name=APP):
    for a in pyatspi.Registry.getDesktop(0):
        if a and name in (a.name or '').lower():
            return a
    sys.exit(f'app "{name}" não encontrado no AT-SPI')

def label(n):
    try:
        return (n.name or '') + ' ' + (n.description or '')
    except Exception:
        return ''

a = sys.argv
cmd = a[1] if len(a) > 1 else 'dump'
if cmd == 'dump':
    for n, d in nodes(app_root(a[2] if len(a) > 2 else APP)):
        try:
            nm = (n.name or '').replace('\n', ' / ')
            st = n.getState()
            flags = ''.join(f for f, s in (('[x]', pyatspi.STATE_CHECKED), ('[sel]', pyatspi.STATE_SELECTED)) if st.contains(s))
            if nm or n.getRoleName() in ('text', 'entry', 'password text'):
                print(f"{'  ' * min(d, 8)}{n.getRoleName()}|{nm[:200]}{flags}")
        except Exception:
            pass
elif cmd == 'click':
    want, idx = a[2].lower(), int(a[3]) if len(a) > 3 else 0
    hits = [n for n, _ in nodes(app_root()) if want in label(n).lower()]
    hits = [n for n in hits if n.queryAction().nActions > 0] if hits else hits
    if len(hits) <= idx:
        sys.exit(f'sem elemento clicável com "{a[2]}" (achados: {len(hits)})')
    n = hits[idx]; n.queryAction().doAction(0); print(f'clicou: {n.getRoleName()}|{n.name[:80]}')
elif cmd == 'focus':
    want = a[2].lower()
    hits = [n for n, _ in nodes(app_root()) if n.getRoleName() in ('text', 'entry', 'password text') and want in label(n).lower()]
    if not hits:
        sys.exit(f'sem campo editável com "{a[2]}"')
    c = hits[0].queryComponent(); c.grabFocus(); print('foco em', hits[0].name[:60])
elif cmd == 'set':
    want, val = a[2].lower(), a[3]
    hits = [n for n, _ in nodes(app_root()) if n.getRoleName() in ('text', 'entry', 'password text') and want in label(n).lower()]
    if not hits:
        sys.exit(f'sem campo editável com "{a[2]}"')
    t = hits[0].queryEditableText(); t.setTextContents(val); print(f'escreveu {len(val)} chars em {hits[0].name[:60]!r}')
else:
    print(__doc__)
