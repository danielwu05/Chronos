#!/usr/bin/env python3
"""Linux dev app via AT-SPI (sem focar a janela). Uso:
  lat.py                 lista papel|nome dos elementos visíveis
  lat.py click|clickx "texto"   aciona (clickx = nome exato) (ação 0) o 1º elemento cujo nome contém "texto"
  lat.py type "texto" "valor"  escreve no campo cujo nome contém "texto"
APP = com.example.chronos_app.dev (troque com CHRONOS_ATSPI_APP)."""
import os, sys, gi
gi.require_version('Atspi', '2.0')
from gi.repository import Atspi
APP = os.environ.get('CHRONOS_ATSPI_APP', 'com.example.chronos_app.dev')

def app():
    d = Atspi.get_desktop(0)
    for i in range(d.get_child_count()):
        c = d.get_child_at_index(i)
        if c and c.get_name() == APP:
            return c
    sys.exit('app não encontrado no AT-SPI')

def walk(n, depth=0):
    if depth > 60 or n is None:
        return
    yield n
    for i in range(n.get_child_count()):
        try:
            yield from walk(n.get_child_at_index(i), depth + 1)
        except Exception:
            pass

def rn(n):
    try:
        return n.get_role_name()
    except Exception:
        return ''

def label(n):
    t = n.get_name() or ''
    if not t:
        try:
            ti = n.get_text_iface()
            if ti:
                t = ti.get_text(0, ti.get_character_count())
        except Exception:
            pass
    return t.replace('\n', ' ').strip()

a = sys.argv[1:]
nodes = list(walk(app()))
if not a:
    for n in nodes:
        t = label(n)
        if t:
            print(f"{n.get_role_name()}|{t}")
elif a[0] in ('click', 'clickx'):
    for n in nodes:
        if (label(n) == a[1]) if a[0] == 'clickx' else (a[1].lower() in label(n).lower()):
            act = n.get_action_iface()
            if act and act.get_n_actions():
                act.do_action(0); print('ok:', label(n)); break
    else:
        sys.exit('não achei: ' + a[1])
elif a[0] == 'buttons':
    bs = [n for n in nodes if rn(n) in ('button', 'toggle button', 'check box', 'radio button', 'switch')]
    for i, n in enumerate(bs):
        print(i, repr(label(n)))
elif a[0] == 'clicki':
    bs = [n for n in nodes if rn(n) in ('button', 'toggle button', 'check box', 'radio button', 'switch')]
    bs[int(a[1])].get_action_iface().do_action(0); print('ok', a[1])
elif a[0] == 'type':
    for n in nodes:
        if a[1].lower() in label(n).lower() and n.get_editable_text_iface():
            e = n.get_editable_text_iface(); e.set_text_contents(a[2]); print('ok'); break
    else:
        sys.exit('campo não achado: ' + a[1])
