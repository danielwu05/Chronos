#!/bin/bash
# Abre um programa NA SESSÃO interativa da VM (não na do ssh). Uso: vrun.sh "msedge.exe https://example.com"
H=daniel@192.168.122.64; O="-o LogLevel=ERROR"
ssh $O $H "schtasks /Create /F /TN QaRun /SC ONCE /ST 00:00 /IT /RL LIMITED /TR \"cmd /c start \\\"\\\" $1\"" >/dev/null && ssh $O $H "schtasks /Run /TN QaRun" >/dev/null
