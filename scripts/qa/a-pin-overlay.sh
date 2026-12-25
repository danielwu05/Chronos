#!/usr/bin/env bash
# Tela de bloqueio x PIN (Android). Uso: [ESPERA=s] a-pin-overlay.sh <pasta> <pacote/atividade | https://site/ | settings:pacote> [pin]
# ESPERA = segundos com a tela apagada (padrão 2). "Travar após 5 s": adb shell settings put secure lock_screen_lock_after_timeout 5000
# Só capturas: o uiautomator suspende a acessibilidade e derruba a tela de bloqueio.
set -u; out=$1; act=$2; pin=${3:-}; mkdir -p "$out"; P=io.github.danielwu05.chronos
db="/data/data/$P/app_flutter/chronos-dev.db"; pk=${act%%/*}
case "$act" in
  https://*) pk=${act#https://}; pk=${pk%%/*}; go=(-a android.intent.action.VIEW -d "$act" -p com.android.chrome) ;;
  settings:*) pk=com.android.settings; go=(-a android.settings.APPLICATION_DETAILS_SETTINGS -d "package:${act#settings:}") ;;
  *) go=(-n "$act") ;;
esac
n() { adb shell "sqlite3 $db \"select count(*) from open_attempts where entity='$pk'\"" | tr -d '\r'; }
shot() { adb exec-out screencap -p > "$out/$1.png"; }
adb shell am start "${go[@]}" >/dev/null 2>&1; sleep 4; shot 1-bloqueado; antes=$(n)
adb shell input keyevent KEYCODE_SLEEP; sleep "${ESPERA:-2}"; adb shell input keyevent KEYCODE_WAKEUP; sleep 2; shot 2-travado
adb shell input swipe 540 2000 540 600 200; sleep 2; shot 3-pin
if [ -n "$pin" ]; then adb shell "input text $pin; input keyevent KEYCODE_ENTER; sleep 1; screencap -p /sdcard/v1.png; sleep 1; screencap -p /sdcard/v2.png"
else adb shell "sleep 1; screencap -p /sdcard/v1.png; sleep 1; screencap -p /sdcard/v2.png"; fi
adb pull /sdcard/v1.png "$out/4-1s.png" >/dev/null; adb pull /sdcard/v2.png "$out/5-2s.png" >/dev/null
travado=$(adb shell dumpsys window | grep -m1 -o "mDreamingLockscreen=[a-z]*\|isKeyguardShowing=[a-z]*" | tr -d "\r")
echo "{\"no_fim\":\"$travado\",\"alvo\":\"$pk\",\"tentativas_antes\":$antes,\"tentativas_depois\":$(n)}" | tee "$out/r.json"
python3 - "$out" <<'P'
import sys,glob
from PIL import Image
f=sorted(glob.glob(sys.argv[1]+'/[1-5]-*.png')); w=Image.new('RGB',(200*len(f),445))
for i,x in enumerate(f): w.paste(Image.open(x).convert('RGB').resize((198,440)),(i*200,0))
w.save(sys.argv[1]+'/tira.png')
P
