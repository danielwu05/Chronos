#!/bin/bash
# Imprime em JSON a posição da pílula na VM Windows (pixels reais) e se ela é a janela de cima naquele ponto.
H=daniel@192.168.122.64; O="-o LogLevel=ERROR -o BatchMode=yes"
scp -q $O "$(dirname "$0")/w-pillrect.ps1" $H:w-pillrect.ps1
ssh $O $H "del C:\\Users\\daniel\\pillrect.json 2>nul & schtasks /Create /F /TN QaPill /SC ONCE /ST 00:00 /IT /RL LIMITED /TR \"powershell -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File C:\\Users\\daniel\\w-pillrect.ps1\" & schtasks /Run /TN QaPill" >/dev/null 2>&1
for i in $(seq 1 30); do sleep 1; r=$(ssh $O $H "type C:\\Users\\daniel\\pillrect.json" 2>/dev/null); [ -n "$r" ] && { echo "$r"; exit 0; }; done; echo "sem resposta" >&2; exit 1
