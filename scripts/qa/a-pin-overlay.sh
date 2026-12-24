#!/usr/bin/env bash
# Tela de bloqueio x PIN (Android). Uso: a-pin-overlay.sh <pasta> <pacote/atividade> [pin]
# Só capturas: o uiautomator suspende a acessibilidade e derruba a tela de bloqueio.
set -u; out=$1; act=$2; pin=${3:-}; mkdir -p "$out"; P=io.github.danielwu05.chronos
db="/data/data/$P/app_flutter/chronos-dev.db"; pk=${act%%/*}
n() { adb shell "sqlite3 $db \"select count(*) from open_attempts where entity='$pk'\"" | tr -d '\r'; }
shot() { adb exec-out screencap -p > "$out/$1.png"; }
adb shell am start -n "$act" >/dev/null 2>&1; sleep 3; shot 1-bloqueado; antes=$(n)
adb shell input keyevent KEYCODE_SLEEP; sleep 2; adb shell input keyevent KEYCODE_WAKEUP; sleep 2; shot 2-travado
adb shell input swipe 540 2000 540 600 200; sleep 2; shot 3-pin
if [ -n "$pin" ]; then adb shell "input text $pin; input keyevent KEYCODE_ENTER; sleep 1; screencap -p /sdcard/v1.png; sleep 1; screencap -p /sdcard/v2.png"
else adb shell "sleep 1; screencap -p /sdcard/v1.png; sleep 1; screencap -p /sdcard/v2.png"; fi
adb pull /sdcard/v1.png "$out/4-1s.png" >/dev/null; adb pull /sdcard/v2.png "$out/5-2s.png" >/dev/null
echo "{\"alvo\":\"$pk\",\"tentativas_antes\":$antes,\"tentativas_depois\":$(n)}" | tee "$out/r.json"
python3 - "$out" <<'P'
import sys,glob
from PIL import Image
f=sorted(glob.glob(sys.argv[1]+'/[1-5]-*.png')); w=Image.new('RGB',(200*len(f),445))
for i,x in enumerate(f): w.paste(Image.open(x).convert('RGB').resize((198,440)),(i*200,0))
w.save(sys.argv[1]+'/tira.png')
P
