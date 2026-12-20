#!/bin/bash
# lbrowser.sh — Chromium de TESTE do Linux dev (resolve ENV-L1 sem tocar no navegador do usuário).
# Perfil próprio (~/.local/share/chronos-dev/chromium-qa), extensão DEV (portas 5545/5546), aberto no
# workspace 9 (classe chronos-qa-browser). Controle e leitura de texto por CDP (porta 9333, scripts/qa/cdp.py).
#   start                 abre (ou reaproveita) o Chromium de teste com a extensão dev atualizada
#   open <url>            abre <url> numa aba nova e imprime o id da aba
#   go <id> <url>         navega a aba <id> para <url>
#   tabs                  lista as abas: id | título | url  (prova de redirecionamento para /blocked)
#   text <id> [js]        título + URL + texto visível da aba (CDP); com [js], roda o JavaScript e imprime o resultado
#   close <id>            fecha a aba
#   stop                  fecha o Chromium de teste
# Nunca mexe no Chromium/Firefox do usuário (perfil e porta próprios).
set -u
ROOT=/home/dwu/Downloads/Faculdade/misc/chronos
DEV_DIR="$HOME/.local/share/chronos-dev"
EXT="$DEV_DIR/extension"
PROF="$DEV_DIR/chromium-qa"
PORT=9333
CDP="http://127.0.0.1:$PORT"

alive() { curl -s --max-time 2 "$CDP/json/version" >/dev/null 2>&1; }

prep_ext() {
  # mesma preparação do scripts/dev.sh (fonte única): copia a extensão e aponta para as portas dev
  local snippet
  snippet="$(sed -n '/^# Dev extension/,/^PY$/p' "$ROOT/scripts/dev.sh")"
  (cd "$ROOT" && ROOT="$ROOT" DEV_DIR="$DEV_DIR" bash -c "set -e; ROOT='$ROOT'; DEV_DIR='$DEV_DIR'; $snippet") >/dev/null
}

case "${1:-}" in
  start)
    if alive; then echo "já aberto (CDP $PORT)"; exit 0; fi
    prep_ext || { echo "falha ao preparar a extensão dev"; exit 1; }
    mkdir -p "$PROF"
    # classe própria (chronos-qa-browser) para mover SÓ esta janela, nunca a do usuário
    setsid -f chromium --class=chronos-qa-browser --user-data-dir="$PROF" --remote-debugging-port=$PORT \
      --disable-features=DisableLoadExtensionCommandLineSwitch --load-extension="$EXT" \
      --no-first-run --no-default-browser-check about:blank >/dev/null 2>&1 < /dev/null
    for _ in $(seq 1 30); do alive && break; sleep 1; done
    alive || { echo "Chromium de teste não respondeu na porta $PORT"; exit 1; }
    sleep 3; bash "$ROOT/scripts/qa/mvws.sh" chronos-qa-browser 9
    echo "pronto: Chromium de teste no workspace 9 (CDP $PORT, perfil $PROF, extensão dev)"
    ;;
  open)
    url="${2:?url}"
    curl -s --max-time 5 -X PUT "$CDP/json/new?$url" | python3 -c 'import json,sys; t=json.load(sys.stdin); print(t["id"])'
    ;;
  go)
    id="${2:?id}"; url="${3:?url}"
    # navega fechando e reabrindo no mesmo lugar não preserva histórico; usar activate + new é suficiente para teste
    curl -s --max-time 5 "$CDP/json/close/$id" >/dev/null
    curl -s --max-time 5 -X PUT "$CDP/json/new?$url" | python3 -c 'import json,sys; t=json.load(sys.stdin); print(t["id"])'
    ;;
  tabs)
    curl -s --max-time 5 "$CDP/json/list" | python3 -c '
import json,sys
for t in json.load(sys.stdin):
    if t.get("type")=="page": print(t["id"], "|", t.get("title",""), "|", t.get("url",""))'
    ;;
  text)
    timeout 20 python3 "$ROOT/scripts/qa/cdp.py" "${2:?id da aba (veja: tabs)}" ${3:+"$3"}
    ;;
  close)
    curl -s --max-time 5 "$CDP/json/close/${2:?id}"; echo
    ;;
  stop)
    pid="$(pgrep -f -- "--user-data-dir=$PROF" | head -1)"
    [ -n "$pid" ] && kill "$pid" && echo "fechado (pid $pid)" || echo "não estava aberto"
    ;;
  *) sed -n '2,13p' "$0"; exit 2 ;;
esac
