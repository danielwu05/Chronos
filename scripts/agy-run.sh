#!/bin/bash
# agy-run.sh <nome> <modelo> <handoff.md> [texto extra]
# Lança um agy headless com as regras anti-trava e um vigia (agy-watch.py) que retoma a MESMA conversa
# quando ele trava, repete comando, morre por permissão ou termina sem relatório. Estado: build/agy/<nome>.*
# Ver tudo: bash scripts/agy-status.sh
set -e
ROOT=/home/dwu/Downloads/Faculdade/misc/chronos
N=${1:?nome (ex.: qa-w, qa-a, qa-l, corretor)}; M=${2:?modelo}; H=${3:?handoff}; X=${4:-}
S=$ROOT/build/agy; mkdir -p "$S"
if [ -f "$S/$N.pid" ] && [ -e "/proc/$(cat "$S/$N.pid")" ] && ! grep -q ') Z' "/proc/$(cat "$S/$N.pid")/stat"; then echo "já rodando: $N (pid $(cat "$S/$N.pid"))"; exit 1; fi
REGRAS="REGRAS ANTI-TRAVA: (1) comandos NUNCA com \$(...), for, while, | nem &&; scripts SEMPRE com bash + caminho completo; \
(2) TUDO em PRIMEIRO PLANO, nunca tarefa em segundo plano (no modo headless, encerrar a vez 'aguardando' uma tarefa DESLIGA você); testes longos: 'timeout 900 rtk cargo test ...' na mesma vez; comando que pode travar (adb, ssh, curl, vc, flutter, cargo) com 'timeout <s>' na frente; \
(3) comando negado ou que falhou 2x igual: NÃO repita — use outro caminho permitido ou marque ⛔ com o motivo e siga para o próximo item; \
(4) compilação/teste falhando 3x pelo MESMO erro: pare, cole o erro no relatório e TERMINE; \
(5) ambiente fora (doctor falhou, app fechado, VM/emulador sem resposta): ⛔ ambiente no relatório e TERMINE (o Claude conserta); \
(6) escreva o relatório no TOPO de $H ANTES de terminar. Proibido wl-copy/wl-paste. Para ESPERAR use 'bash $ROOT/scripts/qa/wait.sh <segundos>' (sleep e printenv diretos são NEGADOS)."
# Cota do Gemini esgotada (build/agy/quota_until, gravado pelo vigia): usa o modelo reserva até ela voltar.
FALLBACK=claude-sonnet-5-5-high
echo "$M" > "$S/$N.orig"
if [[ "$M" == gemini-* ]] && [ -f "$S/quota_until" ] && [ "$(date +%s)" -lt "$(cat "$S/quota_until")" ]; then
  echo "cota Gemini esgotada até $(date -d @"$(cat "$S/quota_until")" +%T): usando $FALLBACK"; M=$FALLBACK; fi
echo "$H" > "$S/$N.handoff"; echo "$M" > "$S/$N.model"; printf %s "$X" > "$S/$N.extra"; date +%s > "$S/$N.start"
rm -f "$S/$N.conv" "$S/$N.retries"; : > "$S/$N.log"; echo "$(date +%T) lançado" > "$S/$N.status"
P="leia $H e execute (regras em docs/handoff.md, seção Regras, e no próprio arquivo). $X $REGRAS"
setsid bash -c 'echo $$ > "$1/$2.pid"; cd "$3"; exec agy --mode accept-edits --model "$4" --settings scripts/agy-settings.json -p "$5"' \
  _ "$S" "$N" "$ROOT" "$M" "$P" >> "$S/$N.log" 2>&1 < /dev/null &
sleep 1
setsid -f python3 "$ROOT/scripts/agy-watch.py" "$N" >> "$S/$N.watch.log" 2>&1 < /dev/null
echo "lançado: $N pid $(cat "$S/$N.pid") ($M, $H) + vigia"
