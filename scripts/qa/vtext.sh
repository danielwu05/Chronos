#!/bin/bash
# Texto da tela da VM via UI Automation (barato; use antes de vshot.sh). Uso: vtext.sh [título] [filtro-grep]
# Coordenadas = centro em pixels da VM (para vm.py multiplicar por 0.6).
H=daniel@192.168.122.64; O="-o LogLevel=ERROR"
scp -q $O "$(dirname "$0")/vtext.ps1" $H:vtext.ps1
ssh $O $H "del C:\\Users\\daniel\\vtext.txt 2>nul" >/dev/null
if ssh $O $H "schtasks /Create /F /TN QaText /SC ONCE /ST 00:00 /IT /RL LIMITED /TR \"powershell -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File C:\\Users\\daniel\\vtext.ps1 ${1:-Chronos}\"" >/dev/null 2>&1; then
  ssh $O $H "schtasks /Run /TN QaText" >/dev/null
else   # contrato de admin aplicado: schtasks negado → abre pelo Executar (Win+R) na sessão do usuário via teclado QMP
  python3 "$(dirname "$0")/vm.py" key meta_l+r; sleep 1.5
  python3 "$(dirname "$0")/vm.py" type "powershell -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File C:\\Users\\daniel\\vtext.ps1 ${1:-Chronos}"
  python3 "$(dirname "$0")/vm.py" key ret
fi
for i in $(seq 1 90); do sleep 1; ssh $O $H "type C:\\Users\\daniel\\vtext.txt" 2>/dev/null > /tmp/vtext.$$ && [ -s /tmp/vtext.$$ ] && break; done
if [ -n "$2" ]; then grep -i -E "$2" /tmp/vtext.$$; else cat /tmp/vtext.$$; fi; rm -f /tmp/vtext.$$
