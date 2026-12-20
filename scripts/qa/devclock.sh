#!/bin/bash
# Relógio simulado do perfil DEV (rust/src/trusted_time.rs: arquivo dev_time_offset_secs, relido a cada ~1 s).
# Release ignora o arquivo. Uso:
#   scripts/qa/devclock.sh android|linux get
#   scripts/qa/devclock.sh android|linux +SEGUNDOS      (ex.: +840 = pula 14 min)
#   scripts/qa/devclock.sh android|linux midnight       (vai para 00:01 do próximo dia local simulado)
#   scripts/qa/devclock.sh android|linux reset
# Android: emulador em ANDROID_SERIAL (padrão emulator-5556), pacote io.github.danielwu05.chronos.
set -euo pipefail
target="${1:?android|linux}"; cmd="${2:?get|+N|midnight|reset}"
SERIAL="${ANDROID_SERIAL:-emulator-5556}"; PKG=io.github.danielwu05.chronos
LFILE="$HOME/.local/share/chronos-dev/dev_time_offset_secs"

read_off() {
  case "$target" in
    android) adb -s "$SERIAL" shell run-as $PKG cat app_flutter/dev_time_offset_secs 2>/dev/null | tr -d '\r' || true ;;
    linux) cat "$LFILE" 2>/dev/null || true ;;
  esac
}
write_off() {
  case "$target" in
    android) adb -s "$SERIAL" shell "run-as $PKG sh -c 'echo $1 > app_flutter/dev_time_offset_secs'" ;;
    linux) mkdir -p "$(dirname "$LFILE")"; echo "$1" > "$LFILE" ;;
  esac
}
now_and_tz() {  # imprime "epoch tz(+hhmm)" do aparelho
  case "$target" in
    android) adb -s "$SERIAL" shell "date +%s; date +%z" | tr -d '\r' | paste -sd' ' ;;
    linux) date +'%s %z' ;;
  esac
}

off=$(read_off); off=${off:-0}
case "$cmd" in
  get) ;;
  reset) off=0; write_off 0 ;;
  midnight)
    read -r now tz <<<"$(now_and_tz)"
    off=$(python3 -c "
now,off,tz=$now,$off,'$tz'
sign=-1 if tz[0]=='-' else 1; tzs=sign*(int(tz[1:3])*3600+int(tz[3:5])*60)
local=(now+off+tzs)%86400
print(off+86400-local+60)")
    write_off "$off" ;;
  +*) off=$((off + ${cmd#+})); write_off "$off" ;;
  *) echo "comando inválido: $cmd" >&2; exit 2 ;;
esac
read -r now tz <<<"$(now_and_tz)"
python3 -c "
import datetime as d
now,off,tz=$now,$off,'$tz'
sign=-1 if tz[0]=='-' else 1; tzs=sign*(int(tz[1:3])*3600+int(tz[3:5])*60)
t=d.datetime.utcfromtimestamp(now+off+tzs)
print(f'offset={off}s  hora simulada={t:%Y-%m-%d %H:%M:%S}')" 2>/dev/null
