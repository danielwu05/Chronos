#!/bin/bash
# Digita o desafio do Anti-Burla no W (diálogo já aberto, campo em X Y). Uso: ab-challenge.sh "<início do texto>" [X Y]
# O texto exato vem da tabela pt de rust/src/i18n.rs (desafio só aceita o texto idêntico, sem colar).
cd "$(dirname "$0")/../.."
PREFIX="$1"; X=${2:-455}; Y=${3:-516}
python3 scripts/qa/vm.py click "$X" "$Y"; sleep 1
python3 - "$PREFIX" <<'PY'
import re,subprocess,sys,time
src=open('rust/src/i18n.rs',encoding='utf-8').read()
cands=[m for m in re.findall(r'"((?:[^"\\]|\\.){150,})"',src) if m.startswith(sys.argv[1])]
if not cands: sys.exit('texto não achado: '+sys.argv[1])
t=cands[0]; ws=t.split(' ')
for i,w in enumerate(ws):
    subprocess.run(['python3','scripts/qa/vm.py','type', w+(' ' if i<len(ws)-1 else '')]); time.sleep(0.15)
print(len(t),'caracteres')
PY
